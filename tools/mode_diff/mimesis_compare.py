"""Compares Mimesis Mutiny (mimesis.py, mimesis_chest.py) on both servers with the pilots of clan_diff: main opens the window, enters with a key,
escorts the freighter over a point to the beacon, opens a Mimesis box and leaves through the exit; the guest flies out of the protected area
until the radiation destroys them, repairs on the spot, then at the station; the extra save has no key. Short route and weak aliens in a copy
of the data (about 90 s). --effect=<name>: what the box does besides its reward (Revenge by default).

Usage (Linux): python3 -I mimesis_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--effect=Shield] [--verbose]
"""
import importlib.util, json, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
for a in [a for a in sys.argv if a.startswith('--effect=')]:             # the variable is for the two sides' processes
    sys.argv.remove(a)
    os.environ['MIMESIS_EFFECT'] = a[9:]
EFFECT = os.environ.get('MIMESIS_EFFECT', 'Revenge')
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'mimesis_mutiny'
C.SHOWN = re.compile(r'^MessageCommand|^PayloadEscort|^Map(Add|Remove)POI|^KillScreen|^Jump[Gg]ate|^JumpInit|^JumpTo|^ShipInitialization|^ShipCreate'
                     r'|^ShipDestroyed|^VisualModifier|^CollectableCreate|^AddBox|^BoxCreate')
C.TEXT = re.compile(r'^0\|LM\|ST\|(?!URI\||EP\||HON\||CRE\|)|^0\|A\|C?STM\|(?!kristallon)')
C.LOGGED = r'panic|Traceback|error|Mimesis|event box|jump started|repair'
G.SET.update(session_always_open=True, drop=1, npc_hp=1, wave_aliens=1, npc_damage=1)
KEY = 'resource_key_access-escort'
PORTAL, EXIT = 151900095, 151900096
START = (5000, 13100)                                            # the maps are twice as large as the route's
HOME = {1: (1, 4700, 1800), 2: (5, 16300, 1800)}                 # near the event's portal


def shorten(d):
    """A short route, one weak alien at a time, nothing left to chance."""
    m = d['mimesis']
    m['route'] = [[2500, 6550], [3000, 6550], [3500, 6550]]
    m['ship']['speed'] = 150
    m['waves'] = {'start': [['mm_assailant', 1]], 'waypoints': [[['mm_raider', 1]]], 'beacon': [['mm_medic', 1]], 'route': [], 'route_sec': 600}
    for k in m['kinds'].values():
        k.update(hp=100, shield=0, damage=0)
    m['chest']['probability'] = 1.0
    m['chest']['effects'] = [e for e in m['chest']['effects'] if e['name'] == EFFECT]


def setup(main, extra, guest):
    for d, keys in ((main, 2), (extra, 0), (guest, 1)):
        home = HOME[d['pilot']['factionId']]
        d['position'].update(mapId=home[0], x=home[1], y=home[2])
        d['other_items'] = {KEY: keys} if keys else {}
        d['mimesis'] = {}
    main['ship'].update(hitPoints=60000, shield=0)
    guest['ship'].update(hitPoints=300, shield=0)


def keep(self, name, f):
    if name == 'ShipInitializationCommand':
        self.at = (f['x'], f['y'])
        self.zone = False
        f['hitPoints'] = f['hitPoints'] == f['hitMax']               # what the radiation took depends on each server's pace
    if name == 'PayloadEscortInfoCommand':                       # the entry's five minutes run
        for k in ('timeToGateClose', 'timeToSessionEnd'):
            f['timeInfoCommand'][k] = f['timeInfoCommand'][k] > 0
        f['playerRankRanges'] = len(f['playerRankRanges'])
    if name == 'PayloadEscortScoreCommand':                      # Python counts an alien 0.3 s after it fell: only the last score is compared
        self.score = dict(f)
        return True
    if name == 'MapAddPOICommand':                               # the area follows the freighter, by steps that depend on each server's pace
        if f['poiId'] != 'payloadEscortProtectionZone':
            return True
        f['shapeCoordinates'] = f['shapeCoordinates'][1:]
        if self.zone:
            return True
        self.zone = True
    if name == 'MapRemovePOICommand':
        return f['poiId'] != 'payloadEscortProtectionZone' or not getattr(self, 'over', False)
    if name == 'LegacyModule' and re.search(r'AMOUNT%\|[2-9]', f['message']):   # how many at the first look
        return True
    if name in ('MessageCommand', 'LegacyModule') and 'succeeded' in str(f):
        self.over = True
    if 'itemHash' in f or 'hash' in f:
        self.__dict__.setdefault('boxes', {})[f.get('itemHash', f.get('hash'))] = (str(f), f['x'], f['y'])
        return True
    if name == 'ShipCreateCommand' and f.get('npc'):
        self.__dict__.setdefault('foes', {})[f['userId']] = f['userName']
        if 'Mimesis' in f['userName'] or 'Freighter' in f['userName']:     # Python shows an alien at once, the map's task at its next step
            self.__dict__.setdefault('seen', set()).add(f['userName'])
        return True
    if name == 'ShipCreateCommand':
        return True                                                # the others arrive when they can
    if name == 'VisualModifierCommand':
        return EFFECT != 'Frost Field' or self.who != 'main'
    return A.keep(self, name, f)


def script(p, uids):
    main, guest = p.clients['main'], p.clients['guest']
    for who, c in p.clients.items():
        c.who, c.foes, c.boxes = who, {}, {}

    def fly(c, x, y):
        c.send('MoveRequest', targetX=int(x), targetY=int(y), positionX=int(c.at[0]), positionY=int(c.at[1]))
        c.at = (x, y)

    def arrive(who, note, wait=8, to=None):
        c = p.clients[who]
        G.until(p, who, 'ShipInitializationCommand', wait)
        c.foes.clear()
        c.boxes.clear()
        c.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
        if to:
            fly(c, *to)
        p.settle(3)
        G.note(p, note, who)

    def fight(over, sec, note):
        end = time.time() + sec
        while time.time() < end and not any(over in str(f) for n, f in main.got):
            t = [i for i, name in main.foes.items() if 'Mimesis' in name]
            if t and (getattr(main, 'aim', (0, 0))[0] != t[-1] or time.time() > main.aim[1] + 2):
                main.aim = (t[-1], time.time())
                main.send('ShipSelectRequest', targetId=t[-1])
                main.send('AttackLaserRequest', targetId=t[-1])
            p.settle(0.4)
        p.settle(1)
        G.note(p, note, 'main')
        p.steps.append(('main: the score', getattr(main, 'score', None)))

    p.do('main', 'UIButtonTriggerRequest', 'the window', itemId='payload_escort')
    for c in p.clients.values():
        fly(c, *c.portals[PORTAL])
    p.settle(8)
    p.steps.append(('the portals', [c.portals[PORTAL] for c in p.clients.values()]))
    p.do('extra', 'JumpRequest', 'without a key')
    main.got.clear(), guest.got.clear()
    main.send('JumpRequest')
    guest.send('JumpRequest')
    arrive('main', 'the escort begins', to=(START[0] + 600, START[1] + 100))
    arrive('guest', 'the escort begins', to=(START[0] - 600, START[1] - 3000))
    fight('Checkpoint', 25, 'the first point')
    box = next((b for b in main.boxes.items() if 'ASSAILANT' in b[1][0]), None)
    if box:
        h, (_, x, y) = box
        fly(main, x, y)
        p.settle(6)
        main.got.clear()
        main.send('CollectBoxRequest', itemHash=h, boxPosX=x, boxPosY=y, shipPosX=int(x), shipPosY=int(y))
        p.settle(3)
    p.steps.append(('main: a box', bool(box) or sorted(b[0] for b in main.boxes.values())))
    G.note(p, 'a Mimesis box', 'main')
    G.until(p, 'guest', 'KillScreenPostCommand', 20)
    G.note(p, 'destroyed by the radiation', 'guest')
    guest.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 3})
    p.settle(1)
    guest.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
    p.settle(2)
    G.note(p, 'repaired on the spot', 'guest')
    p.steps[-1][1].sort(key=str)                                 # the radiation starts before or after the bundle
    fly(main, START[0] + 1700, START[1] + 100)
    fight('reward tier', 30, 'the beacon')
    p.steps[-2][1].sort(key=str)                                 # the ability of the box ends when it can
    p.steps.append(('main: the exit', EXIT in main.portals))
    if EXIT not in main.portals:
        return
    fly(main, *main.portals[EXIT])
    p.settle(4)
    main.got.clear()
    main.send('JumpRequest')
    arrive('main', 'home')
    p.steps.append(('main: the aliens', sorted(main.seen)))
    G.until(p, 'guest', 'KillScreenPostCommand', 25)
    G.note(p, 'destroyed again', 'guest')
    guest.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 1})
    arrive('guest', 'repaired at the station')


def side(kind, *a):
    steps = A.run_side(shorten, kind, *a, file='major_content.json')
    steps[-1] = (steps[-1][0], [re.sub(r'respawned at \(\d+,\d+\)', 'respawned there', l) for l in steps[-1][1] if 'collected box' not in l])
    if os.environ.get('MIMESIS_DUMP'):                                      # to read what both sides received
        json.dump(steps, open('%s.%s' % (os.environ['MIMESIS_DUMP'], kind), 'w'), indent=1)
    return steps


C.side = side
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
