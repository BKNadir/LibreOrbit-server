"""Writes crates/lo-game/tests/data/boss_run.json: OpenOrbit's world_boss.py on a fake map. Whole battles (the Fortress destroyed, escaped, left
and taken up again from the session or from the save, a pilot destroyed), then the window, the portal and the end of the event with a random save.
The instants are local times of June 2026, while the event runs, so the fixture does not depend on the time zone.

Usage: python3 -I gen_boss_fixture.py <OpenOrbit> > boss_run.json"""
import datetime, json, os, random, sys, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fake import *
import pve_common
import world_boss as WB, world as W

KINDS, CAL, D = W.CFG['types'], WB.CAL, WB.D


class Today(datetime.date):
    @classmethod
    def today(cls):
        t = datetime.datetime.fromtimestamp(clock.now)
        return datetime.date(t.year, t.month, t.day)


laters = []
WB.time = clock
WB.datetime = types.SimpleNamespace(date=Today, timedelta=datetime.timedelta, datetime=datetime.datetime)
WB.threading = types.SimpleNamespace(Timer=lambda sec, fn: types.SimpleNamespace(start=fn))
at_clock = lambda fn: lambda key, now=None: fn(key, clock.now if now is None else now)
WB.CAL = types.SimpleNamespace(active=lambda now=None: CAL.active(clock.now if now is None else now), period=at_clock(CAL.period),
                               time_left=at_clock(CAL.time_left))
always = [False]
WB.SET = types.SimpleNamespace(get=lambda k: always[0], multiplier=lambda *a: 1.0)


class Foe:
    def __init__(self, uid, tip, x, y):
        self.id, self.tip, self.d = uid, tip, KINDS[tip]
        self.hp, self.shield, self.taken, self.alive, self.engaged, self.hp_floor = self.d['hp'], self.d['shield'], 0, True, False, 0
        self.mover = W.Mover(x, y)
        self.invulnerable = self.damage_reduction = None


class Space(World):
    CFG_TYPES = KINDS
    hid = 77

    def __init__(self, map_id, p, strength):
        World.__init__(self, map_id, p)
        self.boxes, self.laters, self.gate, self.n_box, self.strength = {}, [], None, 0, strength
        self.items = types.SimpleNamespace(alien_mine=lambda loot, x, y, owner, now: self.ev.append(['mine', owner, loot, x, y]))

    later = lambda self, sec, fn: self.laters.append((clock.now + sec, fn))
    hurt_hero = lambda self, dmg, n, atype=1: [('got', 'strike', n.id, dmg)]
    hero_effect = lambda self, kind, sec, value, source: self.ev.append(['boost', kind, sec, value, source])

    def laser_damage(self, ammo, target):
        assert target.tip == WB.FORTRESS
        return self.strength, 0

    def drop_box(self, kind, x, y, content, life):
        self.n_box += 1
        self.boxes[self.n_box] = {}
        self.ev.append(['box', self.n_box, kind, x, y, life])
        return self.n_box

    def spawn_npc_at(self, tip, x, y, prep=None, wave=False):
        if prep is None:                                                    # only there to measure the pilot's strength
            return Foe(0, tip, x, y)
        self.uid += 1
        n = Foe(self.uid, tip, int(x), int(y))
        prep(n)
        self.npcs[n.id] = n
        self.ev.append(['spawn', n.id, tip, int(x), int(y), n.d['hp'], n.d['shield'], n.d['damage']])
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
        """`hit_npc`, without what does not matter here."""
        if n.invulnerable and n.invulnerable():
            dmg = 0
        if n.damage_reduction:
            dmg = int(dmg * max(0.0, 1 - n.damage_reduction()))
        had, to_shield = n.hp + n.shield, min(n.shield, int(round(dmg * 0.7)))
        n.shield -= to_shield
        n.hp = max(0, n.hp - (dmg - to_shield))
        if n.hp_floor and n.hp < n.hp_floor:
            n.hp = n.hp_floor
            n.at_floor(n)
        if dmg > 0:
            n.taken += max(0, had - n.hp - n.shield)
            n.damage_hook(max(0, int(had - n.hp - n.shield)))

    def events(self):
        logs, rest = [], []
        for e in self.ev:
            if e[0] == 'log':
                logs.append(e[1])
            elif e[:2] == ['got', 'gone']:
                if rest and rest[-1][0] == 'gone':
                    rest[-1][1] = sorted(rest[-1][1] + [e[2]])
                else:
                    rest.append(['gone', [e[2]]])
            else:
                rest.append(e)
        self.ev = []
        return json.loads(json.dumps([logs, rest]))

    def big(self):
        return [n for n in self.npcs.values() if n.tip != WB.HARBINGER]

    def shown(self):
        now = clock.now
        return {n.id: list(n.mover.pos(now)) + [n.hp, n.shield, n.taken] for n in self.npcs.values()}

    def held(self):
        """What the map must know of each big one after the step."""
        return {n.id: [n.hp, n.shield, bool(n.invulnerable()), n.hp_floor, n.damage_reduction() if n.damage_reduction else 0] for n in self.big()}


def local(v):
    """The instants as local times; the time in battle to the millisecond."""
    if isinstance(v, dict):
        return {k: round(x, 3) if k == 'sec' else local(x) for k, x in v.items()}
    if isinstance(v, (list, tuple)):
        return [local(x) for x in v]
    if isinstance(v, float) and v > 1.7e9:
        return datetime.datetime.fromtimestamp(v).isoformat(timespec='milliseconds')
    return v


def when(t):
    clock.now = round(t.timestamp(), 3)
    return datetime.datetime.fromtimestamp(clock.now).isoformat(timespec='milliseconds')


keep = lambda p: json.loads(json.dumps(dict(world_boss=local(p.d.get('world_boss')), other_items=p.d.get('other_items'))))


def pilot(n, st):
    p = profile()
    p.d['pilot'].update(factionId=S.choice((1, 2, 3)), userId=77, userName='Pilot %d' % n)
    p.d['ship'].update(shield=20000, shieldMax=50000, speed=310)
    p.d['other_items'] = {}
    if st is not None:
        p.d['world_boss'] = json.loads(json.dumps(st))
    p.titles = []
    return p


def boss(p, lines):
    shop = types.SimpleNamespace(prize=lambda loot, n: [('prize', dict(loot=loot, n=n))], money_msgs=lambda: [('money', {})])
    v = WB.WorldBoss(p, shop, types.SimpleNamespace(home=lambda: WB.GALAXY.HOME_MAP[p.d['pilot']['factionId']]), lines.append)
    v.titles = lambda t: p.titles.append(t) or []
    return v


def changes(old, new):
    """What changed since the last step; `None`: it left."""
    out = {k: v for k, v in new.items() if old.get(k) != v}
    out.update({k: None for k in old if k not in new})
    return out


def visit(v, p, w, t, end, strong):
    """The pilot's stay on the map: -> the steps, the time after."""
    seen, kept = {}, {}
    r, steps, idle, stop_at = v.run, [], 0, S.randrange(60, 330)
    w.ship = (w.map_w // 2 + 300, w.map_h // 2 + 1500)
    died, prep = None, r.phase == 'prep'
    while idle < 4 and len(steps) < 900:
        slow = r.phase == 'finished' or (r.phase == 'prep' and len(steps) > 40)
        t += datetime.timedelta(seconds=S.choice((9.1, 17.3)) if slow else S.choice((0.4, 0.4, 1.3, 2.9)))
        now, act = when(t), None
        fight = r.phase in (1, 2, 3, 4)
        if S.random() < 0.3:
            f = r.fortress
            at = S.choice([(r.cx, r.cy), (S.randrange(w.map_w), S.randrange(w.map_h))] + ([f.mover.pos(clock.now)] * 2 if f else [])
                          + [g.mover.pos(clock.now) for g in r.guardians[:2]])
            w.ship = (int(at[0]) + S.randrange(-300, 300), int(at[1]) + S.randrange(-300, 300))
        p.d['ship']['hitPoints'] = S.choice((100000, 100000, 85000, 60000, 500))
        hull = p.d['ship']['hitPoints']
        if w.hero_dead:
            pass
        elif S.random() < 0.004 and end == 'dead':
            act, w.hero_dead, died = ['death'], True, len(steps)
            assert r.on_death() is None
        elif w.boxes and S.random() < 0.3:
            h = S.choice(sorted(w.boxes))
            act = ['box', h]
            w.send(w.boxes.pop(h)['al'](None))
        elif S.random() < 0.6 and w.npcs:
            f, small = r.fortress, [n for n in w.npcs.values() if n.tip == WB.HARBINGER]
            up = [g for g in r.guardians if g.alive]
            if small and (not fight or S.random() < 0.2):
                n = S.choice(small)
                x, y = S.randrange(9000), S.randrange(9000)
                act = ['kill', n.id, n.tip, x, y]
                del w.npcs[n.id]
                n.alive = False
                w.send(v.on_kill(w, n, x, y))
            elif fight:
                n = S.choice(up) if up and S.random() < (0.85 if r.phase == 1 else 0.3) else f
                whole = n.d['hp'] + n.d['shield']
                w.hit(n, int(whole * S.uniform(0.3, 0.8)) if n is not f else int(whole * S.uniform(0.01, 0.06) * strong))
                act = ['hit', n.id]
                if n.hp <= 0:
                    del w.npcs[n.id]
                    n.alive = False
                    act = ['kill', n.id, n.tip] + list(n.mover.pos(clock.now))
                    w.send(v.on_kill(w, n, 100, 200))
        shown = w.shown()
        w.due()
        r.tick(clock.now)
        held = w.held()
        steps.append([now, [w.ship[0], w.ship[1], w.hero_dead, hull], act, changes(seen, shown), w.events(), changes(kept, held),
                      [p.d['ship'][k] for k in ('hitPoints', 'shield')]])
        seen, kept = shown, held
        idle += r.phase == 'closed'
        if len(steps) == stop_at and end in ('left', 'relog') or died is not None and len(steps) > died + 15:
            break
    return steps, t


runs = []
for n in range(15):
    end = ('killed', 'left', 'escape', 'relog', 'dead')[n % 5]
    always[0] = n % 7 == 6
    day, hour = S.randrange(18, 29), S.choice((9, 11, 16, 19, 20, 22))
    t = datetime.datetime(2026, 6, day, hour) + datetime.timedelta(seconds=S.choice((0.4, 130.5, 320, 505)))
    start = when(t)
    old = dict(day='2026-06-%d' % (day - S.randrange(2)), claimed={'1': S.randrange(4)}, total=S.randrange(10 ** 7), tier=S.choice((0, 7, 18, 20)))
    p = pilot(n, S.choice((None, old)))
    before, who, seed, lines = keep(p), dict(p.d['pilot']), S.randrange(1 << 30), []
    ship = dict(p.d['ship'])
    random.seed(seed)
    v, visits = boss(p, lines), []
    strong = 0.2 if end == 'escape' else 2.5
    for turn in range(3):
        strength = int(S.uniform(3e3, 2.5e5))
        w = Space(WB.MAP, p, strength)
        v.log = w.log
        v.change_map = lambda home, at, how: w.ev.append(['home', home])
        came = when(t)
        w.send(v.attach(w))
        if not v.run:
            visits.append(dict(came=came, first=w.events(), steps=None, saved=keep(p)))
            break
        first = w.events()
        steps, t = visit(v, p, w, t, end if turn == 0 else 'killed', strong)
        power, again = v.run.s, json.loads(json.dumps(v.run.resend_msgs()))
        p.d['ship']['hitPoints'] = 100000
        v.attach(Space(5, p, 0))
        relog = end == 'relog' and turn == 0
        if relog:
            v = boss(p, lines)
        visits.append(dict(came=came, first=first, power=power, steps=steps, again=again, relog=relog, saved=keep(p)))
        t += datetime.timedelta(seconds=S.choice((5, 40)))
    runs.append(dict(end=end, pilot=who, ship=ship, always=always[0], seed=seed, before=before, visits=visits, titles=p.titles))

asks = []
for n in range(300):
    always[0] = S.random() < 0.15
    what = S.choice(('door', 'info', 'info', 'tick'))
    t = datetime.datetime(2026, S.choice((6, 6, 7)), S.randrange(1, 30), S.randrange(24), S.choice((S.randrange(60), S.randrange(30))), S.randrange(60))
    now = when(t)
    day = lambda k: (t - datetime.timedelta(days=k)).date().isoformat()
    st = S.choice((None, {}, dict(day=day(S.randrange(2)), claimed={'1': 2, '3': 1}, total=S.randrange(10 ** 7), tier=S.randrange(21), h_ref=S.choice((0, 9 * 10 ** 6)))))
    if st and S.random() < 0.6:
        st['period'] = 5.0
    p = pilot(n, st)
    if S.random() < 0.6:
        p.d['other_items'] = {D['part']: S.randrange(1, 900)}
    before, who, seed, lines, later = keep(p), dict(p.d['pilot']), S.randrange(1 << 30), [], []
    v = boss(p, lines)
    v.send = later.extend
    p.gain = lambda honor, reason: lines.append('honor %d' % honor)
    random.seed(seed)
    w, to = Space(5, p, 0), []
    if what == 'door':
        v.portal_window({}, w, lambda *a: to.append(a))
    elif what == 'tick':
        w.send(v.tick(clock.now))
    else:
        w.send(v.handle('PublicWorldBossRequest', {}))
    asks.append(dict(what=what, now=now, always=always[0], pilot=who, before=before, seed=seed, to=to[0] if to else None, events=w.events()[1],
                     later=json.loads(json.dumps(later)), log=lines, after=keep(p)))

print(json.dumps(dict(runs=runs, asks=asks), separators=(',', ':')))
