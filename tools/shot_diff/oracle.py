"""The Python side of shot_diff: `World.laser_damage`, `laser_color`, `laser_range` and `other_ammo` on the queries' profiles."""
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
import world as W  # noqa: E402

time_now = [0.0]
W.time.time = lambda: time_now[0]
is_active = W.CAL.is_active
W.CAL.is_active = lambda ev: is_active(ev, time_now[0])


class P:
    def __init__(self, d, mods, lab):
        self.d, self._mods, self._lab, self.dirty = d, mods, lab, False

    def mods(self):
        return self._mods

    def lab_bonus(self, part):
        u = self.d.get('upgrades', {}).get(str(part))
        return W.ITEMS['lab']['bonuses'][str(part)].get(str(u[0]), 0) if u and u[1] > 0 else 0

    def ship_row(self):
        return W.ITEMS['ships'][self.d['ships'][self.d['active_ship']]['lootId']]

    def ammo(self, loot):
        return self.d['ammunition'].get(loot, 0)


out = []
for q in json.load(open(qf)):
    w = types.SimpleNamespace(p=P(q['profile'], q['mods'], None), next_overdrive=0.0, ramp=[1.0, 0.0], crit=False)
    for f in ('lasers', 'drone_lasers', 'laser_levels', 'laser_color', 'other_ammo'):
        setattr(w, f, types.MethodType(getattr(W.World, f), w))
    w.tech = types.SimpleNamespace(laser_bonus=lambda now: 0)
    w.anger = W.LASERS.Fervor()
    target = None if q['pvp'] else types.SimpleNamespace(d=q['npc'], tip=str(q['npc'].get('npc_id')))
    random.seed(q['seed'])
    shots = []
    for i in range(6):
        now = q['now'] + i * 1.1
        time_now[0] = now
        n, s = W.World.laser_damage(w, q['ammo'], target, now, pvp=q['pvp'])
        shots.append([n, s, w.crit])
    out.append({'shots': shots, 'color': w.laser_color(q['ammo']),
                'range': W.LASERS.range_factor(w.lasers() + w.drone_lasers()),
                'laser': w.other_ammo('laser', q['ammo'], q['need']),
                'rocket': w.other_ammo('rocket', 'ammunition_rocket_r-310', q['need'])})
json.dump(out, real)
