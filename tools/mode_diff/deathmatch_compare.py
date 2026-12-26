"""Compares Team Deathmatch (team_deathmatch.py) on both servers with the pilots of clan_diff and a pack of bots: main reads the lobby, queues, refuses
a match, takes the next one, is burnt outside of the start zone, is destroyed, comes back for free, is destroyed again and lets the time run out; the
guest leaves the queue, then leaves a match through the exit; the extra save's level is too low. Short phases in a copy of the data (about 150 s).
Who fires at whom is random: the scores, the rosters and the number of hits are left out.

Usage (Linux): python3 -I deathmatch_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, json, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.HIDDEN = None
C.F.EVENT = 'team_deathmatch'
C.SHOWN = re.compile(r'^TeamDeathMatch|^KillScreen|^ShipInitialization|^ShipCreate|^MapAssetActionAvailable|^AssetCreate|^AttackHit')
C.TEXT = re.compile(r'^0\|A\|C?STM\|(tdm|msg_tdm|friendly)')
C.LOGGED = r'panic|TDM:'                         # OpenOrbit's bots raise KeyError 'last' in abilities.tick
G.SET.update(npc_aggression=0)
START = C.F.Run.start
PACK = os.path.join(HERE, '..', '..', 'crates', 'lo-bots', 'tests', 'data', 'crowd.json')
MAPS = (81, 82)
PLAYED = 'team_deathmatch'                        # the pack's event


def start(self, **s):
    """The pack of the crowd test that lives this event, all online."""
    row = next(r for r in json.load(open(PACK, encoding='utf8')) if r['name'] == PLAYED)
    row['package']['settings'] = dict(row['package'].get('settings') or {}, online_ratio=1.0)
    bots = {}
    for k in row['end']:
        k = {a: b for a, b in k.items() if not a.startswith('_')}
        k.update(target=None, personality=dict(k['personality'], habit='devoted'))
        bots[str(k['no'])] = k
    os.makedirs(os.path.join(self.tmp, 'pack'))
    path = os.path.join(self.tmp, 'pack.json')
    json.dump(row['package'], open(path, 'w', encoding='utf8'))
    json.dump({'version': 1, 't': time.time(), 'name_log': 0, 'bots': bots},
              open(os.path.join(self.tmp, 'pack', 'state.json'), 'w', encoding='utf8'))
    os.environ['OO_BOT'] = path
    return START(self, **s)


C.F.Run.start = start


def shorten(d):
    d['team_deathmatch'].update(team_max=5, start_phase_sec=14, respawn_sec=6, result_sec=4, queue_fill_sec=[0.3, 0.6], fill_wait_sec=4, no_opponent_sec=60)


def setup(main, extra, guest):
    for d, (m, x, y) in ((main, (1, 6000, 6000)), (extra, (1, 5000, 5000)), (guest, (5, 18000, 3000))):
        d['position'].update(mapId=m, x=x, y=y)
        d['tdm'] = {}
        d['gates'] = {'energy': 5, 'multiplier': 0, 'spin': 1, 'log_disk': 0, 'voucher': 0, 'gates': {}}
    extra['pilot'].update(level=5, ep=100000)
    for d in (main, guest):
        d['pilot'].update(level=20, ep=4 * 10 ** 9)
        d['ship'].update(hitPoints=20000, shield=0)


def keep(self, name, f):
    if name == 'AssetCreateCommand':
        if f['type']['typeValue'] not in (43, 44):
            return True
        self.__dict__.setdefault('assets', {})[f['type']['typeValue']] = (f['posX'], f['posY'])
    if name == 'AttackHitCommand':
        return True
    if name.startswith('MapAsset') and f['mapAssetId'] < 158800000:
        return True
    if name == 'ShipCreateCommand':
        self.__dict__.setdefault('ships', {})
        self.__dict__.setdefault('foes', {})[f['userId']] = (f['factionId'], f.get('npc'))
        return True
    if name == 'ShipInitializationCommand':
        self.at = (f['x'], f['y'])
        self.map = f['mapId']
        self.__dict__.setdefault('foes', {}).clear()
        for k in [k for k in f if k not in ('mapId', 'factionId')]:
            f.pop(k)
        f['near its spawn'] = self.map not in MAPS or self.at[0] < 2600
    if name.startswith('TeamDeathMatchOverview'):
        self.lobby = f
        if os.environ.get('MODE_DUMP'):      # the queue as it fills
            rows = [(r['matchId'], r['matchState'], r['playersInOwnTeam'], r['playersInQueue']) for r in f['overviewModules']]
            self.__dict__.setdefault('queue', []).append((round(time.time() % 1000, 1), f['queuedForMatch'], rows))
    return False


LOOSE = re.compile(r'^faction$|^matchId|^queuedFor|^matchState|^players|score|kill|death|point|queue(d)?Players|players?$|Count|second|time|size|roster|running|damage|streak', re.I)


def loose(x, key=''):
    """The shape of a message whose numbers depend on the bots."""
    if isinstance(x, dict):
        return {k: loose(v, k) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return sorted({json.dumps(loose(v, key), sort_keys=True) for v in x})
    if isinstance(x, bool) or x is None:
        return x
    if isinstance(x, (int, float)) and LOOSE.search(key):
        return 'n'
    if key == 'messageKey':                                      # a drawn hint
        return re.sub(r'\d$', 'n', x)
    if isinstance(x, str) and re.search('name', key, re.I) and 'Key' not in key:
        return 'name'
    return x


def script(p, uids):
    main, guest, extra = (p.clients[w] for w in ('main', 'guest', 'extra'))

    def note(who, what):
        """Each kind of message once, in the order they came."""
        out, seen = [], set()
        for n, f in p.clients[who].got:
            f = loose(f) if n.startswith('TeamDeathMatch') else dict(f)
            if n == 'AssetCreateCommand' and f['type']['typeValue'] == 44:
                f['assetId'], f['factionId'] = 0, 'own' if f['posX'] < 5000 else 'the others'
            if 'killerName' in f:
                f['killerName'] = 'name'
            k = json.dumps((n, f), sort_keys=True)
            if k not in seen:
                seen.add(k)
                out.append((n, f))
        p.steps.append(('%s: %s' % (who, what), p.mask(out)))
        p.clients[who].got.clear()

    def ask(who, name, what, sec=0.6, **f):
        p.clients[who].got.clear()
        p.clients[who].send(name, **f)
        p.settle(sec)
        note(who, what)

    def fly(c, x, y):
        c.send('MoveRequest', targetX=int(x), targetY=int(y), positionX=int(c.at[0]), positionY=int(c.at[1]))
        c.at = (x, y)

    def free(who, wanted):
        """This match, or the pilot's other one while the bots play it."""
        ask(who, 'TeamDeathMatchOverviewInitRequest', 'the lobby before a match')
        rows = p.clients[who].lobby['overviewModules']
        rows = sorted(rows, key=lambda r: (r['matchState'], r['matchId'] != wanted))
        return rows[0]['matchId']

    def ready(who, what):
        p.clients[who].send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
        p.settle(1.2)
        note(who, what)

    p.steps.append(('the battlemasters', [dict(getattr(p.clients[w], 'assets', {})) for w in ('main', 'guest', 'extra')]))
    note('main', 'on X-1')
    x, y = main.assets[43]
    fly(main, x + 100, y)
    G.until(p, 'main', 'MapAssetActionAvailableCommand', 30)
    note('main', 'near the battlemaster')
    ask('main', 'TeamDeathMatchOverviewInitRequest', 'the lobby')
    for i in (1, 2, 3):
        ask('main', 'TeamDeathMatchDetailRequest', 'match %d' % i, matchId=i)
    ask('main', 'TeamDeathMatchJoinRequest', "the others' match", matchId=2)
    ask('extra', 'TeamDeathMatchOverviewInitRequest', 'level 5')
    ask('extra', 'TeamDeathMatchJoinRequest', 'level 5, a match', matchId=1)
    ask('guest', 'TeamDeathMatchJoinRequest', 'queued', matchId=1)
    ask('guest', 'TeamDeathMatchLeaveQueueRequest', 'out of the queue')
    wanted = free('main', 1)
    main.got.clear()
    main.send('TeamDeathMatchJoinRequest', matchId=wanted)
    G.until(p, 'main', 'TeamDeathMatchDraftConfirmationCommand', 25)
    note('main', 'a match is ready')
    ask('main', 'TeamDeathMatchDraftConfirmationRequest', 'refused', accepted=False)
    for who, c in (('main', main), ('guest', guest)):
        wanted = free(who, 3 if who == 'main' else 2)
        c.got.clear()
        c.send('TeamDeathMatchJoinRequest', matchId=wanted)
        G.until(p, who, 'TeamDeathMatchDraftConfirmationCommand', 25)
        note(who, 'the next match is ready')
        c.send('TeamDeathMatchDraftConfirmationRequest', accepted=True)
        G.until(p, who, 'ShipInitializationCommand', 10)
        note(who, 'on its map')
        ready(who, 'the start phase')
        side, end = 1 if who == 'main' else 2, time.time() + 6
        while time.time() < end and not any(fac == side for fac, _ in c.foes.values()):
            p.settle(0.3)
        p.steps.append(('%s: ships in sight' % who, bool(c.foes)))
        if who == 'main':
            mates = [i for i, (fac, _) in main.foes.items() if fac == 1]
            p.steps.append(('main: its side is there', bool(mates)))
            if mates:
                main.got.clear()
                main.send('ShipSelectRequest', targetId=mates[0])
                ask('main', 'AttackLaserRequest', 'fires at its own side', 1.5, targetId=mates[0])
            fly(main, main.at[0] + 2600, main.at[1])
            p.settle(8)
            note('main', 'outside of the start zone')
    guest.send('TeamDeathMatchExitRequest')
    G.until(p, 'guest', 'ShipInitializationCommand', 10)
    note('guest', 'left the match')
    ready('guest', 'at home')
    fly(main, 6500, 3300)                                          # into the others
    G.until(p, 'main', 'KillScreenPostCommand', 90)
    note('main', 'destroyed')
    main.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 8})
    G.until(p, 'main', 'ShipInitializationCommand', 6)
    # OpenOrbit writes the status before the client has loaded the map again, LibreOrbit after
    ready('main', 'back in the match')
    p.steps[-1][1].sort(key=str)
    fly(main, 6500, 3300)
    G.until(p, 'main', 'KillScreenPostCommand', 90)
    note('main', 'destroyed again')
    G.until(p, 'main', 'KillScreenUpdateCommand', 10)
    note('main', 'the time ran out')
    main.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 1})
    G.until(p, 'main', 'ShipInitializationCommand', 8)
    note('main', 'repaired at home')
    ready('main', 'at home')
    if os.environ.get('MODE_DUMP'):
        for who, c in p.clients.items():
            print(p.r.kind, who, *getattr(c, 'queue', []), sep='\n   ')
    ask('main', 'TeamDeathMatchOverviewInitRequest', 'the lobby after the match')


def side(kind, *a):
    steps = A.run_side(shorten, kind, *a, file='extra_events.json')
    same = lambda l: re.sub(r'match (ready )?\d( v \d+)?', 'match', l)
    steps[-1] = (steps[-1][0], sorted(same(l) for l in steps[-1][1] if not re.search(r'TDM: (?!player).* destroyed', l)))
    steps = [s for s in steps if s[0] != 'clans.json']                # the bots' clans
    for name, d in steps:
        if name.startswith('save of'):
            for k in ('dailyRank', 'clanId'):
                d['pilot'].pop(k, None)
            (d.get('clan') or {}).pop('id', None)
    if os.environ.get('MODE_DUMP'):                                # to read what both sides received
        json.dump(steps, open('%s.%s' % (os.environ['MODE_DUMP'], kind), 'w'), indent=1)
    return steps


C.side = side
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
