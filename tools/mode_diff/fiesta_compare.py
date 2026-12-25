"""Compares Fiesta Gate (fiesta.py) and the old Invasion (invasion.py) on both servers with the pilots of clan_diff: main goes through the
Invasion gate of their level, clears both waves and the first one again, and leaves; the guest opens the Fiesta portal, is refused three
entries, clears the Tranquil gate and claims a level. The gates are shortened in a copy of the data (about 90 s).
With --over: the Invasion is over when the pilots sign in, the companies' ranks are paid (about 25 s).

Usage (Linux): python3 -I fiesta_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--over] [--verbose]
"""
import importlib.util, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
OVER = '--over' in sys.argv or 'FIESTA_OVER' in os.environ              # the variable is for the two sides' processes
if '--over' in sys.argv:
    sys.argv.remove('--over')
    os.environ['FIESTA_OVER'] = '1'
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'none' if OVER else 'fiesta,invasion'
C.SHOWN = re.compile(r'^MessageCommand|^Birthday2025|^InvasionEvent|^KillScreen|^Jump[Gg]ate|^JumpInit|^JumpTo|^ShipInitialization|^ShipCreate|^ShipDestroyed'
                     r'|^AttributeBooster|^BoosterFound')
C.TEXT = re.compile(r'^0\|LM\|ST\|(?!URI\||EP\||HON\||CRE\|)|^0\|A\|STM\|(?!kristallon)')                             # Apotheosis has its own hours
C.LOGGED = r'panic|Traceback|error|Fiesta|Invasion|jump started|reward in the store'
COUPON = 'resource_collectable_galaxy-coupon'
HOME = {1: 1, 2: 5, 3: 9}


def shorten(d):
    """Two waves of one alien in the Invasion, one in Fiesta, nothing left to chance."""
    d['invasion']['minute_points'] = [7, 7]
    for key, g in list(d['invasion']['gates'].items()) + list(d['fiesta']['gates'].items()):
        g['waves'] = g['waves'][:2 if key.startswith('inv') else 1]
        for w in g['waves']:
            for a in w['alien_spawns']:
                a.update(hp=100, shield=0, damage=0, speed=400)
            w['groups'] = [[[0, 1]]]
    for t in [g['reward'] for g in d['fiesta']['gates'].values()] + [t for e in d['fiesta']['editions'] for t in e['rewards'].values()]:
        t['chance'] = []


def setup(main, extra, guest):
    for d in (main, extra, guest):
        d['position'].update(mapId=HOME[d['pilot']['factionId']], x=10500, y=6750)
        d['event_gates'] = {}
    if OVER:
        for d, points in ((main, (900, 800, 700)), (extra, (700, 900, 800)), (guest, (800, 700, 900))):
            d['invasion'] = {'period': 1.0, 'points': dict(zip('123', points)), 'wave': 4}
        return
    main['pilot']['level'] = 7
    guest['pilot']['level'] = 20
    guest.setdefault('resources', {})[COUPON] = 3
    guest['fiesta'] = {'ap': 500, 'claimed': [1, 2], 'on': 1, 'edition': 'an older one'}


def keep(self, name, f):
    self.who = getattr(self, 'who', '')
    if name == 'ShipInitializationCommand':
        self.at = (f['x'], f['y'])
        self.inside = 61 <= f['mapId'] <= 69
        self.raw = []
    if name == 'InvasionEventInitCommand':
        self.__dict__.setdefault('raw', []).append((name, dict(f)))
        # the points of the other pilots come every minute after the login; Python counts an alien 0.3 s after it fell, so after its wave
        for k in ('score_MMO', 'score_EIC', 'score_VRU'):
            f[k] = f[k] > 0
        # in the gate they also come every 30 s, on each server's own clock: only a change of wave is kept in the steps
        old, self.waves = getattr(self, 'waves', None), f['waveCount']
        return getattr(self, 'inside', False) and old == self.waves
    if name == 'ShipCreateCommand' and not f.get('npc') and OVER:
        return True                                             # the others arrive when they can
    if name == 'ShipCreateCommand' and f.get('npc'):
        self.__dict__.setdefault('foes', {})[f['userId']] = f['userName']
        return self.who == '' or f.get('npcId') is None
    return A.keep(self, name, f)


def script(p, uids):
    main, guest = p.clients['main'], p.clients['guest']
    for who, c in p.clients.items():
        c.who = who
        c.foes = {}
    if OVER:
        for who in p.clients:
            G.note(p, 'the event is over', who)
        return

    def arrive(who, note, wait=8):
        c = p.clients[who]
        G.until(p, who, 'ShipInitializationCommand', wait)
        c.foes.clear()
        c.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
        p.settle(4)
        G.note(p, note, who)

    def shoot(c):
        if c.foes:
            t = sorted(c.foes)[-1]
            if getattr(c, 'aim', (0, 0))[0] != t or time.time() > c.aim[1] + 2:
                c.aim = (t, time.time())
                c.send('ShipSelectRequest', targetId=t)
                c.send('AttackLaserRequest', targetId=t)

    def fly(c, to, sec):
        c.got.clear()
        c.send('MoveRequest', targetX=to[0], targetY=to[1], positionX=c.at[0], positionY=c.at[1])
        return time.time() + sec

    def fight(who, over, sec, note):
        c, end = p.clients[who], time.time() + sec
        while time.time() < end and not any(over(n, f) for n, f in c.got):
            shoot(c)
            p.settle(0.4)
        p.settle(1)
        G.note(p, note, who)
        c.foes.clear()

    p.do('main', 'UIButtonTriggerRequest', 'the Invasion window', itemId='invasion')
    p.do('guest', 'Birthday2025PointRewardRequest', 'the points', openWindow=True)
    p.do('guest', 'Birthday2025GateEnterRequest', 'not open yet', level=2)
    p.do('guest', 'Birthday2025GateEnterRequest', 'no such one', level=3)
    ways = [i for i in main.portals if 151900071 <= i <= 151900079]
    end = max(fly(main, main.portals[ways[0]], 13), fly(guest, guest.portals[151900090], 22))
    p.settle(13)
    main.send('JumpRequest')
    arrive('main', 'the Invasion gate')
    p.steps.append(('main: the scores on arrival', len(main.raw) >= 2))
    lap = lambda k: lambda n, f: n == 'InvasionEventInitCommand' and f['waveCount'] >= k
    fight('main', lap(1), 30, 'the first wave')
    p.settle(max(0.1, end - time.time()))
    p.do('guest', 'JumpRequest', 'the Fiesta portal')
    guest.got.clear()
    guest.send('Birthday2025GateEnterRequest', level=1)
    arrive('guest', 'the Tranquil gate')
    main.got.clear()
    fight('main', lap(2), 30, 'the last wave')
    fight('guest', lambda n, f: 'Activity Points' in str(f), 30, 'the Tranquil gate is over')
    p.do('guest', 'Birthday2025PointRewardRequest', 'the points again', openWindow=True)
    p.do('guest', 'Birthday2025ClaimRequest', 'every level reached', rewardLevel=0)
    p.do('guest', 'Birthday2025ClaimRequest', 'nothing more', rewardLevel=1)
    p.do('guest', 'Birthday2025GateEnterRequest', 'too few coupons', level=2)
    fight('main', lap(3), 30, 'the first wave again')
    main.got.clear()
    p.settle(32)                                                # the scores come again, the kills among them
    for n, f in reversed(main.raw):
        if n == 'InvasionEventInitCommand':
            p.steps.append(('main: the kills', f['score_MMO'] - f['score_EIC']))
            break


C.side = lambda kind, *a: A.run_side(shorten, kind, *a, file='extra_events.json')
C.SLOW = ('Birthday2025ClaimRequest',)
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
