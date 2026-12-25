"""Writes crates/lo-game/tests/data/arena_run.json: OpenOrbit's arena.py and pve_common.Run on a fake map. Every difficulty of Voyagers' Ascent
and Trinity Trials, won and lost, with one seed; the entry windows and requests of many profiles; the OS module. All instants are at noon UTC,
so the date is the same in every usual time zone.

Usage: python3 -I gen_arena_fixture.py <OpenOrbit> > arena_run.json"""
import json, os, random, sys, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fake import *
import arena as A, mode_passes as M, pve_common as PS

A.time = PS.time = M.time = clock
SHOP = types.SimpleNamespace(reward=lambda loot, n: [('got', loot, n)])
runs = []
for which, lvl, arena, plan in [('voyagers', i + 1, 0, plan) for i in range(5) for plan in ('win', 'slow', 'die')] + \
        [('trinity', i + 1, a, plan) for i in range(5) for a in (1, 2) for plan in ('win', 'die')]:
    p = profile()
    lines, W = [], []
    log = lambda s: (W[0].log if W else lines.append)(s)
    a = (A.Voyagers if which == 'voyagers' else A.Trinity)(p, log)
    a.m = SHOP
    clock.now = came = NOON - (DAY if arena == 1 else 0)      # Trinity: the weekday chooses the arena
    p.d['pve'] = {'voyagers': {'on': lvl}, 'trinity_os': {'level': 31}}
    p.d['other_items'] = {a.D['token']: 2, a.D['vip']: S.choice((0, 1))}
    before = keep(p)
    ask = {'instanceLevel': lvl, 'isFree': S.random() < 0.5} if which == 'voyagers' else {'attributeType': arena, 'difficulty': lvl}
    dest, msgs = a.enter(ask, 'X-8')
    assert dest, msgs
    w = World(dest, p)
    W.append(w)
    seed = S.randrange(1 << 30)
    random.seed(seed)
    a.attach(w)
    run, steps, died = w.gate, [], 0
    step = 2.3 if plan == 'slow' else 0.7
    while True:
        clock.now = round(clock.now + step, 3)
        killed, act, hit, near = [], None, [], []
        for n in list(w.npcs.values()):
            if n.invulnerable and n.invulnerable():
                continue
            if S.random() < (0.05 if plan == 'slow' else 0.45):
                del w.npcs[n.id]
                killed.append(n.id)
            elif S.random() < 0.3:
                n.last_hit = clock.now
                hit.append(n.id)
            elif S.random() < 0.4:
                n.x, n.y = w.ship
                near.append([n.id, *w.ship])
        if plan == 'die' and not died and run.phase == 'fight' and S.random() < 0.02:
            died, act, w.hero_dead = 1, 'die', True
            run.on_death()
        elif died:
            died += 1
        w.ship = (w.ship[0] + S.choice((-40, 0, 40)), w.ship[1] + S.choice((-40, 0, 40)))
        run.tick(clock.now)
        out = events(w)
        if out or killed or act or hit or near:
            steps.append([clock.now, list(w.ship), act, killed, hit, out, near])
        if run.phase in ('done', 'hold') or died > 4:
            break
    runs.append(dict(which=which, ask=ask, seed=seed, now=came, map=dest, before=before, entry=lines, steps=steps, after=keep(p)))

asks = []
for n in range(500):
    p = profile()
    lines = []
    a = S.choice((A.Voyagers, A.Trinity))(p, lines.append)
    a.m = SHOP
    clock.now = now = NOON + DAY * S.randrange(30)
    entry = S.choice(('X-1', 'X-8'))
    st = {'day': A.today(now - DAY * S.choice((0, 0, 1))), 'entries': {entry: S.randrange(4)}}
    if S.random() < 0.5:
        st['bonus'] = S.randrange(3)
    if a.key == 'voyagers':
        st['on'] = S.randrange(1, 6)
    p.d['pve'] = {a.key: st, 'trinity_os': {'level': S.choice((1, 6, 12, 31, 40))}}
    if S.random() < 0.3 and p.d['pve']['trinity_os']['level'] < 40:
        o = p.d['pve']['trinity_os']
        o.update(target=o['level'] + 1, end_time=now + S.choice((-50, 400, 2500.5, 9000)))
    p.d['other_items'] = {a.D['token']: S.randrange(2), a.D['vip']: S.randrange(2), A.Trinity.D['qp']: S.choice((0, 5, 1000)),
                          A.Trinity.D['xy']: S.choice((0, 2, 50))}
    before = keep(p)
    f = {'instanceLevel': S.randrange(0, 7), 'isFree': S.random() < 0.5, 'attributeType': S.randrange(0, 3), 'difficulty': S.randrange(0, 7)}
    os = A.Trinity(p, lines.append)
    os.os_state()
    window = a.window(entry)
    dest, msgs = a.enter(f, entry)
    level = [clean(m) for m in os.drop_level_optional({})] if S.random() < 0.5 else None
    asks.append(dict(which=a.key, entry=entry, now=now, before=before, ask=f, window=window, dest=dest, msgs=msgs, level=level, log=lines,
                     after=keep(p)))
json.dump(dict(runs=runs, asks=asks), sys.stdout, separators=(',', ':'))
