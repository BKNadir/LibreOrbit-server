"""The bots' ships on a player's map, on both servers: the same pack, the same saved state, one player who watches (Linux, network namespaces).

Usage: python3 -I ships_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root>
           [--map=<id>] [--seconds=<n>] [--near] [--company=<1-3>] [--steps=<probe steps>] [--keep]
The bots draw at random, so their acts are counted, not compared one by one; the look of a bot both sides showed must be the same.
"""
import collections, importlib.util, json, os, re, shutil, subprocess, sys, tempfile, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('friends', os.path.join(HERE, '..', 'friends_diff', 'compare.py'))
F = importlib.util.module_from_spec(spec)
spec.loader.exec_module(F)
OPT = dict(a[2:].split('=', 1) for a in sys.argv if a.startswith('--') and '=' in a)
MAP, SECONDS = int(OPT.get('map', 6)), int(OPT.get('seconds', 90))
# `--near`: the bots begin around the player, who stays there and is of `--company`
NEAR, X, Y = '--near' in sys.argv, int(OPT.get('x', 10000)), int(OPT.get('y', 6000))
# around the middle of the map, a few seconds a leg
WAY = ((6000, 4000), (14000, 4000), (14000, 9000), (6000, 9000))
STEPS = ','.join('move:%d:%d,wait:12' % WAY[i % 4] for i in range(SECONDS // 12 + 1))
STEPS = OPT.get('steps', 'wait:%d' % SECONDS if NEAR else STEPS)


def pack(tmp):
    """The veterans of the crowd test, all online and on the player's map."""
    rows = json.load(open(os.path.join(HERE, '..', '..', 'crates', 'lo-bots', 'tests', 'data', 'crowd.json'), encoding='utf8'))
    row = next(r for r in rows if r['name'] == OPT.get('pack', 'veterans'))
    package = row['package']
    package['settings'] = dict(package.get('settings') or {}, online_ratio=1.0)
    bots = {}
    for k in row['end']:
        k = {a: b for a, b in k.items() if not a.startswith('_')}
        k.update(map=MAP, x=X + 40 * int(k['no']) - 800 if NEAR else 0, y=Y if NEAR else 0, target=None)
        k['personality'] = dict(k['personality'], habit='devoted')
        bots[str(k['no'])] = k
    path = os.path.join(tmp, 'pack.json')
    json.dump(package, open(path, 'w', encoding='utf8'))
    os.makedirs(os.path.join(tmp, 'pack'))
    json.dump({'version': 1, 't': time.time(), 'name_log': 0, 'bots': bots}, open(os.path.join(tmp, 'pack', 'state.json'), 'w', encoding='utf8'))
    return path


def gains(old, new):
    """What a bot counted during the run."""
    out = {k: v - old['stats'].get(k, 0) for k, v in new['stats'].items() if isinstance(v, (int, float))}
    return dict(out, ep=new['ep'] - old['ep'], honor=new['honor'] - old['honor'])


def play(kind, base, guest):
    r = F.Run(kind, base, guest)
    main = json.load(open(r.slot('main'), encoding='utf8'))
    main['pilot'].update(factionId=int(OPT.get('company', 2)), level=12)
    main['position'].update(mapId=MAP, x=X, y=Y)
    json.dump(main, open(r.slot('main'), 'w', encoding='utf8'))
    os.environ['OO_BOT'] = pack(r.tmp)
    before = json.load(open(os.path.join(r.tmp, 'pack', 'state.json'), encoding='utf8'))['bots']
    r.start()
    try:
        a, p = r.probe('main', F.LOCAL, 'version,login,ready,keepalive,' + STEPS)
        time.sleep(max(SECONDS, 75) + 10)       # the same time on both sides, whatever the steps take
        p.kill()
        p.wait(10)
        state = json.load(open(os.path.join(r.tmp, 'pack', 'state.json'), encoding='utf8'))
        msgs = [m for m in map(json.loads, open(a, encoding='utf8').read().split('\n')[:-1]) if m['dir'] == '<-']
        log = open(os.path.join(r.logs, 'gs.log'), encoding='utf8').read()
        if '--keep' in sys.argv:
            shutil.copy(a, os.path.join(tempfile.gettempdir(), 'ships_%s.jsonl' % kind))
            shutil.copy(os.path.join(r.logs, 'gs.log'), os.path.join(tempfile.gettempdir(), 'ships_%s.log' % kind))
        return {'uid': main['pilot']['userId'], 'msgs': msgs, 'log': log, 'stderr': open(r.err.name).read()[-3000:],
                'state': {n: {'map': b.get('map'), 'gains': gains(before[n], b)} for n, b in state['bots'].items()}}
    finally:
        r.p.terminate()
        r.p.wait(10)
        shutil.rmtree(r.tmp, ignore_errors=True)


def digest(x):
    """What the client saw of the bots: their ships and the count of each message about them."""
    ships, count, targets = {}, collections.Counter(), collections.Counter()
    for m in x['msgs']:
        f = m['fields']
        if m['name'] == 'ShipCreateCommand' and not f['npc']:
            ships.setdefault(f['userId'], {k: v for k, v in f.items() if k not in ('x', 'y')})
    for m in x['msgs']:
        f = m['fields']
        text = f.get('message') if isinstance(f.get('message'), str) else ''
        who = next((f[k] for k in ('userId', 'attackerId', 'uid', 'destroyedUserId') if f.get(k) in ships), None)
        if m['name'] == 'AttackHitCommand' and f['victimId'] == x['uid']:
            count['hits on the player'] += 1
            count['damage to the player'] += f['damage']
        if m['name'] == 'KillScreenPostCommand':
            count['the player destroyed'] += 1
        if m['name'] == 'LegacyModule':
            parts = text.split('|')
            if len(parts) > 3 and any(p.isdigit() and int(p) in ships for p in parts[2:5]):
                count['|'.join(parts[:3] if parts[1] == 'n' else parts[:2])] += 1
                if parts[1:3] in (['n', 't'], ['n', 'd']):
                    ships[int(parts[3])][parts[2]] = '|'.join(parts[4:])
        elif who is not None:
            count[m['name']] += 1
            if m['name'] == 'AttackLaserRunCommand':
                targets['a bot' if f['targetId'] in ships else 'the player' if f['targetId'] == x['uid'] else 'an alien'] += 1
        elif m['name'] in ('AddBoxCommand', 'RemoveCollectableCommand', 'AttackMissedCommand'):
            count[m['name'] + (' ' + f.get('boxType', '') if 'boxType' in f else '')] += 1
    stats = collections.Counter()
    for b in x['state'].values():
        stats['on the map at the end'] += b['map'] == MAP
        for k, v in b['gains'].items():
            stats[k] += int(v)
    return ships, count, targets, stats


def main():
    given = next((a[7:] for a in sys.argv if a.startswith('--side=')), None)
    if given:
        kind, base, guest, out = given.split('|')
        json.dump(play(kind, base, json.load(open(guest, encoding='utf8'))), open(out, 'w'))
        return 0
    tmp = tempfile.mkdtemp(prefix='lo_ships_')
    base, _ = F.make_save(tmp)
    runs = {}
    for kind in ('python', 'rust'):
        out = os.path.join(tmp, kind + '.json')
        cmd = ['unshare', '-rn', 'sh', '-c', 'ip link set lo up && exec "$@"', 'sh', sys.executable, '-I', os.path.abspath(__file__)]
        cmd += sys.argv[1:] + ['--side=' + '|'.join((kind, base, os.path.join(tmp, 'guest.json'), out))]
        runs[kind] = (subprocess.Popen(cmd), out)
    if any([p.wait() for p, _ in runs.values()]):
        raise SystemExit('a side failed')
    sides = {k: json.load(open(o, encoding='utf8')) for k, (_, o) in runs.items()}
    a, b = (digest(sides[k]) for k in ('python', 'rust'))
    bad = 0
    for uid in sorted(a[0].keys() & b[0].keys()):
        for k in sorted(a[0][uid].keys() | b[0][uid].keys()):
            x, y = a[0][uid].get(k), b[0][uid].get(k)
            if x != y:
                bad += 1
                print('   %s %s: python %s | rust %s' % (a[0][uid]['userName'], k, x, y))
    print('ships seen: python %d, rust %d, both %d' % (len(a[0]), len(b[0]), len(a[0].keys() & b[0].keys())))
    for i, title in ((1, 'messages'), (2, 'lasers at'), (3, 'bots')):
        print(title)
        for k in sorted(a[i].keys() | b[i].keys()):
            print('   %-45s python %5d | rust %5d' % (k, a[i][k], b[i][k]))
    for k in ('python', 'rust'):
        lines = [l for l in sides[k]['log'].splitlines() if re.search(r'bots|panic|Traceback|rror', l)]
        print('%s log:\n   %s' % (k, '\n   '.join(lines[:12])))
        if sides[k]['stderr'].strip():
            print('%s stderr: %s' % (k, sides[k]['stderr'][-1500:]))
    shutil.rmtree(tmp, ignore_errors=True)
    print('%d differences in the looks' % bad)
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
