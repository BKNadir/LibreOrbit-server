//! Skylab (`skylab.py`), the module page: the current state, the next upgrade's price and the module's production or
//! storage rows. The action, robot and transport requests come next.

use crate::bundles::Msg;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};

const ORE_ORDER: [&str; 8] = ["1", "2", "3", "11", "12", "4", "13", "14"];
/// `skylab.py`'s `ORDER`: the main page's modules.
const ORDER: [&str; 12] = [
    "DURANIUM_REFINERY",
    "BASE_MODULE",
    "ENDURIUM_COLLECTOR",
    "SOLAR_MODULE",
    "XENO_MODULE",
    "PROMETID_REFINERY",
    "STORAGE_MODULE",
    "TRANSPORT_MODULE",
    "SEPROM_REFINERY",
    "PROMETIUM_COLLECTOR",
    "TERBIUM_COLLECTOR",
    "PROMERIUM_REFINERY",
];
/// `REFINE_ORDER`: the refineries' production order (they share ores).
const REFINE_ORDER: [&str; 4] = [
    "PROMETID_REFINERY",
    "DURANIUM_REFINERY",
    "PROMERIUM_REFINERY",
    "SEPROM_REFINERY",
];

/// An event of `advance`/`deliver`: a window to send, or ores to the cargo.
#[derive(Debug, Clone)]
pub enum Event {
    Receipt {
        key: String,
        sub: String,
        errors: Vec<Value>,
        success: Vec<Value>,
    },
    Ores(Vec<(i64, i64)>),
}

/// `ALWAYS_ON`: the modules the client shows no on/off button for.
/// `UPGRADE_RES`: the storage ores (Prometium, Endurium, Terbium) and the failure code of each.
const UPGRADE_RES: [(&str, i64); 3] = [("1", 33), ("2", 34), ("3", 35)];
const ALWAYS_ON: [&str; 3] = ["BASE_MODULE", "SOLAR_MODULE", "STORAGE_MODULE"];

/// A working refinery in `produce`: its output ore, its hourly production, its inputs (`ore`, per unit) and the output's capacity.
type Refinery = (String, f64, Vec<(String, i64)>, i64);

pub struct Skylab {
    /// `skylab.json`.
    d: Value,
}

impl Skylab {
    pub fn load(data: &GameData) -> Result<Skylab, String> {
        let d = data
            .raw("skylab.json")
            .map_err(|e| format!("skylab.json: {e}"))?;
        Ok(Skylab { d })
    }

    fn ensure(&self, p: &mut Profile, now: f64) {
        if p.d.get("skylab").is_some_and(|s| s.is_object()) {
            return;
        }
        let mut modules = Map::new();
        for (k, v) in self.d["start"]["modules"].as_object().into_iter().flatten() {
            modules.insert(
                k.clone(),
                json!({"level": v[0], "enabled": v[1], "upgrade": null}),
            );
        }
        // `skylab.py` stores the amounts as floats: a save written by either side reads the same
        let mut storage = Map::new();
        for (k, v) in self.d["start"]["storage"].as_object().into_iter().flatten() {
            storage.insert(k.clone(), json!(v.as_f64().unwrap_or(0.0)));
        }
        p.d["skylab"] = json!({
            "modules": modules,
            "storage": storage,
            "robots": {}, "backup": {}, "transport": null, "last": now,
        });
        p.mark_dirty();
    }

    /// The state's creation at login (`game.py`: the world's tick reads it first, which sets `last`).
    pub fn open(&self, p: &mut Profile, now: f64) {
        self.ensure(p, now);
    }

    /// `Skylab.module`: the module's record, created at level 0 (`setdefault`).
    fn touch(&self, p: &mut Profile, key: &str) {
        let modules = p.d["skylab"]["modules"].as_object_mut().expect("skylab");
        modules
            .entry(key)
            .or_insert_with(|| json!({"level": 0, "enabled": false, "upgrade": null}));
    }

    fn level(&self, p: &Profile, key: &str) -> i64 {
        p.d["skylab"]["modules"][key]
            .get("level")
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    fn row(&self, level: i64) -> Value {
        let rows = self.d["levels"].as_array().cloned().unwrap_or_default();
        if rows.is_empty() {
            return json!({});
        }
        let n = level.clamp(1, rows.len() as i64);
        rows[(n - 1) as usize].clone()
    }

    fn capacity(&self, settings: &Settings, p: &Profile, ore: &str) -> i64 {
        let key = self.d["ores"][ore][1].as_str().unwrap_or("");
        let v = self.row(self.level(p, "STORAGE_MODULE"))["storage"][key]
            .as_f64()
            .unwrap_or(0.0);
        let m = settings.multiplier("skylab_storage", None);
        if m == 1.0 {
            v as i64
        } else {
            ((v * m) as i64).min(i32::MAX as i64)
        }
    }

    fn production(&self, p: &Profile, settings: &Settings, key: &str) -> i64 {
        let lv = self.level(p, key);
        if lv <= 0 {
            return 0;
        }
        let k = settings.multiplier("skylab_production", None);
        let row = self.row(lv);
        if self.d["collectors"].get(key).is_some() {
            let raw = row["production"]["raw"].as_f64().unwrap_or(0.0);
            return (raw * self.efficiency(p, key) as f64 / 100.0 * k) as i64;
        }
        if let Some(refinery) = self.d["refineries"].get(key).and_then(Value::as_array) {
            let column = refinery.get(2).and_then(Value::as_str).unwrap_or("");
            return (row["production"][column].as_f64().unwrap_or(0.0) * k) as i64;
        }
        if key == "XENO_MODULE" {
            let column = self.d["xeno"]["column"].as_str().unwrap_or("");
            return (row["production"][column].as_f64().unwrap_or(0.0) * k) as i64;
        }
        0
    }

    fn bonus(&self, p: &Profile, key: &str) -> i64 {
        p.d["skylab"]["robots"]
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|r| self.d["robots"][r[0].as_i64()?.to_string()]["bonus"].as_i64())
            .sum()
    }

    fn efficiency(&self, p: &Profile, key: &str) -> i64 {
        100 + self.bonus(p, key)
    }

    fn ore_info(
        &self,
        settings: &Settings,
        p: &Profile,
        ore: &str,
        n: i64,
        cap: Option<i64>,
    ) -> Value {
        let capacity = cap.unwrap_or_else(|| self.capacity(settings, p, ore));
        json!({"_": "SkylabStorageOreCommand", "current": n, "oreId": ore.parse::<i64>().unwrap_or(0),
               "capacity": capacity, "oreName": self.d["ores"][ore][0]})
    }

    fn robot_price(&self, settings: &Settings, kind: &str) -> (String, i64) {
        let p = &self.d["robots"][kind]["price"];
        let cur = p[0].as_str().unwrap_or("").to_string();
        let value = p[1].as_i64().unwrap_or(0);
        (cur, settings.price("service_price", value, Some("skylab")))
    }

    fn robots_left(&self, p: &Profile, key: &str, now: f64) -> Vec<Value> {
        p.d["skylab"]["robots"]
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let kind = r[0].as_i64()?;
                let end = r[1].as_f64()?;
                Some(json!({"_": "SkylabActiveRobotsLeftTimeCommand",
                             "uridium": if kind == 2 { 1 } else { 0 },
                             "leftTime": ((end - now) as i64).max(0)}))
            })
            .collect()
    }

    fn productivity(&self, settings: &Settings, p: &Profile, key: &str, now: f64) -> Value {
        let price = |kind: &str| {
            let (cur, value) = self.robot_price(settings, kind);
            json!({"_": "SkylabRobotPriceCommand", "priceType": cur, "value": value})
        };
        json!({
            "_": "SkylabModuleProductivityCommand",
            "type1Price": price("1"),
            "efficienty": self.efficiency(p, key),
            "active": p.d["skylab"]["robots"].get(key).and_then(Value::as_array).map_or(0, Vec::len),
            "robotsLeftTimeList": self.robots_left(p, key, now),
            "type2Price": price("2"),
            "bonus": self.bonus(p, key),
            "maxActive": self.d["robots"]["maximum"],
            "inStorage": p.d["skylab"]["backup"].get(key).and_then(Value::as_array).map_or(0, Vec::len),
        })
    }

    fn upgrade(&self, settings: &Settings, p: &Profile, key: &str) -> Value {
        let module = &self.d["modules"][key];
        let group = module["group"].as_str().unwrap_or("");
        let lv = self.level(p, key);
        let max = module["maximum"].as_i64().unwrap_or(0);
        let c = if group.is_empty() || lv >= max {
            None
        } else {
            self.d["costs"][group]
                .as_array()
                .and_then(|a| a.get(lv as usize))
                .cloned()
        };
        let price = |n: i64| settings.price("service_price", n, Some("skylab"));
        let (credits, uridium, source, seconds) = c
            .as_ref()
            .map(|c| {
                (
                    price(c["credits"].as_i64().unwrap_or(0)),
                    price(c["uridium"].as_i64().unwrap_or(0)),
                    c["source"].as_i64().unwrap_or(0),
                    settings.duration(c["duration_sec"].as_i64().unwrap_or(0), Some("skylab")),
                )
            })
            .unwrap_or((0, 0, 0, 0));
        json!({
            "_": "SkylabModuleUpgradeCommand",
            "timeLeft": 0,
            "credits": credits,
            "terbium": source,
            "uridiumInstant": uridium,
            "endurium": source,
            "prometium": source,
            "timeNormal": seconds / 60,
        })
    }

    /// `transport_time`: `unit_sec` per ore (everyone is Premium: `premium_unit_sec`, `player_profile.py`).
    fn transport_time(&self, settings: &Settings, total: f64) -> i64 {
        let per = self.d["transport"]["premium_unit_sec"]
            .as_f64()
            .unwrap_or(0.0);
        settings.duration((total * per).ceil() as i64, Some("skylab"))
    }

    /// `view`: `SkylabViewModuleBackCommand`.
    pub fn view(&self, key: &str, settings: &Settings, p: &mut Profile, now: f64) -> Option<Msg> {
        self.d["modules"].get(key)?;
        self.ensure(p, now);
        self.touch(p, key);
        let production = self.production(p, settings, key);
        let upgrade = self.upgrade(settings, p, key);
        let mut info = json!({"_": "SkylabCollectorInfoCommand", "production": production,
                              "maxTime": 0, "leftTime": 0});
        let mut prod = Value::Null;
        let mut xeno = json!({"_": "SkylabXenoInfoCommand", "activeEfficiency": 0,
                              "activeConsumption": 0, "inactiveConsumption": 0, "activeEnergy": 0});
        let mut ores: Vec<Value> = Vec::new();
        if self.d["collectors"].get(key).is_some() {
            prod = self.productivity(settings, p, key, now);
            let ore = self.d["collectors"][key].as_str().unwrap_or("");
            ores.push(self.ore_info(settings, p, ore, production, None));
        } else if let Some(refinery) = self.d["refineries"].get(key).and_then(Value::as_array) {
            let out = refinery[0].as_str().unwrap_or("");
            let inputs = refinery[1].as_object().cloned().unwrap_or_default();
            for (ore, k) in inputs {
                ores.push(self.ore_info(
                    settings,
                    p,
                    &ore,
                    -production * k.as_i64().unwrap_or(0),
                    None,
                ));
            }
            ores.push(self.ore_info(settings, p, out, production, None));
        } else if key == "XENO_MODULE" {
            let ore = self.d["xeno"]["ore"].as_str().unwrap_or("");
            // the refine of the Xenomit from the storage (`skylab.py`: `activeConsumption`)
            let consumo = if self.working(p, "PROMERIUM_REFINERY") {
                let k = self.d["refineries"]["PROMERIUM_REFINERY"][1]
                    .get(ore)
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                self.production(p, settings, "PROMERIUM_REFINERY") * k
            } else {
                0
            };
            xeno = json!({"_": "SkylabXenoInfoCommand", "activeEfficiency": production,
                          "activeConsumption": consumo, "inactiveConsumption": 0,
                          "activeEnergy": self.energy(p, key)});
            ores.push(self.ore_info(settings, p, ore, production, None));
        } else if key == "STORAGE_MODULE" {
            let lv = self.level(p, key);
            let max = self.d["modules"][key]["maximum"].as_i64().unwrap_or(0);
            let next = if lv < max {
                Some(self.row(lv + 1))
            } else {
                None
            };
            for ore in ORE_ORDER {
                let storage_key = self.d["ores"][ore][1].as_str().unwrap_or("");
                let (current, cap) = match &next {
                    Some(row) => {
                        let next_cap = row["storage"][storage_key].as_i64().unwrap_or(0);
                        (next_cap - self.capacity(settings, p, ore), Some(next_cap))
                    }
                    None => (0, None),
                };
                ores.push(self.ore_info(settings, p, ore, current, cap));
            }
        } else if key == "TRANSPORT_MODULE" {
            // a transport in progress: its load and the times (`skylab.py`)
            if let Some(tr) = p.d["skylab"].get("transport").filter(|t| !t.is_null()) {
                let cargo = tr
                    .get("cargo")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let total: f64 = cargo.values().filter_map(Value::as_f64).sum();
                let end = tr.get("end_time").and_then(Value::as_f64).unwrap_or(0.0);
                info = json!({"_": "SkylabCollectorInfoCommand", "production": total as i64,
                              "maxTime": self.transport_time(settings, total),
                              "leftTime": ((end - now) as i64).max(0)});
                let mut rows: Vec<(&String, &Value)> = cargo.iter().collect();
                rows.sort_by_key(|(o, _)| {
                    ORE_ORDER.iter().position(|x| x == *o).unwrap_or(usize::MAX)
                });
                for (ore, n) in rows {
                    let n = n.as_f64().unwrap_or(0.0) as i64;
                    ores.push(self.ore_info(settings, p, ore, n, None));
                }
            }
        }
        let efficiency = if self.d["collectors"].get(key).is_some() {
            self.efficiency(p, key)
        } else {
            0
        };
        Some((
            "SkylabViewModuleBackCommand".to_string(),
            json!({
                "collectorInfo": info,
                "upgrade": upgrade,
                "productivity": prod,
                "xenoInfo": xeno,
                "strorageInfo": {"_": "SkylabStorageInfoCommand", "efficiency": efficiency,
                                 "infoOreList": ores},
                "moduleName": key,
            }),
        ))
    }

    fn amount(&self, p: &Profile, ore: &str) -> i64 {
        p.d["skylab"]["storage"]
            .get(ore)
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as i64
    }

    fn energy(&self, p: &Profile, key: &str) -> i64 {
        if key == "SOLAR_MODULE" {
            return 0;
        }
        let lv = self.level(p, key);
        if lv <= 0 {
            return 0;
        }
        self.row(lv)["energy"].as_i64().unwrap_or(0)
    }

    fn working(&self, p: &Profile, key: &str) -> bool {
        let module = &p.d["skylab"]["modules"][key];
        let upgrade = module.get("upgrade").is_some_and(|u| !u.is_null());
        !upgrade
            && module
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            && self.level(p, key) > 0
    }

    fn state(&self, p: &Profile, key: &str) -> &'static str {
        if p.d["skylab"]["modules"][key]
            .get("upgrade")
            .is_some_and(|u| !u.is_null())
        {
            return "UPGRADE";
        }
        if self.working(p, key) {
            "ACTIVE"
        } else {
            "INACTIVE"
        }
    }

    fn consumption(&self, p: &Profile, keys: &[String]) -> i64 {
        keys.iter()
            .filter(|k| k.as_str() != "SOLAR_MODULE" && self.working(p, k))
            .map(|k| self.energy(p, k))
            .sum()
    }

    fn solar(&self, p: &Profile) -> i64 {
        self.row(self.level(p, "SOLAR_MODULE"))["solar"]
            .as_i64()
            .unwrap_or(0)
    }

    /// `produce`: the collectors, the Xeno module and the refineries fill the storage (`hours` of production).
    fn produce(&self, settings: &Settings, p: &mut Profile, hours: f64) {
        let collectors: Vec<(String, f64, i64)> = self.d["collectors"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| self.working(p, k))
            .map(|(k, ore)| {
                let ore = ore.as_str().unwrap_or("").to_string();
                (
                    ore.clone(),
                    self.production(p, settings, k) as f64,
                    self.capacity(settings, p, &ore),
                )
            })
            .collect();
        let xeno = self.working(p, "XENO_MODULE").then(|| {
            let ore = self.d["xeno"]["ore"].as_str().unwrap_or("").to_string();
            (
                ore.clone(),
                self.production(p, settings, "XENO_MODULE") as f64,
                self.capacity(settings, p, &ore),
            )
        });
        let refineries: Vec<Refinery> = REFINE_ORDER
            .iter()
            .filter(|k| self.working(p, k))
            .filter_map(|k| {
                let r = self.d["refineries"].get(*k)?;
                let out = r[0].as_str()?.to_string();
                let inputs: Vec<(String, i64)> = r[1]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(o, k)| (o.clone(), k.as_i64().unwrap_or(0)))
                    .collect();
                Some((
                    out.clone(),
                    self.production(p, settings, k) as f64,
                    inputs,
                    self.capacity(settings, p, &out),
                ))
            })
            .collect();
        let st = p.d["skylab"]["storage"].as_object_mut().expect("skylab");
        let get =
            |st: &Map<String, Value>, ore: &str| st.get(ore).and_then(Value::as_f64).unwrap_or(0.0);
        for (ore, prod, cap) in collectors {
            add_ore(st, &ore, prod * hours, cap);
        }
        if let Some((ore, prod, cap)) = xeno {
            add_ore(st, &ore, prod * hours, cap);
        }
        for (out, prod, inputs, cap) in refineries {
            let mut n = prod * hours;
            n = n.min(cap as f64 - get(st, &out));
            for (o, k) in &inputs {
                n = n.min(get(st, o) / *k as f64);
            }
            if n <= 0.0 {
                continue;
            }
            for (o, k) in &inputs {
                let cur = get(st, o);
                st.insert(o.clone(), json!((cur - n * *k as f64).max(0.0)));
            }
            add_ore(st, &out, n, cap);
        }
        p.mark_dirty();
    }

    /// `advance`: production since the last computation and the events in between (finishing upgrades, robots,
    /// transport), step by step so that production and consumption keep the fork's order.
    fn advance(
        &self,
        settings: &Settings,
        p: &mut Profile,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Event> {
        let last = p.d["skylab"]
            .get("last")
            .and_then(Value::as_f64)
            .unwrap_or(now);
        let mut t = last.min(now);
        let mut out = Vec::new();
        loop {
            let mut next = now.min(t + 600.0);
            for e in self.event_times(p, t) {
                if e <= now && e < next {
                    next = e;
                }
            }
            if next > t {
                self.produce(settings, p, (next - t) / 3600.0);
            }
            t = next;
            out.extend(self.fire(settings, p, t, log));
            if t >= now {
                break;
            }
        }
        p.d["skylab"]["last"] = json!(now);
        p.mark_dirty();
        out
    }

    /// `events(after)`: the pending upgrade, robot and transport moments after `after`.
    fn event_times(&self, p: &Profile, after: f64) -> Vec<f64> {
        let st = &p.d["skylab"];
        let mut ev: Vec<f64> = st["modules"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, m)| m.get("upgrade").and_then(Value::as_f64))
            .collect();
        for rs in st["robots"].as_object().into_iter().flatten() {
            ev.extend(
                rs.1.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r.get(1).and_then(Value::as_f64)),
            );
        }
        if let Some(end) = st
            .get("transport")
            .and_then(|t| t.get("end_time"))
            .and_then(Value::as_f64)
        {
            ev.push(end);
        }
        ev.retain(|e| *e > after);
        ev
    }

    /// `fire`: the events that end at `t` (upgrade finished, robot replaced, transport arrived).
    fn fire(&self, settings: &Settings, p: &mut Profile, t: f64, log: &dyn Fn(&str)) -> Vec<Event> {
        let mut out = Vec::new();
        let keys: Vec<String> = p.d["skylab"]["modules"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            let due = p.d["skylab"]["modules"][&key]
                .get("upgrade")
                .and_then(Value::as_f64)
                .is_some_and(|u| u <= t);
            if due {
                out.push(self.finish_upgrade(p, &key, 46, log));
            }
        }
        let robot_keys: Vec<String> = p.d["skylab"]["robots"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        for key in robot_keys {
            let alive: Vec<Value> = p.d["skylab"]["robots"][&key]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r.get(1).and_then(Value::as_f64).is_some_and(|b| b > t))
                .cloned()
                .collect();
            let lost = p.d["skylab"]["robots"][&key].as_array().map_or(0, Vec::len) - alive.len();
            let mut alive = alive;
            for _ in 0..lost {
                let spare = p.d["skylab"]["backup"]
                    .get(&key)
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .cloned();
                let Some(kind) = spare else { break };
                if let Some(a) = p.d["skylab"]["backup"][&key].as_array_mut() {
                    a.remove(0);
                }
                alive.push(json!([
                    kind,
                    t + self.d["robots"]["lifetime_sec"].as_i64().unwrap_or(0) as f64
                ]));
            }
            p.d["skylab"]["robots"][&key] = Value::Array(alive);
            p.mark_dirty();
        }
        let due = p.d["skylab"]["transport"]
            .get("end_time")
            .and_then(Value::as_f64)
            .is_some_and(|e| e <= t);
        if due {
            let cargo = p.d["skylab"]["transport"]
                .get("cargo")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            p.d["skylab"]["transport"] = Value::Null;
            p.mark_dirty();
            out.extend(self.deliver(p, &cargo, settings, log));
        }
        out
    }

    /// `finish_upgrade`: one level more, and the module off if the solar module cannot power it.
    fn finish_upgrade(&self, p: &mut Profile, key: &str, code: i64, log: &dyn Fn(&str)) -> Event {
        let level = self.level(p, key) + 1;
        if let Some(m) = p.d["skylab"]["modules"]
            .get_mut(key)
            .and_then(Value::as_object_mut)
        {
            m.insert("level".into(), json!(level));
            m.insert("upgrade".into(), Value::Null);
        }
        let working = self.working(p, key);
        let others = self.consumption(p, &self.module_keys(p))
            - if working { self.energy(p, key) } else { 0 };
        if !ALWAYS_ON.contains(&key) && others + self.energy(p, key) > self.solar(p) {
            if let Some(m) = p.d["skylab"]["modules"]
                .get_mut(key)
                .and_then(Value::as_object_mut)
            {
                m.insert("enabled".into(), json!(false));
            }
        }
        p.mark_dirty();
        log(&format!("   Skylab: {key} level {level}"));
        Event::Receipt {
            key: key.to_string(),
            sub: String::new(),
            errors: Vec::new(),
            success: vec![json!(code)],
        }
    }

    /// `deliver`: the transport's load to the ship's cargo (over capacity if need be).
    fn deliver(
        &self,
        p: &mut Profile,
        cargo: &Map<String, Value>,
        settings: &Settings,
        log: &dyn Fn(&str),
    ) -> Vec<Event> {
        let mut got: Vec<(i64, i64)> = Vec::new();
        for (ore, n) in cargo {
            let n = n.as_f64().unwrap_or(0.0) as i64;
            if n <= 0 {
                continue;
            }
            let Some(t) = self.d["ores"]
                .get(ore)
                .and_then(|o| o.get(2))
                .and_then(Value::as_i64)
            else {
                continue;
            };
            match got.iter_mut().find(|(x, _)| *x == t) {
                Some(row) => row.1 += n,
                None => got.push((t, n)),
            }
        }
        let list: Vec<String> = got.iter().map(|(t, n)| format!("{t}: {n}")).collect();
        log(&format!(
            "   Skylab: transport arrived {{{}}}",
            list.join(", ")
        ));
        if got.is_empty() {
            return vec![Event::Receipt {
                key: "TRANSPORT_MODULE".to_string(),
                sub: "startTransport".to_string(),
                errors: Vec::new(),
                success: vec![json!(53)],
            }];
        }
        p.add_ores(&got, settings);
        vec![
            Event::Ores(got),
            Event::Receipt {
                key: "TRANSPORT_MODULE".to_string(),
                sub: "startTransport".to_string(),
                errors: Vec::new(),
                success: vec![json!(53)],
            },
        ]
    }

    fn module_keys(&self, p: &Profile) -> Vec<String> {
        p.d["skylab"]["modules"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// `render`: the events as messages (`_ores` goes to the cargo, `_receipt` to the window).
    #[allow(clippy::too_many_arguments)]
    fn render(
        &self,
        shop: &crate::shop::Shop,
        items: &crate::items::ItemData,
        modules: &crate::ship_module::ShipModules,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        events: Vec<Event>,
        now: f64,
    ) -> Vec<Msg> {
        let mut out = Vec::new();
        for e in events {
            match e {
                Event::Receipt {
                    key,
                    sub,
                    errors,
                    success,
                } => {
                    out.push(self.main_view(settings, p, now));
                    out.push(self.receipt(p, &key, &sub, &errors, &success, now));
                }
                Event::Ores(ores) => {
                    out.push((
                        "AttributeOreCountUpdateCommand".to_string(),
                        json!({"oreCountList": p.add_ores(&ores, settings)}),
                    ));
                    let mut types: Vec<i64> = ores.iter().map(|(t, _)| *t).collect();
                    types.sort_unstable();
                    out.push(shop.ore_pack(items, modules, p, rng, &types));
                }
            }
        }
        out
    }

    /// `main_view`: `SkylabMainViewCommand` (the modules and the storage).
    fn main_view(&self, settings: &Settings, p: &mut Profile, now: f64) -> Msg {
        self.ensure(p, now);
        for key in ORDER {
            self.touch(p, key);
        }
        let keys: Vec<String> = self.d["modules"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        let mut ordered: Vec<String> = Vec::new();
        for k in ORDER {
            if keys.iter().any(|x| x == k) {
                ordered.push(k.to_string());
            }
        }
        let consumption = self.consumption(p, &keys);
        let solar = self.solar(p);
        let mods: Vec<Value> = ordered
            .iter()
            .map(|key| {
                let power = if key == "SOLAR_MODULE" {
                    consumption
                } else if self.working(p, key) {
                    self.energy(p, key)
                } else {
                    0
                };
                let max_power = if key == "SOLAR_MODULE" { solar } else { -1 };
                json!({
                    "_": "SkylabMainViewModuleCommand",
                    "maxLevel": self.d["modules"][key]["maximum"],
                    "state": self.state(p, key),
                    "moduleType": key,
                    "efficiency": if self.d["collectors"].get(key).is_some() {
                        self.bonus(p, key)
                    } else {
                        0
                    },
                    "currentPower": power,
                    "maxPower": max_power,
                    "level": self.level(p, key),
                })
            })
            .collect();
        let ores: Vec<Value> = ORE_ORDER
            .iter()
            .map(|ore| {
                json!({
                    "_": "SkylabStorageOreCommand",
                    "current": self.amount(p, ore),
                    "oreId": ore.parse::<i64>().unwrap_or(0),
                    "capacity": self.capacity(settings, p, ore),
                    "oreName": self.d["ores"][*ore][0],
                })
            })
            .collect();
        (
            "SkylabMainViewCommand".to_string(),
            json!({"listModule": mods, "oreList": ores}),
        )
    }

    /// `receipt`: the action's pop-up (`SkylabUnifiedReceiptCommand`).
    /// `stack_args`: a success/error code with the module, level and date placeholders.
    fn stack_args(&self, code: i64, key: &str, p: &Profile, now: f64) -> Value {
        let mut args = Vec::new();
        if self.d["modules"].get(key).is_some() {
            let lv = self.level(p, key) + if code == 40 || code == 43 { 1 } else { 0 };
            let date = lo_core::pytime::from_timestamp(now)
                .map(|t| t.format("%d.%m.%Y").to_string())
                .unwrap_or_default();
            for (k, v) in [
                (2, format!(":res:skylab_{}", key.to_lowercase())),
                (3, lv.to_string()),
                (4, date),
            ] {
                args.push(
                    json!({"_": "ArgStackCommand", "type": 0, "value2": Value::Null,
                                  "key": k, "value": v}),
                );
            }
        }
        json!({"_": "BaseStackCommand", "type": 0, "enumBaseKey": code,
               "stringBasekey": "", "argsList": args})
    }

    /// `raw`: a client text not among the BaseKeys (the Xeno module's limit), as a translated value.
    fn raw(&self, key: &str) -> Value {
        json!({"_": "BaseStackCommand", "type": 1, "enumBaseKey": 0, "stringBasekey": "XXX",
               "argsList": [{"_": "ArgStackCommand", "type": 0, "value2": Value::Null,
                             "key": 12, "value": format!(":res:{key}")}]})
    }

    /// `receipt`: the action's pop-up (`SkylabUnifiedReceiptCommand`); success texts go in `errorId` too.
    fn receipt(
        &self,
        p: &Profile,
        construction: &str,
        subaction: &str,
        errors: &[Value],
        success: &[Value],
        now: f64,
    ) -> Msg {
        let mut texts: Vec<Value> = Vec::new();
        for c in errors.iter().chain(success) {
            texts.push(match c {
                Value::Number(n) => self.stack_args(n.as_i64().unwrap_or(0), construction, p, now),
                other => other.clone(),
            });
        }
        let robots = if self.d["collectors"].get(construction).is_some() {
            self.robots_left(p, construction, now)
        } else {
            Vec::new()
        };
        (
            "SkylabUnifiedReceiptCommand".to_string(),
            json!({
                "construction": if texts.is_empty() { "" } else { construction },
                "resultId": 0,
                "transportPrice": self.d["transport"]["fast_uridium"],
                "robotsLeftTimeList": robots,
                "subaction": subaction,
                "errorId": texts,
                "sucessId": [],
            }),
        )
    }

    pub fn handles(name: &str) -> bool {
        matches!(
            name,
            "SkylabViewModuleRequest" | "SkylabPurchaseRobotRequest" | "SkylabActionRequest"
        )
    }

    /// `upgrade_cost`: the next upgrade's prices (`None` when there is no next level).
    fn cost(&self, settings: &Settings, p: &Profile, key: &str) -> Option<(i64, i64, i64, i64)> {
        let module = &self.d["modules"][key];
        let group = module["group"].as_str().unwrap_or("");
        let lv = self.level(p, key);
        if group.is_empty() || lv >= module["maximum"].as_i64().unwrap_or(0) {
            return None;
        }
        let c = self.d["costs"][group].as_array()?.get(lv as usize)?.clone();
        let price = |n: i64| settings.price("service_price", n, Some("skylab"));
        Some((
            price(c["credits"].as_i64().unwrap_or(0)),
            price(c["uridium"].as_i64().unwrap_or(0)),
            c["source"].as_i64().unwrap_or(0),
            settings.duration(c["duration_sec"].as_i64().unwrap_or(0), Some("skylab")),
        ))
    }

    /// `check_upgrade`: can it be upgraded -> the error text (a code or a raw text) or `None`.
    fn check_upgrade(&self, p: &Profile, key: &str) -> Option<Value> {
        let module = self.d["modules"].get(key)?;
        let group = module["group"].as_str().unwrap_or("");
        let lv = self.level(p, key);
        if group.is_empty() || lv >= module["maximum"].as_i64().unwrap_or(0) {
            return Some(json!(30));
        }
        let upgrading = p.d["skylab"]["modules"]
            .get(key)
            .and_then(|m| m.get("upgrade"))
            .is_some_and(|u| !u.is_null());
        if upgrading {
            return Some(json!(42));
        }
        if key != "BASE_MODULE" && lv + 1 > self.level(p, "BASE_MODULE") {
            return Some(json!(31));
        }
        if key == "PROMERIUM_REFINERY" && lv + 1 > self.level(p, "XENO_MODULE") {
            return Some(self.raw("skylab_message_upgrade_xenomoduleLevel"));
        }
        let enabled = p.d["skylab"]["modules"]
            .get(key)
            .and_then(|m| m.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if key != "SOLAR_MODULE" && enabled {
            let keys = self.module_keys(p);
            let consumption = self.consumption(p, &keys);
            let running = self.working(p, key);
            let now_energy = if running { self.energy(p, key) } else { 0 };
            if consumption - now_energy + self.energy_at(p, key, lv + 1) > self.solar(p) {
                return Some(json!(41));
            }
        }
        None
    }

    /// `energy(key, level)` for a level other than the current one.
    fn energy_at(&self, _p: &Profile, key: &str, level: i64) -> i64 {
        if level > 0 && key != "SOLAR_MODULE" {
            self.row(level)["energy"].as_i64().unwrap_or(0)
        } else {
            0
        }
    }

    fn storage_add(&self, p: &mut Profile, ore: &str, n: f64) {
        if let Some(st) = p.d["skylab"]["storage"].as_object_mut() {
            let cur = st.get(ore).and_then(Value::as_f64).unwrap_or(0.0);
            st.insert(ore.to_string(), json!(cur + n));
        }
        p.mark_dirty();
    }

    fn spend_credits(&self, items: &crate::items::ItemData, p: &mut Profile, n: i64, key: &str) {
        if n <= 0 {
            return;
        }
        let need = [(("currency_credits").to_string(), n)];
        let _ = crate::inventory::spend(
            items,
            p,
            &need,
            "buy_SPECIAL",
            &format!("skylab_{}", key.to_lowercase()),
        );
    }

    /// `upgrade`: a timed upgrade (credits and storage ores) -> (errors, success).
    fn start_upgrade(
        &self,
        items: &crate::items::ItemData,
        settings: &Settings,
        p: &mut Profile,
        key: &str,
        now: f64,
        log: &dyn Fn(&str),
    ) -> (Vec<Value>, Vec<Value>) {
        if let Some(err) = self.check_upgrade(p, key) {
            return (vec![err], Vec::new());
        }
        let Some((credits, _uridium, source, seconds)) = self.cost(settings, p, key) else {
            return (vec![json!(30)], Vec::new());
        };
        let have = p.d["pilot"]
            .get("credits")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as i64;
        if have < credits {
            return (vec![json!(32)], Vec::new());
        }
        for (ore, code) in UPGRADE_RES {
            if self.amount(p, ore) < source {
                return (vec![json!(code)], Vec::new());
            }
        }
        self.spend_credits(items, p, credits, key);
        for (ore, _) in UPGRADE_RES {
            self.storage_add(p, ore, -(source as f64));
        }
        let level = self.level(p, key);
        if let Some(m) = p.d["skylab"]["modules"]
            .get_mut(key)
            .and_then(Value::as_object_mut)
        {
            m.insert("upgrade".into(), json!(now + seconds as f64));
            if level == 0 {
                m.insert("enabled".into(), json!(true));
            }
        }
        p.mark_dirty();
        log(&format!(
            "   Skylab: {key} -> {} upgrade started ({seconds} s, {credits} C, {source} x3 resources)",
            level + 1
        ));
        (Vec::new(), vec![json!(40)])
    }

    /// `instant_upgrade`: the next level at once, with uridium only.
    fn instant_upgrade(
        &self,
        items: &crate::items::ItemData,
        settings: &Settings,
        p: &mut Profile,
        key: &str,
        _now: f64,
        log: &dyn Fn(&str),
    ) -> (Vec<Value>, Vec<Value>) {
        if let Some(err) = self.check_upgrade(p, key) {
            return (vec![err], Vec::new());
        }
        let Some((_credits, uridium, _source, _seconds)) = self.cost(settings, p, key) else {
            return (vec![json!(30)], Vec::new());
        };
        let have = p.d["pilot"]
            .get("uridium")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as i64;
        if have < uridium {
            return (vec![json!(44)], Vec::new());
        }
        let need = [("currency_uridium".to_string(), uridium)];
        let _ = crate::inventory::spend(
            items,
            p,
            &need,
            "buy_SPECIAL",
            &format!("skylab_{}", key.to_lowercase()),
        );
        if self.level(p, key) == 0 {
            if let Some(m) = p.d["skylab"]["modules"]
                .get_mut(key)
                .and_then(Value::as_object_mut)
            {
                m.insert("enabled".into(), json!(true));
            }
        }
        let _ = self.finish_upgrade(p, key, 45, log);
        log(&format!(
            "   Skylab: {key} upgraded instantly ({uridium} U)"
        ));
        (Vec::new(), vec![json!(45)])
    }

    /// `finish_price`: what finishing the running upgrade costs.
    fn finish_price(&self, settings: &Settings, p: &Profile, key: &str, now: f64) -> i64 {
        let Some(upgrade) = p.d["skylab"]["modules"]
            .get(key)
            .and_then(|m| m.get("upgrade"))
            .and_then(Value::as_f64)
        else {
            return 0;
        };
        let level = self.level(p, key);
        let Some(module) = self.d["modules"].get(key) else {
            return 0;
        };
        let group = module["group"].as_str().unwrap_or("");
        let Some(c) = self.d["costs"][group]
            .as_array()
            .and_then(|a| a.get(level as usize))
        else {
            return 0;
        };
        let u = settings.price(
            "service_price",
            c["uridium"].as_i64().unwrap_or(0),
            Some("skylab"),
        );
        let secs = settings.duration(c["duration_sec"].as_i64().unwrap_or(0), Some("skylab"));
        let left = (upgrade - now).max(0.0);
        (1.0f64.max((u as f64 * left / secs.max(1) as f64).ceil())) as i64
    }

    /// `instant_finish`: the running upgrade finished now.
    fn instant_finish(
        &self,
        items: &crate::items::ItemData,
        settings: &Settings,
        p: &mut Profile,
        key: &str,
        now: f64,
        log: &dyn Fn(&str),
    ) -> (Vec<Value>, Vec<Value>) {
        if self.d["modules"].get(key).is_none() {
            return (vec![json!(30)], Vec::new());
        }
        let upgrading = p.d["skylab"]["modules"]
            .get(key)
            .and_then(|m| m.get("upgrade"))
            .is_some_and(|u| !u.is_null());
        if !upgrading {
            let max = self.d["modules"][key]["maximum"].as_i64().unwrap_or(0);
            return (
                vec![json!(if self.level(p, key) >= max { 30 } else { 42 })],
                Vec::new(),
            );
        }
        let price = self.finish_price(settings, p, key, now);
        let have = p.d["pilot"]
            .get("uridium")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as i64;
        if have < price {
            return (vec![json!(44)], Vec::new());
        }
        let need = [("currency_uridium".to_string(), price)];
        let _ = crate::inventory::spend(
            items,
            p,
            &need,
            "buy_SPECIAL",
            &format!("skylab_{}", key.to_lowercase()),
        );
        let _ = self.finish_upgrade(p, key, 46, log);
        log(&format!("   Skylab: {key} upgrade finished ({price} U)"));
        (Vec::new(), vec![json!(45), json!(46)])
    }

    /// `abort`: cancel the running upgrade (what was spent is not returned).
    fn abort(&self, p: &mut Profile, key: &str, log: &dyn Fn(&str)) -> (Vec<Value>, Vec<Value>) {
        if self.d["modules"].get(key).is_none() {
            return (Vec::new(), Vec::new());
        }
        let upgrading = p.d["skylab"]["modules"]
            .get(key)
            .and_then(|m| m.get("upgrade"))
            .is_some_and(|u| !u.is_null());
        if !upgrading {
            return (Vec::new(), Vec::new());
        }
        let level = self.level(p, key);
        if let Some(m) = p.d["skylab"]["modules"]
            .get_mut(key)
            .and_then(Value::as_object_mut)
        {
            m.insert("upgrade".into(), Value::Null);
            if level == 0 {
                m.insert("enabled".into(), json!(false));
            }
        }
        p.mark_dirty();
        log(&format!(
            "   Skylab: {key} upgrade cancelled (what was spent is not returned)"
        ));
        (Vec::new(), vec![json!(43)])
    }

    /// `toggle`: on/off, with the energy rule.
    fn toggle(&self, p: &mut Profile, key: &str, on: bool) -> (Vec<Value>, Vec<Value>) {
        if self.d["modules"].get(key).is_none() || ALWAYS_ON.contains(&key) {
            return (Vec::new(), Vec::new());
        }
        let level = self.level(p, key);
        if on {
            if level <= 0 {
                return (vec![json!(36)], Vec::new());
            }
            let upgrading = p.d["skylab"]["modules"]
                .get(key)
                .and_then(|m| m.get("upgrade"))
                .is_some_and(|u| !u.is_null());
            if upgrading {
                return (vec![json!(42)], Vec::new());
            }
            if !self.working(p, key) {
                let keys = self.module_keys(p);
                if self.consumption(p, &keys) + self.energy(p, key) > self.solar(p) {
                    return (vec![json!(39)], Vec::new());
                }
            }
        }
        if let Some(m) = p.d["skylab"]["modules"]
            .get_mut(key)
            .and_then(Value::as_object_mut)
        {
            m.insert("enabled".into(), json!(on));
        }
        p.mark_dirty();
        (Vec::new(), vec![json!(if on { 38 } else { 37 })])
    }

    /// The `SkylabActionRequest` ore fields: `countPrometium` ... -> ore id.
    fn count_fields(&self) -> Vec<(String, String)> {
        self.d["ores"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| {
                let name = v.get(0)?.as_str()?;
                Some((format!("count{name}"), k.clone()))
            })
            .collect()
    }

    /// `transport`: start, fast-send or finish the transport -> (errors, success, extra messages).
    #[allow(clippy::too_many_arguments)]
    fn transport(
        &self,
        shop: &crate::shop::Shop,
        items: &crate::items::ItemData,
        modules: &crate::ship_module::ShipModules,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> (Vec<Value>, Vec<Value>, Vec<Msg>) {
        let mode = f.get("transportMode").and_then(Value::as_str).unwrap_or("");
        let price = settings.price(
            "service_price",
            self.d["transport"]["fast_uridium"].as_i64().unwrap_or(0),
            Some("skylab"),
        );
        if mode == "instantFinish" {
            let cargo = p.d["skylab"]["transport"]
                .get("cargo")
                .and_then(Value::as_object)
                .cloned();
            let Some(cargo) = cargo else {
                return (vec![json!(22)], Vec::new(), Vec::new());
            };
            let have = p.d["pilot"]
                .get("uridium")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as i64;
            if have < price {
                return (vec![json!(47)], Vec::new(), Vec::new());
            }
            let need = [("currency_uridium".to_string(), price)];
            let _ = crate::inventory::spend(items, p, &need, "buy_SPECIAL", "skylab_transport");
            p.d["skylab"]["transport"] = Value::Null;
            p.mark_dirty();
            let events = self.deliver(p, &cargo, settings, log);
            let extra = self.render(shop, items, modules, settings, p, rng, events, now);
            return (Vec::new(), vec![json!(53)], extra);
        }
        if !self.working(p, "TRANSPORT_MODULE") {
            return (vec![json!(22)], Vec::new(), Vec::new());
        }
        let busy = p.d["skylab"]["transport"].as_object().is_some();
        if busy {
            return (vec![json!(48)], Vec::new(), Vec::new());
        }
        let mut load: Map<String, Value> = Map::new();
        for (field, ore) in self.count_fields() {
            let n = f
                .get(&field)
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .max(0.0) as i64;
            let n = n.min(self.amount(p, &ore));
            if n > 0 {
                load.insert(ore, json!(n));
            }
        }
        let total: f64 = load.values().filter_map(Value::as_f64).sum();
        let asked = self
            .count_fields()
            .iter()
            .any(|(field, _)| f.get(field).and_then(Value::as_f64).unwrap_or(0.0) > 0.0);
        if !asked {
            return (vec![json!(49)], Vec::new(), Vec::new());
        }
        if total <= 0.0 {
            return (vec![json!(51)], Vec::new(), Vec::new());
        }
        let free = p.d["ship"]
            .get("cargoSpaceMax")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as i64
            - p.cargo_used();
        if total as i64 > free {
            return (vec![json!(50)], Vec::new(), Vec::new());
        }
        if mode == "fast" {
            let have = p.d["pilot"]
                .get("uridium")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as i64;
            if have < price {
                return (vec![json!(47)], Vec::new(), Vec::new());
            }
            let need = [("currency_uridium".to_string(), price)];
            let _ = crate::inventory::spend(items, p, &need, "buy_SPECIAL", "skylab_transport");
        }
        for (ore, n) in &load {
            let n = n.as_f64().unwrap_or(0.0);
            let cur = p.d["skylab"]["storage"]
                .get(ore)
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            if let Some(st) = p.d["skylab"]["storage"].as_object_mut() {
                st.insert(ore.clone(), json!(cur - n));
            }
        }
        let (extra, success) = if mode == "fast" {
            let events = self.deliver(p, &load, settings, log);
            (
                self.render(shop, items, modules, settings, p, rng, events, now),
                vec![json!(52), json!(53)],
            )
        } else {
            let end = now
                + self.transport_time(
                    settings,
                    load.values().filter_map(Value::as_f64).sum::<f64>(),
                ) as f64;
            p.d["skylab"]["transport"] = json!({"end_time": end, "cargo": load});
            (Vec::new(), vec![json!(52)])
        };
        p.mark_dirty();
        log(&format!(
            "   Skylab: transport {} {}",
            if mode == "fast" {
                "instantly"
            } else {
                "started"
            },
            py_value(&Value::Object(load.clone()))
        ));
        (Vec::new(), success, extra)
    }

    /// `productivity_msg`: the collector's productivity again (after a robot purchase).
    fn productivity_msg(&self, settings: &Settings, p: &Profile, key: &str, now: f64) -> Msg {
        let mut v = self.productivity(settings, p, key, now);
        if let Some(o) = v.as_object_mut() {
            o.shift_remove("_");
        }
        ("SkylabModuleProductivityCommand".to_string(), v)
    }

    fn robots_bought(&self) -> Value {
        json!({"_": "BaseStackCommand", "type": 1, "enumBaseKey": 0, "stringBasekey": "XXX",
               "argsList": [{"_": "ArgStackCommand", "type": 0, "value2": Value::Null,
                             "key": 12, "value": ":res:skylab_history_robots_bought"}]})
    }

    /// `out`: currency updates, the extra messages, then the main page and the receipt.
    #[allow(clippy::too_many_arguments)]
    fn out(
        &self,
        shop: &crate::shop::Shop,
        items: &crate::items::ItemData,
        settings: &Settings,
        p: &mut Profile,
        key: &str,
        sub: &str,
        errors: Vec<Value>,
        success: Vec<Value>,
        spent: &[String],
        extra: Vec<Msg>,
        now: f64,
    ) -> Vec<Msg> {
        p.skylab_done = (errors.clone(), success.clone());
        let mut msgs = Vec::new();
        if !spent.is_empty() {
            msgs.extend(shop.money_msgs(items, p));
        }
        msgs.extend(extra);
        msgs.push(self.main_view(settings, p, now));
        msgs.push(self.receipt(p, key, sub, &errors, &success, now));
        msgs
    }

    /// `buy_robot`: a collector robot (credits or uridium; the excess waits in storage).
    #[allow(clippy::too_many_arguments)]
    fn buy_robot(
        &self,
        shop: &crate::shop::Shop,
        items: &crate::items::ItemData,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let key = f.get("construction").and_then(Value::as_str).unwrap_or("");
        let kind = f
            .get("robotType")
            .and_then(Value::as_i64)
            .unwrap_or(1)
            .to_string();
        if self.d["collectors"].get(key).is_none() || !(kind == "1" || kind == "2") {
            return Vec::new();
        }
        let (cur, price) = self.robot_price(settings, &kind);
        let loot = format!("currency_{cur}");
        let have = p.d["pilot"]
            .get(if cur == "credits" {
                "credits"
            } else {
                "uridium"
            })
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as i64;
        if have < price {
            log(&format!("   Skylab: not enough {cur} for the robot"));
            let errors = vec![json!(if cur == "credits" { 32 } else { 44 })];
            let mut msgs = self.out(
                shop,
                items,
                settings,
                p,
                key,
                "purchase",
                errors,
                Vec::new(),
                &[],
                Vec::new(),
                now,
            );
            msgs.push(self.productivity_msg(settings, p, key, now));
            return msgs;
        }
        let need = [(loot.clone(), price)];
        let _ = crate::inventory::spend(items, p, &need, "buy_SPECIAL", "skylab_robot");
        let k = kind.parse::<i64>().unwrap_or(1);
        let max = self.d["robots"]["maximum"].as_i64().unwrap_or(0) as usize;
        let len = p.d["skylab"]["robots"]
            .get(key)
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let active = if len < max {
            if let Some(a) = p.d["skylab"]["robots"].as_object_mut() {
                a.entry(key.to_string())
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .expect("robots")
                    .push(json!([
                        k,
                        now + self.d["robots"]["lifetime_sec"].as_i64().unwrap_or(0) as f64
                    ]));
            }
            len + 1
        } else {
            if let Some(b) = p.d["skylab"]["backup"].as_object_mut() {
                b.entry(key.to_string())
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .expect("backup")
                    .push(json!(k));
            }
            len
        };
        p.mark_dirty();
        let stored = p.d["skylab"]["backup"]
            .get(key)
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        log(&format!(
            "   Skylab: {key} robot ({cur}) bought, active {active}, in storage {stored}"
        ));
        let mut msgs = self.out(
            shop,
            items,
            settings,
            p,
            key,
            "purchase",
            Vec::new(),
            vec![self.robots_bought()],
            std::slice::from_ref(&loot),
            Vec::new(),
            now,
        );
        msgs.push(self.productivity_msg(settings, p, key, now));
        let _ = rng;
        msgs
    }

    /// `action`: an action of the Skylab page (`SkylabActionRequest`).
    #[allow(clippy::too_many_arguments)]
    fn action(
        &self,
        shop: &crate::shop::Shop,
        items: &crate::items::ItemData,
        modules: &crate::ship_module::ShipModules,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let key = f.get("construction").and_then(Value::as_str).unwrap_or("");
        let sub = f.get("subaction").and_then(Value::as_str).unwrap_or("");
        let events = self.advance(settings, p, now, log);
        let mut msgs = self.render(shop, items, modules, settings, p, rng, events, now);
        let before = (
            p.d["pilot"]
                .get("credits")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            p.d["pilot"]
                .get("uridium")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
        );
        let (mut errors, mut success, mut extra) = (Vec::new(), Vec::new(), Vec::new());
        match sub {
            "" => {}
            "upgrade" => {
                let (e, o) = self.start_upgrade(items, settings, p, key, now, log);
                errors = e;
                success = o;
            }
            "instantUpgrade" => {
                let (e, o) = self.instant_upgrade(items, settings, p, key, now, log);
                errors = e;
                success = o;
            }
            "instantFinishUpgrade" => {
                let (e, o) = self.instant_finish(items, settings, p, key, now, log);
                errors = e;
                success = o;
            }
            "abortUpgrade" => {
                let (e, o) = self.abort(p, key, log);
                errors = e;
                success = o;
            }
            "setActive" | "setInactive" => {
                let (e, o) = self.toggle(p, key, sub == "setActive");
                errors = e;
                success = o;
            }
            "startTransport" => {
                let (e, o, x) = self.transport(shop, items, modules, settings, p, rng, f, now, log);
                errors = e;
                success = o;
                extra = x;
            }
            _ => {
                log(&format!("   Skylab: unknown operation {sub:?}"));
            }
        }
        if !errors.is_empty() {
            log(&format!(
                "   Skylab: {sub} {key} -> error {}",
                py_codes(&errors)
            ));
        }
        let after = (
            p.d["pilot"]
                .get("credits")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            p.d["pilot"]
                .get("uridium")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
        );
        let spent = if after != before {
            vec!["currency_credits".to_string()]
        } else {
            Vec::new()
        };
        msgs.extend(self.out(
            shop, items, settings, p, key, sub, errors, success, &spent, extra, now,
        ));
        msgs
    }

    /// `panel_channel.skylab`: the panel's Skylab page.
    pub fn panel(&self, settings: &Settings, p: &mut Profile, now: f64) -> Value {
        self.ensure(p, now);
        for k in ORDER {
            self.touch(p, k);
        }
        let p = &*p;
        let count = |set: &str, key: &str| {
            let list = p.d["skylab"][set].get(key).and_then(Value::as_array);
            list.map_or(0, Vec::len)
        };
        let modules: Vec<Value> = ORDER
            .iter()
            .map(|k| {
                let end = p.d["skylab"]["modules"][*k].get("upgrade").and_then(Value::as_f64);
                let end = end.filter(|e| *e != 0.0);
                let cost = self.cost(settings, p, k).map(|(credits, uridium, source, sec)| {
                    json!({"credits": credits, "uridium": uridium, "source": source, "duration_sec": sec})
                });
                let collector = self.d["collectors"].get(*k).is_some();
                let robot = collector.then(|| {
                    json!({"enabled": count("robots", k), "in_storage": count("backup", k), "maximum": self.d["robots"]["maximum"],
                           "price": {"1": self.robot_price(settings, "1"), "2": self.robot_price(settings, "2")}})
                });
                json!({
                    "id": k, "level": self.level(p, k), "maximum": self.d["modules"][*k]["maximum"], "state": self.state(p, k),
                    "energy": self.energy(p, k), "production": self.production(p, settings, k), "cost": cost,
                    "remaining": end.map(|e| ((e - now) as i64).max(0)), "finish": self.finish_price(settings, p, k, now),
                    "toggleable": !ALWAYS_ON.contains(k), "efficiency": collector.then(|| self.efficiency(p, k)), "robot": robot,
                })
            })
            .collect();
        let storage: Vec<Value> = ORE_ORDER
            .iter()
            .map(|o| {
                json!({"id": o, "name": self.d["ores"][*o][0], "amount": self.amount(p, o), "capacity": self.capacity(settings, p, o)})
            })
            .collect();
        let t = &p.d["skylab"]["transport"];
        let transport = t.is_object().then(|| {
            let left = t["end_time"].as_f64().unwrap_or(0.0) - now;
            json!({"remaining": (left as i64).max(0), "cargo": t["cargo"]})
        });
        let fast = self.d["transport"]["fast_uridium"].as_i64().unwrap_or(0);
        json!({
            "modules": modules,
            "energy": {"used": self.consumption(p, &self.module_keys(p)), "solar": self.solar(p)},
            "storage": storage, "transport": transport,
            "instant_price": settings.price("service_price", fast, Some("skylab")),
        })
    }

    /// An ore's name (`ORES[id][0]`), `None` for an unknown one.
    pub fn ore_name(&self, ore: &str) -> Option<&str> {
        self.d["ores"].get(ore)?[0].as_str()
    }

    pub fn is_collector(&self, key: &str) -> bool {
        self.d["collectors"].get(key).is_some()
    }

    /// The modules of a quick upgrade: `key`, or for `ALL` every one, those the others need first; `None` for an unknown one.
    pub fn quick_order(&self, key: &str) -> Option<Vec<String>> {
        if key != "ALL" {
            return self.d["modules"].get(key).map(|_| vec![key.to_string()]);
        }
        let first = [
            "BASE_MODULE",
            "SOLAR_MODULE",
            "XENO_MODULE",
            "STORAGE_MODULE",
        ];
        let rest = ORDER.iter().filter(|k| !first.contains(k));
        Some(first.iter().chain(rest).map(|k| k.to_string()).collect())
    }

    /// A module's (upgrade under way, at its top level, can be upgraded at all).
    pub fn progress(&self, p: &Profile, key: &str) -> (bool, bool, bool) {
        let m = &self.d["modules"][key];
        let running = p.d["skylab"]["modules"][key]
            .get("upgrade")
            .is_some_and(lo_core::settings::truthy);
        let top = self.level(p, key) >= m["maximum"].as_i64().unwrap_or(0);
        (running, top, lo_core::settings::truthy(&m["group"]))
    }

    /// `tick`: every second, the upgrades, robots and transports that ended (harmless if the window is closed).
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &self,
        shop: &crate::shop::Shop,
        items: &crate::items::ItemData,
        modules: &crate::ship_module::ShipModules,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        if !self.event_times(p, 0.0).iter().any(|e| *e <= now) {
            return Vec::new();
        }
        let events = self.advance(settings, p, now, log);
        self.render(shop, items, modules, settings, p, rng, events, now)
    }

    /// `handle`: the three Skylab requests.
    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &self,
        name: &str,
        f: &Value,
        shop: &crate::shop::Shop,
        items: &crate::items::ItemData,
        modules: &crate::ship_module::ShipModules,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        self.ensure(p, now);
        if name == "SkylabActionRequest" {
            return Some(self.action(shop, items, modules, settings, p, rng, f, now, log));
        }
        let events = self.advance(settings, p, now, log);
        let mut msgs = self.render(shop, items, modules, settings, p, rng, events, now);
        if name == "SkylabPurchaseRobotRequest" {
            msgs.extend(self.buy_robot(shop, items, settings, p, rng, f, now, log));
            return Some(msgs);
        }
        let key = f.get("moduleName").and_then(Value::as_str).unwrap_or("");
        if let Some(v) = self.view(key, settings, p, now) {
            msgs.push(v);
        }
        Some(msgs)
    }
}

/// Python's `repr` of a JSON value (the transport log's dict).
fn py_value(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => (if *b { "True" } else { "False" }).into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => format!("'{s}'"),
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(py_value).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", py_value(&json!(k)), py_value(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Python's `repr` of a list of error codes (the log line).
fn py_codes(v: &[Value]) -> String {
    let parts: Vec<String> = v
        .iter()
        .map(|x| match x {
            Value::Number(n) => n.to_string(),
            Value::String(s) => format!("'{s}'"),
            other => other.to_string(),
        })
        .collect();
    format!("[{}]", parts.join(", "))
}

/// `produce`'s `add`: the ore fills the storage up to its capacity.
fn add_ore(st: &mut Map<String, Value>, ore: &str, n: f64, cap: i64) {
    if n <= 0.0 {
        return;
    }
    let cur = st.get(ore).and_then(Value::as_f64).unwrap_or(0.0);
    st.insert(ore.to_string(), json!((cur + n).min(cap as f64)));
}
