"""Compares Sector Control (sector_control.py) on both servers with the pilots of clan_diff and a pack of bots: main reads the lobby, queues, refuses
a match, takes the next one, is burnt outside of the start area in the countdown, flies to a control point, is destroyed, comes back for free, is
destroyed again and lets the time run out; the guest leaves the standby, then leaves a match through the door; the extra save's level is too low.
Short phases in a copy of the data (about 3 minutes). Who fights where is random: the tickets, the rosters and the progress are left out.

Usage (Linux): python3 -I sector_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, json, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('deathmatch', os.path.join(HERE, 'deathmatch_compare.py'))
D = importlib.util.module_from_spec(spec)
spec.loader.exec_module(D)
A, G, C = D.A, D.G, D.C

C.FILE = os.path.abspath(__file__)
D.PLAYED = C.F.EVENT = 'sector_control'
C.SHOWN = re.compile(r'^SectorControl|^MapAdd|^WindowItem|^KillScreen|^ShipInitialization|^ShipCreate|^MapAssetActionAvailable|^AssetCreate|^AttackHit')
C.TEXT = re.compile(r'^0\|A\|C?STM\|(msg_sector|friendly)')
C.LOGGED = r'panic|SC:'                          # OpenOrbit's bots raise KeyError 'last' in abilities.tick
MAPS = (201, 202)
BASE = 158900000


def shorten(d):
    d['sector_control'].update(team_target=6, start_sec=14, respawn_sec=6, end_sec=4, queue_fill_sec=[0.3, 0.6], fill_wait_sec=4)


def setup(main, extra, guest):
    D.setup(main, extra, guest)
    for d in (main, extra, guest):
        d['sc'] = {}


def keep(self, name, f):
    if name == 'AssetCreateCommand':
        if f['type']['typeValue'] not in (42, 40) or f['assetId'] < BASE:
            return True
        self.__dict__.setdefault('assets', {})[f['type']['typeValue']] = (f['posX'], f['posY'])
    if name == 'AttackHitCommand':
        return True
    if name.startswith('MapAdd') and not str(f.get('poiId')).startswith('sc_'):
        return True
    if name == 'WindowItemCommand' and f.get('itemId') != 'sectorcontrol':
        return True
    if name.startswith('MapAsset') and f['mapAssetId'] < BASE:
        return True
    if name == 'ShipCreateCommand':
        self.__dict__.setdefault('foes', {})[f['userId']] = (f['factionId'], f.get('npc'))
        return True
    if name == 'ShipInitializationCommand':
        self.at = (f['x'], f['y'])
        self.map = f['mapId']
        self.__dict__.setdefault('foes', {}).clear()
        for k in [k for k in f if k not in ('mapId', 'factionId')]:
            f.pop(k)
        home = {'main': (1300, 1100), 'guest': (9200, 1100)}.get(self.who if hasattr(self, 'who') else '', self.at)
        f['near its start area'] = self.map not in MAPS or abs(self.at[0] - home[0]) <= 301
    if name == 'SectorControlMatchOverviewCommand':
        self.lobby = f
    return False


def loose(n, f):
    """The shape of a message whose numbers depend on the bots."""
    if n == 'SectorControlCaptureParticipationCommand':
        return dict(f)
    f = D.loose(f)
    if n == 'SectorControlSectorStateCommand':
        f.update(sectorId='a sector', captureProgress='n', actionType='n', invaders='some')
    if n == 'SectorControlMatchStateInfoCommand':
        f['bonusInformation'] = 'n'
    if n == 'MapAddControlPOIZoneCommand':
        f.update(captureProgress='n', captured='n')
    return f


def script(p, uids):
    main, guest, extra = (p.clients[w] for w in ('main', 'guest', 'extra'))
    for w, c in p.clients.items():
        c.who = w

    def note(who, what):
        """Each kind of message once, in the order they came."""
        out, seen = [], set()
        for n, f in p.clients[who].got:
            f = loose(n, f) if n.startswith(('SectorControl', 'MapAdd')) else dict(f)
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
        """This match, or the other one while the bots play it."""
        ask(who, 'SectorControlMatchOverviewRequest', 'the lobby before a match')
        rows = p.clients[who].lobby['overviewModules']
        return sorted(rows, key=lambda r: (r['matchState'], r['matchId'] != wanted))[0]['matchId']

    def ready(who, what, sec=1.2):
        p.clients[who].send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
        p.settle(sec)
        note(who, what)

    p.steps.append(('the beacons', [dict(getattr(p.clients[w], 'assets', {})) for w in ('main', 'guest', 'extra')]))
    note('main', 'on X-1')
    x, y = main.assets[42]
    fly(main, x + 100, y)
    G.until(p, 'main', 'MapAssetActionAvailableCommand', 40)
    note('main', 'near the beacon')
    ask('main', 'SectorControlMatchOverviewRequest', 'the lobby')
    for i in (1, 2, 5):
        ask('main', 'SectorControlMatchDetailRequest', 'match %d' % i, matchId=i)
    ask('main', 'SectorControlMatchJoinRequest', 'an unknown match', matchId=5)
    ask('extra', 'SectorControlMatchOverviewRequest', 'level 5')
    ask('extra', 'SectorControlMatchJoinRequest', 'level 5, a match', matchId=1)
    ask('guest', 'SectorControlMatchJoinRequest', 'on standby', matchId=free('guest', 1))
    ask('guest', 'SectorControlMatchLeaveQueueRequest', 'out of the standby')
    wanted = free('main', 1)
    main.got.clear()
    main.send('SectorControlMatchJoinRequest', matchId=wanted)
    G.until(p, 'main', 'SectorControlDraftConfirmationCommand', 40)
    note('main', 'a match is ready')
    ask('main', 'SectorControlDraftConfirmationRequest', 'refused', accepted=False)
    for who, c in (('main', main), ('guest', guest)):
        wanted = free(who, 1 if who == 'main' else 2)
        c.got.clear()
        c.send('SectorControlMatchJoinRequest', matchId=wanted)
        G.until(p, who, 'SectorControlDraftConfirmationCommand', 40)
        note(who, 'the next match is ready')
        c.send('SectorControlDraftConfirmationRequest', accepted=True)
        G.until(p, who, 'ShipInitializationCommand', 10)
        note(who, 'on its map')
        ready(who, 'the countdown')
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
            fly(main, 1300, 2400)
            p.settle(8)
            note('main', 'outside of the start area')
            p.steps[-1][1].sort(key=str)                           # the countdown's words come at any moment among the others
    guest.send('SectorControlMatchExitRequest')
    G.until(p, 'guest', 'ShipInitializationCommand', 10)
    note('guest', 'left the match')
    ready('guest', 'at home')
    fly(main, 3100, 3900)                                          # a control point
    G.until(p, 'main', 'SectorControlCaptureParticipationCommand', 40)
    main.got[:] = [m for m in main.got if m[0] == 'SectorControlCaptureParticipationCommand']
    note('main', 'at a control point')
    fly(main, 5250, 3300)                                          # into the others
    G.until(p, 'main', 'KillScreenPostCommand', 150)
    main.got[:] = [m for m in main.got if m[0].startswith('KillScreen')]
    note('main', 'destroyed')
    main.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 4})
    G.until(p, 'main', 'ShipInitializationCommand', 6)
    ready('main', 'back in the match', 3.5)
    p.steps[-1][1].sort(key=str)
    fly(main, 5250, 3300)
    G.until(p, 'main', 'KillScreenPostCommand', 150)
    main.got.clear()
    G.until(p, 'main', 'KillScreenUpdateCommand', 10)
    main.got[:] = [m for m in main.got if m[0].startswith('KillScreen')]
    note('main', 'destroyed again, the time ran out')
    main.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 1})
    G.until(p, 'main', 'ShipInitializationCommand', 8)
    main.got[:] = [m for m in main.got if not m[0].startswith('SectorControl')]
    note('main', 'repaired at home')
    ready('main', 'at home')
    ask('main', 'SectorControlMatchOverviewRequest', 'the lobby after the match')


def side(kind, *a):
    steps = A.run_side(shorten, kind, *a, file='extra_events.json')
    # captures and companies out depend on the bots
    same = lambda l: re.sub(r'match (ready )?(\d|\{.*\})', 'match', l)
    steps[-1] = (steps[-1][0], sorted(same(l) for l in steps[-1][1] if not re.search(r'SC: (sc_sector|\w+ is out)', l)))
    steps = [s for s in steps if s[0] != 'clans.json']                # the bots' clans
    for name, d in steps:
        if name.startswith('save of'):
            for k in ('dailyRank', 'clanId'):
                d['pilot'].pop(k, None)
            for k in ('id', 'applications'):                       # the bots that ask to join: not ported yet
                (d.get('clan') or {}).pop(k, None)
            if d.get('clan'):                                          # and their clans
                d['clan'].pop('version', None)
                d['clan'] = json.loads(re.sub(r'"rank_no": \d+', '"rank_no": 0', json.dumps(d['clan'])))
            (d.get('sc') or {}).pop('matches', None)
    if os.environ.get('MODE_DUMP'):                                # to read what both sides received
        json.dump(steps, open('%s.%s' % (os.environ['MODE_DUMP'], kind), 'w'), indent=1)
    return steps


C.side = side
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
