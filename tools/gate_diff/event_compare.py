"""Compares the event gates on both servers with the three pilots of clan_diff: main plays the last wave of Plutus (Easy) to the rewards,
the guest is destroyed on a dark map of the Trial of Terrors, the extra save opens the Permafrost Fissure with its CPU, gives it more
lives, enters it through the portal and tries a CPU where it does nothing (about 90 s).

Usage (Linux): python3 -I event_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, math, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('gates', os.path.join(HERE, 'compare.py'))
G = importlib.util.module_from_spec(spec)
spec.loader.exec_module(G)
C = G.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'plutus,halloween'
C.SHOWN = re.compile(r'^Plutus|^KillScreen|^JumpGateRemove|^Jump[Gg]ate|^JumpInit|^MessageCommand|^ShipInitialization|^AttackHit|^ShipCreate|^ShipDestroyed|'
                     r'^VisualModifier|^MenuItemStatus|^HitpointInfo|POI')
C.LOGGED = r'panic|Traceback|error| gate|jump|repair|respawn|Plutus|Permafrost|Vortex|Trial|CPU|waves|destroyed by|destroyed$'
G.SET.update(npc_hp=0.02)
CPU = 'ammunition_ggportal_permafrost-fissure-cpu'
READY = {'ready': True, 'wave': 0, 'hp': 1, 'done': 0, 'start': time.time() - 90, 'last_day': time.strftime('%Y-%m-%d')}


def setup(main, extra, guest):
    for d in (main, extra, guest):
        d['event_gates'] = {}
        d['other_items'] = {}
    n = len(G.C.json.load(open(os.path.join(sys.argv[1], 'server/data/event_gates.json')))['gates']['plutus_easy']['waves'])
    main['event_gates']['plutus_easy'] = dict(READY, hp=4, wave=n - 1)
    main['position'].update(mapId=455, x=5000, y=5000)
    guest['event_gates']['vortex'] = dict(READY, order=[0, 1, 2, 3, 4, 5, 6, 7])
    guest['position'].update(mapId=227, x=5000, y=5000)
    guest['ship'].update(hitPoints=5, shield=0)
    extra['ammunition'][CPU] = 2
    extra['ammunition']['ammunition_ggportal_quarantine-zone-cpu'] = 1
    extra['position'].update(mapId=1, x=PORTAL[0], y=PORTAL[1])


PORTAL = (9848, 4240)          # among the entry portals in X-1 (more of them in winter)


def keep(self, name, f):
    who = getattr(self, 'who', '')
    if name in ('AttackHitCommand', 'HitpointInfoCommand', 'JumpGateRemoveCommand'):
        return name != 'JumpGateRemoveCommand'
    if name == 'MenuItemStatusCommand':
        return 'ggportal' not in str(f)
    if name == 'VisualModifierCommand':
        return f['modifier'] != 62
    if name == 'PlutusInfoCommand':                          # whole minutes: the two servers do not run in step
        f['status']['timeLeft'] //= 600000
        for r in f['scoreEntriesList']:
            r['timeInSeconds'] = r['timeInSeconds'] // 600
            r['score'] = r['score'] // 100
    if name == 'PlutusPointsUpdateCommand' or name == 'PlutusInfoCommand':       # drawn points
        f['score' if 'score' in f else 'playerPoints'] = min(1, f.get('score', f.get('playerPoints')))
        if who == 'main' and name == 'PlutusPointsUpdateCommand':
            return True
    if name == 'MessageCommand' and 'spawning_beacon' in str(f):      # plutus_experiments.py, a module of its own
        return True
    if name.lower() == 'jumpgatecreatecommand':
        self.__dict__.setdefault('portals', {})[f['gateId']] = (f['x'], f['y'])
    if 'POI' in name and 'plutusSpace' not in str(f):
        return True
    if 'POI' in name:
        f.pop('shapeCoordinates', None)
    return G.keep(self, name, f)


def script(p, uids):
    main, guest, extra = (p.clients[w] for w in ('main', 'guest', 'extra'))
    for who, c in p.clients.items():
        c.who = who
    G.until(p, 'guest', 'KillScreenPostCommand', 40)
    G.note(p, 'destroyed on a dark map, no life left', 'guest')

    def shoot():
        if main.foes:
            names = sorted(main.foes, key=lambda i: ('Plutus }' in main.foes[i], i))
            t = names[0]
            if getattr(main, 'aim', None) != t:
                main.aim = t
                main.send('ShipSelectRequest', targetId=t)
                main.send('AttackLaserRequest', targetId=t)
    end = time.time() + 70
    while time.time() < end and not any('mode' in str(f) and f['status']['mode'] == 1 for n, f in main.got if n == 'PlutusInfoCommand'):
        shoot()
        p.settle(0.4)
    p.settle(1)
    G.note(p, 'the last wave of Plutus and the rewards', 'main')
    for item in ('plutus', 'plutus'):
        p.do('main', 'UIButtonTriggerRequest', item, itemId=item)
    use = lambda note, item: p.do('extra', 'MenuActionRequest', note, menuItemId=item, actionType=1)
    extra.got.clear()
    use('a CPU of X-7 in X-1', 'ammunition_ggportal_quarantine-zone-cpu')
    use('the Subglacial CPU', CPU)
    use('more lives', CPU)
    use('none left', CPU)
    x, y = extra.portals[151900007]
    extra.send('MoveRequest', targetX=x, targetY=y, positionX=PORTAL[0], positionY=PORTAL[1])
    p.settle(1 + math.hypot(x - PORTAL[0], y - PORTAL[1]) / 200.0)
    extra.got.clear()
    extra.foes.clear()
    extra.send('JumpRequest')
    G.until(p, 'extra', 'ShipInitializationCommand', 8)
    extra.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
    p.settle(4)
    G.note(p, 'through the portal of the Fissure', 'extra')


SIDE = C.side


def side(*a):
    steps = SIDE(*a)
    name, lines = steps[-1]
    return steps[:-1] + [(name, [l for l in lines if 'attacking' not in l and 'beacon tower' not in l])]


C.side = side
C.SLOW = ('MenuActionRequest',)
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
