"""Writes crates/lo-game/tests/data/ebl_run.json: OpenOrbit's ebl.py and pve_common.Run on a fake map. Runs from several waves on: room after
room, the boosters chosen at the checkpoints, the death at the end; and the CPU. All instants are near noon UTC.

Usage: python3 -I gen_ebl_fixture.py <OpenOrbit> > ebl_run.json"""
import json, os, random, sys, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fake import *
import ebl as E, monthly_rankings as MR, pve_common as PS

E.time = PS.time = MR.time = clock


class Space(World):
    def spawn_npc_at(self, tip, x, y, prep=None, wave=False):
        n = World.spawn_npc_at(self, tip, x, y, prep, wave)
        self.ev[-1] += [n.d[k] for k in ('hp', 'shield', 'damage', 'reward', 'cargo')]
        return n


def clean(m):
    """The Rank tab's time is local."""
    m = json.loads(json.dumps(m))
    if m[0] == 'EternalBlacklightRankingEventInfoCommand':
        i = m[1]['rankInfoCommand']
        for r in i['topRankers'] + [i['myRank']]:
            r['lastUpdateTime'] = bool(r['lastUpdateTime'])
    return m


def events(w):
    out, w.ev = [[e[0], clean(e[1])] if e[0] == 'send' else e for e in w.ev], []
    return out


def keep(p):
    d = json.loads(json.dumps({k: p.d.get(k) for k in ('pve', 'monthly', 'ammunition')}))
    if (d['pve'] or {}).get('ebl') == {}:              # made by reading it
        del d['pve']['ebl']
    return d


SHOP = types.SimpleNamespace(prize=lambda loot, n: [('got', loot, n)], apply_stats=lambda: [('got', 'stats', 0)])


def pilot(d):
    p = profile()
    p.d['pilot'].update(userName='Tester', level=20)
    p.d.update(d)
    p.d.pop('monthly', None)
    p.feats = []
    p.ach = lambda kind, **k: p.feats.append([kind, k])
    return p


runs = []
for start, uridium, rooms, dies in ((0, 0, 3, True), (0, 0, 1, False), (7, 74990, 1, True), (24, 0, 1, True), (30, 100, 2, False), (48, 0, 3, True),
                                    (50, 74000, 2, True), (101, 0, 2, True), (150, 0, 1, True), (254, 0, 2, True), (509, 0, 2, False)):
    run = dict(wave=start, points=0, option=[], weight={}, active={}, uridium=uridium, start=5)
    p = pilot({'pve': {'ebl': dict(gate=False, run=run, best=S.choice((0, 60, 300)))} if start else {'ebl': {'gate': True}}})
    before, seed, legs = keep(p), S.randrange(1 << 30), []
    clock.now = NOON
    random.seed(seed)
    for leg in range(rooms):
        lines = []
        e = E.Ebl(p, SHOP, lines.append)
        came = clock.now
        dest, _ = e.gate_jump()
        w = Space(dest, p)
        e.log = w.log
        e.attach(w)
        first, steps, run, died = events(w), [], w.gate, 0
        die_at = S.randrange(3, 60) if dies and leg == rooms - 1 else None
        while True:
            clock.now = round(clock.now + 0.9, 3)
            killed, act = [], None
            for n in list(w.npcs.values()):
                if S.random() < 0.5:
                    del w.npcs[n.id]
                    killed.append(n.id)
            if die_at is not None and len(steps) >= die_at and run.phase == 'fight':
                act = 'die'
                w.hero_dead = True
                run.on_death()
            run.tick(clock.now)
            out = events(w)
            if out or killed or act:
                steps.append([clock.now, act, killed, out])
            if run.phase == 'hold' or act:
                break
        picks = []
        while (p.d['pve']['ebl'].get('run') or {}).get('points'):
            i = S.choice((0, 1, 2, 3, 3, 7))
            msgs = e.choose({'choosenOption': i})
            picks.append([i, [clean(m) if m[0] != 'got' else list(m) for m in msgs], events(w), sorted(e.mods(dest).items())])
        again = Space(dest, p)                     # the room again (a new login): the checkpoint, or only the way out
        e.log = again.log
        e.attach(again)
        legs.append(dict(now=came, map=dest, entry=lines, first=first, steps=steps, picks=picks, again=events(again)))
        clock.now += 20
    runs.append(dict(seed=seed, before=before, legs=legs, after=keep(p), feats=p.feats,
                     titles=(p.d.get('achievements') or {}).get('titles') or []))

cpus = []
for n in range(120):
    p = pilot({'pve': S.choice(({}, {'ebl': {'gate': True}}, {'ebl': {'run': dict(wave=3, points=0, option=[], weight={}, active={}, uridium=0, start=5)}},
                                {'ebl': {'run': None, 'best': 4}})),
               'ammunition': {E.D['cpu']: S.choice((0, 1, 1, 4))}})
    p.d['pilot']['level'] = S.choice((16, 17, 20, 20))
    map_id = S.choice((306, 307, 307, 307, 5))
    before, lines = keep(p), []
    e = E.Ebl(p, SHOP, lines.append)
    msgs = e.use_cpu(map_id)
    cpus.append(dict(before=before, level=p.d['pilot']['level'], map=map_id, msgs=[clean(m) for m in msgs] if msgs else None, log=lines,
                     portals=e.portals(map_id), after=keep(p)))
json.dump(dict(runs=runs, cpus=cpus), sys.stdout, separators=(',', ':'))
