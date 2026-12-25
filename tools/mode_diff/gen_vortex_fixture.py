"""Writes crates/lo-game/tests/data/vortex_run.json: OpenOrbit's vortex.py on a fake map. Whole sessions (evacuated, as the treasure holder too, carried to the end, left under
way, destroyed and repaired, entered late), then the portal, the window, the shop and the end of the event with a random save. The instants are
local times of November 2026, while the event runs (until the 20th), so the fixture does not depend on the time zone.

Usage: python3 -I gen_vortex_fixture.py <OpenOrbit> > vortex_run.json"""
import datetime, json, os, random, sys, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fake import *
import vortex as VG, world as W

VG.time = clock
KINDS = W.CFG['types']
CAL = VG.CAL
at_clock = lambda fn: lambda key, now=None: fn(key, clock.now if now is None else now)
VG.CAL = types.SimpleNamespace(active=lambda now=None: CAL.active(clock.now if now is None else now), period=at_clock(CAL.period),
                               time_left=at_clock(CAL.time_left))
always = [False]
VG.always_open = lambda: always[0]
D = VG.D
COIN, VIP = VG.COIN, D['vip_item']


class Foe:
    def __init__(self, uid, tip, x, y):
        self.id, self.tip, self.d, self.x, self.y = uid, tip, KINDS[tip], x, y


class Space(World):
    CFG_TYPES = KINDS
    hid = 77
    death_time = None

    def __init__(self, map_id, p):
        World.__init__(self, map_id, p)
        self.boxes, self.laters, self.gate, self.n_box = {}, [], None, 0

    later = lambda self, sec, fn: self.laters.append((clock.now + sec, fn))

    def drop_box(self, kind, x, y, content, life):
        self.n_box += 1
        self.boxes[self.n_box] = dict(tip=kind)
        self.ev.append(['box', self.n_box, kind, int(x), int(y), life])
        return self.n_box

    def spawn_npc_at(self, tip, x, y, prep=None, wave=False):
        if tip == VG.ZONE_TYPE:
            n = Foe(-1, tip, x, y)
            prep(n)
            assert n.hidden
            self.ev.append(['zone', x, y])
            return n
        self.uid += 1
        n = Foe(self.uid, tip, int(x), int(y))
        self.npcs[n.id] = n
        self.ev.append(['spawn', n.id, tip, int(x), int(y)])
        return n

    def repair_options(self):
        return self.gate.repair_texts(13)[3][1].get('COUNTDOWN', 0) if 13 in self.gate.repair_offers() else None

    def due(self):
        now, self.laters = [x for x in self.laters if x[0] <= clock.now], [x for x in self.laters if x[0] > clock.now]
        for _, fn in now:
            fn()

    def events(self):
        """-> the log, then the rest: the two are not in the same order everywhere."""
        logs, rest = [], []
        for e in self.ev:
            if e[0] == 'log':
                logs.append(e[1])
                continue
            if e[0] == 'send':
                name, f = e[1][0], e[1][1]
                if name == 'RemoveCollectableCommand':
                    if rest and rest[-1][0] == 'gone':
                        rest[-1][1] = sorted(rest[-1][1] + [f['hash']])
                    else:
                        rest.append(['gone', [f['hash']]])
                    continue
                if name == 'VisualModifierCommand' and f['userId'] == -1:
                    if not f['activated'] and rest[-1] != ['zones off']:
                        rest.append(['zones off'])
                    continue
                e = ['repairs', f['options']] if name == 'KillScreenUpdateCommand' else ['send', list(e[1])]
            rest.append(e)
        self.ev = []
        return json.loads(json.dumps([logs, rest]))


def when(t):
    clock.now = round(t.timestamp(), 3)
    return datetime.datetime.fromtimestamp(clock.now).isoformat(timespec='milliseconds')


def pilot(n, vip, coins, st):
    p = profile()
    p.d['pilot'].update(factionId=S.choice((1, 2, 3)), userId=77, userName='Pilot %d' % n, level=S.choice((12, 13, 20)))
    p.d['other_items'] = dict([(VIP, 1)] * vip + [(COIN, coins)] * bool(coins))
    if st is not None:
        p.d['vortex'] = json.loads(json.dumps(st))
    p.titles = []
    return p


def vortex(p, lines):
    shop = types.SimpleNamespace(resource_msgs=lambda loot, total, n: [('res', dict(loot=loot, total=total, n=n))],
                                 reward=lambda loot, n: [('got', dict(loot=loot, n=n))], prize=lambda loot, n: [('prize', dict(loot=loot, n=n))],
                                 money_msgs=lambda: [('money', {})])
    v = VG.Vortex(p, shop, types.SimpleNamespace(home=lambda: VG.GALAXY.HOME_MAP[p.d['pilot']['factionId']]), lines.append)
    v.titles = lambda t: p.titles.append(t) or []
    return v


keep = lambda p: json.loads(json.dumps({k: p.d.get(k) for k in ('vortex', 'other_items')}))
about = lambda p: {k: p.d['pilot'][k] for k in ('factionId', 'userId', 'userName', 'level')}
state = lambda **k: dict(dict(week='2026-W46', earnings=0, claimed={}), **k)
runs = []
for n in range(16):
    end = ('out', 'holder', 'time', 'holder', 'left', 'out')[n % 6]
    always[0] = n % 5 == 4
    day, hour = S.choice(((10, 9), (11, 13), (12, 20), (14, 20), (13, 20)))
    begin = datetime.datetime(2026, 11, day, hour)
    t = begin + datetime.timedelta(seconds=S.choice((0.4, 3, 130.5, 505)))
    st = state(earnings=S.choice((0, 9000, 10900, 15300)))
    start = when(t)
    if n % 7 == 6:
        st['boss_session'] = begin.timestamp()
    p = pilot(n, n % 3 == 1, 0, st)
    before, who, seed, lines = keep(p), about(p), S.randrange(1 << 30), []
    if 'boss_session' in st:
        before['vortex']['boss_session'] = 'start'
    random.seed(seed)
    v = vortex(p, lines)
    w = Space(VG.MAP, p)
    v.log = w.log
    v.change_map = lambda home, at, how: w.ev.append(['home', home])
    w.send(v.attach(w))
    r, first, steps, after, stop_at = v.run, w.events(), [], 0, S.randrange(100, 260)
    w.ship, dead_until = (3000, 3000), None
    while after < 5 and len(steps) < 700:
        t += datetime.timedelta(seconds=S.choice((0.4, 1.3, 2.9, 4.7)))
        now, killed, taken, act = when(t), [], [], None
        if w.hero_dead and S.random() < 0.3:
            spot = r.repair(13)
            act = ['repair', spot]
            if spot:
                w.hero_dead, w.ship = False, spot
        elif not w.hero_dead and S.random() < (0.003 if end == 'holder' else 0.012):
            act = ['death']
            w.hero_dead = True
            r.on_death()
            w.death_time = clock.now
        if not w.hero_dead and not r.left:
            if r.zones and end != 'time' and (end != 'holder' or r.holder) and S.random() < (0.97 if end == 'holder' else 0.7):
                z = r.zones[0]
                w.ship = (z[0] + 100, z[1] - 200)
            elif S.random() < 0.5:
                w.ship = (S.randrange(w.map_w), S.randrange(w.map_h))
            for a in list(w.npcs.values()):
                if S.random() < (0.2 if a.id == r.boss_id else 0.03):
                    del w.npcs[a.id]
                    killed.append([a.id, a.tip, S.randrange(9000), S.randrange(9000)])
                    w.send(v.on_kill(w, a, *killed[-1][2:]))
            for h in list(w.boxes):
                if S.random() < 0.04:
                    b = w.boxes.pop(h)
                    c = b['al'].__defaults__[0]
                    taken.append([h, c])
                    w.send(b['al'](b))
        w.jumping = S.random() < 0.01
        w.due()
        r.tick(clock.now)
        steps.append([now, [w.ship[0], w.ship[1], w.hero_dead, w.jumping], act, killed, taken, w.events(), json.loads(json.dumps(r.resend_msgs())) if len(steps) % 9 == 0 else None])
        after += r.left
        if len(steps) == stop_at and end == 'left' and not r.left:
            break
    other = Space(5, p)
    msgs = v.attach(other)
    saved = keep(p)
    if saved['vortex'].get('boss_session'):
        saved['vortex']['boss_session'] = datetime.datetime.fromtimestamp(saved['vortex']['boss_session']).isoformat(timespec='milliseconds')
    runs.append(dict(end=end, pilot=who, always=always[0], start=start, session=begin.isoformat(timespec='milliseconds'), seed=seed, before=before,
                     first=first, steps=steps, left=json.loads(json.dumps(msgs)), after=saved, titles=p.titles))

asks = []
SHOPS = sorted(D['store'])
for n in range(400):
    always[0] = S.random() < 0.15
    what = S.choice(('door', 'info', 'shop', 'buy', 'buy', 'buy', 'tick'))
    t = datetime.datetime(2026, 11, S.randrange(1, 30), S.randrange(24), S.randrange(60), S.randrange(60))
    now = when(t)
    eid, ev = S.randrange(1, 14), S.choice(SHOPS)
    bought = {ev: {str(e): [S.choice((VG.period_key(k, clock.now), 'before')), S.randrange(4)]} for e, k in ((eid, S.randrange(1, 6)), (3, 3))}
    st = S.choice((None, {}, state(earnings=300, claimed=bought), state(week=VG.week_key(clock.now), earnings=500, claimed=bought)))
    p = pilot(n, S.random() < 0.5, S.choice((0, 150, 90000)), st)
    before, who, seed, lines = keep(p), about(p), S.randrange(1 << 30), []
    v = vortex(p, lines)
    random.seed(seed)
    w, to = Space(5, p), []
    if what == 'door':
        v.portal_window({}, w, lambda *a: to.append(a))
    elif what == 'tick':
        v.tick(clock.now)
    else:
        name = 'StrikeAndExitInfoRequest' if what == 'info' else 'ExchangeShopRequest'
        w.send(v.handle(name, dict(eventName=ev, action=int(what == 'buy'), eId=eid)))
    asks.append(dict(what=what, now=now, always=always[0], pilot=who, before=before, seed=seed, shop=ev, eid=eid, to=to[0] if to else None,
                     events=w.events()[1], log=lines, after=keep(p)))

print(json.dumps(dict(runs=runs, asks=asks), separators=(',', ':')))
