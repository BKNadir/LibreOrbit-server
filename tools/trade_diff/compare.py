"""Compares the ore trade and the instant repair on both servers with the three pilots of clan_diff: main at the refinery of 1-1, the extra
save at the trader of 5-2, the guest in space with an HM-7 and the P.E.T.'s cargo trader.

Usage (Linux): python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('clans', os.path.join(HERE, '..', 'clan_diff', 'compare.py'))
C = importlib.util.module_from_spec(spec)
spec.loader.exec_module(C)

C.FILE = os.path.abspath(__file__)
C.SHOWN = re.compile(r'Ore|^Pet(Block|Buff|Trade|Gear|Deact|Init)|^InventoryItem|^Hitpoint|^Quest|^MapAsset|^ShipRemove')
C.TEXT = re.compile(r'^0\|(LM\|ST|A\|STM|A\|HL|UI)\|')
C.LOGGED = r'panic|Traceback|error|sale|sold|Palladium|repair|trade|trader|Trade'
C.WHERE = [(1900, 1200), None, (10000, 6000)]         # main, extra save, guest
C.RANDOM += ('petId', 'itemId')
HM7 = 'equipment_extra_hmd-07'


def ores(p, n):
    p['ores'] = [{'_': 'OreCountModule', 'oreType': {'_': 'OreTypeModule', 'typeValue': t}, 'count': n} for t in (0, 1, 2, 4, 5, 6, 7, 8)]


def setup(main, extra, guest):
    sys.path.insert(0, os.path.join(os.path.abspath(sys.argv[1]), 'server'))
    import map_layout
    (x, y), _ = map_layout.structure_asset(92)
    extra['position'].update(mapId=92, x=int(x), y=int(y))
    for p in (main, extra, guest):
        ores(p, 100)
        p['pilot']['premium'] = False
        p.pop('extra_uses', None)
    for p in (main, extra):
        p['gates'] = {'energy': 0, 'multiplier': 0, 'spin': 1, 'log_disk': 0, 'voucher': 15, 'gates': {}}
    main['ship']['hitPoints'] = 1000
    ship = next(s for s in guest['ships'] if s['id'] == guest['active_ship']) if isinstance(guest['ships'], list) else guest['ships'][str(guest['active_ship'])]
    guest['items'].update({'990001': HM7, '990002': 'equipment_petgear_g-tra1'})
    guest['extra_uses'] = {HM7: 2}
    guest['pet'] = {'uid': 7001, 'name': 'P', 'level': 5, 'ep': 0, 'hp': 50000, 'shield': 0, 'fuel': 1000, 'destroyed': False, 'gear': 1,
                    'slot': {'lasers': 1, 'generators': 1, 'gears': 3, 'protocols': 1, 'heat': 0}, 'heat': 0.0, 'hp_upgrade': 0}
    for c in ('1', '2'):
        ship.setdefault('pet_config', {}).setdefault(c, {})['gears'] = [990002]


C.SETUP = setup
C.SLOW = ('PetGearActivationRequest', 'MoveRequest')      # a move back within the second would not be counted
C.WHERE[1] = (0, 0)


def script(p, uids):
    do = p.do
    sell = lambda who, note, t, n: do(who, 'TradeSellOreRequest', note, toSell={'_': 'OreCountModule', 'oreType': {'_': 'OreTypeModule', 'typeValue': t}, 'count': n})
    gear = lambda t, note: do('guest', 'PetGearActivationRequest', note, gearTypeToActivate={'_': 'PetGearTypeModule', 'typeValue': t}, optParam=0)
    move = lambda who, x, y, tx, ty: do(who, 'MoveRequest', '', positionX=x, positionY=y, targetX=tx, targetY=ty)
    for who in ('main', 'extra', 'guest'):
        do(who, 'TradeRequest', 'prices')
    for who in ('main', 'extra'):
        for t in (0, 1, 2, 4, 5, 6, 7):
            sell(who, 'ore %d' % t, t, 3 + t)
        for note, t, n in (('too much', 0, 1000), ('none', 0, 0), ('unknown', 77, 1), ('xenomit', 3, 1), ('all', 0, 97)):
            sell(who, note, t, n)
        sell(who, 'palladium', 8, 50)
        do(who, 'LegacyModule', 'palladium', message='XCP|16')
        do(who, 'LegacyModule', 'too little', message='XCP|14')
    do('main', 'InstantRepairRequest', 'unknown station', repairAssetId=5)
    ids = [a for a, tip in ASSETS.items() if tip == 53]
    for note in ('', 'full'):
        do('main', 'InstantRepairRequest', note, repairAssetId=ids[0] if ids else 0)
    move('main', 1900, 1200, 1950, 1250)
    move('main', 1950, 1250, 1900, 1200)
    for x, y, tx, ty in ((1900, 1200, 2000, 2700), (2000, 2700, 2700, 2000)):       # the quest giver, the hangar
        move('main', x, y, tx, ty)
        time.sleep(4.5)
        p.settle()
        p.steps.append(('arrived', p.mask({'main': list(p.clients['main'].got)})))
    time.sleep(1.2)
    p.settle()
    p.steps.append(('distance flown', dict(p.clients['main'].flown)))
    # the trade drone: two sales
    do('guest', 'MenuActionRequest', 'HM-7', menuItemId=HM7, actionType=1, barId=0)
    for note in ('HM-7', 'the last', 'spent'):
        sell('guest', note, 1, 5)
    do('guest', 'TradeRequest', 'spent')
    # the P.E.T.
    gear(8, 'cargo trader')
    sell('guest', 'P.E.T.', 1, 5)
    sell('guest', 'the fuel is paid', 2, 5)
    do('guest', 'TradeRequest', 'P.E.T.')
    gear(2, 'another gear')
    gear(8, 'locked')
    sell('guest', 'locked', 1, 5)


def keep(self, name, f):
    if name == 'PetBuffCommand' and f['addingParameters']:      # seconds left
        f['addingParameters'] = ['<%d' % (10 * -(-f['addingParameters'][0] // 10))]
    if name == 'QuestConditionUpdateCommand' and f['questConditionId'] in FLOWN:      # counted once a second: only the total can be compared
        self.__dict__.setdefault('flown', {})[f['questConditionId']] = f['state']['currentValue']
        return True
    return name == 'ShipRemoveCommand' and not 160000000 <= f['userId'] < 170000000      # only the P.E.T.s


read = C.P.messages


def messages(payload, known):
    """Notes the station's objects: their ids are needed for the repair."""
    for m in read(payload, known):
        if m[1] == 'AssetCreateCommand':
            ASSETS[m[2]['assetId']] = m[2]['type']['typeValue']
        yield m


ASSETS, FLOWN = {}, (70409301, 70003601)
C.P.messages, C.Client.keep, C.SCRIPT = messages, keep, script

if __name__ == '__main__':
    sys.exit(C.main())
