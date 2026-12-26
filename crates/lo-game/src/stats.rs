//! The active ship's values (`shop.py` `stats`, `player_profile.py` `mods`, `ship_mods`, `lab_bonus`).
//!
//! `mods` adds the systems that can already be active in LibreOrbit: the selected formation, the drone designs, the
//! boosters, the ship's own bonuses and its modules, the pilot skills. The systems still to port — QFC, particle
//! sub-attributes, ship abilities, the game modes, events, CBS, TDM, Spaceball, CTB, Sector Control, the P.E.T.'s
//! HEAT and the status effects — contribute nothing here yet; each must be added when it is ported.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::items::ItemData;
use crate::ship_module::ShipModules;
use crate::skill_tree::SkillTree;
use crate::{booster, upgrades};
use lo_core::pyrandom::Random;
use lo_core::settings::{I32, Settings, truthy};
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Map, Value, json};

/// Whole values as integers, as Python's JSON sees its sums of integers (`json_num`).
fn json_num(v: f64) -> Value {
    if v.fract() == 0.0 {
        json!(v as i64)
    } else {
        json!(v)
    }
}

/// The ship's data with the bonus of the design being worn (`ship_row`): items.json `ships`, overridden by `designs`
/// except `bonus` (added).
pub fn ship_row(items: &ItemData, p: &Profile, sid: Option<&str>) -> Value {
    let ship = p.ship(sid);
    let loot = ship["lootId"].as_str().unwrap_or("");
    let row = items.e["ships"].get(loot).cloned().unwrap_or(json!({}));
    let Some(over) = items.e["designs"].get(ship["design"].as_str().unwrap_or("")) else {
        return row;
    };
    if !truthy(&row) {
        return row;
    }
    let mut out = row.as_object().cloned().unwrap_or_default();
    for (k, v) in over.as_object().into_iter().flatten() {
        if k != "bonus" {
            out.insert(k.clone(), v.clone());
        }
    }
    let mut bonus = row["bonus"].as_object().cloned().unwrap_or_default();
    // Neon series: the event bonus ends after its last day
    let ended = over["bonus_until"]
        .as_str()
        .is_some_and(|until| crate::ranks::today(lo_core::pytime::now()).as_str() > until);
    for (k, v) in over["bonus"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|_| !ended)
    {
        let cur = bonus.get(k).and_then(num).unwrap_or(0.0);
        bonus.insert(k.clone(), json_num(cur + num(v).unwrap_or(0.0)));
    }
    if !bonus.is_empty() {
        out.insert("bonus".into(), Value::Object(bonus));
    }
    Value::Object(out)
}

/// `formation_loot`: the selected formation's lootId.
pub fn formation_loot(items: &ItemData, fid: &Value) -> String {
    items.e["formations"]
        .as_object()
        .into_iter()
        .flatten()
        .find(|(_, v)| v.get("id") == Some(fid))
        .map(|(k, _)| k.clone())
        .unwrap_or_else(|| "drone_formation_default".to_string())
}

/// `design_mods`: the drone designs' bonuses of a ship config (default: the active ship and config). The set bonus
/// applies when every drone wears the same design (`set_group`).
pub fn design_mods_in(
    items: &ItemData,
    p: &mut Profile,
    cid: Option<&str>,
    sid: Option<&str>,
) -> Map<String, Value> {
    let designs = &items.e["drone_designs"];
    let drones = p.d["drones"].as_array().cloned().unwrap_or_default();
    let looks: Vec<String> = drones
        .iter()
        .map(|x| p.drone_design_in(x, "design", cid, sid).unwrap_or_default())
        .collect();
    let mut out: Map<String, Value> = Map::new();
    let add = |out: &mut Map<String, Value>, k: &str, v: f64| {
        let cur = out.get(k).and_then(num).unwrap_or(0.0);
        out.insert(k.to_string(), json_num(cur + v));
    };
    for l in &looks {
        for (k, v) in designs[l.as_str()]
            .get("per_drone")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            add(&mut out, k, num(v).unwrap_or(0.0));
        }
    }
    let group = |l: &str| -> String {
        designs[l]
            .get("set_group")
            .and_then(Value::as_str)
            .map_or_else(|| l.to_string(), str::to_string)
    };
    if let Some(first) = looks.first().filter(|l| !l.is_empty())
        && looks
            .iter()
            .map(|l| group(l))
            .collect::<std::collections::HashSet<_>>()
            .len()
            == 1
    {
        for (k, v) in designs[first.as_str()]
            .get("set_bonus")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            add(&mut out, k, num(v).unwrap_or(0.0));
        }
    }
    out
}

/// The active ship's permanent bonus (`ship_mods`).
pub fn ship_mods(
    items: &ItemData,
    modules: &ShipModules,
    p: &mut Profile,
    rng: &mut Random,
) -> Map<String, Value> {
    let row = ship_row(items, p, None);
    let mut out = row["bonus"].as_object().cloned().unwrap_or_default();
    let add = |out: &mut Map<String, Value>, k: &str, v: f64| {
        let cur = out.get(k).and_then(num).unwrap_or(0.0);
        out.insert(k.to_string(), json_num(cur + v));
    };
    let upgrades: Vec<Value> = p
        .config(None, None)
        .get("upgrades")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let module_max = row["module_max"].as_i64().unwrap_or(0);
    let n = (upgrades.len() as i64).min(module_max);
    for (k, v) in row["per_module"].as_object().into_iter().flatten() {
        add(&mut out, k, num(v).unwrap_or(0.0) * n as f64);
    }
    let lasers_table = &items.e["lasers"];
    let mut lasers: Vec<String> =
        p.d.get("equipment")
            .and_then(|e| e.get("laser"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
    let mut gens: Vec<String> =
        p.d.get("equipment")
            .and_then(|e| e.get("generators"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
    for pair in
        p.d.get("drone_equipment")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    {
        for l in pair.get(1).and_then(Value::as_array).into_iter().flatten() {
            if let Some(l) = l.as_str() {
                lasers.push(l.to_string());
                gens.push(l.to_string());
            }
        }
    }
    let hp: f64 = lasers
        .iter()
        .filter_map(|l| lasers_table.get(l.as_str()))
        .filter_map(|l| l.get("hp_per_laser"))
        .filter_map(num)
        .sum();
    if hp != 0.0 {
        add(&mut out, "hp", hp);
    }
    let shield_table = &items.e["shield_generators"];
    let reg: f64 = gens
        .iter()
        .filter_map(|g| shield_table.get(g.as_str()))
        .filter_map(|g| g.get("regeneration"))
        .filter_map(num)
        .sum();
    if reg != 0.0 {
        add(&mut out, "shield_regen", reg);
    }
    let launchers = &items.e["combat_items"]["launcher"]["kinds"];
    let rockets: Vec<String> =
        p.d.get("equipment")
            .and_then(|e| e.get("rocket"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
    for l in rockets {
        for (k, v) in launchers[l.as_str()]["bonus"]
            .as_object()
            .into_iter()
            .flatten()
        {
            add(&mut out, k, num(v).unwrap_or(0.0));
        }
    }
    let mk = num(&row["module_multiplier"]).unwrap_or(1.0);
    let iids: Vec<i64> = upgrades.iter().filter_map(Value::as_i64).collect();
    let level = p.d["pilot"].get("level").and_then(Value::as_i64);
    let ship_loot = p.ship(None)["lootId"].as_str().unwrap_or("").to_string();
    for (k, v) in modules.mods(p, &ship_loot, &iids, level, rng) {
        add(&mut out, &k, num(&v).unwrap_or(0.0) * mk);
    }
    // QFC, particle sub-attributes and Leonov's map bonus: not ported yet
    out
}

/// `lab_bonus`: the ore upgrade's bonus of a part (2 speed, 3 shield).
pub fn lab_bonus(items: &ItemData, p: &Profile, part: i64) -> f64 {
    let Some(u) = p.d["upgrades"]
        .get(part.to_string())
        .and_then(Value::as_array)
    else {
        return 0.0;
    };
    let n = u.get(1).and_then(num).unwrap_or(0.0);
    if n <= 0.0 {
        return 0.0;
    }
    let ore = u.first().map(ToString::to_string).unwrap_or_default();
    items.e["lab"]["bonuses"][part.to_string()]
        .get(ore)
        .and_then(num)
        .unwrap_or(0.0)
}

/// `mods`: the formation, the drone designs, the boosters, the ship's own bonuses and the skills, with the client's caps.
#[allow(clippy::too_many_arguments)]
pub fn mods(
    items: &ItemData,
    modules: &ShipModules,
    skills: &SkillTree,
    settings: &Settings,
    p: &mut Profile,
    rng: &mut Random,
    now: f64,
    cal: Option<&EventCalendar>,
) -> Map<String, Value> {
    let mut out: Map<String, Value> = Map::new();
    let add = |out: &mut Map<String, Value>, k: &str, v: f64| {
        let cur = out.get(k).and_then(num).unwrap_or(0.0);
        if k == "fixed_speed" || k == "max_speed" {
            let v = if out.contains_key(k) { cur.min(v) } else { v };
            out.insert(k.to_string(), json_num(v));
        } else {
            out.insert(k.to_string(), json_num(cur + v));
        }
    };
    let loot = formation_loot(items, &p.d.get("formation").cloned().unwrap_or(json!(0)));
    for (k, v) in items.e["formations"][loot.as_str()]
        .as_object()
        .into_iter()
        .flatten()
    {
        if k != "id" {
            add(&mut out, k, num(v).unwrap_or(0.0));
        }
    }
    for (k, v) in design_mods_in(items, p, None, None) {
        add(&mut out, &k, num(&v).unwrap_or(0.0));
    }
    // the appearance designs' temporary bonus while their event runs
    let drones = p.d["drones"].as_array().cloned().unwrap_or_default();
    for x in &drones {
        let visual = p.drone_design(x, "visual").unwrap_or_default();
        if let Some(e) = items.e["drone_designs"][visual.as_str()].get("per_event")
            && let Some(ev) = e.get("event").and_then(Value::as_str)
            && cal.is_some_and(|c| c.is_active(ev, now))
        {
            add(&mut out, "npc_laser", num(&e["npc_laser"]).unwrap_or(0.0));
        }
    }
    for (k, v) in booster::mods(items, p, settings, now) {
        add(&mut out, &k, v);
    }
    // Fever, the Ship Boost Event (`profile.event_mods`, computed by its tick)
    let event_mods: Vec<(String, f64)> =
        p.event_mods.iter().map(|(k, v)| (k.clone(), *v)).collect();
    for (k, v) in event_mods {
        add(&mut out, &k, v);
    }
    for (k, v) in company_bonuses(&items.events, p, now) {
        add(&mut out, k, v);
    }
    // the clan's battle stations
    for (k, v) in p.cbs_mods.clone() {
        add(&mut out, &k, v);
    }
    // the ship's status effects (`world.all_mods`)
    for (k, v) in p.world_mods.clone() {
        add(&mut out, &k, num(&v).unwrap_or(0.0));
    }
    // the Eternal Black Light's boosters, on its maps
    for (k, v) in crate::ebl::mods(&items.ebl, p) {
        add(&mut out, &k, v);
    }
    // the equipped N.O.V.A.'s perks (`nova.mods`)
    let nova = crate::nova::Nova {
        d: items.nova.clone(),
    };
    for (k, v) in nova.mods(items, p, now) {
        add(&mut out, &k, v);
    }
    for (k, v) in ship_mods(items, modules, p, rng) {
        add(&mut out, &k, num(&v).unwrap_or(0.0));
    }
    for (k, v) in skills.mods(p) {
        add(&mut out, &k, v);
    }
    let fitted = ship_mods(items, modules, p, rng);
    for (k, v) in crate::ship_ability::mods(items, p, now, |_| fitted.clone()) {
        add(&mut out, &k, v);
    }
    for (k, cap) in [
        ("evasion", 0.75),
        ("cooldown", 0.75),
        ("rocket_cooldown", -0.75),
        ("launcher_cooldown", -0.75),
        ("mine_cooldown", -0.75),
        ("cannon_cooldown", -0.75),
    ] {
        if let Some(v) = out
            .get(k)
            .and_then(num)
            .filter(|v| if cap > 0.0 { *v > cap } else { *v < cap })
        {
            let _ = v;
            out.insert(k.to_string(), json_num(cap));
        }
    }
    out
}

/// `company_mods`: what the pilot's company won in Team Deathmatch, Spaceball (a day) and Capture the Beacon (an hour), and the
/// bonus of a company behind in Sector Control.
fn company_bonuses(events: &Value, p: &Profile, now: f64) -> Vec<(&'static str, f64)> {
    let until = |v: &Value| num(v).is_some_and(|t| now < t);
    let mut out = Vec::new();
    if p.underdog > 0.0 {
        out.extend(["laser", "rocket"].map(|k| (k, p.underdog)));
    }
    for (mode, saved, prize, usual) in [
        ("team_deathmatch", "tdm", "company_reward", [0.1, 0.1, 0.1]),
        ("spaceball", "spaceball", "company_bonus", [0.1, 0.05, 0.02]),
    ] {
        if until(&p.d[saved]["bonus_until"]) {
            let r = &events[mode][prize];
            let keys = [
                ("ep", "ep"),
                ("ore_price", "ore_price"),
                ("bonus_box_extra", "bonus_box"),
            ];
            let rows = keys.into_iter().zip(usual);
            out.extend(rows.map(|((k, name), v)| (k, num(&r[name]).unwrap_or(v))));
        }
    }
    let ctb = &p.d["ctb"];
    let own = p.d["pilot"]["factionId"].as_i64();
    if until(&ctb["prize_until"]) && ctb["winner"].as_i64() == own && own.is_some() {
        let r = &events["capture_the_beacon"]["prize"];
        out.extend(["ep", "honor"].map(|k| (k, num(&r[k]).unwrap_or(0.0))));
    }
    out
}

/// The slots a ship has of a type (`capacity`). The slots the client draws itself (`lasers`, `generators`) are capped
/// by its own data; the extra slots depend on the config's slot CPU.
pub fn capacity(
    items: &ItemData,
    modules: &ShipModules,
    p: &mut Profile,
    slot: &str,
    sid: Option<&str>,
    cid: Option<&str>,
    extras: Option<&[String]>,
) -> i64 {
    const DEFAULT: [(&str, i64); 10] = [
        ("laser", 15),
        ("generators", 15),
        ("extra", 3),
        ("rocket", 1),
        ("upgrades", 3),
        ("QuantumFluidCore", 2),
        ("cannon", 3),
        ("cannonShield", 6),
        ("drive", 0),
        ("lens", 0),
    ];
    let default = |s: &str| DEFAULT.iter().find(|(k, _)| *k == s).map_or(0, |(_, v)| *v);
    if slot == "upgrades" {
        return modules.slots(p.ship(sid)["lootId"].as_str().unwrap_or(""));
    }
    if matches!(
        slot,
        "QuantumFluidCore" | "cannon" | "cannonShield" | "drive" | "lens"
    ) {
        // the QFC's and particle's slot counts are the client's ship data (`qfc.slots`, `particle.slots`)
        let key = match slot {
            "QuantumFluidCore" => "QuantumFluidCore",
            "cannon" => "cannons",
            "cannonShield" => "cannon_shields",
            "drive" => "drives",
            _ => "lenses",
        };
        let client = items.client_items["items"]
            .get(p.ship(sid)["lootId"].as_str().unwrap_or(""))
            .and_then(|v| v.get("slots"))
            .and_then(|s| s.get(key))
            .and_then(Value::as_i64);
        return client.unwrap_or_else(|| if slot == "QuantumFluidCore" { 2 } else { 0 });
    }
    let row = ship_row(items, p, sid);
    let mut bonus = 0;
    if slot == "extra" {
        bonus = match extras {
            Some(e) => crate::extras::slot_bonus_of(items, e) as i64,
            None => {
                let l = p.loadout(sid, cid);
                let loots = l
                    .iter()
                    .find(|(s, _)| *s == "extra")
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default();
                crate::extras::slot_bonus_of(items, &loots) as i64
            }
        };
    }
    let mut n = row
        .get(slot)
        .and_then(Value::as_i64)
        .unwrap_or_else(|| default(slot))
        + bonus;
    if slot == "laser" || slot == "generators" {
        let ships = &items.client_items["items"];
        let key = if slot == "laser" {
            "lasers"
        } else {
            "generators"
        };
        let client = ships
            .get(p.ship_look(sid))
            .or_else(|| ships.get(p.ship(sid)["lootId"].as_str().unwrap_or("")))
            .and_then(|v| v.get("slots"))
            .and_then(|v| v.get(key))
            .and_then(Value::as_i64);
        if let Some(c) = client {
            n = n.min(c);
        }
    }
    n
}

/// The active ship's module slots and the types of its fitted modules (`module_update`).
pub fn module_update(items: &ItemData, modules: &ShipModules, p: &mut Profile) -> (String, Value) {
    let ids: Vec<i64> = p
        .config(None, None)
        .get("upgrades")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect();
    let mut types = Vec::new();
    for i in &ids {
        let Some(loot) = p.d["items"].get(i.to_string()).and_then(Value::as_str) else {
            continue;
        };
        types.push(json!(modules.module_type_id(loot).unwrap_or(1)));
    }
    (
        "ShipUpgradeModuleUpdateCommand".to_string(),
        json!({
            "max": capacity(items, modules, p, "upgrades", None, None, None),
            "moduleTypeIds": types,
            "uid": p.user_id().unwrap_or(0),
        }),
    )
}

/// `extension_stage`: 1-3 by laser count.
fn extension_stage(items: &ItemData, modules: &ShipModules, p: &mut Profile) -> i64 {
    let n = p.d["equipment"]
        .get("laser")
        .and_then(Value::as_array)
        .map_or(0, Vec::len) as f64;
    let cap = capacity(items, modules, p, "laser", None, None, None).max(1) as f64;
    (3.0 * n / cap).ceil().clamp(1.0, 3.0) as i64
}

/// `apply_stats`: the active ship's values after a change (speed, hull, shield, cargo, module icons, appearance).
/// The shortcut menu's counters (`menu_changes`) are added by the caller, which has the session's menu state.
#[allow(clippy::too_many_arguments)]
pub fn apply_stats(
    items: &ItemData,
    modules: &ShipModules,
    skills: &SkillTree,
    settings: &Settings,
    p: &mut Profile,
    rng: &mut Random,
    now: f64,
    cal: Option<&EventCalendar>,
) -> Vec<Msg> {
    let mut msgs: Vec<Msg> = Vec::new();
    let s = stats(items, modules, skills, settings, p, rng, None, now, cal);
    let mut g = p.d["ship"].as_object().cloned().unwrap_or_default();
    if let (Some(speed), Some(display)) = (s.speed, s.display)
        && g.get("speed").and_then(Value::as_i64) != Some(speed)
    {
        g.insert("speed".into(), json!(speed));
        p.d["shown_speed"] = json!(display);
        msgs.push((
            "AttributeShipSpeedUpdateCommand".to_string(),
            json!({"newSpeed": speed, "displaySpeed": display}),
        ));
    }
    if let Some(hp_max) = s.hp_max
        && g.get("hitMax").and_then(Value::as_i64) != Some(hp_max)
    {
        g.insert("hitMax".into(), json!(hp_max));
        let hit = g.get("hitPoints").and_then(num).unwrap_or(0.0) as i64;
        let hit = hit.min(hp_max);
        g.insert("hitPoints".into(), json!(hit));
        msgs.push((
            "HitpointInfoCommand".to_string(),
            json!({
                "hitpoints": hit, "hitpointsMax": hp_max,
                "nanoHull": g.get("nanoHull").and_then(Value::as_i64).unwrap_or(0),
                "nanoHullMax": g.get("maxNanoHull").and_then(Value::as_i64).unwrap_or(0),
            }),
        ));
    }
    if g.get("shieldMax").and_then(Value::as_i64).unwrap_or(0) != s.shield_max {
        let shield = g.get("shield").and_then(num).unwrap_or(0.0) as i64;
        let shield = shield.min(s.shield_max);
        g.insert("shield".into(), json!(shield));
        g.insert("shieldMax".into(), json!(s.shield_max));
        msgs.push((
            "AttributeShieldUpdateCommand".to_string(),
            json!({"shieldNow": shield, "shieldMax": s.shield_max}),
        ));
    }
    p.d["shield_absorb"] = json_num(s.absorb);
    // cargo: the ship's own + the skills' + Premium, then the cargo CPUs, the P.E.T.'s protocol and the panel
    let mods = mods(items, modules, skills, settings, p, rng, now, cal);
    let base = ship_row(items, p, None)["cargo"].as_i64().unwrap_or(0)
        + mods.get("cargo_absolute").and_then(num).unwrap_or(0.0) as i64;
    // `Profile.premium` is True for every player in OpenOrbit (single-player rule)
    let base = if base != 0 {
        base + PREMIUM_CARGO
    } else {
        base
    };
    if base != 0 {
        let cargo = (base as f64
            * (1.0 + mods.get("cargo_space").and_then(num).unwrap_or(0.0))
            * crate::extras::cargo_factor(items, p)
            * settings.multiplier("cargo", None)) as i64;
        if g.get("cargoSpaceMax").and_then(Value::as_i64).unwrap_or(0) != cargo {
            g.insert("cargoSpaceMax".into(), json!(cargo));
            p.d["ship"] = Value::Object(g.clone());
            p.sync_cargo(settings);
            g = p.d["ship"].as_object().cloned().unwrap_or_default();
            msgs.push((
                "UpdateCargoSpaceCommand".to_string(),
                json!({"cargoSpaceMax": cargo}),
            ));
        }
    }
    p.d["ship"] = Value::Object(g.clone());
    let (name, f) = module_update(items, modules, p);
    if p.d.get("module_icons") != Some(&f) {
        p.d["module_icons"] = f.clone();
        msgs.push((name, f));
    }
    let stage = extension_stage(items, modules, p);
    if p.d
        .get("expansion_stage")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        != stage
    {
        p.d["expansion_stage"] = json!(stage);
        msgs.push((
            "ShipExtensionsCommand".to_string(),
            json!({"userId": p.user_id().unwrap_or(0), "extensionStage": stage}),
        ));
    }
    p.mark_dirty();
    msgs
}

/// The Premium's extra cargo (`PREMIUM_CARGO`).
pub const PREMIUM_CARGO: i64 = 500;

/// The values `stats` returns.
pub struct Stats {
    pub display: Option<i64>,
    pub speed: Option<i64>,
    pub shield_max: i64,
    pub absorb: f64,
    pub lasers: i64,
    pub speed_gens: i64,
    pub shield_gens: i64,
    pub hp_max: Option<i64>,
}

/// `stats`: the displayed speed, the in-game speed, the shield and its absorption, the lasers, the generators.
#[allow(clippy::too_many_arguments)]
pub fn stats(
    items: &ItemData,
    modules: &ShipModules,
    skills: &SkillTree,
    settings: &Settings,
    p: &mut Profile,
    rng: &mut Random,
    sid: Option<&str>,
    now: f64,
    cal: Option<&EventCalendar>,
) -> Stats {
    // the profile keeps the active ship as a text id
    let active = sid.is_none_or(|s| lo_save::hangar::py_str(&p.d["active_ship"]) == s);
    let eq: Value = if active {
        p.d.get("equipment").cloned().unwrap_or(json!({}))
    } else {
        let mut m = Map::new();
        for (slot, loots) in p.loadout(sid, None) {
            m.insert(slot.to_string(), json!(loots));
        }
        Value::Object(m)
    };
    let gens: Vec<String> = eq
        .get("generators")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let row = ship_row(items, p, sid);
    let diff = num(&items.e["speed_diff"]).unwrap_or(0.0);
    let mut display = None;
    let mut speed = None;
    if truthy(&row) {
        let base = num(&row["base_speed"]).unwrap_or(0.0);
        let sp: f64 = gens
            .iter()
            .filter_map(|g| items.e["speed_generators"].get(g.as_str()))
            .filter_map(|g| g.get("speed"))
            .filter_map(num)
            .sum();
        display = Some((base + sp) as i64);
        speed = Some((base + sp - diff) as i64);
    }
    let form = mods(items, modules, skills, settings, p, rng, now, cal);
    let lab = if active { lab_bonus(items, p, 2) } else { 0.0 };
    if truthy(&row) {
        let mut d = (display.unwrap_or(0) as f64
            + form.get("speed_absolute").and_then(num).unwrap_or(0.0))
            * (1.0 + form.get("speed").and_then(num).unwrap_or(0.0))
            * (1.0 + lab)
            * settings.multiplier("ship_speed", None);
        d = (d as i64) as f64;
        if let Some(floor) = form.get("floor_speed").and_then(num) {
            d = d.max((floor as i64) as f64);
        }
        if let Some(fixed) = form.get("fixed_speed").and_then(num) {
            d = (fixed as i64) as f64;
        }
        if let Some(max) = form.get("max_speed").and_then(num) {
            d = d.min((max as i64) as f64);
        }
        display = Some(d as i64);
        speed = Some(((d - diff) as i64).max(0));
    }
    let shield_table = &items.e["shield_generators"];
    let glv: Vec<i64> = if active {
        p.d.get("equipment_level")
            .and_then(|e| e.get("generators"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect()
    } else {
        p.loadout_levels(sid, None)
            .get("generators")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect()
    };
    let mut shields: Vec<(f64, f64)> = gens
        .iter()
        .enumerate()
        .filter(|(_, g)| shield_table.get(g.as_str()).is_some())
        .map(|(i, g)| {
            let lv = glv.get(i).copied().unwrap_or(0);
            (
                num(&shield_table[g.as_str()]["shield"]).unwrap_or(0.0)
                    * upgrades::factor(items, g, lv, upgrades::SHIELD),
                num(&shield_table[g.as_str()]["absorb"]).unwrap_or(0.0),
            )
        })
        .collect();
    let ship_gens = shields.len() as i64;
    let drones = p.drone_loadout(sid, None);
    let dlevels = p.drone_levels(sid, None);
    let levels = items.e["drone_levels"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let cid = p.ship(sid)["active_config"].clone();
    for ((x, loots), (dloot, dup, ilv)) in drones.iter().zip(dlevels.iter()) {
        let didx = (x["level"].as_i64().unwrap_or(1).max(1) - 1) as usize;
        let design = p
            .drone_design_in(x, "design", Some(&lo_save::hangar::py_str(&cid)), sid)
            .unwrap_or_default();
        let mut bonus = 1.0
            + levels
                .get(didx)
                .and_then(|l| l.get("shield"))
                .and_then(num)
                .unwrap_or(0.0);
        bonus += num(&items.e["drone_designs"][design.as_str()]["drone_shield"]).unwrap_or(0.0);
        bonus *= upgrades::factor(items, dloot, *dup, upgrades::DRONE_SHIELD);
        for (j, g) in loots.iter().enumerate() {
            if shield_table.get(g.as_str()).is_some() {
                let ilv = ilv.get(j).copied().unwrap_or(0);
                shields.push((
                    num(&shield_table[g.as_str()]["shield"]).unwrap_or(0.0)
                        * bonus
                        * upgrades::factor(items, g, ilv, upgrades::SHIELD),
                    num(&shield_table[g.as_str()]["absorb"]).unwrap_or(0.0),
                ));
            }
        }
    }
    let total: f64 = shields.iter().map(|(k, _)| k).sum();
    let mut absorb = if total > 0.0 {
        shields.iter().map(|(k, e)| k * e).sum::<f64>() / total
    } else {
        0.8
    };
    absorb = (absorb + form.get("absorb").and_then(num).unwrap_or(0.0)).clamp(0.0, 1.0);
    let hp = num(&row["hp"]);
    let shield_lab = if active { lab_bonus(items, p, 3) } else { 0.0 };
    let total = total * (1.0 + shield_lab);
    let shield_max = I32.min(
        (total
            * (1.0 + form.get("shield").and_then(num).unwrap_or(0.0))
            * settings.multiplier("ship_shield", None)) as i64,
    );
    let mut hp_max = hp.map(|hp| {
        1.max(
            (hp * (1.0 + form.get("hp").and_then(num).unwrap_or(0.0))
                * settings.multiplier("ship_hp", None)
                + form.get("hp_flat").and_then(num).unwrap_or(0.0)) as i64,
        )
    });
    if let Some(h) = hp_max
        && active
    {
        let m = form.get("hp_multiplier").and_then(num).unwrap_or(1.0);
        hp_max = Some(1.max((h as f64 * m) as i64));
    }
    Stats {
        display,
        speed,
        shield_max,
        absorb,
        lasers: eq
            .get("laser")
            .and_then(Value::as_array)
            .map_or(0, |a| a.len() as i64),
        speed_gens: gens
            .iter()
            .filter(|g| items.e["speed_generators"].get(g.as_str()).is_some())
            .count() as i64,
        shield_gens: ship_gens,
        hp_max,
    }
}
