"""Compares Vortex of Greed (vortex.py) on both servers with the pilots of clan_diff: main reads the window, buys in the exchange shop, enters
through the portal, takes a box of the wave, destroys an alien and takes its box, brings the Deadly Battleray down and evacuates; the guest takes a
box, is destroyed by the radiation, asks for the free repair too early, then in time, is destroyed again and goes home; the extra save's level is too
low. Short delays and weak aliens in a copy of the data (about 130 s).

Usage (Linux): python3 -I vortex_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, json, math, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'vortex_of_greed'
C.SHOWN = re.compile(r'^MessageCommand|^StrikeAndExit|^ExchangeShop|^KillScreen|^Jump[Gg]ate|^JumpInit|^JumpTo|^ShipInitialization|^ShipCreate'
                     r'|^ShipDestroyed|^VisualModifier|^AddBox|^AttributeCurrency')
C.TEXT = re.compile(r'^0\|LM\|ST\|(?!URI\||EP\||HON\||CRE\|)|^0\|A\|C?STM\|(?!kristallon)')
C.LOGGED = r'panic|Traceback|error|Vortex|jump started|repair'
G.SET.update(session_always_open=True, drop=1, npc_hp=1, npc_damage=1, npc_aggression=0)      # the aliens come for the pilots
PORTAL, MAP = 151900092, 483
HOME = {1: (1, 4700, 1800), 2: (5, 16300, 1800)}                 # near the event's portal
COIN = 'resource_collectable_stellar-coin'
SIDES = ('east', 'north-east', 'north', 'north-west', 'west', 'south-west', 'south', 'south-east')


def shorten(d):
    """One weak alien of each kind that comes for the pilot, the Battleray and the zone soon, a zone that is never far."""
    v = d['vortex']
    v.update(wave_sec=400, wave_box=400, spawn_cooldown_sec=6)     # some boxes are always in sight
    for k in v['alien_spawns'].values():
        k.update(hp=100, shield=0, damage=0, count=1, speed=2500, notice_distance=99999, sc=20, box='SAE_MEDIUM_BOX',
                 reward=v['alien_spawns']['vog_interceptor']['reward'], cargo={})     # whichever comes first
    v['boss'].update(hp=100, shield=0, damage=0, speed=2500, notice_distance=99999, time_sec=55, drops=[])
    v['evacuation'].update(times=[[70, 1]], radius=8000, distance=8300)


def setup(main, extra, guest):
    for d in (main, extra, guest):
        home = HOME[d['pilot']['factionId']]
        d['position'].update(mapId=home[0], x=home[1], y=home[2])
        d['other_items'] = {}
        d['vortex'] = {}
    extra['pilot'].update(level=12)
    for d in (main, guest):
        d['pilot'].update(level=max(13, d['pilot']['level']))
    main['other_items'] = {COIN: 1000}
    main['ship'].update(hitPoints=60000, shield=0)
    guest['ship'].update(hitPoints=300, shield=0)


def keep(self, name, f):
    if name == 'ShipInitializationCommand':
        self.at = (f['x'], f['y'])
        f['hitPoints'] = f['hitPoints'] == f['hitMax']
        if f['mapId'] == MAP:                                    # a random place
            f['x'] = f['y'] = 0
    if name == 'StrikeAndExitMapInfoCommand':                    # sent every five seconds: only the state at each step is compared
        self.info = {k: v > 0 if k.startswith(('next', 'remainingTime')) else v for k, v in f.items()}
        self.info['npcRemainingQuantity'] = sum(f['npcRemainingQuantity'])      # whichever came first
        self.info['spotLightUserX'], self.info['spotLightUserY'] = f['spotLightUserX'] > 0, f['spotLightUserY'] > 0
        return True
    if name == 'AddBoxCommand':
        self.__dict__.setdefault('boxes', {})[f['hash']] = (f['boxType'], f['x'], f['y'])
        return True
    if name == 'ShipCreateCommand':
        if f.get('npc') and f['userName']:
            self.__dict__.setdefault('foes', {})[f['userId']] = f['userName']
            self.__dict__.setdefault('where', {})[f['userId']] = (f['x'], f['y'])
        return True
    if name == 'VisualModifierCommand':
        if f['modifier'] == 142 and f['activated']:                 # said again when the zone comes into view
            self.zone = f['attribute']
        if f['modifier'] == 142:
            f['userId'] = 0
        return f['modifier'] not in (142, 143) or (f['modifier'] == 142 and f['activated'])
    if name == 'MessageCommand':
        m = re.search(r'Nearest evacuation zone: ([\d,]+) units to the ([\w-]+)', str(f))
        if m:
            self.hint = (int(m[1].replace(',', '')), m[2])
            return True
        if 'Evacuati' in str(f) and 'successful' not in str(f):    # the countdown depends on the second it began
            self.count = True
            return True
    if name == 'ShipDestroyedCommand':
        self.__dict__.setdefault('foes', {}).pop(f['destroyedUserId'], None)
        return True
    return A.keep(self, name, f)


def script(p, uids):
    main, guest = p.clients['main'], p.clients['guest']
    for who, c in p.clients.items():
        c.who, c.foes, c.boxes, c.info = who, {}, {}, None

    def fly(c, x, y):
        c.send('MoveRequest', targetX=int(x), targetY=int(y), positionX=int(c.at[0]), positionY=int(c.at[1]))
        c.at = (x, y)

    def ready(who, note, sec=3):
        c = p.clients[who]
        c.foes.clear()
        c.boxes.clear()
        c.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
        p.settle(sec)
        G.note(p, note, who)

    def arrive(who, note, wait=8, sec=3):
        G.until(p, who, 'ShipInitializationCommand', wait)
        ready(who, note, sec)

    def hud(who, note):
        p.steps.append(('%s: the counters, %s' % (who, note), dict(p.clients[who].info or {})))

    def take(who, tip, note):
        """The nearest box of this type."""
        c = p.clients[who]
        near = sorted((math.hypot(b[1] - c.at[0], b[2] - c.at[1]), h) for h, b in c.boxes.items() if b[0] == tip)
        if not near:
            p.steps.append(('%s: no box, %s' % (who, note), sorted(b[0] for b in c.boxes.values())))
            return
        _, x, y = c.boxes[near[0][1]]
        c.got.clear()
        fly(c, x, y)
        c.send('CollectBoxRequest', itemHash=near[0][1], boxPosX=x, boxPosY=y, shipPosX=int(x), shipPosY=int(y))
        end = time.time() + near[0][0] / 250 + 3
        while time.time() < end and 'Stellar Coins' not in str(c.got):
            p.settle(0.5)
            c.send('CollectBoxRequest', itemHash=near[0][1], boxPosX=x, boxPosY=y, shipPosX=int(x), shipPosY=int(y))
        p.settle(1)
        c.boxes.pop(near[0][1], None)
        G.note(p, note, who)

    def fight(names, sec, note):
        end, aim, at = time.time() + sec, None, 0
        while time.time() < end and (aim is None or aim in main.foes):
            t = [aim] if aim in main.foes else [i for i, n in main.foes.items() if re.search(names, n)]
            if t and time.time() > at + 3:
                aim, at = t[0], time.time()
                main.send('ShipSelectRequest', targetId=aim)
                main.send('AttackLaserRequest', targetId=aim)
            p.settle(0.4)
        p.settle(2)
        G.note(p, note, 'main')
        p.steps[-1][1].sort(key=str)

    p.do('main', 'StrikeAndExitInfoRequest', 'the window')
    p.do('main', 'ExchangeShopRequest', 'the shop', eventName='StrikeAndExit', action=0)
    p.do('main', 'ExchangeShopRequest', 'a purchase', eventName='StrikeAndExit', action=1, eId=2)
    p.do('main', 'ExchangeShopRequest', 'too dear', eventName='StrikeAndExit', action=1, eId=1)
    p.do('main', 'ExchangeShopRequest', 'without Vanguard', eventName='StrikeAndExitVIP', action=1, eId=1)
    for c in p.clients.values():
        fly(c, *c.portals[PORTAL])
    p.settle(8)
    p.steps.append(('the portals', [c.portals[PORTAL] for c in p.clients.values()]))
    p.do('extra', 'JumpRequest', 'level 12')
    main.got.clear(), guest.got.clear()
    main.send('JumpRequest')
    guest.send('JumpRequest')
    G.until(p, 'main', 'ShipInitializationCommand', 8)
    G.until(p, 'guest', 'ShipInitializationCommand', 3)
    guest.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
    ready('main', 'the session begins')
    hud('main', 'the first wave')
    p.steps.append(('main: boxes in sight', bool(main.boxes)))
    G.note(p, 'the session begins', 'guest')
    take('guest', 'SAE_SMALL_BOX', 'a box of the wave')
    fly(guest, guest.at[0], -2500 if guest.at[1] < 6500 else 15600)         # out of the map before the zone opens
    fight('Interceptor|Barracuda|Saboteur', 25, 'an alien')
    take('main', 'SAE_MEDIUM_BOX', "the alien's box")
    G.until(p, 'guest', 'KillScreenPostCommand', 30)
    guest.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 13})
    p.settle(1)
    G.note(p, 'destroyed, the repair asked too early', 'guest')
    G.until(p, 'guest', 'KillScreenUpdateCommand', 9)
    G.note(p, 'the repair opens', 'guest')
    guest.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 13})
    arrive('guest', 'back on the map')
    p.steps[-1][1].sort(key=str)
    hud('guest', 'after the repair')
    fight('Battleray', 40, 'the Deadly Battleray')
    hud('main', 'the treasure holder')
    end = time.time() + 30
    while time.time() < end and not getattr(main, 'hint', None) and not getattr(main, 'count', None):
        p.settle(0.5)
    if getattr(main, 'hint', None):
        d, side = main.hint
        a = math.radians(SIDES.index(side) * 45)
        fly(main, max(300, main.at[0] + math.cos(a) * (d - 7000) * 1.3), max(300, main.at[1] - math.sin(a) * (d - 7000) * 1.3))
    G.until(p, 'main', 'ShipInitializationCommand', 35)
    ready('main', 'evacuated')
    p.steps.append(('main: the zone', (getattr(main, 'zone', None), getattr(main, 'count', None))))
    p.do('main', 'StrikeAndExitInfoRequest', 'the week')


def side(kind, *a):
    steps = A.run_side(shorten, kind, *a, file='major_content.json')
    same = lambda l: re.sub(r'at \(-?\d+,-?\d+\)|spawned \(\d+,\d+\)|zones \[.*', 'there', l)
    steps[-1] = (steps[-1][0], [same(l) for l in steps[-1][1] if 'collected box' not in l])
    if os.environ.get('MODE_DUMP'):                                         # to read what both sides received
        json.dump(steps, open('%s.%s' % (os.environ['MODE_DUMP'], kind), 'w'), indent=1)
    return steps


C.side = side
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
