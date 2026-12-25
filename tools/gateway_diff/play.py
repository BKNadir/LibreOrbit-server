"""Plays through the remote gateway on a real server: `libreorbit serve` with Remote access on, a player signed in with a Discord token joins
their save, opens the web login and the game through the gateway's port only. In its own network namespace (Linux).

Usage: python3 -I play.py <OpenOrbit checkout> <libreorbit executable> <lo-probe executable> <LibreOrbit root>
"""
import collections, json, os, shutil, socket, subprocess, sys, tempfile, threading, time

sys.dont_write_bytecode = True
if os.environ.get('LO_GW_NS') != '1':
    sys.exit(subprocess.run(['unshare', '-rn', 'sh', '-c', 'ip link set lo up && exec "$@"', 'sh', sys.executable, '-I'] + sys.argv,
                            env=dict(os.environ, LO_GW_NS='1')).returncode)
OO, EXE, PROBE, ROOT = (os.path.abspath(a) for a in sys.argv[1:5])
sys.path.insert(0, os.path.join(OO, 'server'))
import remote_accounts as ACC      # noqa: E402
import websocket as WS             # noqa: E402
import http.client                 # noqa: E402

PORT, BRIDGE = 9443, 18081
tmp = tempfile.mkdtemp(prefix='lo_play_')
save, logs = os.path.join(tmp, 'save'), os.path.join(tmp, 'logs')
os.makedirs(logs)
for slot, name in (('main', 'Host'), ('zoe', 'Zoe')):
    d = os.path.join(save, 'slots', slot)
    os.makedirs(d)
    subprocess.run([sys.executable, '-I', os.path.join(OO, 'server', 'panel', 'profile_tool.py'), 'new', os.path.join(d, 'profile.json'), name, '1'],
                   check=True, capture_output=True)
with open(os.path.join(save, 'slots', 'zoe', 'slot.json'), 'w') as fh:
    json.dump({'name': 'Zoe', 'discord': {'id': '123456', 'name': 'zoe'}}, fh)
with open(os.path.join(save, 'panel.json'), 'w') as fh:
    json.dump({'active_save': 'main', 'remote_access': True, 'remote_port': PORT, 'remote_url': 'https://play.example', 'remote_discord_id': '42',
               'remote_discord_secret': 's'}, fh)


def call(method, path, body=None, headers=None, port=PORT):
    c = http.client.HTTPConnection('127.0.0.1', port, timeout=20)
    c.request(method, path, None if body is None else json.dumps(body), headers or {})
    r = c.getresponse()
    raw = r.read()
    try:
        return r.status, json.loads(raw), r.getheaders()
    except ValueError:
        return r.status, raw.decode('utf8', 'replace'), r.getheaders()


def bridge():
    """What the OpenOrbit client does on the player's computer: the game's port, carried by a WebSocket."""
    s = socket.create_server(('127.0.0.1', BRIDGE))
    while True:
        tcp, _ = s.accept()
        threading.Thread(target=WS.bridge, args=(WS.connect('127.0.0.1', PORT, '/ws/game'), tcp), daemon=True).start()


def check(what, ok, more=''):
    print('%s %s %s' % ('ok  ' if ok else 'FAIL', what, '' if ok else more))
    return ok


p = subprocess.Popen([EXE, 'serve', logs, '--event=none'], env=dict(os.environ, OO_SAVE_DIR=save, OO_LOG_DIR=logs, LO_ROOT=ROOT),
                     stdout=open(os.path.join(tmp, 'out.txt'), 'w'), stderr=subprocess.STDOUT)
good = True
try:
    for _ in range(300):
        if 'remote gateway: http' in open(os.path.join(tmp, 'out.txt')).read():
            break
        time.sleep(0.1)
    secret = json.load(open(os.path.join(save, 'panel.json'))).get('remote_secret')
    good &= check('the token key was made', bool(secret))
    me = {'Authorization': 'Bearer ' + ACC.sign(secret or 'x', {'id': '123456', 'name': 'zoe'})}
    r = call('GET', '/api/saves', None, me)
    good &= check('only the own save', [s['id'] for s in r[1]['saves']] == ['zoe'], r)
    r = call('POST', '/api/join', {'save': 'zoe', 'auto_login': True}, me)
    good &= check('join', r[0] == 200, r)
    sid = r[1].get('session', '-')
    r = call('GET', '/web8090/', None, {'Cookie': 'PHPSESSID=' + sid})
    good &= check('web login page', r[0] in (200, 302), r)
    threading.Thread(target=bridge, daemon=True).start()
    out = os.path.join(tmp, 'probe.jsonl')
    q = subprocess.run([PROBE, '127.0.0.1:%d' % BRIDGE, out, '--session=' + sid, '--steps=version,login,ready,wait:3',
                        '--spec=' + os.path.join(ROOT, 'data', 'protocol_read.json')], capture_output=True, text=True, timeout=60)
    msgs = [json.loads(x) for x in open(out, encoding='utf8')] if os.path.exists(out) else []
    names = collections.Counter(m['name'] for m in msgs if m['dir'] == '<-')
    ship = next((m['fields'] for m in msgs if m['name'] == 'ShipInitializationCommand'), {})
    good &= check('in game as Zoe (%d messages)' % sum(names.values()), ship.get('userName') == 'Zoe', (q.stderr[-500:], names.most_common(5)))
    r = call('GET', '/menus/', None, {})
    good &= check('the menus page', r[0] == 200 and 'remote-menus' in r[1] and '{{BELIRTEC}}' not in r[1], r[0])
    page = call('GET', '/', port=8077)[1]
    token = page.split('name="panel-token" content="')[1].split('"')[0]
    h = {'X-Panel-Token': token}
    r = call('GET', '/api/manage', None, h, 8077)
    good &= check('the Manage page', r[0] == 200 and r[1]['discord'] and [s['id'] for s in r[1]['recent']] == ['123456'], r)
    r = call('POST', '/api/manage/link', {'id': 'zoe', 'discord': '777777', 'name': 'other'}, h, 8077)
    good &= check('link to another account', r[0] == 200 and call('GET', '/api/saves', None, me)[1]['saves'] == [], r)
    r = call('POST', '/api/leave', {'session': sid})
    good &= check('leave', r[0] == 200, r)
finally:
    p.terminate()
    p.wait()
    if not good:
        print(open(os.path.join(tmp, 'out.txt')).read()[-2000:])
    shutil.rmtree(tmp, ignore_errors=True)
sys.exit(not good)
