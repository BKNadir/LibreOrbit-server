"""Writes crates/lo-game/tests/data/apotheosis_run.json: OpenOrbit's apotheosis.py on a fake map. Whole fights (Emperor Kristallon destroyed,
escaped, left and taken up again from the session or from the save, a pilot destroyed), then the weeks, the windows, the collection, the window
and the portal with a random save. The instants are local times, so the fixture does not depend on the time zone.

Usage: python3 -I gen_apotheosis_fixture.py <OpenOrbit> > apotheosis_run.json"""
import datetime, json, os, random, sys, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fake import *
import pve_common
import apotheosis as AP, world as W

KINDS, CAL, D = W.CFG['types'], AP.CAL, AP.D
AP.time = clock
at_clock = lambda fn: lambda key, now=None: fn(key, clock.now if now is None else now)
AP.CAL = types.SimpleNamespace(active=lambda now=None: CAL.active(clock.now if now is None else now), time_left=at_clock(CAL.time_left))
always = [False]
AP.SET = types.SimpleNamespace(get=lambda k: always[0], multiplier=lambda *a: 1.0)


class Foe:
    def __init__(self, uid, tip, x, y):
        self.id, self.tip, self.d = uid, tip, KINDS[tip]
        self.hp, self.shield, self.taken, self.alive = self.d['hp'], self.d['shield'], 0, True
        self.mover = W.Mover(x, y)


class Space(World):
    CFG_TYPES = KINDS
    hid = 77

    def __init__(self, map_id, p, strength):
        World.__init__(self, map_id, p)
        self.laters, self.gate, self.strength = [], None, strength

    later = lambda self, sec, fn: self.laters.append((clock.now + sec, fn))
    hurt_hero = lambda self, dmg, n, atype=1: [('got', 'strike', n.id, dmg)]
    hero_effect = lambda self, kind, sec, value, source: self.ev.append(['effect', kind, sec, value, source])
    laser_damage = lambda self, ammo, target: (self.strength, 0)
    random_spot = lambda self: (1000, 1000)

    def drop_box(self, kind, x, y, content, life):
        self.ev.append(['box', kind, x, y, life])

    def spawn_npc_at(self, tip, x, y, prep=None, wave=False):
        if prep is None:                                                    # only there to measure the pilot's strength
            return Foe(0, tip, x, y)
        self.uid += 1
        n = Foe(self.uid, tip, int(x), int(y))
        prep(n)
        self.npcs[n.id] = n
        self.ev.append(['spawn', tip, int(x), int(y), n.d['hp'], n.d['shield'], n.d['damage']])
        return n

    def remove_npc(self, n):
        n.alive = False
        if not n.id:
            return []
        self.npcs.pop(n.id, None)
        return [('got', 'gone', n.id)]

    def due(self):
        now, self.laters = [x for x in self.laters if x[0] <= clock.now], [x for x in self.laters if x[0] > clock.now]
        for _, fn in now:
            fn()

    def hit(self, n, dmg):
        had, to_shield = n.hp + n.shield, min(n.shield, int(round(dmg * 0.7)))
        n.shield -= to_shield
        n.hp = max(0, n.hp - (dmg - to_shield))
        n.taken += had - n.hp - n.shield
        n.damage_hook(had - n.hp - n.shield)

    def events(self):
        logs = [e[1] for e in self.ev if e[0] == 'log']
        rest, self.ev = [e for e in self.ev if e[0] != 'log'], []
        return json.loads(json.dumps([logs, rest]))


def local(v):
    if isinstance(v, dict):
        return {k: local(x) for k, x in v.items()}
    if isinstance(v, float) and v > 1.7e9:
        return datetime.datetime.fromtimestamp(v).isoformat(timespec='milliseconds')
    return v


def when(t):
    clock.now = round(t.timestamp(), 3)
    return datetime.datetime.fromtimestamp(clock.now).isoformat(timespec='milliseconds')


keep = lambda p: json.loads(json.dumps(local(p.d.get('apotheosis'))))
week = lambda t: '%d-W%02d' % t.isocalendar()[:2]


def pilot(n, st):
    p = profile()
    p.d['pilot'].update(factionId=S.choice((1, 2, 3)), userId=77, userName='Pilot %d' % n)
    p.d['ship'].update(shield=20000, shieldMax=50000, speed=310)
    p.d['other_items'] = {}
    if st is not None:
        p.d['apotheosis'] = json.loads(json.dumps(st))
    p.titles = []
    return p


def event(p, w):
    def prize(loot, n):
        if loot == AP.KEY:
            p.d['other_items'][loot] = p.d['other_items'].get(loot, 0) + n
        return [('prize', dict(loot=loot, n=n))]
    v = AP.Apotheosis(p, types.SimpleNamespace(prize=prize), types.SimpleNamespace(home=lambda: AP.GALAXY.HOME_MAP[p.d['pilot']['factionId']]),
                      lambda s: v.at.log(s))
    v.at = w
    v.titles = lambda t: p.titles.append(t) or []
    return v


def visit(v, p, w, t, end, strong):
    r, steps, idle, stop_at = v.run, [], 0, S.randrange(60, 330)
    w.ship, died = (w.map_w // 2 + 300, w.map_h // 2 + 1500), None
    while idle < 3 and len(steps) < 700:
        slow = r.phase == 'finished' or end == 'escape' and len(steps) > 250
        t += datetime.timedelta(seconds=S.choice((9.1, 17.3)) if slow else S.choice((0.4, 0.4, 1.3, 2.9)))
        now, act, b = when(t), None, r.boss
        if S.random() < 0.3:
            at = S.choice([(r.cx, r.cy), (S.randrange(w.map_w), S.randrange(w.map_h))] + ([b.mover.pos(clock.now)] * 2 if b else [])
                          + ([r.guide] * 3 if r.guide else []))
            w.ship = (int(at[0]) + S.randrange(-700, 700), int(at[1]) + S.randrange(-700, 700))
        if b and b.alive and S.random() < 0.05:
            b.mover = W.Mover(b.mover.pos(clock.now)[0] + S.randrange(-900, 900), b.mover.pos(clock.now)[1] + S.randrange(-900, 900))
        hull = p.d['ship']['hitMax'] = S.choice((100000, 100000, 85000, 512345))
        if w.hero_dead:
            pass
        elif S.random() < 0.01 and end == 'dead':
            act, w.hero_dead, died = ['death'], True, len(steps)
            assert r.on_death() is None
        elif b and b.alive and r.phase == 'combat' and S.random() < 0.5:
            w.hit(b, int((b.d['hp'] + b.d['shield']) * S.uniform(0.001, 0.03) * strong))
            act = ['hit']
            if b.hp <= 0:
                b.alive = False
                x, y = S.randrange(9000), S.randrange(9000)
                act = ['kill', x, y]
                del w.npcs[b.id]
                w.send(v.on_kill(w, b, x, y))
        shown = [list(b.mover.pos(clock.now)) + [b.hp, b.shield, b.taken]] if b and b.alive else []
        w.due()
        r.tick(clock.now)
        steps.append([now, [w.ship[0], w.ship[1], w.hero_dead, hull], act, shown, w.events()])
        idle += r.phase == 'closed'
        if len(steps) == stop_at and end in ('left', 'relog') or died is not None and len(steps) > died + 15:
            break
    return steps, t


SEASON = [d for d in (datetime.datetime(2026, 1, 1) + datetime.timedelta(days=k) for k in range(365)) if AP.EVENT in CAL.active((d + datetime.timedelta(hours=12)).timestamp())]
assert SEASON
runs = []
for n in range(15):
    end = ('killed', 'left', 'escape', 'relog', 'dead')[n % 5]
    always[0] = n % 7 == 6
    t = S.choice([d for d in SEASON if d.weekday() < 5]) + datetime.timedelta(hours=S.choice((9, 15, 21)), seconds=S.choice((0.4, 130.5, 320)))
    start = when(t)
    st = dict(week=week(t), level=S.randrange(1, 13), defeats=S.randrange(4), participation=S.randrange(4), last_hit=S.choice((0, 1, 18)),
              damage=S.randrange(10 ** 6), windowed=t.replace(hour=t.hour - t.hour % 2, minute=0, second=0, microsecond=0).timestamp(), points=1000, state='boss',
              boss_start=clock.now - S.choice((2.5, 40, 300)))
    if always[0]:
        st['windowed'] = clock.now - clock.now % AP.SLICE
    p = pilot(n, st)
    before, who, seed, visits = keep(p), dict(p.d['pilot']), S.randrange(1 << 30), []
    random.seed(seed)
    v = event(p, None)
    for turn in range(3):
        w = v.at = Space(AP.MAP, p, int(S.uniform(3e3, 2.5e5)))
        v.change_map = lambda home, at, how: v.at.ev.append(['home', home])
        came = when(t)
        w.send(v.attach(w))
        if not v.run:
            visits.append(dict(came=came, first=w.events(), steps=None, saved=keep(p)))
            break
        first = w.events()
        steps, t = visit(v, p, w, t, end if turn == 0 else 'killed', 0.05 if end == 'escape' else 0.5 if end != 'killed' and turn == 0 else 1.5)
        power = v.run.s / (1 + D['level_multiplier'] * (v.run.lv - 1))
        again = json.loads(json.dumps(v.run.resend_msgs()))
        # what the session keeps when the pilot leaves: `ensure` on the next map is one of the requests below
        v.saved = v.run.snapshot() if v.run.boss and v.run.boss.alive else None
        v.run = None
        relog = end == 'relog' and turn == 0
        if relog:
            v = event(p, None)
        visits.append(dict(came=came, first=first, power=power, steps=steps, again=again, relog=relog, saved=keep(p)))
        t += datetime.timedelta(seconds=S.choice((5, 40)))
    runs.append(dict(end=end, pilot=who, always=always[0], seed=seed, before=before, visits=visits, titles=p.titles))

asks = []
for n in range(500):
    always[0] = S.random() < 0.15
    what = S.choice(('door', 'info', 'info', 'tick', 'tick', 'kill', 'kill', 'portals'))
    day = S.choice(SEASON) if S.random() < 0.85 else datetime.datetime(2026, S.randrange(1, 13), S.randrange(1, 28))
    t = day + datetime.timedelta(hours=S.choice((S.randrange(24), 9, 15)), seconds=S.randrange(3600))
    now = when(t)
    open_, a, *_ = AP.window(clock.now)
    st = S.choice((None, {}, dict(week=week(t - datetime.timedelta(days=S.choice((0, 0, 0, 7)))), level=S.randrange(1, 13), defeats=S.randrange(5),
                                  participation=S.randrange(4), last_hit=S.randrange(3), damage=S.choice((0, 5000)),
                                  windowed=S.choice((a, a, 5.0)), points=S.choice((0, 340, 950, 990)), state=S.choice(('collecting', 'collecting', 'boss', 'finished')),
                                  boss_start=clock.now - S.choice((5, 400, 2500)))))
    if st and S.random() < 0.3:
        st['resume'] = dict(ratio=0.375, hp=0.5, shield=0.1, damage=400, s=1.5, end_time=clock.now + 900)
    p = pilot(n, st)
    before, who, seed, to = keep(p), dict(p.d['pilot']), S.randrange(1 << 30), []
    w = Space(5, p, 0)
    v = event(p, w)
    random.seed(seed)
    if what == 'door':
        v.portal_window({}, w, lambda *x: to.append(x))
    elif what == 'tick':
        w.send(v.tick(clock.now))
    elif what == 'info':
        (_, f), = msgs = v.handle('ApotheosisProgressRequest', {})
        f['nextResetTime'] = local(f['nextResetTime'] / 1000.0)
        w.send(msgs)
    elif what == 'portals':
        to = [S.choice((1, 5, 9, 2, 510)), dict(posX=S.randrange(20000), posY=S.randrange(12000))]
        to.append(v.portals(*to))
    else:
        to = S.choice((10, 20, 50, 100))
        n = types.SimpleNamespace(id=1, apo=('79', to))
        v.world, v.spawned = w, {1}
        w.send(v.on_kill(w, n, 1, 2))
        to = [to, bool(w.laters)]
    asks.append(dict(what=what, now=now, always=always[0], pilot=who, before=before, seed=seed, to=to, events=w.events(), after=keep(p), titles=p.titles))

spots = {}
for m in range(1, 30):
    w = Space(m, pilot(0, None), 0)
    v = event(w.p if hasattr(w, 'p') else pilot(0, None), w)
    v.spawn_collect(w)
    spots[m] = w.events()[1]
print(json.dumps(dict(runs=runs, asks=asks, spots=spots), separators=(',', ':')))
