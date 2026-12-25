//! Astral Ascension (`astral.py`): fifteen rifts with a rented ship, its drones and ammunition. The pilot's own equipment is stored for the
//! run and comes back outside the rifts; a run ends with the only life or with the last boss. The waves run in `mode_run`.

use crate::bundles::Msg;
use crate::extra_portals::home_map;
use crate::items::ItemData;
use crate::map_links::MapLinks;
use crate::mode_run::{Act, After, Hangar, Mode, Scale, Stage};
use crate::monthly_rankings as monthly;
use crate::rankings::Rankings;
use crate::shop::{Shop, slot_of};
use lo_core::pyrandom::Random;
use lo_core::settings::{Settings, truthy};
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// + 0 the X-1 portal, + 10 and + 11 the next rifts, + 50 the exit.
const PORTAL: i64 = 154_900_000;
const NAME: &str = "Astral Ascension";
const KEY: &str = "resource_booty-key-astral";
const SLOTS: [&str; 3] = ["laser", "generators", "extra"];
/// A Salvage Core comes with every run's end, each key half of the time.
const SALVAGE_CHANCE: f64 = 1.0;
const KEY_CHANCE: f64 = 0.5;

pub struct Astral {
    /// `pve_modes.json`'s `astral`.
    d: Value,
}

/// The windows that show the profile as it is when they are sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    Info { at_gate: bool },
    Inventory,
    Rank,
}

/// What entering a rift shows first, and its waves; `cleared`: they are over, the pilot has still to choose.
pub struct Arrival {
    pub acts: Vec<Act>,
    pub visit: Option<Visit>,
    pub cleared: bool,
}

/// The rift being played.
pub struct Visit {
    me: Arc<Astral>,
    waves: Vec<Value>,
}

/// Who asks: the ship changes through it.
pub struct Pilot<'a> {
    pub hangar: &'a dyn Hangar,
    pub p: &'a mut Profile,
    pub rng: &'a mut Random,
    pub now: f64,
}

fn int(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_f64().map(|f| f as i64))
        .unwrap_or(0)
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn push(v: &mut Value, x: Value) {
    match v.as_array_mut() {
        Some(a) => a.push(x),
        None => *v = json!([x]),
    }
}

fn drop_id(v: &mut Value, id: i64) {
    if let Some(a) = v.as_array_mut() {
        a.retain(|x| x.as_i64() != Some(id));
    }
}

/// The profile's `pve.astral`, made if missing.
fn record(p: &mut Profile) -> &mut Map<String, Value> {
    if !p.d["pve"].is_object() {
        p.d["pve"] = json!({});
    }
    if !p.d["pve"]["astral"].is_object() {
        p.d["pve"]["astral"] = json!({});
    }
    p.d["pve"]["astral"].as_object_mut().expect("just made")
}

fn state(p: &Profile) -> &Value {
    p.d.get("pve")
        .and_then(|e| e.get("astral"))
        .unwrap_or(&Value::Null)
}

fn run(p: &Profile) -> &Value {
    state(p).get("run").unwrap_or(&Value::Null)
}

fn run_mut(p: &mut Profile) -> &mut Value {
    p.mark_dirty();
    &mut p.d["pve"]["astral"]["run"]
}

fn item_level(p: &mut Profile, id: i64, level: i64) {
    if !p.d["upgrade_level"].is_object() {
        p.d["upgrade_level"] = json!({});
    }
    p.d["upgrade_level"][id.to_string()] = json!(level);
}

/// `item_mod`.
fn item(loot: &str, level: i64, n: i64, id: i64) -> Value {
    json!({"_": "InventoryItemModule", "upgradeLevel": level, "lootId": loot, "amount": n, "itemId": id, "star": 0, "isNew": false,
           "hangarId": 0, "extAttributes": [], "inventoryItemAttributes": []})
}

fn choice(content: Vec<Value>) -> Msg {
    (
        "RogueLiteSelectRewardCommand".into(),
        json!({"content": content, "module": []}),
    )
}

fn swap(p: &mut Profile, from: &Value) {
    for k in ["drones", "ammunition", "selected"] {
        p.d[k] = from[k].clone();
    }
}

impl Pilot<'_> {
    /// `swap_in`: the rented equipment, the pilot's own is stored.
    fn swap_in(&mut self, said: &mut Vec<String>) {
        if !truthy(run(self.p)) || truthy(&run(self.p)["inside"]) {
            return;
        }
        let selected = self.p.d.get("selected").cloned();
        let own = json!({"active": self.p.d["active_ship"], "drones": self.p.d["drones"], "ammunition": self.p.d["ammunition"],
                         "selected": selected.unwrap_or(json!({}))});
        let r = run_mut(self.p);
        r["backup"] = own;
        r["inside"] = json!(true);
        let mut rented = r["rented"].clone();
        if !truthy(&rented["selected"]) {
            rented["selected"] =
                json!({"laser": "ammunition_laser_lcb-10", "rocket": "ammunition_rocket_r-310"});
        }
        let sid = text(&r["sid"]).to_string();
        swap(self.p, &rented);
        said.extend(self.hangar.activate(self.p, self.rng, &sid, self.now));
        said.push("   Astral: rented equipment active".into());
    }

    /// `swap_out`: the pilot's own equipment again.
    fn swap_out(&mut self, said: &mut Vec<String>) {
        if !truthy(&run(self.p)["inside"]) {
            return;
        }
        let used = ["drones", "ammunition", "selected"].map(|k| (k, self.p.d[k].clone()));
        let r = run_mut(self.p);
        for (k, v) in used {
            r["rented"][k] = v;
        }
        r["inside"] = json!(false);
        let own = r["backup"].clone();
        swap(self.p, &own);
        let sid = text(&own["active"]).to_string();
        said.extend(self.hangar.activate(self.p, self.rng, &sid, self.now));
        said.push("   Astral: player equipment restored".into());
    }
}

impl Astral {
    pub fn load(data: &GameData) -> Result<Astral, String> {
        let d = data
            .raw("pve_modes.json")
            .map_err(|e| format!("pve_modes.json: {e}"))?;
        Ok(Astral {
            d: d["astral"].clone(),
        })
    }

    pub fn on_map(&self, map_id: i64) -> bool {
        list(&self.d["maps"]).iter().any(|m| int(m) == map_id)
    }

    // ------------------------------------------------------------ the CPU and the portal
    pub fn cpu(&self) -> &str {
        text(&self.d["cpu"])
    }

    /// `use_cpu`: the portal opens in X-1; `None`: not here, not now.
    pub fn use_cpu(
        &self,
        links: &MapLinks,
        settings: &Settings,
        p: &mut Profile,
        map_id: i64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        if links.map_class(map_id) != text(&self.d["entry"])
            || truthy(&state(p)["gate"])
            || truthy(run(p))
            || !crate::shot::use_ammo(p, settings, self.cpu(), 1)
        {
            return None;
        }
        record(p).insert("gate".into(), json!(true));
        p.mark_dirty();
        log("   Astral CPU used: gate in X-1");
        Some(vec![
            Shop::screen_big("The Astral Ascension gate has opened in the center of the map."),
            Self::cpu_cmd(p),
        ])
    }

    pub fn portals(&self, links: &MapLinks, p: &Profile, map_id: i64) -> Vec<Value> {
        let open = truthy(&state(p)["gate"]) || truthy(run(p));
        if !open || links.map_class(map_id) != text(&self.d["entry"]) {
            return Vec::new();
        }
        let (w, h) = links.map_size(map_id);
        vec![
            json!({"gateId": PORTAL, "x": w / 2, "y": h / 2 + 1200, "target": 0, "designId": self.d["portal"], "gate": "astral",
                    "windowed": "astral"}),
        ]
    }

    fn cpu_cmd(p: &Profile) -> Msg {
        (
            "RogueLiteCpuInfoCommand".into(),
            json!({"keys": p.resource(KEY) as i64, "showCpu": true}),
        )
    }

    // ------------------------------------------------------------ the rented ship
    fn ship_list(&self, items: &ItemData) -> Msg {
        let y = &self.d["loadout"];
        let dr = &y["drones"];
        let lasers = vec![item(text(&dr["laser"]), 0, 1, 0); int(&dr["per_drone"]) as usize];
        let drone = json!({"_": "RogueLiteDroneModule", "lootId": dr["type"], "level": 6, "equipments": lasers});
        let drones = vec![drone; int(&dr["count"]) as usize];
        let rows = SLOTS.iter().flat_map(|s| list(&y[*s]));
        let fitted: Vec<Value> = rows
            .map(|r| item(text(&r[0]), int(&r[2]) - 1, int(&r[1]), 0))
            .collect();
        let ship = |s: &Value| {
            let row = &items.e["ships"][text(&s["lootId"])];
            let of = |k: &str, none: i64| row.get(k).cloned().unwrap_or(json!(none));
            json!({"_": "RogueLiteShipModule", "petEquipments": [], "speed": of("base_speed", 300), "drones": drones, "lootId": s["lootId"],
                   "loadOutId": s["loadout"], "hp": of("hp", 0), "shipId": s["shipId"], "shield": 0, "equipments": fitted, "spread": 0})
        };
        let ships: Vec<Value> = list(&self.d["ships"]).iter().map(ship).collect();
        (
            "RogueLiteSelectShipCommand".into(),
            json!({"modifierList": [], "shipList": ships}),
        )
    }

    /// The X-1 portal: back to the run's rift, or the ships to choose from.
    pub fn gate_jump(
        &self,
        who: &mut Pilot,
        items: &ItemData,
        log: &dyn Fn(&str),
    ) -> Result<i64, Msg> {
        if !truthy(run(who.p)) {
            return Err(self.ship_list(items));
        }
        let mut said = Vec::new();
        who.swap_in(&mut said);
        said.iter().for_each(|s| log(s));
        Ok(self.rift_map(who.p))
    }

    /// `select_ship`: the run starts with this ship -> its first rift.
    pub fn select_ship(&self, who: &mut Pilot, f: &Value, log: &dyn Fn(&str)) -> Result<i64, Msg> {
        let mut ships = list(&self.d["ships"]).iter();
        let ship = ships.find(|s| s["loadout"] == f["loadoutId"]);
        let free = !truthy(run(who.p)) && truthy(&state(who.p)["gate"]);
        let Some(ship) = ship.filter(|_| free) else {
            return Err(Shop::screen("This ship cannot be selected."));
        };
        self.loan(who, ship);
        log(&format!("   Astral: run started ({})", text(&ship["name"])));
        let mut said = Vec::new();
        who.swap_in(&mut said);
        said.iter().for_each(|s| log(s));
        Ok(self.rift_map(who.p))
    }

    /// `loan`: the rented ship with its equipment, and the run's record.
    fn loan(&self, who: &mut Pilot, ship: &Value) {
        let (p, y) = (&mut *who.p, &self.d["loadout"]);
        let sid = p.add_ship(text(&ship["lootId"])).to_string();
        let mut ids = Vec::new();
        for slot in SLOTS {
            for row in list(&y[slot]) {
                for _ in 0..int(&row[1]) {
                    let id = p.new_item(text(&row[0]), 1);
                    item_level(p, id, int(&row[2]) - 1);
                    push(&mut p.d["ships"][&sid]["configs"]["1"][slot], json!(id));
                    ids.push(id);
                }
            }
        }
        let dr = &y["drones"];
        let mut drones = Vec::new();
        for k in 0..int(&dr["count"]) {
            let uid = 990_000 + k;
            drones.push(
                json!({"uid": uid, "lootId": dr["type"], "level": 6, "points": 0, "upgrade": 1}),
            );
            let lasers: Vec<i64> = (0..int(&dr["per_drone"]))
                .map(|_| p.new_item(text(&dr["laser"]), 1))
                .collect();
            p.d["ships"][&sid]["drone_config"]["1"][uid.to_string()] = json!(lasers);
            ids.extend(lasers);
        }
        p.d["ships"][&sid]["on_loan"] = json!(true);
        let rented = json!({"drones": drones, "ammunition": y["ammunition"], "selected": null});
        let r = json!({"ship": ship["lootId"], "shipId": ship["shipId"], "sid": sid, "rift": 1, "type": null, "frenzied": false, "points": 0,
                       "atlas": 0, "inventory": [], "items": ids, "inside": false, "start": who.now, "rented": rented});
        let st = record(p);
        st.insert("run".into(), r);
        st.insert("gate".into(), json!(false));
        p.mark_dirty();
    }

    /// `leaving`: out of the rifts, the run goes on later.
    pub fn leaving(&self, who: &mut Pilot, log: &dyn Fn(&str)) {
        let mut said = Vec::new();
        who.swap_out(&mut said);
        said.iter().for_each(|s| log(s));
    }

    // ------------------------------------------------------------ the rifts
    fn rift_map(&self, p: &Profile) -> i64 {
        let maps = list(&self.d["maps"]);
        int(&maps[(int(&run(p)["rift"]) - 1) as usize % maps.len()])
    }

    fn rift(&self, p: &Profile) -> &Value {
        &self.d["rifts"][(int(&run(p)["rift"]) - 1) as usize]
    }

    fn waves(&self, p: &Profile) -> Vec<Value> {
        let sets = list(&self.rift(p)["sets"]);
        let frenzied = truthy(&run(p)["frenzied"]) && sets.len() > 1;
        list(&sets[usize::from(frenzied)]).to_vec()
    }

    fn exit_portal(&self, p: &Profile, size: (f64, f64)) -> Act {
        let home = home_map(p.d["pilot"]["factionId"].as_i64());
        Act::AddPortal(
            json!({"gateId": PORTAL + 50, "x": size.0 as i64 / 2, "y": size.1 as i64 / 2 + 1500, "target": home, "designId": 1,
                   "gate": "astral", "exit": true, "astral_exit": true, "arrival": "station"}),
        )
    }

    /// `open_gates`: two next rifts, and the way out.
    fn open_gates(&self, p: &Profile, rng: &mut Random, size: (f64, f64)) -> Vec<Act> {
        let (x, y) = (size.0 as i64 / 2, size.1 as i64 / 2);
        let mut acts = Vec::new();
        for (i, k) in rng
            .sample(list(&self.d["gate_kinds"]), 2)
            .iter()
            .enumerate()
        {
            let i = i as i64;
            let frenzied = truthy(&k["frenzied"]) && rng.random() < 0.35;
            let design = if frenzied {
                &k["frenzied"]
            } else {
                &k["design"]
            };
            acts.push(Act::AddPortal(
                json!({"gateId": PORTAL + 10 + i, "x": x - 1500 + 3000 * i, "y": y - 1200, "target": 0, "designId": design, "gate": "astral",
                       "windowed": "astral_reward", "type": k["name"], "frenzied": frenzied}),
            ));
        }
        acts.push(self.exit_portal(p, size));
        acts.push(Act::Astral(Window::Info { at_gate: true }));
        acts
    }

    /// `choose_gate`: the next rift is the portal's.
    pub fn choose_gate(&self, p: &mut Profile, g: &Map<String, Value>, log: &dyn Fn(&str)) -> i64 {
        let of = |k: &str| g.get(k).cloned().unwrap_or(Value::Null);
        let (kind, frenzied) = (of("type"), of("frenzied"));
        let r = run_mut(p);
        r["rift"] = json!(int(&r["rift"]) + 1);
        r["type"] = kind.clone();
        r["frenzied"] = frenzied.clone();
        r["cleared"] = json!(false);
        log(&format!(
            "   Astral: rift {} ({}{})",
            r["rift"],
            text(&kind),
            if truthy(&frenzied) { ", frenzied" } else { "" }
        ));
        self.rift_map(p)
    }

    /// `attach`.
    pub fn arrive(self: &Arc<Self>, who: &mut Pilot, size: (f64, f64)) -> Arrival {
        if !truthy(run(who.p)) {
            return Arrival {
                acts: vec![self.exit_portal(who.p, size)],
                visit: None,
                cleared: false,
            };
        }
        let mut said = Vec::new();
        who.swap_in(&mut said);
        run_mut(who.p)["wave_start"] = Value::Null;
        let mut acts: Vec<Act> = said.into_iter().map(Act::Log).collect();
        acts.push(Act::Astral(Window::Info { at_gate: false }));
        acts.push(Act::Astral(Window::Inventory));
        let cleared = truthy(&run(who.p)["cleared"]);
        if cleared {
            let left = &run(who.p)["pending"];
            if truthy(left) {
                let one = |x: &Value| item(text(&x[0]), int(&x[1]) - 1, 1, 0);
                acts.push(Act::Send(vec![choice(
                    list(left).iter().map(one).collect(),
                )]));
            } else {
                acts.extend(self.open_gates(who.p, who.rng, size));
            }
        }
        Arrival {
            acts,
            visit: Some(Visit {
                me: self.clone(),
                waves: self.waves(who.p),
            }),
            cleared,
        }
    }

    // ------------------------------------------------------------ the rewards
    fn heal(p: &mut Profile, share: f64) -> Msg {
        let g = &mut p.d["ship"];
        let top = num(&g["hitMax"]);
        let hp = top.min((num(&g["hitPoints"]) + top * share).trunc()) as i64;
        g["hitPoints"] = json!(hp.max(0));
        let msg = json!({"hitpoints": hp, "hitpointsMax": g["hitMax"], "nanoHull": int(&g["nanoHull"]),
                         "nanoHullMax": g.get("maxNanoHull").cloned().unwrap_or(json!(0))});
        p.mark_dirty();
        ("HitpointInfoCommand".into(), msg)
    }

    /// `bounty`: the reward of the portal that led here.
    fn bounty(&self, p: &mut Profile, rng: &mut Random) -> Vec<Msg> {
        let r = run(p).clone();
        let kind = text(&r["type"]);
        if kind.is_empty() {
            return Vec::new();
        }
        let frenzied = truthy(&r["frenzied"]);
        let pool = list(&self.d["pool"][kind]);
        let many = |rng: &mut Random, row: &Value| {
            let n = rng.randint(int(&row[1]), int(&row[2])) as f64;
            (n * if frenzied { 1.5 } else { 1.0 }) as i64
        };
        match kind {
            "hp" => vec![
                Self::heal(p, 0.5),
                Shop::screen("50% of your hit points restored."),
            ],
            "ammunition" => {
                let mut msgs = Vec::new();
                for row in rng.sample(pool, 2) {
                    let (loot, n) = (text(&row[0]), many(rng, &row));
                    let had = int(&p.d["ammunition"][loot]);
                    p.d["ammunition"][loot] = json!(had + n);
                    p.mark_dirty();
                    let name = loot.rsplit('_').next().unwrap_or("").to_uppercase();
                    msgs.push(Shop::screen(&format!("+{n} {name}")));
                }
                msgs
            }
            "source" => {
                let n = many(rng, &pool[0]);
                run_mut(p)["atlas"] = json!(int(&r["atlas"]) + n);
                let text = format!("+{n} Atlas Shard (booked at the end of the run)");
                vec![Shop::screen(&text)]
            }
            _ => {
                let more = if frenzied { 3 } else { 0 };
                let (mut picks, mut shown) = (Vec::new(), Vec::new());
                for row in rng.sample(pool, pool.len().min(3)) {
                    let (loot, lo, hi) = (text(&row[0]), int(&row[1]), int(&row[2]));
                    let mut level = 1;
                    if kind != "booster" {
                        let top = (hi + more).min(20);
                        let drawn = lo + int(&r["rift"]) / 2 + rng.randint(0, 3) + more;
                        level = lo.max(top.min(drawn));
                    }
                    picks.push(json!([loot, level]));
                    shown.push(item(loot, level - 1, 1, 0));
                }
                run_mut(p)["pending"] = json!(picks);
                vec![choice(shown)]
            }
        }
    }

    /// `select_reward`: fitted if there is room, otherwise in the run's inventory.
    pub fn select_reward(
        &self,
        who: &mut Pilot,
        items: &ItemData,
        f: &Value,
        size: (f64, f64),
    ) -> Vec<Act> {
        let p = &mut *who.p;
        let mut left = list(&run(p)["pending"]).iter();
        let Some(pick) = left.find(|x| x[0] == f["lootId"]).cloned() else {
            return Vec::new();
        };
        if let Some(r) = run_mut(p).as_object_mut() {
            r.shift_remove("pending");
        }
        let (loot, level) = (text(&pick[0]), int(&pick[1]));
        let given = if loot.starts_with("booster_") {
            Act::Grant(loot.to_string(), 1)
        } else {
            let id = p.new_item(loot, 1);
            item_level(p, id, level - 1);
            push(&mut run_mut(p)["items"], json!(id));
            if !self.equip(items, p, id, loot) {
                push(&mut run_mut(p)["inventory"], json!(id));
            }
            Act::Stats
        };
        let mut acts = vec![Act::Log(format!(
            "   Astral reward: {loot} (level {level})"
        ))];
        acts.extend(self.open_gates(p, who.rng, size));
        acts.push(given);
        acts.push(Act::Astral(Window::Inventory));
        acts
    }

    /// `equip`: into an empty slot of the rented ship.
    fn equip(&self, items: &ItemData, p: &mut Profile, id: i64, loot: &str) -> bool {
        let Some(slot) = slot_of(loot) else {
            return false;
        };
        let r = run(p);
        let sid = text(&r["sid"]).to_string();
        let room = match slot {
            "upgrades" => 3,
            _ => int(&items.e["ships"][text(&r["ship"])][slot]),
        };
        let cfg = p.config_map(None, Some(&sid));
        let ids = cfg.entry(slot).or_insert_with(|| json!([]));
        if list(ids).len() as i64 >= room {
            return false;
        }
        push(ids, json!(id));
        p.sync_equipment();
        p.mark_dirty();
        true
    }

    /// `change_equipment`: what is fitted goes to the run's inventory, what is there is fitted if a slot is empty.
    pub fn change_equipment(&self, p: &mut Profile, items: &ItemData, f: &Value) -> Vec<Act> {
        if !truthy(run(p)) {
            return Vec::new();
        }
        let sid = text(&run(p)["sid"]).to_string();
        for id in list(&f["modifiedItemIds"]).iter().map(int) {
            let has = |v: &Value| list(v).iter().any(|x| x.as_i64() == Some(id));
            let Some(loot) = p.d["items"][id.to_string()].as_str().map(str::to_string) else {
                continue;
            };
            if loot.is_empty() || !has(&run(p)["items"]) {
                continue;
            }
            let stored = has(&run(p)["inventory"]);
            let cfg = p.config_map(None, Some(&sid));
            if let Some(ids) = cfg.values_mut().find(|ids| has(ids)) {
                drop_id(ids, id);
                push(&mut run_mut(p)["inventory"], json!(id));
            } else if stored && self.equip(items, p, id, &loot) {
                drop_id(&mut run_mut(p)["inventory"], id);
            }
        }
        p.sync_equipment();
        vec![Act::Stats, Act::Astral(Window::Inventory)]
    }

    fn reward_row(&self, rift: i64) -> &Value {
        let rows = list(&self.d["reward"]);
        let fits = |r: &&Value| int(&r["min_value"]) <= rift && rift <= int(&r["max_count"]);
        rows.iter().find(fits).unwrap_or(&rows[0])
    }

    /// `end_run`: the rented things are gone, the reward of the rift reached is given.
    fn end_run(&self, s: &mut Stage, reached: i64) {
        let now = s.view.now;
        let mut said = Vec::new();
        let mut who = Pilot {
            hangar: s.ctx.hangar,
            p: s.p,
            rng: s.rng,
            now,
        };
        who.swap_out(&mut said);
        s.acts.extend(said.into_iter().map(Act::Log));
        let r = run(s.p).clone();
        if let Some(ships) = s.p.d["ships"].as_object_mut() {
            ships.shift_remove(text(&r["sid"]));
        }
        for id in list(&r["items"]).iter().chain(list(&r["inventory"])) {
            for k in ["items", "upgrade_level"] {
                if let Some(all) = s.p.d[k].as_object_mut() {
                    all.shift_remove(&id.to_string());
                }
            }
        }
        let points = int(&r["points"]);
        let st = record(s.p);
        st.insert("run".into(), Value::Null);
        let mut runs = list(st.get("runs").unwrap_or(&Value::Null)).to_vec();
        runs.push(json!(points));
        runs.sort_by_key(|x| std::cmp::Reverse(int(x)));
        runs.truncate(20);
        st.insert("runs".into(), json!(runs));
        let mine = |p: &Profile| monthly::table(p, "astral", None, 10, now).1.2;
        let before = mine(s.p);
        monthly::record(s.p, "astral", points, now);
        if mine(s.p) != before {
            record(s.p).insert("ranked_at".into(), json!((now * 1000.0) as i64));
        }
        s.p.mark_dirty();
        let row = self.reward_row(reached);
        let set = s.ctx.settings;
        let mut give = vec![("resource_collectable_astralite", int(&row["astralite"]))];
        if s.rng.random() < set.chance("drop", SALVAGE_CHANCE, Some("mod")) {
            give.push(("resource_collectable_salvage-core", int(&row["salvage"])));
        }
        let odds = set.chance("drop", KEY_CHANCE, Some("mod"));
        let keys = (0..int(&row["key"]))
            .filter(|_| s.rng.random() < odds)
            .count();
        if keys > 0 {
            give.push((KEY, keys as i64));
        }
        if int(&r["atlas"]) != 0 {
            give.push(("resource_collectable_atlas-shard", int(&r["atlas"])));
        }
        s.p.ach("loot", json!({"loot": give[0].0, "amount": give[0].1}));
        let got: Vec<String> = give.iter().map(|(l, n)| format!("{l} x{n}")).collect();
        s.log(format!(
            "   Astral ended: rift {reached}, points {points}; {}",
            got.join(", ")
        ));
        for (loot, n) in give {
            s.acts.push(Act::Prize(loot.into(), n));
        }
        let (rift, info) = (reached.min(15), Window::Info { at_gate: false });
        s.send(vec![Shop::screen_big(&format!(
            "Astral Ascension ended at rift {rift}. Score: {points}"
        ))]);
        s.acts
            .extend([Act::Astral(info), Act::Astral(Window::Rank)]);
    }

    // ------------------------------------------------------------ the windows
    pub fn window(&self, w: Window, p: &mut Profile, ranks: &Rankings, now: f64) -> Msg {
        match w {
            Window::Info { at_gate } => self.info_cmd(p, at_gate),
            Window::Inventory => Self::inventory_cmd(p),
            Window::Rank => self.rank_cmd(p, ranks, now),
        }
    }

    fn cashout(&self, p: &Profile) -> Value {
        let r = run(p);
        let (mut sure, mut maybe) = (Vec::new(), Vec::new());
        if truthy(r) {
            let row = self.reward_row(int(&r["rift"]));
            sure.push(item(
                "resource_collectable_astralite",
                0,
                int(&row["astralite"]),
                0,
            ));
            if truthy(&r["atlas"]) {
                sure.push(item(
                    "resource_collectable_atlas-shard",
                    0,
                    int(&r["atlas"]),
                    0,
                ));
            }
            maybe.push(item(
                "resource_collectable_salvage-core",
                0,
                int(&row["salvage"]),
                0,
            ));
            if truthy(&row["key"]) {
                maybe.push(item(KEY, 0, int(&row["key"]), 0));
            }
        }
        json!({"_": "RogueLiteCashOutCommand", "confirmedList": sure, "chanceUpList": maybe})
    }

    /// `RogueLiteInfoCommand`: the run's indicator.
    pub fn info_cmd(&self, p: &Profile, at_gate: bool) -> Msg {
        let r = run(p);
        let get = |k: &str| r.get(k).map_or(0, int);
        let best: i64 = state(p)
            .get("runs")
            .map_or(&[][..], list)
            .iter()
            .take(3)
            .map(int)
            .sum();
        let mut cpu = Self::cpu_cmd(p).1;
        cpu["_"] = json!("RogueLiteCpuInfoCommand");
        (
            "RogueLiteInfoCommand".into(),
            json!({"isAtGate": at_gate, "cpuInfo": cpu, "shipId": get("shipId"), "score": get("points"), "progress": get("rift"),
                   "cashoutInfo": self.cashout(p), "highscore": best}),
        )
    }

    fn inventory_cmd(p: &mut Profile) -> Msg {
        let r = run(p).clone();
        let (mut fitted, mut stored) = (Vec::new(), Vec::new());
        if truthy(&r) {
            let cfg = p.config(None, Some(text(&r["sid"])));
            let slots = ["laser", "generators", "extra", "upgrades"];
            let ids = slots.iter().filter_map(|s| cfg.get(*s));
            let one = |id: &Value| {
                let key = id.to_string();
                let loot = p.d["items"].get(&key)?.as_str()?;
                Some(item(loot, int(&p.d["upgrade_level"][&key]), 1, int(id)))
            };
            fitted = ids.flat_map(list).filter_map(one).collect();
            stored = list(&r["inventory"]).iter().filter_map(one).collect();
        }
        (
            "RogueLiteInventoryCommand".into(),
            json!({"equipments": fitted, "inventory": stored, "unstableModules": []}),
        )
    }

    /// `RogueLiteRankEventInfoCommand`: the month's ranking (the best three runs; only the player without bots).
    pub fn rank_cmd(&self, p: &Profile, ranks: &Rankings, now: f64) -> Msg {
        let ranked_at = state(p).get("ranked_at").map_or(0, int);
        let (top, me) = monthly::table(p, "astral", None, 10, now);
        let row = |(rank, name, points, mine, at): &monthly::Row| {
            let at = match (mine, *at) {
                (true, _) if *points == 0 => 0,
                (true, _) => ranked_at,
                (false, 0) => (now * 1000.0) as i64,
                (false, at) => at,
            };
            json!({"_": "RankModule", "lastUpdateTime": at, "name": name, "rank": rank, "points": points})
        };
        let rows: Vec<Value> = top.iter().map(row).collect();
        (
            "RogueLiteRankEventInfoCommand".into(),
            json!({"playerRankRanges": ranks.ranges(9),
                   "rankInfoCommand": {"_": "RogueLiteRankInfoCommand", "topRankers": rows, "myRank": row(&me)}, "isEventEnabled": true}),
        )
    }
}

impl Mode for Visit {
    fn title(&self) -> &str {
        NAME
    }

    fn waves(&self) -> &[Value] {
        &self.waves
    }

    /// The deeper, the stronger; the aliens give nothing.
    fn scale(&mut self, s: &mut Stage, _i: usize, _tip: &str) -> Option<Scale> {
        let (r, o, rift) = (run(s.p), &self.me.d["scale"], self.me.rift(s.p));
        let deep = (int(&r["rift"]) - 1) as f64;
        let frenzied = truthy(&r["frenzied"]);
        let wild = |k: &str| if frenzied { num(&o[k]) } else { 1.0 };
        let mut hp = (1.0 + num(&o["rift_hp"]) * deep) * wild("frenzied_hp");
        let mut damage = (1.0 + num(&o["rift_damage"]) * deep) * wild("frenzied_damage");
        if truthy(&rift["boss"]) {
            hp *= num(&o["boss_hp"][text(&rift["name"])]);
            damage *= num(&o["boss_damage"][text(&rift["name"])]);
        }
        Some(Scale {
            hp,
            damage,
            reward: 0.0,
            extra: Value::Null,
        })
    }

    fn started(&mut self, s: &mut Stage, i: usize) {
        let r = run(s.p);
        let wild = if truthy(&r["frenzied"]) {
            " (Frenzied)"
        } else {
            ""
        };
        let (rift, wave) = (int(&r["rift"]).to_string(), (i + 1).to_string());
        let name = format!("{NAME}{wild}");
        let words = [("RIFT", &*rift), ("WAVE", &*wave), ("NAME", &*name)];
        s.send(vec![Shop::screen_key(
            "log_astralascension_wave_name",
            true,
            &words,
        )]);
        if truthy(&self.me.rift(s.p)["boss"]) {
            run_mut(s.p)["wave_start"] = json!(s.view.now);
        }
    }

    /// `rift_done`.
    fn done(&mut self, s: &mut Stage, i: usize) -> After {
        if i + 1 < self.waves.len() {
            return After::Next;
        }
        let (r, pay) = (run(s.p).clone(), &self.me.d["points"]);
        let boss = truthy(&self.me.rift(s.p)["boss"]);
        let rift = int(&r["rift"]);
        let last = rift >= list(&self.me.d["rifts"]).len() as i64;
        let of = |k: &str| int(&pay[k]);
        let mut points = of(if truthy(&r["frenzied"]) {
            "per_frenzied_rift_cleared"
        } else {
            "per_rift_cleared"
        });
        if boss {
            let g = &s.p.d["ship"];
            let top = g.get("hitMax").map_or(1.0, num).max(1.0);
            let left = 100.0 * num(&g["hitPoints"]) / top;
            let t = s.view.now
                - r["wave_start"]
                    .as_f64()
                    .filter(|t| *t != 0.0)
                    .unwrap_or(s.view.now);
            points += of(if rift == 15 {
                "final_boss_defeated"
            } else {
                "mini_boss_defeated"
            });
            points += ((3.0 * left) as i64).min(300);
            points += (450.0 - 0.25 * t).clamp(0.0, 450.0) as i64;
        }
        let sum = int(&r["points"]) + points;
        let x = run_mut(s.p);
        x["points"] = json!(sum);
        x["cleared"] = json!(true);
        let mut msgs = vec![Shop::screen_big(&format!(
            "Rift {rift} cleared! +{points} points"
        ))];
        s.log(format!(
            "   Astral rift {rift} ended: +{points} points ({sum})"
        ));
        if last {
            // the log comes before the messages of the end
            let from = s.acts.len();
            self.me.end_run(s, 16);
            let told = s.acts[from..]
                .iter()
                .take_while(|a| matches!(a, Act::Log(_)));
            let at = from + told.count();
            s.acts.insert(at, Act::Send(msgs));
            let exit = self.me.exit_portal(s.p, s.size);
            s.acts.push(exit);
            return After::Halt;
        }
        if boss {
            msgs.push(Astral::heal(s.p, 0.5));
        }
        msgs.extend(self.me.bounty(s.p, s.rng));
        msgs.push((
            "RogueLiteScoreInfoCommand".into(),
            json!({"score": sum, "progress": rift}),
        ));
        s.send(msgs);
        if !truthy(&run(s.p)["pending"]) {
            let gates = self.me.open_gates(s.p, s.rng, s.size);
            s.acts.extend(gates);
        }
        After::Halt
    }

    /// A single life: the run is over.
    fn on_death(&mut self, s: &mut Stage) -> i64 {
        if truthy(run(s.p)) {
            let reached = int(&run(s.p)["rift"]);
            self.me.end_run(s, reached);
        }
        0
    }
}
