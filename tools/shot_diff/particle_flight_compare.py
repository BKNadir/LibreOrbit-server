"""Compares the particle cannons and the Singularity Drive in flight on both servers with the three pilots of clan_diff, each on a map of its own:
main fires each kind of slug and a GSP at an alien (refusals, cooldown, effects, the drive's field), the extra save has neither cannon nor
drive, the guest's RG-SL and AGS-X fire with the lasers. Every shot hits, weakly, in a copy of the data. Where the aliens wander is drawn: which
messages came is compared, not how many (about 60 s). Now and then no alien has another one beside it on one side: one difference in "from one
alien to the others".

Usage (Linux): python3 -I particle_flight_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, json, math, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, '..', 'mode_diff', 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'none'
C.SHOWN = re.compile(r'^ShipCreate|^ShipDestroyed|^ShipRemove|^AttackHit|^AttackMissed|^CannonAttack|^PlayVisualEffect|^VisualModifier|^MenuItemStatus|^MenuItemTimer|^Move')
C.TEXT = re.compile(r'^$')
C.LOGGED = r'panic|Traceback|cannon not|drive not|slug selected|GSP selected'
G.SET.update(npc_count=3, npc_count_bonus=3, npc_damage=0, npc_hp=10)
SLUGS = ['ammunition_slug_ths-d01', 'ammunition_slug_cos-d01', 'ammunition_slug_els-d01', 'ammunition_slug_aus-d01']
GSP = ['ammunition_spool_gsp-30', 'ammunition_spool_gsp-75']


def sure(d):
    """No luck, and shots an alien survives."""
    c = d['cannon_common']
    c.update(range=1500, hit=1, crit=0, damage_range=[1, 1], interval_sec=2)
    c['abrasion']['sec'] = 5
    for s in d['slugs'].values():
        s['multiplier'] = 0.01
    for k in d['gsp']:
        d['gsp'][k] = 0.01
    d['drive_common'].update(range=1500, hit=1, cooldown_sec=4, duration_sec=4)
    for r in d['cannons'].values():
        if r.get('immobilize'):
            r['immobilize'].update(chance=1, pve_sec=2, immunity_sec=3)


def fit(d, slot, loots):
    ship = d['ships'][str(d['active_ship'])]
    for loot in loots:
        i = int(d['next_id'])
        d['next_id'] = i + 1
        d['items'][str(i)] = loot
        ship['configs'][str(ship.get('active_config') or 1)].setdefault(slot, []).append(i)
        if slot != 'extra':
            d.setdefault('particle', {})[str(i)] = {'attribute': [], 'right': 0, 'star': 0}


def setup(main, extra, guest):
    for d, m in ((main, 2), (guest, 6), (extra, 10)):
        d['position'].update(mapId=m, x=10000, y=6000)
        d['ammunition'].update({k: 50 for k in SLUGS + GSP})
        d['selected'].update(slug=SLUGS[0], gsp=GSP[0])
    cannons = ['equipment_weapon_cannon_r-' + n for n in ('helios', 'nidhogg', 'indra', 'midas')]
    for d in (main, guest):
        fit(d, 'cannon', cannons)
        fit(d, 'drive', ['equipment_weapon_drive_igd-l01', 'equipment_weapon_drive_igd-l02'])
    main['ammunition'][GSP[1]] = 1
    fit(guest, 'extra', ['equipment_extra_cpu_rg-sl', 'equipment_extra_cpu_ags-x'])
    guest['cpu_on'] = {'equipment_extra_cpu_rg-sl': True, 'equipment_extra_cpu_ags-x': True}


AUTO = None


def keep(self, name, f):
    seen = self.__dict__.setdefault('seen', set())
    foes = self.__dict__.setdefault('foes', {})
    if name == 'ShipCreateCommand':
        foes[f['userId']] = (f['x'], f['y'])
    elif name == 'MoveCommand':
        if f['userId'] in foes:
            foes[f['userId']] = (f['x'], f['y'])
    elif name in ('ShipDestroyedCommand', 'ShipRemoveCommand'):         # destroyed or out of sight
        foes.pop(f.get('destroyedUserId', f.get('userId')), None)
    elif name == 'MenuItemStatusCommand' or name.startswith('MenuItemTimer'):
        if re.search(r'slug|spool|cannon|drive', json.dumps(f)):
            seen.add('%s %s' % (name, {k: f[k] for k in ('menuItemId', 'selected', 'available', 'activatable', 'blocked', 'counterValue') if k in f and (k != 'counterValue' or self is not AUTO)}))
    else:
        aim = getattr(self, 'aim', None)
        who = lambda i: 'aim' if i == aim else 'other' if i in foes else 'me'
        if name in ('AttackHitCommand', 'AttackMissedCommand'):
            t = f['attackType']['attackTypeValue']
            if t in (21, 22):
                i = f.get('victimId', f.get('targetUserId'))
                if self is AUTO:                                   # the hits of a second go as one, with the last one's type
                    seen.add('hit')
                else:
                    seen.add('%s %d cannon %s strike %s on %s' % (name, t, f.get('cannonType'), f.get('strike'), 'aim' if i == aim and t == 21 else 'one'))
        elif name == 'CannonAttackCommand':
            seen.add('%s %s %s on %s' % (name, f['cannonType'], f['hit'], who(f['attackedId'])))
        elif name == 'PlayVisualEffectCommand':
            if f['visualEffect'] in (8, 9):                        # only with another alien beside the target
                self.__dict__.setdefault('jumped', set()).add((f['visualEffect'], who(f['activatorId'])))
            else:
                seen.add('%s %s from %s' % (name, f['visualEffect'], who(f['activatorId'])))
        elif name == 'VisualModifierCommand' and not f['activated']:
            self.__dict__.setdefault('ended', set()).add(f['modifier'])
        elif name == 'VisualModifierCommand' and f['userId'] == aim:
            seen.add('%s %s %s %s' % (name, f['modifier'], f['count'], f['activated']))
    return True


def script(p, uids):
    global AUTO
    AUTO = p.clients['guest']
    for c in p.clients.values():
        c.at, c.seen, c.jumped, c.ended = (10000, 6000), set(), set(), set()

    def beside(c, near=1):
        """Flies to an alien, one with neighbours if there is any, and selects it."""
        def crowd(i):
            x, y = c.foes[i]
            return -min(near, sum(1 for a, b in c.foes.values() if math.hypot(a - x, b - y) < 180) - 1), math.hypot(x - c.at[0], y - c.at[1])
        for _ in range(12):
            for x, y in ((6000, 4000), (6000, 9000), (14000, 9000), (14000, 4000)):
                if c.foes:
                    break
                fly(c, x, y)
            i = min(c.foes, key=crowd)
            fly(c, *c.foes[i])
            if i in c.foes and math.hypot(c.foes[i][0] - c.at[0], c.foes[i][1] - c.at[1]) < 350:
                break
        c.aim = i
        c.send('ShipSelectRequest', targetId=i)
        p.settle(0.5)

    def fly(c, x, y):
        sec = math.hypot(x - c.at[0], y - c.at[1]) / 250
        c.send('MoveRequest', targetX=int(x), targetY=int(y), positionX=int(c.at[0]), positionY=int(c.at[1]))
        c.at = (x, y)
        p.settle(sec + 0.2)

    def click(who, item, note, sec=1.0, act=1):
        c = p.clients[who]
        c.seen.clear()
        c.send('MenuActionRequest', menuItemId=item, actionType=act, barId=0)
        p.settle(sec)
        p.steps.append(('%s: %s' % (who, note), sorted(c.seen)))

    for who, c in p.clients.items():
        beside(c)
    click('main', SLUGS[1], 'a slug chosen only', act=0)
    last = None
    for s in (SLUGS[0], SLUGS[1], SLUGS[1], SLUGS[2], SLUGS[3]):
        if s != last:                                              # the second corrosive shot at the same alien
            beside(p.clients['main'])
        last = s
        click('main', s, s, 0.8)
        click('main', s, s + ' again at once', 0.8)
        p.settle(2)
    c = p.clients['main']
    for s, look in ((SLUGS[0], 8), (SLUGS[2], 9)):
        for _ in range(8):
            if (look, 'aim') in c.jumped:
                break
            beside(c)
            c.send('MenuActionRequest', menuItemId=s, actionType=1, barId=0)
            p.settle(2.2)
    p.steps.append(('main: from one alien to the others', sorted(map(str, c.jumped))))
    beside(c)
    click('main', GSP[1], 'not enough GSP')
    click('main', GSP[0], 'the drive', 2)
    click('main', GSP[0], 'the drive again at once', 4)
    click('extra', SLUGS[0], 'no cannon')
    click('extra', GSP[0], 'no drive')
    guest = p.clients['guest']
    beside(guest)
    guest.seen.clear()
    guest.send('AttackLaserRequest', targetId=guest.aim)
    p.settle(4)
    p.steps.append(('main: the effects that ended', sorted(c.ended)))
    p.steps.append(('guest: the CPUs fire with the lasers', sorted(guest.seen)))


def side(kind, *a):
    steps = A.run_side(sure, kind, *a, file='particle.json')
    return steps[:-1] + [(steps[-1][0], sorted(set(steps[-1][1])))]          # how many tries before another alien is near


C.side = side
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
