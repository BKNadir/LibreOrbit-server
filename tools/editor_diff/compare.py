"""Compares the character editor's operations: the same save and the same operations in OpenOrbit's panel and in LibreOrbit's, then the
answer (the editor's view, the notes, the refusals) and the whole draft profile after each step.

Usage: python3 -I compare.py <OpenOrbit checkout> <libreorbit executable> <LibreOrbit root>

An item is written "@<lootId>#<n>": the nth item of that kind in the draft (from 0). The random rolls (unstable modules, particle items,
resonators) differ by nature: their shape is compared, then OpenOrbit's rolls are copied into LibreOrbit's draft.
"""
import difflib, json, os, re, shutil, sys, tempfile, time

sys.dont_write_bytecode = True
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(HERE), "panel_diff"))
import compare as PANEL       # noqa: E402

ROLLED = ("unstable", "particle", "resonators", "qfc")
TIMES = {"now", "heat_time", "created", "last_save", "last_login", "time", "t", "start", "heat_cooldown", "insertDate"}
SHIP, GOLIATH, VENGEANCE = "3710086", "ship_goliath", "ship_vengeance"
LF4, SHIELD = "equipment_weapon_laser_lf-4", "equipment_generator_shield_sg3n-b02"
REPBOT, REP2 = "equipment_extra_repbot_rep-4", "equipment_extra_repbot_rep-2"
CPU, HMD = "equipment_extra_cpu_sle-01", "equipment_extra_hmd-07"
UNSTABLE, STABLE = "equipment_shipupgrade_dmg-x1", "equipment_shipupgrade_dmg-gp01"
QFC, CANNON = "equipment_core_ax-10", "equipment_weapon_cannon_c-helios"
STRIKE, STRIKE2 = "equipment_xenoresonator_c-strike-resonator", "equipment_xenoresonator_uc-strike-resonator"
GEAR, PROTOCOL, PETLASER = "equipment_petgear_g-al1", "equipment_aiprotocol_ai-cr1", "equipment_weapon_laser_lf-p01"
HAVOC, HERCULES, LOOK = "drone_designs_havoc", "drone_designs_hercules", "drone_designs_bat-red"


def op(operation, /, **f):
    return dict(f, operation=operation)


def carry(item, target="ship", ship="$" + GOLIATH, way="equip", **f):
    return op("carry", item=item, target=target, ship=ship, direction=way, **f)


# "$<lootId>": the id of that ship; "!<n>": the uid of the nth drone
# What every part starts from: ships, drones and items, the two configs of the first ship emptied (a reward fits itself)
PREPARE = [
    [op("give", items=[[GOLIATH, 1], [VENGEANCE, 1], ["drone_iris", 1], ["drone_iris", 1], ["drone_flax", 1]]),
     op("give", items=[[LF4, 6], [SHIELD, 5], [REPBOT, 1], [CPU, 2], [HMD, 1], [STABLE, 2], [UNSTABLE, 2], [QFC, 1], [CANNON, 1]]),
     op("give", items=[[HAVOC, 2], [HERCULES, 1], [LOOK, 1], [GEAR, 2], [PROTOCOL, 2], [PETLASER, 2], [STRIKE, 1], [STRIKE2, 1]]),
     op("give", items=[["ammunition_laser_ucb-100", 500], ["resource_logfile", 400], ["booster_dmg-b01", 1], ["ship_goliath_design_amber", 1]])],
    [op("give", items=[[LF4, 2]], equip={"ship": "$" + GOLIATH, "config": 2, "target": "ship"})],
    [op("clean_up", ship=SHIP, config=1), op("clean_up", ship=SHIP, config=2)],
]
PET = [op("pet", give=True, name="Rex")]
UID = [op("rng", item="@%s#0" % QFC, ship=GOLIATH), op("rng", item="@%s#0" % UNSTABLE, ships=[GOLIATH, VENGEANCE])]
PARTS = {
    "pilot, rewards": [
        [op("pilot", name=" -=[ ]=- ", credits="12.7", uridium=5, honor=-3, level=9, premium=True)],
        [op("pilot", name="a|b")], [op("pilot", name="ab")], [op("pilot", credits="x")], [op("pilot", company=7)],
        [op("pilot", company=2, ep=123456)], [op("pilot", level=999)],
        [op("give", items=[[GOLIATH, 1], [VENGEANCE, 1], ["drone_iris", 1], ["drone_iris", 1], ["drone_flax", 1]])],
        [op("give", items=[[GOLIATH, 1]])], [op("give", items=[["nothing", 1]])],
        [op("give", items=[[LF4, 6], [SHIELD, 5], [REPBOT, 1], [CPU, 2], [HMD, 1], [STABLE, 2]])],
        [op("give", items=[[UNSTABLE, 2]])],
        [op("give", items=[[HAVOC, 2], [HERCULES, 1], [LOOK, 1], [GEAR, 2], [PROTOCOL, 2], [PETLASER, 2]])],
        [op("give", items=[["ammunition_laser_ucb-100", 500], ["resource_logfile", 400], ["booster_dmg-b01", 1], ["ship_goliath_design_amber", 1]])],
        [op("give", items=[[QFC, 1]])], [op("give", items=[[CANNON, 1]])], [op("give", items=[[STRIKE, 1], [STRIKE2, 1]])],
        [op("give", items=[[LF4, 2]], equip={"ship": "$" + GOLIATH, "config": 2, "target": "ship"})],
        [op("give", items=[[LF4, 3]], equip={"ship": "$" + GOLIATH, "config": 2, "target": "drone", "drone": "!0"})],
    ],
    "hangar": PREPARE + [
        # ship slots
        [carry("@%s#1" % LF4)], [carry("@%s#1" % LF4)], [carry("@%s#1" % LF4, config=2)], [carry("@%s#1" % LF4, ship="$" + VENGEANCE)],
        [carry("@%s#0" % REPBOT), carry("@%s#0" % HMD)], [carry("@%s#0" % REP2)], [carry("@%s#0" % CPU)], [carry("@%s#1" % CPU)],
        [carry("@%s#0" % STABLE)], [carry("@%s#1" % STABLE)], [carry("@%s#0" % STABLE, ship="$" + VENGEANCE)],
        [carry("@%s#0" % UNSTABLE)], [carry("@%s#1" % UNSTABLE, ship="$" + VENGEANCE)],
        [carry("@%s#0" % QFC)], [carry("@%s#0" % CANNON)], [carry("@%s#0" % STRIKE)], [carry("@%s#0" % STRIKE2)],
        [carry("@%s#0" % PETLASER)], [carry("@%s#0" % HAVOC)], [carry("@%s#0" % GEAR)], [carry("999")], [carry("@%s#0" % LF4, ship="1")],
        # drones
        [carry("@%s#0" % SHIELD, "drone", drone="!0")], [carry("@%s#1" % SHIELD, "drone", drone="!0")],
        [carry("@%s#2" % SHIELD, "drone", drone="!0")], [carry("@%s#0" % HMD, "drone", drone="!1")],
        [carry("@%s#0" % HAVOC, "drone", drone="!0"), carry("@%s#0" % LOOK, "drone", drone="!0")],
        [carry("@%s#0" % HERCULES, "drone", drone="!0")], [carry("@%s#0" % SHIELD, "drone", way="kick", drone="!0")],
        [carry("@%s#2" % SHIELD, "drone", drone="4242")], [carry("@%s#0" % STABLE, "drone", drone="!0")],
        # P.E.T.
        [op("pet", level=3)], [carry("@%s#0" % GEAR, "pet")], [op("pet", give=True, name="Rex")], [carry("@%s#0" % GEAR, "pet")],
        [carry("@%s#1" % GEAR, "pet")], [carry("@%s#0" % PETLASER, "pet")], [carry("@%s#1" % PETLASER, "pet", set="heat")],
        [carry("@%s#0" % PROTOCOL, "pet")], [op("item_level", item="@%s#0" % PROTOCOL, level=3)], [carry("@%s#0" % PROTOCOL, "pet")],
        [op("pet", name=" Max ", level=20, fuel=77, slot={"gears": 99, "none": 4}, repair=True)], [op("pet", all_slots=True)],
        [carry("@%s#0" % PROTOCOL, "pet")], [carry("@%s#1" % PETLASER, "pet", set="heat")], [carry("@%s#1" % GEAR, "pet")],
        [carry("@%s#0" % GEAR, "pet", way="kick")],
    ],
    "attributes, batches": PREPARE + [PET] + [
        # random attributes
        [op("rng", item="@%s#0" % UNSTABLE, attribute=[["damage", 0.12345], ["speed", 5]], ships=[GOLIATH, VENGEANCE], right=2)],
        [op("rng", item="@%s#0" % UNSTABLE, attribute=[["damage", 0.1], ["damage", 0.1]])], [op("rng", item="@%s#0" % UNSTABLE, ships=[])],
        [op("rng", item="@%s#0" % UNSTABLE, attribute=[["damage", "x"]])],
        [op("rng", item="@%s#0" % QFC, ship=GOLIATH, level=99)], [op("rng", item="@%s#0" % QFC, ship="ship_none")],
        [op("rng", item="@%s#0" % CANNON, star=99, right=99)], [op("rng", item="@%s#0" % LF4)],
        [carry("@%s#0" % QFC)], [op("duplicate", item="@%s#0" % QFC)], [carry("@%s#1" % QFC)],
        [op("unstable_all_ships")], [op("unstable_all_ships")],
        # copies and batches
        [op("duplicate", item="@%s#0" % LF4, count=3)],
        [op("duplicate", item="@%s#0" % LF4, fill=True, equip={"ship": "$" + VENGEANCE, "config": 1, "target": "ship"})],
        [op("duplicate", item="@%s#0" % SHIELD, count=7, equip={"ship": "$" + VENGEANCE, "config": 1, "target": "drone", "drone": "!1"})],
        [op("duplicate", item="@%s#0" % HAVOC, fill=True, equip={"ship": "$" + VENGEANCE, "config": 1, "target": "drone", "drone": "!2"})],
        [op("duplicate", item="1")],
        [op("item_level", item="@%s#0" % LF4, upgrade=7)], [op("match", item="@%s#0" % LF4)], [op("match", item="@%s#0" % UNSTABLE)],
    ],
    "batches": PREPARE + [PET, UID] + [
        [op("level_many", items=["@%s#1" % LF4, "@%s#0" % GEAR, "@%s#0" % HAVOC], upgrade=99, level=2)],
        [op("duplicate_many", items=["@%s#0" % GEAR, "@%s#0" % STABLE], count=2)], [op("duplicate_many", items=[1])],
        [op("equip_many", items=["@%s#%d" % (LF4, i) for i in range(9)] + ["@%s#0" % CPU, "@%s#1" % REPBOT], ship="$" + GOLIATH, config=1)],
        [op("equip_many", items=["@%s#1" % GEAR, "@%s#0" % HERCULES], ship="$" + GOLIATH, config=2)],
        [op("unequip_many", items=["@%s#%d" % (LF4, i) for i in range(4)], ship="$" + GOLIATH, config=1)],
        [op("replace", items=["@%s#5" % LF4, "@%s#6" % LF4], lootId="equipment_weapon_laser_lf-3")],
        [op("replace", items=["@%s#0" % CPU], lootId=SHIELD, keep_level=False)], [op("replace", items=["@%s#0" % LF4], lootId="ship_goliath")],
        [op("design_all", lootId=HAVOC, ship="$" + GOLIATH, config=1)], [op("design_all", lootId=LOOK)], [op("design_all", lootId=LF4)],
        [op("copy_config", ship="$" + GOLIATH, target="$" + VENGEANCE)], [op("copy_config", ship="$" + GOLIATH, target=SHIP, adapt=False, drones=False)],
        [op("copy_config", ship=SHIP, target=SHIP)],
        [op("unequip_many", items=["@%s#0" % LF4])], [op("remove", items=["@%s#0" % SHIELD, "@%s#1" % SHIELD])],
        [op("delete", items=["@%s#0" % REP2])], [op("trim", keep=1, lootIds=[LF4])], [op("trim", keep=2)],
    ],
    "ships, counters": PREPARE + [PET] + [
        # ships and configs
        [op("favorite", ship="$" + GOLIATH, favorite=True)], [op("design", ship="$" + GOLIATH, lootId="ship_goliath_design_amber")],
        [op("design", ship="$" + GOLIATH, lootId="ship_none")], [op("active_ship", ship="$" + GOLIATH)], [op("active_ship", ship="5")],
        [op("config", ship="$" + GOLIATH, config=2)], [op("import_action", ship="$" + VENGEANCE, target="$" + GOLIATH)],
        [op("import_action", ship="$" + GOLIATH, target=SHIP)],
        [op("clean_up", ship="$" + GOLIATH, config=1)], [op("clean_up", ship=SHIP, config=2)],
        [op("delete_ship", ship="$" + GOLIATH)], [op("active_ship", ship=SHIP)], [op("delete_ship", ship="$" + VENGEANCE)],
        [op("drone", drone="!0", level=4, upgrade=99)], [op("drone", drone="77", level=1)], [op("drone_delete", drone="!0")],
        # counters
        [op("ammunition", counts={"ammunition_laser_mcb-50": "12"})], [op("ammunition", counts={"resource_x": 1})],
        [op("ore", counts={"1": 5, "12": 3})], [op("ore", counts={"1": 0})],
        [op("source", counts={"resource_booty-key": 4})], [op("source", counts={"resource_booty-key": 0})],
        [op("booster", durations={"booster_max-bp01": 3600, "booster_dmg-b01": 0})], [op("booster", durations={"none": 1})],
        [op("cpu_charges", lootId=HMD, right=5)], [op("cpu_charges", lootId=HMD)], [op("cpu_charges", lootId=LF4, right=5)],
        [op("repair")], [op("home_base")], [op("keybinds")],
        [op("reset", sections=["hints", "ui", "game_settings", "active_quests", "history"])], [op("reset", sections=["none"])],
        [op("convert_points", count=3)], [op("convert_points", count=1000)], [op("convert_points")],
        [op("stats", death_by_enemy=4, phoenix="2", npc={"84": 5}, player={GOLIATH: 3}, gate={"key": "alpha", "done": 6, "best": 90},
            ebl=4, labyrinth=5, mimesis=600, play_sec=7200, days=0)],
        [op("stats", npc={"84": 0}, mimesis=300, gate={"key": "none"})], [op("stats", npc={"x": 1})], [op("stats", npc={"84": 0}, mimesis=300)],
        [op("nothing")], [],
    ],
}


def resolve(x, d):
    if isinstance(x, dict):
        return {k: resolve(v, d) for k, v in x.items()}
    if isinstance(x, list):
        return [resolve(v, d) for v in x]
    if not isinstance(x, str):
        return x
    if x[:1] == "$":
        return next((s for s, v in d["ships"].items() if v["lootId"] == x[1:]), "0")
    if re.fullmatch(r"!\d", x):
        return d["drones"][int(x[1:])]["uid"] if int(x[1:]) < len(d["drones"]) else 0
    m = re.fullmatch(r"@(.+)#(\d+)", x)
    if m:
        ids = sorted(int(i) for i, l in d["items"].items() if l == m.group(1))
        return ids[int(m.group(2))] if int(m.group(2)) < len(ids) else 0
    return x


def read(path):
    with open(path, encoding="utf8") as fh:
        return json.load(fh)


def clean(x, key=None):
    """Clock values out; a whole float and an int are the same number."""
    if isinstance(x, dict):
        return {k: clean(v, k) for k, v in x.items()}
    if isinstance(x, list):
        return [clean(v) for v in x]
    if key in TIMES and isinstance(x, (int, float, str)):
        return "<time>"
    if isinstance(x, float):
        return int(x) if x.is_integer() else round(x, 4)
    return x


# Records OpenOrbit creates empty when it opens a save: LibreOrbit creates them at their first use.
EMPTY = {"armory": {"lock": None, "lucky": 0, "mega": 0}, "autopilot": {"setting": "", "start": "<time>", "state": 1},
         "nova": {"active": 0, "next": 1, "roster": []},
         "gates": {"energy": 0, "gates": {}, "log_disk": 0, "multiplier": 0, "spin": 1, "voucher": 0}}


def shape(d, before):
    """The profile without what a new roll gives: a record that was there before the step (the same on both sides) is kept whole."""
    d = clean(d)
    if isinstance((d.get("gates") or {}).get("gates"), dict):
        d["gates"]["gates"] = {k: g for k, g in d["gates"]["gates"].items() if g.get("done") or g.get("parts") or g.get("ready")}
    d = {k: v for k, v in d.items() if v != EMPTY.get(k, "<none>") and not (k in ROLLED and not v)}
    for k in ROLLED:
        for i, rec in (d.get(k) or {}).items():
            if isinstance(rec, dict) and i not in (before.get(k) or {}):
                d[k][i] = {f: "<list>" if isinstance(v, (list, dict)) else "<value>" for f, v in rec.items()}
    for s in d.get("ships", {}).values():
        for k in ("drone_config", "drone_design", "pet_config", "configs"):         # an empty list and no list are the same
            left = {c: {x: v for x, v in per.items() if v} for c, per in (s.pop(k, None) or {}).items()}
            s[k] = {c: per for c, per in left.items() if per}
    return d


def view(r):
    r = clean(r)
    for k in ("unstable_modules", "modified"):
        r.pop(k, None)

    def scrub(x):
        if isinstance(x, dict):
            return {k: scrub(v) for k, v in x.items() if k != "rng"}
        return [scrub(v) for v in x] if isinstance(x, list) else x
    return scrub(r)


def show(print, what, a, b):
    a, b = (json.dumps(x, indent=1, sort_keys=True, ensure_ascii=False).splitlines() for x in (a, b))
    print("  %s" % what)
    for line in list(difflib.unified_diff(a, b, "python", "rust", lineterm="", n=2))[:30]:
        print("   ", line[:220])


def part(index, name, base):
    """One part of the operations, on its own copies of the save -> the number of steps and of differences."""
    STEPS, out = PARTS[name], []
    print = lambda *a: out.append(" ".join(map(str, a)))
    ports = {"python": 8183 + 2 * index, "rust": 8184 + 2 * index}
    for port in ports.values():
        if not PANEL.free(port):
            raise SystemExit("port %d is in use" % port)
    tmp = tempfile.mkdtemp(prefix="lo_editor_")
    procs, diffs = [], 0
    try:
        slots, tokens = {}, {}
        for kind, port in ports.items():
            shutil.copytree(base, os.path.join(tmp, kind))
            slots[kind] = os.path.join(tmp, kind, "slots", "main")
            procs.append(PANEL.start(kind, os.path.join(tmp, kind), port, None))
        for (kind, port), proc in zip(ports.items(), procs):
            PANEL.wait(port, proc)
            tokens[kind] = PANEL.token(port)

        def profile(kind):
            draft = os.path.join(slots[kind], DRAFT)
            return read(draft if os.path.exists(draft) else os.path.join(slots[kind], "profile.json"))

        def run(kind, ops):
            return PANEL.call(ports[kind], tokens[kind], "/api/editor/apply", {"id": "main", "ops": ops})

        with ThreadPoolExecutor(2) as pool:
            beat = 0
            for n, step in enumerate(STEPS):
                if time.time() - beat > 5:
                    beat = time.time()
                    PANEL.call(ports["python"], tokens["python"], "/api/status")       # keeps the panel open
                before = profile("python")
                ops = resolve(step, before)
                t = time.time()
                fa, fb = (pool.submit(lambda k: (run(k, ops), time.time() - t), k) for k in ("python", "rust"))
                (a, ta), (b, tb) = fa.result(), fb.result()
                pa, pb = profile("python"), profile("rust")
                va, vb, sa, sb = view(a), view(b), shape(pa, before), shape(pb, before)
                if a.get("error", "").endswith("this: XXX") and b.get("error") == "This config already has this extra.":
                    va = vb          # OpenOrbit loses this refusal's reason (its text is a placeholder); LibreOrbit gives it
                if va != vb or sa != sb:
                    diffs += 1
                    print("DIFF %d %s" % (n, json.dumps(ops)[:300]))
                    if va != vb:
                        show(print, "answer", va, vb)
                    if sa != sb:
                        show(print, "profile", sa, sb)
                if "--verbose" in sys.argv:
                    print(n, "%.1f/%.1f s" % (ta, tb), step[0]["operation"] if step else "-", a.get("error") or a.get("notes"))
                if os.path.exists(os.path.join(slots["rust"], DRAFT)) and "--no-sync" not in sys.argv:
                    # OpenOrbit's draft goes on in both: one difference is reported once, and the rolls are the same
                    shutil.copyfile(os.path.join(slots["python"], DRAFT), os.path.join(slots["rust"], DRAFT))
    finally:
        for proc in procs:
            proc.terminate()
        shutil.rmtree(tmp, ignore_errors=True)
    return len(STEPS), diffs, "\n".join(["== " + name] + out)


def main():
    """The parts run side by side: `--part=<text>` keeps those whose name contains it."""
    only = next((a[7:] for a in sys.argv if a.startswith("--part=")), "")
    tmp = tempfile.mkdtemp(prefix="lo_editor_base_")
    try:
        base = PANEL.save(tmp)
        with ThreadPoolExecutor(len(PARTS)) as pool:
            done = list(pool.map(lambda x: part(x[0], x[1], base), [(i, n) for i, n in enumerate(PARTS) if only in n]))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    for _, _, text in done:
        print(text)
    print("%d steps, %d differences" % (sum(d[0] for d in done), sum(d[1] for d in done)))
    sys.exit(1 if any(d[1] for d in done) else 0)


DRAFT = "edit_base.json"

if __name__ == "__main__":
    main()
