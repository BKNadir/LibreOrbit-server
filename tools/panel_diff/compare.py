"""Compares LibreOrbit's panel with OpenOrbit's: the same save, the same token, the settings endpoints' JSON.

Usage: python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <LibreOrbit root>
"""
import base64, difflib, json, os, re, shutil, socket, subprocess, sys, tempfile, time, urllib.request, zlib

OO, EXE, LO_ROOT = (os.path.abspath(a) for a in sys.argv[1:4])
PY_PORT, RS_PORT = 8083, 8084


def free(port):
    try:
        socket.create_connection(("127.0.0.1", port), 0.2).close()
        return False
    except OSError:
        return True


def wait(port, proc, timeout=40):
    end = time.time() + timeout
    while time.time() < end:
        if proc.poll() is not None:
            err = proc.stderr.read().decode("utf8", "replace") if proc.stderr else ""
            raise SystemExit("panel exited: %s\n%s" % (proc.returncode, err[-2000:]))
        try:
            if token(port):
                return
        except Exception:
            pass
        time.sleep(0.1)
    raise SystemExit("%s did not open" % port)


def token(port):
    html = urllib.request.urlopen("http://127.0.0.1:%d/index.html" % port, timeout=10).read().decode("utf8")
    m = re.search(r'name="panel-token" content="([0-9a-f]+)"', html)
    return m.group(1) if m else None


def call(port, token, path, body=None):
    req = urllib.request.Request("http://127.0.0.1:%d%s" % (port, path), method="POST" if body is not None else "GET")
    req.add_header("X-Panel-Token", token)
    data = None
    if body is not None:
        data = json.dumps(body).encode("utf8")
        req.add_header("Content-Type", "application/json")
        req.add_header("Origin", "http://127.0.0.1:%d" % port)
    try:
        with urllib.request.urlopen(req, data=data, timeout=20) as r:
            return json.loads(r.read())
    except urllib.error.HTTPError as e:
        return {"__status": e.code, **json.loads(e.read() or b"{}")}


def save(root):
    p = os.path.join(root, "save")
    slot = os.path.join(p, "slots", "main")
    os.makedirs(slot)
    subprocess.run([sys.executable, "-I", os.path.join(OO, "server", "panel", "profile_tool.py"), "new",
                    os.path.join(slot, "profile.json"), "Tester", "1"], check=True, capture_output=True)
    other = os.path.join(p, "slots", "other")
    os.makedirs(other)
    subprocess.run([sys.executable, "-I", os.path.join(OO, "server", "panel", "profile_tool.py"), "new",
                    os.path.join(other, "profile.json"), "Other", "1"], check=True, capture_output=True)
    with open(os.path.join(other, "settings.json"), "w", encoding="utf8") as fh:
        json.dump({"npc_damage": 3.0, "credits": 2.0}, fh)
    with open(os.path.join(p, "panel.json"), "w", encoding="utf8") as fh:
        json.dump({"active_save": "main", "lang": "en", "setup_done": True}, fh)
    return p


def start(kind, save_dir, port, logs):
    # OpenOrbit opens its page in the browser when asked to show its window (/api/show, /api/goster): not in the user's
    env = dict(os.environ, OO_SAVE_DIR=save_dir, BROWSER="true")
    if kind == "python":
        cmd = [sys.executable, "-I", os.path.join(OO, "server", "panel", "panel.py"), "--no-window", "--port=%d" % port]
    else:
        cmd = [EXE, "panel", "--port=%d" % port, "--frontend=%s" % os.path.join(LO_ROOT, "frontend", "openorbit")]
    return subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)


def assembly_steps():
    """World Editor > Assembly: recipes and upgrade levels, accepted and refused."""
    with open(os.path.join(OO, "server", "data", "recipes.json"), encoding="utf8") as fh:
        recipes = json.load(fh)["recipes"]
    with open(os.path.join(OO, "server", "data", "client_items.json"), encoding="utf8") as fh:
        client = json.load(fh)
    key = next(k for k in recipes if not k.startswith("recipe_recipe-test"))
    part, result = next(iter(recipes[key]["parts"])), next(iter(recipes[key]["result"]))
    free = next(k for k in client["upgrades"] if not k.endswith("-cbs"))
    cbs = next(k for k in client["upgrades"] if k.endswith("-cbs"))
    item = next(l for l in client["upgrades"][free]["items"] if client["items"].get(l, {}).get("upgrade"))
    kind = client["items"][item]["upgrade"][0]["type"]
    r, u = "recipes.json", "upgrades"
    return [
        (r, "/recipes/" + key, {"duration_sec": 5.5, "parts": {part: "3"}}),
        (r, "/recipes/" + key, {"disabled": True}),
        (r, "/recipes/recipe_custom_1", {"duration_sec": 10 ** 9, "parts": {part: 0}, "result": {"ammunition_laser_ucb-100": 50}}),
        (r, "/recipes/recipe_custom_2", {"parts": {part: 1}, "result": {result: 1}}),
        (r, "/recipes/recipe_custom_3", {"parts": {part: 1}}),
        (r, "/recipes/recipe_custom_3", {"parts": {part: 1, "unknown": 2}, "result": {result: 1}}),
        (r, "/recipes/recipe_custom_3", {"parts": {part: "x"}, "result": {result: 1}}),
        (r, "/recipes/recipe_other", {"parts": {part: 1}, "result": {result: 1}}),
        (r, "/recipes/recipe_custom_1", {"$delete": True}),
        (u, "/classes/" + free, {"max_level": 25, "growth": 1.23456}),
        (u, "/classes/" + free, {"max_level": 1}),
        (u, "/classes/" + free, {"max_level": 500, "growth": 9}),
        (u, "/classes/" + free, {"growth": 2}),
        (u, "/classes/" + cbs, {"max_level": 30}),
        (u, "/classes/upgrade_none", {"max_level": 30}),
        (u, "/bonus/" + item, {kind: 2.5, "OTHER": 1}),
        (u, "/bonus/" + item, {kind: "abc"}),
        (u, "/bonus/unknown", {kind: 1}),
        (u, "/other/x", {}),
    ]


ASSEMBLY = assembly_steps()


def station_steps():
    """Battle Stations of a save: every operation, accepted and refused (one list of operations per request)."""
    with open(os.path.join(OO, "server", "data", "cbs.json"), encoding="utf8") as fh:
        mods = json.load(fh)["modules"]
    hull = next(l for l, m in mods.items() if m["type"] == 2)
    shield = next(l for l, m in mods.items() if m["type"] == 3)
    out = [l for l, m in mods.items() if m["type"] not in (2, 3)]
    first = 157500001

    def op(operation, **f):
        return dict(f, operation=operation)

    return [
        [op("cbs_add", lootId=hull, level=2, count=2), op("cbs_add", lootId=shield), op("cbs_add", lootId=out[0], level=99),
         op("cbs_add", lootId=out[1], level="4", count=4)],                                      # ids: 1-2 hull, 3 shield, 4, 5-8
        [op("cbs_add", lootId="unknown")],
        [op("cbs_add", lootId=hull, level="x")],
        [op("cbs_build", asteroid=1)],
        [op("cbs_fit", asteroid=1, slot=0, id=first)],
        [op("cbs_fit", asteroid=1, slot=1, id=first)],
        [op("cbs_fit", asteroid=1, slot=2, id=first + 1)],
        [op("cbs_fit", asteroid=1, slot=1, id=first + 2), op("cbs_fit", asteroid=1, slot=2, id=first + 3)],
        *[[op("cbs_fit", asteroid=1, slot=3 + i, id=first + 4 + i)] for i in range(4)],
        [op("cbs_fit", asteroid=1, slot=3, id=999)],
        [op("cbs_fit", asteroid=999, slot=3, id=first)],
        [op("cbs_deflector", asteroid=1, on=True)],
        [op("cbs_build", asteroid=1)],
        [op("cbs_unfit", asteroid=1, slot=0)],
        [op("cbs_unfit", asteroid=1, slot=3)],
        [op("cbs_deflector", asteroid=1, on=False)],
        [op("cbs_level", ids=[first, first + 4], level=15)],
        [op("cbs_repair", all=True), op("cbs_repair", ids=[first])],
        [op("remove_cbs", ids=[first, first + 4, 5])],
        [op("cbs_dismantle", asteroid=1)],
        [op("pilot", name="Nope")],
        [],
    ]


STATIONS = station_steps()


STEPS = [
    ("GET", "/api/client", None),
    ("GET", "/api/status", None),
    ("GET", "/api/ports", None),
    ("POST", "/api/ports/close", {"pid": 1}),
    ("GET", "/api/supporters", None),
    ("GET", "/api/live", None),
    ("GET", "/api/friend", None),
    ("POST", "/api/friend/public_ip", {}),
    ("POST", "/api/friend/kick", {"session": "x"}),
    ("POST", "/api/friend/leave", {}),
    ("POST", "/api/friend/settings", {"password": "pw", "max_count": 3, "world": "standard"}),
    ("GET", "/api/friend", None),
    ("POST", "/api/friend/public_ip", {}),
    ("POST", "/api/friend/kick", {"session": "x"}),
    ("POST", "/api/friend/leave", {}),
    ("GET", "/api/editor/catalog", None),
    ("GET", "/api/editor?id=main", None),
    ("GET", "/api/item_info", None),
    ("GET", "/api/protocol", None),
    ("GET", "/api/patch", None),
    ("GET", "/api/engine", None),
    ("GET", "/api/season_banners", None),
    ("GET", "/api/seasons", None),
    ("POST", "/api/seasons", {"season": "2023-05"}),
    ("GET", "/api/seasons", None),
    ("POST", "/api/seasons", {"season": "2023-05"}),
    ("POST", "/api/seasons", {"season": "1999-01"}),
    ("POST", "/api/show", {}),
    ("POST", "/api/closed", {}),
    ("GET", "/api/worlds", None),
    ("GET", "/api/world", None),
    ("GET", "/api/world?world=standard", None),
    ("GET", "/api/world?world=missing", None),
    ("GET", "/api/world/items", None),
    ("POST", "/api/world/create", {"name": "Test world", "description": "d", "cover": "ice"}),
    ("GET", "/api/world?world=test_world", None),
    ("POST", "/api/world/update", {"id": "test_world", "name": "Test world 2", "cover": "ice"}),
    ("POST", "/api/world/new_quest", {"world": "test_world", "name": "Test quest", "level": 5,
                                       "targets": [{"type": "hunt", "matches": ["npc_1"], "target": 3},
                                                   {"type": "exploring", "matches": ["1-2"], "target": 1}],
                                       "rewards": [[1, 10]]}),
    ("GET", "/api/world/section?world=test_world&section=quests", None),
    ("POST", "/api/world/copy", {"id": "test_world", "name": "Test copy"}),
    ("GET", "/api/worlds", None),
    ("POST", "/api/world/discard_draft", {}),
    ("POST", "/api/world/undo", {"world": "standard", "section": "maps"}),
    ("POST", "/api/world/code", {"world": "test_world"}),
    ("POST", "/api/world/code", {"world": "standard"}),
    ("POST", "/api/world/delete", {"id": "test_world"}),
    ("GET", "/api/worlds", None),
    ("GET", "/api/world/section?section=maps", None),
    ("GET", "/api/world/section?world=standard&section=maps", None),
    ("GET", "/api/world/section?section=economy", None),
    ("GET", "/api/world/section?world=standard&section=economy", None),
    ("GET", "/api/world/section?section=boxes", None),
    ("GET", "/api/world/section?world=standard&section=boxes", None),
    ("GET", "/api/world/section?section=events", None),
    ("GET", "/api/world/section?world=standard&section=events", None),
    ("GET", "/api/world/section?section=auction", None),
    ("GET", "/api/world/section?world=standard&section=auction", None),
    ("GET", "/api/world/section?section=alien_spawns", None),
    ("GET", "/api/world/section?world=standard&section=alien_spawns", None),
    ("GET", "/api/world/section?section=quests", None),
    ("GET", "/api/world/section?world=standard&section=quests", None),
    ("GET", "/api/world/quest?id=20000", None),
    ("POST", "/api/world/patch", {"file": "quests.json", "route": "/quests/20000",
                                  "value": {"root": {"modifier": []}, "level": 5, "rewards": [], "previous": [],
                                            "off": False, "title": "Patched quest"}}),
    ("POST", "/api/world/patch", {"file": "boxes.json", "route": "/boxes/PIRATE_BOOTY", "value": {"count": 2}}),
    ("POST", "/api/world/patch", {"file": "npc.json", "route": "/types/custom_1", "value": {"$delete": True}}),
    ("POST", "/api/world/quest", {"id": "20000", "changes": {"level": 7, "off": True, "title": "Edited quest",
                                                              "previous": [], "rewards": [[1, 5]]}}),
    ("GET", "/api/world/quest?id=20000", None),
    ("POST", "/api/world/patch", {"file": "quests.json", "route": "/quests/20000",
                                  "value": {"root": {"modifier": []}, "level": 5, "rewards": [], "previous": [],
                                            "off": False, "title": "Patched quest"}}),
    ("POST", "/api/world/patch", {"file": "boxes.json", "route": "/boxes/PIRATE_BOOTY", "value": {"count": 2}}),
    ("POST", "/api/world/patch", {"file": "npc.json", "route": "/types/custom_1", "value": {"$delete": True}}),
    ("GET", "/api/world/quest?id=missing", None),
    ("GET", "/api/world/section?section=gates", None),
    ("GET", "/api/world/section?world=standard&section=gates", None),
    ("GET", "/api/world/section?section=shop", None),
    ("GET", "/api/world/section?world=standard&section=shop", None),
    ("GET", "/api/world/section?section=unknown", None),
    ("GET", "/api/world/map?id=1", None),
    ("GET", "/api/world/map?id=16", None),
    ("GET", "/api/world/map?id=missing", None),
    ("POST", "/api/saves/world", {"id": "main", "world": "standard"}),
    ("GET", "/api/settings", None),
    ("POST", "/api/settings", {"values": {"npc_damage": 0.5, "credits": 3.5, "unknown_key": 1}}),
    ("POST", "/api/panel_settings", {"values": {"width": 1600, "backup_count": 5}}),
    ("GET", "/api/client", None),
    ("POST", "/api/panel_settings", {"values": {"unknown": 1}}),
    ("POST", "/api/client/auto", {}),
    ("POST", "/api/client/close", {}),
    ("POST", "/api/multi/open", {"record": "main"}),
    ("POST", "/api/multi/open", {"record": "missing"}),
    ("POST", "/api/multi/close", {"record": "main"}),
    ("POST", "/api/multi/close_all", {}),
    ("GET", "/api/settings", None),
    ("POST", "/api/settings/reset", {"keys": ["npc_damage"]}),
    ("POST", "/api/settings/presets", {"name": "casual"}),
    ("POST", "/api/settings/copy", {"source": "other"}),
    ("POST", "/api/settings/save_template", {"name": "mine", "description": "test"}),
    ("POST", "/api/settings/export_code", {"name": "mine"}),
    ("POST", "/api/settings/import_check", {"code": "__last_code__"}),
    ("POST", "/api/settings/import_template", {"code": "__last_code__", "name": "imported"}),
    ("POST", "/api/settings/delete_template", {"name": "mine"}),
    ("GET", "/api/settings", None),
    ("GET", "/api/saves", None),
    ("POST", "/api/saves/rename", {"id": "main", "name": "Renamed"}),
    ("POST", "/api/saves/note", {"id": "main", "note": "hello"}),
    ("GET", "/api/saves", None),
    ("POST", "/api/saves/active", {"id": "other"}),
    ("POST", "/api/saves/copy", {"id": "main", "name": "Copy of main"}),
    ("GET", "/api/saves", None),
    ("POST", "/api/saves/delete", {"id": "other"}),
    ("POST", "/api/saves/undo", {"file": "__last_file__"}),
    ("POST", "/api/saves/empty_trash", {}),
    ("POST", "/api/saves/new", {"name": "New save", "pilot": "Newbie", "company": 1, "credits": 1234, "level": 5, "set_active": False}),
    ("POST", "/api/backups/buy", {"id": "main", "note": "first"}),
    ("GET", "/api/backups?id=main", None),
    ("POST", "/api/backups/note", {"id": "main", "file": "__last_backup__", "note": "second"}),
    ("GET", "/api/backups?id=main", None),
    ("POST", "/api/backups/restore", {"id": "main", "file": "__last_backup__"}),
    ("GET", "/api/backups?id=main", None),
    ("POST", "/api/backups/delete", {"id": "main", "file": "__last_backup__"}),
    ("POST", "/api/backups/new_save", {"id": "main", "file": "__safety__"}),
    ("GET", "/api/saves", None),
    ("GET", "/api/game/shop", None),
    ("GET", "/api/game/hangar?ship=1", None),
    ("GET", "/api/game/auction", None),
    ("POST", "/api/game/buy", {"lootId": "x", "amount": 1}),
    ("POST", "/api/game/hangar/move", {}),
    ("GET", "/api/events", None),
    ("POST", "/api/events", {"changes": {"spaceball": "off", "prometheus": "on", "unknown": "on"}}),
    ("GET", "/api/game/shop", None),
    ("GET", "/api/game/hangar?ship=1", None),
    ("GET", "/api/game/auction", None),
    ("POST", "/api/game/buy", {"lootId": "x", "amount": 1}),
    ("POST", "/api/game/hangar/move", {}),
    ("GET", "/api/events", None),
    ("POST", "/api/events", {"durations": {"winter": 40, "halloween": "3", "spaceball": 5, "agatus": None, "unknown": 3}}),
    ("GET", "/api/calendar?start=%d&bit=%d" % (int(time.time()), int(time.time()) + 7 * 86400), None),
    ("GET", "/api/saves/admin?id=main", None),
    ("POST", "/api/saves/admin", {"id": "main", "values": {"admin_mode": True, "admin_chat": False}}),
    ("GET", "/api/game/shop", None),
    ("GET", "/api/game/hangar?ship=1", None),
    ("GET", "/api/game/auction", None),
    ("POST", "/api/game/buy", {"lootId": "x", "amount": 1}),
    ("POST", "/api/game/hangar/move", {}),
    ("GET", "/api/events", None),
    ("POST", "/api/events", {"changes": {"spaceball": "off", "prometheus": "on", "unknown": "on"}}),
    ("GET", "/api/game/shop", None),
    ("GET", "/api/game/hangar?ship=1", None),
    ("GET", "/api/game/auction", None),
    ("POST", "/api/game/buy", {"lootId": "x", "amount": 1}),
    ("POST", "/api/game/hangar/move", {}),
    ("GET", "/api/events", None),
    ("GET", "/api/calendar?start=%d&bit=%d" % (int(time.time()), int(time.time()) + 7 * 86400), None),
    ("POST", "/api/events", {"changes": {}, "reset_durations": True}),
    ("GET", "/api/saves/admin?id=main", None),
    ("GET", "/api/world/section?world=standard&section=assembly", None),
    *[("POST", "/api/world/patch", {"file": f, "route": r, "value": v}) for f, r, v in ASSEMBLY],
    ("GET", "/api/world/section?world=standard&section=assembly", None),
    ("GET", "/api/world/cbs?slot=main", None),
    ("GET", "/api/world/cbs?slot=none", None),
    *[("POST", "/api/world/cbs", {"slot": "main", "ops": ops}) for ops in STATIONS],
    ("POST", "/api/world/cbs", {"slot": "none", "ops": STATIONS[0]}),
    ("GET", "/api/world/cbs?slot=main", None),
    ("POST", "/api/editor/apply", {"id": "main", "ops": [
        {"operation": "cbs_add", "lootId": "module_ltm-lr", "level": 3, "count": 2},
        {"operation": "cbs_fit", "asteroid": 3, "slot": 0, "id": 157500002}]}),
    ("POST", "/api/editor/discard", {"id": "main"}),
    # Last: both panels stop when they answer it.
    ("POST", "/api/world/patch", {"file": "npc.json", "route": "/maps/1/bonus_boxes", "value": 5}),
    ("POST", "/api/world/patch", {"file": "npc.json", "route": "/maps/1/npc",
                                  "value": [{"tip": "84", "count": 2, "region": [1000, 2000, 500]}]}),
    ("POST", "/api/world/patch", {"file": "map_layout.json", "route": "/maps/1",
                                  "value": {"safe": [[100, 200, 300]], "portals": {"1": [500, 600]}}}),
    ("POST", "/api/world/patch", {"file": "shop", "route": "/products/package_s-os-01",
                                  "value": {"price": 5, "currency": "C", "on_sale": False}}),
    ("POST", "/api/world/patch", {"file": "items.json", "route": "/ores/respawn_sec", "value": [20, 40]}),
    ("POST", "/api/world/patch", {"file": "items.json", "route": "/ores/maps/1-1", "value": {"0": 3}}),
    ("POST", "/api/world/patch", {"file": "social.json", "route": "/auction/lots",
                                  "value": [["currency_credits", "other", "day", 5, True, 100]]}),
    ("POST", "/api/world/patch", {"file": "npc.json", "route": "/types/custom_1",
                                  "value": {"name": "Test alien", "hp": 10, "shield": 5, "damage": 2, "speed": 100,
                                            "aggressive": True, "reward": {"ep": 1, "honor": 2, "credits": 3, "uridium": 4},
                                            "cargo": {"1": 2}, "model": "152"}}),
    ("POST", "/api/world/patch", {"file": "gates.json", "route": "/gates/alpha",
                                  "value": {"part": 2, "hp": 5000, "reward": {"ep": 10, "uridium": 20,
                                                                              "ammunition": {"currency_credits": 1}},
                                            "waves": [{"alien_spawns": [{"count": 3}]}]}}),
    ("POST", "/api/world/patch", {"file": "events.json", "route": "/events/halloween",
                                  "value": {"world_status": "off", "map": {"maps": ["X-2", "X-3"], "quota": {"X-2": 5},
                                                                            "boss": {"count": 2, "duration_sec": 600},
                                                                            "alien_spawns": [{"count": 3}]}}}),
    ("POST", "/api/editor/apply", {"id": "main", "ops": [{"operation": "pilot", "name": "Edited",
                                                            "credits": 5000, "level": 7, "premium": True}]}),
    ("GET", "/api/editor?id=main", None),
    ("POST", "/api/editor/save", {"id": "main"}),
    ("GET", "/api/editor?id=main", None),
    ("POST", "/api/editor/discard", {"id": "main"}),
    ("POST", "/api/goster", {}),
    ("POST", "/api/server/stop", {}),
    ("POST", "/api/close", {}),
]


def decode_code(code):
    rest = code.split(".", 1)[1]
    raw = zlib.decompress(base64.urlsafe_b64decode(rest + "=" * (-len(rest) % 4)))
    return json.loads(raw)


def normalize(path, r):
    """Timestamps and the settings code's compression bytes are per-run; the rest is compared."""
    r = json.loads(json.dumps(r))
    for k in ("last_save", "created", "save_created", "last_played", "deletion", "uptime_sec"):
        if isinstance(r, dict) and isinstance(r.get(k), str):
            r[k] = "<time>"
    if isinstance(r, dict) and isinstance(r.get("file"), str):
        r["file"] = re.sub(r"_\d{8}_\d{6}$", "_<time>", r["file"])
    def scrub_backup_name(x, key=None):
        if key in ("time", "created", "update", "last_save", "save_created", "last_played") and isinstance(x, str):
            return "<time>"
        if isinstance(x, str):
            return re.sub(r"(auto|manual|before)_\d{8}_\d{6}(_\d+)?\.json",
                          lambda m: m.group(1) + "_<time>.json", x)
        if isinstance(x, dict):
            return {k: scrub_backup_name(v, k) for k, v in x.items()}
        if isinstance(x, list):
            return [scrub_backup_name(v) for v in x]
        return x

    r = scrub_backup_name(r)
    if isinstance(r, dict) and isinstance(r.get("entries"), list):
        for e in r["entries"]:
            for k in ("last_save", "created", "save_created", "last_played"):
                if isinstance(e.get(k), str):
                    e[k] = "<time>"
    if isinstance(r, dict) and isinstance(r.get("trash"), list):
        for e in r["trash"]:
            for k in ("deletion",):
                if isinstance(e.get(k), str):
                    e[k] = "<time>"
            if isinstance(e.get("file"), str):
                e["file"] = re.sub(r"_\d{8}_\d{6}$", "_<time>", e["file"])
    def scrub_paths(x):
        if isinstance(x, str):
            return re.sub(r"/tmp/lo_panel_[^/]+/(python|rust)", "<save>", x)
        if isinstance(x, dict):
            return {k: scrub_paths(v) for k, v in x.items()}
        if isinstance(x, list):
            return [scrub_paths(v) for v in x]
        return x

    if path == "/api/seasons" and isinstance(r, dict):
        # The banners are downloaded from the official CDN in the background: their paths and the loading flag
        # depend on the network and on what an earlier run already downloaded.
        r.pop("banners_loading", None)
        for e in r.get("seasons", []):
            if isinstance(e, dict):
                e.pop("banner", None)
                e.pop("left_sec", None)
    r = scrub_paths(r)
    def scrub(x, key=None):
        if isinstance(x, dict):
            return {k: scrub(v, k) for k, v in x.items()}
        if isinstance(x, list):
            return [scrub(v) for v in x]
        if isinstance(x, (int, float)) and not isinstance(x, bool) and abs(x) >= 1e9:
            return "<ts>"
        if key == "size" and isinstance(x, int):
            return "<size>"      # a profile's byte size moves with the timestamps it records
        if key in ("now", "start", "bit", "time_left_sec", "pass_left_sec", "next_day", "left_sec") and isinstance(x, (int, float)):
            return "<time>"
        return x

    # Backups created in the same second are ordered by type in OpenOrbit; across a second boundary the order changes
    # with the clock: sort them for the comparison.
    if isinstance(r, dict) and isinstance(r.get("entries"), list) and any(
            isinstance(e, dict) and "kind_name" in e for e in r["entries"]):
        r["entries"].sort(key=lambda e: (e.get("type", ""), e.get("file", "")))
    # Worlds with the same update second are ordered by the file system in OpenOrbit: sort them by id.
    if isinstance(r, dict) and isinstance(r.get("entries"), list) and any(
            isinstance(e, dict) and "cover" in e for e in r["entries"]):
        r["entries"].sort(key=lambda e: e.get("id", ""))
    r = scrub(r)
    if not isinstance(r, dict):
        return r
    if path.endswith("export_code") and "code" in r:
        try:
            r["decoded"] = decode_code(r.pop("code"))
        except Exception as e:
            r["decoded"] = "<undecodable: %s>" % e
    if path.endswith("import_check"):
        r.pop("code", None)
    if path.endswith("world/code") and "code" in r:
        try:
            rest = r.pop("code").split(":", 1)[1]
            r["decoded"] = json.loads(zlib.decompress(base64.urlsafe_b64decode(rest + "=" * (-len(rest) % 4))))
            r["decoded"]["date"] = "<time>"
        except Exception as e:
            r["decoded"] = "<undecodable: %s>" % e
    return r


def main():
    for port in (PY_PORT, RS_PORT):
        if not free(port):
            raise SystemExit("port %d is in use" % port)
    tmp = tempfile.mkdtemp(prefix="lo_panel_")
    try:
        base = save(tmp)
        results = {}
        for kind, port in (("python", PY_PORT), ("rust", RS_PORT)):
            save_dir = os.path.join(tmp, kind)
            shutil.copytree(base, save_dir)
            log = os.path.join(tmp, "%s.log" % kind)
            proc = start(kind, save_dir, port, log)
            try:
                wait(port, proc)
                tok = token(port)
                if not tok:
                    raise SystemExit("%s: no panel token" % kind)
                out = []
                ctx = {}
                beat = 0
                for method, path, body in STEPS:
                    body = (json.loads(json.dumps(body).replace("__last_code__", ctx.get("code", ""))
                                       .replace("__last_file__", ctx.get("file", ""))
                                       .replace("__last_backup__", ctx.get("backup", ""))
                                       .replace("__safety__", ctx.get("safety", ""))
                                       ) if body is not None else None)
                    try:
                        if time.time() - beat > 5:
                            beat = time.time()
                            call(port, tok, "/api/status")      # an open page's heartbeat: without it the panel closes itself
                        r = call(port, tok, path, (body if body is not None else {}) if method == "POST" else None)
                    except OSError as e:
                        raise SystemExit("%s: %s %s: %r" % (kind, method, path, e))
                    if path.endswith("export_code") and isinstance(r, dict):
                        ctx["code"] = r.get("code")
                    if path.endswith("saves/delete") and isinstance(r, dict):
                        ctx["file"] = r.get("file")
                    if path.endswith("backups/buy") and isinstance(r, dict):
                        ctx["backup"] = r.get("file")
                    if path.endswith("backups/restore") and isinstance(r, dict):
                        ctx["safety"] = r.get("safety")
                    out.append((method + " " + path, normalize(path, r)))
                results[kind] = out
                if '--dump' in sys.argv[4:]:
                    with open(os.path.join(tmp, kind + '_results.json'), 'w', encoding='utf8') as fh:
                        json.dump(out, fh)
            finally:
                proc.terminate()
                try:
                    proc.wait(5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                time.sleep(0.5)
        diffs = 0
        for (step, a), (_, b) in zip(results["python"], results["rust"]):
            if a == b:
                continue
            # The panel's own fields depend on the installation (version, paths, pid) and the manager.
            for k in ("server_running",):
                if isinstance(a, dict) and isinstance(b, dict):
                    a.pop(k, None)
                    b.pop(k, None)
            if a == b:
                continue
            diffs += 1
            print("DIFF %s" % step)
            sa = json.dumps(a, indent=1, sort_keys=True).splitlines()
            sb = json.dumps(b, indent=1, sort_keys=True).splitlines()
            for line in list(difflib.unified_diff(sa, sb, "python", "rust", lineterm=""))[:40]:
                print(line)
        print("%d steps, %d differences" % (len(STEPS), diffs))
        sys.exit(1 if diffs else 0)
    finally:
        if '--keep' in sys.argv[4:]:
            print("kept: %s" % tmp)
        else:
            shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
