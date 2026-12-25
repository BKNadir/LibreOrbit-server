"""Compares Plutus' Experiments (plutus_experiments.py) on both servers with the three pilots of clan_diff: main (X-1) shoots the tower,
then its alien, and takes the box with the progress reward; the guest arrives in X-5 during the cooldown; the extra save sees the
tower of 4-4 escape. The delays are shortened in a copy of the data (about 90 s).

Usage (Linux): python3 -I experiment_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import copy, importlib.util, json, math, os, re, sys, tempfile, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('gates', os.path.join(HERE, 'compare.py'))
G = importlib.util.module_from_spec(spec)
spec.loader.exec_module(G)
C = G.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'plutus'
C.SHOWN = re.compile(r'^MessageCommand|^ShipCreate|^ShipDestroyed|^ShipRemove|^ShipDeselection|^AttackHit|Box|^AttributeOre|^ShipInitialization')
C.TEXT = re.compile(r'^0\|LM\|ST\|LOT\|')
C.LOGGED = r'panic|Traceback|error|Experiments'
G.SET.update(npc_hp=1)
WAITS = {'fire_sec': 14, 'wave_sec': 14, 'hint_sec': 2}


def shorten(d):
    """The event's data with short delays, weak aliens and boxes that depend on nothing drawn."""
    x = d['experiment']
    x.update(WAITS)
    low = x['risks']['low']
    for i, a in enumerate(low['alien_spawns']):
        a.update(hp=400, shield=400, damage=100, threshold=i if i < 2 else 10 ** 12)
    for i, b in enumerate(low['boxes']):
        b.update(from_=[1, 800][i] if i < 2 else 10 ** 12)
    low['boxes'][1]['pp'] = 1200


def linked(root, folder, file='event_gates.json', change=shorten):
    """A copy of a checkout made of links, with its own copy of one data file."""
    top = tempfile.mkdtemp(prefix='lo_exp_')
    def links(src, dst, but):
        os.makedirs(dst, exist_ok=True)
        for n in os.listdir(src):
            if n != but:
                os.symlink(os.path.join(src, n), os.path.join(dst, n))
    parts, src, dst = folder.split('/'), root, top
    for n in parts:
        links(src, dst, n)
        src, dst = os.path.join(src, n), os.path.join(dst, n)
    links(src, dst, file)
    d = json.load(open(os.path.join(src, file), encoding='utf8'))
    change(d)
    json.dump(d, open(os.path.join(dst, file), 'w', encoding='utf8'))
    return top


def setup(main, extra, guest):
    now = time.time()
    for d in (main, extra, guest):
        d.pop('plutus_experiment', None)
    main['position'].update(mapId=1, x=12000, y=6000)
    guest['position'].update(mapId=21, x=9000, y=6000)
    guest['plutus_experiment'] = {'last': {'medium': now - 90}, 'pp': 0, 'claimed': []}
    extra['position'].update(mapId=16, x=9000, y=9000)


def keep(self, name, f):
    foes = self.__dict__.setdefault('foes', {})
    boxes = self.__dict__.setdefault('boxes', {})
    if name == 'ShipCreateCommand':
        ours = f.get('npc') and ('Plutus' in f['userName'] or 'Aberration' in f['userName'])
        if not ours or f['userId'] in foes:
            return True
        foes[f['userId']] = (f['x'], f['y'])
        return False
    if name in ('ShipRemoveCommand', 'ShipDestroyedCommand'):
        k = 'userId' if 'userId' in f else 'destroyedUserId'
        known = foes.pop(f[k], None)
        f[k] = 0
        return known is None
    if 'Box' in name:
        if name == 'AddBoxCommand' and 'BEACON' in str(f):
            boxes[f['hash']] = (f['x'], f['y'])
            f.update(hash='', x=0, y=0)
            return False
        return True
    if name == 'AttackHitCommand':
        if f['victimId'] not in foes:
            return True
        self.hits = getattr(self, 'hits', 0) + 1
        self.tower_whole = getattr(self, 'tower_whole', True) and (f['victimHitpoints'] == 2000000000 or f['victimHitpoints'] <= 400)
        return True
    return name in ('ShipInitializationCommand', 'ShipDeselectionCommand')


def script(p, uids):
    main, guest, extra = (p.clients[w] for w in ('main', 'guest', 'extra'))
    for who, c in p.clients.items():
        c.who = who
    at = [12000, 6000]

    def fly(x, y):
        main.send('MoveRequest', targetX=int(x), targetY=int(y), positionX=int(at[0]), positionY=int(at[1]))
        p.settle(0.5 + math.hypot(x - at[0], y - at[1]) / 200.0)
        at[:] = [x, y]

    G.note(p, 'the cooldown of X-5', 'guest')
    for _ in range(20):
        if main.foes:
            break
        p.settle(0.3)
    tower, (x, y) = next(iter(main.foes.items()))
    fly(x + 100, y)

    def shoot(t):
        main.send('ShipSelectRequest', targetId=t)
        main.send('AttackLaserRequest', targetId=t)

    shoot(tower)
    end = time.time() + 25
    while time.time() < end and (tower in main.foes or not main.foes):
        p.settle(0.3)
    p.steps.append(('the tower lost nothing', [main.hits > 2, main.tower_whole]))
    G.note(p, 'the tower, then its alien', 'main')
    p.steps[-1][1].sort(key=str)               # the message and the ship come in either order
    alien = next(iter(main.foes))
    shoot(alien)
    end = time.time() + 90         # an Aider Streuner nearby may repair it
    while time.time() < end and not main.boxes:
        p.settle(0.3)
    p.settle(1)
    G.note(p, 'the alien destroyed', 'main')
    h, (x, y) = next(iter(main.boxes.items()))
    fly(x, y)
    main.send('CollectBoxRequest', itemHash=h, boxPosX=x, boxPosY=y, shipPosX=int(at[0]), shipPosY=int(at[1]))
    p.settle(3)
    G.note(p, 'the box and the progress reward', 'main')
    G.note(p, 'the tower of 4-4 escapes', 'extra')
    p.steps[-1][1].sort(key=str)


SIDE = C.side


def side(kind, *a):
    F, tops = C.F, []
    if kind == 'python':
        tops.append(linked(F.OO, 'server/data'))
        F.SERVER = os.path.join(tops[0], 'server')
    else:
        tops.append(linked(F.LO_ROOT, 'data'))
        F.LO_ROOT = tops[0]
    try:
        steps = SIDE(kind, *a)
    finally:
        for t in tops:
            C.F.shutil.rmtree(t)               # the links, not what they lead to
    name, lines = steps[-1]
    healed = lambda m: '(all of it)' if int(m.group(1)) >= 800 else m.group(0)      # more when an alien nearby repaired it
    lines = [re.sub(r'\((\d+) damage\)', healed, l) for l in lines]
    lines = [re.sub(r'\(-?\d+, -?\d+\)', '(x, y)', re.sub(r'took \d+ damage', 'took N damage', l)) for l in lines]
    return steps[:-1] + [(name, sorted(lines))]


C.side = side
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
