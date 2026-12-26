"""A player beside an asteroid the bots' clans build on, on both servers (Linux, network namespaces): one clan has its ten modules and calls a crew, which
flies there and starts the building; the other clan's station is finished a minute later. About 4 minutes.

Usage: python3 -I station_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--keep]
Who comes and when are draws: the stations, what the client is shown of them and where the crew stands are compared, the rest is counted.
"""
import collections, importlib.util, json, math, os, re, shutil, sys, tempfile, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('clans', os.path.join(HERE, 'clan_compare.py'))
L = importlib.util.module_from_spec(spec)
spec.loader.exec_module(L)
S, G, F = L.S, L.G, L.F
S.MAP, HERE_AID, FAR_AID = 7, 6, 1          # Fornax, on the player's map; Aries, elsewhere
CENTRE = (10624, 2443)
PLAN = ['module_hulm-1', 'module_defm-1', 'module_repm-1', 'module_ltm-lr', 'module_ltm-mr', 'module_ltm-hr', 'module_ram-la', 'module_ram-ma', 'module_xpm-1', 'module_dmgm-1']
ASSET = 'AssetCreateCommand'


def module(loot, cfg):
    hp = cfg['modules'][loot]['hp'][0]
    return dict(loot=loot, level=0, hp=hp, shield=int(hp * cfg['shield_ratio']))


def asteroids(cfg, now):
    slots = {str(i): dict(iid=158500001 + i, module=module(l, cfg), owner='@klan:%d' % L.ORDER, owner_name='IRN', install_end=now, install_sec=0, installed=True) for i, l in enumerate(PLAN)}
    return {str(HERE_AID): {'state': 'vacant', 'slots': {}, 'race': {str(L.WOLVES): {'modules': [module(l, cfg) for l in PLAN], 't': 0}}},
            str(FAR_AID): {'state': 'building', 'build_end': now + 60, 'build_sec': 300, 'owner': 'bot', 'clan': L.ORDER, 'slots': slots}}


def session(c, facts):
    c.play(20, lambda: c.ready)
    c.play(200)
    facts['messages'] = dict(collections.Counter(n for _, n, _ in c.all if re.search('Asset|Station|Visual|Asteroid', n)))
    shown = {}
    for _, n, f in c.all:
        if n == ASSET and f.get('assetId', f.get('id')) is not None:
            shown[f.get('assetId', f.get('id'))] = {k: v for k, v in f.items() if k not in ('hitpointsNow',)}
    facts['structures'] = {str(k): shown[k] for k in sorted(shown)}
    at = {}
    for _, n, f in c.all:
        if n in ('ShipCreateCommand', 'MoveCommand') and f['userId'] >= 1800000000:
            at[f['userId']] = (f['x'], f['y'])
    spots = {(CENTRE[0] + s * 150, CENTRE[1] + 450) for s in range(-3, 4)}
    facts['crew in its row'] = sum(any(math.dist(p, q) < 200 for q in spots) for p in at.values())


def play(kind, base, guest):
    r = F.Run(kind, base, guest)
    cfg = json.load(open(os.path.join(sys.argv[4], 'data', 'cbs.json'), encoding='utf8'))
    now = time.time()
    main = json.load(open(r.slot('main'), encoding='utf8'))
    main['pilot'].update(factionId=G.COMPANY, level=12, credits=10 ** 7, clanId=0, clanTag='')
    main['clan'] = None
    main['position'].update(mapId=S.MAP, x=CENTRE[0], y=CENTRE[1] + 1500)
    main['cbs'] = dict(modules={}, daily=[], stats={}, order=0, shared=True, shared_seq=10, bot_clans=True, rival_stats_version=1, asteroids=asteroids(cfg, now))
    json.dump(main, open(r.slot('main'), 'w', encoding='utf8'))
    os.environ['OO_BOT'] = pack = S.pack(r.tmp)
    state = os.path.join(r.tmp, 'pack', 'state.json')
    old = json.load(open(state, encoding='utf8'))
    records = L.clans(old['bots'])
    records[str(L.WOLVES)]['cbs'] = dict(stock=[], target=HERE_AID, plan=PLAN)
    records = {'clans': records, 'deleted': {}}
    json.dump(old, open(state, 'w', encoding='utf8'))
    files = [os.path.join(d, 'clans.json') for d in (r.save, os.path.dirname(state))]
    for path in files:
        json.dump(records, open(path, 'w', encoding='utf8'))
    package = json.load(open(pack, encoding='utf8'))
    package['settings']['online_ratio'] = 6.0
    package['settings']['permissions'] = dict(package['settings'].get('permissions') or {}, attack_player=False, pvp=False)
    json.dump(package, open(pack, 'w', encoding='utf8'))
    r.start()
    facts = {}
    try:
        session(G.Client(F.LOCAL, main['pilot']['userId']), facts)
        time.sleep(12)
        log = open(os.path.join(r.logs, 'gs.log'), encoding='utf8').read()
        facts['errors'] = [l for l in log.splitlines() if re.search(r'panic|Traceback|rror', l)][:5]
        facts['log'] = sorted({re.sub(r'\d+ min', 'N min', re.sub(r'^\S+ +', '', l)) for l in log.splitlines() if 'CBS' in l})
        d = json.load(open(r.slot('main'), encoding='utf8'))['cbs']
        for aid in (HERE_AID, FAR_AID):
            a = d['asteroids'][str(aid)]
            facts['asteroid %d' % aid] = [a.get('state'), a.get('owner'), a.get('clan'), sorted((s, y['module']['loot'], y['owner'], y['owner_name']) for s, y in a['slots'].items()),
                                          'race' in a, sorted(a.keys() - {'version'}), 300 <= a.get('build_sec', 0) <= 1800]
        end = json.load(open(max(files, key=os.path.getmtime), encoding='utf8'))['clans']
        for cid in (L.WOLVES, L.ORDER):
            k = end[str(cid)]
            facts['notes of %d' % cid] = {s: v for s, v in sorted((k.get('cbs') or {}).items()) if s in ('target', 'seen', 'stock')}
            facts['clan log of %d' % cid] = [e['type'] for e in k.get('cbs_log', [])]
            facts['news of %d (count)' % cid] = len(k.get('clan_news', []))
        if '--keep' in sys.argv:
            shutil.copy(os.path.join(r.logs, 'gs.log'), os.path.join(tempfile.gettempdir(), 'station_%s.log' % kind))
        facts['stderr'] = open(r.err.name).read()[-2000:]
        return facts
    finally:
        r.p.terminate()
        r.p.wait(10)
        shutil.rmtree(r.tmp, ignore_errors=True)


L.play = play
L.__dict__['__file__'] = os.path.abspath(__file__)          # each side runs this file
L.SAME = ('structures', 'log', 'asteroid 6', 'asteroid 1', 'notes of 500001', 'notes of 500002', 'clan log of 500001', 'clan log of 500002', 'errors')

if __name__ == '__main__':
    sys.exit(L.main())
