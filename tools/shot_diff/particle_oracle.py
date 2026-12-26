"""The Python side of particle_compare: `particle.Shot.fire_cannon` and `fire_drive` on the queries' profiles, in a world with one target."""
import contextlib
import json
import os
import random
import sys
import types

oo, qf = sys.argv[1:3]
sys.path.insert(0, os.path.join(oo, 'server'))
sys.dont_write_bytecode = True
real = sys.stdout
sys.stdout = sys.stderr
import particle as PT  # noqa: E402


class P:
    def __init__(self, d, mods):
        self.d, self._mods, self.lock, self.dirty = d, mods, contextlib.nullcontext(), False

    def mods(self):
        return self._mods

    def ship(self, sid=None):
        return self.d['ships'][str(sid or self.d['active_ship'])]

    def config(self, cid=None, sid=None):
        s = self.ship(sid)
        return s['configs'].setdefault(str(cid or s['active_config']), {})

    def ammo(self, loot):
        return self.d['ammunition'].get(loot, 0)

    def use_ammo(self, loot, n):
        self.d['ammunition'][loot] -= n

    def ach(self, *a, **k):
        pass


out = []
for q in json.load(open(qf)):
    p, hits, sent = P(q['profile'], q['mods']), [], []
    target = types.SimpleNamespace(id=7, alive=True, bot=None, d={}, speed=lambda: 0, mover=types.SimpleNamespace(pos=lambda now: (0, 0)))
    w = types.SimpleNamespace(
        p=p, npcs={7: target}, hero_dead=False, jumping=False, hid=1, last_combat=0, target=7, send=sent.extend,
        npc_effect=lambda *a, **k: None, later=lambda *a: None, log=lambda *a: None, hero_pos=lambda now: (0, 0), in_peace=lambda *a: False, attacked=lambda *a: None,
        ammo_msgs=lambda a: [], hit_npc=lambda i, d, t, strike=False, cannon=0: hits.append([d, strike]))
    shot = PT.Shot(w)
    random.seed(q['seed'])
    shots = []
    for i in range(6):
        del hits[:]
        fired = shot.fire_cannon(target, 1000.0 + 100 * i, q['slug'])
        shots.append([bool(fired), hits[0] if hits else None])
    fired = shot.fire_drive(target, 5000.0, q['gsp'])
    z = shot.zones[0] if shot.zones else None
    zone = z and [z['end_time'] - 5000.0, z['damage'], z['area'], z.get('slow', 0.0), 'follow' in z,
                  [z['aftershock_dmg'], z['aftershock_area']] if 'aftershock_dmg' in z else None]
    out.append({'shots': shots, 'zone': zone, 'left': p.ammo(q['gsp'])})
json.dump(out, real)
