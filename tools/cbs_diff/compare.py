"""Compares the Clan Battle Stations (cbs.py) on both servers with the three pilots of clan_diff, on the shared asteroids: the extra save fits its
modules (every refusal), builds the station of 1-3 with the guest's help, stops the deflector, repairs; the guest leaves the clan and shoots at the
station; main destroys a rival clan's station on 1-4 under its fire; then the hangar's repair, the clan tab, the history and the end of the clan
(about 100 s). The clock of both servers is set outside the prime time; `--prime` sets it inside and compares an alien raid on the extra save's
station instead (about 110 s): who comes, who hits whom and how hard.

Usage (Linux): python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose] [--prime]
"""
import importlib.util, json, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('gates', os.path.join(HERE, '..', 'gate_diff', 'compare.py'))
G = importlib.util.module_from_spec(spec)
spec.loader.exec_module(G)
C = G.C

PRIME = '--prime' in sys.argv or bool(os.environ.get('CBS_PRIME'))          # the sides do not get the option
if '--side=' not in sys.argv[-1]:
    ahead = (19 if PRIME else 12) - time.gmtime().tm_hour
    os.environ.update(CBS_PRIME='1' if PRIME else '')
    os.environ['TZ'] = 'LOC%+d' % -(ahead - 24 if ahead > 12 else ahead)
C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'none'
C.SHOWN = re.compile(r'Clan|^Apply|^CompanyHier|BattleStation|^AsteroidProgress|^AvailableModules|^Asset(?!Type)|^AttackHit|^AttackMissed|^AttackAbort|^AttackLaserRun|^AttackRange'
                     r'|^ShipSelection|^StarmapStation|^VisualModifier|^MapAsset|^OutOfBattle|^ShipDestroyed|^UridiumUpdate|^KillScreenPost|^BeaconCommand'
                     r'|^HangarShipRepair|^OreTradeInfo')
C.TEXT = re.compile(r'^0\|(LM\|ST|A\|STM|n\|MSG)')
C.LOGGED = r'panic|Traceback|error|CBS|clan'
G.SET.clear()
G.SET.update(npc_count=0, cbs_instant=True, cbs_damage=0.1, npc_damage=0.1)
ARIES, BALZAR = (10624, 2443), (4473, 9214)
BASE, ITEM = 157000000, 157500000
MINE = ['hulm-1', 'defm-1', 'repm-1', 'ltm-lr', 'ltm-mr', 'ltm-hr', 'ram-la', 'honm-1', 'dmgm-1']
HP = {'hulm-1': 5850000, 'defm-1': 1040000, 'repm-1': 1040000, 'honm-1': 1040000, 'dmgm-1': 1040000, 'xpm-1': 1040000}
CLAN = 100001        # before any drawn id


def record(loot, hp=None, **more):
    full = HP.get(loot, 1560000)
    hp = full if hp is None else hp
    return dict(loot='module_' + loot, level=0, hp=hp, shield=int(hp * 0.8), **more)


def modules(d, loots):
    own = {str(ITEM + i + 1): record(l) for i, l in enumerate(loots)}
    d['cbs'] = {'modules': own, 'asteroids': {}, 'daily': [], 'stats': {}, 'order': len(own)}


def setup(main, extra, guest):
    now = time.time()
    for d in (main, extra, guest):
        d['other_items'] = {}
        d['pilot'].update(factionId=1, uridium=20000)
    modules(main, [])
    extra['clan']['id'] = CLAN
    slots = {'0': ('hulm-1', 60), '1': ('defm-1', None), '2': ('ltm-lr', 60), '3': ('ltm-mr', None), '4': ('ram-la', None)}
    slots = {s: record(l, hp, maximum=HP.get(l, 1560000)) for s, (l, hp) in slots.items()}
    main['cbs']['asteroids'] = {'2': {
        'state': 'built', 'owner': 'rival', 'rival': 'Iron Veil', 'rival_progress': 1.0, 'rival_speed': 0.0001, 'rival_company': 2,
        'rival_last': now, 'slots': slots, 'founded': now - 9000, 'attack_at': now + 9000,
        'deflector': {'on': False, 'closed_until': now + 9000}, 'version': 3}}
    modules(extra, MINE + ['ltm-lr'])
    extra['cbs']['modules'][str(ITEM + 11)] = record('ltm-hr', 0)
    extra['cbs']['modules'][str(ITEM + 12)] = record('hulm-1')
    extra['cbs']['modules'][str(ITEM + 13)] = record('ltm-mr', 500000)
    extra['cbs']['order'] = 13
    extra['other_items'] = {'module_xpm-1': 1}
    modules(guest, [])
    guest['other_items'] = {'module_ltm-hr': 1, 'module_ram-ma': 1}
    main['position'].update(mapId=4, x=BALZAR[0] + 3000, y=BALZAR[1] - 1500)
    extra['position'].update(mapId=3, x=ARIES[0] + 200, y=ARIES[1] + 200)
    guest['position'].update(mapId=3, x=ARIES[0] + 3000, y=ARIES[1] + 1500)
    guest['cpu_hidden'] = False
    for d in (main, extra, guest):
        d['gates'] = {'energy': 5, 'multiplier': 0, 'spin': 1, 'log_disk': 0, 'voucher': 0, 'gates': {}}
        d['ships'][d['active_ship']].pop('position', None)


VAGUE = ('hitpoints', 'hitpointsNow', 'currentShield', 'currentHitpoints', 'shield', 'nanoHull')


def rough(x):
    """The hull of a module that is being shot or repaired depends on the moment."""
    if isinstance(x, dict):
        return {k: (v > 0 if k in VAGUE and isinstance(v, (int, float)) else '-' if re.search(r'[sS]econds?|[tT]imestamp|[tT]ime$|[mM]inutesLeft|Date', k) and 'Min' not in k
                    else rough(v)) for k, v in x.items()}
    return [rough(v) for v in x] if isinstance(x, (list, tuple)) else x


def keep(self, name, f):
    if PRIME and name in ('ShipCreateCommand', 'AttackHitCommand', 'AttackLaserRunCommand', 'ShipDestroyedCommand', 'MoveCommand', 'AttackMissedCommand',
                          'AttackAbortLaserCommand'):
        self.__dict__.setdefault('raw', []).append((time.time(), name, dict(f)))
        return True
    for k, v in list(f.items()):
        f[k] = rough(v) if isinstance(v, (dict, list)) else rough({k: v})[k]
    if name in ('AttackHitCommand', 'HitpointInfoCommand', 'AttributeShieldUpdateCommand'):
        self.__dict__.setdefault('hits', set()).add((f.get('attackerId'), f.get('victimId'), f['attackType']['attackTypeValue'], f['skilled']))
        return True
    if name in ('AttackMissedCommand', 'AttackLaserRunCommand'):
        return True
    if name == 'AssetCreateCommand' and not BASE <= f.get('assetId', 0) < ITEM:
        return True
    return name == 'LegacyModule' and 'LOS' in f.get('message', '')


def script(p, uids):
    main, guest, extra = (p.clients[w] for w in ('main', 'guest', 'extra'))
    for who, c in p.clients.items():
        c.who = who

    def seen(who, note, sec=0.3, once=False):
        p.settle(sec)
        G.note(p, note, who)
        if once:
            # the repair robot comes and goes with the hits
            p.steps[-1] = (p.steps[-1][0], [m for m in p.steps[-1][1] if m[0] != 'BeaconCommand'])
            texts = sorted({json.dumps(m, sort_keys=True) for m in p.steps[-1][1]})
            p.steps[-1] = (p.steps[-1][0], [json.loads(t) for t in texts])

    def ask(who, name, note, /, **f):
        """Only the pilot who asks: the others hear of it at their own next second."""
        c = p.clients[who]
        c.got.clear()
        c.send(name, **f)
        p.settle(0.5)
        G.note(p, name + ' ' + note, who)

    aries = dict(battleStationId=1)
    p.settle(3)
    for who in p.clients:
        seen(who, 'after the login')
    ask('extra', 'MapAssetActivationRequest', 'the asteroid', mapAssetId=BASE + 100)
    ask('extra', 'MapAssetActivationRequest', 'one that is far away', mapAssetId=BASE + 200)
    ask('guest', 'EquipModuleRequest', 'without a clan', itemId=ITEM + 1, slotId=2, **aries)
    p.do('main', 'FoundClanRequest', 'a clan', clanTag='ALP', clanName='Alpha')
    ask('main', 'EquipModuleRequest', 'out of range', itemId=ITEM + 1, slotId=2, **aries)
    fit = lambda note, item, slot, **f: ask('extra', 'EquipModuleRequest', note, itemId=item if item > 99 else ITEM + item, slotId=slot, **dict(aries, **f))
    fit('an unknown asteroid', 1, 0, battleStationId=99)
    fit('an unknown module', 77, 0)
    fit('the Hull outside', 1, 4)
    fit('a laser inside', 4, 0)
    fit('the Deflector as the Hull', 2, 0)
    fit('a slot that does not exist', 4, 10)
    fit('a broken module', 11, 4)
    for i, slot in enumerate((0, 1, 2, 3, 4, 5, 6, 7)):
        fit('module %d' % (i + 1), i + 1, slot)
    fit('a taken slot', 9, 7)
    fit('another one in its place', 9, 7, replace=True)
    fit('the one that came back', 8, 8)
    ask('extra', 'BuildStationRequest', 'not finished', buildTimeInMinutes=5, **aries)
    p.do('extra', 'LoginInitClanRequest')
    n = p.do('guest', 'ApplyClanRequest', 'the clan of the extra save', clanId=CLAN, message='hello')['ApplyClanCommand'].get('applyId')
    p.do('extra', 'ApplyAcceptRequest', '', applyId=n)
    guest.send('MoveRequest', targetX=ARIES[0] + 300, targetY=ARIES[1] + 300, positionX=ARIES[0] + 3000, positionY=ARIES[1] + 1500)
    p.settle(16)
    seen('guest', 'at the asteroid')
    ask('guest', 'EquipModuleRequest', 'a member helps', itemId=ITEM + 1, slotId=9, **aries)
    ask('guest', 'BuildStationRequest', 'without the right', buildTimeInMinutes=5, **aries)
    ask('guest', 'UnequipModuleRequest', "someone else's module", itemId=ITEM + 1000001, **aries)
    p.settle(1.5)
    seen('extra', 'the member helped')
    ask('extra', 'BuildStationRequest', '', buildTimeInMinutes=5, **aries)
    p.settle(2.5)
    seen('extra', 'the station is built')
    seen('guest', 'the station is built')
    ask('extra', 'MapAssetActivationRequest', 'the station', mapAssetId=BASE + 100)
    ask('extra', 'BuildStationRequest', 'again', buildTimeInMinutes=5, **aries)
    ask('extra', 'TradeRequest', 'at the station')
    ask('extra', 'EmergencyRepairRequest', 'a laser', slotId=3, **aries)
    ask('extra', 'EmergencyRepairRequest', 'again', slotId=3, **aries)
    ask('extra', 'EmergencyRepairRequest', 'an empty slot', slotId=12, **aries)
    ask('guest', 'DeflectorShieldStatusChangeRequest', 'without the right', minutes=30, **aries)
    ask('guest', 'ShipSelectRequest', 'an own module', targetId=BASE + 103)
    ask('guest', 'AttackLaserRequest', 'an own module', targetId=BASE + 103)
    ask('extra', 'ClanBattleStationInfoRequest', '')
    ask('extra', 'BattleStationHistoryListRequest', '', startIndex=0)
    guest.got.clear()
    guest.send('LeaveClanRequest')
    p.settle(2)
    seen('extra', 'a member left')
    seen('guest', 'left the clan')
    ask('guest', 'ShipSelectRequest', "another clan's module", targetId=BASE + 103)
    ask('guest', 'AttackLaserRequest', 'under the deflector', targetId=BASE + 103)
    ask('extra', 'DeflectorShieldStatusChangeRequest', 'off', minutes=30, **aries)
    ask('extra', 'DeflectorShieldStatusChangeRequest', 'off again', minutes=30, **aries)
    p.settle(1.5)
    seen('guest', 'the deflector is off')
    guest.hits = set()
    guest.send('AttackLaserRequest', targetId=BASE + 103)
    p.settle(6)
    guest.send('AttackAbortLaserRequest')
    seen('guest', 'shots at the station', 1, True)
    p.steps.append(('guest: who hit whom', sorted(p.mask(list(guest.hits)), key=str)))
    seen('extra', 'the station attacked', 1, True)

    def near(note, dx):
        main.send('MoveRequest', targetX=BALZAR[0] + dx, targetY=BALZAR[1] - 100, positionX=BALZAR[0] + 3000, positionY=BALZAR[1] - 1500)
        p.settle(16)
        seen('main', note, 0.3, True)
    main.got.clear()
    near('near the rival', 300)
    ask('main', 'ShipSelectRequest', 'a rival module', targetId=BASE + 202)
    main.hits = set()
    ask('main', 'EquipModuleRequest', "in the rival's station", itemId=ITEM + 1, slotId=2, battleStationId=2)
    main.send('AttackLaserRequest', targetId=BASE + 202)
    G.until(p, 'main', 'AttackAbortLaserCommand', 20)
    seen('main', 'a rival module destroyed', 1, True)
    main.send('ShipSelectRequest', targetId=BASE + 200)
    main.send('AttackLaserRequest', targetId=BASE + 200)
    G.until(p, 'main', 'StarmapStationCommand', 30)
    seen('main', 'the rival station destroyed', 1, True)
    p.steps.append(('main: hits', sorted({(a == uids['main'], v if v < ITEM and v > BASE else 'ship') for a, v, k, s in main.hits}, key=str)))
    ask('extra', 'HangarShipRepairModuleRequest', 'a damaged module', itemId=ITEM + 13)
    ask('extra', 'HangarShipRepairModuleRequest', 'again', itemId=ITEM + 13)
    ask('extra', 'HangarShipRepairModuleRequest', 'unknown', itemId=ITEM + 99)
    ask('extra', 'UnequipModuleRequest', 'unknown', itemId=ITEM + 99, **aries)
    ask('extra', 'UnequipModuleRequest', 'a booster', itemId=ITEM + 1000009, **aries)
    ask('extra', 'BattleStationHistoryListRequest', 'after the fight', startIndex=0)
    p.settle(1.2)                  # the guest hears of the booster at its own next second
    guest.got.clear()
    p.do('extra', 'CompanyHierarchyRequest')
    ask('extra', 'DeleteClanRequest', 'the station goes')
    p.settle(1.5)
    seen('guest', "the clan's station is gone")
    ask('extra', 'MapAssetActivationRequest', 'the empty asteroid', mapAssetId=BASE + 100)


def alone(main, extra, guest):
    """A raid fights in one pilot's world: nobody else on the map. The pilot looks at a laser, whose hits it is then shown."""
    setup(main, extra, guest)
    guest['position'].update(mapId=5)


def tail(steps):
    """The number of aliens is drawn."""
    name, lines = steps[-1]
    return steps[:-1] + [(name, [re.sub(r'raid \(\d+\)', 'raid', l) for l in lines])]


def raid(p, uids):
    extra = p.clients['extra']
    for who, c in p.clients.items():
        c.who = who
    p.settle(3)

    def ask(note, name, **f):
        extra.got.clear()
        extra.send(name, battleStationId=1, **f)
        p.settle(0.4)
        G.note(p, note, 'extra')
    p.mask(CLAN, 'clanId')
    for i, slot in enumerate((0, 1, 2, 3, 4, 5, 6, 7)):
        ask('module %d' % (i + 1), 'EquipModuleRequest', itemId=ITEM + i + 1, slotId=slot)
    ask('a second laser', 'EquipModuleRequest', itemId=ITEM + 10, slotId=8)
    ask('the experience booster', 'EquipModuleRequest', itemId=ITEM + 14, slotId=9)
    extra.got.clear()
    extra.send('BuildStationRequest', battleStationId=1, buildTimeInMinutes=5)
    p.settle(3)
    # whichever pilot's second it is builds the station: the structures may be announced twice
    kinds = sorted({n for n, f in extra.got if n not in ('BeaconCommand', 'LegacyModule')})
    p.steps.append(('built', kinds))
    extra.raw = []
    extra.send('DeflectorShieldStatusChangeRequest', battleStationId=1, minutes=30)
    p.settle(3)
    first = next((f['userId'] for t, n, f in extra.raw if n == 'ShipCreateCommand' and f.get('npc')), 0)
    extra.send('ShipSelectRequest', targetId=first)          # only the hits on the selected ship are shown
    p.settle(60)
    names = {n for n, f in extra.got}
    foes = {f['userId']: f['userName'] for t, n, f in extra.raw if n == 'ShipCreateCommand' and f.get('npc')}
    hits = [f for t, n, f in extra.raw if n == 'AttackHitCommand']
    ours = [f for f in hits if BASE < f['attackerId'] < ITEM and f['victimId'] in foes]
    mean = lambda l: sum(f['damage'] for f in l) / max(1, len(l))
    hp = {f['victimId']: f['victimHitpoints'] + f['victimShield'] + f['damage'] for f in reversed(ours)}
    facts = {
        'who comes': 6 <= len(foes) <= 12, 'looks': len(set(foes.values())) <= 2, 'kinds': sorted(set(foes.values()))[:1] and all(foes.values()),
        'messages': sorted(names), 'the weapons that fire': sorted({f['attackerId'] - BASE for t, n, f in extra.raw if n == 'AttackLaserRunCommand' and BASE < f['attackerId'] < ITEM}),
        'their hits': bool(ours) and all(f['skilled'] == (f['attackType']['attackTypeValue'] == 1) for f in ours),
        'only modules are hit': all(f['victimId'] in foes or BASE <= f['victimId'] < ITEM for f in hits),
        'aliens fire': any(n == 'AttackLaserRunCommand' and f['attackerId'] in foes for t, n, f in extra.raw),
        'some fall': any(n == 'ShipDestroyedCommand' and f['destroyedUserId'] in foes for t, n, f in extra.raw)}
    print(sys.argv[-1].split('=')[1].split('|')[0], len(foes), sorted(set(foes.values())), 'the strength of the raid %d' % (sum(hp.values()) / max(1, len(hp)) * len(foes)),
          'a hit %d' % mean(ours), 'hits', len(ours), 'shots %d of theirs' % sum(n == 'AttackLaserRunCommand' and f['attackerId'] in foes for t, n, f in extra.raw),
          'destroyed', sum(n == 'ShipDestroyedCommand' for t, n, f in extra.raw), flush=True)
    p.steps.append(('the raid', json.loads(json.dumps(facts))))


C.LOGGED = C.LOGGED.replace('|clan', '')
C.SETUP, C.SCRIPT, C.Client.keep = (alone, raid, keep) if PRIME else (setup, script, keep)
if PRIME:
    C.SHOWN = re.compile(C.SHOWN.pattern + '|^ShipCreate|^MoveCommand')
SIDE = C.side


def side(kind, *a):
    steps = SIDE(kind, *a)
    return tail(steps) if PRIME else steps


C.side = side

if __name__ == '__main__':
    sys.exit(C.main())
