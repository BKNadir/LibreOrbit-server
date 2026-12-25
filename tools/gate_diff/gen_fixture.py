"""Writes crates/lo-game/tests/data/gate_run.json: OpenOrbit's galaxy_gates.Run on a fake map, every wave of every gate, with a seeded
script of kills, deaths and Hades returns; what the map was told at each step, and the portals of X-1.

Usage: python3 -I gen_fixture.py <OpenOrbit> > gate_run.json"""
import json, os, random, sys, tempfile, types

os.chdir(sys.argv[1] + '/server')
sys.path.insert(0, '.')
sys.dont_write_bytecode = True
TMP = tempfile.mkdtemp()
sys.argv = ['x', TMP]
import galaxy_gates as G, map_links as H
from player_profile import Profile

clock = types.SimpleNamespace(now=1000.0)
G.time = types.SimpleNamespace(time=lambda: clock.now)
G.Run.complete = lambda self: (self.w.ev.append(['complete']), setattr(self, 'phase', 'done'))
S = random.Random(7)                       # the script's own draws


class Alien:
    def __init__(self, uid, d, x, y):
        self.id, self.d, self.x, self.y, self.hp = uid, d, x, y, d['hp']
        self.alive, self.invulnerable, self.hp_floor, self.next_think = True, None, 0, None
        self.mover = types.SimpleNamespace(pos=lambda t: (self.x, self.y))


class World:
    def __init__(self, map_id):
        self.map_id, self.npcs, self.visible, self.ev, self.new = str(map_id), {}, set(), [], []
        self.map_w, self.map_h = H.map_size(map_id)
        self.ship, self.hero_dead, self.jumping, self.uid = (self.map_w // 3, self.map_h // 3), False, False, 0

    hero_pos = lambda self: self.ship
    send = lambda self, msgs: self.ev.append(['send', msgs])
    log = lambda self, s: self.ev.append(['log', s])
    add_gate = lambda self, g: self.ev.append(['add', g])
    remove_gate = lambda self, i: self.ev.append(['remove', i])
    auto_jump = lambda self, g, sec: self.ev.append(['auto', g, sec])
    cinematic = lambda self, x, y: self.ev.append(['film', x, y])

    def npc_visual(self, n, kind, on):
        return ('shield', n.id, on)

    def spawn_npc_at(self, tip, x, y, model=None, wave=False):
        self.uid += 1
        key, wave_no, i = tip[3:].rsplit('_', 2)
        n = Alien(self.uid, G.GATES[key]['waves'][int(wave_no)]['alien_spawns'][int(i)], int(x), int(y))
        self.npcs[n.id] = n
        self.new.append(n)
        self.ev.append(['spawn', n.id, tip, int(x), int(y), bool(model)])
        return n


def events(w):
    """The step's events, a message each; the wait of the boss waves' aliens is known only after the spawn."""
    out = []
    for e in w.ev:
        if e[0] == 'send':
            out += [list(m) if m[0] == 'shield' else ['send', m] for m in e[1]]
            continue
        if e[0] == 'spawn':
            e = e + [w.npcs[e[1]].next_think]
        out.append(e)
    w.ev = []
    return out


prof = Profile(json.load(open('data/defaults/login.json')).get('seed', {}), TMP + '/p.json')
prof.d['pilot']['factionId'] = 2
prof.ship_look = lambda: 'own'
k = G.Gates(prof, log=lambda s: None)
runs = []
for key, g in G.GATES.items():
    for wave in range(len(g['waves'])):
        for plan in ('win', 'die') if wave in (0, len(g['waves']) - 1) or key == 'hades' else ('win',):
            G_ = k.gate(key)
            G_.update(ready=True, wave=wave, hp=3 if plan == 'win' else 2)
            G_.pop('cleared', None)
            here = G.wave_map(g, wave)
            w = World(here)
            clock.now, seed = 1000.0, S.randrange(1 << 30)
            random.seed(seed)
            steps, dead_for = [], 0
            run = G.Run(k, w, key)
            w.visible = w.npcs                      # every shield is shown
            first, state, fell = events(w), {}, 0
            for _ in range(20000):
                clock.now = round(clock.now + 0.7, 3)
                killed, act = [], None
                for n in list(w.npcs.values()):
                    guarded = n.invulnerable and n.invulnerable()
                    if guarded:
                        continue
                    if n.id in run.keep and n.hp_floor and n.hp > n.hp_floor:
                        if S.random() < 0.15:                     # shot down to its floor
                            n.hp = n.hp_floor
                            state[n.id] = n.hp
                            run.boss_at_floor(n)
                    elif not (n.id in run.keep and n.hp_floor) and S.random() < 0.4:
                        del w.npcs[n.id]
                        state.pop(n.id, None)
                        killed.append(n.id)
                if plan == 'die' and fell < 2 and run.phase == 'fight' and S.random() < 0.08 and not dead_for:
                    fell += 1
                    w.hero_dead, dead_for = True, 4
                    act = 'die'
                    left = run.on_death()
                elif dead_for:
                    dead_for -= 1
                    if not dead_for:
                        if run.phase != 'dead':
                            break
                        run.revive()
                        w.hero_dead, act = False, 'revive'
                w.ship = (w.ship[0] + S.choice((-40, 0, 40)), w.ship[1] + S.choice((-40, 0, 40)))
                run.tick(clock.now)
                out = events(w)
                guards = sorted(n.id for n in w.npcs.values() if n.invulnerable and n.invulnerable())
                floors = {str(n.id): n.hp_floor for n in w.npcs.values() if n.id in run.keep and n.hp_floor}
                if out or killed or act:
                    steps.append([clock.now, list(w.ship), act, killed, dict((str(a), b) for a, b in state.items()), out, guards, floors])
                if run.phase in ('move', 'done'):
                    break
            else:
                raise SystemExit('%s %d never ends' % (key, wave))
            runs.append(dict(key=key, wave=wave, map=here, hp=3 if plan == 'win' else 2, seed=seed, first=first, steps=steps,
                             end=[run.phase, k.gate(key)['wave'], k.gate(key)['hp'], k.gate(key).get('cleared')]))
            G_.pop('cleared', None)
for key in G.GATES:
    k.gate(key).update(ready=True, wave=min(3, len(G.GATES[key]['waves']) - 1), hp=2)
portals = []
for fac, home in ((1, 1), (2, 5), (3, 9)):
    prof.d['pilot']['factionId'] = fac
    st = dict(posX=1000 + 900 * fac, posY=2000 * fac)
    portals.append([fac, home, st, k.home_portals(home, st), k.home_portals(home, None)])
json.dump(dict(runs=runs, portals=portals, gates={k_: dict(v) for k_, v in prof.d['gates']['gates'].items()}), sys.stdout,
          separators=(',', ':'))
