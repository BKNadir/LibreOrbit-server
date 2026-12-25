"""Compares Kristallon Apotheosis (apotheosis.py) on both servers with the pilots of clan_diff: main destroys the collection's aliens on 1-2 up to
the target, goes to 1-1, enters through the portal, sees every attack of Emperor Kristallon and destroys it, then the map closes; the guest is
destroyed by the Emperor, is repaired at home, takes the fight up again and sees it escape; the extra save comes with last week's ranking and no
fight. Short delays and weak aliens in a copy of the data (about 9 minutes).

Usage (Linux): python3 -I apotheosis_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, json, math, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('boss', os.path.join(HERE, 'boss_compare.py'))
B = importlib.util.module_from_spec(spec)
spec.loader.exec_module(B)
A, G, C = B.A, B.G, B.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'kristallon_apotheosis'
C.SHOWN = re.compile(r'^MessageCommand|^Apotheosis|^KillScreen|^Jump[Gg]ate|^JumpInit|^JumpTo|^ShipInitialization|^ShipCreate|^ShipDestroyed'
                     r'|^VisualModifier|^AddBox|^AttackHit|^HitpointInfo|^AttributeSkill')
C.TEXT = re.compile(r'^0\|LM\|ST\|(?!URI\||EP\||HON\||CRE\|)|^0\|A\|C?STM\||^0\|A\|BKAPO')
C.LOGGED = r'panic|Traceback|error|Apotheosis|jump started|repair'
PORTAL, MAP = 151900097, 469                                    # 510 is half as large: the pilot arrives in its radiation
B.MAP, B.NAMES = MAP, ('Emperor',)
GATE = {2: (2000, 2000), 6: (18500, 2000)}                       # to X-1


def shorten(d):
    a = d['kristallon_apotheosis']
    a.update(map=MAP, target_points=30, renew_sec=2, cooldown_sec=12, combat_sec=300, closing_sec=8)
    a['collecting'] = {'X-2': [['79', 10, 60]]}
    a['power'] = {'X-2': 0.0001}
    a['boss'].update(hp=5000, shield=3000, damage=10, speed=200)
    a['attacks']['rift'].update(interval_sec=6, damage_max_hp_ratio=0.005)
    a['attacks']['ice'].update(interval_sec=7, damage_max_hp_ratio=0.005)
    a['attacks']['radiation'].update(interval_sec=8, warning_sec=3, damage_max_hp_ratio=0.005)


def setup(main, extra, guest):
    now = time.time()
    t = time.localtime(now)
    week = time.strftime('%G-W%V', t)
    for d in (main, extra, guest):
        d['other_items'] = {}
    open_ = now - now % 7200
    base = dict(week=week, level=1, defeats=0, participation=0, last_hit=0, damage=0, windowed=open_, points=0, state='collecting')
    here = 2 if main['pilot']['factionId'] == 1 else 6
    main['position'].update(mapId=here, x={2: 4500, 6: 16000}[here], y=4000)
    main['apotheosis'] = dict(base)
    main['ship'].update(hitPoints=60000, shield=0)
    home = B.HOME[guest['pilot']['factionId']]
    guest['position'].update(mapId=home[0], x=home[1], y=home[2])
    guest['apotheosis'] = dict(base, level=3, state='boss', points=1000, boss_start=now)
    guest['ship'].update(hitPoints=200, shield=0)
    extra['position'].update(mapId=13, x=10000, y=6000)
    extra['apotheosis'] = dict(base, week='2026-W01', defeats=3, state='finished')


def keep(self, name, f):
    if name == 'ShipCreateCommand':
        self.__dict__.setdefault('spots', {})[f['userId']] = (f['x'], f['y'])
        if 'npc' in f and f['userName'] and self.__dict__.get('map', None) != MAP:
            self.__dict__.setdefault('models', set()).add((f['userName'], str(f.get('typeId', f.get('shipType')))))
    if name == 'VisualModifierCommand' and f['modifier'] == 159 and f['additionalAttribute']:
        self.boss_at = [int(n) for n in f['additionalAttribute'].split('|')[:2]]             # the rift starts where the Emperor is
    if name == 'VisualModifierCommand' and f['modifier'] == 160:
        f['userId'], f['additionalAttribute'] = 0, re.sub(r'\d+', 'N', f['additionalAttribute'])
        self.__dict__.setdefault('seen', set()).add('arrow %s' % f['additionalAttribute'])
        return True
    if name == 'ApotheosisProgressCommand':
        f['remainingSeconds'] //= 600
        f['timeToEventEndSeconds'] = f['timeToEventEndSeconds'] > 0
        f['hpPercent'] = f['hpPercent'] == 100
        for r in f['weeklyRanking']:
            r['damage'] = r['damage'] > 0
    if name == 'AttributeSkillShieldUpdateCommand':
        return True
    if name == 'MessageCommand' and 'arrives in' in str(f):
        f.clear()
        f['text'] = 'arrives'
    if name == 'MessageCommand' and 'Radiation surge' in str(f):  # how many depends on the length of the fight
        if getattr(self, 'surge', False):
            return True
        self.surge = True
    if name == 'LegacyModule' and self.__dict__.get('map') == MAP and re.search(r'LOT\|(equipment|resource_coll|ammunition_(slug|spool))', f['message']):
        f['message'] = 'the reward drawn for the defeat'
    return B.keep(self, name, f)


def script(p, uids):
    main, guest, extra = (p.clients[w] for w in ('main', 'guest', 'extra'))
    for who, c in p.clients.items():
        c.who, c.foes, c.seen = who, c.__dict__.get('foes', {}), set()

    def fly(c, x, y):
        c.send('MoveRequest', targetX=int(x), targetY=int(y), positionX=int(c.at[0]), positionY=int(c.at[1]))
        sec = math.hypot(x - c.at[0], y - c.at[1]) / 250
        c.at = (x, y)
        return sec

    def told(note, who):
        G.note(p, note, who)
        p.steps[-1][1].sort(key=str)
        print(time.strftime('%X'), who, note, len(p.steps[-1][1]), file=sys.stderr, flush=True)

    def ready(who, note, sec=2, gates=False):
        c = p.clients[who]
        c.foes.clear()
        c.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
        if gates:                                                   # a loaded machine sends the new map's portals late
            G.until(p, who, 'JumpgateCreateCommand', 15)
        p.settle(sec)
        told(note, who)

    def shoot(c, sec, done, chase=False):
        end, aim, at = time.time() + sec, None, 0
        while time.time() < end and not done():
            t = sorted(i for i, n in c.foes.items() if ('Kristallon' in n))
            if chase:
                t.sort(key=lambda i: math.dist(c.spots.get(i, (0, 0)), c.at))
            if t and (aim not in t or time.time() > at + 6):
                aim, at = t[0], time.time()
                if chase:
                    fly(c, *c.spots[aim])
                c.send('ShipSelectRequest', targetId=aim)
                c.send('AttackLaserRequest', targetId=aim)
            p.settle(0.4)
        c.send('AttackAbortLaserRequest')

    def hunt(sec, done, fire=True):
        """Main stays beside the Emperor, which flies about, and fires at it."""
        end, near, at = time.time() + sec, None, 0
        while time.time() < end and not done():
            if getattr(main, 'boss_at', near) != near:
                near = main.boss_at
                fly(main, near[0], near[1] + 150)
            t = [i for i, n in main.foes.items() if 'Emperor' in n]
            if fire and t and time.time() > at + 4:
                at = time.time()
                main.send('ShipSelectRequest', targetId=t[0])
                main.send('AttackLaserRequest', targetId=t[0])
            p.settle(0.4)

    def enter(c):
        p.settle(min(fly(c, *c.portals[PORTAL]), 75) + 1)
        c.got.clear()
        c.send('JumpRequest')
        G.until(p, c.who, 'ShipInitializationCommand', 8)

    told('last week', 'extra')
    for who in ('main', 'guest', 'extra'):
        p.do(who, 'ApotheosisProgressRequest', 'the window')
    p.steps.append(('extra: no portal', PORTAL in extra.portals))
    enter(guest)
    ready('guest', 'the wait', 3, gates=True)
    fly(guest, 10500, 6200)
    shoot(main, 60, lambda: 'start_portal' in str(main.got), chase=True)
    p.settle(1)
    main.got = [m for m in main.got if 'pothe' in str(m)]
    told('the target', 'main')
    G.until(p, 'guest', 'KillScreenPostCommand', 25)
    told('destroyed', 'guest')
    p.steps.append(('main: the aliens', sorted(m for m in main.models if 'Kristallon' in m[0])))
    p.do('main', 'ApotheosisProgressRequest', 'the window')
    guest.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 1})
    G.until(p, 'guest', 'ShipInitializationCommand', 8)
    ready('guest', 'repaired at home', gates=True)
    # to X-1 through the jump gate
    p.settle(min(fly(main, *GATE[main.map]), 60) + 1)
    main.got.clear()
    main.send('JumpRequest')
    G.until(p, 'main', 'ShipInitializationCommand', 8)
    ready('main', 'on X-1', gates=True)
    enter(main)
    ready('main', 'the wait', 3, gates=True)
    fly(main, 10500, 6200)
    enter(guest)
    ready('guest', 'the fight goes on', 3, gates=True)
    fly(guest, 10500, 12500)
    hunt(30, lambda: main.foes)
    told('the Emperor', 'main')
    hunt(100, lambda: 'phase 3' in str(main.got))
    main.send('AttackAbortLaserRequest')
    hunt(16, lambda: False, False)
    p.steps.append(('main: what was seen', sorted(x for x in main.seen if not x.endswith('of []'))))
    hunt(90, lambda: 'completed' in str(main.got))
    p.settle(1)
    told('destroyed it', 'main')
    p.do('main', 'ApotheosisProgressRequest', 'the window')
    G.until(p, 'main', 'ShipInitializationCommand', 14)
    ready('main', 'the map closed', gates=True)
    G.until(p, 'guest', 'ShipInitializationCommand', 330)
    ready('guest', 'the Emperor escaped', gates=True)
    for name, f in p.steps[-1][1]:                                  # whether the last attack hit is chance
        if name == 'ShipInitializationCommand':
            f.pop('hitPoints')
    p.do('guest', 'ApotheosisProgressRequest', 'the window')


def side(kind, *a):
    steps = A.run_side(shorten, kind, *a, file='major_content.json')
    same = lambda l: re.sub(r'at \(-?\d+,-?\d+\)|power [\d.]+, HP \d+ \+ \d+|defeat reward \S+ x\d+', 'there', l)
    steps[-1] = (steps[-1][0], [same(l) for l in steps[-1][1]])
    if os.environ.get('MODE_DUMP'):                                         # to read what both sides received
        json.dump(steps, open('%s.%s' % (os.environ['MODE_DUMP'], kind), 'w'), indent=1)
    return steps


C.side = side
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
