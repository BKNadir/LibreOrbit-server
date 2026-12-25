"""Compares the keyed loot boxes on both servers with the three pilots of clan_diff, each on a map of its own: main has no key and automatic
purchase off, the guest buys its green key by itself, the extra save clicks twice, leaves a box that is opening, comes back to it and opens
boxes that give money, a package and an item. Every box gives one known reward in a copy of the data (about 60 s).

Usage (Linux): python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, math, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, '..', 'mode_diff', 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'none'
C.SHOWN = re.compile(r'^MessageCommand|^RemoveCollectable|^AddBox|^AttributeCurrency|^ShipInitialization|^Logbook')
C.TEXT = re.compile(r'^0\|LM\|ST\||^0\|A\|(C?STM|SLA|SLC|BK\w*)\b')
C.LOGGED = r'panic|Traceback|error|opening|opened|auto-buy|bought'
G.SET.update(box_abundance=100, box_abundance_bonus=0.01, npc_count=0, npc_damage=0, ore_abundance=0)
GREEN, ASTRAL, PRIME = 'resource_booty-key', 'resource_booty-key-astral', 'resource_booty-key-astral-prime'


def one_reward(d):
    """One known reward a box."""
    give = {'PIRATE_BOOTY': [['currency_uridium', 50, 1]],
            'ASTRAL_BOOTY_BOX': [['package', [['currency_credits', 700], ['ammunition_laser_mcb-50', 30]], 1]],
            'ASTRAL_PRIME_BOOTY_BOX': [['resource_collectable_scrapium', 4, 1]]}
    for k, rows in give.items():
        d['boxes'][k]['reward'] = rows


def setup(main, extra, guest):
    for d, m in ((main, 2), (guest, 6), (extra, 3)):
        d['position'].update(mapId=m, x=10000, y=6000)
        d['other_items'] = {}
        d['settings'].setdefault('gameplaySettingsModule', {})['autoBuyGreenBootyKeys'] = d is guest
    extra['other_items'] = {GREEN: 2, ASTRAL: 1, PRIME: 1}


def keep(self, name, f):
    if name == 'ShipInitializationCommand':
        self.at = (f['x'], f['y'])
        return True
    if name == 'AddBoxCommand':
        self.__dict__.setdefault('boxes', {})[f['hash']] = (f['boxType'], f['x'], f['y'])
        return True
    if name == 'RemoveCollectableCommand':
        if not f['collected']:                                     # out of sight
            return True
        f['hash'] = self.boxes.get(f['hash'], ('unknown',))[0]
    if name == 'LegacyModule':                                     # the guest's id is drawn
        f['message'] = re.sub(r'^(0\|A\|SLA\|\d\|)\d+', r'\1<ship>', f['message'])
    return False


def script(p, uids):
    for who, c in p.clients.items():
        c.who = who
        c.got.clear()
    p.settle(3)                                                    # the boxes come into sight

    def fly(c, x, y):
        sec = math.hypot(x - c.at[0], y - c.at[1]) / 250 + 1
        c.send('MoveRequest', targetX=int(x), targetY=int(y), positionX=int(c.at[0]), positionY=int(c.at[1]))
        c.at = (x, y)
        return sec

    def go(who, tip):
        """Beside the nearest box of this type."""
        c = p.clients[who]
        near = lambda: sorted((math.hypot(b[1] - c.at[0], b[2] - c.at[1]), h) for h, b in c.boxes.items() if b[0] == tip)
        for x, y in ((7000, 4000), (7000, 9000), (14000, 9000), (14000, 4000), (10000, 6000)):      # looks for one
            if near():
                break
            p.settle(fly(c, x, y))
        near = near()
        p.settle(fly(c, *c.boxes[near[0][1]][1:]))
        c.got.clear()
        return near[0][1]

    def click(who, h):
        c = p.clients[who]
        _, x, y = c.boxes[h]
        c.send('CollectBoxRequest', itemHash=h, boxPosX=x, boxPosY=y, shipPosX=int(c.at[0]), shipPosY=int(c.at[1]))

    def take(who, tip, note, sec=4.5):
        h = go(who, tip)
        click(who, h)
        p.settle(1.5)
        G.note(p, note + ', 1.5 s later', who)
        p.settle(sec - 1.5)
        G.note(p, note + ', at the end', who)
        if any(n == 'RemoveCollectableCommand' for n, f in p.steps[-1][1]):
            p.clients[who].boxes.pop(h)

    take('main', 'PIRATE_BOOTY', 'no green key, no automatic purchase')
    take('main', 'ASTRAL_BOOTY_BOX', 'no astral key')
    take('guest', 'PIRATE_BOOTY', 'a green key bought by itself')
    extra = p.clients['extra']
    h = go('extra', 'PIRATE_BOOTY')
    click('extra', h)
    p.settle(1)
    click('extra', h)
    p.settle(0.5)
    G.note(p, 'clicked twice', 'extra')
    x, y = extra.at
    fly(extra, x + (900 if x < 10000 else -900), y)
    p.settle(4)
    G.note(p, 'left while it opens', 'extra')
    take('extra', 'PIRATE_BOOTY', 'opened after all')
    take('extra', 'ASTRAL_BOOTY_BOX', 'a package')
    take('extra', 'ASTRAL_PRIME_BOOTY_BOX', 'an item')
    take('extra', 'ASTRAL_BOOTY_BOX', 'the only key is spent')


C.side = lambda kind, *a: A.run_side(one_reward, kind, *a, file='boxes.json')
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

if __name__ == '__main__':
    sys.exit(C.main())
