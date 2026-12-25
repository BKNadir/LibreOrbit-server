"""Compares the Eternal Black Light (ebl.py) on both servers with the three pilots of clan_diff: main opens the portal with the CPU, plays a
room to the checkpoint, takes a booster and goes on; the guest continues a run and is destroyed; the extra save comes back at a
checkpoint after leaving the game there. The waves are shortened in a copy of the data (about 90 s).

Usage (Linux): python3 -I ebl_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.SHOWN = re.compile(r'^MessageCommand|^EternalBlacklight|^KillScreen|^Jump[Gg]ate|^JumpInit|^JumpTo|^ShipInitialization|^AttributeShip|^HitpointInfo|^ShipCreate|^ShipDestroyed')
# the armory token is drawn; the last alien's money may come just before or after the checkpoint (its total is in the save)
C.TEXT = re.compile(r'^0\|LM\|ST\|(?!LOT\|resource_collectable_armory|EP\||HON\||CRE\||URI\|)')
C.LOGGED = r'panic|Traceback|error|EBL|Eternal|jump started|repair|respawn|windowed|gate CPU'


def shorten(d):
    """Two small waves in every room, the same three options, no chance in the reward."""
    e = d['ebl']
    e['waves'] = [dict(w, groups=[[['pm_ebl_mordon', 1]]]) for w in e['waves']]
    e['booster_tier'] = [100, 0, 0]
    e['iac'][2] = 1.0
    d['kinds']['pm_ebl_mordon'].update(hp=100, shield=0, damage=10, speed=400)
    for w in e['waves'][10:20]:
        w['groups'] = [[['pm_ebl_bossmordon', 1]]]
    d['kinds']['pm_ebl_bossmordon'].update(hp=10 ** 8, damage=10 ** 6, speed=400)


def setup(main, extra, guest):
    cpu = 'ammunition_ggportal_eternal-blacklight-cpu'
    for d in (main, extra, guest):
        d['pilot']['level'] = 20
        d['other_items'] = {}
        d['ammunition'][cpu] = 1
    bl = lambda d: 305 + d['pilot']['factionId']
    run = lambda wave, **k: dict(dict(wave=wave, points=0, option=[], weight={}, active={}, uridium=0, start=1.0), **k)
    main['pve'] = {}
    main['position'].update(mapId=bl(main), x=10500, y=5050)
    guest['pve'] = {'ebl': dict(run=run(12, active={'5': 10}), best=12, best_at=1750939200000)}
    guest['position'].update(mapId=bl(guest), x=10500, y=5050)
    guest['ship'].update(hitPoints=3000, shield=0)
    extra['pve'] = {'ebl': dict(run=run(50, points=1, option=[[6, 5], [7, 5], [0, 5]]), best=50, best_at=1750939200000)}
    extra['position'].update(mapId=464, x=10500, y=6550)


def keep(self, name, f):
    self.who = getattr(self, 'who', '')
    if name == 'EternalBlacklightBoosterInfoCommand' or name == 'EternalBlacklightInfoCommand':
        b = f.get('boosterInfoCommand', f)
        if self.who == 'main' and b['option1']['value']:                      # drawn
            for k in ('option1', 'option2', 'option3'):
                b[k] = 'drawn'
        if self.who == 'main':
            b['currentBooster'] = len(b['currentBooster'])
        if self.who == 'extra' and b['currentBooster']:
            for k in ('option1', 'option2', 'option3'):
                b[k] = 'drawn'
    if name == 'EternalBlacklightRankingEventInfoCommand':
        i = f['rankInfoCommand']
        for r in i['topRankers'] + [i['myRank']]:
            r['lastUpdateTime'] = bool(r['lastUpdateTime'])
    if name in ('HitpointInfoCommand', 'AttributeShipSpeedUpdateCommand'):
        return self.who == 'main' or name == 'HitpointInfoCommand' and self.who == 'guest'      # drawn boosters, shots
    if name == 'ShipInitializationCommand':
        self.at = (f['x'], f['y'])
    if name == 'ShipInitializationCommand' and self.who == 'main':
        f.pop('hitPoints', None), f.pop('hitMax', None)
    return A.keep(self, name, f)


def script(p, uids):
    main, guest, extra = (p.clients[w] for w in ('main', 'guest', 'extra'))
    for who, c in p.clients.items():
        c.who = who
        c.got.clear()
        c.foes = {}

    def cpu(who, note):
        p.do(who, 'MenuActionRequest', note, menuItemId='ammunition_ggportal_eternal-blacklight-cpu', actionType=1, barId=0)

    def arrive(who, note, wait=8):
        c = p.clients[who]
        G.until(p, who, 'ShipInitializationCommand', wait)
        c.foes.clear()
        c.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
        p.settle(1.6)
        G.note(p, note, who)

    def shoot():
        if main.foes:
            t = sorted(main.foes)[0]
            if getattr(main, 'aim', (0, 0))[0] != t or time.time() > main.aim[1] + 2:
                main.aim = (t, time.time())
                main.send('ShipSelectRequest', targetId=t)
                main.send('AttackLaserRequest', targetId=t)

    cpu('extra', 'the CPU in a room')
    p.do('extra', 'EternalBlacklightChooseOptionRequest', 'the second booster', choosenOption=2)
    p.do('extra', 'EternalBlacklightChooseOptionRequest', 'no point left', choosenOption=1)
    cpu('main', 'the CPU on X-BL')
    cpu('main', 'the CPU again')
    guest.got.clear()
    guest.send('JumpRequest')
    arrive('guest', 'back to the second room')
    main.got.clear()
    main.send('JumpRequest')
    arrive('main', 'into the first room')
    G.until(p, 'main', 'EternalBlacklightRankingEventInfoCommand', 75, shoot)
    G.note(p, 'the checkpoint', 'main')
    G.until(p, 'guest', 'KillScreenPostCommand', 30)
    G.note(p, 'the run is over', 'guest')
    p.do('main', 'EternalBlacklightChooseOptionRequest', 'a booster', choosenOption=1)
    x, y = main.portals[156900001]
    main.got.clear()
    main.send('MoveRequest', targetX=x, targetY=y, positionX=main.at[0], positionY=main.at[1])
    p.settle(9)
    main.send('JumpRequest')
    arrive('main', 'on to the second room', 9)
    G.until(p, 'main', 'KillScreenPostCommand', 40)
    G.note(p, 'the end of the run', 'main')


def side(kind, *a):
    steps = A.run_side(shorten, kind, *a)
    name, lines = steps[-1]
    return steps[:-1] + [(name, sorted(re.sub(r'booster: type .*', 'booster', l) for l in lines))]


C.side = side
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
