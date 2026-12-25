"""Writes crates/lo-game/tests/data/labyrinth.json: the portals of the 16 maps, the regions and the alien types of OpenOrbit.

Usage: python3 gen_fixture.py <OpenOrbit> > labyrinth.json"""
import json, os, sys, time

os.chdir(sys.argv[1] + '/server')
sys.path.insert(0, '.')
sys.dont_write_bytecode = True
import labyrinth as L, event_gate as E, map_links as H

types = {}
E.register_npcs(types)
at = lambda *t: time.mktime(t + (0, 0, 0, -1))
hours = []
for day in (21, 26):                    # a Monday, a Saturday
    for h in range(24):
        for m in (0, 59):
            t = at(2026, 12, day, h, m)
            tm = time.localtime(t)
            slots = L.L['hours_weekend'] if tm.tm_wday >= 5 else L.L['hours']
            hours.append([2026, 12, day, h, m, any(a <= h + m / 60.0 < b for a, b in slots)])
json.dump(dict(portals={k: L.portals(k, 5) for k in L.MAPS},
               zones=[[k, x, y, L.ZONES.index(L.zone_of(k, x, y))] for k in (430, 445) for x in (0, 20000, 21000, 30000) for y in (0, 13000, 13100, 20000)],
               hours=hours, types={k: v for k, v in types.items() if k.startswith('lab_')}), sys.stdout, sort_keys=True)
