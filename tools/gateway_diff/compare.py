"""Compares the remote gateways (remote_gateway.py and `libreorbit gateway`): the same requests to both, each with its own copy of the same
saves, in front of the same fake game, web and chat servers. Runs in its own network namespace (Linux): nothing reaches the network.

Usage: python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <LibreOrbit root> [--verbose]
"""
import base64, http.client, io, json, os, shutil, socket, subprocess, sys, tempfile, threading, time, zipfile
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

sys.dont_write_bytecode = True
if os.environ.get('LO_GW_NS') != '1':
    sys.exit(subprocess.run(['unshare', '-rn', 'sh', '-c', 'ip link set lo up && exec "$@"', 'sh', sys.executable, '-I'] + sys.argv,
                            env=dict(os.environ, LO_GW_NS='1')).returncode)
OO, EXE, ROOT = (os.path.abspath(a) for a in sys.argv[1:4])
VERBOSE = '--verbose' in sys.argv
sys.path.insert(0, os.path.join(OO, 'server'))
import remote_accounts as ACC      # noqa: E402
import websocket as WS             # noqa: E402

PORTS = {'python': 9001, 'rust': 9002}
KEY, SECRET = 'management-key', 'token-secret'
CALLS = []


class Quiet(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def log_message(self, *a):
        pass

    def out(self, code, data, headers=()):
        self.send_response(code)
        for k, v in headers:
            self.send_header(k, v)
        self.send_header('Content-Length', str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class Game(Quiet):
    """The management API of the game server; anything else on this port is echoed (the game's stream)."""
    def handle(self):
        if self.connection.recv(5, socket.MSG_PEEK)[:4] == b'POST':
            return super().handle()
        while True:
            b = self.connection.recv(65536)
            if not b:
                return
            self.connection.sendall(b[::-1])

    def do_POST(self):
        b = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        b['route'] = os.path.basename(b.get('route') or '')
        CALLS.append((self.path, b))
        out = {'session': 'S' * 24, 'uid': 2100000001, 'ongoing': False} if self.path == '/local/add' else {'done': True}
        self.out(200, json.dumps(out).encode())


class Web(Quiet):
    def any(self):
        n = int(self.headers.get('Content-Length') or 0)
        d = {'method': self.command, 'path': self.path, 'cookie': self.headers.get('Cookie'), 'host': self.headers.get('Host'),
             'type': self.headers.get('Content-Type'), 'body': self.rfile.read(n).decode()}
        if self.path.startswith('/redirect'):
            return self.out(302, b'', [('Location', 'http://127.0.0.1:8090/next'), ('Set-Cookie', 'a=1'), ('Set-Cookie', 'b=2')])
        self.out(404 if 'missing' in self.path else 200, json.dumps(d).encode(), [('X-Served', 'web')])
    do_GET = do_POST = any


def serve(cls, port):
    s = ThreadingHTTPServer(('127.0.0.1', port), cls)
    s.daemon_threads = True
    threading.Thread(target=s.serve_forever, daemon=True).start()


def saves(root):
    seed = {'pilot': {'userName': 'Main One', 'factionId': 1, 'level': 5, 'credits': 10, 'uridium': 20, 'honourPoints': 3, 'ep': 40, 'clanTag': 'AB'},
            'ship': {'typeId': 'ship_goliath', 'hitPoints': 100, 'hitMax': 200}, 'position': {'mapId': 1, 'x': 1, 'y': 2}, 'play_sec': 61}
    for sid, name, meta in (('main_one', 'Main One', {'name': 'Main'}),
                            ('zoe_1', 'Zoe', {'name': 'Zoé', 'discord': {'id': '123456', 'name': 'zoe'}, 'auto_mode': True}),
                            ('other', 'Other', {'discord': {'id': '999999', 'name': 'x'}})):
        d = os.path.join(root, 'slots', sid)
        os.makedirs(d)
        p = json.loads(json.dumps(seed))
        p['pilot']['userName'] = name
        for f, v in (('profile.json', p), ('slot.json', meta)):
            with open(os.path.join(d, f), 'w', encoding='utf8') as fh:
                json.dump(v, fh)
    with open(os.path.join(root, 'panel.json'), 'w') as fh:
        json.dump({'active_save': 'main_one', 'lang': 'en'}, fh)


def zipped(files):
    b = io.BytesIO()
    with zipfile.ZipFile(b, 'w', zipfile.ZIP_DEFLATED) as z:
        for n, t in files.items():
            z.writestr(n, t)
    return b.getvalue()


def call(port, method, path, body=None, headers=None):
    c = http.client.HTTPConnection('127.0.0.1', port, timeout=20)
    data = body if isinstance(body, bytes) or body is None else json.dumps(body).encode()
    c.request(method, path, data, headers or {})
    r = c.getresponse()
    raw = r.read()
    h = sorted((k.lower(), v) for k, v in r.getheaders() if k.lower() in ('location', 'set-cookie', 'x-served'))
    try:
        out = json.loads(raw)
    except ValueError:
        out = raw.decode('utf8', 'replace')[:4000]
    return r.status, out, h


def websocket(port, path):
    ws = WS.connect('127.0.0.1', port, path)
    ws.send(b'abcdef')
    small = ws.recv()
    big, got = bytes(range(256)) * 1000, b''
    ws.send(big)
    while len(got) < len(big):
        got += ws.recv()
    ws.send(b'still there', WS.PING)
    ws.send(b'xyz')
    last = ws.recv()
    ws.close()
    return small.decode(), sorted(got) == sorted(big), last.decode()


ME = {'Authorization': 'Bearer ' + ACC.sign(SECRET, {'id': '123456', 'name': 'zoe'})}
OLD = {'Authorization': 'Bearer ' + ACC.sign(SECRET, {'id': '123456', 'name': 'zoe'}, now=1000)}
FORGED = {'Authorization': 'Bearer ' + ACC.sign('other', {'id': '123456', 'name': 'zoe'})}
S = {'X-Session': 'S' * 24, 'X-Lang': 'fr'}
JOIN = {'save': 'zoe_1', 'password': 'pw'}
COMMON = [('GET', '/api/info'), ('GET', '/nothing'), ('GET', '/api/join'), ('POST', '/api/join', b'{bad'),
          ('GET', '/web8090/a/b.php?x=1&y=%20z', None, {'Cookie': 'PHPSESSID=q'}), ('POST', '/web80/login.php', b'u=1&p=2',
           {'Content-Type': 'application/x-www-form-urlencoded'}), ('GET', '/web8090/redirect'), ('GET', '/web8090/missing'),
          ('GET', '/web8090'), ('GET', '/ws/game'), ('GET', '/menus/none.js'), ('GET', '/menus/../panel.py'),
          ('GET', '/menus/api/remote'), ('GET', '/menus/api/game/shop', None, {'X-Lang': 'fr'}), ('GET', '/api/admin/recent'),
          ('GET', '/api/admin/recent', None, {'X-Key': 'no'})]
MENUS = [('GET', '/menus/api/game/shop', None, S), ('GET', '/menus/api/game/none', None, S), ('POST', '/menus/api/game/buy', {'lootId': 'x'}, S),
         ('GET', '/menus/api/none', None, S)]
OPEN = COMMON + [('GET', '/api/saves'), ('POST', '/api/auth/start', {}), ('GET', '/auth/discord/callback?state=x&code=y'), ('GET', '/api/me'),
                 ('POST', '/api/save/create', {'pilot': 'New One', 'company': 1}), ('POST', '/api/save/rename', {'save': 'zoe_1', 'name': 'x'}),
                 ('POST', '/api/save/delete', {'save': 'zoe_1'}),
                 ('POST', '/api/join', {'save': 'zoe_1'}), ('POST', '/api/join', dict(JOIN, password='no')), ('POST', '/api/join', dict(JOIN, save='none')),
                 ('POST', '/api/join', dict(JOIN, save='main_one')), ('POST', '/api/join', dict(JOIN, auto_login=True)), ('GET', '/api/saves')] \
    + MENUS + [('GET', '/api/profile?session=' + 'S' * 24), ('GET', '/api/profile?session=no'), ('POST', '/api/leave', {'session': 'S' * 24}),
               ('POST', '/api/leave', {'session': 'S' * 24})]
SIGNED = COMMON + [('GET', '/api/saves'), ('GET', '/api/saves', None, FORGED), ('GET', '/api/saves', None, OLD), ('GET', '/api/saves', None, ME),
                   ('GET', '/api/me', None, ME), ('GET', '/auth/discord/callback?state=x&code=y'), ('POST', '/api/auth/poll', {'state': 'x'}),
                   ('POST', '/api/join', JOIN), ('POST', '/api/join', dict(JOIN, save='other'), ME),
                   ('POST', '/api/save/rename', {'save': 'zoe_1', 'name': 'New name'}), ('POST', '/api/save/rename', {'save': 'other', 'name': 'x'}, ME),
                   ('POST', '/api/save/rename', {'save': 'zoe_1', 'name': '  '}, ME), ('POST', '/api/save/rename', {'save': 'zoe_1', 'name': ' New name '}, ME),
                   ('POST', '/api/save/create', {'pilot': 'Third', 'company': 1}, ME) , ('POST', '/api/join', JOIN, ME),
                   ('POST', '/api/save/delete', {'save': 'zoe_1'}, ME), ('POST', '/api/leave', {'session': 'S' * 24}),
                   ('POST', '/api/save/delete', {'save': 'zoe_1'}, ME), ('GET', '/api/saves', None, ME),
                   ('POST', '/api/save/create', {'pilot': 'ab', 'company': 1}, ME), ('POST', '/api/save/create', {'pilot': 'a<b>c', 'company': 1}, ME),
                   ('POST', '/api/save/create', {'pilot': 'Third', 'company': 9}, ME), ('POST', '/api/save/create', {'pilot': 'oTHER', 'company': 1}, ME),
                   ('POST', '/api/save/create', {'pilot': '-=[ Third ]=-', 'company': 2}, ME), ('GET', '/api/saves', None, ME),
                   ('POST', '/api/save/create', {'pilot': 'Fourth', 'company': 2}, ME),
                   ('POST', '/api/images', zipped({'dizin.json': '{"pages": []}'})), ('POST', '/api/images', b'not a zip', ME),
                   ('POST', '/api/images', zipped({'a.png': 'x'}), ME), ('POST', '/api/images', zipped({'../dizin.json': '{"pages": []}'}), ME),
                   ('POST', '/api/images', zipped({'dizin.json': '{}'}), ME), ('POST', '/api/images', zipped({'dizin.json': '{"pages": []}', 'a.exe': 'x'}), ME),
                   ('POST', '/api/images', zipped({'images/dizin.json': '{"pages": []}', 'images/a_1.png': 'x' * 5000}), ME),
                   ('POST', '/api/images', zipped({'dizin.json': '{"pages": []}'}), ME), ('GET', '/api/info')]


def plain(v):
    """Without what differs by nature: the client plugin (not shipped yet), the dates of a new save, parser wordings."""
    v = json.loads(json.dumps(v))
    if isinstance(v[1], dict):
        v[1].pop('plugin', None)
        if v[1].get('error') == 'request':
            v[1]['message'] = '...'
        for s in v[1].get('saves') or []:
            if 'Third' in str(s.get('pilot')):
                s['play_sec'] = 0
        v[1].pop('client_version', None)
    return v


def files(root):
    out = {}
    for d, _, names in os.walk(root):
        for n in names:
            rel = os.path.relpath(os.path.join(d, n), root)
            parts = rel.split(os.sep)
            if parts[0] == 'trash':
                parts[1] = parts[1][:-16]
            if parts[-1] in ('slot.json', 'dizin.json'):
                with open(os.path.join(d, n), encoding='utf8') as fh:
                    v = json.load(fh)
                v.pop('created', None)
                out['/'.join(parts)] = v
            elif parts[0] == 'game_images':
                out['/'.join(parts)] = os.path.getsize(os.path.join(d, n))
    return out


def scenario(name, requests, extra):
    tmp, procs, n = tempfile.mkdtemp(prefix='lo_gw_'), [], 0
    try:
        for side, port in PORTS.items():
            save = os.path.join(tmp, side)
            saves(save)
            logs = os.path.join(tmp, side + '_logs')
            os.makedirs(logs)
            cfg = dict({'port': port, 'address': '127.0.0.1', 'key': KEY, 'password': 'pw', 'name': 'Test', 'main': 'main_one'}, **extra)
            env = dict(os.environ, OO_GATEWAY=json.dumps(cfg), OO_SAVE_DIR=save, OO_LOG_DIR=logs, LO_ROOT=ROOT)
            cmd = [sys.executable, '-I', os.path.join(OO, 'server', 'remote_gateway.py')] if side == 'python' else [EXE, 'gateway', logs]
            procs.append(subprocess.Popen(cmd, env=env, stdout=open(os.path.join(tmp, side + '.txt'), 'w'), stderr=subprocess.STDOUT))
        for port in PORTS.values():
            for _ in range(100):
                try:
                    socket.create_connection(('127.0.0.1', port), 1).close()
                    break
                except OSError:
                    time.sleep(0.1)
        for r in requests:
            got = {}
            for side, port in PORTS.items():
                del CALLS[:]
                got[side] = plain(call(port, *r)) + [list(CALLS)]
            if VERBOSE:
                print(name, r[0], r[1], got['rust'][0], str(got['rust'][1])[:160])
            if json.dumps(got['python'], sort_keys=True) != json.dumps(got['rust'], sort_keys=True):
                n += 1
                print('DIFF %s: %s %s %s\n  python: %s\n  rust:   %s' % (name, r[0], r[1], str(r[2:3])[:120], str(got['python'])[:900], str(got['rust'])[:900]))
        for path in ('/ws/game', '/ws/chat'):
            a, b = (websocket(p, path) for p in PORTS.values())
            if a != b or not a[1]:
                n += 1
                print('DIFF %s: %s\n  python: %s\n  rust:   %s' % (name, path, a, b))
        a, b = (files(os.path.join(tmp, s)) for s in PORTS)
        if a != b:
            n += 1
            print('DIFF %s: files\n  python: %s\n  rust:   %s' % (name, a, b))
        return n, len(requests) + 3
    finally:
        for p in procs:
            p.terminate()
            p.wait()
        if n:
            for side in PORTS:
                with open(os.path.join(tmp, side + '.txt')) as fh:
                    print('--- %s\n%s' % (side, fh.read()[-1500:]))
        shutil.rmtree(tmp, ignore_errors=True)


for cls, port in ((Game, 8081), (Game, 7771), (Web, 8090), (Web, 80)):
    try:
        serve(cls, port)
    except PermissionError:
        sys.exit('port %d refused' % port)
total = checks = 0
for args in (('open', OPEN, {}), ('discord', SIGNED, {'url': 'https://play.example/', 'discord_id': '42', 'discord_secret': 's', 'secret': SECRET})):
    n, c = scenario(*args)
    total, checks = total + n, checks + c
print('%d checks, %d differences' % (checks, total))
sys.exit(bool(total))
