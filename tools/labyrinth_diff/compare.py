"""Compares the Frozen Labyrinth on both servers with the three pilots of clan_diff: main and the extra save on ATLAS A, the guest in X-1.
The windows on entry, the ranking of the Synk hunters, the corner portals with and without a key, the way home, the way in.

Usage (Linux): python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('clans', os.path.join(HERE, '..', 'clan_diff', 'compare.py'))
C = importlib.util.module_from_spec(spec)
spec.loader.exec_module(C)

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'labyrinth'
C.SHOWN = re.compile(r'^FrozenLab|^JumpInit|^MessageCommand|^MapCommand|^ShipInitialization|^CreatePortal|^MapAddPortal|Portal')
C.TEXT = re.compile(r'^0\|(LM\|ST|A\|STM)\|')
C.LOGGED = r'panic|Traceback|error|labyrinth|jump'


def setup(main, extra, guest):
    for d, keys, hunts in ((main, 2, 3), (extra, 0, 5), (guest, 1, 0)):
        d['labyrinth'] = {'key': keys, 'hunts': hunts, 'last_hunt': '2026-12-20 10:00', 'synk': {'map': 441, 'region': 'BL', 'spawn': 1.0}}
        if not hunts:
            d['labyrinth'].pop('last_hunt')
    main['position'].update(mapId=430, x=1800, y=1800)       # the corner portal TL of the region TL
    extra['position'].update(mapId=430, x=1800, y=1800)


def keep(self, name, f):
    if name == 'FrozenLabyrinthInfoCommand':
        f['timeInfo']['timeToEndLabyrinth'] //= 1000
    if name == 'ShipInitializationCommand':                 # only where the ship arrives
        for k in [k for k in f if k not in ('mapId', 'x', 'y')]:
            f.pop(k)
    return False


def script(p, uids):
    p.steps.append(('on entry', p.mask({w: c.got for w, c in p.clients.items()})))
    time.sleep(1)
    for who, note in (('extra', 'no key'), ('main', 'a key')):
        p.do(who, 'JumpRequest', note)
    time.sleep(6)
    p.settle(1)
    p.steps.append(('on the next map', p.mask({'main': list(p.clients['main'].got)})))
    c = p.clients['main']
    c.got.clear()
    c.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
    p.settle(2)
    p.steps.append(('ready there', p.mask({'main': list(c.got)})))


C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep
C.SLOW = ('JumpRequest',)

if __name__ == '__main__':
    sys.exit(C.main())
