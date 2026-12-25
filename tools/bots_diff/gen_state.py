"""Writes crates/lo-bots/tests/data/state.json: pilots of OpenOrbit's bot/state.py with their play style (bot/playstyle.py), taken through
drawn sessions, practice, rewards, events and deaths, with everything they answer after each step.

Usage: TZ=Europe/Paris python3 -I gen_state.py <OpenOrbit> > state.json"""
import copy, json, os, random, sys, tempfile

sys.dont_write_bytecode = True
os.environ['OO_LOG_DIR'] = os.environ['TMPDIR'] = tempfile.mkdtemp()
sys.path.insert(0, os.path.join(os.path.abspath(sys.argv[1]), 'server'))
import bot.catalog as K, bot.game_settings as GS, bot.personality as PS, bot.playstyle as PL, bot.state as ST

r = random.Random('state')
T = [1790000000.0]
ST.time.time = lambda: T[0]
FLAGS = [None, {'profile': 'hard'}, {'profile': 'fast'}, {'profile': 'player'}, {'profile': 'special', 'values': {'ep': 3, 'npc_hp': '2', 'none': 1}}]
GOALS = list(PL.PRACTICE) + ['shopping', 'gate_run']
EVENTS = list(PL.MOTIVE) + ['chat', 'death', 'death', 'death', 'death']


def answers(b):
    now = T[0]
    v = b.value()
    m = r.choice(K.MAPS)
    fill = r.choice([0.5, 0.98, 1.0])
    b.cargo_fill = lambda: fill
    goal = r.choice(GOALS)
    i = r.choice(sorted(K.ITEMS['lasers']))
    return dict(value=[v[k] for k in ('dps', 'hp', 'shield', 'ehp', 'power')], map=m, bias=PL.map_bias(b, m, now), fill=fill, goal=goal, item=i,
                sells=PL.wants_to_sell(b), online=PL.online_factor(b, now), trip=PL.trip_items(b, 15), cap=PL.cap_session(b, now, now + 9000),
                quiet=PL.quiet(b), avoided=PL.avoided(b, m, now),
                many=[PL.combat_efficiency(b), PL.cargo_care(b), PL.box_factor(b), PL.death_factor(b), PL.pvp_factor(b), PL.flee_shift(b), PL.thrift(b),
                      PL.impulse_chance(b), *PL.shop_horizon(b), PL.sell_shift(b), PL.goal_factor(b, goal), PL.session_factor(b), PL.commit_factor(b),
                      *PL.reserve(b).values(), PL.misjudge(b, i), PL.interest(b, 'auction'), PL.interest(b, 'skylab'), PL.interest(b, 'other'),
                      PL.gadget_level(b), PL.sell_gap(b), PL.rest_minutes(b), PL.daily_left(b, now), PL.repair_urge(b), PL.combat_distance(b, 600),
                      b.shield_share(), b.clan_savings()])


def step(b):
    op = r.choice(['wait', 'login', 'logout', 'practice', 'practice', 'practice', 'earn', 'reward', 'event', 'event', 'pay', 'topup', 'booster', 'map'])
    if op == 'wait':
        a = r.choice([60, 3600, 40000, 200000]); T[0] += a
    elif op == 'login':
        a = None; PL.on_login(b, T[0]); b.online = True; b.session_end = T[0] + 7200
    elif op == 'logout':
        a = None; PL.on_logout(b, T[0]); b.online = False
    elif op == 'practice':
        a = [r.choice(GOALS), r.choice([5.0, 600.0, 20000.0])]
        PL.practice(b, *a); b.ist('duration_sec', a[1]); T[0] += a[1]
    elif op == 'earn':
        a = [r.choice([0, 0.4, 1234.7, 90000.0, 5e6]), r.choice([0, 700.3, -500]), r.uniform(0, 3), r.choice([0, 1.5, -2.5])]
        a.append(b.earn(*a))
    elif op == 'reward':
        a = [r.choice(['npc', 'quest', 'box', None]), r.choice([1.0, 2.5]), r.uniform(0, 1e5), r.uniform(0, 1e5), r.uniform(0, 100), r.uniform(0, 100)]
        a.append(b.reward(a[0], a[1], ep=a[2], credits=a[3], uridium=a[4], honor=a[5]))
    elif op == 'event':
        a = [r.choice(EVENTS), {}]
        if a[0] == 'death' and r.random() < 0.6:
            a[1]['killer'] = r.choice(['Ann', 'Bob'])
        b.event(a[0], **a[1])
    elif op == 'pay':
        a = [r.choice('CU'), r.choice([1, 1000, 25000.5])]
        a.append(b.pay(*a))
    elif op == 'topup':
        a = r.choice([None, 604800.0]); PL.topup(b, T[0], a)
    elif op == 'booster':
        a = {k: [r.choice([10, 25]), T[0] + r.choice([-5, 5000])] for k in r.sample(['DAMAGE', 'HITPOINTS', 'SHIELD', 'EXPERIENCE_POINTS', 'HONOUR_POINTS'], 2)}
        b.k['booster'] = copy.deepcopy(a); b.loadout_changed()
    else:
        a = r.choice(K.MAPS); b.k['map'] = a
    return op, a


out = {'start': T[0], 'pilots': []}
roster = PS.generate_roster(seed='state', count=45)
for n, x in enumerate(roster):
    k = dict(x, no=n + 1)
    if n % 3 == 1:
        g = K.new_gear()
        g.update(ship=r.choice(sorted(K.ITEMS['ships'])), laser={l: r.randint(1, 9) for l in r.sample(sorted(K.ITEMS['lasers']), 3)},
                 drone={'drone_flax': r.randint(0, 12), 'drone_apis': 2}, pet={'ep': 100, 'level': 1})
        k.update(gear=g, ep=r.randint(0, 10 ** 7), credits=10 ** 6, uridium=5000, honor=r.choice([-5, 900]), clan=r.choice([None, 4]),
                 stats={'npc': r.randint(0, 999), 'player': r.randint(0, 9), 'duration_sec': r.choice([7200, 91234.5])}, structure=r.choice(['', 'shield', 'speed', 'x']),
                 memory={'': {'d': 0, 'n': {}, 's': 0, 'name': ''}}, level=r.randint(1, 9))
    pack = FLAGS[n % len(FLAGS)]
    first = copy.deepcopy(k)
    b = ST.Bot(k)
    b.hour = lambda: T[0]
    b.game_settings = GS.Profile(pack)
    b.permission = {} if n % 4 else {'clan': False}
    begin = T[0]
    PL.state(b)
    steps = []
    for _ in range(45):
        op, a = step(b)
        said = answers(b)
        steps.append([op, a, T[0], said, [b.session_end, b.next_decision, b.k['intent'], b.__dict__.get('_clan_income', 0), len(b.events), b.events[-1:]]])
    out['pilots'].append(dict(k=first, pack=pack, permission=b.permission, begin=begin, steps=steps, end=copy.deepcopy(b.save())))
print(json.dumps(out, separators=(',', ':')))
