"""Compares the pilot's shots (crates/lo-game/src/shot.rs) with OpenOrbit's world.py.

Both answer the same random cases (oracle.py for Python, the shot_query example for Rust): six salvos in a row with the same seed (hull and
shield damage, critical hits, the ramping ammo), the beam's color, the lasers' range factor and the ammo taken when one runs out.

Usage: python3 -I compare.py <OpenOrbit checkout> [--cases N] [--seed N]     Exit status 1 if anything differs.
"""
import argparse
import json
import os
import random
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
MODS = ('laser', 'home_laser', 'npc', 'npc_laser', 'pvp_laser', 'pvp_damage', 'drone_laser')


def cases(oo, n, seed):
    r = random.Random(seed)
    data = os.path.join(oo, 'server', 'data')
    items = json.load(open(os.path.join(data, 'items.json')))
    npcs = [d for d in json.load(open(os.path.join(data, 'npc.json')))['types'].values() if isinstance(d, dict) and 'name' in d]
    lasers = [k for k in items['lasers'] if not k.startswith('_')]
    ammo = [k for k in items['laser_ammo'] if not k.startswith('_')]
    rockets = [k for k in items['rockets'] if not k.startswith('_')]
    ships = [k for k, v in items['ships'].items() if isinstance(v, dict) and v.get('laser')]
    out = []
    for i in range(n):
        ship = r.choice(ships)
        kinds = r.sample(lasers, r.choice((1, 1, 2, 4)))
        own = [r.choice(kinds) for _ in range(r.randint(0, items['ships'][ship]['laser']))]
        drones = [[r.randint(1, 6), [r.choice(kinds) for _ in range(r.randint(0, 2))]] for _ in range(r.randint(0, 10))]
        d = {'active_ship': '1', 'ships': {'1': {'lootId': ship}}, 'equipment': {'laser': own},
             'equipment_level': {'laser': [r.randint(0, 5) for _ in own[:r.randint(0, len(own))]]},
             'drone_equipment': drones,
             'drone_equipment_level': [[r.choice(('drone_iris', 'drone_apis', 'drone_zeus')), r.randint(0, 5), [r.randint(0, 5) for _ in l]]
                                       for _, l in drones],
             'ammunition': {k: r.choice((0, 5, 5000)) for k in r.sample(ammo, 8) + r.sample(rockets, 5)},
             'upgrades': {'0': [r.choice((11, 12, 13, 14, 15)), r.choice((0, 50))]} if r.random() < 0.4 else {}}
        out.append({'profile': d, 'mods': {k: round(r.uniform(-0.1, 0.6), 3) for k in r.sample(MODS, r.randint(0, 5))},
                    'ammo': r.choice(ammo), 'pvp': r.random() < 0.25, 'npc': r.choice(npcs), 'seed': r.randrange(2 ** 40),
                    'now': 1760000000.0 + r.randrange(3 * 10 ** 7), 'need': r.choice((1, 20))})
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('openorbit')
    ap.add_argument('--cases', type=int, default=3000)
    ap.add_argument('--seed', type=int, default=1)
    a = ap.parse_args()
    oo = os.path.abspath(a.openorbit)
    qs = cases(oo, a.cases, a.seed)
    qf = os.path.join(tempfile.mkdtemp(prefix='shot_diff_'), 'queries.json')
    json.dump(qs, open(qf, 'w'))
    procs = [subprocess.Popen(c, cwd=ROOT, stdout=subprocess.PIPE) for c in (
        [sys.executable, '-I', os.path.join(HERE, 'oracle.py'), oo, qf],
        ['cargo', 'run', '--quiet', '-p', 'lo-testkit', '--example', 'shot_query', '--', os.path.join(ROOT, 'data'), qf])]
    py, rs = [json.loads(p.communicate()[0]) for p in procs]
    bad = [(i, k, x[k], y[k]) for i, (x, y) in enumerate(zip(py, rs)) for k in x if x[k] != y[k]]
    print('%d cases, %d salvos: %d differences' % (len(py), 6 * len(py), len(bad) + abs(len(py) - len(rs))))
    for i, k, x, y in bad[:12]:
        print('  case %d %s (%s, %s): Python %s / Rust %s' % (i, k, qs[i]['ammo'], 'player' if qs[i]['pvp'] else qs[i]['npc']['name'], x, y))
    sys.exit(1 if bad or len(py) != len(rs) else 0)


if __name__ == '__main__':
    main()
