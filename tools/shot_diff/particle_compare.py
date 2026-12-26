"""Compares the pilot's particle cannon and Singularity Drive shots (crates/lo-game/src/particle.rs, resonator.rs) with OpenOrbit's particle.py.

Both answer the same random cases with the same seed: six cannon shots (missed or not, damage, critical), then a drive's field (duration, damage
a second, radius, and what the Strike Resonator adds), whose attributes are sometimes rolled on the way.

Usage: python3 -I particle_compare.py <OpenOrbit checkout> [--cases N] [--seed N]     Exit status 1 if anything differs.
"""
import argparse
import json
import math
import os
import random
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))


def cases(oo, n, seed):
    r = random.Random(seed)
    data = os.path.join(oo, 'server', 'data')
    load = lambda f: json.load(open(os.path.join(data, f), encoding='utf8'))
    d, res = load('particle.json'), load('items_o6.json')['resonator']
    ships = [k for k, v in load('items.json')['ships'].items() if isinstance(v, dict) and v.get('laser')]
    ships += [c['ship'] for c in d['cannons'].values() if c.get('ship')] * 3
    models = load('client_items.json')['items']
    strikes = [k for k, v in res['items'].items() if v['type'] == 'strike']
    out = []
    for _ in range(n):
        items, levels, state, own = {}, {}, {}, {}
        ship = r.choice(ships)

        def fit(slot, loots, most):
            for loot in [r.choice(list(loots)) for _ in range(r.randint(0, most))]:
                i = str(len(items) + 1)
                items[i] = loot
                own.setdefault(slot, []).append(int(i))
                if r.random() < 0.7:
                    levels[i] = r.randint(0, 19)
        slug = r.choice(list(d['slugs']))
        same = [k for k, v in d['cannons'].items() if v['element'] == d['slugs'][slug]['element']]
        fit('cannon', same if r.random() < 0.8 else d['cannons'], 3)
        fit('cannonShield', d['breakers'], 6)
        fit('drive', d['drives'], 10)
        fit('xeno_resonators', strikes, 1)
        for i in own.get('xeno_resonators', []):
            if r.random() < 0.8:
                e = r.choice(res['effects']['strike'])
                state[str(i)] = {'effect': r.choice((0, e['effect'], e['effect'])), 'tier': r.randint(1, e['max_level']),
                                 'ship': r.choice((0, models.get(ship, {}).get('model', 0))), 'ship_bp': r.choice((100, 350))}
        out.append({'profile': {'active_ship': '1', 'ships': {'1': {'lootId': ship, 'active_config': '1', 'configs': {'1': own}}}, 'items': items,
                                'upgrade_level': levels, 'resonators': state, 'selected': {},
                                'ammunition': {slug: r.choice((3, 100)), 'x': 1, **{g: r.choice((5, 100)) for g in d['gsp']}}},
                    'mods': {k: round(r.uniform(-0.1, 0.5), 3) for k in r.sample(('cannon_hit', 'top', 'cannon_cooldown'), r.randint(0, 3))},
                    'slug': slug, 'gsp': r.choice(list(d['gsp'])), 'seed': r.randrange(2 ** 40)})
    return out


def same(a, b):
    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(map(same, a, b))
    if isinstance(a, float) or isinstance(b, float):
        return a is not None and b is not None and math.isclose(a, b, rel_tol=1e-12, abs_tol=1e-9)
    return a == b


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('openorbit')
    ap.add_argument('--cases', type=int, default=3000)
    ap.add_argument('--seed', type=int, default=1)
    a = ap.parse_args()
    oo = os.path.abspath(a.openorbit)
    qs = cases(oo, a.cases, a.seed)
    qf = os.path.join(tempfile.mkdtemp(prefix='particle_diff_'), 'queries.json')
    json.dump(qs, open(qf, 'w'))
    procs = [subprocess.Popen(c, cwd=ROOT, stdout=subprocess.PIPE) for c in (
        [sys.executable, '-I', os.path.join(HERE, 'particle_oracle.py'), oo, qf],
        ['cargo', 'run', '--quiet', '-p', 'lo-testkit', '--example', 'particle_query', '--', os.path.join(ROOT, 'data'), qf])]
    py, rs = [json.loads(p.communicate()[0]) for p in procs]
    bad = [(i, k, x[k], y[k]) for i, (x, y) in enumerate(zip(py, rs)) for k in x if not same(x[k], y[k])]
    hits = sum(1 for x in py for s in x['shots'] if s[1])
    print('%d cases, %d cannon hits, %d fields: %d differences' % (
        len(py), hits, sum(1 for x in py if x['zone']), len(bad) + abs(len(py) - len(rs))))
    for i, k, x, y in bad[:12]:
        print('  case %d %s: Python %s / Rust %s' % (i, k, x, y))
    sys.exit(1 if bad or len(py) != len(rs) else 0)


if __name__ == '__main__':
    main()
