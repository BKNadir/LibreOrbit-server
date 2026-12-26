"""A player's group with bots, on both servers: the same pack around the player, who invites them, fights beside them, changes who leads, kicks one and leaves
(Linux, network namespaces).

Usage: python3 -I group_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--keep]
Whether a bot accepts and what it hunts are draws: what a bot looks like in the group window and the kinds of answers are compared, the rest is counted.
"""
import collections, importlib.util, json, math, os, re, select, shutil, subprocess, sys, tempfile, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))


def load(name, *path):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, *path))
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


S = load('ships', 'ships_compare.py')
C = load('clans', '..', 'clan_diff', 'compare.py')
F = S.F
S.NEAR = True
COMPANY = 2


class Client(C.Client):
    """The player's client: the ships around, the group and what happens to it."""
    def __init__(self, session, uid):
        self.uid, self.at, self.aliens, self.all, self.members, self.state = uid, (S.X, S.Y), {}, [], [], {}
        super().__init__(session)

    def read(self):
        for payload in self.framer.feed(self.s.recv(1 << 16)):
            for _, name, f, _, _, _, _ in C.P.messages(payload, True):
                self.all.append((time.time(), name, f))
                if name == 'ShipInitializationCommand':
                    self.ready = True
                elif name == 'ShipCreateCommand':
                    if f.get('npc'):
                        self.aliens[f['userId']] = (f['x'], f['y'])
                    else:
                        self.ships[f['userId']] = f
                elif name == 'MoveCommand' and f['userId'] in self.aliens:
                    self.aliens[f['userId']] = (f['x'], f['y'])
                elif name in ('ShipRemoveCommand', 'ShipDestroyedCommand'):
                    self.aliens.pop(f.get('userId', f.get('destroyedUserId')), None)
                elif name == 'GroupInitializationCommand':
                    self.members = [m['id'] for m in f['members']]
                    for m in f['members']:
                        self.known(m)
                elif name == 'GroupMemberInitializationCommand':
                    self.members.append(f['id'])
                    self.known(f)
                elif name == 'MemberLeaveCommand' and f['playerId'] in self.members:
                    self.members.remove(f['playerId'])
                elif name == 'GroupCloseCommand':
                    self.members = []
        return False

    def known(self, m):
        self.state[m['id']] = m

    def play(self, sec, until=lambda: False):
        end = time.time() + sec
        while time.time() < end and not until():
            if select.select([self.s], [], [], 0.2)[0]:
                self.read()
            if time.time() - self.__dict__.get('alive_at', 0) > 5:
                self.alive_at = time.time()
                self.send('KeepAlive')
        return until()


def session(c, facts):
    seen = lambda name: [f for _, n, f in c.all if n == name]
    c.play(20, lambda: c.ready)
    c.play(12)
    bots = lambda: [u for u, f in c.ships.items() if u >= 1800000000 and f['factionId'] == COMPANY and u not in c.members]
    facts['bots of the company in sight'] = len(bots())
    for u in bots():
        c.send('ContactRequest', contactRequestType=0, userName=c.ships[u]['userName'], userId=u)
    end = time.time() + 100
    while time.time() < end and len(c.members) < 5:
        for u in bots()[:8]:
            c.send('GroupInvitationRequest', candidateId=u)
        c.play(20, lambda: len(c.members) >= 5)
    facts['members'] = len(c.members)
    c.play(3)
    mates = [u for u in c.members if u != c.uid]
    start = len(c.all)
    # the aliens around, one after the other
    end = time.time() + 70
    while time.time() < end and c.aliens:
        near = min(c.aliens, key=lambda a: math.dist(c.aliens[a], c.at))
        x, y = c.aliens[near]
        if math.dist((x, y), c.at) > 450:
            to = (int(x - 200), int(y - 200))
            c.send('MoveRequest', positionX=int(c.at[0]), positionY=int(c.at[1]), targetX=to[0], targetY=to[1])
            c.play(min(8, math.dist(to, c.at) / 300), lambda: near not in c.aliens)
            c.at = to
        c.send('ShipSelectRequest', targetId=near, targetX=int(x), targetY=int(y), positionX=int(c.at[0]), positionY=int(c.at[1]), sequence=1)
        c.send('AttackLaserRequest', targetId=near, targetX=int(x), targetY=int(y))
        c.play(8, lambda: near not in c.aliens)
    shots = [f for _, n, f in c.all[start:] if n == 'AttackLaserRunCommand']
    aims = {f['targetId'] for f in shots if f['attackerId'] == c.uid}
    facts['shots of the group'] = sum(f['attackerId'] in mates for f in shots)
    facts['at a target of the player'] = sum(f['attackerId'] in mates and f['targetId'] in aims for f in shots)
    # leading, following, kicking
    mates = [u for u in c.members if u != c.uid]
    if mates:
        start = len(c.all)
        for name, f in (('PingMemberRequest', dict(memberId=mates[0])), ('FollowRequest', dict(memberId=mates[0])),
                        ('ChangeLeaderRequest', dict(memberId=mates[0])), ('LeaveGroupRequest', {})):
            c.send(name, **f)
            c.play(2)
        names = {n for _, n, _ in c.all[start:]}
        for n in ('LeaderChangeCommand', 'GroupCloseCommand', 'GroupErrorCommand', 'HeroMoveCommand'):
            facts[n] = n in names
    facts['states'] = {u: {k: v for k, v in m.items()} for u, m in c.state.items() if u != c.uid}
    rows = {}
    for _, n, f in c.all:
        for e in f['contacts'] if n == 'ContactListUpdateContactsCommand' else ():
            rows[e['typeCommand']['userId']] = [t['entryType'] for t in e['typeCommand']['contactEntryTypes']]
    facts['contacts by kind (0 friend, 3 asked, 4 refused)'] = dict(collections.Counter(str(t) for ts in rows.values() for t in ts))
    facts['answers'] = dict(collections.Counter(n for _, n, _ in c.all if re.search('Group|Invitation|Member', n)))


def play(kind, base, guest):
    r = F.Run(kind, base, guest)
    main = json.load(open(r.slot('main'), encoding='utf8'))
    main['pilot'].update(factionId=COMPANY, level=12)
    main['position'].update(mapId=S.MAP, x=S.X, y=S.Y)
    json.dump(main, open(r.slot('main'), 'w', encoding='utf8'))
    os.environ['OO_BOT'] = pack = S.pack(r.tmp)
    state = os.path.join(r.tmp, 'pack', 'state.json')
    old = json.load(open(state, encoding='utf8'))
    for b in old['bots'].values():
        b['personality']['traits'].update(sociability=0.95)
    json.dump(old, open(state, 'w', encoding='utf8'))
    package = json.load(open(pack, encoding='utf8'))          # nobody shoots the player down before the group is there
    package['settings']['permissions'] = dict(package['settings'].get('permissions') or {}, attack_player=False, pvp=False)
    json.dump(package, open(pack, 'w', encoding='utf8'))
    r.start()
    facts = {}
    try:
        c = Client(F.LOCAL, main['pilot']['userId'])
        session(c, facts)
        log = open(os.path.join(r.logs, 'gs.log'), encoding='utf8').read()
        facts['shared kills in the log'] = len(re.findall(r'group share', log))
        facts['chat'] = len(re.findall(r'chat: ', log))
        facts['errors'] = [l for l in log.splitlines() if re.search(r'panic|Traceback|rror', l)][:5]
        if '--keep' in sys.argv:
            shutil.copy(os.path.join(r.logs, 'gs.log'), os.path.join(tempfile.gettempdir(), 'group_%s.log' % kind))
            json.dump(c.all, open(os.path.join(tempfile.gettempdir(), 'group_%s.json' % kind), 'w'), default=str)
        facts['stderr'] = open(r.err.name).read()[-2000:]
        return facts
    finally:
        r.p.terminate()
        r.p.wait(10)
        shutil.rmtree(r.tmp, ignore_errors=True)


MOVING = ('LocationModule', 'HealthModule', 'SelectionModule', 'TargetModule', 'TargetInfoModule')


def still(m):
    """What does not change from one second to the next in a member's window."""
    parts = m.get('updates') or m.get('modules') or next((v for v in m.values() if isinstance(v, list)), [])
    return {p['_']: p for p in parts if isinstance(p, dict) and '_' in p and p['_'] not in MOVING}


def main():
    given = next((a[7:] for a in sys.argv if a.startswith('--side=')), None)
    if given:
        kind, base, guest, out = given.split('|')
        json.dump(play(kind, base, json.load(open(guest, encoding='utf8'))), open(out, 'w'))
        return 0
    tmp = tempfile.mkdtemp(prefix='lo_botgroup_')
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
    bad, x, y = 0, a.pop('states'), b.pop('states')
    for uid in sorted(x.keys() & y.keys()):
        p, q = still(x[uid]), still(y[uid])
        for k in sorted(p.keys() | q.keys()):
            if p.get(k) != q.get(k):
                bad += 1
                print('   %s: python %s | rust %s' % (uid, p.get(k), q.get(k)))
    print('members seen: python %d, rust %d, both %d' % (len(x), len(y), len(x.keys() & y.keys())))
    for k in a.keys() | b.keys():
        print('%-50s python %s\n%-50s rust   %s' % (k, a.get(k), '', b.get(k)))
    print('%d differences in the group window' % bad)
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
