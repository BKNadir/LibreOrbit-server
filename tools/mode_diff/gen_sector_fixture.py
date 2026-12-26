"""Writes crates/lo-game/tests/data/sector_run.json: OpenOrbit's sector_control.py on a fake map. The bots' matches as lobby rows (overview,
detail), standbys until the confirmation (joining a bots' match too), then whole matches with one seed (captures, the melting tickets, companies
out, the late boost, the pilot's deaths and repairs, the start area, the end's bonus).

Usage: python3 -I gen_sector_fixture.py <OpenOrbit> > sector_run.json"""
import json, os, sys, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fake import *
import sector_control as SC, team_deathmatch as TDM, bot.modes as MD, bot.manager as MGR, settings as SET

SC.time = clock
SC.active = lambda now=None: True
TDM.draft_bots = TDM.release_bots = TDM.hold = TDM.unhold = lambda *a, **k: None
SET.get = lambda k: 10
ROWS, LOBBIES, WAITS = {}, {}, {}
MD.pvp_rows = lambda mode, m, now: ROWS.get(m, {})
MD.LOBBY = LOBBIES
MD.pvp_take = lambda mode, m, mid: WAITS.get((m, mid), {})
D = SC.D
RULES = {k: D[k] for k in ('tickets', 'late_sec')}
copy = lambda v: json.loads(json.dumps(v))


def pilot(company, level):
    d = {'pilot': {'userId': 7, 'userName': 'Pilot', 'factionId': company, 'level': level, 'ep': 1000, 'honourPoints': 50},
         'ship': {'hitPoints': 1, 'hitMax': 10 ** 9}}
    return types.SimpleNamespace(d=d)


def bot(uid, company):
    return types.SimpleNamespace(uid=uid, name='Bot %d' % uid, company=company, online=True, dead_until=0, k={})


def draw_rows():
    for m in (201, 202):
        ROWS[m] = {}
        for mid in (1, 2):
            k = S.random()
            if k < 0.35:
                ROWS[m][mid] = {'state': 0, 'queue': {c: S.randint(0, 6) for c in (1, 2, 3)}}
            elif k < 0.85:
                start = clock.now - S.randint(0, 900)
                cs = S.choice(((1, 2, 3), (1, 2), (2, 3), (1, 3)))
                ROWS[m][mid] = {'state': 1, 'start': start, 'end': start + 600, 'size': {c: S.randint(3, 8) for c in cs},
                                'tickets': {c: S.choice((0, 1, 40, 320)) for c in cs}}
    return copy([[m, mid, r] for m, all in ROWS.items() for mid, r in all.items()])


def lobby(n):
    company, level = S.choice((1, 2, 3)), S.choice((5, 8, 13, 14, 30))
    p, clock.now = pilot(company, level), NOON
    t = SC.SectorControl(p, None, log=lambda *a: None)
    steps = []
    for _ in range(8):
        clock.now += S.choice((20, 300))
        rows = draw_rows()
        out = [t.overview()] + [t.detail(i) for i in range(4)]
        steps.append({'now': clock.now, 'rows': rows, 'out': copy(out), 'sc': copy(p.d['sc'])})
    ROWS.clear()
    return {'company': company, 'level': level, 'steps': steps}


def standby(seed):
    """From the request to join to the confirmation; `asked`: every seventh request finds nobody."""
    company, level = S.choice((1, 2, 3)), S.choice((7, 9, 9, 20, 20, 20))
    p, clock.now = pilot(company, level), NOON
    log, asked = [], [0]
    t = SC.SectorControl(p, None, log=log.append)

    def pick(c, b, level, now, taken):
        asked[0] += 1
        return [] if asked[0] % 7 == 3 else [bot(1000 + asked[0], c)]
    TDM.pick_bots = pick
    rows, mid = draw_rows(), S.choice((1, 1, 2, 2, 5))
    m = 201 if level < 14 else 202
    waits = [bot(200 + i, S.choice((1, 2, 3))) for i in range(S.choice((0, 9, 40)))]
    WAITS.clear(), LOBBIES.clear()
    teams = {c: [b for b in waits if b.company == c] for c in (1, 2, 3)}
    WAITS[m, mid] = LOBBIES['sc', m, mid] = teams
    LOBBIES['sc', m, mid] = {'state': 'run', 'teams': teams}
    random.seed(seed)
    out = [copy([clock.now, t.join(mid)])]
    for _ in range(60):
        if t.queue is None or t.queue['draft'] is not None:
            break
        clock.now += S.choice((0.5, 1, 2))
        out.append(copy([clock.now, t.fill(clock.now)]))
    q = t.queue
    ROWS.clear()
    return {'seed': seed, 'company': company, 'level': level, 'mid': mid, 'rows': rows, 'waits': [[b.uid, b.company] for b in waits], 'steps': out,
            'log': log, 'teams': q and [[b.uid for b in q['teams'][c]] for c in (1, 2, 3)], 'taken': bool(q and q.get('join_running'))}


def match(seed, ends):
    D.update(RULES)
    D.update(ends.get('rules', {}))
    clock.now = NOON + 5000.0 * seed
    p = pilot(1 + seed % 3, 20)
    own = p.d['pilot']['factionId']
    foes = ends.get('foes', [c for c in (1, 2, 3) if c != own])
    foes = [c for c in foes if c != own]
    bots = [bot(100 + i, own if i < 4 else foes[i % len(foes)]) for i in range(12)]
    ev, laters, at, hidden = [], [], {7: [0, 0]}, set()
    p.set_hull = lambda hp: ev.append(['heal', hp - p.d['ship']['hitPoints']])

    def gain(ep, honor, reason):
        ev.append(['gain', ep, honor])
    p.gain = gain
    mode = types.SimpleNamespace(p=p, match=None, home=None)
    w = types.SimpleNamespace(hid=7, npcs={}, hero_dead=False, death_time=0, invuln_until=0, death_hooks=[], gate=None, running=True, stopped=False,
                              send=lambda ms: ev.extend(ms), log=lambda s: ev.append(['log', s]), later=lambda sec, fn: laters.append((sec, fn)),
                              repair_options=lambda: [], hp_msg=lambda: None, heal_msgs=lambda hp: [], hero_pos=lambda now: at[7],
                              hidden=lambda now: 7 in hidden)
    w.send = lambda ms: ev.extend(m for m in ms if m)
    random.seed(seed)
    g = SC.Match(mode, 1, 202, own, {c: [b for b in bots if b.company == c] for c in (1, 2, 3)}, clock.now, ends.get('running'))
    steps = []

    def place(uid):
        """A bot or the pilot (7) goes somewhere: a control point, more often a crowded one, its start area, nowhere."""
        k = S.random()
        if k < 0.75:
            x, y = S.choice(D['sectors'] + D['sectors'][3:] * 2)
            x, y = x + S.randint(-400, 400), y + S.randint(-400, 400)
        elif k < 0.9:
            x, y = D['homes'][str(own if uid == 7 else g.stats[uid]['company'])]
        else:
            x, y = S.randint(0, 10000), S.randint(0, 6000)
        at[uid] = [x, y]

    def do(op, *a):
        ev.clear()
        got = None
        here = g.roster(clock.now) if g.begin else {}
        for u in list(at):
            if u != 7 and u not in here:
                del at[u]
        for u in here:
            if u not in at:
                place(u)
        w.npcs = {u: types.SimpleNamespace(id=u, bot=b, alive=True, hidden=u in hidden, hp=10 ** 9, mover=types.SimpleNamespace(pos=lambda now, u=u: at[u]))
                  for u, b in here.items()}
        for b in bots:
            b.value = lambda: {'hp': 10 ** 9}
        if op == 'arrive':
            g.attach(w)
            ev.extend(g.enter_msgs())
        elif op == 'ready':
            g.ready = True
            ev.extend(g.hud_msgs(clock.now, full=True))
        elif op == 'online':
            next(b for b in bots if b.uid == a[0]).online = a[1]
        elif op == 'bot':
            g.bot_died(w, types.SimpleNamespace(id=a[0], bot=bots[a[0] - 100]), a[1])
            if a[1] == 7:
                p.d['pilot']['ep'] += 777
                p.d['pilot']['honourPoints'] += 33
        elif op == 'hero':
            w.hero_dead, w.death_time = True, clock.now
            g.hero_killed(w, types.SimpleNamespace(id=a[0]), None)
        elif op == 'repair':
            where = g.repair(SC.SC_REPAIR)
            w.hero_dead = where is None
            got = [where, w.invuln_until - clock.now if where else 0]
            if where:
                at[7] = list(where)
        elif op == 'spawn':
            n = types.SimpleNamespace(id=a[0])
            where = g.bot_spawn(bots[a[0] - 100])
            g.on_bot_spawn(n, clock.now)
            got = [where, max(0, n.immune_until - clock.now)]
        elif op == 'safe':
            got = g.safe_at(a[0], a[1], clock.now)
        g.tick(clock.now)
        units = sorted([u, b.company, at[u]] for u, b in here.items() if u in at and u not in hidden)
        steps.append(copy({'now': clock.now, 'op': [op] + list(a), 'got': got, 'events': ev, 'over': g.over, 'hero': [at[7], w.hero_dead, 7 in hidden],
                           'units': units, 'roster': sorted(g.roster(clock.now)) if g.begin else [], 'bonus': [SC.underdog(g.held(), c) for c in (1, 2, 3)],
                           'left': bool(w.hero_dead and g.repair_offers().get(SC.SC_REPAIR) is not None)}))

    clock.now += 3
    at[7] = list(D['homes'][str(own)])
    do('arrive')
    do('ready')
    for i in (0, 5):
        do('spawn', 100 + i)
    for x in (0, 800, 1000, 4000):
        do('safe', D['homes'][str(own)][0] + x, D['homes'][str(own)][1])
    while clock.now < g.attack_at:
        clock.now += S.choice((0.6, 1.1, 2.5))
        do('wait')
    calm = ends.get('calm')
    for _ in range(ends.get('steps', 200)):
        if g.over:
            break
        clock.now += S.choice((0.4, 1.1, 1.1, 3))
        here = g.roster(clock.now)
        k = S.random()
        if w.hero_dead:
            if ends.get('slow'):
                clock.now += 9
            do('repair')
            if w.hero_dead:
                break
        elif k < 0.25:
            for u in S.sample(sorted(at), min(3, len(at))):
                place(u)
            hidden.clear()
            hidden.update(u for u in at if S.random() < 0.1)
            do('wait')
        elif k < 0.55 and here and not calm:
            v = S.choice(sorted(u for u in here if not ends.get('strong') or g.stats[u]['company'] != own) or sorted(here))
            do('bot', v, S.choice([u for u in sorted(here) if g.stats[u]['company'] != g.stats[v]['company']] + [None, v] + [7, 7] * (g.stats[v]['company'] != own)))
            if S.random() < 0.5 and not g.over:
                do('spawn', v)
        elif k < 0.62 and not calm:
            do('hero', S.choice([u for u in sorted(here) if g.stats[u]['company'] != own] + [None]))
        elif k < 0.7:
            do('online', S.choice(bots).uid, S.random() < 0.7)
        else:
            do('wait')
    return {'seed': seed, 'company': own, 'bots': [[b.uid, b.company] for b in bots], 'rules': ends.get('rules', {}), 'running': ends.get('running'),
            'steps': steps, 'over': g.over}


def main():
    few, some = {'tickets': 12}, {'tickets': 30}
    runs = [match(i, e) for i, e in enumerate((
        {'rules': few}, {'rules': few}, {'rules': few}, {'rules': some}, {'rules': some}, {'rules': some}, {'rules': dict(some, late_sec=40), 'calm': 1, 'steps': 400},
        {'rules': dict(some, late_sec=60), 'calm': 1, 'steps': 400}, {'slow': 1, 'steps': 120}, {'steps': 200},
        {'rules': few, 'foes': [3], 'strong': 1}, {'rules': some, 'strong': 1}, {'rules': some, 'strong': 1}, {'rules': few, 'foes': [1]}, {'running': {'tickets': [40, 0, 25], 'start': NOON}, 'foes': [1, 3], 'steps': 300},
        {'rules': {'late_sec': 100}, 'running': {'tickets': [30, 30, 25], 'start': NOON}, 'steps': 300}))]
    D.update(RULES)
    bleeds = [[a, b, c, [SC.bleed({1: a, 2: b, 3: c})[i] for i in (1, 2, 3)]] for a in range(5) for b in range(5 - a) for c in range(5 - a - b)]
    json.dump({'lobbies': [lobby(i) for i in range(12)], 'standbys': [standby(i) for i in range(60)], 'matches': runs, 'bleeds': bleeds}, sys.stdout,
              ensure_ascii=False, separators=(',', ':'))


main()
