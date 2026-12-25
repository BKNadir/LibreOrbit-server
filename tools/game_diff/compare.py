"""Compares LibreOrbit's game server with OpenOrbit's game.py: the same scripted client (lo-probe) plays the same steps on
each, with a fresh copy of the same save; the messages received and gs.log are compared (times and ports masked).

Usage (Python 3, standard library only):
  python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [steps]
Steps: lo-probe's (default "version,keepalive,version"). LibreOrbit is not expected to match beyond what is ported.
"""
import collections, difflib, json, os, re, shutil, socket, subprocess, sys, tempfile, time

OO, EXE, PROBE, LO_ROOT = (os.path.abspath(a) for a in sys.argv[1:5])
STEPS = sys.argv[5] if len(sys.argv) > 5 else 'version,keepalive,version'
# `--only=Name[,Name]`: print a sample of these messages' differences instead of the first ones overall
ONLY = {n for a in sys.argv[6:] if a.startswith('--only=') for n in a[7:].split(',') if n}
# `--keep`: leave the two temp folders in place (save, logs, probe.jsonl) and print their paths
KEEP = '--keep' in sys.argv[6:]
# `--ores=N`: give LibreOrbit's test profile N of the first six ore types (OpenOrbit migrates the ores at load,
# so the two sides would start from different cargos; kept for the Rust side only)
ORES = next((int(a.split('=', 1)[1]) for a in sys.argv[6:] if a.startswith('--ores=')), None)
# `--money=N`: give the test profile N credits and N uridium (so purchases can be compared)
MONEY = next((int(a.split('=', 1)[1]) for a in sys.argv[6:] if a.startswith('--money=')), None)
# `--loot=<lootId>:<n>` (repeatable): stored resources in the test profile (so upgrades and rewards can be compared)
LOOT = [(l, int(n)) for a in sys.argv[6:] if a.startswith('--loot=') for l, n in [a.split('=', 1)[1].rsplit(':', 1)]]
# `--bank=N`: accumulated uridium in the test profile (so the Uridium Bank claim can be compared)
HULL = next((int(a.split('=', 1)[1]) for a in sys.argv[6:] if a.startswith('--hull=')), None)      # `--hull=N`: a damaged ship, N HP and N shield
# `--fit=slot:loot` (repeatable): fitted on the ship (extra, rocket, laser …); `--ammo=loot:n`: ammunition in the save
FIT = [a.split('=', 1)[1].split(':', 1) for a in sys.argv[6:] if a.startswith('--fit=')]
AMMO = [a.split('=', 1)[1].rsplit(':', 1) for a in sys.argv[6:] if a.startswith('--ammo=')]
BANK = next((int(a.split('=', 1)[1]) for a in sys.argv[6:] if a.startswith('--bank=')), None)
# `--item=<lootId>` (repeatable): an item put in the test profile with the next id (`@item0`, `@item1` ... in the steps)
ITEMS = [a.split('=', 1)[1] for a in sys.argv[6:] if a.startswith('--item=')]
# `--item-level=N`: the upgrade level of the `--item`s (a drive/lens gets its sub-attributes at 5/10/15/20)
ITEM_LEVEL = next((int(a.split('=', 1)[1]) for a in sys.argv[6:] if a.startswith('--item-level=')), None)
# `--particle-fixed`: a fixed particle record on the `--item`s (a cannon's/breaker's attributes and allowance), so
# the windows that only read them are byte-identical (the fork otherwise rolls them with the unseeded global `random`)
PARTICLE_FIXED = '--particle-fixed' in sys.argv[6:]
# `--unstable`: give the `--item`s a fixed unstable record (the module's attributes and a previous roll), so that the
# Restabilize paths that do not draw new attributes can be compared byte for byte
UNSTABLE = '--unstable' in sys.argv[6:]
# `--armory=N`: lock this period's first Mega Draw ship with N draws, so that the cumulative rewards can be claimed
ARMORY = next((int(a.split('=', 1)[1]) for a in sys.argv[6:] if a.startswith('--armory=')), None)
# `--energy=N`: gate energy in the test profile (so that builder spins can be tried)
ENERGY = next((int(a.split('=', 1)[1]) for a in sys.argv[6:] if a.startswith('--energy=')), None)
# `--gate-built=alpha`: fill a gate's parts so that it can be prepared (`GalaxyGateBuilderSetupGateRequest`)
GATE_BUILT = next((a.split('=', 1)[1] for a in sys.argv[6:] if a.startswith('--gate-built=')), None)
# `--gate-done`: mark the `--gate-built` gate as completed once (Dispatch sends only such gates)
GATE_DONE = '--gate-done' in sys.argv[6:]
# `--ajp`: an AJP-01 fitted in the active config (the advanced jump CPU, `JCPU|GET`)
AJP = '--ajp' in sys.argv[6:]
# `--skylab-last=N`: the Skylab state started N seconds ago (the test profile has none), so that the offline production
# fills the storage to its capacity: a deterministic amount (the fresh profile's first units follow the clock)
SKYLAB_LAST = next((float(a.split('=', 1)[1]) for a in sys.argv[6:] if a.startswith('--skylab-last=')), None)
# `--skylab-storage=<ore>:<count>` (repeatable): the Skylab's stored ores (with `--skylab-last`)
SKYLAB_STORAGE = [(a.split('=', 1)[1].rsplit(':', 1)[0], int(a.split('=', 1)[1].rsplit(':', 1)[1]))
                  for a in sys.argv[6:] if a.startswith('--skylab-storage=')]
# `--skylab-off`: the collectors, refineries and Xeno module off, so the stored ores are stable across the two runs
SKYLAB_OFF = '--skylab-off' in sys.argv[6:]
# `--skylab-upgrade=<module>:<seconds>`: a running upgrade ending in N seconds (the one-second tick notifies it)
SKYLAB_UPGRADE = next((a.split('=', 1)[1] for a in sys.argv[6:] if a.startswith('--skylab-upgrade=')), None)
# `--passes-old=<mode>`: a mode pass of a past month at 100,000 points, nothing claimed (the carry is paid at the next window)
PASSES_OLD = next((a.split('=', 1)[1] for a in sys.argv[6:] if a.startswith('--passes-old=')), None)
# `--chromin-old=N`: N Chromin from an ended event (the one-second tick converts it to honor)
CHROMIN_OLD = next((int(a.split('=', 1)[1]) for a in sys.argv[6:] if a.startswith('--chromin-old=')), None)
# `--map=N`: start the test profile on this map (its center), e.g. 16 for 4-4 and Spaceball
MAP = next((int(a.split('=', 1)[1]) for a in sys.argv[6:] if a.startswith('--map=')), None)
# `--ship=<loot id>`: the active ship is this one
SHIP = next((a.split('=', 1)[1] for a in sys.argv[6:] if a.startswith('--ship=')), None)
# `--at=x,y`: where the ship is on the `--map` (the middle by default)
AT = next((tuple(int(n) for n in a.split('=', 1)[1].split(',')) for a in sys.argv[6:] if a.startswith('--at=')), None)
# `--event=<spec>`: pass `--event <spec>` to both servers (`none`: no event runs, a deterministic login; the calendar
# itself is compared by `tools/calendar_diff`)
EVENT = next((a.split('=', 1)[1] for a in sys.argv[6:] if a.startswith('--event=')), None)
# `--qfc-fixed`: a fixed record on the `--item` QFCs (the active ship, one 'damage' attribute), so the forge
# and recycle windows can be compared (the fork rolls a record with the global `random` otherwise)
QFC_FIXED = '--qfc-fixed' in sys.argv[6:]
SERVER = os.path.join(OO, 'server')
STARTUP = ('settings:', 'world:', 'chat listening', 'gs listening', '   payment buttons:')


def make_save(tmp):
    save = os.path.join(tmp, 'save')
    slot = os.path.join(save, 'slots', 'main')
    os.makedirs(slot)
    subprocess.run([sys.executable, '-I', os.path.join(SERVER, 'panel', 'profile_tool.py'), 'new', os.path.join(slot, 'profile.json'),
                    'Tester', '1'], check=True, capture_output=True)
    with open(os.path.join(save, 'panel.json'), 'w') as fh:
        json.dump({'active_save': 'main'}, fh)
    return save


def wait_port(port, proc, timeout=30):
    end = time.time() + timeout
    while time.time() < end:
        if proc.poll() is not None:
            raise SystemExit('server exited: %s' % proc.returncode)
        try:
            socket.create_connection(('127.0.0.1', port), 0.2).close()
            return
        except OSError:
            time.sleep(0.1)
    raise SystemExit('port %d did not open' % port)


def port_free(port, timeout=10):
    """A server left running by an earlier run would answer the probe in place of the fresh one."""
    end = time.time() + timeout
    while time.time() < end:
        try:
            socket.create_connection(('127.0.0.1', port), 0.2).close()
            time.sleep(0.1)
        except OSError:
            return
    raise SystemExit('port %d is still in use: stop the server left on it and run again' % port)


def wait_listening(log_path, proc, timeout=30):
    """Waits for the server's own 'gs listening' line instead of a probe connection: OpenOrbit 3.14 resets the
    next connection when a bare one is opened and closed during startup (a race that the real client never hits)."""
    end = time.time() + timeout
    while time.time() < end:
        if proc.poll() is not None:
            raise SystemExit('server exited: %s' % proc.returncode)
        try:
            with open(log_path, encoding='utf8') as fh:
                if 'gs listening' in fh.read():
                    return
        except OSError:
            pass
        time.sleep(0.05)
    raise SystemExit("server did not report 'gs listening'")


def run(kind, base):
    port_free(8081)
    tmp = tempfile.mkdtemp(prefix='lo_game_%s_' % kind)
    save = os.path.join(tmp, 'save')
    shutil.copytree(base, save)
    logs = os.path.join(tmp, 'logs')
    os.makedirs(logs)
    profile = os.path.join(save, 'slots', 'main', 'profile.json')
    env = dict(os.environ, OO_SAVE_DIR=save, LO_ROOT=LO_ROOT)
    env.pop('OO_WORLD', None)
    if kind == 'python':
        cmd = [sys.executable, '-I', os.path.join(SERVER, 'game.py'), logs, '--profile=%s' % profile]
    else:
        cmd = [EXE, 'game', logs, '--profile=%s' % profile]
    if EVENT:
        cmd += ['--event', EVENT]
    p = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    out = os.path.join(tmp, 'probe.jsonl')
    try:
        wait_listening(os.path.join(logs, 'gs.log'), p)
        subprocess.run([PROBE, '127.0.0.1:8081', out, '--steps=' + STEPS, '--spec=' + os.path.join(LO_ROOT, 'data', 'protocol_read.json')],
                       check=True, timeout=300)
        time.sleep(1.5)  # let the server write its last log lines (disconnect) before reading them
    finally:
        p.terminate()
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            p.kill()
    msgs = [json.loads(l) for l in open(out, encoding='utf8')]
    # The Infiltration team's map is drawn at random (`infiltration.py`'s `random.choice`; LibreOrbit's seeded
    # `Rng`): like the ore clusters' positions it is a random value, so the map name is compared by shape only.
    for m in msgs:
        f = m.get('fields')
        if isinstance(f, dict) and isinstance(f.get('message'), str):
            f['message'] = re.sub(
                r"(msg_infiltration_spawned_map_single\|%MAP%\|)\S+", r"\1<map>", f['message'])
    lines = []
    for l in open(os.path.join(logs, 'gs.log'), encoding='utf8').read().splitlines():
        l = l[9:] if re.match(r'\d\d:\d\d:\d\d ', l) else l
        if l.startswith(STARTUP):
            continue
        l = re.sub(r"\('127\.0\.0\.1', \d+\)", "('127.0.0.1', <port>)", l)
        # The ore clusters' positions are drawn at random on each start: they are a random value, like the
        # clock counters below (compared by the shapes, not by the coordinates).
        l = re.sub(r"ore clusters: .*", "ore clusters: <positions>", l)
        l = re.sub(r"(Infiltration: commando team )\S+( \()", r"\1<map>\2", l)
        lines.append(l)
    shutil.rmtree(tmp, ignore_errors=True) if not KEEP else print('kept: %s' % tmp, flush=True)
    return msgs, lines


def both(base):
    """The two servers at the same time, each in a private network (they listen on the same port); one after the other without `unshare`."""
    try:
        subprocess.run(['unshare', '-rn', 'true'], check=True, stderr=subprocess.DEVNULL)
    except (OSError, subprocess.CalledProcessError):
        return run('python', base), run('rust', base)
    out = {k: os.path.join(tempfile.mkdtemp(prefix='lo_game_out_'), 'out.json') for k in ('python', 'rust')}
    sides = [subprocess.Popen(['unshare', '-rn', 'sh', '-c', 'ip link set lo up; exec "$@"', 'sh', sys.executable, '-I', os.path.abspath(__file__)]
                              + sys.argv[1:], env=dict(os.environ, LO_DIFF_SIDE=json.dumps([k, base, out[k], STEPS]))) for k in out]
    if any([p.wait() for p in sides]):
        raise SystemExit('one side failed')
    answers = [json.load(open(p, encoding='utf8')) for p in out.values()]
    for p in out.values():
        shutil.rmtree(os.path.dirname(p), ignore_errors=True)
    return answers


# Counters that follow the clock: the two servers run a few seconds apart, so these may differ by that much (unit: tolerance).
CLOCK = {'timeLeft': 120000, 'leftTime': 120, 'timestamp': 120000, 'nextMonthSeconds': 120, 'timeToEndEvent': 120,
         'weekSubSec': 120, 'hourSubSec': 120, 'daySubSec': 120, 'eventRemainSeconds': 120, 'remainingTimeMillis': 120000, 'countdown': 120, 'remainSeconds': 120,
         'buildSeconds': 120, 'timeToPassEnd': 120, 'timeToEventEnd': 120, 'currentServerTimestamp': 120000}


def clock_only(x, y, key=None):
    """True if x and y differ only in the clock counters above, within their tolerance."""
    if isinstance(x, dict) and isinstance(y, dict):
        return x.keys() == y.keys() and all(clock_only(x[k], y[k], k) for k in x)
    if isinstance(x, list) and isinstance(y, list):
        return len(x) == len(y) and all(clock_only(a, b, key) for a, b in zip(x, y))
    if x == y and type(x) is type(y):
        return True
    if key == 'lastUpdate' and isinstance(x, str) and isinstance(y, str):
        try:
            a = time.mktime(time.strptime(x, '%Y-%m-%d %H:%M:%S'))
            b = time.mktime(time.strptime(y, '%Y-%m-%d %H:%M:%S'))
            return abs(a - b) <= 120
        except ValueError:
            return False
    return (key in CLOCK and type(x) is int and type(y) is int and abs(x - y) <= CLOCK[key])


def main():
    if os.environ.get('LO_DIFF_SIDE'):
        global STEPS
        kind, base, out, STEPS = json.loads(os.environ['LO_DIFF_SIDE'])
        answer = run(kind, base)
        with open(out, 'w', encoding='utf8') as fh:
            json.dump(answer, fh)
        return
    base = make_save(tempfile.mkdtemp(prefix='lo_game_base_'))
    # `@ship` in the steps: the save's first ship id (they are drawn when the profile is made)
    profile_path = os.path.join(base, 'slots', 'main', 'profile.json')
    profile = json.load(open(profile_path, encoding='utf8'))
    if '@ship' in STEPS:
        STEPS = STEPS.replace('@ship', next(iter(profile['ships'])))
    if ORES is not None:
        profile['ores'] = [{'oreType': {'typeValue': t}, 'count': ORES} for t in (0, 1, 2, 3, 4, 5, 8)]
    if MONEY is not None:
        profile['pilot']['credits'] = profile['pilot']['uridium'] = MONEY
    for loot, n in LOOT:
        profile.setdefault('other_items', {})[loot] = n
    if HULL is not None:
        profile['ship']['hitPoints'] = profile['ship']['shield'] = HULL
    if SHIP is not None:
        profile['ships'][str(profile['active_ship'])]['lootId'] = SHIP
        profile['ship']['lootId'] = SHIP
    for slot, loot in FIT:
        next_id = profile['next_id']
        profile['items'][str(next_id)] = loot
        ship = profile['ships'][str(profile['active_ship'])]
        ship['configs'][str(ship.get('active_config') or '1')].setdefault(slot, []).append(next_id)
        profile['next_id'] = next_id + 1
    for loot, n in AMMO:
        if loot.startswith('tech_'):
            profile.setdefault('technology', {})[loot] = int(n)
            continue
        profile.setdefault('ammunition', {})[loot] = int(n)
        if loot.startswith('ammunition_rocketlauncher_'):
            profile['selected']['launcher'] = loot
    if BANK is not None:
        profile['bank'] = BANK
    if AJP:
        next_id = int(profile.get('next_id') or 1)
        profile['items'][str(next_id)] = 'equipment_extra_cpu_ajp-01'
        sid = str(profile['active_ship'])
        cid = str(profile['ships'][sid].get('active_config') or '1')
        profile['ships'][sid]['configs'][cid].setdefault('extra', []).append(next_id)
        profile['next_id'] = next_id + 1
    if GATE_BUILT is not None:
        gates_data = json.load(open(os.path.join(LO_ROOT, 'data', 'gates.json'), encoding='utf8'))['gates']
        g = gates_data[GATE_BUILT]
        profile['gates'] = {'energy': 0, 'multiplier': 0, 'spin': 1, 'log_disk': 0, 'voucher': 0,
                            'gates': {GATE_BUILT: {'parts': list(range(1, int(g['part']) + 1)), 'ready': False,
                                                   'wave': 0, 'hp': g['hp'], 'lives_bought': 0, 'done': 1 if GATE_DONE else 0}}}
    if ENERGY is not None:
        profile['gates'] = {'energy': ENERGY, 'multiplier': 0, 'spin': 1, 'log_disk': 0,
                            'voucher': 0, 'gates': {}}
    if ARMORY is not None:
        # this period's first Mega Draw ship (the rotation formula of armory.py) with ARMORY draws
        arm = json.load(open(os.path.join(LO_ROOT, 'data', 'new_systems.json'), encoding='utf8'))['armory']
        period = arm['period_days'] * 86400
        n = int((time.time() - 1767225600) // period)
        ship = arm['ships'][(n * 3) % len(arm['ships'])]
        profile['armory'] = {'lock': {'ship': ship, 'top': 'helios' if n % 2 == 0 else 'nidhogg',
                                      'spin': ARMORY, 'claimed': []}, 'lucky': 0, 'mega': ARMORY}
    if ITEMS:
        next_id = int(profile.get('next_id') or 1)
        for n, loot in enumerate(ITEMS):
            profile['items'][str(next_id + n)] = loot
            STEPS = STEPS.replace('@item%d' % n, str(next_id + n))
        if UNSTABLE:
            ship = next(iter(profile['ships'].values()))['lootId']
            unstable = profile.setdefault('unstable', {})
            for n in range(len(ITEMS)):
                unstable[str(next_id + n)] = {
                    'attribute': [['damage', 0.5], ['hitpoints', 0.25]], 'ships': [ship], 'right': 2,
                    'previous': {'attribute': [['damage', 0.4]]},
                }
        if ITEM_LEVEL is not None:
            levels = profile.setdefault('upgrade_level', {})
            for n in range(len(ITEMS)):
                levels[str(next_id + n)] = ITEM_LEVEL
        if QFC_FIXED:
            q = profile.setdefault('qfc', {})
            ship = next(iter(profile['ships'].values()))['lootId']
            for n in range(len(ITEMS)):
                q[str(next_id + n)] = {'ship': ship, 'level': 1, 'attributes': [['damage', 5.0]]}
        if PARTICLE_FIXED:
            part = profile.setdefault('particle', {})
            for n in range(len(ITEMS)):
                part[str(next_id + n)] = {'attribute': [['hitpoints', 4.3]], 'right': 5, 'star': 0}
        profile['next_id'] = next_id + len(ITEMS)
    if CHROMIN_OLD is not None:
        profile.setdefault('other_items', {})['resource_collectable_chromin'] = CHROMIN_OLD
        profile['chromin'] = {'period': 1600000000, 'cap_warning': False}
    if PASSES_OLD:
        profile['passes'] = {PASSES_OLD: {'period': '2000-01', 'points': 100000, 'vip': False,
                                          'claimed': {'n': [], 'v': []}, 'carry': []}}
    if SKYLAB_LAST is not None:
        # skylab.py's `st`: the start then `last` N seconds ago (the offline production reaches the capacity)
        start = json.load(open(os.path.join(LO_ROOT, 'data', 'skylab.json'), encoding='utf8'))['start']
        profile['skylab'] = {'modules': {k: {'level': v[0], 'enabled': v[1], 'upgrade': None} for k, v in start['modules'].items()},
                             'storage': {k: float(v) for k, v in start['storage'].items()},
                             'robots': {}, 'backup': {}, 'transport': None, 'last': time.time() - SKYLAB_LAST}
        if SKYLAB_OFF:
            for k, m in profile['skylab']['modules'].items():
                if k not in ('BASE_MODULE', 'SOLAR_MODULE', 'STORAGE_MODULE', 'TRANSPORT_MODULE'):
                    m['enabled'] = False
        if SKYLAB_UPGRADE:
            mod, sec = SKYLAB_UPGRADE.rsplit(':', 1)
            m = profile['skylab']['modules'].setdefault(mod, {'level': 0, 'enabled': True, 'upgrade': None})
            m['upgrade'] = time.time() + float(sec)
    if MAP is not None:
        npc = json.load(open(os.path.join(LO_ROOT, 'data', 'npc.json'), encoding='utf8'))
        size = npc['maps'].get(str(MAP), {}).get('size') or npc['map_size']
        x, y = AT or (size[0] // 2, size[1] // 2)
        profile['position'] = {'mapId': MAP, 'x': x, 'y': y}
    if SHIP is not None or FIT or AMMO or HULL is not None or MAP is not None or ORES is not None or MONEY is not None or LOOT or BANK is not None or ITEMS or ARMORY is not None or ENERGY is not None or GATE_BUILT is not None or AJP or GATE_DONE or SKYLAB_LAST is not None or PASSES_OLD or CHROMIN_OLD is not None:
        with open(profile_path, 'w', encoding='utf8') as fh:
            json.dump(profile, fh)
    (py, pyl), (rs, rsl) = both(base)
    if os.environ.get('LO_DIFF_KEEP'):      # what each side answered, to read by hand
        for name, msgs, log in (('python', py, pyl), ('rust', rs, rsl)):
            with open('%s.%s.txt' % (os.environ['LO_DIFF_KEEP'], name), 'w', encoding='utf8') as fh:
                fh.write('\n'.join([str(x) for x in log] + [json.dumps(m) for m in msgs]))
    # Tips depend on the events running at the moment of the run (the event calendar), like the clock counters.
    tips = {'NormalTipsCommand', 'AgatusEventInfoCommand'}
    py = [m for m in py if m.get('name') not in tips]
    rs = [m for m in rs if m.get('name') not in tips]
    # With --map the test targets a map's own objects (an event): the random alien population of each server
    # (ids, spots and behaviour) is not comparable, so its messages are dropped. The Spaceball (below) is kept.
    if MAP is not None:
        def drop_npcs(msgs):
            ids = {m['fields'].get('userId') for m in msgs
                   if m.get('dir') == '<-' and m.get('name') == 'ShipCreateCommand'
                   and (m.get('fields') or {}).get('npc') and (m.get('fields') or {}).get('userName') != 'Spaceball'}
            out = []
            for m in msgs:
                f = m.get('fields') or {}
                n = m.get('name')
                if n == 'ShipCreateCommand' and f.get('npc') and f.get('userName') != 'Spaceball':
                    continue
                if n in ('MoveCommand', 'ShipRemoveCommand', 'ShipDeselectionCommand') and f.get('userId') in ids:
                    continue
                if n in ('AttackHitCommand', 'ShipDestroyedCommand') and (f.get('attackerId') in ids or f.get('victimId') in ids or f.get('destroyedUserId') in ids):
                    continue
                out.append(m)
            return out
        py = drop_npcs(py)
        rs = drop_npcs(rs)
    # The Spaceball's uid is drawn by each server (OpenOrbit's random UID); its own messages are compared by shape.
    def ball_ids(msgs):
        return {m['fields'].get('userId') for m in msgs
                if m.get('dir') == '<-' and m.get('fields') and m.get('name') == 'ShipCreateCommand'
                and m['fields'].get('userName') == 'Spaceball'}
    for msgs in (py, rs):
        ids = ball_ids(msgs)
        for m in msgs:
            f = m.get('fields')
            if isinstance(f, dict) and f.get('userId') in ids:
                m['fields']['userId'] = '<ball>' if m.get('name') != 'ShipCreateCommand' else '<ball-create>'
        for m in msgs:
            f = m.get('fields')
            if isinstance(f, dict) and m.get('name') == 'ShipCreateCommand' and f.get('userName') == 'Spaceball':
                f['userId'] = '<ball-create>' 
    # messages aligned (difflib): a missing or extra message counts once instead of shifting everything after it
    a = [json.dumps(m, sort_keys=True) for m in py]
    b = [json.dumps(m, sort_keys=True) for m in rs]
    diffs, shown = 0, 0
    missing, extra, changed = collections.Counter(), collections.Counter(), collections.Counter()
    clock = 0
    for op, i1, i2, j1, j2 in difflib.SequenceMatcher(None, a, b, autojunk=False).get_opcodes():
        if op == 'equal':
            continue
        for k in range(max(i2 - i1, j2 - j1)):
            x = py[i1 + k] if i1 + k < i2 else None
            y = rs[j1 + k] if j1 + k < j2 else None
            if x and y and clock_only(x, y):
                clock += 1
                continue
            diffs += 1
            if x and y and x.get('name') == y.get('name'):
                changed[x['name']] += 1
            else:
                if x:
                    missing[x['name']] += 1
                if y:
                    extra[y['name']] += 1
            wanted = (x.get('name') if x else None) or (y.get('name') if y else None)
            if ONLY and wanted in ONLY and shown < 40:
                shown += 1
                print('DIFF message %s/%s\n  python: %s\n  rust:   %s' % (i1 + k + 1, j1 + k + 1, json.dumps(x)[:600], json.dumps(y)[:600]))
            elif shown < 20 and (not ONLY):
                shown += 1
                print('DIFF message %s/%s\n  python: %s\n  rust:   %s' % (i1 + k + 1, j1 + k + 1, json.dumps(x)[:600], json.dumps(y)[:600]))
    for i in range(max(len(pyl), len(rsl))):
        x = pyl[i] if i < len(pyl) else None
        y = rsl[i] if i < len(rsl) else None
        if x != y:
            diffs += 1
            if shown < 40:
                shown += 1
                print('DIFF gs.log line %d\n  python: %s\n  rust:   %s' % (i + 1, x, y))
    for label, c in (('different', changed), ('only in python', missing), ('only in rust', extra)):
        if c:
            print('%s: %s' % (label, ', '.join('%s %d' % kv for kv in c.most_common())))
    print('steps %s: %d messages (python) / %d (rust), %d log lines, %d differences (%d messages equal but for the clock)'
          % (STEPS, len(py), len(rs), len(pyl), diffs, clock))
    sys.exit(1 if diffs else 0)


if __name__ == '__main__':
    main()
