"""Compares the World Boss (world_boss.py) on both servers with the pilots of clan_diff: main reads the window, enters through the portal, takes a
Dreadfyre Box in the preparation, brings the four Guardians down, sees every attack of the Fortress and destroys it (tiers, progress, last hit, rank),
then the map closes; the guest is destroyed by the Fortress, is repaired at home, takes the battle up again and sees the Fortress escape; the extra
save already fought in this window. Short delays and weak aliens in a copy of the data (about 200 s).

Usage (Linux): python3 -I boss_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, json, math, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'world_boss'
C.SHOWN = re.compile(r'^MessageCommand|^PublicWorldBoss|^KillScreen|^Jump[Gg]ate|^JumpInit|^JumpTo|^ShipInitialization|^ShipCreate|^ShipDestroyed'
                     r'|^VisualModifier|^AddBox|^AddMine|^Map(Add|Remove)POI|^AttributeCurrency|^AttackHit|^HitpointInfo|^AttributeSkill')
C.TEXT = re.compile(r'^0\|LM\|ST\|(?!URI\||EP\||HON\||CRE\|)|^0\|A\|C?STM\|(?!kristallon)|^0\|v\|')
C.LOGGED = r'panic|Traceback|error|World Boss|jump started|repair'
G.SET.update(session_always_open=True, drop=1, npc_hp=1, npc_damage=1, npc_aggression=0)
PORTAL, MAP = 151900093, 482
HOME = {1: (1, 4700, 1800), 2: (5, 16300, 1800)}
MIDDLE = (10500, 6550)
BOX = 'DREADFYRE_HARBINGER_BOX'
NAMES = ('Fortress', 'Guardian', 'Harbinger')


def shorten(d):
    """The Fortress comes soon, everything happens near the middle; the Harbingers fall at once and always leave a box."""
    b = d['world_boss']
    b.update(prep_sec=22, boss_sec=150, closing_sec=8, guardian_distance=380, harbinger_prep=3, box_chance=1)
    b['npcs']['dreadfyre_fortress'].update(orbit_radius=300, hp=1700, shield=800)
    b['npcs']['dreadfyre_guardian'].update(hp=300, shield=0)
    b['npcs']['dreadfyre_harbinger'].update(hp=100, shield=0, damage=0, speed=2500, notice_distance=99999)
    b['fortress_laser'].update(damage=2500, range=1500)
    b['attacks']['guided'].update(repeat_sec=5)
    b['attacks']['collision'].update(damage_max_hp_ratio=0.01)
    for k in ('radiation', 'laser'):
        b['attacks'][k].update(damage_max_hp_ratio=0.1)
    b['box'].update(buffs=['improvement'], lifetime_sec=600)
    b['healing_beacon'].update(radius=500)


def setup(main, extra, guest):
    for d in (main, extra, guest):
        home = HOME[d['pilot']['factionId']]
        d['position'].update(mapId=home[0], x=home[1], y=home[2])
        d['other_items'] = {}
        d['world_boss'] = {}
    now = time.time()
    extra['world_boss'] = {'day': time.strftime('%Y-%m-%d'), 'claimed': {'1': 2}, 'total': 1000, 'tier': 3, 'h_ref': 10 ** 6, 'done_end': now + 3600}
    main['ship'].update(hitPoints=60000, shield=0)
    guest['ship'].update(hitPoints=3000, shield=0)


def keep(self, name, f):
    seen = self.__dict__.setdefault('seen', set())
    foes = self.__dict__.setdefault('foes', {})
    if name == 'ShipInitializationCommand':
        self.at = (f['x'], f['y'])
        if f['mapId'] != getattr(self, 'map', None):              # said again on the same map when the level goes up
            foes.clear()
            self.__dict__.setdefault('boxes', {}).clear()
        self.map = f['mapId']
        f['hitPoints'] = f['hitPoints'] == f['hitMax']
        if f['mapId'] == MAP:                                    # a random place, the hull in the middle of the fight
            f['x'] = f['y'] = f['hitPoints'] = 0
    if name == 'AddBoxCommand':
        self.__dict__.setdefault('boxes', {})[f['hash']] = (f['boxType'], f['x'], f['y'])
        return True
    if name == 'AddMineCommand':
        self.mines = getattr(self, 'mines', 0) + 1
        return True
    if name == 'ShipCreateCommand':
        if f.get('npc') and f['userName']:
            foes[f['userId']] = f['userName']
        return True
    if name == 'ShipDestroyedCommand':
        foes.pop(f['destroyedUserId'], None)
        return True
    if name == 'VisualModifierCommand':                          # when each attack comes depends on the fight: only which ones came
        who = [n for n in NAMES if n in foes.get(f['userId'], '')]
        if not who:                                              # not in view yet: said again when it comes
            return True
        seen.add('look %d of %s: %s' % (f['modifier'], who, re.sub(r'-?\d+', 'N', f['additionalAttribute'])))
        return True
    if name == 'AttackHitCommand':
        self.__dict__.setdefault('hull', {})[f['victimId']] = f['victimHitpoints']
        if f['attackerId'] in foes and f['damage']:
            who = [n for n in NAMES if n in foes[f['attackerId']]]
            seen.add('hit %d of %s' % (f['attackType']['attackTypeValue'], who))
        return True
    if name == 'HitpointInfoCommand':
        seen.add('hull')
        return True
    if name.startswith('PublicWorldBossInfo'):
        f['timeToEventEndSeconds'] //= 1000
        for k in ('currHealth', 'maxHealth'):                    # the pilot's strength is measured with random shots
            f[k] = f[k] if self.who == 'extra' else f[k] > 1
        f['timeToNextRaidSeconds'] = 0
    if name == 'PublicWorldBossRaidCommand':
        for r in f['raidlist']:
            r['currDamage'] = r['currDamage'] > 0
            r['maxDamage'] = r['maxDamage'] if self.who == 'extra' else r['maxDamage'] > 1
    if name == 'LegacyModule' and f['message'].startswith('0|v|'):
        seen.add('a rocket')
        return True
    if name == 'LegacyModule' and 'half_health' in f['message']:
        self.half = True
    return A.keep(self, name, f)


def script(p, uids):
    main, guest, extra = (p.clients[w] for w in ('main', 'guest', 'extra'))
    for who, c in p.clients.items():
        c.who, c.foes, c.boxes, c.seen = who, {}, {}, set()

    def fly(c, x, y):
        c.send('MoveRequest', targetX=int(x), targetY=int(y), positionX=int(c.at[0]), positionY=int(c.at[1]))
        sec = math.hypot(x - c.at[0], y - c.at[1]) / 250
        c.at = (x, y)
        return sec

    def ready(who, note, sec=2):
        c = p.clients[who]
        c.foes.clear()
        c.boxes.clear()
        c.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
        p.settle(sec)
        told(note, who)

    def told(note, who):
        G.note(p, note, who)
        p.steps[-1][1].sort(key=str)

    def saw(who, note):
        c = p.clients[who]
        p.steps.append(('%s: what was seen, %s' % (who, note), sorted(c.seen)))
        c.seen.clear()

    def foe(c, name):
        """The aliens of this kind; OpenOrbit leaves the Fortress it measures the pilot's strength with on the screen: the last one is real."""
        found = sorted(i for i, n in c.foes.items() if name in n)
        return found[-1:] if name == 'Fortress' else found

    def shoot(name, sec, done):
        """Fires at these aliens one after the other until `done`."""
        end, aim, at, hull = time.time() + sec, None, 0, main.__dict__.setdefault('hull', {})
        hull.clear()
        while time.time() < end and not done():
            t = [i for i in foe(main, name) if hull.get(i) != 1]
            if t and (aim not in t or time.time() > at + 4):
                aim, at = t[0], time.time()
                main.send('ShipSelectRequest', targetId=aim)
                main.send('AttackLaserRequest', targetId=aim)
            p.settle(0.3)
        main.send('AttackAbortLaserRequest')

    for c in p.clients.values():
        p.do(c.who, 'PublicWorldBossRequest', 'the window')
        p.settle(0.5)
        told('the window, later', c.who)
    p.settle(max(fly(c, *c.portals[PORTAL]) for c in p.clients.values()))
    p.steps.append(('the portals', [c.portals[PORTAL] for c in p.clients.values()]))
    for c in p.clients.values():
        c.got.clear()
        c.send('JumpRequest')
    G.until(p, 'main', 'ShipInitializationCommand', 8)
    for c in (guest, extra):
        c.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
    main.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
    G.until(p, 'extra', 'MessageCommand', 5)
    told('already fought', 'extra')
    for who in ('main', 'guest'):
        G.until(p, who, 'MapAddPOICommand', 5)
    told('the battle opens', 'main')
    told('the battle opens', 'guest')
    fly(main, *MIDDLE)
    fly(guest, MIDDLE[0], MIDDLE[1] + 850)
    shoot('Harbinger', 12, lambda: main.boxes)
    p.steps.append(('main: a box', sorted({b[0] for b in main.boxes.values()})))
    if main.boxes:
        h, (_, x, y) = sorted(main.boxes.items())[0]
        sec = fly(main, x, y)
        end = time.time() + min(sec + 3, 14)
        while time.time() < end and 'Dreadfyre Box' not in str(main.got):
            main.send('CollectBoxRequest', itemHash=h, boxPosX=x, boxPosY=y, shipPosX=int(x), shipPosY=int(y))
            p.settle(0.7)
        fly(main, *MIDDLE)
    told('the box', 'main')
    G.until(p, 'extra', 'ShipInitializationCommand', 6)
    ready('extra', 'sent home', 3)
    end = time.time() + 20
    while time.time() < end and len(foe(main, 'Guardian')) < 4:
        p.settle(0.4)
    told('the Fortress is there', 'main')
    began = time.time()
    shoot('Guardian', 25, lambda: 'vulnerable' in str(main.got))
    told('the four Guardians', 'main')
    G.until(p, 'guest', 'KillScreenPostCommand', 15)
    told('destroyed', 'guest')
    guest.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 1})
    G.until(p, 'guest', 'ShipInitializationCommand', 8)
    ready('guest', 'repaired at home')
    guest.seen.clear()
    sec = fly(guest, *guest.portals[PORTAL])
    p.settle(min(sec, 14) + 1)
    guest.got.clear()
    guest.send('JumpRequest')
    G.until(p, 'guest', 'ShipInitializationCommand', 8)
    ready('guest', 'the battle goes on')
    fly(guest, *MIDDLE)
    while time.time() < began + 50 and not any('look 122' in s and '(' in s for s in main.seen):
        p.settle(0.5)
    p.settle(1.5)
    told('a Guardian comes back', 'main')
    shoot('Fortress', 35, lambda: getattr(main, 'half', False))
    p.settle(9)
    told('half of the Fortress', 'main')
    shoot('Fortress', 35, lambda: 'for the last time' in str(main.got))
    shoot('Guardian', 20, lambda: not foe(main, 'Guardian'))
    shoot('Fortress', 25, lambda: 'boss_killed' in str(main.got))
    p.settle(1)
    told('the Fortress is destroyed', 'main')
    saw('main', 'the attacks')
    p.steps.append(('main: mines', getattr(main, 'mines', 0) // 24))
    p.do('main', 'PublicWorldBossRequest', 'the window')
    p.settle(0.5)
    told('the window, later', 'main')
    G.until(p, 'main', 'ShipInitializationCommand', 14)
    ready('main', 'the map closed')
    G.until(p, 'guest', 'ShipInitializationCommand', 75)
    ready('guest', 'the Fortress escaped')


def side(kind, *a):
    steps = A.run_side(shorten, kind, *a, file='major_content.json')
    if os.environ.get('MODE_DUMP'):
        print(kind, [l for l in steps[-1][1] if 'power' in l], file=sys.stderr)
    same = lambda l: re.sub(r'at \(-?\d+,-?\d+\)|spawned \(\d+,\d+\)|power [\d.]+, HP \d+ \+ \d+|Fortress %\d+', 'there', l)
    steps[-1] = (steps[-1][0], [same(l) for l in steps[-1][1] if 'collected box' not in l])
    if os.environ.get('MODE_DUMP'):                                         # to read what both sides received
        json.dump(steps, open('%s.%s' % (os.environ['MODE_DUMP'], kind), 'w'), indent=1)
    return steps


C.side = side
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
