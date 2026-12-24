//! `panel.py`'s `/api/editor`: the character editor's view (`save_editor.appearance`), built from the ported bricks
//! (profile, shop capacities, P.E.T., stats, pilot points, rng pools).

use crate::{saves_api, settings_api};
use lo_core::Layout;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::editor::{rng_kind, rng_pool, rng_record, stats};
use lo_game::items::ItemData;
use lo_game::map_links::MapLinks;
use lo_game::pet;
use lo_game::ranks::Ranks;
use lo_game::ship_module::ShipModules;
use lo_game::shop::Shop;
use lo_game::skill_tree::SkillTree;
use lo_game::stats::{capacity, ship_row, stats as ship_stats};
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::sync::Arc;

const SLOTS: [&str; 10] = [
    "laser",
    "rocket",
    "generators",
    "extra",
    "upgrades",
    "QuantumFluidCore",
    "cannon",
    "cannonShield",
    "drive",
    "lens",
];
const PET_SLOTS: [&str; 6] = [
    "lasers",
    "generators",
    "gears",
    "protocols",
    "visual",
    "heat",
];

fn num(v: Option<&Value>) -> f64 {
    v.and_then(|x| x.as_f64()).unwrap_or(0.0)
}
fn int(v: Option<&Value>) -> i64 {
    v.and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
        .unwrap_or(0)
}

fn heat_slot_ok(loot: &str) -> bool {
    matches!(
        lo_game::shop::pet_slot_for(loot),
        Some("lasers") | Some("generators")
    )
}

/// `shop.drone_ok`: lasers, shield generators and the drone extras (slot CPUs and the trade drone left out).
fn drone_ok(data: &GameData, items: &ItemData, loot: &str) -> bool {
    if loot.starts_with("equipment_weapon_laser_")
        || loot.starts_with("equipment_generator_shield_")
    {
        return true;
    }
    if !loot.starts_with("equipment_extra_") {
        return false;
    }
    let client = data.raw("client_items.json").unwrap_or(Value::Null);
    let e = &client["items"][loot];
    e.get("equippable")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("DRONE")))
        && e.get("type").and_then(Value::as_str) != Some("MERCHANT_DRONE")
        && lo_game::extras::slot_bonus_of(items, &[loot.to_string()]) == 0.0
}

/// `_item`: id, lootId, P.E.T. level (gear/protocol), upgrade level and random attributes.
fn item(data: &GameData, items: &ItemData, p: &Profile, iid: i64) -> Option<Value> {
    let loot = p.d["items"].get(iid.to_string())?.as_str()?;
    let mut out = Map::new();
    out.insert("id".into(), json!(iid));
    out.insert("lootId".into(), json!(loot));
    if items.e["pet"]["gears"].get(loot).is_some()
        || items.e["pet"]["protocols"].get(loot).is_some()
    {
        let lv =
            p.d.get("item_level")
                .and_then(|m| m.get(iid.to_string()))
                .map_or(1, |v| int(Some(v)));
        out.insert("level".into(), json!(lv));
    }
    let up =
        p.d.get("upgrade_level")
            .and_then(|m| m.get(iid.to_string()))
            .map_or(0, |v| int(Some(v)));
    if up != 0 {
        out.insert("upgrade".into(), json!(up));
    }
    if let Some(r) = rng_record(data, p, iid, loot) {
        out.insert("rng".into(), r);
    }
    Some(Value::Object(out))
}

fn maximum(items: &ItemData, loot: &str) -> usize {
    lo_game::upgrades::max_level(items, loot)
}

fn count_by(
    v: &Value,
    f: impl Fn(&Value) -> Option<String>,
) -> std::collections::BTreeMap<String, i64> {
    let mut out = std::collections::BTreeMap::new();
    for x in v.as_object().into_iter().flatten().map(|(_, v)| v) {
        if let Some(l) = f(x) {
            *out.entry(l).or_insert(0) += 1;
        }
    }
    out
}

fn say(v: &Value) -> std::collections::BTreeMap<String, i64> {
    let mut out = std::collections::BTreeMap::new();
    for x in v.as_object().into_iter().flatten().map(|(_, v)| v) {
        if let Some(l) = x.as_str() {
            *out.entry(l.to_string()).or_insert(0) += 1;
        }
    }
    out
}

fn layout_set(d: &Value) -> std::collections::HashSet<(String, String, String, String, i64)> {
    let mut out = std::collections::HashSet::new();
    for (sid, s) in d["ships"].as_object().into_iter().flatten() {
        for key in ["configs", "drone_config", "pet_config"] {
            for (cid, cfg) in s.get(key).and_then(Value::as_object).into_iter().flatten() {
                for (slot, ids) in cfg.as_object().into_iter().flatten() {
                    for i in ids
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_i64)
                    {
                        out.insert((sid.clone(), cid.clone(), key.to_string(), slot.clone(), i));
                    }
                }
            }
        }
        for (cid, cfg) in s
            .get("drone_design")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            for (did, per) in cfg.as_object().into_iter().flatten() {
                for i in per
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(_, v)| v)
                    .filter_map(Value::as_i64)
                {
                    out.insert((sid.clone(), cid.clone(), "design".into(), did.clone(), i));
                }
            }
        }
    }
    out
}

/// A part the load filled with zeros.
fn blank(v: &Value) -> bool {
    !lo_core::settings::truthy(v) || v.as_object().is_some_and(|m| m.values().all(blank))
}

/// `_other`: changes without a value to show (favourite mark, chosen config, a move within the map, the maintenance tab's resets).
fn other_changes(a: &Value, b: &Value) -> Vec<&'static str> {
    use lo_core::settings::truthy;
    let ships = |f: fn(&Value, &Value) -> bool| {
        b["ships"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(sid, y)| Some((a["ships"].get(sid)?, y)))
            .any(|(x, y)| f(x, y))
    };
    // by its old entries: the operations of the draft write new ones (a granted item, uridium)
    let emptied = |k: &str| {
        let new = b[k].as_array().map_or(&[][..], Vec::as_slice);
        a[k].as_array().is_some_and(|old| {
            matches!((old.first(), old.last()), (Some(x), Some(y)) if !new.contains(x) && !new.contains(y))
        })
    };
    let quests = |d: &Value| -> std::collections::HashSet<String> {
        let active = d["quests"]["active"].as_object();
        active.into_iter().flat_map(|m| m.keys().cloned()).collect()
    };
    let hints = ["tips_shown", "hints_closed", "event_notification"];
    [
        (
            "favorite",
            ships(|x, y| truthy(&x["favorite"]) != truthy(&y["favorite"])),
        ),
        (
            "config",
            ships(|x, y| x["active_config"] != y["active_config"]),
        ),
        (
            "position",
            a["position"]["mapId"] == b["position"]["mapId"] && a["position"] != b["position"],
        ),
        ("key_bindings", a["key_bindings"] != b["key_bindings"]),
        (
            "hints",
            hints.iter().any(|k| truthy(&a[*k]) && !truthy(&b[*k])),
        ),
        ("ui", a["ui"] != b["ui"]),
        ("game_settings", a["settings"] != b["settings"]),
        ("active_quests", !quests(a).is_subset(&quests(b))),
        ("history", emptied("logbook") || emptied("account_history")),
    ]
    .into_iter()
    .filter_map(|(k, changed)| changed.then_some(k))
    .collect()
}

/// `diff`: what changed from the original save to the draft.
pub fn editor_diff(data: &GameData, links: &MapLinks, a: &Value, b: &Value) -> Value {
    let pa = &a["pilot"];
    let pb = &b["pilot"];
    let mut fields = Vec::new();
    for (k, f) in [
        ("name", "userName"),
        ("company", "factionId"),
        ("level", "level"),
        ("ep", "ep"),
        ("credits", "credits"),
        ("uridium", "uridium"),
        ("honor", "honourPoints"),
        ("premium", "premium"),
    ] {
        if pa.get(f) != pb.get(f) {
            fields.push(json!([
                k,
                pa.get(f).cloned().unwrap_or(Value::Null),
                pb.get(f).cloned().unwrap_or(Value::Null)
            ]));
        }
    }
    if a.get("active_ship") != b.get("active_ship") {
        let la = a
            .get("active_ship")
            .and_then(Value::as_str)
            .and_then(|s| a["ships"].get(s))
            .and_then(|s| s.get("lootId"))
            .cloned()
            .unwrap_or(Value::Null);
        let lb = b
            .get("active_ship")
            .and_then(Value::as_str)
            .and_then(|s| b["ships"].get(s))
            .and_then(|s| s.get("lootId"))
            .cloned()
            .unwrap_or(Value::Null);
        fields.push(json!(["active_ship", la, lb]));
    }
    if a["position"].get("mapId") != b["position"].get("mapId") {
        fields.push(json!([
            "map",
            links.name(int(a["position"].get("mapId"))),
            links.name(int(b["position"].get("mapId")))
        ]));
    }
    if int(a["ship"].get("hitPoints")) != int(b["ship"].get("hitPoints")) {
        fields.push(json!([
            "hp",
            int(a["ship"].get("hitPoints")),
            int(b["ship"].get("hitPoints"))
        ]));
    }
    let items_a = say(a.get("items").unwrap_or(&Value::Null));
    let items_b = say(b.get("items").unwrap_or(&Value::Null));
    let ga = count_by(&a["ships"], |s| {
        s.get("lootId").and_then(Value::as_str).map(str::to_string)
    });
    let gb = count_by(&b["ships"], |s| {
        s.get("lootId").and_then(Value::as_str).map(str::to_string)
    });
    let da = count_by(a.get("drones").unwrap_or(&Value::Null), |x| {
        x.get("lootId").and_then(Value::as_str).map(str::to_string)
    });
    let db = count_by(b.get("drones").unwrap_or(&Value::Null), |x| {
        x.get("lootId").and_then(Value::as_str).map(str::to_string)
    });
    let mut added = Map::new();
    let mut leaving = Map::new();
    for (x, y) in [(&items_a, &items_b), (&ga, &gb), (&da, &db)] {
        let mut keys: std::collections::BTreeSet<&String> = x.keys().collect();
        keys.extend(y.keys());
        for l in keys {
            let n = y.get(l).copied().unwrap_or(0) - x.get(l).copied().unwrap_or(0);
            if n > 0 {
                let cur = added.get(l).and_then(Value::as_i64).unwrap_or(0);
                added.insert(l.clone(), json!(cur + n));
            } else if n < 0 {
                let cur = leaving.get(l).and_then(Value::as_i64).unwrap_or(0);
                leaving.insert(l.clone(), json!(cur - n));
            }
        }
    }
    let mut counts = Vec::new();
    for key in ["ammunition", "other_items"] {
        let ca = a
            .get(key)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let cb = b
            .get(key)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut keys: std::collections::BTreeSet<String> = ca.keys().cloned().collect();
        keys.extend(cb.keys().cloned());
        for l in keys {
            let x = ca.get(&l).cloned().unwrap_or(json!(0));
            let y = cb.get(&l).cloned().unwrap_or(json!(0));
            if (x.is_number() && y.is_number()) && int(Some(&x)) != int(Some(&y)) {
                counts.push(json!([l, int(Some(&x)), int(Some(&y))]));
            }
        }
    }
    let ores: Map<String, Value> = data
        .load("items.json")
        .ok()
        .and_then(|v| {
            v.get("ores")
                .and_then(|o| o.get("kinds"))
                .and_then(Value::as_object)
                .cloned()
        })
        .unwrap_or_default();
    let map_ores = |d: &Value| -> std::collections::BTreeMap<i64, i64> {
        let mut m = std::collections::BTreeMap::new();
        for o in d
            .get("ores")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            m.insert(
                int(o.get("oreType").and_then(|t| t.get("typeValue"))),
                int(o.get("count")),
            );
        }
        m
    };
    let ma = map_ores(a);
    let mb = map_ores(b);
    let mut keys: std::collections::BTreeSet<i64> = ma.keys().copied().collect();
    keys.extend(mb.keys().copied());
    for t in keys {
        if ma.get(&t) != mb.get(&t) {
            let loot = ores
                .get(&t.to_string())
                .cloned()
                .unwrap_or_else(|| json!(t.to_string()));
            counts.push(json!([
                loot,
                ma.get(&t).copied().unwrap_or(0),
                mb.get(&t).copied().unwrap_or(0)
            ]));
        }
    }
    let ba = a
        .get("boosters")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let bb = b
        .get("boosters")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut bkeys: std::collections::BTreeSet<String> = ba.keys().cloned().collect();
    bkeys.extend(bb.keys().cloned());
    let boost: Vec<Value> = bkeys
        .into_iter()
        .filter(|l| ba.get(l) != bb.get(l))
        .map(|l| json!(l))
        .collect();
    let mut level = Vec::new();
    {
        let da: std::collections::HashMap<i64, &Value> = a
            .get("drones")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|x| (int(x.get("uid")), x))
            .collect();
        for x in b
            .get("drones")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(y) = da.get(&int(x.get("uid"))) {
                if (int(y.get("level")), int(y.get("upgrade")))
                    != (int(x.get("level")), int(x.get("upgrade")))
                {
                    level.push(x.get("lootId").cloned().unwrap_or(Value::Null));
                }
            }
        }
    }
    // Assembly level; level of a P.E.T. gear or protocol
    for key in ["upgrade_level", "item_level"] {
        let keys: std::collections::BTreeSet<&String> = [&a[key], &b[key]]
            .into_iter()
            .filter_map(Value::as_object)
            .flat_map(Map::keys)
            .collect();
        for i in keys {
            if int(a[key].get(i)) != int(b[key].get(i))
                && let Some(l) = b["items"].get(i)
            {
                level.push(l.clone());
            }
        }
    }
    // random attributes (edit window)
    for key in ["unstable", "particle", "qfc"] {
        for (i, v) in b[key].as_object().into_iter().flatten() {
            if a[key].get(i) != Some(v)
                && a["items"].get(i).is_some()
                && let Some(l) = b["items"].get(i)
            {
                level.push(l.clone());
            }
        }
    }
    let ea = a
        .get("extra_uses")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (l, v) in b
        .get("extra_uses")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if ea.get(l) != Some(v) {
            counts.push(json!([l, int(ea.get(l)), int(Some(v))]));
        }
    }
    let pet_of = |d: &Value| -> Vec<Value> {
        ["name", "level", "ep", "fuel", "destroyed", "slot"]
            .iter()
            .map(|k| {
                d.get("pet")
                    .and_then(|p| p.get(k))
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .collect()
    };
    if pet_of(a) != pet_of(b) {
        level.push(json!("pet"));
    }
    let stat = |d: &Value| -> [Value; 8] {
        let gates = match d["gates"]["gates"].as_object() {
            Some(g) => g
                .iter()
                .map(|(k, v)| (k.clone(), v["done"].clone()))
                .collect(),
            None => Value::Null,
        };
        [
            d["counters"].clone(),
            gates,
            d["gate_times"].clone(),
            d["pve"]["ebl"].clone(),
            d["labyrinth"].clone(),
            d["mimesis"]["trips"].clone(),
            d["play_sec"].clone(),
            d["created"].clone(),
        ]
    };
    let moved = stat(a)
        .iter()
        .zip(&stat(b))
        .filter(|(x, y)| x != y && !(x.is_null() && blank(y)))
        .count();
    if moved > 0 {
        fields.push(json!(["stats", Value::Null, moved]));
    }
    let other = other_changes(a, b);
    let la = layout_set(a);
    let lb = layout_set(b);
    let hardware = la
        .symmetric_difference(&lb)
        .map(|t| t.4)
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let number = fields.len()
        + added.len()
        + leaving.len()
        + counts.len()
        + boost.len()
        + level.len()
        + usize::from(hardware > 0)
        + other.len();
    json!({"fields": fields, "added": added, "leaving": leaving, "counts": counts, "boosters": boost,
           "levels": level, "hardware": hardware, "other": other, "number": number})
}

fn ensure_gates(p: &mut Profile) {
    if !p.d.get("gates").is_some_and(Value::is_object) {
        p.d["gates"] = json!({"energy": 0, "multiplier": 0, "spin": 1, "log_disk": 0, "voucher": 0, "gates": {}});
    }
}

fn level_of(levels: &[Value], ep: i64) -> i64 {
    let mut lv = levels.first().map_or(1, |r| int(r.get(0)));
    for r in levels {
        if ep >= int(r.get(1)) {
            lv = int(r.get(0));
        }
    }
    lv
}

fn object_rows(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}

/// `op_pilot`: name, credits, uridium, honour, level/EP and premium (the company change comes with `home_base`).
fn op_pilot(p: &mut Profile, levels: &[Value], o: &Value) -> Result<(), String> {
    let pl = p.d["pilot"]
        .as_object_mut()
        .ok_or("The profile is corrupt.")?;
    if let Some(name) = o.get("name").and_then(Value::as_str) {
        let re = regex::Regex::new(r"^[\w\-\.\[\]\(\) ]{3,20}$").expect("regex");
        if !re.is_match(name) {
            return Err("The pilot name must be 3-20 characters.".into());
        }
        pl.insert("userName".into(), json!(name));
    }
    for (key, field, lo, hi) in [
        ("credits", "credits", 0, 1_000_000_000_000i64),
        ("uridium", "uridium", 0, 1_000_000_000_000),
        (
            "honor",
            "honourPoints",
            -1_000_000_000_000,
            1_000_000_000_000,
        ),
    ] {
        if let Some(v) = o.get(key) {
            pl.insert(field.into(), json!(int(Some(v)).clamp(lo, hi)));
        }
    }
    if let Some(lv) = o.get("level") {
        let first = levels.first().map_or(1, |r| int(r.get(0)));
        let last = levels.last().map_or(1, |r| int(r.get(0)));
        let lv = int(Some(lv)).clamp(first, last);
        pl.insert("level".into(), json!(lv));
        let need = levels
            .iter()
            .find(|r| int(r.get(0)) == lv)
            .map_or(0, |r| int(r.get(1)));
        pl.insert("ep".into(), json!(need));
    }
    if let Some(ep) = o.get("ep") {
        let ep = int(Some(ep)).clamp(0, 1 << 62);
        pl.insert("ep".into(), json!(ep));
        pl.insert("level".into(), json!(level_of(levels, ep)));
    }
    if let Some(v) = o.get("premium") {
        pl.insert("premium".into(), json!(lo_core::settings::truthy(v)));
    }
    if let Some(c) = o.get("company") {
        let f = int(Some(c));
        if ![1, 2, 3].contains(&f) {
            return Err("Choose a company (MMO, EIC or VRU).".into());
        }
        return Err("The company change is not ported yet.".into());
    }
    p.mark_dirty();
    Ok(())
}

/// `/api/editor/apply`: the operations applied to the draft (`save_editor.apply`).
pub fn apply(layout: &Layout, slot: &str, ops: &Value) -> Result<Value, String> {
    if !saves_api::slots(layout).iter().any(|s| s == slot) {
        return Err("Save not found.".into());
    }
    let ops = ops.as_array().cloned().unwrap_or_default();
    if ops.is_empty() {
        return Err("No changes.".into());
    }
    saves_api::guard(layout, slot, "edit it")?;
    if draft_path(layout, slot).is_file() && !draft_valid(layout, slot) {
        discard(layout, slot);
        let mut v = view(layout, slot)?;
        if let Some(m) = v.as_object_mut() {
            m.insert("discarded".into(), json!(true));
        }
        return Ok(v);
    }
    let original: Value = std::fs::read_to_string(layout.slot_dir(slot).join("profile.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    ensure_draft(layout, slot)?;
    let vals = settings_api::game_values(layout);
    let settings = Settings::fixed(lo_core::settings::Values::clean(&vals));
    let world = saves_api::world_of(layout, slot);
    let world_file = (world != "standard")
        .then(|| layout.save.join("worlds").join(format!("{world}.json")))
        .filter(|p| p.is_file());
    let data = GameData::new(layout.data.clone(), world_file);
    let levels = data.load("levels.json").map_err(|e| e.to_string())?["levels"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| vec![json!([1, 0])]);
    let seed = data.raw("defaults/login.json").unwrap_or(Value::Null);
    let draft = draft_path(layout, slot);
    let mut p = Profile::load(&draft, &seed, &settings).map_err(|e| e.to_string())?;
    ensure_gates(&mut p);
    let stations = crate::stations_api::Stations::load(&data, &settings)?;
    let mut notes: Vec<Value> = Vec::new();
    for o in ops {
        match o.get("operation").and_then(Value::as_str).unwrap_or("") {
            "pilot" => op_pilot(&mut p, &levels, &o)?,
            op if crate::stations_api::OPS.contains(&op) => {
                notes.extend(stations.apply(&mut p, op, &o, lo_core::pytime::now())?);
            }
            other => return Err(format!("Unknown operation: {other}")),
        }
    }
    std::fs::write(&draft, lo_core::pyjson::dumps_with(&p.d, false, Some(1)))
        .map_err(|e| e.to_string())?;
    let links = MapLinks::load(&data)?;
    let (mut v, doc) = view_with_doc(layout, slot)?;
    if let Some(m) = v.as_object_mut() {
        m.insert("ok".into(), json!(true));
        m.insert("read_only".into(), json!(false));
        m.insert("discarded".into(), json!(false));
        m.insert("diff".into(), editor_diff(&data, &links, &original, &doc));
        m.insert("notes".into(), Value::Array(notes));
    }
    Ok(v)
}

/// `/api/editor` (`appearance`).
pub fn view(layout: &Layout, slot: &str) -> Result<Value, String> {
    view_with_doc(layout, slot).map(|(v, _)| v)
}

/// `appearance` with the profile document as the view computed it (the statistics tab fills `counters`).
pub fn view_with_doc(layout: &Layout, slot: &str) -> Result<(Value, Value), String> {
    if !saves_api::slots(layout).iter().any(|s| s == slot) {
        return Err("Save not found.".into());
    }
    let vals = settings_api::game_values(layout);
    let settings = Settings::fixed(lo_core::settings::Values::clean(&vals));
    let world = saves_api::world_of(layout, slot);
    let world_file = (world != "standard")
        .then(|| layout.save.join("worlds").join(format!("{world}.json")))
        .filter(|p| p.is_file());
    let data = GameData::new(layout.data.clone(), world_file);
    let items = ItemData::load(&data)?;
    let modules = ShipModules::load(&data)?;
    let shop = Shop::load(&data)?;
    let skills = SkillTree::load(&data)?;
    let ranks = Ranks::load(&data)?;
    let links = MapLinks::load(&data)?;
    let cal = lo_game::event_calendar::EventCalendar::load(
        &data,
        Arc::new(Settings::fixed(lo_core::settings::Values::clean(&vals))),
    )?;
    let seed = data.raw("defaults/login.json").unwrap_or(Value::Null);
    if draft_path(layout, slot).is_file() && !draft_valid(layout, slot) {
        discard(layout, slot);
    }
    let path = if draft_valid(layout, slot) {
        draft_path(layout, slot)
    } else {
        layout.slot_dir(slot).join("profile.json")
    };
    let mut p = Profile::load(&path, &seed, &settings).map_err(|e| e.to_string())?;
    ensure_gates(&mut p);
    let now = lo_core::pytime::now();
    let levels = data.load("levels.json").map_err(|e| e.to_string())?["levels"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| vec![json!([1, 0])]);
    let pl = p.d["pilot"].clone();
    let lv = pl.get("level").map_or(1, |v| int(Some(v)));
    let next = levels
        .iter()
        .find(|r| r.get(0).map(|l| int(Some(l))) == Some(lv + 1))
        .and_then(|r| r.get(1))
        .cloned()
        .unwrap_or(Value::Null);
    let base = levels
        .iter()
        .find(|r| r.get(0).map(|l| int(Some(l))) == Some(lv))
        .and_then(|r| r.get(1))
        .cloned()
        .unwrap_or(json!(0));
    let fleet: i64 = pl.get("factionId").map_or(0, |v| int(Some(v)));
    let k = p.d.get("position").cloned().unwrap_or_else(|| json!({}));
    let map_id = k.get("mapId").map_or(0, |v| int(Some(v)));
    let pilot = json!({
        "name": pl.get("userName"), "company": pl.get("factionId"), "level": lv,
        "ep": pl.get("ep").cloned().unwrap_or(json!(0)), "level_base": base,
        "next_level": next, "max_level": levels.last().and_then(|r| r.get(0)).cloned().unwrap_or(json!(1)),
        "honor": pl.get("honourPoints").cloned().unwrap_or(json!(0)),
        "credits": pl.get("credits").cloned().unwrap_or(json!(0)),
        "uridium": pl.get("uridium").cloned().unwrap_or(json!(0)),
        "premium": p.d["pilot"].get("premium").is_some_and(lo_core::settings::truthy),
        "clan": pl.get("clanTag").cloned().unwrap_or_else(|| json!("")),
        "rank": p.d.get("rank").and_then(|r| r.get("rank")).cloned().unwrap_or(Value::Null),
        "bank": p.d.get("bank").cloned().unwrap_or(json!(0)),
        "play_sec": int(p.d.get("play_sec")), "created": p.d.get("created"),
        "skill_points": p.d.get("skills").and_then(|s| s.get("points")).cloned().unwrap_or(json!(0)),
    });
    let ship_d = p.d.get("ship").cloned().unwrap_or_else(|| json!({}));
    let state = json!({
        "hp": int(ship_d.get("hitPoints")), "max_hp": ship_d.get("hitMax").cloned().unwrap_or(json!(0)),
        "shield": int(ship_d.get("shield")), "shield_max": ship_d.get("shieldMax").cloned().unwrap_or(json!(0)),
        "map": map_id, "map_name": links.name(map_id),
        "main_map": links.name(lo_game::extra_portals::home_map(Some(fleet))),
        "cargo": p.cargo_used(), "cargo_max": ship_d.get("cargoSpaceMax").cloned().unwrap_or(json!(0)),
    });
    let places = p.item_places();
    let mut rng = Random::new(1);
    let mut ships: Vec<Value> = Vec::new();
    let sids: Vec<String> = p.d["ships"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, _)| k.clone())
        .collect();
    for sid in &sids {
        let g = p.d["ships"][sid].clone();
        let slots: Vec<&str> = SLOTS
            .into_iter()
            .filter(|s| capacity(&items, &modules, &mut p, s, Some(sid), None, None) > 0)
            .collect();
        let mut configs = Map::new();
        let mut drones = Map::new();
        let mut pet_cfg = Map::new();
        let mut cids: Vec<String> = g["configs"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        cids.sort();
        let pet_owned = pet::owned(&p);
        for cid in &cids {
            let cfg = p.config(Some(cid), Some(sid));
            let mut slots_out = Map::new();
            for y in &slots {
                let ids = cfg
                    .get(*y)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let list: Vec<Value> = ids
                    .iter()
                    .filter_map(|i| item(&data, &items, &p, int(Some(i))))
                    .collect();
                slots_out.insert(
                    (*y).to_string(),
                    json!({"capacity": capacity(&items, &modules, &mut p, y, Some(sid), Some(cid), None),
                           "items": list}),
                );
            }
            configs.insert(cid.clone(), Value::Object(slots_out));
            let dcfg = p.drone_config(Some(cid), Some(sid));
            let mut per = Map::new();
            for x in p.d["drones"].as_array().into_iter().flatten() {
                let uid = int(x.get("uid"));
                let ids = dcfg
                    .get(uid.to_string().as_str())
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let list: Vec<Value> = ids
                    .iter()
                    .filter_map(|i| item(&data, &items, &p, int(Some(i))))
                    .collect();
                per.insert(
                    uid.to_string(),
                    json!({
                        "items": list,
                        "design": p.drone_design_iid(x, "design", Some(cid), Some(sid))
                            .and_then(|i| item(&data, &items, &p, i)).unwrap_or(Value::Null),
                        "appearance": p.drone_design_iid(x, "visual", Some(cid), Some(sid))
                            .and_then(|i| item(&data, &items, &p, i)).unwrap_or(Value::Null),
                    }),
                );
            }
            drones.insert(cid.clone(), Value::Object(per));
            if pet_owned {
                let pc = g["pet_config"]
                    .get(cid)
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let mut slots_pet = Map::new();
                for y in PET_SLOTS {
                    let ids = pc
                        .get(y)
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let list: Vec<Value> = ids
                        .iter()
                        .filter_map(|i| item(&data, &items, &p, int(Some(i))))
                        .collect();
                    slots_pet.insert(
                        y.to_string(),
                        json!({"capacity": pet::open_slots(&items, &mut p, y), "items": list}),
                    );
                }
                pet_cfg.insert(cid.clone(), Value::Object(slots_pet));
            }
        }
        let row = ship_row(&items, &p, Some(sid));
        let st = ship_stats(
            &items,
            &modules,
            &skills,
            &settings,
            &mut p,
            &mut rng,
            Some(sid),
            now,
            Some(&cal),
        );
        let damage: i64 = p
            .loadout(Some(sid), None)
            .into_iter()
            .find(|(s, _)| *s == "laser")
            .map(|(_, loots)| {
                loots
                    .iter()
                    .map(|l| int(items.e["lasers"].get(l).and_then(|x| x.get("damage"))))
                    .sum()
            })
            .unwrap_or(0);
        ships.push(json!({
            "id": sid, "lootId": g.get("lootId"), "design": g.get("design").cloned().unwrap_or(Value::Null),
            "appearance": p.ship_look(Some(sid)),
            "active": p.d["active_ship"].as_str() == Some(sid.as_str()),
            "favorite": g.get("favorite").is_some_and(lo_core::settings::truthy),
            "active_config": g.get("active_config").map(|v| v.to_string()).unwrap_or_else(|| "1".into()),
            "slots": slots, "configs": configs, "drones": drones,
            "pet": if pet_owned { Value::Object(pet_cfg) } else { Value::Null },
            "designs": shop.designs(&p, Some(sid)),
            "position": g.get("position").cloned().unwrap_or(Value::Null),
            "registered": g.get("saved_config").is_some_and(lo_core::settings::truthy),
            "value": {"hp": st.hp_max.map_or_else(|| row.get("hp").cloned().unwrap_or(json!(0)), |v| json!(v)),
                      "shield": st.shield_max, "speed": st.display,
                      "cargo": row.get("cargo").cloned().unwrap_or(json!(0)), "damage": damage,
                      "laser": st.lasers},
        }));
    }
    ships.sort_by_key(|x| {
        (
            x["active"] != Value::Bool(true),
            x["favorite"] != Value::Bool(true),
            x["id"]
                .as_str()
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(0),
        )
    });
    let targets = |l: &str| -> Vec<&'static str> {
        let mut out = Vec::new();
        if lo_game::shop::slot_of(l).is_some() {
            out.push("ship");
        }
        if drone_ok(&data, &items, l) || items.e["drone_designs"].get(l).is_some() {
            out.push("drone");
        }
        if lo_game::shop::pet_slot_for(l).is_some() {
            out.push("pet");
        }
        out
    };
    let mut inventory = Vec::new();
    for (i, l) in p.d["items"].as_object().into_iter().flatten() {
        let loot = l.as_str().unwrap_or("");
        if loot.starts_with("ship_")
            || (loot.starts_with("drone_") && items.e["drone_designs"].get(loot).is_none())
        {
            continue;
        }
        let iid = i.parse::<i64>().unwrap_or(0);
        let place = places.get(&iid);
        let t = targets(loot);
        if place.is_some() && t.is_empty() {
            continue;
        }
        let Some(mut e) = item(&data, &items, &p, iid) else {
            continue;
        };
        let slot = lo_game::shop::slot_of(loot)
            .or_else(|| lo_game::shop::pet_slot_for(loot))
            .unwrap_or(if items.e["drone_designs"].get(loot).is_some() {
                "_design"
            } else {
                "other"
            });
        if let Some(m) = e.as_object_mut() {
            m.insert("targets".into(), json!(t));
            m.insert("slot".into(), json!(slot));
            m.insert("pet_slot".into(), json!(lo_game::shop::pet_slot_for(loot)));
            m.insert("heat".into(), json!(heat_slot_ok(loot)));
            m.insert("maximum".into(), json!(maximum(&items, loot)));
            m.insert("ship".into(), place.map_or(Value::Null, |(s, _)| json!(s)));
            m.insert(
                "configs".into(),
                json!(place.map_or(Vec::new(), |(_, c)| c.iter().cloned().collect::<Vec<_>>())),
            );
        }
        inventory.push(e);
    }
    for g in ships.iter_mut() {
        if let Some(cfgs) = g.get_mut("configs").and_then(Value::as_object_mut) {
            for c in cfgs.values_mut() {
                for slot in c.as_object_mut().into_iter().flatten().map(|(_, v)| v) {
                    for e in slot["items"].as_array_mut().into_iter().flatten() {
                        if let Some(id) = e.get("id").and_then(Value::as_i64) {
                            let loot = p.d["items"]
                                .get(id.to_string())
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            e["maximum"] = json!(maximum(&items, &loot));
                        }
                    }
                }
            }
        }
    }
    let drones: Vec<Value> = p.d["drones"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| {
            let loot = x.get("lootId").and_then(Value::as_str).unwrap_or("");
            let info = items.e["drones"].get(loot).cloned().unwrap_or_else(|| json!({}));
            json!({"id": x.get("uid"), "lootId": loot, "level": x.get("level").map_or(1, |v| int(Some(v))),
                   "points": x.get("points").cloned().unwrap_or(json!(0)),
                   "upgrade": int(x.get("upgrade")),
                   "max_upgrade": if maximum(&items, loot) as i64 != 0 { maximum(&items, loot) } else { 16 },
                   "capacity": info.get("slot").map_or(1, |v| int(Some(v))),
                   "single": info.get("single").is_some_and(lo_core::settings::truthy)})
        })
        .collect();
    let petd = p.d.get("pet").cloned().filter(|v| v.is_object());
    let pet_out = petd.map(|d| {
        let cap = json!({
            "name": d.get("name"), "level": d.get("level").cloned().unwrap_or(json!(0)),
            "ep": d.get("ep").cloned().unwrap_or(json!(0)), "fuel": int(d.get("fuel")),
            "max_fuel": items.e["pet"]["max_fuel"],
            "max_level": items.e["pet"]["levels"].as_array().map_or(0, Vec::len) as i64 - 1,
            "destroyed": d.get("destroyed").is_some_and(lo_core::settings::truthy),
            "slot": PET_SLOTS.iter().map(|s| ((*s).to_string(), json!(pet::open_slots(&items, &mut p, s)))).collect::<Map<String, Value>>(),
            "max_slots": items.e["pet"]["max_slots"],
            "heat": pet::heat_lv(&items, &mut p, now),
        });
        cap
    });
    let ammo: Vec<Value> =
        p.d.get("ammunition")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(l, n)| (l.clone(), n.clone()))
            .collect::<std::collections::BTreeMap<_, _>>()
            .into_iter()
            .map(|(l, n)| {
                let kind = if l.starts_with("ammunition_laser_") {
                    "laser"
                } else if l.starts_with("ammunition_rocketlauncher_") {
                    "rocket_launcher"
                } else if l.starts_with("ammunition_rocket_") {
                    "rocket"
                } else if l.starts_with("ammunition_mine_") {
                    "mine"
                } else if l.starts_with("ammunition_specialammo_") {
                    "special"
                } else {
                    "other"
                };
                json!([l, int(Some(&n)), kind])
            })
            .collect();
    let minerals: Map<String, Value> =
        p.d.get("ores")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|m| {
                (
                    int(m.get("oreType").and_then(|t| t.get("typeValue"))).to_string(),
                    m.get("count").cloned().unwrap_or(json!(0)),
                )
            })
            .collect();
    let mut kinds: Vec<(i64, String, Value)> = items.e["ores"]["kinds"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(t, loot)| {
            (
                t.parse::<i64>().unwrap_or(0),
                t.clone(),
                json!([t.parse::<i64>().unwrap_or(0), loot, int(minerals.get(t))]),
            )
        })
        .collect();
    kinds.sort_by_key(|(t, _, _)| *t);
    let ores: Vec<Value> = kinds.into_iter().map(|(_, _, v)| v).collect();
    let sources: Vec<Value> =
        p.d.get("other_items")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(_, n)| n.is_number())
            .map(|(_, _)| ())
            .count()
            .eq(&0)
            .then(Vec::new)
            .unwrap_or_else(|| {
                p.d["other_items"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(_, n)| n.is_number())
                    .map(|(l, n)| json!([l, int(Some(n))]))
                    .collect()
            });
    let boosters: Vec<Value> =
        p.d.get("boosters")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(l, b)| (l.clone(), b.clone()))
            .collect::<std::collections::BTreeMap<_, _>>()
            .into_iter()
            .map(|(l, b)| {
                json!([
                    l,
                    int(Some(&json!(
                        (num(b.get("end_time")) - now).max(0.0) + num(b.get("remaining"))
                    )))
                ])
            })
            .collect();
    let quests = p.d.get("quests").cloned().unwrap_or_else(|| json!({}));
    let rights: Map<String, Value> = {
        let mut uniq: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for l in p.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, v)| v)
        {
            if let Some(s) = l.as_str() {
                uniq.insert(s.to_string());
            }
        }
        let mut m = Map::new();
        for l in uniq {
            if let Some(right) = items.e["extras"].get(&l).and_then(|x| x.get("right")) {
                let used =
                    p.d.get("extra_uses")
                        .and_then(|u| u.get(&l))
                        .map_or(0, |v| int(Some(v)));
                let count = p.d["items"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(_, v)| v.as_str() == Some(l.as_str()))
                    .count() as i64;
                let r = int(Some(right));
                m.insert(l, json!([if used != 0 { used } else { r * count }, r]));
            }
        }
        m
    };
    let mut pools = Map::new();
    {
        let mut uniq: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for l in p.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, v)| v)
        {
            if let Some(s) = l.as_str() {
                uniq.insert(s.to_string());
            }
        }
        for l in uniq {
            if rng_kind(&data, &l).is_some()
                && let Some(pool) = rng_pool(&data, &l)
            {
                pools.insert(l, pool);
            }
        }
    }
    let mut all_ships: Vec<String> = items.e["ships"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, _)| k.clone())
        .collect();
    all_ships.sort();
    let mut p2 = p;
    let stats_view = stats(&ranks, &data, &mut p2, now);
    let cap = vals.get("skill_points_max").map_or(50, |v| int(Some(v)));
    let points = skills.pilot_points(&mut p2, Some(cap));
    let stations = crate::stations_api::Stations::load(&data, &settings)?;
    let unstable: Vec<&String> = object_rows(&p2.d["items"])
        .filter(|(_, l)| l.as_str().is_some_and(|l| modules.unstable(l)))
        .map(|(i, _)| i)
        .collect();
    let fits_all = |i: &&&String| {
        let fits: std::collections::HashSet<&str> = p2.d["unstable"][i.as_str()]["ships"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        all_ships.iter().all(|s| fits.contains(s.as_str()))
    };
    let unstable_modules =
        json!({"count": unstable.len(), "all": unstable.iter().filter(fits_all).count()});
    let out = json!({
        "unstable_modules": unstable_modules,
        "cbs_modules": stations.modules(&p2), "cbs_stations": stations.stations(&p2, &links, now),
        "cbs_types": stations.types(),
        "pilot": pilot, "state": state, "ships": ships, "active_ship": p2.d["active_ship"],
        "drones": drones, "max_drones": items.e["max_drones"],
        "drone_levels": items.e["drone_levels"].as_array().into_iter().flatten()
            .map(|x| x.get("points").cloned().unwrap_or(json!(0))).collect::<Vec<_>>(),
        "pet": pet_out.unwrap_or(Value::Null), "pet_slots": PET_SLOTS,
        "inventory": inventory, "ammunition": ammo, "ores": ores, "sources": sources,
        "boosters": boosters, "quests": {"active": quests.get("active").and_then(Value::as_object).map_or(0, Map::len),
                                          "done": quests.get("done").and_then(Value::as_array).map_or(0, Vec::len)},
        "rights": rights, "pools": pools, "all_ships": all_ships,
        "stats": stats_view, "pilot_points": points,
    });
    Ok((out, p2.d.clone()))
}

/// `/api/editor`: the draft's view with its difference from the save when a draft is open, the save's view otherwise.
pub fn page(layout: &Layout, slot: &str) -> Result<Value, String> {
    let (mut v, doc) = view_with_doc(layout, slot)?;
    if draft_valid(layout, slot) {
        let original: Value = std::fs::read_to_string(layout.slot_dir(slot).join("profile.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null);
        let world = saves_api::world_of(layout, slot);
        let world_file = (world != "standard")
            .then(|| layout.save.join("worlds").join(format!("{world}.json")))
            .filter(|p| p.is_file());
        let data = GameData::new(layout.data.clone(), world_file);
        let links = MapLinks::load(&data)?;
        if let Some(m) = v.as_object_mut() {
            m.insert("diff".into(), editor_diff(&data, &links, &original, &doc));
        }
    }
    if let Some(m) = v.as_object_mut() {
        m.insert("ok".into(), json!(true));
        m.insert("read_only".into(), json!(saves_api::held(layout, slot)));
        m.insert("discarded".into(), json!(false));
    }
    Ok(v)
}

/// The draft's path (`edit_base.json`).
pub fn draft_path(layout: &Layout, slot: &str) -> std::path::PathBuf {
    layout.slot_dir(slot).join("edit_base.json")
}

fn mtime_ns(p: &std::path::Path) -> Option<i64> {
    let m = std::fs::metadata(p).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(m.mtime() * 1_000_000_000 + m.mtime_nsec())
    }
    #[cfg(not(unix))]
    {
        // `os.stat().st_mtime_ns` on Windows: nanoseconds since the Unix epoch
        m.modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_nanos()).ok())
    }
}

fn meta(layout: &Layout, slot: &str) -> Map<String, Value> {
    std::fs::read_to_string(layout.slot_dir(slot).join("slot.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn write_meta(layout: &Layout, slot: &str, m: &Map<String, Value>) {
    let _ = std::fs::write(
        layout.slot_dir(slot).join("slot.json"),
        serde_json::to_string(&Value::Object(m.clone())).unwrap_or_default(),
    );
}

/// `_draft_valid`: a draft exists and the profile has not changed since it was opened.
pub fn draft_valid(layout: &Layout, slot: &str) -> bool {
    let draft = draft_path(layout, slot);
    let profile = layout.slot_dir(slot).join("profile.json");
    draft.is_file()
        && meta(layout, slot).get("edit_base").and_then(Value::as_i64) == mtime_ns(&profile)
}

/// `editor_discard`: removes the draft and its `edit_base` mark.
pub fn discard(layout: &Layout, slot: &str) {
    let _ = std::fs::remove_file(draft_path(layout, slot));
    let mut m = meta(layout, slot);
    if m.remove("edit_base").is_some() {
        write_meta(layout, slot, &m);
    }
}

/// `_ensure_draft`: the profile copied to the draft, with its mark.
pub fn ensure_draft(layout: &Layout, slot: &str) -> Result<(), String> {
    let profile = layout.slot_dir(slot).join("profile.json");
    let draft = draft_path(layout, slot);
    let ns = mtime_ns(&profile).ok_or_else(|| "Save not found.".to_string())?;
    std::fs::copy(&profile, &draft).map_err(|e| e.to_string())?;
    let mut m = meta(layout, slot);
    m.insert("edit_base".into(), json!(ns));
    write_meta(layout, slot, &m);
    Ok(())
}

/// `editor_commit`: a `before` backup, then the draft written over the profile.
pub fn commit(layout: &Layout, slot: &str) -> Result<Value, String> {
    saves_api::guard(layout, slot, "edit it")?;
    if !draft_valid(layout, slot) {
        return Err("There are no changes to save.".into());
    }
    let draft = draft_path(layout, slot);
    let d: Value = std::fs::read_to_string(&draft)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .ok_or_else(|| "The profile could not be read; no backup was taken.".to_string())?;
    if !d.get("pilot").is_some_and(Value::is_object)
        || !d.get("ship").is_some_and(Value::is_object)
        || d.get("position").and_then(|p| p.get("mapId")).is_none()
    {
        return Err("The profile could not be read; no backup was taken.".into());
    }
    let safety = saves_api::backup_before_editor(layout, slot)?;
    let target = layout.slot_dir(slot).join("profile.json");
    let tmp = target.with_extension("json.tmp");
    let _ = std::fs::write(&tmp, std::fs::read(&draft).map_err(|e| e.to_string())?);
    std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    discard(layout, slot);
    Ok(json!({"backup": safety}))
}
