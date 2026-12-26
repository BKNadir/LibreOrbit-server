"""Writes crates/lo-bots/tests/data/society.json: a pack of OpenOrbit's bots with its social life (bot/society.py) on the real groups (group.py), and a
player of the script below who invites bots, gives orders, changes maps and leaves.

Usage: TZ=Europe/Paris python3 -I gen_society.py <OpenOrbit> [--full] [--only=<pack>] [--ticks=<n>] [--from=<tick>] > society.json"""
import copy, json, os, random, sys, tempfile, threading, types

sys.dont_write_bytecode = True
os.environ['OO_LOG_DIR'] = os.environ['TMPDIR'] = tempfile.mkdtemp()
sys.path.insert(0, os.path.join(os.path.abspath(sys.argv[1]), 'server'))
import time
Y, START = [None], [1790000000.0]
_local, _strf = time.localtime, time.strftime
time.time = lambda: Y[0].now if Y[0] is not None and hasattr(Y[0], 'now') else START[0]
time.localtime = lambda t=None: _local(time.time() if t is None else t)
time.strftime = lambda f, t=None: _strf(f, time.localtime() if t is None else t)
import event_gate, fiesta, invasion      # the last two add their gates to the first
import community as TP, contacts as CT, group as GR, player_profile as PF
import bot.manager as MGR, bot.brain as B, bot.catalog as K, bot.modes as MD, bot.personality as PS, bot.society as SO
import bot.events as EV, bot.loot as LT, bot.talk as TALK, bot.weapons as WP, bot.group_orders as GO, bot.clan_stations as CBA
import game_data as DATA

FULL = '--full' in sys.argv
ONLY = next((a[7:] for a in sys.argv if a.startswith('--only=')), None)
TICKS = next((int(a[8:]) for a in sys.argv if a.startswith('--ticks=')), None)
FROM = next((int(a[7:]) for a in sys.argv if a.startswith('--from=')), 0)
r = random.Random('society')
NOW = [None]
for _f in ('random', 'choice', 'choices', 'uniform', 'randint', 'shuffle', 'sample', 'randrange'):      # what draws from the module draws from the pilot
    setattr(random, _f, lambda *a, _f=_f, **k: getattr(NOW[0], _f)(*a, **k))


class Ordered(dict):                                        # a set in the order of arrival
    add = lambda self, x: self.setdefault(x)
    discard = lambda self, x: self.pop(x, None)


class Places(dict):
    def setdefault(self, k, _=None):
        return dict.setdefault(self, k, Ordered())


TALK.say = lambda *a, **k: True
CBA.sweep = lambda *a: None
SO.rank = lambda b: 1
_profile = SO.profile


def profile(b):                                             # the clans are only numbers here
    p = _profile(b)
    p.d['pilot']['clanId'] = b.k.get('clan') or 0
    return p


SO.profile = profile
SO.rank_history = lambda b, now=None: {}
GR._leave_chat = lambda *a: None


class Everything:
    __contains__ = lambda self, k: True


class Manager(MGR.Manager):
    on_map = property(lambda self: self.__dict__['_places'], lambda self, v: self.__dict__.__setitem__('_places', Places()))
    def chat_tick(self, now): pass


def own(fn, bot=0):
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


class Player:
    """The player of the script: a record and a session that hears."""
    def __init__(self, uid, name, level, company, game_map):
        self.user_id, self.lock, self.dirty = uid, threading.RLock(), False
        self.d = {'pilot': dict(userId=uid, userName=name, level=level, factionId=company, clanId=0, clanTag=''), 'ship': {}, 'position': dict(mapId=game_map, x=1000, y=1000)}
    ship = lambda self, *a: {'lootId': 'ship_goliath'}


def digest(b):
    k = b.k
    if FULL:
        next_ = random.Random(); next_.setstate(b.r.getstate())
        g = GR.group_of(b.uid)
        return dict(record(b), _events=copy.deepcopy(b.events[-6:]), _random=next_.random(), _goal=b.target and b.target.name, _group=g and [g.leader] + g.members)
    g = GR.group_of(b.uid)
    return [int(b.online), k['map'], k['level'], k['ep'], k['credits'], k['uridium'], b.target.name if b.target else None, len(b.en_route or ()),
            k['gear']['ship'], [g.leader] + g.members if g is not None else None, lists(k.get('contacts'))]


def lists(c):
    return {k: list((c or {}).get(k) or []) for k, _ in CT.LISTS}


def record(b):
    out = copy.deepcopy(b.save())
    out['contacts'] = lists(out.get('contacts'))
    for k in ('rank', 'rank_history', 'auction', 'mailer'):      # made by the profile the other modules read
        out.pop(k, None)
    return out


def day(y, m, d, h):
    return time.mktime((y, m, d, h, 0, 0, 0, 0, -1))


LEVEL_EP = dict(DATA.load('levels.json')['levels'])
SHIPS = ['ship_goliath', 'ship_vengeance', 'ship_citadel', 'ship_solace', 'ship_aegis', 'ship_spearhead', 'ship_venom', 'ship_diminisher', 'ship_c-elite', 'ship_solaris']


def saved(rows, now, low, high):
    bots = {}
    for x in rows:
        level = r.randint(low, high)
        g = K.new_gear()
        g.update(ship=r.choice(SHIPS), laser={'equipment_weapon_laser_lf-3': r.randint(15, 40)}, shield={'equipment_generator_shield_sg3n-b02': r.randint(10, 40)},
                 drone={'drone_iris': r.randint(2, 8)})
        bots[str(x['no'])] = dict(x, map=r.choice([1, 2, 5, 9, 13, 14, 15, 16]), x=1000, y=1000, registered=True, uid=1800000000 + x['no'], clan=r.choice([None, None, 1, 2]),
                                  ep=LEVEL_EP[level], level=level, gear=g, hangar=sorted(set(r.sample(SHIPS, 3) + [g['ship']])), credits=30 * 10 ** 6, uridium=600000,
                                  stock={WP.LCB: 200000, 'ammunition_laser_mcb-25': 50000, 'ammunition_rocket_plt-2026': 3000})
    return dict(version=1, t=now, bots=bots)


ORDERS = [dict(type='follow', map=None, aliens=[]), dict(type='farm', map=3, aliens=['71']), dict(type='farm', map=2, aliens=[]), dict(type='farm', map=None, aliens=['84', '2']),
          dict(type='free', map=None, aliens=[]), dict(type='farm', map=9, aliens=[])]


def packs():
    calm = {'clan': False, 'auction': False, 'chat': False}
    for name, n, levels, steps, seed in (('friends', 40, (9, 14), 2600, 3), ('warriors', 30, (14, 22), 1800, 4)):
        x = [dict(p, no=i + 1) for i, p in enumerate(PS.generate_roster(seed=name, count=n))]
        for p in x:
            p['personality']['traits'].update(sociability=0.95, talkativeness=0.6)
        t = day(2026, 10, 3, 18)
        player = [77, 'Captain', sum(levels) // 2, 1, 1]
        s = random.Random(seed)
        script = []
        for i in range(20, steps, 20):
            what = s.choice(('invite', 'invite', 'invite', 'order', 'order', 'map', 'leave', 'kick', 'friend', 'friend', 'answer', 'remove', 'block'))
            if what == 'invite':
                script += [[i, what, 1800000000 + s.randint(1, n)] for _ in range(4)]
            elif what == 'order':
                script.append([i, what, s.randrange(len(ORDERS))])
            elif what == 'map':
                script.append([i, what, s.choice((1, 2, 3, 4, 1, 13))])
            elif what == 'kick':
                script.append([i, what, s.randint(0, 3)])
            elif what == 'friend':
                script += [[i, what, 1800000000 + s.randint(1, n)] for _ in range(3)]
            elif what != 'leave':
                script.append([i, what, s.randint(0, 5)])
            elif s.random() < 0.4:
                script.append([i, what, 0])
        settings = {'online_ratio': 6.0, 'permissions': calm}
        yield name, dict(mode='normal', roster=x, settings=settings), saved(x, t, *levels), t, [5] * steps, 200, player, script


def act(y, me, what, x, now):
    k = TP.find(uid=me.user_id)
    g = GR.group_of(me.user_id)
    if what == 'invite':
        GR.handle(k, 'GroupInvitationRequest', {'candidateId': x})
    elif what in ('friend', 'answer', 'remove', 'block'):
        kind, entries = dict(friend=(CT.CREATE, None), answer=(x % 2 + 1, 'incoming'), remove=(CT.REMOVE_FRIEND, 'friend'), block=(CT.BLOCK, 'outgoing'))[what]
        names = [k2.name for u, k2 in TP.all_().items() if u == x] if entries is None else CT.save(me)[entries][:x + 1]
        for name in names:
            CT.handle(k, 'ContactRequest', {'contactRequestType': kind, 'userName': name})
    elif what == 'leave':
        GR.handle(k, 'LeaveGroupRequest', {})
    elif what == 'kick' and g is not None and x < len(g.members):
        GR.handle(k, 'KickMemberRequest', {'memberId': g.members[x]})
    elif what == 'map':
        me.d['position']['mapId'] = x
    elif what == 'order' and g is not None:
        GO.apply(y, g, dict(ORDERS[x], labels=[]), 'Captain', now)


out = []
for name, package, state, now, steps, every, player, script in packs():
    if ONLY and name != ONLY:
        continue
    steps = steps[:TICKS]
    first = copy.deepcopy([package, state])
    me = Player(*player)
    session = types.SimpleNamespace(profile=me, world=None, send=lambda *a: None)
    TP.GAME = types.SimpleNamespace(PROFILE=me, CURRENT=session)
    GR.GROUPS.clear(); GR.MEMBER.clear(); GR.INVITES.clear(); GR.DEATHS.clear(); GO.ORDERS.clear()
    MD.LOBBY.clear(); MD._pvp_t[0] = 0.0; B._event_maps.update(t=-1e9, maps={}); K._map_cache.clear(); LT._active.clear(); EV._on.update(t=0, section=[], active=set())
    START[0] = now
    Y[0], NOW[0] = None, random.Random('crowd')
    path = os.path.join(tempfile.mkdtemp(), 'state.json')
    json.dump(state, open(path, 'w'))
    y = Manager.__new__(Manager)
    Y[0] = y
    y.front_call = Everything()
    y.__init__(package, path, log=lambda *a: print(*a, file=sys.stderr) if 'rror' in str(a) or 'File' in str(a) else None, now=now)
    y.state_path = None
    y.society = True
    TP.BOTS = lambda: {b.uid: SO.person(b, TP) for b in y.bots if b.saved}
    rows, seen = [[now, [digest(b) for b in y.bots]]], {}
    for i, dt in enumerate(steps):
        now += dt
        y.now = now
        for _, what, x in (s for s in script if s[0] == i):
            act(y, me, what, x, now)
        GR.update(now)
        y.tick(now)
        for b in y.bots:
            for e in b.events:
                if 'group' in e['type']:
                    seen[id(e), e['type'], e['t']] = e
        if FULL and i >= FROM or (i + 1) % every == 0:
            rows.append([now, [digest(b) for b in y.bots]])
    count = {}
    for _, kind, _ in seen:
        count[kind] = count.get(kind, 0) + 1
    print(name, count, len(GR.GROUPS), 'groups', file=sys.stderr)
    out.append(dict(name=name, package=first[0], saved=first[1], start=rows[0][0], steps=steps, player=player, orders=ORDERS, script=script, rows=rows, end=[record(b) for b in y.bots], contacts=lists(me.d.get('contacts'))))
print(json.dumps(out, separators=(',', ':')))
