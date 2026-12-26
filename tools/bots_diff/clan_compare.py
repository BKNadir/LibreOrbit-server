"""A player and the bots' clans, on both servers: two clans led by bots, the player applies to one, is let in, looks at it, then leaves
(Linux, network namespaces).

Usage: python3 -I clan_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--keep]
Who answers and when are draws: the clan and rank names on the bots' ships and the lists before anything happens are compared, the rest is counted.
"""
import collections, importlib.util, json, os, re, shutil, subprocess, sys, tempfile, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('groups', os.path.join(HERE, 'group_compare.py'))
G = importlib.util.module_from_spec(spec)
spec.loader.exec_module(G)
S, F = G.S, G.F
WOLVES, ORDER = 500001, 500002


def clans(bots):
    """The first bots lead and fill two clans."""
    date = lambda days: time.strftime('%Y-%m-%d %H:%M:%S', time.localtime(time.time() - days * 86400))
    own = [b for b in bots.values() if b['company'] == G.COMPANY]
    out = {}
    for cid, tag, name, part in ((WOLVES, 'WLF', 'Dark Wolves', own[:5]), (ORDER, 'IRN', 'Iron Order', own[5:8])):
        members = {b['name'].lower(): dict(name=b['name'], uid=b['uid'], rank=0, joined=date(20 - i), level=b['level'], company=b['company'], ep=b['ep'], points=0)
                   for i, b in enumerate(part)}
        for b in part:
            b['clan'] = cid
        part[0]['personality']['traits'].update(sociability=1.0, aggression=0.2)
        out[str(cid)] = dict(id=cid, tag=tag, name=name, description='', founded=date(40), purchase=0, recruit_info=0, tax=3, treasury=9000000, treasury_log=[], ts='', company=0,
                             clan_news=[], messages=[], ranks=[], order=1, leader=part[0]['name'].lower(), key='%016x' % cid, version=1, members=members, applications=[],
                             rejected=[], diplomacy=[], diplomacy_requests=[], income=0)
    return out


def session(c, facts):
    last = lambda name: next((f for _, n, f in reversed(c.all) if n == name), None)
    c.play(20, lambda: c.ready)
    c.play(20)
    facts['tags'] = {str(u): [f.get('clanTag'), f.get('clanId')] for u, f in c.ships.items() if u >= 1800000000}
    for name, f in (('ClanListRequest', dict(type=0)), ('ShowClanInfoRequest', dict(clanId=WOLVES))):
        start = len(c.all)
        c.send(name, **f)
        c.play(3)
        facts[name] = [[n, f] for _, n, f in c.all[start:] if 'Clan' in n]
        for _, f in facts[name]:
            for k in ('ranking', 'clanCredits'):                                  # their points move, a member pays the tax
                (f.get('clanInfoCommand') or {}).pop(k, None)
    c.send('ApplyClanRequest', clanId=WOLVES, message='hello')
    start = len(c.all)
    c.play(3)
    facts['applied'] = [f.get('success') for _, n, f in c.all[start:] if n == 'ApplyClanCommand']
    began = time.time()
    joined = lambda: any(n == 'LoginInitClanCommand' for _, n, _ in c.all[start:])
    c.play(420, joined)
    facts['let in or refused after (s)'] = round(time.time() - began)
    c.play(20)
    facts['answers'] = dict(collections.Counter(n for _, n, _ in c.all[start:] if re.search('Clan|Mail', n)))
    info = (last('LoginInitClanCommand') or {}).get('clanAllInfoCommand') or {}
    facts['kinds in the window'] = {k: type(v).__name__ for k, v in info.items()}
    start = len(c.all)
    c.send('LeaveClanRequest')
    c.play(5)
    facts['left'] = sorted({n for _, n, _ in c.all[start:] if 'Clan' in n})


def play(kind, base, guest):
    r = F.Run(kind, base, guest)
    main = json.load(open(r.slot('main'), encoding='utf8'))
    main['pilot'].update(factionId=G.COMPANY, level=12, credits=10 ** 7, clanId=0, clanTag='')
    main['clan'] = None
    main['position'].update(mapId=S.MAP, x=S.X, y=S.Y)
    json.dump(main, open(r.slot('main'), 'w', encoding='utf8'))
    os.environ['OO_BOT'] = pack = S.pack(r.tmp)
    state = os.path.join(r.tmp, 'pack', 'state.json')
    old = json.load(open(state, encoding='utf8'))
    records = {'clans': clans(old['bots']), 'deleted': {}}
    json.dump(old, open(state, 'w', encoding='utf8'))
    files = [os.path.join(d, 'clans.json') for d in (r.save, os.path.dirname(state))]
    for path in files:
        json.dump(records, open(path, 'w', encoding='utf8'))
    package = json.load(open(pack, encoding='utf8'))
    package['settings']['online_ratio'] = 6.0                 # the leaders are there
    package['settings']['permissions'] = dict(package['settings'].get('permissions') or {}, attack_player=False, pvp=False)
    json.dump(package, open(pack, 'w', encoding='utf8'))
    r.start()
    facts = {}
    try:
        c = G.Client(F.LOCAL, main['pilot']['userId'])
        session(c, facts)
        time.sleep(3)
        log = open(os.path.join(r.logs, 'gs.log'), encoding='utf8').read()
        facts['errors'] = [l for l in log.splitlines() if re.search(r'panic|Traceback|rror', l)][:5]
        end = json.load(open(max(files, key=os.path.getmtime), encoding='utf8'))['clans']
        k = end.get(str(WOLVES)) or {}
        facts['ranks at the end'] = [[x['name'], sorted(x['rights'])] for x in k.get('ranks', [])]
        facts['described'], facts['news'], facts['logo'] = bool(k.get('description')), len(k.get('clan_news', [])), bool(k.get('logo'))
        facts['fields of a clan'] = sorted(k.keys() - {'income_day'})        # once a member paid
        facts['management'] = sorted(k.get('management') or {})
        if '--keep' in sys.argv:
            shutil.copy(os.path.join(r.logs, 'gs.log'), os.path.join(tempfile.gettempdir(), 'clan_%s.log' % kind))
            json.dump([c.all, end], open(os.path.join(tempfile.gettempdir(), 'clan_%s.json' % kind), 'w'), default=str)
        facts['stderr'] = open(r.err.name).read()[-2000:]
        return facts
    finally:
        r.p.terminate()
        r.p.wait(10)
        shutil.rmtree(r.tmp, ignore_errors=True)


SAME = ('ClanListRequest', 'ShowClanInfoRequest', 'applied', 'left', 'ranks at the end', 'described', 'logo', 'fields of a clan', 'kinds in the window')


def main():
    given = next((a[7:] for a in sys.argv if a.startswith('--side=')), None)
    if given:
        kind, base, guest, out = given.split('|')
        json.dump(play(kind, base, json.load(open(guest, encoding='utf8'))), open(out, 'w'))
        return 0
    tmp = tempfile.mkdtemp(prefix='lo_botclan_')
    base, _ = F.make_save(tmp)
    runs = {}
    for kind in ('python', 'rust'):
        out = os.path.join(tmp, kind + '.json')
        cmd = ['unshare', '-rn', 'sh', '-c', 'ip link set lo up && exec "$@"', 'sh', sys.executable, '-I', os.path.abspath(__file__)]
        cmd += sys.argv[1:] + ['--side=' + '|'.join((kind, base, os.path.join(tmp, 'guest.json'), out))]
        runs[kind] = (subprocess.Popen(cmd), out)
    if any([p.wait() for p, _ in runs.values()]):
        raise SystemExit('a side failed')
    a, b = (json.load(open(runs[k][1], encoding='utf8')) for k in ('python', 'rust'))
    shutil.rmtree(tmp, ignore_errors=True)
    bad, x, y = 0, a.pop('tags', {}), b.pop('tags', {})
    both = x.keys() & y.keys()
    for uid in sorted(both):
        if x[uid] != y[uid]:
            bad += 1
            print('   ship %s: python %s | rust %s' % (uid, x[uid], y[uid]))
    print('ships seen: python %d, rust %d, both %d, of a clan %d' % (len(x), len(y), len(both), sum(bool(x[u][0]) for u in both)))
    for k in sorted(a.keys() | b.keys()):
        if k in SAME and a.get(k) != b.get(k):
            bad += 1
        print('%-32s %s\n   python %s\n   rust   %s' % (k, '' if a.get(k) == b.get(k) else '(differs)', str(a.get(k))[:1500], str(b.get(k))[:1500]))
    print('%d differences' % bad)
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
