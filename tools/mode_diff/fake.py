"""The fake map, clock and pilot of the PvE modes' fixtures (gen_arena_fixture.py, gen_ebl_fixture.py). Import it first: it goes to the server's
folder of the OpenOrbit checkout given on the command line."""
import json, os, random, sys, tempfile, time, types

os.chdir(sys.argv[1] + '/server')
sys.path.insert(0, '.')
sys.dont_write_bytecode = True
TMP = tempfile.mkdtemp()
sys.argv = ['x', TMP]
import game_data as DATA, map_links as H
from player_profile import Profile


class Clock:
    now = 0.0
    time = lambda self: self.now
    __getattr__ = lambda self, k: getattr(time, k)


clock = Clock()
NOON = 1750939200.0                        # Thursday 2025-06-26 12:00 UTC
DAY = 86400.0
S = random.Random(5)                       # the script's own draws
TYPES = DATA.shared('pve_modes.json')['kinds']


class Alien:
    def __init__(self, uid, tip, x, y):
        self.id, self.tip, self.d, self.x, self.y = uid, tip, TYPES[tip], x, y
        self.hp, self.shield, self.alive, self.engaged, self.last_hit, self.invulnerable = self.d['hp'], 0, True, True, 0, None
        self.mover = types.SimpleNamespace(pos=lambda t: (self.x, self.y))


class World:
    CFG_TYPES = TYPES

    def __init__(self, map_id, p):
        self.map_id, self.npcs, self.ev, self.p = str(map_id), {}, [], p
        self.map_w, self.map_h = H.map_size(map_id)
        self.ship, self.hero_dead, self.jumping, self.uid = (self.map_w // 3, self.map_h // 3), False, False, 0

    hero_pos = lambda self, now=0: self.ship
    send = lambda self, msgs: self.ev.extend(['send', m] if m[0] != 'got' else list(m) for m in msgs)
    log = lambda self, s: self.ev.append(['log', s])
    add_gate = lambda self, g: self.ev.append(['add', g])
    grant_loot = lambda self, loot, n, src: [('got', loot, n)]
    hurt_hero = lambda self, dmg, n, **kw: [('got', 'missile %d' % n.id, dmg)]

    def spawn_npc_at(self, tip, x, y, prep=None, wave=False):
        self.uid += 1
        n = Alien(self.uid, tip, int(x), int(y))
        prep(n)
        self.npcs[n.id] = n
        self.ev.append(['spawn', n.id, tip, int(x), int(y)])
        return n


def clean(m):
    """The time left in the month depends on the time zone."""
    if 'remainSeconds' in m[1]:
        return [m[0], dict(m[1], remainSeconds=None)]
    return list(m)


def events(w):
    out, w.ev = [[e[0], clean(e[1])] if e[0] == 'send' else e for e in w.ev], []
    return out


def profile():
    d = {'pilot': {'factionId': 2}, 'ship': {'hitMax': 100000, 'hitPoints': 100000}, 'other_items': {}}
    p = Profile(d, TMP + '/p%d.json' % S.randrange(1 << 40))
    p.ach = lambda *a, **k: None
    p.d['pilot']['factionId'] = 2
    p.d['ship']['hitMax'] = 100000
    return p


def keep(p):
    return json.loads(json.dumps({k: p.d.get(k) for k in ('pve', 'passes', 'other_items')}))
