"""Compares shots between two pilots (player_combat.py) on both servers: who may be attacked, the hits, the reward or the penalty, and the
war maps' closed portals. Every scenario and side runs at once, each in its own network namespace (Linux); about three minutes, or half that in two runs with `--only`.

Usage: python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--only=<name>[,<name>]] [--verbose]
Damage is drawn at random: only its range is printed; the messages and their other fields must be the same.
A rocket misses one time in five: when only one side's misses in 'own company', the victim survives there and 8 differences show; run it again.
"""
import collections, copy, importlib.util, json, os, re, shutil, subprocess, sys, tempfile, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('friends', os.path.join(HERE, '..', 'friends_diff', 'compare.py'))
F = importlib.util.module_from_spec(spec)
spec.loader.exec_module(F)

# name: (map, x, y, attacker's company, victim's company, victim's hull, what the attacker does)
LASER = 'attack_laser:{id},wait:9'
MINE = 'menu:ammunition_mine_%s,wait:%d'
# own company: 1100 hull, so that a rocket (850-1000) always leaves more than one laser hit
CASES = {
    'enemy destroyed': (16, 10000, 9000, 1, 2, 300, LASER),
    'own company': (16, 10000, 9000, 1, 1, 1100, 'attack_rocket_req:{id},' + LASER),
    'repaired at the station': (5, 10000, 9000, 1, 2, 300, LASER),
    'laser rate': (16, 10000, 9000, 1, 2, 9000, LASER),
    'own start map': (1, 10000, 9000, 1, 1, 300, 'attack_laser:{id},wait:3'),
    'safe zone': (5, None, None, 1, 2, 300, 'attack_laser:{id},wait:2,attack_rocket_req:{id},wait:2'),
    'rocket': (16, 10000, 9000, 1, 2, 4000, 'attack_rocket_req:{id},wait:1,attack_rocket_req:{id},wait:1,attack_rocket_req:{id},wait:1'),
    'ordinary mine': (16, 10000, 9000, 1, 2, 4000, MINE % ('acm-01', 9)),
    'direct mine kills': (16, 10000, 9000, 1, 2, 300, MINE % ('ddm-01', 9)),
    'slowing mine': (16, 10000, 9000, 1, 2, 4000, MINE % ('slm-01', 9)),
    'infection mine': (16, 10000, 9000, 1, 2, 4000, MINE % ('im-01', 9)),
    'emp mine': (16, 10000, 9000, 1, 2, 4000, MINE % ('empm-01', 9)),
    'two mines': (16, 10000, 9000, 1, 2, 4000, MINE % ('acm-01', 1) + ',' + MINE % ('acm-01', 9)),
    'mine in the safe zone': (5, None, None, 1, 2, 300, MINE % ('acm-01', 3)),
    'firework': (16, 10000, 9000, 1, 2, 4000, 'menu:ammunition_firework_fwx-s,wait:1,menu:ammunition_firework_ignite,wait:2'),
    'spray': (16, 10000, 9000, 1, 2, 4000, 'menu:ammunition_specialammo_spray_hearts,wait:1,menu:ammunition_specialammo_spray_ko,wait:2'),
    'special rocket': (16, 10000, 9000, 1, 2, 4000, 'attack_rocket_req:{id},wait:3'),
}
NAMES = ('HitpointInfoCommand', 'ShipInitializationCommand', 'LegacyModule', 'AttackHitCommand', 'AttackLaserRunCommand', 'AttackAbortLaserCommand', 'MessageCommand',
         'AddMineCommand', 'RemoveMineCommand', 'AddFireworkBoxCommand', 'AssetCreateCommand', 'VisualModifierCommand',
         'ShipDestroyedCommand', 'KillScreenPostCommand', 'AttackRangeExceededCommand', 'LevelUpCommand', 'InventoryItemUpdatedCommand')
STATION = {5: (18900, 2000)}


def shape(m, ids):
    f = copy.deepcopy(m['fields'])
    if m['name'] == 'AddFireworkBoxCommand':
        f['colourCode'] = 'n'
    if m['name'] == 'InventoryItemUpdatedCommand' and 'ammunition' in f['item']['lootId']:
        f['item']['amount'] = 'n'
    for k in ('damage', 'victimHitpoints', 'victimShield', 'victimNanoHull'):
        if k in f:
            f[k] = 'n' if f[k] else 0
    t = re.sub(r'\|[HM]\|1\|0\|0', '|hit or miss|1|0|0', json.dumps(f, sort_keys=True))
    for i, n in ids.items():
        t = t.replace(str(i), n)
    return m['name'] + ' ' + t


def play(kind, name, base, guest):
    mid, x, y, mine, his, hull, steps = CASES[name]
    if x is None:
        x, y = STATION[mid]
    r = F.Run(kind, base, guest)
    main = json.load(open(r.slot('main'), encoding='utf8'))
    guest = copy.deepcopy(guest)
    for p, faction, dx in ((main, mine, 0), (guest, his, 100 if 'menu:' in steps else 200)):
        p['pilot'].update(factionId=faction, level=12)
        p['position'].update(mapId=mid, x=x + dx, y=y)
    for loot in re.findall(r'menu:(ammunition_[^,:]+)', steps):
        main.setdefault('ammunition', {})[loot] = 10
    guest['ship'].update(hitPoints=hull, shield=0)
    if name == 'special rocket':
        main['selected']['rocket'] = 'ammunition_specialammo_dcr-250'
        main.setdefault('ammunition', {})['ammunition_specialammo_dcr-250'] = 10
    json.dump(main, open(r.slot('main'), 'w', encoding='utf8'))
    r.guest = guest
    r.start(npc_aggression=2)      # no chance fight
    try:
        join = {'version': 2, 'password': 'secret', 'key': F.GUEST_KEY, 'address': '127.0.0.1', 'profile': guest}
        d = F.call('POST', '/misafir/giris', join, True)[1]
        uid = d['uid']
        b, pb = r.probe('guest', d['session'], 'version,login,ready,keepalive,wait:22' + (',kill_repair:1,wait:3' if name == 'repaired at the station' else ''))
        time.sleep(5)
        a, pa = r.probe('main', F.LOCAL, 'version,login,ready,keepalive,wait:4,' + steps.format(id=uid))
        for p in (pa, pb):
            p.wait(90)
        read = lambda f: [m for m in map(json.loads, open(f, encoding='utf8'))]
        ids = {uid: '<victim>', main['pilot']['userId']: '<attacker>'}
        out = {}
        sent = read(a)
        start = next((i for i, m in enumerate(sent) if m['dir'] == '->' and m['name'].startswith(('Attack', 'MenuAction'))), len(sent))
        for who, msgs in (('attacker', sent[start:]), ('victim', read(b))):
            # an alien passing by may join in: its shots are left out
            seen = [m for m in msgs if m['dir'] == '<-' and m['name'] in NAMES and '15030' not in json.dumps(m['fields']) and (who == 'attacker' and m['name'] not in ('HitpointInfoCommand', 'ShipInitializationCommand') or str(main['pilot']['userId']) in json.dumps(m['fields'])
                    or m['name'] in (*(('HitpointInfoCommand', 'ShipInitializationCommand') if name == 'repaired at the station' else ()), 'KillScreenPostCommand', 'AssetCreateCommand', 'VisualModifierCommand') or 'SABOTEUR' in json.dumps(m['fields']))]
            out[who] = [shape(m, ids) for m in seen]
            out[who + ' damage'] = [m['fields']['damage'] for m in seen if m['name'] == 'AttackHitCommand' and m['fields'].get('victimId') == uid]
        me = main['pilot']['userId']
        runs = [m for m in read(b) if m['name'] == 'AttackLaserRunCommand' and m['fields'].get('attackerId') == me]
        out['salvos'] = len(runs)
        log = open(os.path.join(r.logs, 'gs.log'), encoding='utf8').read()
        out['log'] = [l[9:] for l in log.splitlines() if re.search(r'panic|Traceback|error', l)]
        return out
    finally:
        r.p.terminate()
        r.p.wait(10)
        r.err.close()
        shutil.rmtree(r.tmp, ignore_errors=True)


def main():
    given = next((a[7:] for a in sys.argv if a.startswith('--side=')), None)
    if given:
        kind, name, base, guest, out = given.split('|')
        res = play(kind, name, base, json.load(open(guest, encoding='utf8')))
        json.dump(res, open(out, 'w'))
        return 0
    only = next((a[7:] for a in sys.argv if a.startswith('--only=')), '')
    tmp = tempfile.mkdtemp(prefix='lo_pvp_')
    base, guest = F.make_save(tmp)
    todo = [n for n in CASES if any(o in n for o in only.split(','))]
    runs = {}
    for i, name in enumerate(todo):
        if i and i % 2 == 0:
            time.sleep(14)                   # the logins are the heavy part: four servers at a time
        for kind in ('python', 'rust'):
            out = os.path.join(tmp, '%d_%s.json' % (i, kind))
            cmd = ['unshare', '-rn', 'sh', '-c', 'ip link set lo up && exec "$@"', 'sh', sys.executable, '-I', os.path.abspath(__file__)]
            cmd += sys.argv[1:5] + ['--side=' + '|'.join((kind, name, base, os.path.join(tmp, 'guest.json'), out))]
            runs[name, kind] = (subprocess.Popen(cmd), out)
    failed = [k for k, (p, _) in runs.items() if p.wait()]
    if failed:
        raise SystemExit('failed: %s' % failed)
    bad = 0
    for name in todo:
        a, b = (json.load(open(runs[name, k][1])) for k in ('python', 'rust'))
        print('== %s' % name)
        for who in ('attacker', 'victim'):
            ca, cb = (collections.OrderedDict.fromkeys(x[who]) for x in (a, b))
            for t in ca:
                near = next((u for u in cb if u not in ca and u.split(' ')[0] == t.split(' ')[0] and len(u) > 400), None)
                if t not in cb and near:       # a long message: only where it differs
                    k = next(i for i in range(len(t)) if t[i] != near[i:i + 1])
                    print('   %s: %s differs: python ...%s | rust ...%s' % (who, t.split(' ')[0], t[max(0, k - 60):k + 90], near[max(0, k - 60):k + 90]))
                if t not in cb:
                    bad += 1
                    print('   %s: only python: %s' % (who, t[:260]))
            for t in cb:
                if t not in ca:
                    bad += 1
                    print('   %s: only rust:   %s' % (who, t[:260]))
            if '--verbose' in sys.argv:
                print('\n'.join('   %s: %s' % (who, t[:200]) for t in cb if t in ca))
            print('   %s hits: python %s, rust %s' % (who, a[who + ' damage'], b[who + ' damage']))
        print('   salvos: python %d, rust %d' % (a['salvos'], b['salvos']))
        for k, x in (('python', a), ('rust', b)):
            if x['log']:
                print('   %s log: %s' % (k, x['log'][:3]))
    shutil.rmtree(tmp, ignore_errors=True)
    print('%d differences' % bad)
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
