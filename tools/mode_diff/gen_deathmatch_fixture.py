"""Writes crates/lo-game/tests/data/deathmatch_run.json: OpenOrbit's team_deathmatch.py on a fake map. The bots' matches of several companies and
levels as lobby rows (overview, detail, the event's score, its end), then whole matches with one seed (points, no opponent left, the time, the
pilot's lives, a repair not taken).

Usage: python3 -I gen_deathmatch_fixture.py <OpenOrbit> > deathmatch_run.json"""
import json, os, sys, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fake import *
import team_deathmatch as TDM, bot.modes as MD

TDM.time = clock
TDM.active = lambda now=None: False                 # the period's key is the calendar's: not compared here
TDM.draft_bots = TDM.release_bots = lambda *a, **k: None
ROWS = {}
MD.pvp_rows = lambda mode, m, now: ROWS.get(m, {})
D = TDM.D
RULES = {k: D[k] for k in ('max_score', 'match_sec', 'no_opponent_sec')}
PLACES = D['spawn']


def pilot(company, level):
    d = {'pilot': {'userId': 7, 'userName': 'Pilot', 'factionId': company, 'level': level}, 'tdm': {'period': 'now', 'overall': {'1': 4, '2': 0, '3': 9},
         'matches': {}, 'settled': None}}
    p = types.SimpleNamespace(d=d, dirty=False, feats=[])
    p.ach = lambda kind, **kw: p.feats.append(kind)
    return p


def lobby(n):
    """Rows as the bots' matches go on, and what the pilot sees of them."""
    company, level = S.choice((1, 2, 3)), S.choice((5, 8, 13, 14, 30))
    p, clock.now = pilot(company, level), NOON
    t = TDM.TeamDeathmatch(p, None, log=lambda *a: None)
    steps = []
    for _ in range(8):
        clock.now += S.choice((20, 300))
        for m in (81, 82):
            ROWS[m] = {}
            for mid, pair in TDM.PAIRS.items():
                k = S.random()
                if k < 0.35:
                    ROWS[m][mid] = {'state': 0, 'queue': {c: S.randint(0, 6) for c in pair}}
                elif k < 0.8:
                    start = clock.now - S.randint(0, 900)
                    ROWS[m][mid] = {'state': 1, 'start': start, 'end': start + 600, 'size': {c: S.randint(3, 8) for c in pair},
                                    'points': {c: S.randint(0, 40) for c in pair}}
        rows = json.loads(json.dumps([[m, mid, r] for m, all in ROWS.items() for mid, r in all.items()]))
        out = [t.overview(init=True), t.overview()] + [t.detail(i)[0] for i in range(5)]
        steps.append({'now': clock.now, 'rows': rows, 'out': out, 'tdm': json.loads(json.dumps(p.d['tdm']))})
    ROWS.clear()
    t.settle(p.d['tdm'], clock.now)
    return {'company': company, 'level': level, 'steps': steps, 'end': p.d['tdm']}


def match(seed, ends):
    """A match under `ends`: the rules changed for it, and what stops it."""
    D.update(RULES)
    D.update(ends.get('rules', {}))
    clock.now = NOON + 1000.0 * seed
    p = pilot(1 + seed % 3, 20)
    own = p.d['pilot']['factionId']
    mid, pair = S.choice([(k, v) for k, v in TDM.PAIRS.items() if own in v])
    opp = pair[1 - pair.index(own)]
    bots = [types.SimpleNamespace(uid=100 + i, name='Bot %d' % i, company=own if i < 4 else opp, online=True, k={}) for i in range(9)]
    ev = []
    mode = types.SimpleNamespace(p=p, m=types.SimpleNamespace(reward=lambda loot, n: []), match=None, home=None)
    w = types.SimpleNamespace(hid=7, npcs={}, hero_dead=False, death_time=0, invuln_until=0, death_hooks=[], damage_hooks=[], gate=None, running=True,
                              send=lambda ms: ev.extend(ms), log=lambda s: ev.append(['log', s]), later=lambda sec, fn: laters.append((sec, fn)),
                              repair_options=lambda: [])
    laters = []
    random.seed(seed)
    g = TDM.Match(mode, mid, 82, own, opp, bots[:4], bots[4:], clock.now)
    steps, attack = [], 'attack' in ends

    def do(op, *a):
        ev.clear()
        got = None
        if op == 'arrive':
            g.attach(w)
            ev.extend(g.enter_msgs()[:2])
        elif op == 'ready':
            g.ready = True
        elif op == 'hit':
            g.hit(*a)
        elif op == 'online':
            next(b for b in bots if b.uid == a[0]).online = a[1]
        elif op == 'bot':
            g.bot_died(w, types.SimpleNamespace(id=a[0], bot=bots[a[0] - 100]), a[1])
        elif op == 'hero':
            laters.clear()
            w.hero_dead, w.death_time = True, clock.now
            g.kill(a[0], 7)
        elif op == 'repair':
            place = g.repair(TDM.TDM_REPAIR)
            w.hero_dead = place is None
            got = [place, w.invuln_until - clock.now if place else 0]
        elif op == 'spawn':
            got = [g.bot_spawn(bots[a[0] - 100]), max(g.attack_at, clock.now + (D['respawn_protection_sec'] if g.stats[a[0]]['deaths'] else 0)) - clock.now]
        elif op == 'safe':
            got = g.safe_at(a[0], a[1], clock.now)
        elif op == 'result':
            got = g.result_cmd(a[0], [])
        feats, p.feats[:] = list(p.feats), []
        g.tick(clock.now)
        steps.append(json.loads(json.dumps({'now': clock.now, 'op': [op] + list(a), 'got': got, 'events': ev, 'feats': len(feats), 'over': g.over,
                                            'roster': sorted(g.roster(clock.now)), 'left': g.left(clock.now), 'tdm': p.d['tdm']})))

    do('wait')
    clock.now += 3
    do('arrive')
    do('ready')
    for i in (0, 5):
        do('spawn', 100 + i)
    for x in (0, 1100, 1300, 1500, 300, 4000):
        do('safe', PLACES['own'][0] + x, PLACES['own'][1])
    clock.now += D['start_phase_sec'] - 1
    do('wait')
    clock.now += 1.5
    do('safe', 9000, 3000)
    for _ in range(ends.get('steps', 60)):
        if g.over:
            break
        clock.now += S.choice((0.4, 1.1, 3, 7))
        here = g.roster(clock.now)
        k = S.random()
        if w.hero_dead:
            if ends.get('slow') or S.random() < 0.5:
                clock.now += 9
            do('repair')
            if w.hero_dead:
                break
        elif k < 0.4 and here:
            a, b = S.choice(sorted(here) + [7]), S.choice(sorted(here) + [7])
            do('hit', a, b, S.randint(0, 20000))
        elif k < 0.7 and here:
            v = S.choice(sorted(u for u in here if not ends.get('foes') or g.stats[u]['company'] == opp) or sorted(here))
            foes = [u for u in here if g.stats[u]['company'] != g.stats[v]['company']] + [None, v]
            if g.stats[v]['company'] == opp:
                foes += [7, 7]
            do('bot', v, S.choice(foes))
            if S.random() < 0.7:
                clock.now += 4
                do('spawn', v)
        elif k < 0.8 and g.player['lives'] > 0 and not ends.get('foes'):
            do('hero', S.choice([u for u in here if g.stats[u]['company'] == opp] + [None]))
        elif k < 0.9:
            do('online', S.choice(bots).uid, S.random() < 0.7)
        else:
            do('wait')
    while ends.get('wait') and not g.over:
        clock.now += 5
        do('wait')
    do('result', 1)
    out = {'seed': seed, 'company': own, 'mid': mid, 'opp': opp, 'rules': ends.get('rules', {}), 'steps': steps, 'over': g.over}
    if not g.over:
        g.close('left')
    return dict(out, tdm=p.d['tdm'])


def main():
    runs = [match(i, e) for i, e in enumerate((
        {'rules': {'max_score': 5}, 'steps': 200}, {'rules': {'max_score': 9}, 'steps': 200}, {'foes': 1, 'steps': 200, 'wait': 1},
        {'foes': 1, 'steps': 200, 'wait': 1}, {'rules': {'match_sec': 90}, 'steps': 200, 'wait': 1}, {'rules': {'match_sec': 200}, 'steps': 200, 'wait': 1},
        {'rules': {'match_sec': 60}, 'steps': 3, 'wait': 1}, {'slow': 1, 'steps': 80}, {'steps': 25}, {'steps': 40}, {'steps': 90}, {'steps': 150, 'wait': 1}))]
    D.update(RULES)
    rewards = [[k, d, TDM.reward_for(k, d)] for k in range(25) for d in range(4)]
    json.dump({'lobbies': [lobby(i) for i in range(12)], 'matches': runs, 'rewards': rewards}, sys.stdout, ensure_ascii=False, separators=(',', ':'))


main()
