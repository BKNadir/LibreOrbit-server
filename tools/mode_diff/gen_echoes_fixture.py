"""Writes crates/lo-game/tests/data/echoes_run.json: OpenOrbit's echoes.py and pve_common.Run on a fake map. The fifty levels in a row, some of them
lost first (the pilot, the friendly ship, the time), with their rewards; and the requests that are refused. All instants are near noon UTC.

Usage: python3 -I gen_echoes_fixture.py <OpenOrbit> > echoes_run.json"""
import json, math, os, random, sys, types

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from fake import *
import echoes as E, pve_common as PS, world as W

E.time = PS.time = clock
KINDS = W.CFG['types']
KINDS.update(TYPES)                       # as game.py does


class Foe(Alien):
    def __init__(self, uid, tip, x, y):
        self.id, self.tip, self.d = uid, tip, KINDS[tip]
        self.hp, self.shield, self.alive, self.engaged, self.last_hit, self.invulnerable = self.d['hp'], 0, True, True, 0, None
        self.mover, self.ambush = W.Mover(x, y), None


class Space(World):
    CFG_TYPES = KINDS

    def __init__(self, map_id, p):
        World.__init__(self, map_id, p)
        self.boxes, self.groups = {}, []
        self.alien = types.SimpleNamespace(expire=self.expire)

    def expire(self, n):
        n.alive = False
        self.npcs.pop(n.id, None)
        if n.id == 0:
            self.ev.append(['ally gone'])
        elif self.ev and self.ev[-1][0] == 'clear':
            self.ev[-1][1] = sorted(self.ev[-1][1] + [n.id])
        else:
            self.ev.append(['clear', [n.id]])

    def drop_box(self, kind, x, y, content, life):
        self.ev.append(['box', kind, int(x), int(y)])
        self.boxes['h'] = {}
        return 'h'

    def spawn_npc_at(self, tip, x, y, prep=None, wave=False):
        if tip.startswith('pm_ally'):
            n = Foe(0, tip, int(x), int(y))
            self.ev.append(['ally', tip, int(x), int(y), n])
            return n
        self.uid += 1
        n = Foe(self.uid, tip, int(x), int(y))
        prep(n)
        self.npcs[n.id] = n
        self.ev.append(['spawn', n.id, tip, int(x), int(y)] + [n.d[k] for k in ('hp', 'shield', 'damage')] + [n])
        return n

    def events(self):
        out, self.ev = self.ev, []
        for e in out:
            if e[0] == 'spawn':
                a = e.pop().ambush
                if a and not any(a is g for g in self.groups):
                    self.groups.append(a)
                e.append(a and [a['r'], next(i for i, g in enumerate(self.groups) if g is a)])
            elif e[0] == 'ally':
                n = e.pop()
                e += [n.hp, n.shield]
            elif e[0] == 'send' and e[1][0] == 'MoveCommand':
                e[:] = ['ally moves', e[1][1]['x'], e[1][1]['y']]
            elif e[0] == 'send':
                e[1] = clean(e[1])
        return json.loads(json.dumps(out))


def clean(m):
    """The month's last day is the computer's own."""
    return [m[0], dict(m[1], eventEndTime='')] if 'eventEndTime' in m[1] else list(m)


keep = lambda p: json.loads(json.dumps(dict(pve=p.d.get('pve'), other_items=p.d['other_items'], active_ship=p.d['active_ship'])))
SHIPS = {str(k): {'lootId': 'ship_goliath' if k % 2 else 'ship_vengeance', 'hangarId': 10 + k, 'configs': {}, 'active_config': 1, 'on_loan': k == 6} for k in range(1, 8)}


def pilot(st=None, tickets=0):
    p = profile()
    p.d['pilot'].update(userName='Tester', level=20, userId=77)
    p.d['ships'], p.d['active_ship'] = json.loads(json.dumps(SHIPS)), '1'
    p.d['pve'] = {'echoes': dict(st, period='2025-06')} if st else {}
    p.d['other_items'] = {E.D['ticket']: tickets} if tickets else {}
    p.feats = []
    p.ach = lambda kind, **k: p.feats.append([kind, k])
    return p


def echoes(p, lines):
    shop = types.SimpleNamespace(reward=lambda loot, n: [('got', loot, n)], activate=lambda f: p.d.update(active_ship=f['shipId']))
    e = E.Echoes(p, shop, lines.append)
    e.titles = lambda t: p.feats.append(['title', t])
    return e


START = dict(level=1, highest=0, duration=0, first=[], roster=[11, 12, 13, 14, 15], none=[], order={}, run=False)
clock.now = NOON
p = pilot(START, 1)
seed, before, legs = 11, keep(p), []
random.seed(seed)
no = 1
while no <= 50:
    lines, ship = [], 11 + S.randrange(5)
    p.d['pve']['echoes']['none'] = []
    kind = E.LEVELS[no if no % 5 == 0 else (p.d['pve']['echoes']['order'].get(str((no - 1) // 5)) or [0] * 5)[(no - 1) % 5] or no]['type']
    end = S.choice(['win'] * 5 + ['dies', 'late', 'ally'])
    e = echoes(p, lines)
    dest, msgs = e.start_level({'hangarId': ship})
    kind = e.level['type']
    w = Space(dest, p)
    e.log = w.log
    came = clock.now
    run = e.attach(w)
    first, steps, end_at = w.events(), [], S.randrange(3, 40)
    while e.level:
        clock.now = round(clock.now + (S.choice((9.7, 31.3)) if end == 'late' else 0.9), 3)
        killed, act = [], None
        for n in list(w.npcs.values()):
            if S.random() < 0.5 and not (end == 'late' and S.random() < 0.97):
                n.alive = False
                del w.npcs[n.id]
                killed.append(n.id)
        if len(steps) >= end_at and end == 'dies':
            act, w.hero_dead = 'die', True
            run.on_death()
        elif len(steps) >= end_at and end == 'ally' and e.ally_npc:
            act, e.ally_npc.alive = 'ally', False
            e.fail('The protected ship was destroyed.')
        run.tick(clock.now)
        steps.append([clock.now, act, killed, w.events()])
    legs.append(dict(ship=ship, level=no, now=came, map=dest, type=kind, start=[clean(m) for m in msgs], entry=lines, first=first, steps=steps))
    no = p.d['pve']['echoes']['level']
    clock.now += 20
levels = dict(seed=seed, before=before, legs=legs, after=keep(p), feats=p.feats)

asks = []
for n in range(200):
    clock.now = NOON
    p = pilot(S.choice((None, START, dict(START, roster=[]), dict(START, none=[11], run=True), dict(START, level=51, highest=50),
                        dict(START, level=S.randrange(1, 40), highest=S.randrange(40, 50), run=True), dict(START, title_pending=True))), S.choice((0, 0, 1, 2)))
    p.d['pilot']['level'] = S.choice((14, 15))
    before, lines, seed = keep(p), [], S.randrange(1 << 30)
    random.seed(seed)
    e = echoes(p, lines)
    what = S.choice(('select', 'start', 'enter', 'hall', 'window'))
    f, dest = {}, None
    if what == 'select':
        f = {'hangarId': S.choice(([], [11], [11, 11], [11, 12, 13, 14, 15], [11, 12, 13, 14, 15, 17], [16], [99], [17, 12]))}
        msgs = e.select_ships(f)
    elif what == 'start':
        f = {'hangarId': S.choice((11, 12, 16, 99, 0))}
        dest, msgs = e.start_level(f)
    elif what == 'enter':
        dest, msgs = e.enter_hall()
    elif what == 'window':
        msgs = [E.GALAXY.screen('Choose your ships first (hangar).'), e.ship_list()] if not e.st['roster'] else [e.roster_cmd()]
    else:                                                     # as pve_modes.attach
        w = Space(E.D['hall'], p)
        e.attach(w)
        w.send([e.info_cmd()])
        if e.jump_info_cmd()[1]['levels']:
            w.send([e.jump_info_cmd()])
        msgs = [x[1] for x in w.events()]
    asks.append(dict(what=what, f=f, seed=seed, level=p.d['pilot']['level'], before=before, map=dest, msgs=[clean(m) for m in msgs], log=lines, after=keep(p),
                     feats=p.feats))
json.dump(dict(ships=SHIPS, ship=p.d['ship'], levels=levels, asks=asks), sys.stdout, separators=(',', ':'))
