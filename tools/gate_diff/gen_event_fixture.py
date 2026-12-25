"""Writes crates/lo-game/tests/data/event_gate_run.json: OpenOrbit's event_gate on a fake map. Whole runs of every event gate (the drawn
order, every wave, map changes, kills with event points, deaths, Plutus' radioactive field, the daily reset), what a completed gate gives
and the entry portals of many profiles. All instants are at noon UTC, so the date is the same in every usual time zone.

Usage: python3 -I gen_event_fixture.py <OpenOrbit> > event_gate_run.json"""
import json, os, random, sys, tempfile, time, types

os.chdir(sys.argv[1] + '/server')
sys.path.insert(0, '.')
sys.dont_write_bytecode = True
TMP = tempfile.mkdtemp()
sys.argv = ['x', TMP, '--event=plutus,winter,vortex,birthday']
import event_calendar as CAL, event_gate as E, galaxy_gates as G, map_links as H
from player_profile import Profile


class Clock:
    now = 0.0
    time = lambda self: self.now
    __getattr__ = lambda self, k: getattr(time, k)


clock = Clock()
E.time = G.time = CAL.time = clock
FORCED = sorted({g['event'] for g in E.GATES.values() if g.get('event')})
CAL.configure(['--event=' + ','.join(FORCED)])
NOON = 1750939200.0                        # 2025-06-26 12:00 UTC
S = random.Random(11)                      # the script's own draws
TYPES = {}
E.register_npcs(TYPES)


class Alien:
    def __init__(self, uid, d, x, y):
        self.id, self.d, self.x, self.y, self.hp, self.shield = uid, d, x, y, d['hp'], d['shield']
        self.alive, self.invulnerable, self.hp_floor, self.next_think = True, None, 0, None
        self.mover = types.SimpleNamespace(pos=lambda t: (self.x, self.y))


class World:
    def __init__(self, map_id, p):
        self.map_id, self.npcs, self.visible, self.ev, self.p = str(map_id), {}, set(), [], p
        self.map_w, self.map_h = H.map_size(map_id)
        self.ship, self.hero_dead, self.jumping, self.uid = (self.map_w // 3, self.map_h // 3), False, False, 0
        self.gate = None

    hero_pos = lambda self, now=0: self.ship
    send = lambda self, msgs: self.ev.append(['send', msgs])
    log = lambda self, s: self.ev.append(['log', s])
    add_gate = lambda self, g: self.ev.append(['add', g])
    remove_gate = lambda self, i: self.ev.append(['remove', i])
    auto_jump = lambda self, g, sec: self.ev.append(['auto', g, sec])
    cinematic = lambda self, x, y: self.ev.append(['film', x, y])
    hp_msg = lambda self: None
    heal_msgs = lambda self, hp: [('heal',)]
    hurt_hero = lambda self, dmg, boss, **kw: [('hurt', boss.id, dmg)]

    def spawn_npc_at(self, tip, x, y, model=None, wave=False):
        self.uid += 1
        n = Alien(self.uid, TYPES[tip], int(x), int(y))
        self.npcs[n.id] = n
        self.ev.append(['spawn', n.id, tip, int(x), int(y), bool(model), None])
        return n


def clean(m):
    """The time left until the reset or the event's end depends on the time zone; a run's own time does not."""
    if m[0] == 'PlutusInfoCommand' and m[1]['status']['mode'] != 3:
        m = json.loads(json.dumps(m))
        m[1]['status']['timeLeft'] = None
    return m


def events(w):
    out = []
    for e in w.ev:
        if e[0] == 'send':
            out += [list(m) if m[0] in ('heal', 'hurt') else ['send', clean(m)] for m in e[1] if m]
        else:
            out.append(e)
    w.ev = []
    return out


def profile():
    p = Profile(json.load(open('data/defaults/login.json')).get('seed', {}), TMP + '/p%d.json' % S.randrange(1 << 40))
    p.d['pilot']['factionId'] = 2
    p.d['ship']['hitMax'] = 100000
    p.d.pop('event_gates', None)
    p.ship_look = lambda: 'own'
    p.set_hull = lambda **kw: None
    return p


complete = lambda self: (self.w.ev.append(['complete']), setattr(self, 'phase', 'done'))
E.Run.complete = complete
runs = []
for key, g in E.GATES.items():
    for plan in ('win', 'die', 'reset') if g['rule'].get('daily') else ('win', 'die'):
        prof = profile()
        lines = []
        k = E.EventGates(prof, log=lines.append)
        clock.now, seed = NOON, S.randrange(1 << 30)
        random.seed(seed)
        k.enter(key)
        visits, order, here = [], k.order(key), k.dest(key)
        waves, ticks = 0, 0
        while len(visits) < 20:
            came = clock.now = clock.now + 5
            w = World(here, prof)
            run = w.gate = E.Run(k, w, key)
            first, steps, died = events(w), [], 0
            while True:
                ticks += 1
                clock.now = round(clock.now + 0.7, 3)
                killed, act, bare = [], None, []
                for n in list(w.npcs.values()):
                    if n.invulnerable and n.invulnerable():
                        continue
                    if n.d.get('radioactive') and n.shield:
                        n.shield = 0
                        bare.append(n.id)
                    elif S.random() < (0.008 if n.d.get('radioactive') else 0.45):
                        del w.npcs[n.id]
                        killed.append(n.id)
                        w.send(run.points(n))
                if plan == 'die' and not died and run.phase == 'fight' and S.random() < 0.02:
                    died, act, w.hero_dead = 1, 'die', True
                    run.on_death()
                elif died:
                    died += 1
                if plan == 'reset' and run.phase == 'fight' and len(visits) > 1 and S.random() < 0.05:
                    clock.now += 86400
                w.ship = (w.ship[0] + S.choice((-40, 0, 40)), w.ship[1] + S.choice((-40, 0, 40)))
                if run.rad and S.random() < 0.15:
                    w.ship = tuple(int(c) for c in run.rad['circles'][0])
                run.tick(clock.now)
                out = events(w)
                guards = sorted(n.id for n in w.npcs.values() if n.invulnerable and n.invulnerable())
                if out or killed or act or bare:
                    steps.append([clock.now, list(w.ship), act, killed, bare, out, guards])
                if run.phase in ('move', 'done', 'void') or died > 8:
                    break
            rec = k.gate(key)
            visits.append(dict(now=came, map=here, first=first, steps=steps, end=[run.phase, {a: b for a, b in rec.items() if a != 'period'}]))
            if run.phase in ('done', 'void'):
                break
            here = k.dest(key)
        runs.append(dict(key=key, plan=plan, seed=seed, order=order, entry=lines, visits=visits,
                         points={a: b['points'] for a, b in k.d.get('points', {}).items()}))

ends = []
for key, g in E.GATES.items():
    for n in range(40):
        prof = profile()
        k = E.EventGates(prof, log=lambda s: lines.append(s))
        got, lines = [], []
        k.m = types.SimpleNamespace(prize=lambda loot, n, src: got.append([loot, n]) or [])
        prof.gain = lambda reason, **c: got.append(c)
        clock.now, seed = NOON, S.randrange(1 << 30)
        random.seed(seed)
        k.enter(key)
        rec, sec = k.gate(key), S.choice((300, 1800, 3700))
        more = S.choice((0, 0.3, 0.9))
        old = S.choice(([], [400, 900], [100, 200, 300, 400, 500]))
        rec.update(cpu_increase=more, durations=list(old))
        if old:
            rec['best_sec'] = old[0]
        clock.now += sec
        k.finish(key)
        ends.append([key, seed, sec, more, old, got, lines, {a: b for a, b in rec.items() if a not in ('period', 'last_day', 'last_year')},
                     bool(prof.d['pilot'].get('premium'))])

entries = []
for n in range(400):
    prof = profile()
    CAL.configure(['--event=' + (','.join(x for x in FORCED if S.random() < 0.7) or 'none')])
    mode = sorted(CAL.FORCED)
    clock.now = NOON + 86400 * S.randrange(365)
    pilot = prof.d['pilot']
    pilot['factionId'], pilot['level'] = S.choice((1, 2, 3)), S.choice((1, 10, 16, 22, 30))
    prof.d['quests'] = {'active': {'20012': {}} if S.random() < 0.5 else {}}
    log = []
    k = E.EventGates(prof, log=log.append)
    for key, g in E.GATES.items():
        if S.random() < 0.5:
            st = k.gate(key)
            day = E.today(clock.now - 86400 * S.choice((0, 0, 1, 400)))
            st.update(ready=S.random() < 0.4, wave=S.randrange(len(g['waves'])), done=S.randrange(2), last_day=day, last_year=day[:4],
                      last_end=clock.now - S.choice((10, 40000, 50000)))
            if S.random() < 0.3:
                st['period'] = 5.0
            if S.random() < 0.5:
                st['order'] = S.sample(range(len(g['waves'])), len(g['waves']))
    before = json.loads(json.dumps(prof.d['event_gates'] if 'event_gates' in prof.d else {}))
    level = S.choice(('X-1', 'X-4', 'X-8', 'X-7'))
    here = next(m for m in H.NAMES if H.map_class(m) == level and H.company(m) == pilot['factionId'])
    real, E.LAB['event'] = E.LAB['event'], 'none'
    CAL_on = CAL.is_active
    E.CAL.is_active = lambda ev, now=None: ev != 'none' and CAL_on(ev, now)
    out = k.entry_portals(here, None)
    E.CAL.is_active, E.LAB['event'] = CAL_on, real
    entries.append(dict(events=mode, now=clock.now, faction=pilot['factionId'], level=pilot['level'], quests=prof.d['quests'], map=here,
                        before=before, log=log, portals=out, after={a: b['ready'] for a, b in prof.d.get('event_gates', {}).items()
                                                                    if 'ready' in b}))
json.dump(dict(events=FORCED, runs=runs, ends=ends, entries=entries), sys.stdout, separators=(',', ':'))
