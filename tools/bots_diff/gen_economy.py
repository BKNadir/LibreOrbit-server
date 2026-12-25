"""Writes crates/lo-bots/tests/data/economy.json: what the pilots of OpenOrbit's bot/ do with their money and their loot (weapons, extras,
modules, particles, progression, lab, skylab, technology, loot, builds, appearance, pet, goals/shopping), step by step on drawn pilots.

Usage: python3 -I gen_economy.py <OpenOrbit> [--full] > economy.json    (--full: the whole record after every step, to look for a difference)"""
import copy, json, os, random, sys, tempfile

sys.dont_write_bytecode = True
os.environ['OO_LOG_DIR'] = os.environ['TMPDIR'] = tempfile.mkdtemp()
sys.path.insert(0, os.path.join(os.path.abspath(sys.argv[1]), 'server'))
import bot.catalog as K, bot.game_settings as GS, bot.personality as PS, bot.playstyle as PL, bot.state as ST
import bot.weapons as WP, bot.extras as EX, bot.modules as MO, bot.particles as PT, bot.progression as PG, bot.lab as LB, bot.skylab as SK
import bot.technology as TECH, bot.loot as LT, bot.builds as BD, bot.appearance as AP, bot.pet as BP
import bot.goals.shopping as SH

FULL = '--full' in sys.argv
r = random.Random('economy')
T = [1790000000.0]
ST.time.time = lambda: T[0]
NOW = [None]
for _f in ('random', 'choice', 'choices', 'uniform', 'randint', 'shuffle', 'sample', 'randrange'):      # what draws from the module draws from the pilot
    setattr(random, _f, lambda *a, _f=_f, **k: getattr(NOW[0].r, _f)(*a, **k))
I = K.ITEMS
PACKS = [None, None, {'profile': 'hard'}, {'profile': 'fast'}, {'profile': 'special', 'values': {'shop_price': 0.25, 'uridium': 2}}]
LOOT = sorted(I['lasers']) + sorted(I['shield_generators']) + sorted(I['speed_generators']) + sorted(I['drones']) * 3 + sorted(I['extras']) * 2 + \
    sorted(I['repair_robots']) + sorted(PT.CANNONS) + sorted(PT.BREAKERS) + sorted(PT.DRIVES) * 2 + sorted(PT.LENSES) * 3 + sorted(MO.SM.M) + \
    sorted(MO.QF.TYPES) * 3 + sorted(I['ships']) + sorted(I['boosters']['kinds']) + sorted(I['laser_ammo']) + \
    ['tech_energy-leech', 'equipment_weapon_rocketlauncher_hst-1', 'equipment_weapon_rocketlauncher_hst-2', 'currency_uridium', 'currency_honour',
     'resource_ore_seprom', 'resource_unknown', 'resource_booty-key', 'ship_admin']
OPS = ('wait resupply skylab looks pet tech launcher slugs skills upgrades forge assembly shop shop shop shop choose sell cargo box extra hunt hunt boxes '
       'item item item role jump echo use pvp money level answers').split()
LEVEL_EP = dict(K.DATA.load('levels.json')['levels']) if hasattr(K, 'DATA') else dict(__import__('game_data').load('levels.json')['levels'])
few = lambda table, n, most: {l: r.randint(1, most) for l in r.sample(sorted(table), min(n, len(table)))}


def pilot(x, n):
    k = dict(x, no=n + 1)
    if n % 4:
        g = K.new_gear()
        rich = r.choice([0, 1, 1, 2])
        g.update(ship=r.choice(sorted(K.ships())), laser=few(I['lasers'], 3, 9), shield=few(I['shield_generators'], 2, 6), speed=few(I['speed_generators'], 2, 5),
                 drone=few(I['drones'], r.randint(0, 3), 6))
        drones = sum(g['drone'].values())
        if r.random() < 0.4:
            g['drone_design'] = {'design': [r.choice(['drone_designs_havoc', 'drone_designs_hercules'])] * drones}
        g['extras'] = {l: (I['extras'].get(l) or {}).get('right', 1) for l in r.sample(sorted(I['extras']), 2) + r.sample([EX.AIM1, EX.AIM2, EX.ALB, EX.RBX, EX.AJP], 2)}
        g['launcher'] = r.choice([None, *TECH.HST])
        ep = LEVEL_EP[r.randint(1, 20)]
        k.update(gear=g, ep=ep, level=ST.PF.level_for(ep), credits=[20000, 4 * 10 ** 6, 9 * 10 ** 8][rich], uridium=[500, 150000, 6 * 10 ** 6][rich],
                 honor=r.choice([0, 5000, 3000000]), clan=r.choice([None, 4]), bl_raids=r.choice([0, 3]),
                 cargo={'3': r.choice([0, 900, 40000]), '0': r.randint(0, 300), '1': r.randint(0, 300), '2': r.randint(0, 300)},
                 stock={**few(I['laser_ammo'], 3, 9000), 'ammunition_rocket_r-310': 40, **few({b['key'] for b in LT.LOOT.BOXES.values()}, 12, 3), TECH.LAUNCHER_ROCKETS[0]: 900, 'resource_collectable_mucosum': 500,
                        'resource_collectable_boltrum': 90, 'resource_collectable_scrapium': 700})
    return k


def cand(c):
    return None if c is None else [c[0], c[1], c[2], c[3]]


def named(s):
    return s if s is None or isinstance(s, str) else s[3]


def step(b):
    op = r.choice(OPS)
    a = said = None
    now = T[0]
    if op == 'wait':
        a = r.choice([700, 4000, 40000, 300000]); T[0] += a
    elif op == 'resupply':
        WP.resupply(b)
    elif op == 'skylab':
        SK.invest(b, now)
    elif op == 'looks':
        AP.shopping(b, now); said = [AP.tip(b), AP.title(b), AP.drone_level(b), AP.drone_ids(b)]
    elif op == 'pet':
        said = [BP.buy(b), BP.design(b.k['gear'])]
    elif op == 'tech':
        TECH.produce(b)
    elif op == 'launcher':
        TECH.resupply(b)
    elif op == 'slugs':
        PT.resupply(b); said = [PT._pick_slug(b), PT.defense(b, 'aurum'), PT.lens_defense(b)]
    elif op == 'skills':
        PG.invest_skills(b)
    elif op == 'upgrades':
        PG.invest_upgrades(b)
    elif op == 'forge':
        said = bool(MO.forge(b))
    elif op == 'assembly':
        said = LT.assembly(b)
    elif op == 'shop':
        c = SH.candidate(b)[0]
        said = cand(c)
        if c is not None:
            SH.buy(b, c)
    elif op == 'choose':
        c, s = SH.candidate(b)
        said = [cand(c), named(s), SH.held(b), [cand(x) for x in SH.candidates(b)]]
    elif op == 'sell':
        said = b.sell_cargo()
    elif op == 'cargo':
        a = [[[t, r.randint(1, 900)] for t in r.sample(range(9), r.randint(1, 4))], r.random() < 0.5]
        said = sorted([int(t), n] for t, n in b.add_cargo(dict(a[0]), refine=a[1]).items()); said = [said, b.cargo_fill()]
    elif op == 'box':
        a = r.choice(sorted(LT.LOOT.BOXES)); said = LT.can_open(b, a)
        if said:
            said = [list(x) for x in LT.open_box(b, a)]
    elif op == 'extra':
        a = [r.choice(sorted(K.NPC['types'])), r.choice([1, 3, 45])]; LT.extra_loot(b, *a)
    elif op == 'hunt':
        a = [r.choice([3000, 90000, 4e6]), r.choice([1, 12])]
        las, roc, dps, ldps = WP.grind_plan(b, a[0])
        said = [las, roc, b._launcher_rocket, dps, ldps, b._aim, WP.consume(b, a[0] * a[1], las, roc, dps, ldps)]
    elif op == 'boxes':
        a = r.uniform(0, 20); WP.box_ammo(b, a)
    elif op == 'item':
        a = [r.choice(LOOT), r.choice([1, 1, 3])]; LT.give(b, *a)
    elif op == 'role':
        a = r.choice(list(BD.ROLE_SHIPS)); s = BD.best_for(b, a); best = BD.best_power(b, r.random() < 2)
        said = [BD.role_of(b), s, best, BD.fly(b, s)]
    elif op == 'jump':
        a = r.choice(K.MAPS); b.k['map'] = r.choice(K.MAPS); t = r.choice([a, K.ev(b.company)]); a = [b.k['map'], t]; said = EX.jump(b, t)
    elif op == 'echo':
        a = r.choice([5, 10, 25, 50]); said = [list(x) for x in MO.echo_chest(b, a)]
    elif op == 'use':
        t = b.k['gear'].get('extras') or {}
        a = r.choice(sorted(t)) if t else 'none'; said = EX.use(b, a)
    elif op == 'pvp':
        said = [TECH.pvp_factor(b), EX.pvp_factor(b), EX.mine_cooldown(b), EX.cloak(b), WP.pick_laser(b, 0, True), WP.pick_mine(b)]
    elif op == 'money':
        a = [r.choice([1000, 3 * 10 ** 6, 10 ** 8]), r.choice([100, 40000, 2 * 10 ** 6])]; b.k['credits'], b.k['uridium'] = a
    elif op == 'level':
        a = r.choice([1e4, 5e6, 9e8]); b.earn(ep=a)
    else:
        a = r.choice(LOOT); said = [EX.slot(b), EX.repair_level(b), EX.repair_sec(b), LT.value(a), WP.hourly_ammo(b), WP.rocket_cooldown(b), BD.worth(b, b.k['gear']['ship'], True)]
    return op, a, said


def digest(b):
    k = b.k
    return copy.deepcopy(b.save()) if FULL else [k['credits'], k['uridium'], b.value()['power'], sum(k['stock'].values()), sum(k['cargo'].values()), b.events[-1:]]


out = {'start': T[0], 'pilots': []}
for n, x in enumerate(PS.generate_roster(seed='economy', count=48)):
    k = pilot(x, n)
    first = copy.deepcopy(k)
    begin = T[0]
    b = NOW[0] = ST.Bot(k)
    b.hour = lambda: T[0]
    b.game_settings = GS.Profile(PACKS[n % len(PACKS)])
    b.permission = {} if n % 5 else {r.choice(['pvp', 'rocket', 'shop', 'custom_ammunition', 'extras', 'particle']): False}
    PL.state(b)
    steps = []
    for _ in range(60):
        op, a, said = step(b)
        steps.append([op, a, T[0], said, digest(b)])
    out['pilots'].append(dict(k=first, pack=PACKS[n % len(PACKS)], permission=b.permission, begin=begin, steps=steps, end=copy.deepcopy(b.save())))
print(json.dumps(out, separators=(',', ':')))
