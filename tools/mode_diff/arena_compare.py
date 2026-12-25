"""Compares Voyagers' Ascent and Trinity Trials (arena.py) on both servers with the three pilots of clan_diff: main enters Voyagers through its
portal and plays it to the stars and the way home, the guest is destroyed in it, the extra save enters the Trinity Trial of the day, skips
the OS module's upgrade and is stopped by a closed difficulty. The waves are shortened in a copy of the data (about 90 s).

Usage (Linux): python3 -I arena_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, json, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('experiment', os.path.join(HERE, '..', 'gate_diff', 'experiment_compare.py'))
E = importlib.util.module_from_spec(spec)
spec.loader.exec_module(E)
G, C = E.G, E.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'none'
C.SHOWN = re.compile(r'^MessageCommand|^Voyagers|^Trinity|^KillScreen|^Jump[Gg]ate|^JumpInit|^JumpTo|^ShipInitialization|^ShipCreate|^ShipDestroyed|^AttackHit')
C.TEXT = re.compile(r'^0\|LM\|ST\|')
C.LOGGED = r'panic|Traceback|error|Voyagers|Trinity|jump started|repair|respawn|windowed'
G.SET.update(npc_hp=1, wave_aliens=1, npc_damage=1)
TODAY = time.localtime().tm_wday


def shorten(d):
    """One small wave of each kind, aliens that fall at once; the last difficulty's aliens strike hard."""
    v, t = d['voyagers'], d['trinity']
    for i, z in enumerate(v['difficulties']):
        w = 'pm_whisper_%d' % (i + 1)
        z['waves'] = [{'name': '1', 'groups': [[[w, 1]], [[w, 1]]]}, {'name': '2', 'groups': [[[w, 1]]]}]
        for r in z['rewards'].values():
            for row in r:
                if isinstance(row[1], list):
                    row[1] = row[1][0]
    for z in t['difficulties']:
        for a, waves in z['arenas'].items():
            tip = waves[0]['groups'][0][0][0]
            z['arenas'][a] = [{'name': str(i + 1), 'groups': [[[tip, 1]]]} for i in range(2)]
        z['milestones'] = {'1': {'qp': 3, 'xy': 2, 'points': 120}, '2': {'qp': 5, 'xy': 4, 'points': 0}}
        z['drop'] = [[1, 0.0]]
    for k in d['kinds'].values():
        k.update(hp=100, shield=0, damage=10)
        k.pop('behavior', None)
    d['kinds']['pm_whisper_2'].update(hp=10 ** 8, damage=10 ** 6)


def setup(main, extra, guest):
    now = time.time()
    for d in (main, extra, guest):
        d['other_items'] = {}
        d['passes'] = {}
    main['pve'] = {}
    main['position'].update(mapId=1, x=9100, y=3000)               # Voyagers' portal in 1-1
    guest['pve'] = {'voyagers': {'on': 2}}
    guest['position'].update(mapId=5, x=9100, y=3000)
    guest['other_items'] = {'resource_collectable_voyagers-oath-token': 1}
    guest['ship'].update(hitPoints=3000, shield=0)
    extra['pve'] = {'trinity_os': {'level': 5, 'target': 6, 'end_time': now + 5400}}
    extra['other_items'] = {'resource_collectable_xyralith': 9, 'resource_trinity-vip-badge': 1}
    extra['position'].update(mapId=1, x=10500, y=3000)


def keep(self, name, f):
    if name == 'MessageCommand':                                   # the time the visit took
        t = f['messageModule']['message']
        t['baseKey'] = re.sub(r'completed in \d+:\d\d', 'completed in N', t['baseKey'])
    if name == 'AttackHitCommand':
        return True
    if name == 'TrinityTrialsDropLevelCommand' and f['buildSeconds']:
        f['buildSeconds'] = f['buildSeconds'] // 100
    if 'remainSeconds' in f:
        f['remainSeconds'] = f['remainSeconds'] // 1000
    if name == 'ShipCreateCommand' and f.get('npc'):
        self.__dict__.setdefault('foes', {})[f['userId']] = f['userName']
        return 'Whisper' not in f['userName'] and 'Stalker' not in f['userName']
    if name == 'ShipDestroyedCommand':
        self.__dict__.setdefault('foes', {}).pop(f['destroyedUserId'], None)
        return True
    if name.lower() == 'jumpgatecreatecommand':
        self.__dict__.setdefault('portals', {})[f['gateId']] = (f['x'], f['y'])
    return G.keep(self, name, f) if name in ('ShipInitializationCommand',) else False


def script(p, uids):
    main, guest, extra = (p.clients[w] for w in ('main', 'guest', 'extra'))
    for who, c in p.clients.items():
        c.who = who
        c.got.clear()
        c.foes = {}
    p.do('main', 'JumpRequest', "Voyagers' window")
    p.do('guest', 'JumpRequest', "Voyagers' window")
    p.do('extra', 'JumpRequest', "Trinity's window")
    p.do('main', 'VoyagersGateEnterRequest', 'a closed difficulty', instanceLevel=2, isFree=True)
    p.do('main', 'VoyagersGateEnterRequest', 'without a token', instanceLevel=1, isFree=False)
    p.do('extra', 'TrinityTrialsUIRequest', 'the OS module', optionalType=2)
    p.do('extra', 'TrinityTrialsDropLevelOptionalRequest', 'the upgrade skipped')
    p.do('extra', 'JumpRequest', "Trinity's window again")
    p.do('extra', 'TrinityTrialsGateEnterRequest', 'a closed difficulty', attributeType=1 if TODAY in (0, 2, 4, 6) else 2, difficulty=3)

    def enter(who, name, note, **f):
        c = p.clients[who]
        c.got.clear()
        c.foes.clear()
        c.send(name, **f)
        G.until(p, who, 'ShipInitializationCommand', 8)
        c.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
        p.settle(0.5)
        G.note(p, note, who)

    enter('guest', 'VoyagersGateEnterRequest', 'into Normal with a token', instanceLevel=2, isFree=False)
    enter('main', 'VoyagersGateEnterRequest', 'into Easy', instanceLevel=1, isFree=True)
    enter('extra', 'TrinityTrialsGateEnterRequest', 'into the Trial', attributeType=1 if TODAY in (0, 2, 4, 6) else 2, difficulty=2)

    def shoot():
        for c in (main, extra):
            if c.foes:
                t = sorted(c.foes)[0]
                if getattr(c, 'aim', None) != t:
                    c.aim = t
                    c.send('ShipSelectRequest', targetId=t)
                    c.send('AttackLaserRequest', targetId=t)

    G.until(p, 'main', 'VoyagersPassCommand', 60, shoot)
    G.until(p, 'extra', 'TrinityTrialsPassCommand', 60, shoot)
    G.until(p, 'guest', 'KillScreenPostCommand', 30)
    G.note(p, 'the stars', 'main')
    G.note(p, 'the Trial is over', 'extra')
    G.note(p, 'destroyed: the visit is over', 'guest')
    guest.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 1})
    G.until(p, 'guest', 'ShipInitializationCommand', 8)
    G.note(p, 'repaired at home', 'guest')
    p.do('main', 'VoyagersClaimPassRewardRequest', 'all of the pass', rewardLevel=0, isVip=False)
    p.do('extra', 'TrinityTrialsClaimPassRewardRequest', 'all of the pass', rewardLevel=0, isVip=False)


def run_side(change, kind, *a, file='pve_modes.json'):
    """One server's side with its own changed copy of the modes' data."""
    F = C.F
    top = E.linked(F.OO if kind == 'python' else F.LO_ROOT, 'server/data' if kind == 'python' else 'data', file, change)
    if kind == 'python':
        F.SERVER = os.path.join(top, 'server')
    else:
        F.LO_ROOT = top
    try:
        steps = E.SIDE(kind, *a)
    finally:
        F.shutil.rmtree(top)               # the links, not what they lead to
    name, lines = steps[-1]
    return steps[:-1] + [(name, sorted(re.sub(r'\d+ s,', 'N s,', l) for l in lines if not l.startswith('settings: ')))]


C.side = lambda kind, *a: run_side(shorten, kind, *a)
C.SLOW = ('TrinityTrialsDropLevelOptionalRequest',)
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
