"""Writes crates/lo-game/tests/data/event_maps.json: OpenOrbit's indicators of the map events at many moments and map classes, the
motherships' legs, and the aliens and boxes each map class gets.

Usage: python3 gen_fixture.py <OpenOrbit> > event_maps.json     (the moments are local times, so the test runs in any time zone)"""
import json, os, sys, time, types

os.environ['TZ'] = 'Europe/Brussels'
time.tzset()
os.chdir(sys.argv[1] + '/server')
sys.path.insert(0, '.')
sys.dont_write_bytecode = True
import event_maps as M, event_calendar as C, map_links as H

ids = {}
for m in range(1, 500):
    ids.setdefault(H.map_class(m), m)
CLASSES = [c for c in ('X-1', 'X-2', 'X-5', 'X-8', '4-1', '4-4', '4-5', '5-2') if c in ids]
infos, places = [], []
for month in range(1, 13):
    for day in (1, 8, 14, 20, 25, 28):
        for hour in (3, 12, 20):
            t = time.mktime((2026, month, day, hour, 17, 5, 0, 0, -1))
            at = '2026-%02d-%02dT%02d:17:05' % (month, day, hour)
            for c in CLASSES:
                e = M.MapEvents(types.SimpleNamespace(map_id=ids[c], npcs={}))
                for k, s in e.here(t):
                    e.state(k)['counter'] = 7
                got = e.info_msgs(t)
                if got:
                    infos.append([at, c, got])
                here = e.here(t)
                if here:
                    places.append([at, c, [[k, e.minion_types(s), [b['type'] for b in s.get('boxes', [])]] for k, s in here]])
seen, short = set(), []
for t, c, x in places:
    key = json.dumps([c, x])
    if key not in seen:
        seen.add(key)
        short.append([t, c, x])
legs = []
for k, g in M.rovers('hitac'):
    M.ROVER[k] = 1000.0
    for t in (1000, 1599, 1600, 4700, 9999, 100000):
        legs.append([g, 1000.0, t, M.route_at(k, g, t), list(M.route_leg(k, g, t))])
json.dump(dict(infos=infos[::7], places=short, legs=legs, no_cargo=sorted(M.NO_CARGO)), sys.stdout)
