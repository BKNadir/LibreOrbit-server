"""Compares LibreOrbit's friend server with OpenOrbit's multiplayer.py and shared_maps.py: the same HTTP requests (joining, polling,
leaving, extra players, kick), then two players on one map, and what each client is told of the other.

Usage (Python 3, standard library only):
  python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
The two servers run side by side, each in its own network namespace (without namespaces: in turn, on ports 8081 and 7771).
"""
import copy, difflib, gzip, http.client, json, os, re, shutil, socket, subprocess, sys, tempfile, time

OO, EXE, PROBE, LO_ROOT = (os.path.abspath(a) for a in sys.argv[1:5])
VERBOSE = '--verbose' in sys.argv
SERVER = os.path.join(OO, 'server')
EVENT = 'none'        # the event that runs: another comparison replaces it
KEY, LOCAL, GUEST_KEY = 'panel-key', 'local-session-token', 'guest-key-0123456789'


def make_save(tmp):
    save = os.path.join(tmp, 'save')
    for slot, name in (('main', 'Tester'), ('second', 'Extra'), ('twin', 'Tester')):
        d = os.path.join(save, 'slots', slot)
        os.makedirs(d)
        subprocess.run([sys.executable, '-I', os.path.join(SERVER, 'panel', 'profile_tool.py'), 'new',
                        os.path.join(d, 'profile.json'), name, '1'], check=True, capture_output=True)
    with open(os.path.join(save, 'panel.json'), 'w') as fh:
        json.dump({'active_save': 'main'}, fh)
    guest = os.path.join(tmp, 'guest.json')
    subprocess.run([sys.executable, '-I', os.path.join(SERVER, 'panel', 'profile_tool.py'), 'new', guest, 'Guest', '1'],
                   check=True, capture_output=True)
    return save, json.load(open(guest, encoding='utf8'))


def call(method, path, body=None, packed=False):
    c = http.client.HTTPConnection('127.0.0.1', 8081, timeout=40)
    head, data = {}, None
    if body is not None:
        data = json.dumps(body).encode()
        if packed:
            data, head = gzip.compress(data), {'Content-Encoding': 'gzip', 'Accept-Encoding': 'gzip'}
    try:
        c.request(method, path, data, head)
        r = c.getresponse()
        out = r.read()
        if r.getheader('Content-Encoding') == 'gzip':
            out = gzip.decompress(out)
        return r.status, json.loads(out), r.getheader('Content-Encoding'), r.getheader('Content-Type')
    except (OSError, ValueError, http.client.HTTPException) as e:
        return type(e).__name__, None, None, None
    finally:
        c.close()


class Run:
    def __init__(self, kind, base, guest):
        self.kind, self.guest, self.steps = kind, guest, []
        self.tmp = tempfile.mkdtemp(prefix='lo_friends_%s_' % kind)
        self.save = os.path.join(self.tmp, 'save')
        shutil.copytree(base, self.save)
        self.logs = os.path.join(self.tmp, 'logs')
        os.makedirs(self.logs)
        self.names = {}

    def slot(self, name):
        return os.path.join(self.save, 'slots', name, 'profile.json')

    def start(self, **settings):
        opts = {'password': 'secret', 'max_count': 1, 'key': KEY, 'code': 'v1', 'address': '127.0.0.1', 'local': LOCAL}
        env = dict(os.environ, OO_SAVE_DIR=self.save, LO_ROOT=LO_ROOT, OO_MULTIPLAYER=json.dumps(opts), PYTHONDONTWRITEBYTECODE='1')
        env.pop('OO_WORLD', None)
        cmd = [sys.executable, '-I', os.path.join(SERVER, 'game.py')] if self.kind == 'python' else [EXE, 'game']
        cmd += [self.logs, '--profile=%s' % self.slot('main'), '--multiplayer', '--event', EVENT]
        if settings:
            path = os.path.join(self.tmp, 'settings.json')
            json.dump(settings, open(path, 'w'))
            cmd.append('--settings=' + path)
        self.err = open(os.path.join(self.tmp, 'stderr.txt'), 'w+')
        self.p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=self.err)
        end = time.time() + 30
        while time.time() < end:
            if self.p.poll() is not None:
                raise SystemExit('%s server exited: %s\n%s' % (self.kind, self.p.returncode, open(self.err.name).read()[-2000:]))
            try:
                if 'gs listening' in open(os.path.join(self.logs, 'gs.log'), encoding='utf8').read():
                    return
            except OSError:
                pass
            time.sleep(0.05)
        raise SystemExit('%s server did not listen' % self.kind)

    def note(self, name, what):
        self.steps.append((name, self.mask(copy.deepcopy(what))))

    def mask(self, x, key=None):
        """Session keys, the temporary ids and the times are drawn on each side; the names given here are the same."""
        if isinstance(x, dict):
            return {k: self.mask(v, k) for k, v in x.items()}
        if isinstance(x, (list, tuple)):
            return [self.mask(v, key) for v in x]
        if key == 'version' and isinstance(x, int):
            return 'version'
        if isinstance(x, (str, int)) and not isinstance(x, bool) and x in self.names:
            return self.names[x]
        return x.replace(self.tmp, '<tmp>') if isinstance(x, str) else x

    def http(self, name, method, path, body=None, packed=False):
        r = call(method, path, body, packed)
        d = r[1] or {}
        if 'session' in d and d['session'] not in self.names:
            self.names[d['session']] = '<%s session>' % name
        if 'uid' in d and d['uid'] >= 2000000000:
            self.names[d['uid']] = '<uid %s>' % ('guest' if d['uid'] < 2100000000 else 'extra')
        seen = r
        if 'profile' in d:         # the save itself: only what belongs to the player's identity
            seen = (r[0], dict(d, profile={k: d['profile'].get(k) for k in ('pilot', 'position', 'active_ship')}), r[2], r[3])
        self.note(name, seen)
        return d

    def probe(self, name, session, steps):
        out = os.path.join(self.tmp, name + '.jsonl')
        return out, subprocess.Popen([PROBE, '127.0.0.1:8081', out, '--session=' + session, '--steps=' + steps,
                                      '--spec=' + os.path.join(LO_ROOT, 'data', 'protocol_read.json')],
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def requests(self):
        join = {'version': 2, 'password': 'secret', 'key': GUEST_KEY, 'address': '127.0.0.1', 'profile': self.guest}
        self.http('info', 'GET', '/misafir/bilgi')
        self.http('unknown page', 'GET', '/misafir/none')
        self.http('old version', 'POST', '/misafir/giris', dict(join, version=1))
        self.http('short key', 'POST', '/misafir/giris', dict(join, key='short'))
        self.http('no save', 'POST', '/misafir/giris', dict(join, profile={}))
        self.http('no pilot', 'POST', '/misafir/giris', dict(join, profile={'pilot': {}}))
        same = copy.deepcopy(self.guest)
        same['pilot']['userName'] = 'tester'
        self.http('taken name', 'POST', '/misafir/giris', dict(join, profile=same))
        d = self.http('join', 'POST', '/misafir/giris', join, packed=True)
        self.sid = d.get('session', '-')
        self.http('join again', 'POST', '/misafir/giris', join)
        self.http('full', 'POST', '/misafir/giris', dict(join, key='another-key-0123456789'))
        q = '/misafir/profil?session=%s&key=%s' % (self.sid, GUEST_KEY)
        self.http('poll new', 'GET', q + '&version=0&wait=0')
        t = time.time()
        self.http('poll nothing new', 'GET', q + '&version=99&wait=1')
        self.note('poll waited', 0.9 < time.time() - t < 2.5)
        self.http('poll bad number', 'GET', q + '&version=x')
        self.http('poll wrong key', 'GET', '/misafir/profil?session=%s&key=no&version=0' % self.sid)
        add = {'key': KEY, 'record': 'second', 'route': self.slot('second')}
        self.http('add without the key', 'POST', '/local/add', dict(add, key='x'))
        self.http('add the main save', 'POST', '/local/add', dict(add, record='main', route=self.slot('main')))
        self.http('add a missing save', 'POST', '/local/add', dict(add, route=self.slot('none')))
        self.http('add an outside save', 'POST', '/local/add', dict(add, route=self.outside()))
        self.http('add a taken name', 'POST', '/local/add', dict(add, record='twin', route=self.slot('twin')))
        y = self.http('extra', 'POST', '/local/add', add).get('session', '-')
        self.http('extra again', 'POST', '/local/add', add)
        self.http('extra session', 'GET', '/local/session?session=' + y)
        self.http('extra unknown', 'GET', '/local/session?session=none')
        self.http('extra out', 'POST', '/local/remove', {'key': KEY, 'session': y})
        self.http('extra out again', 'POST', '/local/remove', {'key': KEY, 'session': y})
        self.http('info with a guest', 'GET', '/misafir/bilgi')

    def outside(self):
        d = os.path.join(self.tmp, 'elsewhere')
        os.makedirs(d, exist_ok=True)
        return shutil.copy(self.slot('second'), os.path.join(d, 'profile.json'))

    def game(self):
        me = self.guest['pilot']['userId']
        main_uid = json.load(open(self.slot('main'), encoding='utf8'))['pilot']['userId']
        guest_uid = next((k for k, v in self.names.items() if v == '<uid guest>'), -1)
        _, bad = self.probe('unknown', 'no-such-session', 'version,login,ready,keepalive')
        a, pa = self.probe('main', LOCAL, 'version,login,ready,keepalive,keepalive,keepalive,keepalive')
        time.sleep(4)
        x, y = self.guest['position']['x'], self.guest['position']['y']
        b, pb = self.probe('guest', self.sid, 'version,login,ready,keepalive,move:%d:%d' % (x + 300, y + 100))
        for p in (bad, pa, pb):
            p.wait(90)
        read = lambda f: [m for m in map(json.loads, open(f, encoding='utf8')) if m.get('dir') == '<-']
        self.note('unknown session gets', sorted({m.get('name') for m in read(os.path.join(self.tmp, 'unknown.jsonl'))}))
        for who, f, own, other in (('main', a, main_uid, guest_uid), ('guest', b, guest_uid, main_uid)):
            msgs = read(f)
            ids = {(m.get('fields') or {}).get('userId') for m in msgs if m.get('name') == 'ShipInitializationCommand'}
            self.note('%s: own id' % who, [i == own for i in ids])
            about = [(m['name'], m['fields']) for m in msgs if isinstance(m.get('fields'), dict)
                     and other in [m['fields'].get(k) for k in ('userId', 'uid', 'userID')]]
            first = {}
            for n, fl in about:
                first.setdefault(n, fl)
            for n, fl in sorted(first.items()):
                fl = {k: v for k, v in fl.items() if not (n == 'MoveCommand' and k == 'timeToTarget')}
                if n == 'ShipCreateCommand':      # it may already be on its way when the other one first sees it
                    dx, dy = fl['x'] - self.guest['position']['x'], fl['y'] - self.guest['position']['y']
                    fl.update(x=0 <= dx <= 300 or dx, y=0 <= dy <= 100 or dy)
                self.note('%s sees the other: %s' % (who, n), fl)
            chat = [p.get('param1') for m in msgs if m.get('name') == 'ChatParamCommand'
                    for p in m['fields'].get('moduleList', []) if p.get('param0') == 'chat_ip']
            self.note('%s: chat address' % who, chat)

    def leave(self):
        self.http('kick without the key', 'POST', '/yonetim/kick', {'session': self.sid})
        self.http('kick unknown', 'POST', '/yonetim/kick', {'key': KEY, 'session': 'none'})
        self.http('kick', 'POST', '/yonetim/kick', {'key': KEY, 'session': self.sid[:8]})
        q = '/misafir/profil?session=%s&key=%s&version=99&wait=5' % (self.sid, GUEST_KEY)
        self.http('poll after the kick', 'GET', q)
        self.http('leave', 'POST', '/misafir/cikis', {'session': self.sid, 'key': GUEST_KEY})
        join = {'version': 2, 'password': 'secret', 'key': GUEST_KEY, 'address': '', 'profile': self.guest}
        d = self.http('join after leaving', 'POST', '/misafir/giris', join)
        self.http('leave again', 'POST', '/misafir/cikis', {'session': d.get('session'), 'key': GUEST_KEY})
        self.http('leave unknown', 'POST', '/misafir/cikis', {'session': 'none', 'key': GUEST_KEY})
        for i in range(6):
            self.http('wrong password %d' % (i + 1), 'POST', '/misafir/giris', dict(join, password='no'))
        self.http('right password while locked', 'POST', '/misafir/giris', join)

    def stop(self):
        self.p.terminate()
        try:
            self.p.wait(8)
        except subprocess.TimeoutExpired:
            self.p.kill()
        text = open(os.path.join(self.logs, 'gs.log'), encoding='utf8').read().splitlines()
        lines = [self.mask(re.sub(r'^\d\d:\d\d:\d\d ', '', l)) for l in text]
        # each server's own start line is left out
        keep = [l for l in lines if re.search(r'friends|guest|extra player|unknown session', l) and not l.startswith('gs listening')]
        for k, v in self.names.items():
            keep = [l.replace(str(k), v) for l in keep]
        self.note('gs.log', [re.sub(r"\('127\.0\.0\.1', \d+\)", '<address>', l) for l in keep])
        shutil.rmtree(self.tmp, ignore_errors=True)


def side(kind, base, guest):
    """One server's run. Each has its own network when the system allows it (see `main`)."""
    try:
        socket.create_connection(('127.0.0.1', 8081), 0.2).close()
        raise SystemExit('port 8081 is in use')
    except OSError:
        pass
    r = Run(kind, base, guest)
    r.start()
    try:
        r.requests()
        r.game()
        r.leave()
    finally:
        r.stop()
    return r.steps


def main():
    given = next((a[7:] for a in sys.argv if a.startswith('--side=')), None)
    if given:
        kind, base, guest, out = given.split(',')
        with open(guest, encoding='utf8') as fh:
            steps = side(kind, base, json.load(fh))
        with open(out, 'w') as fh:
            json.dump(steps, fh)
        return 0
    tmp = tempfile.mkdtemp(prefix='lo_friends_base_')
    base, guest = make_save(tmp)
    gfile = os.path.join(tmp, 'guest.json')
    # a private network for each server (Linux namespaces): both use the same ports at once; without it, one after the other
    alone = ['unshare', '-rn', 'sh', '-c', 'ip link set lo up && exec "$@"', 'sh']
    try:
        private = subprocess.run(alone + ['true'], capture_output=True).returncode == 0
    except OSError:
        private = False
    runs = []
    for kind in ('python', 'rust'):
        out = os.path.join(tmp, kind + '.json')
        cmd = [sys.executable, '-I', os.path.abspath(__file__)] + sys.argv[1:5] + ['--side=%s,%s,%s,%s' % (kind, base, gfile, out)]
        p = subprocess.Popen((alone if private else []) + cmd)
        if not private:
            p.wait()
        runs.append((p, out))
    if any(p.wait() for p, _ in runs):
        raise SystemExit('a side failed')
    done = [json.load(open(out)) for _, out in runs]
    shutil.rmtree(tmp, ignore_errors=True)
    a, b = (dict(s) for s in done)
    bad = 0
    for name in list(a) + [n for n in b if n not in a]:
        same = name in a and name in b and a[name] == b[name]
        bad += not same
        if name == 'gs.log' and not same:
            print('DIFF gs.log')
            print('\n'.join('   ' + l for l in difflib.unified_diff(a[name], b[name], 'python', 'rust', lineterm='', n=0)))
        elif VERBOSE or not same:
            print('%s %s' % ('same' if same else 'DIFF', name))
            print('   python: %s' % json.dumps(a.get(name), ensure_ascii=False)[:1500])
            if not same:
                print('   rust:   %s' % json.dumps(b.get(name), ensure_ascii=False)[:1500])
    print('%d checks, %d differences' % (len(a), bad))
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
