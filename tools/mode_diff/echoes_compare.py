"""Compares Deep Space Echoes (echoes.py) on both servers with the three pilots of clan_diff: main enters the Command Hall, chooses the ships and
wins a boss level; the guest protects a ship until the time is up; the extra save flies into an ambush and is destroyed. The levels are
shortened in a copy of the data (about 90 s). The last alien's money may come just before or after the level's reward: the two lines of the
account's history may change places.

Usage (Linux): python3 -I echoes_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import datetime, importlib.util, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.SHOWN = re.compile(r'^MessageCommand|^Expedition|^KillScreen|^Jump[Gg]ate|^JumpInit|^JumpTo|^ShipInitialization|^ShipCreate|^ShipRemove|^ShipDestroyed|'
                     r'^AttackHit|^MoveCommand|^AddBox|^AssetCreate')
C.TEXT = re.compile(r'^0\|LM\|ST\|(?!URI\||EP\||HON\||CRE\||LOT\|resource_collectable_scrap)|^0\|A\|STM')
C.LOGGED = r'panic|Traceback|error|Echoes|jump started|repair|respawn|windowed'
C.SLOW = ('ExpeditionBackRequest',)
HALL = 473


def shorten(d):
    """Small waves, a short protection, aliens that cannot be killed where the level must be lost."""
    k = d['kinds']
    k['pm_bosskucurbium'].update(hp=100, shield=0, damage=0, speed=400)
    k['pm_reflectormimesis'].update(hp=10 ** 8, damage=2000, speed=400)
    k['pm_missilestorm'].update(hp=10 ** 8, damage=10 ** 6, speed=400)
    for t in ('pm_bosskucurbium', 'pm_reflectormimesis', 'pm_missilestorm'):
        k[t].pop('behavior', None)
    level = {l['level']: l for l in d['echoes']['levels']}
    level[2].update(waves=[dict(name='1', groups=[[['pm_reflectormimesis', 2]]])], duration_sec=30)
    level[3].update(waves=[dict(name='1', groups=[[['pm_missilestorm', 2], ['pm_missilestorm', 1]]])] * 2)


def setup(main, extra, guest):
    month = datetime.date.today().strftime('%Y-%m')
    for d, no, map_id in ((main, 5, None), (guest, 2, HALL), (extra, 3, HALL)):
        d['pilot']['level'] = 20
        d['hid'] = hid = d['ships'][d['active_ship']]['hangarId']
        d['other_items'] = {'resource_key_access-dse': 1}
        st = dict(period=month, level=no, highest=no - 1, duration=100, first=[], roster=[hid] if map_id else [], none=[], order={'0': [1, 2, 3, 4]}, run=False)
        d['pve'] = {'echoes': st}
        if map_id:
            d['position'].update(mapId=map_id, x=10000, y=6300)
    home = {1: 1, 2: 5, 3: 9}[main['pilot']['factionId']]
    main['position'].update(mapId=home, x=(C.W[home][0] // 2) + 710, y=(C.W[home][1] // 2) - 240)
    C.HID = {w: d.pop('hid') for w, d in (('main', main), ('guest', guest), ('extra', extra))}


C.W = {1: (21000, 13500), 5: (21000, 13500), 9: (21000, 13500)}


def keep(self, name, f):
    self.who = getattr(self, 'who', '')
    self.__dict__.setdefault('friend', None)
    if name == 'AssetCreateCommand':
        return f['assetId'] != 155900009
    if name == 'ShipCreateCommand' and f.get('npc') and 'Freighter' in f['userName']:
        self.friend, self.hit = f['userId'], False
        self.shown = ['the friendly ship', f['typeId'], f['x'], f['y']]           # it comes just before or after the texts
        return True
    if name == 'MoveCommand':
        return True
    if name == 'AttackHitCommand' and f['victimId'] == self.friend and not self.hit:       # the first one; the rest is luck
        self.hit = True
        self.got.append(('the friendly ship is hit', dict(shield=0 < 200000 - f['victimShield'] <= 1400, hull=0 < 400000 - f['victimHitpoints'] <= 600)))
    if name == 'ShipRemoveCommand':
        self.foes.pop(f['userId'], None)
        if f['userId'] == self.friend:
            f['userId'] = 'the friendly ship'
            return False
        return True
    if name == 'MessageCommand':
        t = f['messageModule']['message']
        t['baseKey'] = re.sub(r'cleared in \d+:\d\d', 'cleared in N', t['baseKey'])
    if name == 'ShipInitializationCommand':
        self.at = (f['x'], f['y'])
    if name == 'ExpeditionInfoCommand':                       # how long the level took
        f['expeditionClearanceTimeCommand']['seconds'] //= 100
        for r in f['ranks']:
            r['clearanceTime'] //= 100
    if name == 'ShipCreateCommand' and f.get('npc'):
        self.__dict__.setdefault('foes', {})[f['userId']] = f['userName']
        return True
    if name == 'AddBoxCommand':
        if 'ECHO' not in f['boxType']:
            return True
        self.shown = ['an Echo box', f['boxType']]
        return True
    return A.keep(self, name, f)


def script(p, uids):
    main, guest, extra = (p.clients[w] for w in ('main', 'guest', 'extra'))
    for who, c in p.clients.items():
        c.who = who
        c.foes = getattr(c, 'foes', {})

    def seen(who):
        p.steps.append(('%s: what is there' % who, getattr(p.clients[who], 'shown', None)))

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

    G.note(p, 'login in the hall', 'guest')
    p.do('guest', 'ReadyRequest', 'the hall again', readyTypeStr='MAP_LOADED', readyType=0)
    guest.got.clear()
    guest.send('ExpeditionActivateShipRequest', hangarId=C.HID['guest'])
    arrive('guest', 'a ship to protect')
    seen('guest')
    extra.got.clear()
    extra.send('ExpeditionActivateShipRequest', hangarId=C.HID['extra'])
    arrive('extra', 'the ambush')
    main.got.clear()
    main.send('JumpRequest')
    arrive('main', 'into the hall')
    p.steps.append(('extra: the aliens wait', len(extra.foes)))
    x, y = extra.at
    extra.send('MoveRequest', targetX=12700, targetY=8700, positionX=x, positionY=y)
    p.do('main', 'ExpeditionActivateShipRequest', 'without a roster', hangarId=C.HID['main'])
    p.do('main', 'ExpeditionSelectShipRequest', 'the roster', hangarId=[C.HID['main']])
    p.do('main', 'ExpeditionSelectShipRequest', 'twice', hangarId=[C.HID['main']])
    main.got.clear()
    main.send('ExpeditionActivateShipRequest', hangarId=C.HID['main'])
    arrive('main', 'the boss level')
    G.until(p, 'main', 'ExpeditionInfoCommand', 40, shoot)
    G.note(p, 'the boss is destroyed', 'main')
    seen('main')
    G.until(p, 'extra', 'KillScreenPostCommand', 25)
    G.note(p, 'destroyed in the ambush', 'extra')
    end = time.time() + 40
    late = lambda: any(n == 'MessageCommand' and 'failed' in str(f) for n, f in guest.got)
    while time.time() < end and not late():
        p.settle(0.4)
    p.settle(1)
    G.note(p, 'the time is up', 'guest')
    x, y = main.portals[155900004]
    main.got.clear()
    main.send('MoveRequest', targetX=x, targetY=y, positionX=main.at[0], positionY=main.at[1])
    p.settle(8)
    main.send('JumpRequest')
    arrive('main', 'back in the hall', 9)
    p.do('main', 'ExpeditionInfoRequest', 'the next level')
    p.do('main', 'ExpeditionBackRequest', 'home')


C.side = lambda kind, *a: [(n, sorted(re.sub(r'finished: \d+ s', 'finished: N s', l) for l in x) if n == s[-1][0] else x)
                           for s in [A.run_side(shorten, kind, *a)] for n, x in s]
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
