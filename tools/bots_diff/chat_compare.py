"""A player in the chat with bots, on both servers: the rooms, whispers, a letter, a moderator (Linux, network namespaces; about 8 minutes).

Usage: python3 -I chat_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--keep]
What the bots say are draws (compared line by line with one seed in crates/lo-bots/tests/society.rs): the kinds of answers are compared, the lines are counted.
"""
import collections, importlib.util, json, os, re, select, shutil, socket, subprocess, sys, tempfile, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('groups', os.path.join(HERE, 'group_compare.py'))
G = importlib.util.module_from_spec(spec)
spec.loader.exec_module(G)
S, F = G.S, G.F
T_INIT, T_MESSAGE, T_REGISTER = 3, 8, 15


class Talker:
    """The game client's chat window."""
    def __init__(self):
        self.s, self.buf, self.got, self.ep, self.rid = socket.create_connection(('127.0.0.1', 7771)), b'', [], None, 100
        self.s.sendall(b'*\x01')
        self.send(t=T_INIT, requestId=1, data={})

    def send(self, **m):
        body = json.dumps(m).encode()
        self.s.sendall(b'P' + len(body).to_bytes(4, 'big') + body)

    def ask(self, **m):
        self.rid += 1
        self.send(requestId=self.rid, **m)
        return self.rid

    def write(self, path, text):
        return self.ask(t=T_MESSAGE, path=path, data={'msg': text})

    def read(self, sec):
        end = time.time() + sec
        while time.time() < end:
            if not select.select([self.s], [], [], min(0.2, max(0, end - time.time())))[0]:
                continue
            self.buf += self.s.recv(1 << 16)
            while len(self.buf) >= 5 and len(self.buf) >= 5 + int.from_bytes(self.buf[1:5], 'big'):
                n = int.from_bytes(self.buf[1:5], 'big')
                kind, body, self.buf = self.buf[:1], self.buf[5:5 + n], self.buf[5 + n:]
                if kind != b'P':
                    continue
                m = json.loads(body)
                self.got.append((time.time(), m))
                self.ep = self.ep or (m.get('endpointObject') or {}).get('endpoint')

    def lines(self, start=0):
        """What came in the rooms and by whisper: path, who, text."""
        out = []
        for t, m in self.got:
            if t >= start and m.get('t') == T_MESSAGE and re.match('/(room|whisper)/', m.get('path', '')):
                out.append((m['path'], (m.get('endpointObject') or {}).get('data') or {}, m['data'].get('msg', '')))
        return out

    def answer(self, rid):
        return next((m for _, m in self.got if m.get('requestId') == rid), None)


def session(c, name, facts):
    c.play(20, lambda: c.ready)
    t = Talker()
    t.read(2)
    c.send('ChatAuthenticateUserRequest', endpointId=t.ep, language='en')
    c.play(1)
    t.read(2)
    rooms = ('/room/global/local/', '/room/faction/%d/' % G.COMPANY)
    for path in rooms + ('/whisper/1_%s/' % name,):
        t.ask(t=T_REGISTER, path=path, handlerType='Message')

    def wait(sec):
        end = time.time() + sec
        while time.time() < end:
            c.play(0.3)
            t.read(0.7)

    wait(25)
    bots = [f['userName'] for u, f in c.ships.items() if u >= 1800000000 and f['factionId'] == G.COMPANY]
    facts['bots in sight'] = len(bots)
    mine = lambda start: [l for l in t.lines(start) if l[1].get('userId') != name]
    start = time.time()
    asked = {}
    for bot, text in zip(bots, ('hello', 'what ship do you have?', 'how much is lf-4?', 'are you a bot?', 'where do you farm?', 'lets group')):
        asked[t.write('/whisper/1_%s/' % bot, text)] = bot
        wait(2)
    nobody = t.write('/whisper/1_NobodyAtAll/', 'hello')
    wait(35)
    replies = [t.answer(r) for r in asked]
    facts['whispers sent'] = len(asked)                                           # one for each bot in sight, six at most
    facts['whispers without a reply'] = replies.count(None)
    facts['whispers refused'] = [r.get('errorReason') for r in replies if r and 'errorReason' in r]
    facts['a whisper to nobody'] = {k: v for k, v in (t.answer(nobody) or {}).items() if k not in ('requestId',)}
    private = [l for l in mine(start) if l[0].startswith('/whisper/')]
    facts['whispered back'] = len(private)
    facts['by those asked'] = len({l[1]['userId'] for l in private} & set(asked.values()))
    for path, text in ((rooms[0], 'hi all'), (rooms[1], 'help 2-4'), (rooms[1], 'anyone up for a group?'), (rooms[0], 'where can i get havoc?')):
        t.write(path, text)
        wait(20)
    c.send('UserMessageSendRequest', recipientType='user', recipients=bots[:3], subject='hello', body='can we be friends my friend?')
    facts['kinds'] = {k: sorted(l[1].keys()) for k in ('global', 'faction', 'whisper') for l in mine(0) if '/%s/' % k in l[0] or k == 'whisper' and l[0].startswith('/whisper/')}
    facts['roles'] = sorted({l[1].get('role') for l in mine(0)} - {'mod'})
    # against the rules, twice, then muted
    for text in ('buy uri at www.cheap-uri.com', 'visit www.cheap-uri.com now', 'anybody there?'):
        before = time.time()
        t.write(rooms[0], text)
        wait(45)                                                                  # a moderator takes its time to type
        facts['after "%s"' % text] = [(l[1].get('role'), l[1].get('clanTag'), bool(re.search('muted: 10 min', l[2]))) for l in mine(before) if l[1].get('role') != 'chatter']
        facts['shown "%s"' % text] = any(l[2] == text for l in t.lines(before))
    wait(200)
    facts['mails'] = len([1 for _, n, _ in c.all if n == 'UserMessageUnreadMessagesCommand'])
    facts['mail kinds'] = sorted({n for _, n, _ in c.all if 'UserMessage' in n})
    facts['lines by room'] = dict(collections.Counter(re.sub('1_.*', '', l[0]) for l in mine(0)))
    facts['pilots who wrote'] = len({l[1].get('userId') for l in mine(0)})
    facts['said'] = [[l[0], l[1].get('userId'), l[2]] for l in mine(0)]


def play(kind, base, guest):
    r = F.Run(kind, base, guest)
    main = json.load(open(r.slot('main'), encoding='utf8'))
    main['pilot'].update(factionId=G.COMPANY, level=12)
    main['position'].update(mapId=S.MAP, x=S.X, y=S.Y)
    json.dump(main, open(r.slot('main'), 'w', encoding='utf8'))
    os.environ['OO_BOT'] = pack = S.pack(r.tmp)
    package = json.load(open(pack, encoding='utf8'))
    package['settings']['permissions'] = dict(package['settings'].get('permissions') or {}, chat=True, attack_player=False, pvp=False)
    package['settings']['moderator'] = True
    json.dump(package, open(pack, 'w', encoding='utf8'))
    r.start()
    facts = {}
    try:
        c = G.Client(F.LOCAL, main['pilot']['userId'])
        session(c, main['pilot']['userName'], facts)
        log = open(os.path.join(r.logs, 'gs.log'), encoding='utf8').read()
        facts['in the log'] = dict(collections.Counter(re.findall(r'chat: (muted, dropped|whisper -> bot|whisper did not)', log)))
        facts['errors'] = [l for l in log.splitlines() if re.search(r'panic|Traceback|rror', l)][:5]
        facts['stderr'] = open(r.err.name).read()[-2000:]
        if '--keep' in sys.argv:
            shutil.copy(os.path.join(r.logs, 'gs.log'), os.path.join(tempfile.gettempdir(), 'chat_%s.log' % kind))
            json.dump(facts, open(os.path.join(tempfile.gettempdir(), 'chat_%s.json' % kind), 'w'), ensure_ascii=False)
        return facts
    finally:
        r.p.terminate()
        r.p.wait(10)
        shutil.rmtree(r.tmp, ignore_errors=True)


SAME = ('whispers without a reply', 'whispers refused', 'a whisper to nobody', 'kinds', 'roles', 'mail kinds', 'errors', 'stderr')


def main():
    given = next((a[7:] for a in sys.argv if a.startswith('--side=')), None)
    if given:
        kind, base, guest, out = given.split('|')
        json.dump(play(kind, base, json.load(open(guest, encoding='utf8'))), open(out, 'w'))
        return 0
    tmp = tempfile.mkdtemp(prefix='lo_botchat_')
    base, _ = F.make_save(tmp)
    runs = {}
    for kind in ('python', 'rust'):
        out = os.path.join(tmp, kind + '.json')
        cmd = ['unshare', '-rn', 'sh', '-c', 'ip link set lo up && exec "$@"', 'sh', sys.executable, '-I', os.path.abspath(__file__)]
        cmd += sys.argv[1:] + ['--side=' + '|'.join((kind, base, os.path.join(tmp, 'guest.json'), out))]
        runs[kind] = (subprocess.Popen(cmd), out)
    if any([p.wait() for p, _ in runs.values()]):
        raise SystemExit('a side failed')
    a, b = (json.load(open(runs[k][1], encoding='utf8')) for k in ('python', 'rust'))
    shutil.rmtree(tmp, ignore_errors=True)
    bad = 0
    for k in a.keys() | b.keys():
        same = k in SAME or k.startswith(('after', 'shown'))
        x, y = a.get(k), b.get(k)
        if k == 'said':
            x, y = x[-12:], y[-12:]
        bad += same and x != y
        print('%s %-46s python %s\n%-48s rust   %s' % ('!' if same and x != y else ' ', k, x, '', y))
    print('%d differences' % bad)
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
