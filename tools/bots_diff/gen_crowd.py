"""Writes crates/lo-bots/tests/data/crowd.json: whole packs of OpenOrbit's bots played by its manager (bot/manager.py: sessions, decisions, goals, the
abstract simulation, encounters, team matches, raids, jumpstart and catch-up), without the chat and the social life.

Usage: TZ=Europe/Paris python3 -I gen_crowd.py <OpenOrbit> [--full] [--only=<pack>] [--ticks=<n>] > crowd.json
(--full: the record of every bot after every tick, with --only and --ticks to look for a difference)"""
import collections, copy, json, os, random, sys, tempfile

sys.dont_write_bytecode = True
os.environ['OO_LOG_DIR'] = os.environ['TMPDIR'] = tempfile.mkdtemp()
sys.path.insert(0, os.path.join(os.path.abspath(sys.argv[1]), 'server'))
import time
Y = [None]
START = [1790000000.0]
_local, _strf = time.localtime, time.strftime
time.time = lambda: Y[0].now if Y[0] is not None and hasattr(Y[0], 'now') else START[0]
time.localtime = lambda t=None: _local(time.time() if t is None else t)
time.strftime = lambda f, t=None: _strf(f, time.localtime() if t is None else t)
import event_gate, fiesta, invasion      # the last two add their gates to the first
import clan as KL, group as GR
import bot.manager as MGR, bot.brain as B, bot.abstract_sim as S, bot.catalog as K, bot.modes as MD, bot.personality as PS, bot.blacklight as BLK
import bot.events as EV, bot.loot as LT, bot.society as SO, bot.talk as TALK, bot.simple as SIM, bot.weapons as WP

FULL = '--full' in sys.argv
ONLY = next((a[7:] for a in sys.argv if a.startswith('--only=')), None)
TICKS = next((int(a[8:]) for a in sys.argv if a.startswith('--ticks=')), None)
r = random.Random('crowd')
NOW = [None]
for _f in ('random', 'choice', 'choices', 'uniform', 'randint', 'shuffle', 'sample', 'randrange'):      # what draws from the module draws from the pilot
    setattr(random, _f, lambda *a, _f=_f, **k: getattr(NOW[0], _f)(*a, **k))


class Ordered(dict):                                        # a set in the order of arrival
    add = lambda self, x: self.setdefault(x)
    discard = lambda self, x: self.pop(x, None)


class Places(dict):
    def setdefault(self, k, _=None):
        return dict.setdefault(self, k, Ordered())


# the groups and the clans of the server, as small as the test's own (tests/crowd.rs)
Group = collections.namedtuple('Group', 'id leader members')
GROUPS = {}


def leave(uid):
    g = GROUPS.pop(uid, None)
    if g is not None:
        g.members.remove(uid)


def form_group(y, leader, members, now, until):
    for o in members:
        leave(o.uid)
    g = Group(leader.uid, leader.uid, [o.uid for o in members])
    for o in members:
        GROUPS[o.uid] = g
        o.party_until = until


GR.group_of = lambda uid: GROUPS.get(uid)
GR.handle = lambda k, name, f: leave(k.uid)
GR.note_death = lambda uid, now=None: None
BLK.form_group = form_group
SO.person = lambda b, TP=None: b
KL.clan_relation = lambda a, b: {(1, 2): 3, (1, 3): 1, (2, 3): 2}.get((min(a, b), max(a, b)), 0)


class Pilot:                                                # what Galactic Strife reads of a profile
    def __init__(self, b):
        self.d = {'pilot': dict(userName=b.name, level=b.level, clanId=b.k.get('clan') or 0)}


def profile(b):
    p = b.__dict__.setdefault('_strife_pilot', Pilot(b))
    p.d['pilot'].update(level=b.level, clanId=b.k.get('clan') or 0)
    return p


SO.profile = profile
TALK.say = lambda *a, **k: True


class Everything:
    __contains__ = lambda self, k: True


class Manager(MGR.Manager):
    on_map = property(lambda self: self.__dict__['_places'], lambda self, v: self.__dict__.__setitem__('_places', Places()))

    def _society_tick(self, now): pass
    def chat_tick(self, now): pass


def own(fn, bot=0):                                         # what draws from the module draws from this pilot meanwhile
    def run(*a, **k):
        before, NOW[0] = NOW[0], a[bot].r
        try:
            return fn(*a, **k)
        finally:
            NOW[0] = before
    return run


for _n in ('bot_tick', 'fast', 'entry', 'exit'):
    setattr(Manager, _n, own(getattr(MGR.Manager, _n), 1))
B.decision = own(B.decision)


def digest(b):
    k = b.k
    if FULL:
        next_ = random.Random(); next_.setstate(b.r.getstate())
        return dict(copy.deepcopy(b.save()), _events=copy.deepcopy(b.events[-6:]), _random=next_.random(), _goal=b.target and b.target.name)
    return [int(b.online), k['map'], k['level'], k['ep'], k['credits'], k['uridium'], k['honor'], b.target.name if b.target else None, len(b.en_route or ()),
            round(max(0, b.dead_until - Y[0].now)), sum(k['stock'].values())]


def roster(name, n):
    out = PS.generate_roster(seed=name, count=n)
    return [dict(x, no=i + 1) for i, x in enumerate(out)]


def day(y, m, d, h):
    return time.mktime((y, m, d, h, 0, 0, 0, 0, -1))


def grown(level, rich):
    """A pilot of this level, for the parts of the game the beginners do not see."""
    ep = LEVEL_EP[level]
    g = K.new_gear()
    g.update(ship=r.choice(['ship_goliath', 'ship_vengeance', 'ship_citadel']), laser={r.choice(['equipment_weapon_laser_lf-3', 'equipment_weapon_laser_lf-4']): r.randint(25, 47)},
             shield={'equipment_generator_shield_sg3n-b02': r.randint(15, 40)}, drone={'drone_iris': r.randint(4, 8)})
    return dict(ep=ep, level=level, gear=g, credits=rich * 10 ** 6, uridium=rich * 20000,
                stock={WP.LCB: 200000, 'ammunition_laser_mcb-25': 50000, 'ammunition_laser_mcb-50': 30000, 'ammunition_rocket_plt-2026': 3000})


import game_data as DATA
LEVEL_EP = dict(DATA.load('levels.json')['levels'])


def saved(rows, now, **more):
    bots = {}
    for x in rows:
        lv = r.randint(8, 24)
        bots[str(x['no'])] = dict(x, map=r.choice([1, 5, 9, 13, 14, 15, 16, 20, 24, 28]), x=1000, y=1000, registered=True, uid=1800000000 + x['no'],
                                  clan=r.choice([None, 1, 2, 3]), **grown(lv, r.choice([1, 30, 900])))
    return dict(version=1, t=now, bots=bots, **more)


def packs():
    x = roster('newcomers', 24)
    yield 'newcomers', dict(mode='normal', roster=x, settings={'signup_sec': 20, 'online_ratio': 3.0}), None, day(2026, 9, 24, 15), [2] * 2700, 270
    x = roster('veterans', 40)
    t = day(2026, 10, 3, 19)
    yield 'veterans', dict(mode='normal', roster=x, settings={'online_ratio': 6.0, 'game_settings': {'profile': 'fast'}}), saved(x, t), t, [5] * 2400, 240
    x = roster('absent', 20)
    t = day(2026, 11, 14, 11)
    yield 'absent', dict(mode='normal', roster=x, settings={'online_ratio': 2.0, 'permissions': {'group': False, 'modes': False}, 'company_power': [1, 2, 0.5]}), \
        saved(x, t - 3 * 3600), t, [3, 7] * 400, 160
    x = roster('ahead', 18)
    yield 'ahead', dict(mode='normal', progression='jumpstart', roster=x, settings={'jumpstart_hours': 30, 'online_ratio': 3.0, 'max_online': 12}), None, \
        day(2026, 12, 5, 20), [4] * 600, 120
    x = roster('stay', 40)
    yield 'stay', dict(mode='simple', roster=x, settings={'simple_power': 1.4, 'simple_friendly': 0.7}), None, day(2027, 1, 9, 17), [5] * 500, 125
    # the events with fights between pilots: every one keeps coming back, all of them eager
    for name in EVENTS:
        x = roster(name, 45)
        for p in x:
            p['personality']['traits'].update(aggression=0.9, rivalry=0.9, sociability=0.8)
        t = START_OF[name]
        yield name, dict(mode='normal', roster=x, settings={'online_ratio': 8.0}), saved(x, t), t, [5] * 1500, 250


import event_calendar as CAL
EVENTS = {'team_deathmatch': 'tdm', 'sector_control': 'sc', 'galactic_strife': 'gs', 'capture_the_beacon': 'ctb', 'spaceball': 'sb'}
START_OF = {}
for name in EVENTS:
    t = day(2026, 9, 24, 19)
    while not CAL.is_active(name, t):
        t += 3600
    START_OF[name] = t + 60

out, seen = [], collections.Counter()
for name, package, state, now, steps, every in packs():
    if ONLY and name != ONLY:
        continue
    print(name, file=sys.stderr)
    steps = steps[:TICKS]
    first = copy.deepcopy([package, state])
    GROUPS.clear(); MD.LOBBY.clear(); MD._pvp_t[0] = 0.0; B._event_maps.update(t=-1e9, maps={}); K._map_cache.clear(); LT._active.clear(); EV._on.update(t=0, section=[], active=set())
    START[0] = now
    Y[0] = None
    NOW[0] = random.Random('crowd')
    path = None
    if state is not None:
        path = os.path.join(tempfile.mkdtemp(), 'state.json')
        json.dump(state, open(path, 'w'))
    y = Manager.__new__(Manager)
    Y[0] = y
    y.front_call = Everything()                             # the call to battle is the chat's
    y.__init__(package, path, log=lambda *a: print(*a, file=sys.stderr), now=now)
    y.state_path = None
    y.society = True
    rows = [[now, [digest(b) for b in y.bots]]]
    done = {}
    for i, dt in enumerate(steps):
        now += dt
        y.tick(now)
        for b in y.bots:
            for e in b.events:
                if id(e) not in done:
                    done[id(e)] = e
                    seen[e['type']] += 1
        for b in y.bots:
            seen['goal ' + str(b.target and b.target.name)] += 1
        if FULL or (i + 1) % every == 0:
            rows.append([now, [digest(b) for b in y.bots]])
    end = [copy.deepcopy(b.save()) for b in y.bots]
    out.append(dict(name=name, package=first[0], saved=first[1], start=rows[0][0], steps=steps, rows=rows, end=end))
print(json.dumps(out, separators=(',', ':')))
for k, n in sorted(seen.items()):
    print('%-26s %d' % (k, n), file=sys.stderr)
