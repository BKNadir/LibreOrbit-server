//! A save's Clan Battle Stations (`save_editor.py`: `cbs_stations`, `cbs_modules`, `cbs_types` and the `cbs_*` operations): the character
//! editor's tab and the World Editor's Battle Stations section (`/api/world/cbs`).

use crate::item_info::py_str;
use crate::saves_api;
use lo_core::Layout;
use lo_core::settings::Settings;
pub(crate) use lo_core::settings::truthy;
use lo_data::GameData;
use lo_game::map_links::MapLinks;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};

const HULL: i64 = 0;
const DEFLECTOR: i64 = 1;
const SLOTS: i64 = 10;
/// Ids of the module instances, and of the modules in a shared record's slots (`ITEM_BASE`, `SHARED_ITEM`).
const ITEM_BASE: i64 = 157_500_000;
const SHARED_ITEM: i64 = ITEM_BASE + 1_000_000;
const NOT_MINE: &str = "This station belongs to the rival or another clan: dismantle it first.";

/// The inventory's groups: name, level and lootId -> every id, and the damaged ones.
type Kind = (String, i64, String);
type Ids = (Vec<i64>, Vec<i64>);

/// The station operations (`CBS_OPS`).
pub const OPS: [&str; 9] = [
    "cbs_add",
    "cbs_level",
    "cbs_repair",
    "cbs_fit",
    "cbs_unfit",
    "cbs_build",
    "cbs_dismantle",
    "cbs_deflector",
    "remove_cbs",
];

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn whole(v: &Value) -> i64 {
    v.as_i64().unwrap_or_else(|| num(v) as i64)
}

/// `_int`: truncated and clamped.
pub(crate) fn int(v: Option<&Value>, lo: i64, hi: i64) -> Result<i64, String> {
    let shown = v.map_or_else(|| "None".into(), py_str);
    v.and_then(lo_core::settings::py_float)
        .filter(|f| f.is_finite())
        .map(|f| (f as i64).clamp(lo, hi))
        .ok_or_else(|| format!("A number was expected: {shown}"))
}

/// `int(i)` of a module id.
fn id_of(v: &Value) -> Result<i64, String> {
    lo_core::settings::py_int(v).ok_or_else(|| format!("A number was expected: {}", py_str(v)))
}

fn object(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}

fn slots(a: &Value) -> impl Iterator<Item = (&String, &Value)> {
    object(&a["slots"]).filter(|(_, y)| y.is_object())
}

/// The world's station data (`data/cbs.json`) and the panel's station HP multiplier.
pub struct Stations {
    d: Value,
    hp: f64,
}

impl Stations {
    pub fn load(data: &GameData, settings: &Settings) -> Result<Stations, String> {
        Ok(Stations {
            d: data.raw("cbs.json").map_err(|e| e.to_string())?.clone(),
            hp: settings.get("cbs_hp").as_f64().unwrap_or(1.0),
        })
    }

    fn kind(&self, loot: &Value) -> Option<&Value> {
        self.d["modules"].get(loot.as_str()?)
    }

    fn top_level(kind: &Value) -> i64 {
        kind["hp"].as_array().map_or(0, Vec::len) as i64 - 1
    }

    /// `hp_max`: a module's highest HP; its saved values follow the panel's multiplier first (`hp_sync`).
    fn hp_max(&self, m: &mut Value) -> i64 {
        let old = m.get("cbs").map_or(1.0, num);
        if old != self.hp {
            let ratio = self.hp / old;
            for f in ["maximum", "hp", "shield"] {
                if let Some(v) = m.get_mut(f) {
                    *v = json!(((num(v) * ratio) as i64).min(i64::from(i32::MAX)));
                }
            }
            m["cbs"] = json!(self.hp);
        }
        if let Some(max) = m.get("maximum").filter(|x| truthy(x)) {
            return whole(max);
        }
        let hp = self
            .kind(&m["loot"])
            .and_then(|k| k["hp"].as_array())
            .and_then(|row| {
                row.get(whole(&m["level"]).clamp(0, row.len().max(1) as i64 - 1) as usize)
            })
            .map_or(0.0, num);
        ((hp * self.hp) as i64).min(i64::from(i32::MAX))
    }

    /// `_cbs_full`: full HP and shield for the module's level.
    fn full(&self, m: &mut Value) {
        if let Some(o) = m.as_object_mut() {
            o.shift_remove("maximum");
            o.shift_remove("cbs");
        }
        let hp = self.hp_max(m);
        m["hp"] = json!(hp);
        let shield = (hp as f64 * num(&self.d["shield_ratio"])) as i64;
        m["shield"] = json!(shield.min(i64::from(i32::MAX)));
    }

    /// `cbs_modules`: the inventory's modules (the fitted ones left out) by kind and level.
    pub fn modules(&self, p: &Profile) -> Value {
        let fitted = fitted(p);
        let mut groups: BTreeMap<Kind, Ids> = BTreeMap::new();
        for (iid, x) in object(&p.d["cbs"]["modules"]) {
            let Some(loot) = x["loot"].as_str().filter(|l| !l.is_empty()) else {
                continue;
            };
            if fitted.contains(iid) {
                continue;
            }
            let kind = self.kind(&x["loot"]);
            let name = kind.and_then(|k| k["name"].as_str()).unwrap_or(loot);
            let id: i64 = iid.parse().unwrap_or(0);
            let g = groups
                .entry((name.to_string(), whole(&x["level"]), loot.to_string()))
                .or_default();
            g.0.push(id);
            if kind.is_some() && whole(&x["hp"]) < self.hp_max(&mut x.clone()) {
                g.1.push(id);
            }
        }
        let rows = groups
            .into_iter()
            .map(|((name, level, loot), (mut ids, mut damaged))| {
                ids.sort_unstable();
                damaged.sort_unstable();
                let kind = &self.d["modules"][&loot];
                json!({"loot": loot, "name": name, "level": level, "ids": ids, "damaged": damaged,
                   "center": truthy(&kind["center"]), "type": kind["type"]})
            });
        Value::Array(rows.collect())
    }

    /// `cbs_types`: the module kinds for the add and fit windows.
    pub fn types(&self) -> Value {
        let rows = object(&self.d["modules"]).map(|(l, x)| {
            let kind = if whole(&x["type"]) == 2 {
                "hull"
            } else if truthy(&x["center"]) {
                "deflector"
            } else {
                "satellite"
            };
            json!({"loot": l, "name": x["name"], "category": x["category"], "kind": kind, "max_count": x["max_count"],
                   "levels": Self::top_level(x) + 1})
        });
        Value::Array(rows.collect())
    }

    /// `cbs_stations`: every asteroid of the data with its state, owner, deflector and slots.
    pub fn stations(&self, p: &Profile, links: &MapLinks, now: f64) -> Value {
        let d = &p.d["cbs"];
        let mut infos: Vec<&Value> = self.d["asteroids"]
            .as_array()
            .into_iter()
            .flatten()
            .collect();
        infos.sort_by_key(|a| whole(&a["uid"]));
        let left = |v: &Value| ((num(v) - now) as i64).max(0);
        let rows = infos.into_iter().map(|info| {
            let a = &d["asteroids"][whole(&info["uid"]).to_string()];
            let row = |s: i64| {
                let y = &a["slots"][s.to_string()];
                let module = y.is_object().then(|| slot_module(d, y)).flatten();
                let Some((m, kind)) = module.and_then(|m| Some((m, self.kind(&m["loot"])?))) else {
                    return json!({"slot": s});
                };
                let owner = y["owner_name"].as_str().unwrap_or("");
                json!({"slot": s, "id": whole(&y["iid"]), "loot": m["loot"], "name": kind["name"], "level": whole(&m["level"]),
                       "hp": whole(&m["hp"]), "max_hp": self.hp_max(&mut m.clone()), "owner": owner,
                       "installing": left(&y["install_end"])})
            };
            let rival = a["owner"] == "rival";
            let state = a["state"].as_str().unwrap_or("vacant");
            let progress = if rival {
                json!(0)
            } else {
                json!((num(&a["rival_progress"]) * 1000.0).round_ties_even() / 1000.0)
            };
            json!({
                "uid": info["uid"], "name": info["name"], "map": links.name(whole(&info["map"])), "state": state,
                "owner": if rival { "rival" } else if mine(p, a) { "mine" } else { "other" },
                "rival": if rival || truthy(&a["rival"]) { a["rival"].clone() } else { json!("") },
                "rival_progress": progress, "clan": a["clan"],
                "build_left": if state == "building" { left(&a["build_end"]) } else { 0 },
                "deflector": truthy(&a["deflector"]["on"]), "deflector_sec": whole(&a["deflector"]["sec"]),
                "deflector_max": whole(&self.d["deflector_max_sec"]), "founded": a["founded"],
                "slots": (0..SLOTS).map(row).collect::<Vec<_>>(),
            })
        });
        Value::Array(rows.collect())
    }

    /// One station operation on the profile -> its note for the page, if any.
    pub fn apply(
        &self,
        p: &mut Profile,
        op: &str,
        o: &Value,
        now: f64,
    ) -> Result<Option<Value>, String> {
        p.mark_dirty();
        if op == "remove_cbs" {
            return remove(p, o).map(Some);
        }
        prepare(p);
        match op {
            "cbs_add" => return self.add(p, o).map(Some),
            "cbs_level" => {
                let ids = ids(o)?;
                self.each_module(
                    p,
                    |id| ids.contains(&id),
                    |m| {
                        if let Some(kind) = self.kind(&m["loot"]) {
                            let level = o.get("level").unwrap_or(&json!(0)).clone();
                            m["level"] = json!(int(Some(&level), 0, Self::top_level(kind))?);
                            self.full(m);
                        }
                        Ok(())
                    },
                )?;
            }
            "cbs_repair" => {
                let all = o.get("all").is_some_and(truthy);
                let ids = if all { HashSet::new() } else { ids(o)? };
                self.each_module(
                    p,
                    |id| all || ids.contains(&id),
                    |m| {
                        if truthy(&m["loot"]) {
                            self.full(m);
                        }
                        Ok(())
                    },
                )?;
            }
            "cbs_fit" => self.fit(p, o, now)?,
            "cbs_unfit" => self.unfit(p, o, now)?,
            "cbs_build" => self.build(p, o, now)?,
            "cbs_dismantle" => self.dismantle(p, o, now)?,
            "cbs_deflector" => {
                let uid = self.asteroid(p, o, true, now)?;
                let a = &mut p.d["cbs"]["asteroids"][&uid];
                if a["state"] != "built" {
                    return Err("The station is not built.".into());
                }
                a["deflector"] = json!({"on": o.get("on").is_some_and(truthy), "sec": num(&self.d["deflector_max_sec"]),
                                        "closed_until": 0.0, "last": now});
                bump(a);
            }
            _ => return Err(format!("Unknown operation: {op}")),
        }
        Ok(None)
    }

    /// The modules picked by id, in the inventory or in a shared record's slots; every station is then sent again.
    fn each_module(
        &self,
        p: &mut Profile,
        pick: impl Fn(i64) -> bool,
        change: impl Fn(&mut Value) -> Result<(), String>,
    ) -> Result<(), String> {
        let d = &mut p.d["cbs"];
        for (id, m) in d["modules"].as_object_mut().into_iter().flatten() {
            if m.is_object() && pick(id.parse().unwrap_or(-1)) {
                change(m)?;
            }
        }
        for (_, a) in d["asteroids"].as_object_mut().into_iter().flatten() {
            for (_, y) in a
                .get_mut("slots")
                .and_then(Value::as_object_mut)
                .into_iter()
                .flatten()
            {
                if y["module"].is_object() && pick(whole(&y["iid"])) {
                    change(&mut y["module"])?;
                }
            }
            bump(a);
        }
        Ok(())
    }

    /// `_cbs_asteroid`: the asteroid's record in the save, made when missing -> its key.
    fn asteroid(&self, p: &mut Profile, o: &Value, own: bool, now: f64) -> Result<String, String> {
        let uid = int(o.get("asteroid"), 1, 1_000_000)?;
        let known = self.d["asteroids"].as_array().into_iter().flatten();
        if !known.into_iter().any(|a| whole(&a["uid"]) == uid) {
            return Err(format!("Unknown asteroid: {uid}"));
        }
        let uid = uid.to_string();
        let store = p.d["cbs"]["asteroids"]
            .as_object_mut()
            .ok_or("The profile is corrupt.")?;
        let a = store.entry(uid.clone()).or_insert_with(|| json!({}));
        let a = a.as_object_mut().ok_or("The profile is corrupt.")?;
        a.entry("state").or_insert(json!("vacant"));
        a.entry("slots").or_insert(json!({}));
        a.entry("deflector").or_insert(deflector_off(now));
        let a = &p.d["cbs"]["asteroids"][&uid];
        if own && a["state"] != "vacant" && !mine(p, a) {
            return Err(NOT_MINE.into());
        }
        Ok(uid)
    }

    /// `op_cbs_add`: new modules in the inventory.
    fn add(&self, p: &mut Profile, o: &Value) -> Result<Value, String> {
        let loot = o.get("lootId").and_then(Value::as_str).unwrap_or("");
        let kind = self.d["modules"]
            .get(loot)
            .ok_or_else(|| format!("Unknown item: {loot}"))?;
        let level = int(
            Some(o.get("level").unwrap_or(&json!(0))),
            0,
            Self::top_level(kind),
        )?;
        let count = int(Some(o.get("count").unwrap_or(&json!(1))), 1, 1000)?;
        for _ in 0..count {
            let mut m = json!({"loot": loot, "level": level});
            self.full(&mut m);
            let d = &mut p.d["cbs"];
            let order = whole(&d["order"]) + 1;
            d["order"] = json!(order);
            d["modules"][(ITEM_BASE + order).to_string()] = m;
        }
        Ok(json!({"kind": "give", "count": count}))
    }

    /// `op_cbs_fit`: a module of the inventory into a station slot, installed at once; the one that was there goes back.
    fn fit(&self, p: &mut Profile, o: &Value, now: f64) -> Result<(), String> {
        let uid = self.asteroid(p, o, true, now)?;
        if p.d["cbs"]["asteroids"][&uid]["owner"] == "rival" {
            return Err(NOT_MINE.into());
        }
        let slot = int(o.get("slot"), 0, SLOTS - 1)?;
        let id = id_of(o.get("id").unwrap_or(&Value::Null))?;
        let key = id.to_string();
        let d = &p.d["cbs"];
        let module = d["modules"].get(&key).filter(|_| !fitted(p).contains(&key));
        let module = module.ok_or("This module is not in the inventory.")?;
        let kind = self
            .kind(&module["loot"])
            .ok_or_else(|| format!("Unknown item: {}", py_str(&module["loot"])))?;
        let class = whole(&kind["type"]);
        if (slot == HULL) != (class == 2) || (slot == DEFLECTOR) != (class == 3) {
            return Err("This module can't go in this slot: slot 1 takes the Hull, slot 2 the Deflector, the others the satellites.".into());
        }
        let place = slot.to_string();
        let same = slots(&d["asteroids"][&uid])
            .filter(|(s, y)| {
                **s != place && slot_module(d, y).is_some_and(|m| m["loot"] == module["loot"])
            })
            .count() as i64;
        let max = whole(&kind["max_count"]);
        if same >= max {
            return Err(format!(
                "The station already has as many modules of this kind as it can take ({max})."
            ));
        }
        take_out(p, &uid, &place);
        let mut y = json!({"iid": id, "install_end": 0, "install_sec": 0});
        let (me, name, clan) = (
            me(p),
            p.d["pilot"]["userName"].clone(),
            whole(&p.d["pilot"]["clanId"]),
        );
        let d = &mut p.d["cbs"];
        if truthy(&d["shared"]) {
            // the shared record: the module itself in the slot, with its owner
            let seq = whole(&d["shared_seq"]) + 1;
            d["shared_seq"] = json!(seq);
            y["iid"] = json!(SHARED_ITEM + seq);
            y["module"] = d["modules"]
                .as_object_mut()
                .and_then(|m| m.shift_remove(&key))
                .unwrap_or(Value::Null);
            y["owner"] = json!(me);
            y["owner_name"] = json!(name.as_str().unwrap_or(""));
            if clan != 0 {
                d["asteroids"][&uid]["clan"] = json!(clan);
            }
        }
        let a = &mut d["asteroids"][&uid];
        a["slots"][&place] = y;
        if a["state"] == "vacant" {
            forget(a, &["race"]);
        }
        bump(a);
        Ok(())
    }

    /// `op_cbs_unfit`: a module out of its slot; a built station keeps its Hull.
    fn unfit(&self, p: &mut Profile, o: &Value, now: f64) -> Result<(), String> {
        let uid = self.asteroid(p, o, true, now)?;
        let slot = int(o.get("slot"), 0, SLOTS - 1)?;
        if slot == HULL && p.d["cbs"]["asteroids"][&uid]["state"] == "built" {
            return Err(
                "A built station keeps its Hull: dismantle the station to take it out.".into(),
            );
        }
        take_out(p, &uid, &slot.to_string());
        let a = &mut p.d["cbs"]["asteroids"][&uid];
        if object(&a["slots"]).next().is_none() && a["state"] == "vacant" {
            forget(a, &["clan"]);
        }
        bump(a);
        Ok(())
    }

    /// `op_cbs_build`: the station built at once, its modules installed and its deflector on.
    fn build(&self, p: &mut Profile, o: &Value, now: f64) -> Result<(), String> {
        let uid = self.asteroid(p, o, true, now)?;
        let clan = whole(&p.d["pilot"]["clanId"]);
        let d = &mut p.d["cbs"];
        let hull = &d["asteroids"][&uid]["slots"][HULL.to_string()];
        let has_hull =
            hull.is_object() && slot_module(d, hull).is_some_and(|m| m["loot"] == "module_hulm-1");
        if !has_hull {
            return Err("The station needs a Hull module in slot 1 to be built.".into());
        }
        let shared = truthy(&d["shared"]);
        let a = &mut d["asteroids"][&uid];
        let was_built = a["state"] == "built";
        for (_, y) in a["slots"].as_object_mut().into_iter().flatten() {
            y["install_end"] = json!(0);
            y["install_sec"] = json!(0);
        }
        forget(
            a,
            &[
                "rival",
                "rival_progress",
                "rival_speed",
                "rival_company",
                "rival_last",
                "race",
                "build_end",
                "build_sec",
            ],
        );
        a["state"] = json!("built");
        a["owner"] = json!("player");
        if !was_built {
            a["founded"] = json!(now);
        } else if a.get("founded").is_none() {
            a["founded"] = Value::Null;
        }
        a["deflector"] = json!({"on": true, "sec": num(&self.d["on_build_deflector_min"]) * 60.0, "closed_until": 0.0, "last": now});
        if shared && clan != 0 {
            a["clan"] = json!(clan);
        }
        bump(a);
        if !was_built {
            d["stats"]["all"] = json!(whole(&d["stats"]["all"]) + 1);
        }
        Ok(())
    }

    /// `op_cbs_dismantle`: the asteroid emptied, the save's modules back in the inventory.
    fn dismantle(&self, p: &mut Profile, o: &Value, now: f64) -> Result<(), String> {
        let uid = self.asteroid(p, o, false, now)?;
        let a = &p.d["cbs"]["asteroids"][&uid];
        if a["owner"] != "rival" {
            let places: Vec<String> = slots(a).map(|(s, _)| s.clone()).collect();
            for s in places {
                take_out(p, &uid, &s);
            }
        }
        let a = &mut p.d["cbs"]["asteroids"][&uid];
        let round = a.get("rival_round").cloned().unwrap_or(json!(0));
        *a = json!({"state": "vacant", "slots": {}, "rival_round": round, "deflector": deflector_off(now),
                    "version": whole(&a["version"]) + 1});
        Ok(())
    }
}

fn deflector_off(now: f64) -> Value {
    json!({"on": false, "sec": 0.0, "closed_until": 0.0, "last": now})
}

fn bump(a: &mut Value) {
    a["version"] = json!(whole(&a["version"]) + 1);
}

fn forget(a: &mut Value, fields: &[&str]) {
    if let Some(o) = a.as_object_mut() {
        for f in fields {
            o.shift_remove(*f);
        }
    }
}

/// `_me`: the pilot's name as a shared record writes it.
fn me(p: &Profile) -> String {
    p.d["pilot"]["userName"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_lowercase()
}

/// `_cbs`: the profile's station section with all its fields.
fn prepare(p: &mut Profile) {
    if !p.d["cbs"].is_object() {
        p.d["cbs"] = json!({});
    }
    let Some(d) = p.d["cbs"].as_object_mut() else {
        return;
    };
    for (k, v) in [
        ("modules", json!({})),
        ("asteroids", json!({})),
        ("daily", json!([])),
        ("stats", json!({})),
        ("order", json!(0)),
    ] {
        d.entry(k).or_insert(v);
    }
}

/// `_cbs_fitted`: the ids of the modules fitted on the save's stations.
fn fitted(p: &Profile) -> HashSet<String> {
    ["asteroids", "unknown_asteroids"]
        .into_iter()
        .flat_map(|k| object(&p.d["cbs"][k]))
        .flat_map(|(_, a)| slots(a))
        .map(|(_, y)| py_str(&y["iid"]))
        .collect()
}

/// `_cbs_slot_module`: the shared record's own copy, a rival's row, or the inventory's instance.
fn slot_module<'a>(d: &'a Value, y: &'a Value) -> Option<&'a Value> {
    if y["module"].is_object() {
        Some(&y["module"])
    } else if y.get("loot").is_some() {
        Some(y)
    } else {
        d["modules"].get(py_str(&y["iid"]))
    }
}

/// `_cbs_mine`: not the virtual rival's, nor another clan's in a shared record.
fn mine(p: &Profile, a: &Value) -> bool {
    if a["owner"] == "rival" {
        return false;
    }
    if !truthy(&p.d["cbs"]["shared"]) {
        return true;
    }
    let me = me(p);
    a["clan"].is_null()
        || a["clan"].as_i64() == Some(whole(&p.d["pilot"]["clanId"]))
        || object(&a["slots"]).all(|(_, y)| y["owner"].is_null() || y["owner"] == me.as_str())
}

/// A slot emptied, its module back in the inventory (`_cbs_back`; another pilot's in a shared record: with their pending modules).
fn take_out(p: &mut Profile, uid: &str, slot: &str) {
    let me = me(p);
    let d = &mut p.d["cbs"];
    let y = d["asteroids"][uid]["slots"]
        .as_object_mut()
        .and_then(|m| m.shift_remove(slot));
    let Some(mut y) = y.filter(|y| y["module"].is_object() && !truthy(&y["placeholder"])) else {
        return; // single player: the instance never left the inventory
    };
    let id = py_str(&y["iid"]);
    let owner = y["owner"]
        .as_str()
        .filter(|o| !o.is_empty())
        .unwrap_or(&me)
        .to_string();
    let module = y["module"].take();
    if owner == me {
        d["modules"][id] = module;
    } else {
        d["pending"][owner][id] = module;
    }
}

fn ids(o: &Value) -> Result<HashSet<i64>, String> {
    o["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .map(id_of)
        .collect()
}

/// `op_remove_cbs`: modules deleted from the inventory; a fitted one stays.
fn remove(p: &mut Profile, o: &Value) -> Result<Value, String> {
    let (fitted, ids) = (fitted(p), ids(o)?);
    let mut gone = 0;
    let mods = p.d.pointer_mut("/cbs/modules");
    if let Some(mods) = mods.and_then(Value::as_object_mut) {
        for id in ids
            .iter()
            .map(i64::to_string)
            .filter(|i| !fitted.contains(i))
        {
            gone += i64::from(mods.shift_remove(&id).is_some());
        }
    }
    Ok(json!({"kind": "remove", "count": gone}))
}

struct Save {
    stations: Stations,
    links: MapLinks,
    path: std::path::PathBuf,
    p: Profile,
    held: bool,
}

fn open(layout: &Layout, slot: &str) -> Result<Save, String> {
    if !saves_api::slots(layout).iter().any(|s| s == slot) {
        return Err("Save not found.".into());
    }
    let vals = crate::settings_api::game_values(layout);
    let settings = Settings::fixed(lo_core::settings::Values::clean(&vals));
    let world = saves_api::world_of(layout, slot);
    let file = (world != "standard")
        .then(|| layout.save.join("worlds").join(format!("{world}.json")))
        .filter(|p| p.is_file());
    let data = GameData::new(layout.data.clone(), file);
    let seed = data.raw("defaults/login.json").unwrap_or(Value::Null);
    let path = layout.slot_dir(slot).join("profile.json");
    let p = Profile::load(&path, &seed, &settings).map_err(|e| e.to_string())?;
    Ok(Save {
        stations: Stations::load(&data, &settings)?,
        links: MapLinks::load(&data)?,
        held: saves_api::held(layout, slot),
        path,
        p,
    })
}

impl Save {
    /// `cbs_view`.
    fn view(&self, slot: &str) -> Map<String, Value> {
        let (s, p) = (&self.stations, &self.p);
        let text = |k: &str| p.d["pilot"][k].as_str().unwrap_or("").to_string();
        let v = json!({
            "stations": s.stations(p, &self.links, lo_core::pytime::now()), "modules": s.modules(p), "types": s.types(),
            "pilot": text("userName"), "clan": text("clanTag"), "in_use": self.held, "slot": slot, "ok": true,
        });
        v.as_object().cloned().unwrap_or_default()
    }
}

/// `GET /api/world/cbs`: a save's stations (the active save by default) and the saves to choose from.
pub fn page(layout: &Layout, slot: &str) -> Result<Value, String> {
    let slot = if slot.is_empty() {
        saves_api::active(layout).ok_or("No saves yet: create a new save on the Saves page.")?
    } else {
        slot.to_string()
    };
    let mut v = open(layout, &slot)?.view(&slot);
    let saves: Vec<Value> = saves_api::list(layout)
        .iter()
        .map(|k| {
            let name = if truthy(&k["name"]) {
                &k["name"]
            } else {
                &k["id"]
            };
            json!({"id": k["id"], "name": name, "pilot": k["pilot"].as_str().unwrap_or("")})
        })
        .collect();
    v.insert("saves".into(), Value::Array(saves));
    Ok(Value::Object(v))
}

/// `POST /api/world/cbs`: station operations straight on the save, after a `before` backup; nothing is written if one is refused.
pub fn change(layout: &Layout, body: &Value) -> Result<Value, String> {
    let slot = match body["slot"].as_str().filter(|s| !s.is_empty()) {
        Some(s) => s.to_string(),
        None => saves_api::active(layout).unwrap_or_default(),
    };
    let mut save = open(layout, &slot)?;
    let ops = body["ops"]
        .as_array()
        .filter(|o| !o.is_empty())
        .ok_or("No changes.")?;
    saves_api::guard(layout, &slot, "edit it")?;
    saves_api::backup_before_stations(layout, &slot)?;
    let mut notes = Vec::new();
    for o in ops {
        let op = o["operation"].as_str().unwrap_or("None");
        if !OPS.contains(&op) {
            return Err(format!("Unknown operation: {op}"));
        }
        notes.extend(
            save.stations
                .apply(&mut save.p, op, o, lo_core::pytime::now())?,
        );
    }
    let tmp = save.path.with_extension("json.tmp");
    std::fs::write(&tmp, lo_core::pyjson::dumps_with(&save.p.d, false, Some(1)))
        .map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &save.path).map_err(|e| e.to_string())?;
    let mut v = save.view(&slot);
    v.insert("notes".into(), Value::Array(notes));
    Ok(Value::Object(v))
}
