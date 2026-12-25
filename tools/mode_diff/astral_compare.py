"""Compares Astral Ascension (astral.py) on both servers with the pilots of clan_diff: main opens the portal with the CPU, rents a ship, clears
a rift, goes on, chooses a weapon and is destroyed in the third rift; the guest clears a rift, leaves with their own ship and comes back.
The rifts are shortened in a copy of the data (about 110 s).

Usage (Linux): python3 -I astral_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.SHOWN = re.compile(r'^MessageCommand|^RogueLite|^KillScreen|^Jump[Gg]ate|^JumpInit|^JumpTo|^ShipInitialization|^ShipCreate|^ShipDestroyed|^AttributeShip')
C.TEXT = re.compile(r'^0\|LM\|ST\|(?!URI\||EP\||HON\||CRE\||LOT\|resource_booty-key-astral)|^0\|A\|STM')
C.LOGGED = r'panic|Traceback|error|Astral|jump started|ship changed|repair|respawn|windowed|gate CPU'
C.RANDOM += ('itemId', 'item')
CPU = 'ammunition_ggportal_astral-cpu'


def shorten(d):
    """One alien in every rift, two equal portals, no chance in the rewards."""
    a = d['astral']
    d['kinds']['pm_petraider'].update(hp=100, shield=0, damage=0, speed=400)
    d['kinds']['pm_saturndefcom'].update(hp=10 ** 8, damage=10 ** 6, speed=400)
    for k in ('pm_petraider', 'pm_saturndefcom'):
        d['kinds'][k].pop('behavior', None)
    for r in a['rifts']:
        tip = 'pm_petraider' if int(r['name']) < 3 else 'pm_saturndefcom'
        r['sets'] = [[dict(name='1', groups=[[[tip, 1]]])]]
    weapon = dict(a['gate_kinds'][0], frenzied=None)
    a['gate_kinds'] = [weapon, dict(weapon)]
    a['pool']['weapon'] = [[l, 8, 8] for l, lo, hi in a['pool']['weapon'][-3:]]


def setup(main, extra, guest):
    for d in (main, extra, guest):
        d['pilot']['level'] = 20
        d['pve'] = {'astral': {'runs': [700, 600, 500, 400]}}
        home = {1: 1, 2: 5, 3: 9}[d['pilot']['factionId']]
        d['position'].update(mapId=home, x=10500, y=6750 + 1200)
    main['ammunition'][CPU] = 2
    guest['pve']['astral']['gate'] = True


def keep(self, name, f):
    self.who = getattr(self, 'who', '')
    if name == 'AttributeShipSpeedUpdateCommand':
        return self.who != 'main'
    if name == 'ShipInitializationCommand':
        self.at = (f['x'], f['y'])
        self.look = f['typeId']
        self.got.append(('the ship', dict(look=f['typeId'], speed=f['speed'], cargo=f.get('cargoSpaceMax'))))
    if name == 'RogueLiteInfoCommand':
        f['cpuInfo']['keys'] = 0                               # drawn at the end of a run
    if name == 'RogueLiteRankEventInfoCommand':
        i = f['rankInfoCommand']
        for r in i['topRankers'] + [i['myRank']]:
            r['lastUpdateTime'] = bool(r['lastUpdateTime'])
    if name == 'RogueLiteSelectRewardCommand':
        f['content'].sort(key=lambda x: x['lootId'])
    if name == 'RogueLiteInventoryCommand':
        self.items = [x['itemId'] for x in f['equipments'] + f['inventory']]
    if name == 'ShipCreateCommand' and f.get('npc'):
        self.__dict__.setdefault('foes', {})[f['userId']] = f['userName']
        return f['userName'] not in ('-=[ Raider ]=-',)
    return A.keep(self, name, f)


def script(p, uids):
    main, guest = p.clients['main'], p.clients['guest']
    for who, c in p.clients.items():
        c.who = who
        c.got.clear()
        c.foes = {}

    def arrive(who, note, wait=8):
        c = p.clients[who]
        G.until(p, who, 'ShipInitializationCommand', wait)
        c.foes.clear()
        c.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
        p.settle(1.6)
        G.note(p, note, who)

    def shoot(*pilots):
        for c in pilots:
            if c.foes:
                t = sorted(c.foes)[0]
                if getattr(c, 'aim', (0, 0))[0] != t or time.time() > c.aim[1] + 2:
                    c.aim = (t, time.time())
                    c.send('ShipSelectRequest', targetId=t)
                    c.send('AttackLaserRequest', targetId=t)

    def fly(c, to, sec):
        c.got.clear()
        c.send('MoveRequest', targetX=to[0], targetY=to[1], positionX=c.at[0], positionY=c.at[1])
        return time.time() + sec

    cleared = lambda c: any(n == 'RogueLiteInfoCommand' and f['isAtGate'] for n, f in c.got)

    def clear(sec, *who):
        end = time.time() + sec
        while time.time() < end and not all(cleared(p.clients[w]) for w in who):
            shoot(*(p.clients[w] for w in who))
            p.settle(0.4)
        p.settle(1)
        for w in who:
            G.note(p, 'the rift is cleared', w)

    p.do('main', 'JumpRequest', 'no portal yet')
    p.do('main', 'MenuActionRequest', 'the CPU', menuItemId=CPU, actionType=1, barId=0)
    p.do('main', 'MenuActionRequest', 'the CPU again', menuItemId=CPU, actionType=1, barId=0)
    p.do('main', 'JumpRequest', 'the ships')
    p.do('main', 'RogueLiteSelectShipRequest', 'an unknown one', loadoutId='rl_none')
    main.got.clear()
    main.send('RogueLiteSelectShipRequest', loadoutId='rl_sentinel')
    arrive('main', 'the first rift')
    guest.got.clear()
    guest.send('RogueLiteSelectShipRequest', loadoutId='rl_zephyr')
    arrive('guest', 'the first rift')
    clear(40, 'main', 'guest')
    p.do('main', 'RogueLiteChangeEquipmentRequest', 'a laser out', modifiedItemIds=main.items[:1])
    p.do('main', 'RogueLiteChangeEquipmentRequest', 'and in', modifiedItemIds=main.items[-1:])
    p.do('main', 'RogueLiteSelectRewardRequest', 'nothing to choose', lootId='equipment_weapon_laser_lf-4')
    a, b = fly(main, main.portals[154900010], 9), fly(guest, guest.portals[154900050], 9)
    p.settle(max(a, b) - time.time())
    main.send('JumpRequest')
    arrive('main', 'the second rift')
    guest.got.clear()
    guest.send('JumpRequest')
    arrive('guest', 'home with their own ship')
    end = fly(guest, (10500, 7950), 32)
    while time.time() < end - 12 and not any(n == 'RogueLiteSelectRewardCommand' for n, f in main.got):
        shoot(main)
        p.settle(0.4)
    p.settle(1)
    G.note(p, 'a weapon to choose', 'main')
    p.do('main', 'RogueLiteSelectRewardRequest', 'the LF-4', lootId='equipment_weapon_laser_lf-4')
    e2 = fly(main, main.portals[154900011], 9)
    p.settle(e2 - time.time())
    main.send('JumpRequest')
    arrive('main', 'the third rift')
    p.settle(max(0.1, end - time.time()))
    guest.got.clear()
    guest.send('JumpRequest')
    arrive('guest', 'back in the cleared rift')
    G.until(p, 'main', 'KillScreenPostCommand', 25)
    G.note(p, 'the run is over', 'main')
    main.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 1})
    arrive('main', 'home again', 10)


C.side = lambda kind, *a: A.run_side(shorten, kind, *a)
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
