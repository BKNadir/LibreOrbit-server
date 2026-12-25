"""Compares the calendar's events on the maps on both servers with the three pilots of clan_diff, Trial of Terrors and the Hitac events
forced: main on 1-2 (the event's map), the extra save on 1-3 (the mothership's first map), the guest on the base map.
Compared: the indicators, the announcements and the camera on entry; the aliens and boxes are left out, their places are drawn.

Usage (Linux): python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('clans', os.path.join(HERE, '..', 'clan_diff', 'compare.py'))
C = importlib.util.module_from_spec(spec)
spec.loader.exec_module(C)

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'halloween,hitac,agatus'
C.SHOWN = re.compile(r'^(NpcEvent|AgatusEvent)Info|^MessageCommand|^CameraLock')
C.TEXT = re.compile(r'^0\|(LM\|ST|A\|STM)\|')
C.LOGGED = r'panic|Traceback|error|roamer|event (boss|group)'


def setup(main, extra, guest):
    main['position'].update(mapId=2, x=10000, y=6000)
    extra['position'].update(mapId=3, x=10000, y=6000)
    for d in (main, extra, guest):
        d['tips'] = {}


def keep(self, name, f):
    if name in ('NpcEventInfoCommand', 'AgatusEventInfoCommand'):
        f['timeInfoCommand'] = {k: v // 1000 if isinstance(v, int) else v for k, v in f['timeInfoCommand'].items()}
    return False


def script(p, uids):
    time.sleep(2)
    p.settle(1)
    for who, c in p.clients.items():
        rows = [m for m in c.got if m[0] != 'LegacyModule']
        # both servers may write the same indicator again when nothing changed
        rows = [m for i, m in enumerate(rows) if m not in rows[:i]]
        p.steps.append(('on entry: ' + who, p.mask(sorted(rows, key=str))))


C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
