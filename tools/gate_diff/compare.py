"""Compares the Galaxy Gates on both servers with the three pilots of clan_diff: main plays the last wave of Alpha to the rewards and the way
home, the guest is destroyed in Hades, comes back there and then repairs at home, the extra save in X-1 prepares Beta and gets a gate
back from Dispatch. The panel shortens the waves and turns the lucky rewards off (about 90 s).

Usage (Linux): python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root> [--verbose]
"""
import importlib.util, os, re, sys, time

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location('clans', os.path.join(HERE, '..', 'clan_diff', 'compare.py'))
C = importlib.util.module_from_spec(spec)
spec.loader.exec_module(C)

C.FILE = os.path.abspath(__file__)
C.F.EVENT = 'none'
C.SHOWN = re.compile(r'^GalaxyGate|^KillScreen|^Jump[Gg]ate|^JumpInit|^MessageCommand|^ShipInitialization|^Dispatch|^AttributeOre|^AttackHit|^ShipCreate|^ShipDestroyed')
C.TEXT = re.compile(r'^0\|(LM\|ST|A\|STM)\|')
C.LOGGED = r'panic|Traceback|error| gate|jump|repair|respawn|Kronos|destroyed \('
SET = dict(npc_hp=0.1, wave_aliens=0.1, wave_wait=0.1, drop=0.0, npc_damage=0.1, gate_bonus_count=11)
START = C.F.Run.start
C.F.Run.start = lambda self, **s: START(self, **dict(s, **SET))
READY = {'parts': [], 'ready': True, 'wave': 0, 'hp': 3, 'lives_bought': 0, 'done': 0}


def setup(main, extra, guest):
    for d in (main, extra, guest):
        d['gates'] = {'energy': 5, 'multiplier': 0, 'spin': 1, 'log_disk': 0, 'voucher': 0, 'gates': {}}
        d['other_items'] = {}
    main['gates']['gates']['alpha'] = dict(READY, wave=9)
    main['position'].update(mapId=51, x=5000, y=5000)
    guest['gates']['gates']['hades'] = dict(READY, hp=2)
    guest['position'].update(mapId=203, x=5000, y=5000)
    guest['ship'].update(hitPoints=300, shield=0)
    extra['gates']['gates']['beta'] = dict(READY, ready=False, parts=list(range(1, 49)))
    extra['gates']['gates']['gamma'] = dict(READY, ready=False, parts=list(range(1, 83)), dispatched=True)
    extra['position'].update(mapId=1, x=3400, y=3300)          # where Beta's portal opens
    extra['dispatch'] = {'gates': {'gamma': 1000.0}}


def keep(self, name, f):
    if name == 'GalaxyGateBuilderInfoCommand':
        for g in f['gates']:
            for b in g['bonusGGRewardModules']:
                b['countdown'] = b['countdown'] > 0
    self.__dict__.setdefault('foes', {})
    if name == 'ShipCreateCommand':
        if f.get('npc') and f['userId'] not in self.foes:
            self.foes[f['userId']] = f['userName']
            return getattr(self, 'who', 'extra') == 'extra'                         # X-1 has its own wandering aliens
        return True
    if name == 'ShipDestroyedCommand':
        self.foes.pop(f.get('destroyedUserId'), None)
        return True
    if name == 'AttackHitCommand':
        if os.environ.get('HITS') and getattr(self, 'who', '') == 'guest':
            open(os.environ['HITS'] + '.' + sys.argv[-1].split('=')[1].split('|')[0], 'a').write('%.1f %s\n' % (time.time(), f))
        return True
    if name.startswith('KillScreen'):                        # the seconds left in Hades depend on the pace of the two servers
        for o in f['options']:
            for r in o['descriptionKeyAddon']['wildCardReplacements']:
                left = int(r['replacement'])
                r['replacement'] = str(left if left < 20 else '20-29')
    if name == 'ShipInitializationCommand':                 # only where the ship arrives
        for k in [k for k in f if k not in ('mapId', 'hitPoints', 'hitMax')]:
            f.pop(k)
    return False


def brief(got):
    """The messages in their order; an alien only by its look, a countdown or a count of the living left out."""
    out = []
    for n, f in got:
        if n == 'ShipCreateCommand':
            n, f = 'alien', {k: f[k] for k in ('typeId', 'userName', 'npc')}
        if n == 'MessageCommand' and re.match(r'-=- \d+ -=-|.*(left|remaining)', str(f['messageModule']['message'].get('baseKey')), re.I):
            continue
        out.append((n, f))
    return out


def until(p, who, name, sec, each=lambda: None):
    c, end = p.clients[who], time.time() + sec
    while time.time() < end and not any(n == name for n, f in c.got):
        each()
        p.settle(0.4)
    p.settle(1)


def note(p, what, who):
    c = p.clients[who]
    p.steps.append(('%s: %s' % (who, what), p.mask(brief(c.got))))
    c.got.clear()


def script(p, uids):
    main, guest = p.clients['main'], p.clients['guest']
    for who, c in p.clients.items():
        c.who = who
    until(p, 'guest', 'KillScreenPostCommand', 40)
    note(p, 'destroyed in Hades', 'guest')
    guest.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 2})
    p.settle(1)
    note(p, 'an option that is not offered', 'guest')
    guest.send('KillScreenRepairRequest', selection={'_': 'KillScreenOptionTypeModule', 'repairTypeValue': 7})
    p.settle(2)
    note(p, 'back in Hades', 'guest')
    guest.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)

    def shoot():
        if main.foes:
            t = sorted(main.foes)[0]
            if getattr(main, 'aim', None) != t:
                main.aim = t
                main.send('ShipSelectRequest', targetId=t)
                main.send('AttackLaserRequest', targetId=t)
    until(p, 'main', 'GalaxyGateBuilderGateCompleteCommand', 60, shoot)
    note(p, 'the last wave and the rewards', 'main')
    until(p, 'main', 'ShipInitializationCommand', 14)
    note(p, 'the way home', 'main')
    until(p, 'guest', 'KillScreenPostCommand', 60)
    note(p, 'destroyed again, no life left', 'guest')
    for name, f in (('GalaxyGateBuilderInfoRequest', {}), ('GalaxyGateBuilderSetupGateRequest', {'gateId': 2}),
                    ('GalaxyGateBuilderSetupGateRequest', {'gateId': 3}), ('GalaxyGateBuilderBuyLifeRequest', {'gateId': 2}),
                    ('DispatchCollectGateRewardRequest', {'gateId': 1}), ('DispatchCollectGateRewardRequest', {'gateId': 3}),
                    ('GalaxyGateBuilderInfoRequest', {})):
        p.do('extra', name, **f)
    extra = p.clients['extra']
    extra.got.clear()
    extra.foes.clear()
    extra.send('JumpRequest')
    until(p, 'extra', 'ShipInitializationCommand', 8)
    extra.send('ReadyRequest', readyTypeStr='MAP_LOADED', readyType=0)
    until(p, 'extra', 'GalaxyGateBuilderGateWaveUpdateCommand', 8)
    note(p, 'through the portal of Beta', 'extra')


C.SLOW = ('GalaxyGateBuilderInfoRequest', 'GalaxyGateBuilderSetupGateRequest', 'GalaxyGateBuilderBuyLifeRequest', 'DispatchCollectGateRewardRequest')
C.SETUP, C.SCRIPT, C.Client.keep = setup, script, keep

SIDE = C.side


def side(*a):
    """The pilots' log lines are mixed in time: sorted."""
    steps = SIDE(*a)
    name, lines = steps[-1]
    return steps[:-1] + [(name, sorted(l for l in lines if not l.startswith('settings: ')))]


C.side = side

if __name__ == '__main__':
    sys.exit(C.main())
