"""Writes crates/lo-bots/tests/data/activities.json: what the pilots of OpenOrbit's bot/ do besides hunting (galaxy_gates, modes, events, palladium,
blacklight, the quests of goals/quest), step by step on drawn pilots, over a year of the event calendar.

Usage: TZ=Europe/Paris python3 -I gen_activities.py <OpenOrbit> [--full] > activities.json    (--full: the whole record after every step)"""
import copy, json, os, random, sys, tempfile

sys.dont_write_bytecode = True
os.environ['OO_LOG_DIR'] = os.environ['TMPDIR'] = tempfile.mkdtemp()
sys.path.insert(0, os.path.join(os.path.abspath(sys.argv[1]), 'server'))
import time
T = [1790000000.0]
_local, _strf = time.localtime, time.strftime
time.time = lambda: T[0]
time.localtime = lambda t=None: _local(T[0] if t is None else t)
time.strftime = lambda f, t=None: _strf(f, time.localtime() if t is None else t)
import event_gate, fiesta, invasion      # the last two add their gates to the first
import game_data as DATA
import bot.catalog as K, bot.game_settings as GS, bot.personality as PS, bot.playstyle as PL, bot.state as ST
import bot.galaxy_gates as GG, bot.modes as MD, bot.events as EV, bot.palladium as PD, bot.blacklight as BLK, bot.weapons as WP
from bot.goals import quest as QU, mode_run as MR

FULL = '--full' in sys.argv
r = random.Random('activities')
NOW = [None]
for _f in ('random', 'choice', 'choices', 'uniform', 'randint', 'shuffle', 'sample', 'randrange'):      # what draws from the module draws from the pilot
    setattr(random, _f, lambda *a, _f=_f, **k: getattr(NOW[0].r, _f)(*a, **k))
I = K.ITEMS
PACKS = [None, None, {'profile': 'hard'}, {'profile': 'fast'}, {'profile': 'special', 'values': {'shop_price': 0.25, 'uridium': 2}}]
LEVEL_EP = dict(DATA.load('levels.json')['levels'])
TICKETS = [GG.ENERGY, MD.PVE['astral']['cpu'], MD.PVE['ebl']['cpu'], MD.PVE['voyagers']['token'], MD.PVE['trinity']['token'], MD.PVE['echoes']['ticket'],
           MD.BIG_CONTENT['mimesis']['key'], 'resource_battle-pass-key', PD.LOOT, 'resource_echo-key-green',
           *sorted({g['rule']['cpu'] for g in event_gate.GATES.values() if g.get('rule', {}).get('cpu')})]
OPS = 'wait wait wait mode mode mode spin generator gate gate pass season events events drop passive palladium trade blacklight quest quest quest advance advance visit map'.split()
few = lambda table, n, most: {l: r.randint(1, most) for l in r.sample(sorted(table), min(n, len(table)))}


class Y:                                    # what these functions ask of the manager
    mode = 'normal'

    def __init__(self): self.on_map = {}
    def speed(self, b): return 1.0
    def npc_killed(self, b, tip, n=1):
        uid = K.NPC['types'].get(tip, {}).get('npc_id')
        if uid is not None and b.k.get('quest'):
            QU.advance(b, QU.KILL_NPC, n=n, npc_id=uid, game_map=b.game_map, y=self)


y = Y()


def pilot(x, n):
    k = dict(x, no=n + 1)
    if n % 5:
        rich = r.choice([0, 1, 2, 2])
        g = K.new_gear()
        g.update(ship=r.choice(sorted(K.ships())), laser=few(I['lasers'], 3, 15), shield=few(I['shield_generators'], 2, 8),
                 speed=few(I['speed_generators'], 2, 5), drone=few(I['drones'], r.randint(0, 3), 6))
        if rich == 2:                        # strong enough for the gates
            g.update(laser={'equipment_weapon_laser_lf-4': 47}, shield={'equipment_generator_shield_sg3n-b02': 40}, drone={'drone_iris': 8},
                     ship=r.choice(['ship_goliath', 'ship_vengeance', 'ship_citadel']))
        ep = LEVEL_EP[r.randint(6 if rich < 2 else 16, 24)]
        k.update(gear=g, ep=ep, level=ST.PF.level_for(ep), credits=[20000, 4 * 10 ** 6, 9 * 10 ** 8][rich], uridium=[500, 150000, 6 * 10 ** 6][rich],
                 stock={**few(I['laser_ammo'], 4, 9000), **few(TICKETS, 12, 30)}, cargo={'8': r.choice([0, 40, 900])},
                 gate={'part': few(GG.GATES, 4, 20), 'built': r.sample(sorted(GG.GATES), r.randint(0, 6)), 'multiplier': r.randint(0, 5), 'kronos': r.randint(0, 20)})
    return k


def step(b):
    op = r.choice(OPS)
    a = said = None
    now = T[0]
    if op == 'wait':
        a = r.choice([700, 4000, 40000, 90000, 700000, 'evening', 'evening'])
        T[0] += a if a != 'evening' else (20.08 * 3600 - _local(T[0]).tm_hour * 3600 - _local(T[0]).tm_min * 60) % 86400 + 86400 * r.randint(0, 9)
    elif op == 'mode':
        c = MD.candidates(b, now)
        m = max(c, key=lambda m: MD.value(b, m)) if c else None
        best = m and m.uid
        if m is not None:
            weak = [m for m in MD.modes() if getattr(m, 'rule', {}).get('max_level', 0) is not None and m.is_open(now) and m.can_enter(b, now) and m.affordable(b)]      # those it would not choose too
            m = r.choice([next((m for m in weak if m.uid == u), c[0]) for u in ('low', 'mimesis', 'vog', 'ebl', 'astral')] + weak)
            a = m.uid
        if m is not None and m.cost(b):
            ul, top, sec, reward = MD.run(b, m, b.r)
            T[0] += sec
            MR.settle(b, dict(mod=m.uid, ul=ul, top=top, duration=sec, reward=reward), y)
            said = [best, ul, top, sec]
        else:
            said = best
    elif op == 'spin':
        a = [r.choice(GG.ORDER), r.choice([1, 10, 100])]; said = GG.draw(b, *a)
    elif op == 'generator':
        said = [GG.target_gate(b), GG.generator(b)]
    elif op == 'gate':
        g = GG.can_run(b); said = [g]
        g = a = r.choice(GG.state(b)['built'] or [None])
        if g:
            said += GG.run_result(b, g, b.r)
            GG.state(b)['built'].remove(g); GG.state(b)['part'].pop(g, None)
            if g == 'kronos':
                GG.state(b)['kronos'] = 0
            GG.grant_reward(b, g, y.speed(b)); GG.record_duration(b.k, g, said[2])
    elif op == 'pass':
        a = r.choice([60, 3000, 30000]); EV.battle_pass(b, a)
    elif op == 'season':
        a = r.choice([60, 40000, 400000]); EV.season_pass(b, a)
    elif op == 'events':
        a = [r.choice([5, 60, 900]), r.choice([100, 5000]), r.choice([0, 2, 30])]; y.on_map = {b.game_map: range(a[2])}; EV.abstract(b, a[0], y, a[1])
        said = sorted(EV.event_types(b, b.game_map))
    elif op == 'drop':
        a = r.choice(sorted(t for t in K.NPC['types'] if t.startswith('event_')) + ['84', '79']); EV.drop(b, b.game_map, a)
    elif op == 'passive':
        MD.passive(b, now)
    elif op == 'palladium':
        a = r.choice([0.01, 0.3, 2]); b.k['map'] = r.choice([91, 93, 91, 93, 5]); PD.collect(b, a, y)
        said = [PD.wants(b), PD.collecting(b), PD.pull(b), PD.held(b), PD.value_u(b), PD.trade_due(b)]
    elif op == 'trade':
        said = PD.trade(b)
    elif op == 'blacklight':
        a = r.randint(1, 8); j = BLK.judged(b, a); said = [BLK.factor(b.k['gear']), BLK.ready(b), j['targets'], j['deaths_per_hour'], BLK.entry_level(b)]
    elif op == 'quest':
        c = QU.eligible(b); said = [q for q, _ in c]
        if c and not b.k.get('quest'):
            a = r.choice(c[:12])[0]; b.k['quest'] = dict(id=a, conditions={})
        s = QU.next_up(b); said = [said, s and [str(s[0]['id']), s[1]]]
    elif op == 'advance':
        s = QU.next_up(b)
        if s:
            c, maps = s
            if maps and r.random() < 0.8:
                b.k['map'] = r.choice(maps)
            a = [b.k['map'], c['type'], r.choice([1, 5, 400]), r.choice(c['matches']) if c['type'] in (QU.KILL_NPC, QU.COLLECT_LOOT) else None]
            said = QU.advance(b, c['type'], n=a[2], npc_id=a[3], loot=a[3], game_map=b.game_map, y=y)
    elif op == 'visit':
        said = QU.advance(b, QU.VISIT_MAP, game_map=b.game_map, y=y)
    elif op == 'map':
        ev = [m for m in K.MAPS if any(s.get('alien_spawns') for _, s in EV.sections(m))]
        a = r.choice(ev or K.MAPS); b.k['map'] = a
    return op, a, said


def digest(b):
    k = b.k
    return copy.deepcopy(b.save()) if FULL else [k['credits'], k['uridium'], k['ep'], sum(k['stock'].values()), sum(k['cargo'].values()), b.events[-1:]]


out = {'start': T[0], 'pilots': []}
for n, x in enumerate(PS.generate_roster(seed='activities', count=48)):
    k = pilot(x, n)
    first = copy.deepcopy(k)
    begin = T[0]
    b = NOW[0] = ST.Bot(k)
    b.hour = lambda: T[0]
    b.game_settings = GS.Profile(PACKS[n % len(PACKS)])
    b.permission = {} if n % 6 else {r.choice(['gate', 'modes', 'shop', 'event', 'group', 'cargo', 'booty']): False}
    PL.state(b)
    steps = []
    for _ in range(70):
        op, a, said = step(b)
        steps.append([op, a, T[0], said, digest(b), b.k['map']])
    out['pilots'].append(dict(k=first, pack=PACKS[n % len(PACKS)], permission=b.permission, begin=begin, steps=steps, end=copy.deepcopy(b.save())))
print(json.dumps(out, separators=(',', ':')))
