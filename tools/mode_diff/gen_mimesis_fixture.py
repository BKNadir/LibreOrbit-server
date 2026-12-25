"""Writes crates/lo-game/tests/data/mimesis_run.json: OpenOrbit's mimesis.py on a fake map. Whole escorts (won, too late, the freighter lost, left
under way, the pilot destroyed for a while), then the portal, the window and the seconds between, with a random save. The instants are local
times of November 2026, while the event runs, so the fixture does not depend on the time zone.

Usage: python3 -I gen_mimesis_fixture.py <OpenOrbit> > mimesis_run.json"""
import datetime, json, os, random, sys, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fake import *
import mimesis as MM, pve_common as PS, world as W, settings as SET

MM.time = clock
KINDS = W.CFG['types']
BASE = datetime.datetime(2026, 11, 15, 10, 0)
FULL = MM.datetime.datetime


class Day(datetime.date):
    today = classmethod(lambda cls: datetime.datetime.fromtimestamp(clock.now).date())


MM.datetime = types.SimpleNamespace(datetime=FULL, timedelta=datetime.timedelta, date=Day)
active = MM.active
MM.active = lambda now=None: active(clock.now if now is None else now)
always = [False]
MM.always_open = lambda: always[0]


class Foe(Alien):
    def __init__(self, uid, tip, x, y):
        self.id, self.tip, self.d = uid, tip, KINDS[tip]
        self.hp, self.shield, self.alive, self.engaged, self.last_hit = self.d['hp'], 0, True, True, 0
        self.mover = W.Mover(x, y)


class Space(World):
    CFG_TYPES = KINDS
    labyrinth = radiation_since = None

    def __init__(self, map_id, p, hits):
        World.__init__(self, map_id, p)
        self.hits, self.laters, self.gate, self.ally = list(hits), [], None, None

    laser_damage = lambda self, ammo, target: (self.hits.pop(0), 0)
    later = lambda self, sec, fn: self.laters.append((clock.now + sec, fn)) if sec == 5.0 else self.ev.append(['home', sec])

    def spawn_npc_at(self, tip, x, y, prep=None, wave=False):
        if tip == MM.FREIGHTER:
            n = Foe(0, tip, x, y)
            self.npcs[0] = n
            return n
        self.uid += 1
        n = Foe(self.uid, tip, int(x), int(y))
        prep(n)
        self.npcs[n.id] = n
        self.ev.append(['spawn', n.id, tip, int(x), int(y)] + [n.d[k] for k in ('hp', 'shield', 'damage')])
        return n

    def remove_npc(self, n):
        n.alive = False
        self.npcs.pop(n.id, None)
        return [('gone', n.id)]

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
                if name == 'gone':
                    if f and rest and rest[-1][0] == 'clear':
                        rest[-1][1] = sorted(rest[-1][1] + [f])
                    elif f:
                        rest.append(['clear', [f]])
                    continue
                if name == 'ShipDestroyedCommand':
                    e = ['boom']
                elif name == 'MoveCommand':
                    e = ['moves' if f['timeToTarget'] else 'stops', f['x'], f['y']]
                else:
                    e = ['send', clean(e[1])]
            rest.append(e)
        self.ev = []
        return json.loads(json.dumps([logs, rest]))


def clean(m):
    """The ranges follow the month of the computer."""
    return [m[0], dict(m[1], playerRankRanges=None)] if 'playerRankRanges' in m[1] else list(m)


def when(sec):
    t = BASE + datetime.timedelta(seconds=round(sec, 3))
    clock.now = t.timestamp()
    return t.isoformat(timespec='milliseconds')


def pilot(faction, keys, st):
    p = profile()
    p.d['pilot']['factionId'] = faction
    p.d['other_items'] = {MM.KEY: keys} if keys else {}
    if st is not None:
        p.d['mimesis'] = json.loads(json.dumps(st))
    p.feats = []
    p.ach = lambda kind, **k: p.feats.append([kind, k])
    return p


def mutiny(p, lines):
    shop = types.SimpleNamespace(resource_msgs=lambda loot, total, n: [('res', dict(loot=loot, total=total, n=n))],
                                 prize=lambda loot, n: [('got', dict(loot=loot, n=n))], money_msgs=lambda: [('money', {})])
    m = MM.Mimesis(p, shop, types.SimpleNamespace(home=lambda: MM.GALAXY.HOME_MAP[p.d['pilot']['factionId']]), lines.append)
    m.titles = lambda t: p.feats.append(['title', t]) or []
    m.change_map = lambda *a: None
    return m


def keep(p):
    d = json.loads(json.dumps({k: p.d.get(k) for k in ('mimesis', 'other_items')}))
    if (d['mimesis'] or {}).get('period'):
        d['mimesis']['period'] = True
    return d


def enter(m, p):
    w, to = Space(5, p, []), []
    m.portal_window({}, w, lambda *a: to.append(a))
    return w, (to[0] if to else None)


runs = []
for n in range(24):
    end = ('won', 'won', 'late', 'lost', 'left', 'won')[n % 6]
    always[0] = n % 5 == 4
    t = S.uniform(1, 299)
    faction, st = S.choice((1, 2, 3)), {'day': '2026-11-15', 'route': 0, 'trips': [S.randrange(9000) for _ in range(S.randrange(13))], 'period': 1.0}
    p = pilot(faction, 2, st)
    before, start = keep(p), when(t)
    before['mimesis']['period'] = 1.0
    seed, hits, lines = S.randrange(1 << 30), [S.randrange(5000, 260000) for _ in range(6)], []
    random.seed(seed)
    m = mutiny(p, lines)
    door, to = enter(m, p)
    door = door.events()
    dest, at = to
    w = Space(dest, p, hits)
    m.log = w.log
    w.send(m.attach(w))
    r, steps, stop_at = m.run, [], S.randrange(10, 60)
    first = w.events()
    ship, calm = r.ship, 0
    while calm < 3 and len(steps) < 900:
        t += S.uniform(15, 30) if end == 'late' else S.choice((0.4, 2.3, 6.1))
        now, killed, act = when(t), [], None
        x, y = ship.mover.pos(clock.now)
        roam = S.random()
        w.ship = (x + 200, y - 150) if roam < 0.9 else (x + 3000, y)
        w.hero_dead = roam > 0.97
        w.due()
        for a in [a for a in w.npcs.values() if a.id]:
            if S.random() < (0.02 if end == 'late' else 0.6):
                del w.npcs[a.id]
                a.alive = False
                killed.append(a.id)
                w.send(m.on_kill(w, a, 0, 0))
        if len(steps) == stop_at and end == 'lost' and r.phase not in ('arrival', 'finished'):
            act = 'lost'
            w.npcs.pop(0)
            ship.alive = False
            r.fail('msg_mutiny_escort_failed_destroyed')
        elif r.phase not in ('arrival', 'finished') and S.random() < 0.1:
            act, ship.hp = 'hurt', int(ship.hp * 0.97)
        r.tick(clock.now)
        safe = [[int(w.ship[0]) + dx, int(w.ship[1])] for dx in (0, 1500)] if len(steps) % 7 == 0 else []
        steps.append([now, [w.ship[0], w.ship[1], w.hero_dead], act, killed, w.events(), [q + [r.safe_at(q[0], q[1], clock.now)] for q in safe]])
        if len(steps) > stop_at and end == 'left':
            break
        if r.phase == 'finished':
            t += 150
            calm += 1
    out = m.leave_run()
    w.send(out)
    runs.append(dict(end=end, faction=faction, always=always[0], start=start, seed=seed, hits=hits, before=before, door=door, map=dest, at=at, hp=ship.d['hp'],
                     first=first, steps=steps, left=w.events(), after=keep(p), feats=p.feats))

asks = []
for n in range(400):
    always[0] = S.random() < 0.15
    what = S.choice(('door', 'info', 'tick', 'over'))
    now = when(S.randrange(-40, 200) * 3600 + S.choice((3, 150, 299, 300, 2000, 3590)) if what != 'over' else 3600.0 * 24 * S.randrange(15, 90))
    today = datetime.datetime.fromtimestamp(clock.now)
    hour = today.strftime('%Y-%m-%d-%H')
    day = S.choice((today.date().isoformat(), '2026-11-14'))
    st = S.choice((None, dict(day=day, route=S.choice((0, 9500.5, 9999)), trips=[S.randrange(9000) for _ in range(S.randrange(14))], period=BASE.timestamp(),
                              **S.choice(({}, {'last': hour}, {'key_day': day})))))
    p = pilot(S.choice((1, 2, 3)), S.choice((0, 1, 3, 100)), st)
    before = json.loads(json.dumps({k: p.d.get(k) for k in ('mimesis', 'other_items')}))
    if before['mimesis']:
        before['mimesis']['period'] = True
    lines, seed = [], S.randrange(1 << 30)
    random.seed(seed)
    m, to, flight = mutiny(p, lines), None, []
    w = Space(5, p, [])
    if what == 'door':
        w, to = enter(m, p)
    elif what == 'info':
        w.send([m.info_cmd(S.random() < 0.5)])
    else:
        m.world = w
        x = 5000.0
        for k in range(4):
            now2 = when((datetime.datetime.fromisoformat(now) - BASE).total_seconds() + k)
            x += S.choice((300.0, 450.5, 2100.0))
            w.ship, w.radiation_since, w.hero_dead = (x, 700.0), S.choice((None, 1.0, 1.0, 1.0)), S.random() < 0.05
            w.send(m.tick(clock.now))
            flight.append([now2, x, w.radiation_since is not None, w.hero_dead, w.events()])
    inside = [e[1][1]['isInSession'] for e in w.ev if e[0] == 'send' and 'isInSession' in e[1][1]]
    asks.append(dict(what=what, now=now, always=always[0], faction=p.d['pilot']['factionId'], seed=seed, before=before, to=to, inside=inside, flight=flight,
                     events=w.events(), log=lines, after=keep(p), feats=p.feats))
json.dump(dict(base=BASE.isoformat(), runs=runs, asks=asks), sys.stdout, separators=(',', ':'))
