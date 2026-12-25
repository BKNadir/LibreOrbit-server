"""Writes crates/lo-game/tests/data/cbs_run.json: OpenOrbit's cbs.py for one pilot without a map. Two days of the thirteen asteroids: the rival
clans that build, a station of the pilot's own whose deflector runs out and recharges over the prime time, its repairs, its boosters.
The instants are local times of June 2026, and times in the records are seconds after the start, so the fixture does not depend on the time zone.

Usage: python3 -I gen_fixture.py <OpenOrbit> > cbs_run.json"""
import copy, datetime, json, os, sys, threading, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.join(os.path.abspath(sys.argv[1]), 'server'))
import cbs as CB

START = datetime.datetime(2026, 6, 10, 15, 30).timestamp()
clock = types.SimpleNamespace(now=START, time=lambda: clock.now, strftime=__import__('time').strftime, localtime=__import__('time').localtime)
CB.time = clock
FULL = {l: m['hp'][0] for l, m in CB.MODS.items()}


def record(loot, hp=1.0, shield=1.0, level=0):
    full = CB.MODS[loot]['hp'][level]
    return dict(loot=loot, level=level, hp=int(full * hp), shield=int(full * 0.8 * shield))


def profile(repair, sec, hits):
    loots = ['module_hulm-1', 'module_defm-1', 'module_repm-1' if repair else 'module_ltm-lr', 'module_ltm-mr', 'module_ram-la', 'module_xpm-1',
             'module_honm-1', 'module_dmgm-1']
    mods = {str(CB.ITEM_BASE + i + 1): record(l, 1.0 if i in hits else 0.2 + 0.1 * i, 0.5, i % 3) for i, l in enumerate(loots)}
    slots = {str(i): {'iid': CB.ITEM_BASE + i + 1, 'install_end': START - 50, 'install_sec': 50, 'installed': True} for i in range(len(loots))}
    built = {'state': 'built', 'owner': 'player', 'founded': START - 3600, 'slots': slots, 'version': 2, 'last_repair': START, 'last_damage': START - 10,
             'deflector': {'on': True, 'sec': sec, 'closed_until': 0.0, 'last': START}}
    half = {'state': 'vacant', 'version': 1, 'slots': {'0': {'iid': CB.ITEM_BASE + 20, 'install_end': START + 40, 'install_sec': 50}}}
    mods[str(CB.ITEM_BASE + 20)] = record('module_hulm-1')
    return {'pilot': {'userName': 'pilot', 'userId': 77, 'factionId': 1, 'clanId': 5, 'uridium': 1000, 'credits': 1000}, 'position': {'mapId': 1, 'x': 0, 'y': 0},
            'clan': {'id': 5, 'tag': 'ABC', 'name': 'Alphabet', 'company': 1}, 'other_items': {'module_ram-ma': 2},
            'cbs': {'modules': mods, 'asteroids': {'3': built, '7': half}, 'daily': [], 'stats': {}, 'order': 20}}


def after(x):
    """Times as seconds after the start."""
    if isinstance(x, dict):
        return {k: after(v) for k, v in x.items()}
    if isinstance(x, list):
        return [after(v) for v in x]
    return round(x - START, 3) if isinstance(x, (int, float)) and not isinstance(x, bool) and x > 1.5e9 else x


def run(repair, sec, hits, steps):
    d = profile(repair, sec, hits)
    clock.now = START
    p = types.SimpleNamespace(d=d, dirty=False, lock=threading.RLock(), mods=lambda: {}, hint=None, ach=lambda *a, **k: None)
    c = CB.Cbs(p, None, lambda *a: None)
    c.starmap_msgs = lambda: []
    for aid in CB.ASTEROIDS:          # as the login's star map does
        c.ast(aid)
    first = after(copy.deepcopy(d))
    seen, now = [], 0.0
    for s in steps:
        now += s
        clock.now = START + now
        c.tick(clock.now)
        seen.append({'at': now, 'cbs': after(copy.deepcopy(d['cbs'])), 'mods': c.mods()})
    return {'profile': first, 'steps': seen}


fine = [1.0] * 45 + [30.0] * 20 + [600.0] * 12 + [3600.0] * 40
coarse = [1.0, 5.0, 3600.0 * 5, 1.0, 3600.0 * 30, 600.0]
runs = [run(True, 1800.0, (), fine), run(False, 5400.0, (0,), fine), run(True, 60.0, (0, 1, 2), coarse), run(False, 86400.0, (3,), coarse)]
print(json.dumps({'start': '2026-06-10 15:30:00', 'runs': runs}, separators=(',', ':')))
