"""Compares the panel's channel to the running game (panel_channel.py) on both servers: the Shop, Hangar, Skylab, Auction and Season pages, every
operation of theirs, the refusals, and the client's own messages (about 90 s).

Usage (Linux): python3 -I channel_compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import http.client, importlib.util, json, os, re, subprocess, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('arena', os.path.join(HERE, '..', 'mode_diff', 'arena_compare.py'))
A = importlib.util.module_from_spec(spec)
spec.loader.exec_module(A)
G, C = A.G, A.C

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'none'
C.SHOWN = re.compile(r'^HangarShip|^ShopItemBuy|^SkylabUnified|^Auction(Bid|Quick)')
C.TEXT = re.compile(r'^0\|A\|STM')
C.LOGGED = r'panic|Traceback|error|Skylab|auction|bought|no design'
G.SET.update(npc_count=0, auction_rivals=0)
CPUS = {'900001': 'equipment_extra_cpu_alb-x', '900002': 'equipment_extra_cpu_rb-x', '900003': 'equipment_weapon_laser_lf-3',
        '900004': 'equipment_weapon_laser_lf-3', '900005': 'equipment_generator_shield_sg3n-b02', '900006': 'drone_designs_havoc',
        '900007': 'equipment_petgear_g-al1', '900008': 'equipment_extra_cpu_arol-x', '900009': 'equipment_weapon_laser_lf-4'}


def setup(main, extra, guest):
    main['pilot'].update(credits=50000000, uridium=900000)
    main['position'].update(mapId=1, x=2000, y=2000)
    main['items'].update(CPUS)
    main['upgrade_level'] = {'900009': 5}
    main['pet'] = {'uid': 7001, 'name': 'P', 'level': 5, 'ep': 0, 'hp': 50000, 'shield': 0, 'fuel': 1000, 'destroyed': False, 'gear': 1,
                   'slot': {}, 'heat': 0}
    extra['pilot'].update(credits=100, uridium=100)
    extra['position'].update(mapId=3, x=9000, y=6000)      # far from the station


def rounded(x, key=None):
    """The seconds left differ by one or two; the client's session times too."""
    if isinstance(x, dict):
        if x.get('amount') and x.get('capacity', 0) > 200000 or x.get('capacity') == 350809:      # at its top level the Skylab produces by the second
            x = dict(x, amount='some')
        return {k: rounded(v, k) for k, v in x.items()}
    if isinstance(x, list):
        return [rounded(v, key) for v in x]
    if key in ('remaining', 'hour', 'day', 'week', 'left_sec', 'time', 'leftTime', 'secondsLeft') and isinstance(x, (int, float)):
        return 'time' if x else 0
    if key == 'finish' and x:
        return round(x, -1)
    if key == 'amount' and isinstance(x, int) and x > 100:
        return 'about %d' % round(x, -2)
    return x


def script(p, uids):
    info = json.load(open(os.path.join(p.r.logs, 'panel_channel.json'), encoding='utf8'))
    p.steps.append(('the key file', sorted(info)))
    p.steps.append(('its key', [len(info['key']), info['pid'] == p.r.p.pid, info['port']]))

    def ask(route, body=None, key=info['key'], raw=None):
        c = http.client.HTTPConnection('127.0.0.1', info['port'], timeout=20)
        data = raw if raw is not None else None if body is None else json.dumps(body)
        c.request('GET' if data is None else 'POST', route, data, {'X-Anahtar': key})
        r = c.getresponse()
        out = r.status, json.loads(r.read())
        c.close()
        return out

    def step(route, body=None, note='', **more):
        for c in p.clients.values():
            c.got.clear()
        code, out = ask(route, body, **more)
        p.settle(0.4)
        name = '%d %s %s %s' % (len(p.steps), route, json.dumps(body) if body is not None else '', note)
        p.steps.append((name, [code, rounded(p.mask(out))]))
        got = {w: [m for m in c.got if m[0] != 'HangarShipEquipmentCommand'] for w, c in p.clients.items()}
        p.steps.append((name + ' (clients)', rounded(p.mask({w: g for w, g in got.items() if g}))))
        return out

    p.settle(6)                                             # out of combat, the station's marker received
    step('/shop', key='no')
    step('/shop/buy', {}, key='no')
    step('/none')
    step('/none', {})
    step('/shop/buy', raw='{')
    step('/shop/buy', raw='[]')
    step('/shop/buy', {})
    step('/shop?record=nobody')
    shop = ask('/shop')
    p.steps.append(('the shop', [shop[0], {k: v for k, v in shop[1].items() if k != 'items'}]))
    for c, items in shop[1]['items'].items():
        p.steps.append(('the shop: ' + c, items))
    buy = lambda loot, category, **f: step('/shop/buy', dict(f, lootId=loot, category=category))
    buy('ammunition_laser_mcb-25', 'ammunition', amount=100)
    buy('ammunition_laser_ucb-100', 'ammunition', amount=100)
    buy('equipment_weapon_laser_lf-3', 'weapons', amount=2)
    buy('nothing', 'ammunition')
    buy('drone_flax', 'drones')
    buy('drone_flax', 'drones')
    buy('ship_goliath', 'ships')
    step('/shop/buy?record=second', {'lootId': 'ship_goliath', 'category': 'ships'}, 'an extra save without money')
    booster = next((i['lootId'] for l in shop[1]['items'].values() for i in l if i['lootId'].startswith('booster_')), '')
    step('/shop/subscribe', {'lootId': booster, 'category': 'booster'})
    step('/shop/subscribe', {'lootId': booster, 'category': 'booster'}, 'the end of it')
    buy('equipment_petgear_g-rep1', 'petgear', level=3)
    step('/shop/subscribe', {'lootId': 'nothing', 'category': 'booster'})

    hangar = step('/hangar')
    ship = hangar['ship']
    other = next((s['id'] for s in hangar['ships'] if s['id'] != ship), '0')
    drone = hangar['drones']['1'][0]['id'] if hangar['drones']['1'] else 0
    step('/hangar?ship=' + other)
    step('/hangar?ship=5')
    step('/hangar?record=second')
    move = lambda item, to='equip', target='ship', config=1, **f: step(
        '/hangar/move', dict({'ship': ship, 'config': config, 'item': item, 'direction': to, 'target': target}, **f))
    for i in (900001, 900002, 900008):
        move(i)
    move(900003)
    move(900003, config=2)
    move(900004, target='drone', drone=drone)
    move(900006, target='drone', drone=drone)
    move(900005, target='pet')
    move(900009, target='pet', set='heat')
    move(900007, target='pet')
    move(5)
    move(900003, 'unequip')
    step('/hangar/move', {'ship': '5', 'item': 900003})
    step('/hangar/move?record=second', {'ship': step('/hangar?record=second')['ship'], 'item': 1, 'direction': 'equip'}, 'far from the station')
    step('/hangar')
    act = lambda operation, **f: step('/hangar/action', dict({'operation': operation, 'ship': ship}, **f))
    act('config', config=2)
    act('config', config=1)
    act('nothing')
    act('cpu', lootId='equipment_extra_cpu_arol-x')
    act('cpu', lootId='nothing')
    act('cpu_ammo', item=900001, ammunition='ammunition_laser_mcb-50')
    act('cpu_ammo', item=900001, ammunition='nothing')
    act('save')
    act('clean_up', config=1)
    act('load')
    act('import_action', target_ship=other)
    act('favorite', favorite=True)
    act('favorite', favorite=False)
    act('sell', items=[900004, 900009])
    act('sell', items=[5])
    act('sell')
    act('pet_name', name='Rex')
    act('pet_name', name='')
    act('pet_slot', slot='lasers')
    act('pet_slot', slot='heat')
    act('pet_slot', slot='nothing')
    act('drone_sell', drone=drone)
    act('drone_sell', drone=5)
    step('/hangar/action?record=second', {'operation': 'clean_up'}, 'far from the station')
    step('/hangar/design', {'ship': ship, 'lootId': 'nothing'})
    step('/hangar/design', {'ship': ship, 'lootId': hangar['designs'][0]})
    step('/hangar')

    step('/skylab')
    sky = lambda module, operation, **f: step('/skylab/action', dict(f, module=module, operation=operation))
    sky('BASE_MODULE', 'upgrade')
    sky('SOLAR_MODULE', 'upgrade')
    step('/skylab')
    sky('BASE_MODULE', 'instantFinishUpgrade')
    sky('SOLAR_MODULE', 'instantUpgrade')
    sky('PROMETIUM_COLLECTOR', 'upgrade')
    sky('PROMETIUM_COLLECTOR', 'abortUpgrade')
    sky('PROMETIUM_COLLECTOR', 'setInactive')
    sky('PROMETIUM_COLLECTOR', 'setActive')
    sky('BASE_MODULE', 'nothing')
    sky('', 'startTransport')
    sky('', 'startTransport', amounts={'1': 3, '2': 2, '99': 4})
    sky('', 'startTransport', amounts={'1': 3})
    sky('', 'startTransport', amounts={'3': 1}, mod='fast')
    sky('TERBIUM_COLLECTOR', 'instantMax')
    sky('NOTHING', 'instantMax')
    sky('ALL', 'instantMax')
    for b in ({'module': 'PROMETIUM_COLLECTOR', 'tip': 1}, {'module': 'PROMETIUM_COLLECTOR', 'tip': '2'}, {'module': 'BASE_MODULE', 'tip': 1}, {}):
        step('/skylab/robot', b)
    step('/skylab/robot?record=second', {'module': 'PROMETIUM_COLLECTOR', 'tip': 2})
    step('/skylab')

    lots = step('/auction')['lots']
    week = [l for l in lots if l['type'] == 'week']            # no period that ends during the run
    a, b, c = week[0], week[1], next(l for l in week if l['instant'])
    lot = lambda l, **f: dict({'type': l['type'], 'loot': l['loot']}, **f)
    step('/auction/bid', lot(a, price=a['next']))
    step('/auction/bid', lot(a, price=a['next']))
    step('/auction/bid', lot(b, price=1))
    step('/auction/bid', {'type': 'week', 'loot': 'nothing', 'price': 50000})
    step('/auction/all', {'lots': [[a['type'], a['loot']], [b['type'], b['loot']], ['week', 'nothing']]})
    step('/auction/all?record=second', {'lots': [[c['type'], c['loot']], [b['type'], b['loot']]]}, 'without money')
    step('/auction/instant', lot(c))
    step('/auction/instant', {'type': 'week', 'loot': 'nothing'})
    step('/auction/auto', lot(a, maximum=90000))
    step('/auction/auto', lot(b, maximum=90000))
    step('/auction/auto', lot(b, maximum=0))
    step('/auction/auto', {'type': 'week', 'loot': 'nothing', 'maximum': 90000})
    step('/auction/alarm', lot(a, when_outbid=True, min=5))
    step('/auction/alarm', lot(b, min=99999))
    step('/auction/alarm', lot(b, min=0))
    step('/auction')
    step('/auction/events?last=0')
    step('/auction/events')
    p.settle(8)                                             # the transport arrives
    step('/season')
    step('/bot/name_log', {})
    step('/bot/detail', {'no': 1})
    step('/hangar/activate', {'ship': other})
    main = p.clients['main']
    main.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
    p.settle(3)
    step('/hangar/activate', {'ship': '5'})
    step('/hangar')


    p.steps.append(('through the panel', 'same' if p.r.kind == 'python' else through_panel(p, ask)))


def through_panel(p, ask):
    """LibreOrbit's panel in front of its own game (OpenOrbit's panel only knows the game it started itself)."""
    F = C.F
    env = dict(os.environ, OO_SAVE_DIR=p.r.save, LO_ROOT=F.LO_ROOT, OO_LOG_DIR=p.r.logs)
    panel = subprocess.Popen([F.EXE, 'panel', '--port=8084'], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        def call(path, body=None, token=''):
            c = http.client.HTTPConnection('127.0.0.1', 8084, timeout=20)
            c.request('GET' if body is None else 'POST', path, body and json.dumps(body), {'X-Panel-Token': token})
            r = c.getresponse()
            return r.status, r.read().decode()
        for _ in range(100):
            try:
                token = re.search(r'name="panel-token" content="([0-9a-f]+)"', call('/index.html')[1]).group(1)
                break
            except OSError:
                time.sleep(0.1)
        bad = []
        for path in ('/shop', '/hangar?ship=', '/auction', '/skylab'):
            code, out = call('/api/game' + path, token=token)
            want = dict(ask(path)[1], visual=False)
            if code != 200 or rounded(json.loads(out)) != rounded(want):
                bad.append([path, code, out[:300]])
        for path, body, want in (
                ('/auction/events?last=0', None, (200, {'events': []})),
                ('/buy', {'lootId': 'nothing'}, (200, 'shop_item_not_found')),
                ('/hangar/action', {'operation': 'nothing'}, (400, 'The game server refused the request (400).')),
                ('/nothing', {}, (400, 'Unknown request: /api/game/nothing')),
                ('/nothing', None, (400, 'Unknown request: /api/game/nothing'))):
            code, out = call('/api/game' + path, body, token)
            out = json.loads(out)
            if (code, out.get('error', out)) != want:
                bad.append([path, code, out])
        return bad or 'same'
    finally:
        panel.terminate()
        panel.wait(10)


C.SETUP, C.SCRIPT = setup, script
C.side = lambda kind, *a: G.side(kind, *a)

if __name__ == '__main__':
    sys.exit(C.main())
