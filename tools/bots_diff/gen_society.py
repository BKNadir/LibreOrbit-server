"""Writes crates/lo-bots/tests/data/society.json: a pack of OpenOrbit's bots with its social life (bot/society.py) on the real groups (group.py), and a
player of the script below who invites bots, gives orders, changes maps and leaves.

Usage: TZ=Europe/Paris python3 -I gen_society.py <OpenOrbit> [--full] [--only=<pack>] [--ticks=<n>] [--from=<tick>] [--seed=<text>] [--dt=<seconds>] > society.json"""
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
import cbs as CB, clan as KL, bot.clan_management as CMG, auction as MZ
import game_data as DATA

OUT, sys.stdout = sys.stdout, sys.stderr      # the game writes its log there
FULL = '--full' in sys.argv
ONLY = next((a[7:] for a in sys.argv if a.startswith('--only=')), None)
TICKS = next((int(a[8:]) for a in sys.argv if a.startswith('--ticks=')), None)
SEED = next((a[7:] for a in sys.argv if a.startswith('--seed=')), 'clans')
DT = next((int(a[5:]) for a in sys.argv if a.startswith('--dt=')), 60)
FROM = next((int(a[7:]) for a in sys.argv if a.startswith('--from=')), 0)
r = random.Random('society')
NOW, CROWD = [None], [None]
for _f in ('random', 'choice', 'choices', 'uniform', 'randint', 'shuffle', 'sample', 'randrange'):      # what draws from the module draws from the pilot
    setattr(random, _f, lambda *a, _f=_f, **k: getattr(NOW[0], _f)(*a, **k))


class Ordered(dict):                                        # a set in the order of arrival
    add = lambda self, x: self.setdefault(x)
    discard = lambda self, x: self.pop(x, None)


class Places(dict):
    def setdefault(self, k, _=None):
        return dict.setdefault(self, k, Ordered())


SAY, SILENT = TALK.say, lambda *a, **k: True
CMG.logos = lambda: ['clan_%03d' % i for i in range(1, 41)]
KL.random = random.Random()
KL.secrets = types.SimpleNamespace(token_hex=lambda n: '%016x' % KL.random.getrandbits(8 * n))
_handle = KL.Clan.handle


def handle(self, name, f):                                  # everyone's numbers in the records at each request, as LibreOrbit does
    KL.players()
    return _handle(self, name, f)


KL.Clan.handle = handle
REAL = [False]
SO.rank = lambda b: 1
_profile = SO.profile


def profile(b):                                             # the clans are only numbers here
    p = _profile(b)
    if not REAL[0]:
        p.d['pilot']['clanId'] = b.k.get('clan') or 0
    return p


SO.profile = profile
SO.rank_history = lambda b, now=None: {}
GR._leave_chat = lambda *a: None


class Everything:
    __contains__ = lambda self, k: True


class Manager(MGR.Manager):
    on_map = property(lambda self: self.__dict__['_places'], lambda self, v: self.__dict__.__setitem__('_places', Places()))
    def chat_tick(self, now):
        if self.chat is not None:                           # even when a pilot that leaves asks for it
            before, NOW[0] = NOW[0], CROWD[0]
            super().chat_tick(now)
            NOW[0] = before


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
_event = MGR.Bot.event
MGR.Bot.event = lambda self, kind, *a, **k: None if kind == 'tool' else _event(self, kind, *a, **k)      # a trace of the language model's tools


class Player(PF.Profile):
    """The player of the script: a record and a session that hears."""
    def __init__(self, uid, name, level, company, game_map):
        super().__init__({}, path=os.path.join(os.environ['TMPDIR'], 'player.json'), d=SO._skeleton(types.SimpleNamespace(uid=uid, name=name, company=company, game_map=game_map, k={})))
        self.d['pilot'].update(level=level, credits=5000000)
        self.d['position'].update(x=1000, y=1000)

    save = lambda self, force=False: None
    ship = lambda self, *a: {'lootId': 'ship_goliath', 'configs': {}, 'active_config': 1}


def digest(b):
    SO.update(b)                                            # the money the clans gave or took through its profile
    k = b.k
    if FULL:
        next_ = random.Random(); next_.setstate(b.r.getstate())
        g = GR.group_of(b.uid)
        return dict(record(b), _events=copy.deepcopy(b.events[-6:]), _random=next_.random(), _goal=b.target and b.target.name, _group=g and [g.leader] + g.members)
    g = GR.group_of(b.uid)
    return [int(b.online), k['map'], k['level'], k['ep'], k['credits'], k['uridium'], b.target.name if b.target else None, len(b.en_route or ()),
            k['gear']['ship'], [g.leader] + g.members if g is not None else None, lists(k.get('contacts')), k.get('clan')]


def yard(me):
    """The shared asteroids as they are written."""
    d = me.d.get('cbs') or {}
    if YARD[0] is None:
        return None
    out = copy.deepcopy({k: d[k] for k in ('asteroids', 'pending', 'shared_seq', 'bot_clans') if k in d})
    for a in out['asteroids'].values():                     # LibreOrbit writes the empty deflector of a free asteroid sooner
        if a.get('state') == 'vacant':
            a.pop('deflector', None)
    return out


def lists(c):
    return {k: list((c or {}).get(k) or []) for k, _ in CT.LISTS}


def record(b):
    out = copy.deepcopy(b.save())
    out['contacts'] = lists(out.get('contacts'))
    for k in ('rank', 'rank_history', 'mailer'):      # made by the profile the other modules read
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


SHOTS = ('hit', 'hit', 'hit', 'down', 'down', 'siege', 'look_at')
BIDS = ('lot', 'lot', 'lot', 'look')
KINDS = ('found', 'apply', 'apply', 'accept', 'accept', 'decline', 'offer', 'offer', 'offer', 'treaties', 'leave_clan', 'help')
ORDERS = [dict(type='follow', map=None, aliens=[]), dict(type='farm', map=3, aliens=['71']), dict(type='farm', map=2, aliens=[]), dict(type='farm', map=None, aliens=['84', '2']),
          dict(type='free', map=None, aliens=[]), dict(type='farm', map=9, aliens=[])]


# what the player writes; {bot}: the name of one of the bots, {map}: a map
WORDS = {
    'global': '''hi all|selam millet|hola a todos|salut tout le monde|hallo leute|привет всем|cześć wszystkim|oi pessoal|{bot} hi|{bot} how are you?|{bot} nasılsın|are you a bot?|{bot} bot musun
        need a group for {map}|anyone group?|grup lazım|inv me pls|{bot} inv me|{bot} join my clan|any clan recruiting?|klan arıyorum|{bot} duel me at {map}|1v1 anyone?|{bot} help me {map}|help {map}
        how much is x4|where can i get havoc|which map for boss kristallon?|when is the next event?|best formation?|what is the best ship|{bot} what do you fly|{bot} be my friend|add me {bot}
        you are all noobs|{bot} you idiot|fuck you {bot}|LOL WHAT A STUPID SERVER|SELLING MY ACCOUNT CHEAP|visit www.free-uri.com|go to http://hack.ru now|gg|lol|thanks {bot}|ty|why?|yes|no|really?|ok
        5-3 anyone?|{map} full of enemies|{map} help|on {map} now|who killed me at {map}|{bot} where are you|sell me iris?|this game is dead|lag again|good night all|bb|brb|same|same|same''',
    'faction': '''selam|hi mmo|help {map}|help me|{map} help pls|enemy at {map}|{map} gelin|yardım {map}|anyone for gates?|need group for boss|i need a group|{bot} come to {map}|{bot} follow me
        {map} enemies|{map} gg|cubi at {map}|nice|thx|i just got lf4|i died again|who wants to farm {map}?|quest help {map}|{bot} are you there?|yes|no|how many?|3|just one''',
    'clan': '''hi clan|help {map}|help me at {map}|everyone go {map}|{bot} come to me|come to me|all focus gates|focus pvp|let's farm npcs|focus quests|2 of you come|three of you go {map}|defend the base|go to our base
        hunt {bot}|kill {bot}|{bot} killed me|find {bot}|{bot} avla|buy lf-3|get lf-4|use goliath|fly vengeance|everyone use iris|full shield|full speed|balanced|stop|dismissed|focus WLF|focus clan Iron Order|target [ONE]
        sell your ore|who is online?|what should i do|thanks all|nice goliath|gg|how is the clan?''',
    'group': '''follow me|lets farm kristallon|kill streuner on {map}|farm {map}|go to {map}|stop|you can go|kristallons at {map}|farm lordakium|boss sibelon now|hi group|ready?|where are you?|don't stop|gg|help|let's go {map}
        saimon|farm devolariums|kristalon keselim|serbest|beni takip edin''',
    'whisper': '''hi|hello|selam|how are you?|what are you doing|are you a bot|inv me|group?|join my group|join my clan|can i join your clan|duel?|duel me at {map}|help {map}|help me|come to {map}|friends?|be my friend|yes|no|ok
        yes please|no thanks|what ship do you have|how do i get zeus|where do you farm|quest at {map}?|lets do the quest {map}|you are bad|sorry|thanks|bye|lol|why|where are you|follow me|stop|use goliath|1''',
    'admin': '''hello everyone|hi all|stop spamming the chat|{bot} stop spamming|no pvp at {map}|{bot} stop killing new players|stop stealing boxes|behave please|{bot} hi|warning to all bots''',
    'mail': '''group|lets group up at {map};clan|can i join your clan?;hello|how are you doing my friend?;friend|be my friend please;duel|1v1 me at {map};help|come to {map} quickly;Re: hi|thanks for the message;grup|gruba gelsene''',
}
WORDS = {k: [w.strip() for line in v.split('\n') for w in line.split(';' if k == 'mail' else '|')] for k, v in WORDS.items()}


def clans(bots, now, s):
    """Three clans that have been there for a while, led by bots."""
    out, free = [], [b for b in bots.values()]
    for n, (tag, name, size, treasury) in enumerate((('WLF', 'Dark Wolves', 9, 60 * 10 ** 6), ('IRN', 'Iron Order', 7, 4 * 10 ** 6), ('ONE', 'Lonely', 1, 0))):
        own = [free.pop(s.randrange(len(free))) for _ in range(size)]
        date = lambda days: KL.stamp(now - days * 86400)
        members = {b['name'].lower(): dict(name=b['name'], uid=b['uid'], rank=0, joined=date(20 if i == 0 else s.uniform(0, 30)), level=b['level'], company=b['company'], ep=b['ep'], points=0,
                                           contrib_period=s.choice((0, 0, 5000, 90000)), no_contribution=s.choice((0, 2, 3))) for i, b in enumerate(own)}
        for b in own:
            b['clan'] = 501 + n
        out.append(dict(id=501 + n, tag=tag, name=name, description='', founded=date(40), purchase=0, recruit_info=0, tax=3, treasury=treasury, treasury_log=[], ts='', company=own[0]['company'] if n else 0,
                        clan_news=[], messages=[], ranks=[], order=1, leader=own[0]['name'].lower(), key='key%d' % n, version=1, members=members, applications=[], rejected=[], diplomacy=[], diplomacy_requests=[],
                        income=0))
    return out


def packs():
    x = [dict(p, no=i + 1) for i, p in enumerate(PS.generate_roster(seed=SEED + ' auction', count=30))]
    s = random.Random(SEED + ' auction')
    for p in x:
        p['personality']['traits'].update(ambition=s.uniform(0.3, 1), rivalry=s.random())
        p['personality']['archetype'] = s.choice(('trader', 'hunter', p['personality']['archetype']))
    steps, t = 4000, day(2026, 10, 3, 9)
    start = saved(x, t, 8, 16)
    for b in start['bots'].values():
        b.update(credits=s.choice((60000, 700000, 30 * 10 ** 6, 200 * 10 ** 6)), uridium=20000)
    script = [[i, s.choice(BIDS), s.randint(0, 400)] for i in range(20, steps, 20)]
    settings = {'online_ratio': 6.0, 'permissions': {'clan': False, 'chat': False, 'group': False}}
    yield 'auction', dict(mode='normal', roster=x, settings=settings), start, t, [DT] * steps, 200, [77, 'Captain', 12, 1, 1], script, []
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
        yield name, dict(mode='normal', roster=x, settings=settings), saved(x, t, *levels), t, [5] * steps, 200, player, script, []
    x = [dict(p, no=i + 1) for i, p in enumerate(PS.generate_roster(seed=SEED, count=45))]
    s = random.Random(SEED)
    for p in x:
        p['personality']['traits'].update(loyalty=s.random(), ambition=s.uniform(0.3, 1), aggression=s.random())
    steps, t = 2500, day(2026, 10, 3, 9)
    start = saved(x, t, 8, 16)
    for b in start['bots'].values():                        # most of them short of money
        b.update(credits=s.choice((20000, 60000, 300000, 700000, 30 * 10 ** 6)), uridium=s.choice((500, 20000, 600000)))
    script = [[i, s.choice(KINDS), s.randint(0, 40)] for i in range(30, steps, 30)]
    settings = {'online_ratio': 6.0, 'bots_per_clan': 6, 'permissions': {'auction': False, 'chat': False, 'group': False, 'clan_cbs': False}}
    yield 'clans', dict(mode='normal', roster=x, settings=settings, clan_tags=['TAG', 'LongTag', '[x]']), start, t, [DT] * steps, 200, [77, 'Captain', 12, 1, 1], script, clans(start['bots'], t, s)


    x = [dict(p, no=i + 1) for i, p in enumerate(PS.generate_roster(seed=SEED + ' stations', count=45))]
    s = random.Random(SEED + ' stations')
    for p in x:
        p['personality']['traits'].update(loyalty=s.random(), ambition=s.uniform(0.3, 1), aggression=s.random(), risk=s.random(), helpfulness=s.uniform(0.4, 1))
    start = saved(x, t, 12, 18)
    records = clans(start['bots'], t, s)
    for k, money in zip(records, (900 * 10 ** 6, 300 * 10 ** 6, 60 * 10 ** 6)):
        k['treasury'] = money
    script = [[i, s.choice(SHOTS), s.randint(0, 400)] for i in range(100, steps, 9)]
    settings = {'online_ratio': 6.0, 'bots_per_clan': 9, 'permissions': {'auction': False, 'chat': False, 'group': False}}
    yield 'stations', dict(mode='normal', roster=x, settings=settings), start, t, [DT] * steps, 200, [77, 'Captain', 12, 1, 1], script, records


    x = [dict(p, no=i + 1) for i, p in enumerate(PS.generate_roster(seed=SEED + ' talk', count=45))]
    s = random.Random(SEED + ' talk')
    for p in x:
        p['personality']['traits'].update(talkativeness=s.uniform(0.3, 1), sociability=s.uniform(0.3, 1), helpfulness=s.uniform(0.3, 1), aggression=s.random())
    dt = 3 if DT == 60 else DT
    steps, t = 5000 if ONLY else 1200, day(2026, 10, 3, 18)
    start = saved(x, t, 8, 16)
    records = clans(start['bots'], t, s)
    names, script = [p['name'] for p in x], [[5, 'apply', 0], [6, 'apply', 1]]
    for i in range(10, steps, 4):
        if s.random() < 0.05:
            script.append([i, s.choice(('apply', 'accept', 'help', 'map', 'cry', 'cry', 'invite', 'invite', 'invite', 'leave')), s.randint(0, 12)])
            continue
        kind = s.choices(('global', 'faction', 'clan', 'group', 'whisper', 'admin', 'mail'), (6, 4, 5, 3, 7, 0.4, 1))[0]
        for text in [s.choice(WORDS[kind])] * s.choice((1, 1, 1, 1, 1, 1, 1, 3)):
            text = text.replace('{bot}', s.choice(names)).replace('{map}', s.choice(('1-2', '1-3', '2-3', '3-4', '4-1', '4-4', '1-5', '4-5')))
            script.append([i, 'say', [kind, s.choice(names), text]])
    settings = {'online_ratio': 6.0, 'moderator': s.random() < 0.7, 'mod_count': 3, 'permissions': {'auction': False, 'clan_cbs': False}}
    yield 'talk', dict(mode='normal', roster=x, settings=settings), start, t, [dt] * steps, 200, [77, 'Captain', 12, 1, 1], script, records


def user(admin=False):
    p = TP.GAME.PROFILE.d['pilot']
    return dict(userId=p['userName'], id=str(p['userId']), globalId=str(p['userId']), role='admin' if admin else 'chatter', clanTag=p.get('clanTag') or '', factionId=str(p['factionId']), instanceId='1')


def say(y, me, kind, bot, text, now):
    """The player writes, as the chat server hands it over."""
    who, clan, g = user(kind == 'admin'), me.d['pilot'].get('clanId'), GR.group_of(me.user_id)
    if kind == 'mail':
        b = y.name_index[bot.lower()]
        subject, body = text.split('|')

        box = b.k.setdefault('mailer', {}).setdefault('incoming', [])
        box.append(dict(type=ML.USER, subject=subject, text=body, sender=who['userId'], sender_id=me.user_id, state=ML.UNREAD))
        return
    if kind == 'whisper':
        SAID.append([now, 'heard', y.incoming_whisper(bot.lower(), text, who)])
        return
    path = {'global': '/room/global/local/', 'admin': '/room/global/local/', 'faction': '/room/faction/%s/' % who['factionId'], 'clan': clan and '/room/clan/%d/' % clan,
            'group': g and '/room/group/group_%d/' % g.id}[kind]
    if not path:
        return
    ADMIN[0] = kind == 'admin'
    notice = MOD.block(y, who, path, 'fr')
    if notice:
        SAID.append([now, 'muted', notice])
    else:
        y.incoming_chat(path, text, who)


class Chat:                                                 # what the bots give to the chat server
    def broadcast(self, path, text, ep, user):
        SAID.append([Y[0].now, path, text, user['userId'], user['role'], user['clanTag']])

    def bot_whisper(self, name, text, ep, user):
        SAID.append([Y[0].now, '@' + name, text, user['userId'], user['role'], user['clanTag']])
        return True


def shot_act(c, what, x, now):
    """The player at a bots' station: its deflector goes down, its modules are hit once or until they fall."""
    d = c.asteroids
    built = [int(i) for i, a in d.items() if a.get('state') == 'built']
    if not built or what == 'look_at':
        return SEEN.append([now, c.p.d['pilot']['uridium'], c.p.d['pilot']['credits']])
    aid = built[x % len(built)]
    if what == 'down':
        d[str(aid)]['deflector'].update(on=False, sec=0.0)
        return
    for n in range(6 if what == 'siege' else 1):
        slot = (x + n) % CB.SLOTS if x % 5 else 0
        if slot != CB.DEFLECTOR:
            c.asset_damage(CB.ASSET_BASE + aid * 100 + slot, (40000 + 5000 * x) * (20 if what == 'siege' else 1), atype=1)


def module_there(c, uid):                                   # the player is where they shoot
    aid, slot = c.asset_slot(uid)
    a = c.ast(aid)
    y = a['slots'].get(str(slot)) if a['state'] == 'built' else None
    m = c.module(y['iid']) if y else None
    return m if m and m.get('hp', 0) > 0 else None


def auction_act(me, what, x, now):
    m = MZ.Auction(me, log=lambda *a: None)
    lots = [l for l in MZ.LOTS.values() if not l['loot'].startswith(('ship_', 'drone_'))]
    m.settle(now)
    if what == 'lot':
        lot = lots[x % len(lots)]
        m.answer('AuctionBidRequest', {'type': lot['type'], 'lootId': lot['loot'], 'price': m.next_bid(lot, now) + 7 * x}, now)
    f = m.list_cmd(now)[1]                                  # the lots somebody bid on, and the last of the history
    lots = [[l[k] for k in ('id', 'type', 'highestBid', 'highestBidderId', 'highestBidderName', 'myBid')] for l in f['auctionList'] if l['highestBid']]
    return [now, me.d['pilot']['credits'], len(f['auctionList']), len(f['myBidList']), lots, len(f['historyList']),
            [[h[k] for k in ('winnerId', 'currendBid', 'lootId', 'auctionStartTime')] for h in f['historyList'][:10]]]


def clan_act(y, me, what, x, now):
    kl = KL.Clan(me, log=lambda *a: None)
    k, all_ = kl.k, list(KL.CLANS.values())
    if what == 'found':
        kl.handle('FoundClanRequest', dict(clanTag='P%d' % x, clanName='Players %d' % x, clanDescription='pvp'))
    elif what == 'apply' and all_:
        kl.handle('ApplyClanRequest', dict(clanId=all_[x % len(all_)]['id'], message='hello'))
    elif what in ('accept', 'decline') and k:
        for b in list(k['applications']):
            kl.handle('ApplyAcceptRequest' if what == 'accept' else 'ApplyDeclineRequest', dict(applyId=b['id']))
    elif what == 'offer' and k:
        kl.handle('ClanNewDiplomacyRequest', dict(diploClanID=all_[x % len(all_)]['id'], diploForm=x % 4, desc='please'))
    elif what == 'treaties' and k:
        for q in list(k['diplomacy_requests']):
            kl.handle('ClanEditDiploOfferRequest', dict(diploId=q['id'], status='allow' if x % 3 else 'deny'))
    elif what == 'leave_clan' and k and x < 12:
        kl.handle('DeleteClanRequest' if k['leader'] == 'captain' else 'LeaveClanRequest', {})
    elif what == 'help':
        for b in y.bots[x:x + 6]:
            b.memory.event('Captain', 'helped_me' if x % 3 else 'killed_me', now)
            b.memory.event(y.bots[x].name, 'helped_me' if x % 2 else 'killed_me', now, multiplier=3)


def act(y, me, what, x, now):
    if what == 'say':
        return say(y, me, *x, now)
    if what == 'cry':
        b = y.bots[x]
        return y.asks.append(('help', b, {'map': H.name(b.game_map)})) if b.online else None
    if what in SHOTS:
        return shot_act(YARD[0], what, x, now)
    if what in BIDS:
        return SEEN.append(auction_act(me, what, x, now))
    if what in KINDS:
        return clan_act(y, me, what, x, now)
    k = TP.find(uid=me.user_id)
    g = GR.group_of(me.user_id)
    if what == 'invite':
        x = y.bots[x].uid if x < len(y.bots) else x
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


out, SEEN, YARD, SAID, ADMIN = [], [], [None], [], [False]
import bot.admin_warnings as AW, bot.moderation as MOD, bot.weapons, mail as ML, map_links as H
AW.YM = types.SimpleNamespace(mi=lambda **k: ADMIN[0], is_open=lambda: False)
for name, package, state, now, steps, every, player, script, records in packs():
    if ONLY and name != ONLY:
        continue
    steps = steps[:TICKS]
    first = copy.deepcopy([package, state, records])
    REAL[0] = bool(records)
    MZ.RESULT.clear(); SEEN.clear()
    KL.random.seed('book')
    KL.CLANS.clear(); KL.DELETED.clear(); KL.CLANS.update((k['id'], k) for k in records)
    me = Player(*player)
    session = types.SimpleNamespace(profile=me, world=None, send=lambda *a: None)
    TP.GAME = types.SimpleNamespace(PROFILE=me, CURRENT=session)
    GR._seq[0] = 0; GR.GROUPS.clear(); GR.MEMBER.clear(); GR.INVITES.clear(); GR.DEATHS.clear(); GO.ORDERS.clear()
    MD.LOBBY.clear(); MD._pvp_t[0] = 0.0; B._event_maps.update(t=-1e9, maps={}); K._map_cache.clear(); LT._active.clear(); EV._on.update(t=0, section=[], active=set())
    START[0] = now
    Y[0], NOW[0] = None, random.Random('crowd')
    CROWD[0] = NOW[0]
    TALK.say = SAY if name == 'talk' else SILENT
    SAID.clear()
    path = os.path.join(tempfile.mkdtemp(), 'state.json')
    json.dump(state, open(path, 'w'))
    y = Manager.__new__(Manager)
    Y[0] = y
    if name != 'talk':
        y.front_call = Everything()
    y.__init__(package, path, log=lambda *a: print(*a, file=sys.stderr) if 'rror' in str(a) or 'File' in str(a) else None, now=now)
    y.state_path = None
    y.society = True
    y.chat = Chat() if name == 'talk' else None
    MGR.ACTIVE, YARD[0] = y if name == 'talk' else None, None
    if name == 'stations':
        MGR.ACTIVE = y
        CB.SHARED['next'] = 0.0
        YARD[0] = c = CB.Cbs(me, None, lambda *a: None)
        c.starmap_msgs = lambda: []
        c.asset_module = lambda uid, c=c: module_there(c, uid)
        c.asteroids
    TP.BOTS = lambda: {b.uid: SO.person(b, TP) for b in y.bots if b.saved}
    rows, seen = [[now, [digest(b) for b in y.bots]]], {}
    for i, dt in enumerate(steps):
        now += dt
        y.now = now
        ADMIN[0] = False
        for _, what, x in (s for s in script if s[0] == i):
            act(y, me, what, x, now)
        GR.update(now)
        if YARD[0] is not None:
            YARD[0].tick(now)
        y.tick(now)
        for b in y.bots:
            for e in b.events:
                if 'group' in e['type'] or 'auction' in e['type'] or 'clan' in e['type'] or 'cbs' in e['type'] or e['type'].startswith(('appl', 'diplo', 'resign')):
                    seen[id(e), e['type'], e['t']] = e
        if FULL and i >= FROM or (i + 1) % every == 0:
            rows.append([now, [digest(b) for b in y.bots]] + ([copy.deepcopy(list(KL.CLANS.values())), yard(me)] if FULL else []))
    count = {}
    for _, kind, _ in seen:
        count[kind] = count.get(kind, 0) + 1
    print(name, count, len(GR.GROUPS), 'groups', file=sys.stderr)
    out.append(dict(name=name, package=first[0], saved=first[1], start=rows[0][0], steps=steps, player=player, orders=ORDERS, script=script, rows=rows, end=[record(b) for b in y.bots], contacts=lists(me.d.get('contacts')), clans=first[2], last=list(KL.CLANS.values()), pilot=me.d['pilot'], said=copy.deepcopy(SAID) if name == 'talk' else None,
                    letters=[[m['sender'], m['subject'], m['text']] for m in reversed(me.d.get('mailer', {}).get('incoming', ())) if m['sender']], auctions=copy.deepcopy(SEEN), yard=yard(me)))
sys.stdout = OUT
print(json.dumps(out, separators=(',', ':')))
