"""Writes crates/lo-game/tests/data/astral_run.json: OpenOrbit's astral.py and pve_common.Run on a fake map. Whole runs rift after rift with
the portals and rewards drawn, the equipment changed on the way, some left and taken up again, the death or the last boss; and the CPU.
All instants are near noon UTC.

Usage: python3 -I gen_astral_fixture.py <OpenOrbit> > astral_run.json"""
import json, os, random, sys, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fake import *
import astral as E, monthly_rankings as MR, pve_common as PS, world as W

E.time = PS.time = MR.time = clock
KINDS = W.CFG['types']
KINDS.update(TYPES)
import event_gate as EKP
EKP.register_npcs(KINDS)


class Foe(Alien):
    def __init__(self, uid, tip, x, y):
        self.id, self.tip, self.d = uid, tip, KINDS[tip]
        self.hp, self.shield, self.alive, self.engaged, self.last_hit, self.invulnerable = self.d['hp'], 0, True, True, 0, None
        self.mover = W.Mover(x, y)


class Space(World):
    CFG_TYPES = KINDS

    def spawn_npc_at(self, tip, x, y, prep=None, wave=False):
        self.uid += 1
        n = Foe(self.uid, tip, int(x), int(y))
        prep(n)
        self.npcs[n.id] = n
        self.ev.append(['spawn', n.id, tip, int(x), int(y)] + [n.d[k] for k in ('hp', 'shield', 'damage', 'reward')])
        return n


def events(w):
    out, w.ev = w.ev, []
    return json.loads(json.dumps(out))


def keep(p):
    d = json.loads(json.dumps({k: p.d.get(k) for k in ('pve', 'monthly', 'ships', 'active_ship', 'items', 'upgrade_level', 'drones', 'ammunition', 'selected',
                                                       'next_ship', 'next_hangar', 'next_id')}))
    r = ((d['pve'] or {}).get('astral') or {}).get('run')
    if r and r.get('inside'):                  # the same lists as the pilot's while the ship is rented
        r['rented'] = None
    return d


def pilot(st):
    p = profile()
    p.d['pilot'].update(userName='Tester', level=20, userId=77)
    p.d['ships'] = {'5': {'lootId': 'ship_goliath', 'hangarId': 15, 'configs': {'1': {'laser': [1, 2]}, '2': {}}, 'active_config': 1, 'favorite': False,
                          'drone_config': {'1': {}, '2': {}}}}
    p.d.update(active_ship='5', items={'1': 'equipment_weapon_laser_lf-3', '2': 'equipment_weapon_laser_lf-4'}, upgrade_level={'1': 3},
               drones=[{'uid': 1, 'lootId': 'drone_flax', 'level': 2, 'points': 5}], ammunition={'ammunition_laser_ucb-100': 50, E.D['cpu']: 1},
               selected={'laser': 'ammunition_laser_ucb-100', 'rocket': None}, pve={'astral': st} if st is not None else {})
    p.d.pop('monthly', None)
    p.feats = []
    p.ach = lambda kind, **k: p.feats.append([kind, k])
    return p


def astral(p, lines):
    def activate(f):
        p.d['active_ship'] = f['shipId']
        lines.append('   ship %s' % f['shipId'])
    shop = types.SimpleNamespace(prize=lambda loot, n: [('got', loot, n)], reward=lambda loot, n: [('got', loot, n)], apply_stats=lambda: [('got', 'stats', 0)],
                                 activate=activate)
    return E.Astral(p, shop, lines.append)


class Log:
    """What is said on the map comes among its events."""
    def __init__(self, w):
        self.append = w.log


runs = []
for ship, rifts, dies in (('rl_sentinel', 15, False), ('rl_diminisher', 15, False), ('rl_pusat', 15, True), ('rl_zephyr', 9, True),
                          ('rl_diminisher', 1, True)):
    p = pilot({'gate': True, 'runs': [S.randrange(0, 9000) for _ in range(S.randrange(4))]})
    p.d['pve']['astral']['runs'].sort(reverse=True)
    before, seed, legs, dest = keep(p), S.randrange(1 << 30), [], None
    clock.now = NOON
    random.seed(seed)
    way = ['choose', ship]
    for n in range(rifts * 3):
        lines = []
        e = astral(p, lines)
        came = clock.now
        if way[0] == 'choose':
            windows = [json.loads(json.dumps(e.gate_jump()[1]))]
            dest = e.select_ship({'loadoutId': way[1]})
        elif way[0] == 'gate':
            windows, dest = [], e.choose_gate(way[1])
        else:
            e.leaving()
            between = keep(p)
            dest, msgs = e.gate_jump()
            windows = [between]
        lines, entry = [], lines
        w = Space(dest, p)
        e = astral(p, Log(w))
        run = e.attach(w)
        first, steps, died = events(w), [], False
        dying = dies and p.d['pve']['astral']['run']['rift'] >= rifts
        die_at = S.randrange(3, 25) if dying else None
        while run.phase not in ('hold', 'dead'):
            clock.now = round(clock.now + 0.9, 3)
            killed, act = [], None
            for a in list(w.npcs.values()):
                if S.random() < 0.6:
                    del w.npcs[a.id]
                    killed.append(a.id)
            hp = p.d['ship']['hitPoints'] = max(1000, p.d['ship']['hitPoints'] - S.randrange(0, 4000))
            if die_at is not None and len(steps) >= die_at and run.phase == 'fight':
                act, w.hero_dead = 'die', True
                run.on_death()
            run.tick(clock.now)
            steps.append([clock.now, act, killed, hp, events(w), p.d['ship']['hitPoints']])
        legs.append(dict(now=came, way=way, windows=windows, map=dest, entry=entry, first=first, steps=steps, asks=[], after=keep(p)))
        if not e.run:
            break
        if e.pending and S.random() < 0.9:                    # otherwise the choice waits: the rift again
            loot = S.choice(e.pending)[0]
            for ask in (S.choice(('nothing', loot)), loot):
                msgs = e.select_reward({'lootId': ask})
                legs[-1]['asks'].append(['reward', {'lootId': ask}, events(w) + [['send', m] if m[0] != 'got' else m for m in json.loads(json.dumps(msgs))]])
            r = e.run
            for ids in ([S.choice(r['items'])], r['inventory'][:2] + [1, 424242]):
                msgs = e.change_equipment({'modifiedItemIds': ids})
                legs[-1]['asks'].append(['change', {'modifiedItemIds': list(ids)}, [['send', m] if m[0] != 'got' else m for m in json.loads(json.dumps(msgs))]])
        legs[-1]['last'] = keep(p)
        portals = [g for l in legs[-1:] for part in [l['first']] + [s[4] for s in l['steps']] + [a[2] for a in l['asks']] for g in part if g[0] == 'add']
        portals = [g[1] for g in portals if g[1].get('windowed')]
        way = ['gate', S.choice(portals)] if portals and S.random() < 0.8 else ['again', None]
        clock.now += 20
    runs.append(dict(seed=seed, before=before, legs=legs, after=keep(p), feats=p.feats))

cpus = []
for n in range(60):
    p = pilot(S.choice((None, {}, {'gate': True}, {'gate': False, 'run': None}, {'run': {'rift': 3}})))
    p.d['ammunition'][E.D['cpu']] = S.choice((0, 1, 2))
    map_id, lines = S.choice((1, 5, 9, 9, 5, 2, 306)), []
    before = keep(p)
    e = astral(p, lines)
    msgs = e.use_cpu(map_id)
    wrong = [e.select_ship({'loadoutId': 'rl_none'}), e.select_reward({'lootId': 'x'}), None if e.run else e.change_equipment({})]
    cpus.append(dict(before=before, map=map_id, msgs=json.loads(json.dumps(msgs)), log=lines, portals=e.portals(map_id), wrong=wrong, after=keep(p)))
json.dump(dict(ship=dict(p.d['ship'], hitPoints=100000), runs=runs, cpus=cpus), sys.stdout, separators=(',', ':'))
