"""Compares the change of ship on both servers with the three pilots of clan_diff: main at the station takes a ship left on the same map, gives it
another appearance, then takes one left on 1-2; the guest far from its station is refused in the hangar, warps a ship for a jump voucher, then
moves during a second warp; the extra save has no favourite ship, then a favourite and not enough uridium (about 70 s).

Usage (Linux): python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import copy, importlib.util, json, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, '..', 'mode_diff', 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'none'
C.SHOWN = re.compile(r'^HangarShip|^HangarList|^ShipWarp|^ShipInitialization|^EquipReady|^JumpTo|^Attribute|^UISlotBar|^CPUInit|^InventoryItem|^PetInit')
C.TEXT = re.compile(r'^0\|A\|(STM|JV|JCPU)|^0\|n\|INV')
C.LOGGED = r'panic|Traceback|error|ship changed|ship not changed|warp|cloak|map change|appearance'
G.SET.update(npc_count=0)


def add(d, sid, loot, **more):
    """Another ship, with empty configurations."""
    own = d['ships'][d['active_ship']]
    empty = {'laser': [], 'generators': [], 'extra': [], 'rocket': []}
    d['ships'][sid] = dict(copy.deepcopy(own), lootId=loot, hangarId=int(sid), configs={'1': empty, '2': copy.deepcopy(empty)}, **more)


def setup(main, extra, guest):
    for d in (main, extra, guest):
        d['other_items'] = {}
    add(main, '7001', 'ship_goliath', position={'mapId': 1, 'x': 5200, 'y': 4100}, hull={'hitPoints': 90000, 'nanoHull': 500})
    add(main, '7002', 'ship_vengeance', position={'mapId': 2, 'x': 9000, 'y': 6000})
    main['ships']['7001']['designs'] = ['ship_goliath_design_enforcer']
    main['position'].update(mapId=1, x=2000, y=2000)
    add(guest, '7003', 'ship_goliath', favorite=True, position={'mapId': 6, 'x': 3000, 'y': 3000})
    guest['position'].update(mapId=6, x=9000, y=6000)
    guest['other_items'] = {'resource_jumpvoucher': 1}
    guest['ships'][guest['active_ship']]['favorite'] = True
    guest['cpu_hidden'] = False
    extra['position'].update(mapId=3, x=9000, y=6000)
    extra['pilot']['uridium'] = 50
    add(extra, '7004', 'ship_goliath')
    C.Play.old = int(guest['active_ship'])


def keep(self, name, f):
    if name == 'ShipInitializationCommand':
        self.at = (f['x'], f['y'])
        f.pop('userId')
    return False


def script(p, uids):
    main, guest, extra = (p.clients[w] for w in ('main', 'guest', 'extra'))
    for who, c in p.clients.items():
        c.who = who
        c.got.clear()

    def ready(who, note):
        c = p.clients[who]
        c.got.clear()
        c.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
        p.settle(3)
        G.note(p, note, who)
        p.steps[-1][1].sort(key=lambda m: json.dumps(m, sort_keys=True))

    def hangar(who, sid, note):
        c = p.clients[who]
        c.got.clear()
        c.send('HangarShipActivateShipRequest', shipId=sid)
        p.settle(2)
        G.note(p, note, who)

    p.settle(6)                                                     # out of combat, the station's marker received
    main.got.clear()
    hangar('main', 9999, 'an unknown ship')
    hangar('main', 7001, 'a ship left on this map')
    ready('main', 'the map again')
    main.send('MoveRequest', targetX=2000, targetY=2000, positionX=5200, positionY=4100)
    p.settle(20)
    main.got.clear()
    main.send('HangarShipChangeShipModelRequest', shipId=7001, lootId='ship_goliath_design_enforcer')
    p.settle(1)
    G.note(p, 'another appearance', 'main')
    ready('main', 'the map after the appearance')
    p.settle(4)
    hangar('main', 7002, 'a ship left on 1-2')
    ready('main', 'on 1-2')
    hangar('main', 7001, 'away from the station')
    p.do('main', 'HangarListRequest', 'the ships')

    hangar('guest', 7003, 'away from the station')
    p.do('guest', 'UIButtonTriggerRequest', 'the warp window', itemId='ship_warp')
    p.do('guest', 'UIButtonTriggerRequest', 'the same notification again', itemId='ship_warp')
    guest.got.clear()
    guest.send('ShipWarpRequest', shipId=7003)
    p.settle(1)
    guest.send('ShipWarpRequest', shipId=7003)
    G.until(p, 'guest', 'ShipInitializationCommand', 14)
    G.note(p, 'warped with a voucher', 'guest')
    ready('guest', 'the map after the warp')
    guest.send('ShipWarpRequest', shipId=p.old)
    p.settle(1)
    guest.send('MoveRequest', targetX=9400, targetY=6000, positionX=9000, positionY=6000)
    G.until(p, 'guest', 'ShipWarpCanceledCommand', 14)
    G.note(p, 'moved during the warp', 'guest')

    p.do('extra', 'UIButtonTriggerRequest', 'the warp window without a favourite', itemId='ship_warp')
    p.do('extra', 'ShipWarpRequest', 'without a favourite', shipId=5)
    p.do('extra', 'HangarShipFavouriteRequest', 'a favourite', shipId=7004, favourite=True)
    p.do('extra', 'ShipWarpRequest', 'not enough uridium', shipId=7004)
    p.do('main', 'ShipWarpRequest', 'a ship that is not a favourite', shipId=7001)


C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep
C.side = lambda kind, *a: G.side(kind, *a)

if __name__ == '__main__':
    sys.exit(C.main())
