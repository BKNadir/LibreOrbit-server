"""Compares Capture the Beacon (capture_beacon.py) and Spaceball (spaceball.py) on both servers with the pilots of clan_diff and a pack of bots:
the guest steals a beacon on main's X-2, which main shoots down; then a bot raids it, from the theft to its escape. With --ball, main
is on 4-4, whose bots push the ball. Short delays in a copy of the data (about 3 minutes each). Who raids, fights and scores is
random: the names and the scores are left out.

Usage (Linux): python3 -I beacon_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--ball] [--verbose]
"""
import importlib.util, json, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('deathmatch', os.path.join(HERE, 'deathmatch_compare.py'))
D = importlib.util.module_from_spec(spec)
spec.loader.exec_module(D)
A, G, C = D.A, D.G, D.C

BALL = '--ball' in sys.argv or bool(os.environ.get('MODE_BALL'))
if BALL:
    os.environ['MODE_BALL'] = '1'                                  # for the two sides' own processes
C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'spaceball' if BALL else 'capture_the_beacon'
D.PLAYED = 'veterans'
C.SHOWN = re.compile(r'^SpaceBall|^ShipInitialization' if BALL else r'^CTB|^AddBeacon|^RemoveCollectable|^ShipInitialization|^KillScreenPost')
C.TEXT = re.compile(r'^0\|A\|C?STM\|(msg_spaceball|msg_ctb)')
C.LOGGED = r'panic|Spaceball:|CTB:'
MAP = 16 if BALL else 2
START, LOAD = C.F.Run.start, json.load


def start(self, **s):
    """The pack, with its ships on the map of the event."""
    def load(f):
        rows = LOAD(f)
        if isinstance(rows, list) and rows and isinstance(rows[0], dict) and 'end' in rows[0]:
            for b in (b for r in rows for b in r['package']['roster'] if BALL):
                b['company'] = 1
            for k in (k for r in rows for k in r['end']):
                k.update(level=max(int(k.get('level', 1)), 14))
                # nobody disturbs the raid; one company pushes the ball
                at = dict(map={1: 1, 2: 5, 3: 9}[int(k['company'])], x=0, y=0)
                if BALL:
                    at = dict(map=MAP, x=19600 + 70 * int(k['no']), y=12400, company=1)
                k.update(at)
        return rows
    json.load = load
    try:
        return START(self, **s)
    finally:
        json.load = LOAD


C.F.Run.start = start


def shorten(d):
    d['capture_the_beacon'].update(raid_first_sec=[50, 50], raid_sec=[8, 9], sim_sec=[9000, 9001])
    d['spaceball'].update(speeds=[300, 300, 300])


def setup(main, extra, guest):
    D.setup(main, extra, guest)
    for d, (x, y) in ((main, (20500, 11900) if BALL else (5000, 9500)), (guest, (4900, 9300))):
        d['position'].update(mapId=MAP, x=x, y=y)
        for k in ('ctb', 'spaceball'):
            d.pop(k, None)
    guest['ship'].update(hitPoints=1500, shield=0)
    if BALL:
        guest['position'].update(mapId=5)


def keep(self, name, f):
    if name == 'ShipInitializationCommand':
        self.at, self.id = (f['x'], f['y']), f['userId']
        for k in [k for k in f if k not in ('mapId', 'factionId')]:
            f.pop(k)
    if name == 'RemoveCollectableCommand' and not f['hash'].startswith('CTB-'):
        return True
    if name in ('CTBBeaconCapturedCommand', 'CTBBeaconReleasedCommand'):
        f['userId'] = 'itself' if f['userId'] == getattr(self, 'id', None) else 'a bot'
        if self.who == 'guest' and f['userId'] == 'a bot':
            return True                                            # main's raid
    if name == 'KillScreenPostCommand':
        for k in list(f):
            f.pop(k)
    return False


C.Client.who = ''


def script(p, uids):
    main, guest = (p.clients[w] for w in ('main', 'guest'))
    main.who, guest.who = 'main', 'guest'

    def note(who, what):
        """Each kind of message once, whatever the numbers."""
        out, seen = [], set()
        for n, f in p.clients[who].got:
            f = dict(f)
            for k in [k for k in f if re.search('score|speed|factionId|gateId|ownerFactionId', k) and n.startswith(('SpaceBall', 'CTBScore'))]:
                f[k] = 'n'
            if n == 'LegacyModule':
                f['message'] = re.sub(r'(MMO|EIC|VRU)$', 'a company', f['message'])
            f = re.sub(r'11[23]', '11n', json.dumps(f, sort_keys=True)) if who == 'main' else json.dumps(f, sort_keys=True)
            if (n, f) not in seen:
                seen.add((n, f))
                out.append((n, f))
        p.steps.append(('%s: %s' % (who, what), p.mask(out)))
        p.clients[who].got.clear()

    if BALL:
        pushed = [m for m in main.got if m[0] == 'SpaceBallUpdateSpeedCommand']   # already
        main.got[:] = [m for m in main.got if m not in pushed]
        note('main', 'on 4-4')
        main.got[:] = pushed
        G.until(p, 'main', 'SpaceBallUpdateSpeedCommand', 60)
        p.steps.append(('main: the bots push the ball', any(n == 'SpaceBallUpdateSpeedCommand' and f['factionId'] for n, f in main.got)))
        G.until(p, 'main', 'SpaceBallUpdateScoreCommand', 150)
        note('main', 'a goal')
        return
    note('main', 'on its X-2')
    guest.got[:] = [m for m in guest.got if m[0] != 'CTBBeaconPositionCommand']
    note('guest', 'on the X-2 of the MMO')
    guest.send('MoveRequest', targetX=4500, targetY=9500, positionX=int(guest.at[0]), positionY=int(guest.at[1]))
    guest.send('CollectBoxRequest', itemHash='CTB-112', posX=4500, posY=9500)
    G.until(p, 'guest', 'CTBBeaconCapturedCommand', 15)
    note('guest', 'takes a beacon')
    main.send('ShipSelectRequest', targetId=uids['guest'])
    main.send('AttackLaserRequest', targetId=uids['guest'])
    G.until(p, 'guest', 'KillScreenPostCommand', 40)
    note('guest', 'shot down')
    p.steps[-1][1].sort(key=str)                                   # LibreOrbit's map tells the death first
    main.send('MoveRequest', targetX=10500, targetY=1500, positionX=int(main.at[0]), positionY=int(main.at[1]))
    main.got.clear()
    G.until(p, 'main', 'CTBBeaconCapturedCommand', 150)
    p.steps.append(('main: a beacon is stolen', any(n == 'CTBBeaconCapturedCommand' for n, _ in main.got)))
    G.until(p, 'main', 'CTBBeaconReleasedCommand', 150)
    ends = [i for i, m in enumerate(main.got) if m[0] == 'CTBBeaconReleasedCommand']
    main.got[:] = main.got[:ends[0] + 3 if ends else None]         # the next raid may have begun
    note('main', 'the raid')


def side(kind, *a):
    steps = A.run_side(shorten, kind, *a, file='extra_events.json')
    same = lambda l: re.sub(r'11[23]', '11n', re.sub(r'CTB: \S.* \((MMO|EIC|VRU)\) raids|CTB: .* (took|escaped with)', r'CTB: a bot \2', l))
    lines = {re.sub(r'\d+ escorts', 'n escorts', re.sub(r'(MMO|EIC|VRU) scored \(\d+\)', 'a company scored', same(l))) for l in steps[-1][1]}
    steps[-1] = (steps[-1][0], sorted(lines))
    steps = [s for s in steps if s[0] != 'clans.json' and not s[0].startswith('save of')]
    if os.environ.get('MODE_DUMP'):
        json.dump(steps, open('%s.%s' % (os.environ['MODE_DUMP'], kind), 'w'), indent=1)
    return steps


C.side = side
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
