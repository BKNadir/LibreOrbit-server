"""Writes crates/lo-bots/tests/data/catalog.json: OpenOrbit's bot/catalog.py on drawn equipments (with the skills, upgrades, modules, cores,
particle weapons, P.E.T. and extras), the prices, every map's worth, the routes and the ores.

Usage: python3 -I gen_catalog.py <OpenOrbit> > catalog.json"""
import copy, json, os, random, sys, tempfile

sys.dont_write_bytecode = True
os.environ['OO_LOG_DIR'] = os.environ['TMPDIR'] = tempfile.mkdtemp()
sys.path.insert(0, os.path.join(os.path.abspath(sys.argv[1]), 'server'))
import bot.catalog as K, bot.particles as PT, bot.modules as MO
import qfc as QF, ship_module as SM

r = random.Random('catalog')
I = K.ITEMS


def some(table, n, most):
    return {l: r.randint(1, most) for l in r.sample(sorted(table), min(n, len(table)))}


def gear(i):
    if i == 0:
        return K.new_gear()
    ships = sorted(I['ships'])
    g = {'ship': r.choice(ships + ['ship_unknown']), 'laser': some(I['lasers'], r.randint(0, 5), 14), 'shield': some(I['shield_generators'], r.randint(0, 4), 12),
         'speed': some(I['speed_generators'], r.randint(0, 3), 9), 'drone': some(I['drones'], r.randint(0, 3), 5), 'ammunition': r.choice(sorted(I['laser_ammo']))}
    n = sum(g['drone'].values())
    if r.random() < 0.5:
        d = r.choice(sorted(I['drone_designs']) + [None])
        g['drone_design'] = {'design': [d] * r.choice([n, n + 2, max(0, n - 1)])}
    if r.random() < 0.5:
        g['pet'] = {'ep': 0, 'level': r.randint(1, 25)}
    if r.random() < 0.5:
        g['skills'] = {s: r.randint(0, 6) for s in r.sample(sorted(K.__class__ and __import__('bot.progression', fromlist=['x']).SKILLS), 12)}
    if r.random() < 0.5:
        g['upgrade'] = {'laser': r.randint(0, 16), 'shield': r.randint(0, 16)}
    if r.random() < 0.5:
        g['modules'] = []
        for l in r.sample(sorted(SM.M), 10):
            m = {'loot': l}
            if SM.unstable(l):
                m.update(SM.roll(l, r))
            else:
                g['ship'] = r.choice([g['ship']] + SM.M[l]['ships'])
            g['modules'].append(m)
    if r.random() < 0.5:
        g['qfc'] = []
        for l in r.sample(sorted(QF.TYPES), 4):
            a = []
            for _ in range(3):
                a.append(MO._roll_attr(l, a, r))
            g['qfc'].append({'loot': l, 'ship': r.choice([g['ship'], g['ship'], ships[0]]), 'level': 1, 'attributes': a})
    if r.random() < 0.5:
        g['particle'] = {'cannons': {e: r.choice(sorted(PT.CANNONS)) for e in r.sample(PT.ELEMENTS, r.randint(0, 4))}, 'breakers': [],
                         'drives': [r.choice(PT.DRIVE_ORDER) for _ in range(r.randint(0, 3))], 'lenses': []}
    if r.random() < 0.3:
        g['extras'] = {'equipment_extra_cpu_g3x-crgo-x': r.choice([0, 1])}
    return g


out = {'gears': []}
for i in range(400):
    g, share = gear(i), round(r.uniform(0.3, 0.95), 3)
    first = copy.deepcopy(g)
    v = K.values(g, share)
    fixed = dict(g['drone'])
    K.fix_drones(fixed)
    room = [K.drone_room(g['drone'], l, n) for l in sorted(I['drones']) for n in (1, 2)]
    out['gears'].append([first, share, [v[k] for k in ('dps', 'hp', 'shield', 'absorb', 'ehp', 'speed', 'power', 'laser', 'laser_slots', 'gen', 'gen_slot')],
                         K.cargo_capacity(g), fixed, room])
out['prices'] = K.prices()
out['drones'] = [[l, n, K.price(l, n)] for l in sorted(I['drones']) for n in range(10)]
out['sold'] = [list(f()) for f in (K.ships, K.lasers, K.shield_generators, K.speed_generators)]
out['maps'] = []
for _ in range(500):
    q = [r.choice(K.MAPS + (77,)), r.choice([0, r.uniform(1, 300), r.uniform(300, 30000)]), r.uniform(1000, 3000000), round(r.random(), 3)]
    v = K.evaluate_map(*q)
    out['maps'].append([q, [v[k + '_per_hour'] for k in ('ep', 'credits', 'uridium', 'honor')], v['deaths_per_hour'], v['targets'], v['difficulty'],
                        list(v['kills'].items())])
out['links'] = [[m, c, K.neighbors(m, c), K.pvp_map(m, c), [K.can_enter(m, c, l) for l in range(1, 22)]] for m in K.MAPS for c in (1, 2, 3)]
out['routes'] = [[a, b, c, l, K.route(a, b, c, l)] for a, b, c, l in
                 [(r.choice(K.MAPS), r.choice(K.MAPS), r.randint(1, 3), r.randint(1, 21)) for _ in range(500)]]
out['ores'] = [[h, m, K.ore_prices(h, m)] for h, m in [(0, 1.0), (-50, 1.0), (12345, 1.0), (4000000, 2.5), (10 ** 9, 0.33)]]
out['cargo'] = [[t, l, m, list(K.npc_cargo(t, l, m).items())] for t in sorted(K.NPC['types']) for l, m in ((1, None), (3, 1), (14, 5), (20, 9), (20, 2))]
import player_profile as PF
out['levels'] = [[e, PF.level_for(e)] for e in [0, 9999, 10000, 10001] + [int(r.uniform(0, 1) ** 4 * 5e9) for _ in range(100)]]
print(json.dumps(out, separators=(',', ':')))
