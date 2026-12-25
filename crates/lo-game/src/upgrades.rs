//! Item upgrades (OpenOrbit's `upgrades.py`). Ported so far: the data helpers the shop's login counters and the hangar
//! rows read (`INGREDIENTS`, `max_level`, `item_level`, `factor`, `badge`, `drone_level`, `busy`, `bonus_hour`,
//! `NO_TRAITS`). The Assembly window's build/collect/skip and Disassembly come with the shop.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::items::ItemData;
use crate::ship_module::ShipModules;
use crate::shop::Shop;
use lo_core::pyrandom::Random;
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub const LASER: &str = "LASER_DAMAGE_UPGRADE";
pub const SHIELD: &str = "GENERATOR_SHIELD_UPGRADE";
pub const ROCKET: &str = "ROCKETLAUNCHER_DAMAGE_UPGRADE";
pub const DRONE_DAMAGE: &str = "DRONE_DAMAGE_UPGRADE";
pub const DRONE_SHIELD: &str = "DRONE_SHIELD_UPGRADE";

/// The hangar badge field per upgrade type (`BADGE`).
fn badge_field(kind: &str) -> Option<&'static str> {
    match kind {
        LASER | ROCKET => Some("damageUpgradeLevel"),
        SHIELD => Some("shieldUpgradeLevel"),
        "CANNON_DAMAGE_UPGRADE" => Some("cannonDamageUpgradeLevel"),
        "CANNON_DEF_UPGRADE" => Some("cannonDefUpgradeLevel"),
        "DRIVE_DAMAGE_UPGRADE" => Some("driveDamageUpgradeLevel"),
        "DRIVE_DEF_UPGRADE" => Some("driveDefUpgradeLevel"),
        _ => None,
    }
}

/// The items' upgrade classes (`UP` and `DIS` of `client_items.json`).
fn classes(items: &ItemData) -> impl Iterator<Item = &Value> + '_ {
    ["upgrades", "disassembly"]
        .into_iter()
        .flat_map(|group| items.client_items[group].as_object().into_iter().flatten())
        .map(|(_, recipe)| recipe)
}

/// The class an item upgrades under (`UP_OF`; the disassembly recipes are not upgrades).
fn class_of<'a>(items: &'a ItemData, loot: &str) -> Option<&'a Value> {
    items.client_items["upgrades"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, recipe)| recipe)
        .find(|c| {
            c["items"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|i| i.as_str() == Some(loot))
        })
}

/// Every material the upgrade and Disassembly recipes cost (`INGREDIENTS`).
pub fn ingredients(items: &ItemData) -> HashSet<String> {
    let mut out = HashSet::new();
    for recipe in classes(items) {
        for level in recipe["levels"].as_array().into_iter().flatten() {
            for key in ["cost", "jump_to"] {
                for (loot, _) in level
                    .get(key)
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                {
                    out.insert(loot.clone());
                }
            }
        }
    }
    out
}

/// Items that only have `type` and `class_name` in the client's data (`NO_TRAITS`).
pub fn no_traits(items: &ItemData) -> HashSet<String> {
    items.client_items["items"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, v)| {
            v.as_object()
                .is_some_and(|m| m.keys().all(|k| k == "type" || k == "class_name"))
        })
        .map(|(loot, _)| loot.clone())
        .collect()
}

/// `max_level(loot)`: the class's number of levels (0 when the item does not upgrade).
pub fn max_level(items: &ItemData, loot: &str) -> usize {
    class_of(items, loot)
        .and_then(|c| c["levels"].as_array().map(Vec::len))
        .unwrap_or(0)
}

/// `item_level(p, iid)`.
pub fn item_level(p: &Profile, iid: i64) -> i64 {
    p.d.get("upgrade_level")
        .and_then(|m| m.get(iid.to_string()))
        .and_then(num)
        .unwrap_or(0.0) as i64
}

/// `drone_level(x)`.
pub fn drone_level(x: &Value) -> i64 {
    x.get("upgrade").and_then(num).unwrap_or(0.0) as i64
}

/// `badge(loot, level)`: the hangar rows that show the level ("key,displayed level"), empty at level 0.
pub fn badge(items: &ItemData, loot: &str, level: i64) -> Vec<String> {
    if level == 0 {
        return Vec::new();
    }
    items.client_items["items"][loot]["upgrade"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| u["type"].as_str().and_then(badge_field))
        .map(|field| format!("{field},{}", level + 1))
        .collect()
}

/// `loot:n,loot:n` of a cost table.
pub(crate) fn pairs(d: &Value) -> String {
    d.as_object()
        .into_iter()
        .flatten()
        .map(|(l, n)| format!("{l}:{}", num(n).unwrap_or(0.0) as i64))
        .collect::<Vec<_>>()
        .join(",")
}

/// The highest level a class can be raised to (as the client shows it).
pub const MAX_SHOWN: i64 = 100;
/// The most an extra level's cost may grow by (`GROWTH_MAX`).
pub const GROWTH_MAX: f64 = 3.0;

/// `extra_rows`: the rows of the levels above the standard (the last level's materials and time x growth per extra level).
fn extra_rows(base: &[Value], max_level: i64, growth: f64) -> Vec<Value> {
    let Some(last) = base.last() else {
        return Vec::new();
    };
    let raised =
        |v: &Value, f: f64| (num(v).unwrap_or(0.0) * f).ceil().min(f64::from(i32::MAX)) as i64;
    (1..max_level - base.len() as i64)
        .map(|k| {
            let f = growth.powi(k as i32);
            let cost: serde_json::Map<String, Value> = last["cost"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(l, a)| (l.clone(), json!(raised(a, f))))
                .collect();
            json!({"level": base.len() as i64 + k, "duration_sec": raised(&last["duration_sec"], f),
                   "cost": cost, "jump_to": last.get("jump_to").cloned().unwrap_or(json!({}))})
        })
        .collect()
}

/// Applies the world's upgrade changes (World Editor > Assembly > Upgrades) to the client's item data -> the lines that tell the client
/// (`client_overrides`; the plugin's `UpgradeLevels.cs`). Clan Battle Station modules (`-cbs`) keep their levels.
pub(crate) fn apply_world(client: &mut Value, world: &Value) -> Vec<String> {
    let mut out = vec!["0|OOU|reset".to_string()];
    for (k, c) in client
        .get_mut("upgrades")
        .and_then(Value::as_object_mut)
        .into_iter()
        .flatten()
    {
        let Some(w) = world["classes"].get(k).filter(|_| !k.ends_with("-cbs")) else {
            continue;
        };
        let Some(levels) = c.get_mut("levels").and_then(Value::as_array_mut) else {
            continue;
        };
        let max = w.get("max_level").and_then(num).unwrap_or(0.0) as i64;
        if max <= levels.len() as i64 + 1 {
            continue;
        }
        let growth = w.get("growth").and_then(num).unwrap_or(1.0);
        let extra = extra_rows(levels, max.min(MAX_SHOWN), growth);
        for r in &extra {
            out.push(format!(
                "0|OOU|set|{k}|{}|{}|{}|{}",
                r["level"],
                r["duration_sec"],
                pairs(&r["cost"]),
                pairs(&r["jump_to"])
            ));
        }
        let raised = !extra.is_empty();
        levels.extend(extra);
        if raised {
            // the Upgrade window also stops at the item's own highest level: raised for the class's items
            let n = levels.len() + 1;
            let loots: Vec<&str> = c["items"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            out.push(format!("0|OOU|items|{n}|{}", loots.join(",")));
        }
    }
    let mut bonus: Vec<(&String, &String, &Value)> = world["bonus"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(l, v)| Some((l, v.as_object()?)))
        .flat_map(|(l, v)| v.iter().map(move |(kind, pct)| (l, kind, pct)))
        .collect();
    bonus.sort_by_key(|(l, kind, _)| (*l, *kind));
    for (loot, kind, pct) in bonus {
        let Some(pct) = num(pct) else { continue };
        let row = client["items"]
            .get_mut(loot)
            .and_then(|i| i.get_mut("upgrade"))
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .find(|u| u["type"].as_str() == Some(kind));
        if let Some(row) = row {
            row["percent"] = json!(pct);
            out.push(format!("0|OOU|bonus|{loot}|{kind}|{pct:?}"));
        }
    }
    out
}

/// `factor(loot, level, kind)`: 1 + level x percent (1 when the item has no bonus of that type).
pub fn factor(items: &ItemData, loot: &str, level: i64, kind: &str) -> f64 {
    if level == 0 {
        return 1.0;
    }
    items.client_items["items"][loot]["upgrade"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|u| u["type"].as_str() == Some(kind))
        .map(|u| 1.0 + level as f64 * u["percent"].as_f64().unwrap_or(0.0) / 100.0)
        .unwrap_or(1.0)
}

/// `busy(p, tid, drone)`: an upgrade (running or waiting to be collected) targets this item or drone.
pub fn busy(p: &Profile, tid: i64, drone: bool) -> bool {
    let suffix = format!("|{tid}");
    p.d.get("assembly")
        .and_then(|a| a.get("upgrade"))
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .any(|(k, _)| k.ends_with(&suffix) && k.contains("-drone") == drone)
}

/// `status(key, tid)`: the recipe row's state (`AssemblyRecipe{Build,ReadyToCollect,Available}StatusModule`).
pub fn status(p: &Profile, key: &str, tid: i64, now: f64) -> Value {
    use serde_json::json;
    let b =
        p.d.get("assembly")
            .and_then(|a| a.get("upgrade"))
            .and_then(|u| u.get(format!("{key}|{tid}")));
    if let Some(b) = b {
        let end = b.get("end_time").and_then(num).unwrap_or(0.0);
        let level = b.get("level").and_then(num).unwrap_or(0.0) as i64;
        if now < end {
            return json!({
                "_": "AssemblyRecipeBuildStatusModule", "buildAmount": level,
                "remainingTimeMillis": ((end - now) * 1000.0) as i64, "prevBuildCount": 0,
            });
        }
        return json!({
            "_": "AssemblyRecipeReadyToCollectStatusModule", "prevBuildCount": 0, "buildAmount": level,
        });
    }
    json!({"_": "AssemblyRecipeAvailableStatusModule", "currentBuildCount": 0, "isNew": false})
}

/// `update(key, tid)`: the recipe row the client redraws.
pub fn update(p: &Profile, key: &str, tid: i64, now: f64) -> crate::bundles::Msg {
    (
        "AssemblyRecipeStatusUpdateCommand".to_string(),
        serde_json::json!({"targetItemId": tid, "status": status(p, key, tid, now), "lootId": key}),
    )
}

/// `disassemble`: `DisassemblyRequest {recipeLootId, itemId}`. An upgraded, unequipped item is taken apart; the fee of its
/// level is paid and the negative amounts (materials) come back. The success path needs the inventory updates, the reward
/// and the Xeno Resonator's recycle: it is left unanswered for now (no item can reach a level yet, the Upgrade tab is not ported).
#[allow(clippy::too_many_arguments)]
pub fn disassemble(
    items: &ItemData,
    settings: &lo_core::settings::Settings,
    p: &mut Profile,
    after: &mut AfterDisassembly<'_>,
    f: &Value,
    now: f64,
    log: &dyn Fn(&str),
) -> Vec<Msg> {
    let key = f
        .get("recipeLootId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let iid = f.get("itemId").and_then(num).unwrap_or(0.0) as i64;
    let known = items.client_items["disassembly"].get(&key);
    let loot = p.d["items"]
        .get(iid.to_string())
        .and_then(Value::as_str)
        .map(str::to_string);
    let in_class = known.is_some_and(|dis| {
        loot.as_deref().is_some_and(|l| {
            dis["items"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|x| x.as_str() == Some(l))
        })
    });
    if !in_class {
        // the fork logs the miss even for a class it does not know; only a known class gets the row back
        log(&format!("   no Disassembly: {key} item {iid}"));
        return if known.is_some() {
            vec![update(p, &key, iid, now)]
        } else {
            Vec::new()
        };
    }
    let dis = known.unwrap_or(&Value::Null);
    let loot = loot.unwrap_or_default();
    if busy(p, iid, false) {
        log(&format!("   no Disassembly: item {iid} is being upgraded"));
        return vec![update(p, &key, iid, now)];
    }
    if p.equipped_ids().contains(&iid) {
        let (n, m) = items.legacy("0|A|STM|msg_cannot_disassemble_equipped_item");
        return vec![(n.to_string(), m), update(p, &key, iid, now)];
    }
    let lv = item_level(p, iid);
    let row = dis["levels"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r.get("level").and_then(num) == Some(lv as f64));
    let Some(row) = row else {
        log(&format!(
            "   Disassembly: {loot} level {lv} cannot be disassembled"
        ));
        return vec![update(p, &key, iid, now)];
    };
    // the fee (positive amounts) and what comes back (negative ones), in the row's order
    type Costs = Vec<(String, i64)>;
    let (fee, back): (Costs, Costs) = if settings.switch("assembly_free") {
        (Vec::new(), Vec::new())
    } else {
        row.get("cost")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .fold((Vec::new(), Vec::new()), |(mut f, mut b), (l, a)| {
                let n = a.as_i64().unwrap_or(0);
                if n > 0 {
                    f.push((l.clone(), n));
                } else if n < 0 {
                    b.push((l.clone(), -n));
                }
                (f, b)
            })
    };
    let fee_map: std::collections::BTreeMap<String, i64> = fee.iter().cloned().collect();
    if !crate::inventory::missing(items, p, &fee_map).is_empty() {
        log(&format!(
            "   Disassembly: not enough for the fee {}",
            py_dict(&fee)
        ));
        return vec![update(p, &key, iid, now)];
    }
    crate::inventory::spend(items, p, &fee, "buy_SPECIAL", &key);
    if let Some(o) = p.d["items"].as_object_mut() {
        o.shift_remove(&iid.to_string());
    }
    if let Some(o) = p.d.get_mut("upgrade_level").and_then(Value::as_object_mut) {
        o.shift_remove(&iid.to_string());
    }
    if let Some(o) = p.d.get_mut("item_level").and_then(Value::as_object_mut) {
        o.shift_remove(&iid.to_string());
    }
    p.mark_dirty();
    let loots: Vec<String> = fee.iter().map(|(l, _)| l.clone()).collect();
    let mut msgs = after(p, &loots, &[iid], &back);
    log(&format!(
        "   Disassembly: {loot} (level {lv}) disassembled, fee {}, back {}",
        py_dict(&fee),
        py_dict(&back)
    ));
    crate::ranks::note(p, "disassembled_item", &loot, lv, Some(now));
    msgs.push(update(p, &key, iid, now));
    msgs
}

/// What the session does after a disassembly: the inventory updates, then the refunded materials.
pub type AfterDisassembly<'a> =
    dyn FnMut(&mut Profile, &[String], &[i64], &[(String, i64)]) -> Vec<Msg> + 'a;

// ---------------------------------------------------------------- the Upgrade tab (upgrades.py)

const OLD_FIRST: i64 = 3905;
const OLD_INCREASE: i64 = 435;

fn old_ratio(class: &str) -> f64 {
    match class {
        "upgrade_upgrade-class0" | "upgrade_upgrade-class0-drone" => 0.25,
        "upgrade_upgrade-class3-cbs" => 268_500.0 / 104_250.0,
        "upgrade_upgrade-class4-cbs" => 402_750.0 / 104_250.0,
        _ => 1.0,
    }
}

/// Python's `round()` to an integer (half to even).
pub(crate) fn round_half_even(x: f64) -> i64 {
    let f = x.floor();
    let d = x - f;
    if (d - 0.5).abs() < 1e-9 {
        if (f as i64) % 2 == 0 {
            f as i64
        } else {
            f as i64 + 1
        }
    } else {
        x.round() as i64
    }
}

/// The upgrade class an item belongs to (`UP_OF`).
pub fn up_class(items: &ItemData, loot: &str) -> Option<String> {
    items.client_items["upgrades"]
        .as_object()
        .into_iter()
        .flatten()
        .find(|(_, c)| {
            c["items"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|i| i.as_str() == Some(loot))
        })
        .map(|(k, _)| k.clone())
}

/// `row_cost`: the cost of row i of a class (the old system: uridium only).
pub fn row_cost(
    items: &ItemData,
    settings: &lo_core::settings::Settings,
    key: &str,
    i: usize,
) -> Vec<(String, i64)> {
    if settings.switch("legacy_upgrade") {
        let m = settings.multiplier("legacy_upgrade_price", None);
        let n = round_half_even((OLD_FIRST + OLD_INCREASE * i as i64) as f64 * old_ratio(key) * m);
        return if n > 0 {
            vec![("currency_uridium".to_string(), n)]
        } else {
            Vec::new()
        };
    }
    items.client_items["upgrades"][key]["levels"][i]["cost"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(l, a)| {
            let n = a.as_i64().unwrap_or(0);
            (n > 0).then(|| (l.clone(), n))
        })
        .collect()
}

/// Python's dict of a list of pairs, in order.
fn py_dict(v: &[(String, i64)]) -> String {
    format!(
        "{{{}}}",
        v.iter()
            .map(|(l, n)| format!("'{l}': {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn upgrade_state(p: &mut Profile) -> &mut Map<String, Value> {
    if !p.d["assembly"].is_object() {
        p.d["assembly"] = json!({});
    }
    let a = p.d["assembly"].as_object_mut().expect("assembly");
    if !a.get("upgrade").is_some_and(Value::is_object) {
        a.insert("upgrade".into(), json!({}));
    }
    a["upgrade"].as_object_mut().expect("upgrade")
}

/// `target`: ('item', loot, iid) or ('drone', loot, uid).
fn target(shop: &Shop, p: &Profile, key: &str, tid: i64) -> Option<(&'static str, String, i64)> {
    if let Some(loot) = p.d["items"].get(tid.to_string()).and_then(Value::as_str) {
        return Some(("item", loot.to_string(), tid));
    }
    if key.contains("-drone") {
        let x = p.d["drones"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|x| x["uid"].as_i64() == Some(tid))?;
        return Some(("drone", x["lootId"].as_str().unwrap_or("").to_string(), tid));
    }
    // a Clan Battle Station module that is not fitted
    let cbs = shop.cbs.as_ref().filter(|_| key.contains("-cbs"))?;
    let (_, m) = cbs.spare(p).into_iter().find(|(i, _)| *i == tid)?;
    Some(("module", m["loot"].as_str().unwrap_or("").to_string(), tid))
}

fn level_of(p: &Profile, kind: &str, iid: i64) -> i64 {
    if kind == "module" {
        let level = &p.d["cbs"]["modules"][iid.to_string()]["level"];
        return level.as_f64().unwrap_or(0.0) as i64;
    }
    if kind == "drone" {
        p.d["drones"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|x| x["uid"].as_i64() == Some(iid))
            .map(drone_level)
            .unwrap_or(0)
    } else {
        item_level(p, iid)
    }
}

fn set_level(shop: &Shop, p: &mut Profile, kind: &str, iid: i64, n: i64) {
    if kind == "module" {
        if let Some(cbs) = &shop.cbs {
            cbs.upgrade(&mut p.d["cbs"]["modules"][iid.to_string()], n);
        }
    } else if kind == "drone" {
        if let Some(x) = p.d["drones"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .find(|x| x["uid"].as_i64() == Some(iid))
        {
            x["upgrade"] = json!(n);
        }
    } else {
        if !p.d["upgrade_level"].is_object() {
            p.d["upgrade_level"] = json!({});
        }
        p.d["upgrade_level"][iid.to_string()] = json!(n);
    }
    p.mark_dirty();
}

/// `cost(key, cur, n)`: the materials and the time of n levels from `cur`.
#[allow(clippy::too_many_arguments)]
fn cost(
    items: &ItemData,
    settings: &lo_core::settings::Settings,
    shop: &Shop,
    p: &Profile,
    cal: &EventCalendar,
    key: &str,
    cur: i64,
    n: i64,
    now: f64,
) -> (Vec<(String, i64)>, i64) {
    let mut need: Vec<(String, i64)> = Vec::new();
    let mut secs = 0;
    for i in cur..cur + n {
        let i = i as usize;
        secs += items.client_items["upgrades"][key]["levels"][i]["duration_sec"]
            .as_i64()
            .unwrap_or(0);
        for (l, a) in row_cost(items, settings, key, i) {
            match need.iter_mut().find(|(k, _)| *k == l) {
                Some((_, v)) => *v += a,
                None => need.push((l, a)),
            }
        }
    }
    let pct =
        round_half_even((self::bonus_hour(cal, items, now) + shop.discount(items, p, now)) * 100.0);
    if pct > 0
        && let Some((_, v)) = need.iter_mut().find(|(l, _)| l == "currency_uridium")
    {
        *v = *v * (100 - pct).max(0) / 100;
    }
    if settings.switch("assembly_free") {
        need.clear();
    }
    let secs = settings.duration(secs, Some("upgrade"));
    (need, secs)
}

/// `spent`: the materials spent on the item's upgrades.
pub(crate) fn spent(
    items: &ItemData,
    settings: &lo_core::settings::Settings,
    p: &Profile,
    iid: i64,
) -> Vec<(String, i64)> {
    let Some(loot) = p.d["items"].get(iid.to_string()).and_then(Value::as_str) else {
        return Vec::new();
    };
    let Some(k) = up_class(items, loot) else {
        return Vec::new();
    };
    let lv = item_level(p, iid);
    let rec = p.d.get("upgrade_paid").and_then(|m| m.get(iid.to_string()));
    let (mut out, start): (Vec<(String, i64)>, i64) = match rec {
        Some(r) if r["levels"].as_i64().unwrap_or(0) <= lv => (
            r["cost"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(l, a)| Some((l.clone(), a.as_i64()?)))
                .collect(),
            r["levels"].as_i64().unwrap_or(0),
        ),
        _ => (Vec::new(), 0),
    };
    for i in start..lv {
        for (l, a) in row_cost(items, settings, &k, i as usize) {
            match out.iter_mut().find(|(k2, _)| *k2 == l) {
                Some((_, v)) => *v += a,
                None => out.push((l, a)),
            }
        }
    }
    out
}

/// `item_msgs`: the inventory/hangar rows and the ship's values when the item is fitted (the particle locks are not ported).
#[allow(clippy::too_many_arguments)]
fn item_msgs(
    shop: &Shop,
    items: &ItemData,
    modules: &ShipModules,
    skills: &crate::skill_tree::SkillTree,
    settings: &lo_core::settings::Settings,
    cal: Option<&EventCalendar>,
    p: &mut Profile,
    rng: &mut Random,
    kind: &str,
    loot: &str,
    iid: i64,
    now: f64,
) -> Vec<Msg> {
    p.sync_equipment();
    if kind == "drone" {
        let x = p.d["drones"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|x| x["uid"].as_i64() == Some(iid))
            .cloned()
            .unwrap_or(Value::Null);
        let mut out = vec![shop.drone_item(p, &x)];
        if let Some(eq) = shop.equipment_cmd(items, modules, p, None) {
            out.push(eq);
        }
        out.extend(crate::stats::apply_stats(
            items, modules, skills, settings, p, rng, now, cal,
        ));
        return out;
    }
    if kind == "module" {
        return Vec::new();
    }
    let hm = p.hangar_map();
    let hangar = hm.get(&iid).copied().unwrap_or(0);
    let mut out = vec![
        shop.inv_item(p, iid, loot, 1, hangar, None),
        Shop::pack(vec![
            shop.hangar_item(items, modules, p, rng, iid, loot, 1, hangar, None),
        ]),
    ];
    if hm.contains_key(&iid) {
        if let Some(eq) = shop.equipment_cmd(items, modules, p, None) {
            out.push(eq);
        }
        out.extend(crate::stats::apply_stats(
            items, modules, skills, settings, p, rng, now, cal,
        ));
    }
    out
}

/// `build`: `AssemblyBuildRequest` with an `upgrade_` recipe.
#[allow(clippy::too_many_arguments)]
pub fn build(
    shop: &Shop,
    items: &ItemData,
    settings: &lo_core::settings::Settings,
    cal: &EventCalendar,
    p: &mut Profile,
    rng: &mut Random,
    updates: &crate::assembly::Updates<'_>,
    f: &Value,
    now: f64,
    log: &dyn Fn(&str),
) -> Option<Vec<Msg>> {
    let key = f.get("recipeLootId").and_then(Value::as_str).unwrap_or("");
    items.client_items["upgrades"].get(key)?;
    let tid = f.get("targetItemId").and_then(num).unwrap_or(0.0) as i64;
    let t = target(shop, p, key, tid);
    let in_class = t.as_ref().is_some_and(|(_, loot, _)| {
        items.client_items["upgrades"][key]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|i| i.as_str() == Some(loot.as_str()))
    });
    if !in_class {
        log(&format!("   no upgrade: {key} target {tid}"));
        return Some(vec![update(p, key, tid, now)]);
    }
    let (kind, loot, iid) = t.unwrap();
    if upgrade_state(p).contains_key(&format!("{key}|{tid}")) {
        return Some(vec![update(p, key, tid, now)]);
    }
    let cur = level_of(p, kind, iid);
    let rows = items.client_items["upgrades"][key]["levels"]
        .as_array()
        .map_or(0, Vec::len) as i64;
    if cur >= rows {
        log(&format!("   upgrade: {loot} is at the top level"));
        return Some(vec![update(p, key, tid, now)]);
    }
    let amount = f.get("amount").and_then(num).map(|a| a as i64);
    let target_level = amount.unwrap_or(cur + 1).min(rows);
    let n = target_level - cur;
    if n < 1 {
        log(&format!(
            "   upgrade: target level {target_level} is not greater than the current ({cur}) ({loot})"
        ));
        return Some(vec![update(p, key, tid, now)]);
    }
    let (need, secs) = cost(items, settings, shop, p, cal, key, cur, n, now);
    let miss: Vec<(String, i64)> = need
        .iter()
        .filter_map(|(l, a)| {
            let have = crate::inventory::count(items, p, l);
            (have < *a).then(|| (l.clone(), *a - have))
        })
        .collect();
    if !miss.is_empty() {
        log(&format!(
            "   upgrade: not enough materials {loot} (missing {})",
            py_dict(&miss)
        ));
        return Some(vec![update(p, key, tid, now)]);
    }
    let removed = crate::inventory::spend(items, p, &need, "buy_SPECIAL", key).unwrap_or_default();
    let mut paid: Vec<(String, i64)> = Vec::new();
    for i in cur..cur + n {
        for (l, a) in row_cost(items, settings, key, i as usize) {
            match paid.iter_mut().find(|(k, _)| *k == l) {
                Some((_, v)) => *v += a,
                None => paid.push((l, a)),
            }
        }
    }
    {
        let st = upgrade_state(p);
        let mut paid_m = Map::new();
        for (l, a) in &paid {
            paid_m.insert(l.clone(), json!(a));
        }
        st.insert(
            format!("{key}|{tid}"),
            json!({"count": n, "end_time": now + secs as f64, "target": tid, "level": cur + n, "paid": paid_m}),
        );
        p.mark_dirty();
    }
    log(&format!(
        "   upgrade started: {loot} {cur} -> {} ({secs} s, {})",
        cur + n,
        py_dict(&need)
    ));
    let loots: Vec<String> = need.iter().map(|(l, _)| l.clone()).collect();
    let mut msgs = updates(p, rng, &loots, &removed);
    msgs.push(update(p, key, tid, now));
    let _ = item_msgs; // used on collect
    Some(msgs)
}

/// `collect`: an upgrade whose time is up.
#[allow(clippy::too_many_arguments)]
pub fn collect(
    shop: &Shop,
    items: &ItemData,
    modules: &ShipModules,
    skills: &crate::skill_tree::SkillTree,
    settings: &lo_core::settings::Settings,
    cal: &EventCalendar,
    p: &mut Profile,
    rng: &mut Random,
    f: &Value,
    now: f64,
    log: &dyn Fn(&str),
) -> Option<Vec<Msg>> {
    let key = f
        .get("recipeLootId")
        .or_else(|| f.get("lootId"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    items.client_items["upgrades"].get(&key)?;
    let tid = f
        .get("targetItemId")
        .or_else(|| f.get("targetId"))
        .and_then(num)
        .unwrap_or(0.0) as i64;
    let b = upgrade_state(p).get(&format!("{key}|{tid}")).cloned();
    let Some(b) = b.filter(|b| now >= b["end_time"].as_f64().unwrap_or(0.0)) else {
        return Some(vec![update(p, &key, tid, now)]);
    };
    upgrade_state(p).shift_remove(&format!("{key}|{tid}"));
    p.mark_dirty();
    let Some((kind, loot, iid)) = target(shop, p, &key, tid) else {
        return Some(vec![update(p, &key, tid, now)]);
    };
    let level = b["level"].as_i64().unwrap_or(0);
    if kind == "item" && b.get("paid").is_some() {
        let before = spent(items, settings, p, iid);
        let mut merged: Vec<(String, i64)> = before.clone();
        for (l, a) in b["paid"].as_object().into_iter().flatten() {
            let n = a.as_i64().unwrap_or(0);
            match merged.iter_mut().find(|(k, _)| *k == *l) {
                Some((_, v)) => *v += n,
                None => merged.push((l.clone(), n)),
            }
        }
        let mut cost_m = Map::new();
        for (l, a) in &merged {
            cost_m.insert(l.clone(), json!(a));
        }
        if !p.d["upgrade_paid"].is_object() {
            p.d["upgrade_paid"] = json!({});
        }
        p.d["upgrade_paid"][iid.to_string()] = json!({"levels": level, "cost": cost_m});
    }
    set_level(shop, p, kind, iid, level);
    p.ach("upgrade", json!({"item": loot, "level": level}));
    crate::ranks::note(p, "upgraded_item", &loot, level, Some(now));
    log(&format!("   upgrade finished: {loot} level {level}"));
    let mut msgs = item_msgs(
        shop,
        items,
        modules,
        skills,
        settings,
        Some(cal),
        p,
        rng,
        kind,
        &loot,
        iid,
        now,
    );
    msgs.push(update(p, &key, tid, now));
    Some(msgs)
}

/// `skip`: the remaining time bought with the rows' skip materials.
#[allow(clippy::too_many_arguments)]
pub fn skip(
    items: &ItemData,
    settings: &lo_core::settings::Settings,
    p: &mut Profile,
    rng: &mut Random,
    updates: &crate::assembly::Updates<'_>,
    f: &Value,
    now: f64,
    log: &dyn Fn(&str),
) -> Option<Vec<Msg>> {
    let key = f.get("recipeLootId").and_then(Value::as_str).unwrap_or("");
    items.client_items["upgrades"].get(key)?;
    let tid = f.get("targetItemId").and_then(num).unwrap_or(0.0) as i64;
    let b = upgrade_state(p).get(&format!("{key}|{tid}")).cloned();
    let Some(b) = b.filter(|b| now < b["end_time"].as_f64().unwrap_or(0.0)) else {
        return Some(vec![update(p, key, tid, now)]);
    };
    let level = b["level"].as_i64().unwrap_or(0);
    let count = b["count"].as_i64().unwrap_or(0);
    let end = b["end_time"].as_f64().unwrap_or(0.0);
    let mut total = 0;
    let mut need: Vec<(String, i64)> = Vec::new();
    for i in (level - count)..level {
        let row = &items.client_items["upgrades"][key]["levels"][i as usize];
        total += row["duration_sec"].as_i64().unwrap_or(0);
        for (l, a) in row["jump_to"].as_object().into_iter().flatten() {
            let n = a.as_i64().unwrap_or(0);
            match need.iter_mut().find(|(k, _)| *k == *l) {
                Some((_, v)) => *v += n,
                None => need.push((l.clone(), n)),
            }
        }
    }
    let total = settings.duration(total, Some("upgrade")).max(1);
    let frac = ((end - now) / total as f64).clamp(0.0, 1.0);
    let need: Vec<(String, i64)> = if settings.switch("assembly_free") {
        Vec::new()
    } else {
        need.into_iter()
            .map(|(l, a)| (l, ((a as f64) * frac + 0.5) as i64))
            .map(|(l, n)| (l, n.max(1)))
            .collect()
    };
    let miss: Vec<(String, i64)> = need
        .iter()
        .filter_map(|(l, a)| {
            let have = crate::inventory::count(items, p, l);
            (have < *a).then(|| (l.clone(), *a - have))
        })
        .collect();
    if !miss.is_empty() {
        log(&format!(
            "   upgrade could not be skipped: {key} missing {}",
            py_dict(&miss)
        ));
        return Some(vec![update(p, key, tid, now)]);
    }
    let removed = crate::inventory::spend(items, p, &need, "buy_SPECIAL", key).unwrap_or_default();
    if let Some(b) = upgrade_state(p)
        .get_mut(&format!("{key}|{tid}"))
        .and_then(Value::as_object_mut)
    {
        b.insert("end_time".into(), json!(now));
    }
    p.mark_dirty();
    log(&format!(
        "   upgrade skipped: {key} target {tid} ({})",
        py_dict(&need)
    ));
    let loots: Vec<String> = need.iter().map(|(l, _)| l.clone()).collect();
    let mut msgs = updates(p, rng, &loots, &removed);
    msgs.push(update(p, key, tid, now));
    Some(msgs)
}

/// `bonus_hour(now)`: the uridium discount while Upgrade Hour runs.
pub fn bonus_hour(cal: &EventCalendar, items: &ItemData, now: f64) -> f64 {
    if cal.is_active("upgrade_hour", now) {
        items.e["upgrade_hour"]["discount"].as_f64().unwrap_or(0.0)
    } else {
        0.0
    }
}

/// `recipes`: the login list's upgrade and Disassembly rows (each class once, then the running/ready upgrades with their
/// targets, in the profile's sorted `assembly.upgrade` order).
pub fn recipes(p: &Profile, items: &ItemData, now: f64) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for group in ["upgrades", "disassembly"] {
        for (key, _) in items.client_items[group].as_object().into_iter().flatten() {
            out.push(json!({
                "_": "AssemblyRecipeModule",
                "recipeLootId": key,
                "targetItemId": 0,
                "type": {"_": "AssemblyRecipeRegularTypeModule"},
                "status": status(p, key, 0, now),
            }));
        }
    }
    let mut keys: Vec<String> =
        p.d.get("assembly")
            .and_then(|a| a.get("upgrade"))
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
    keys.sort();
    for key_type in keys {
        let Some((key, target)) = key_type.rsplit_once('|') else {
            continue;
        };
        let tid = target.parse::<i64>().unwrap_or(0);
        out.push(json!({
            "_": "AssemblyRecipeModule",
            "recipeLootId": key,
            "targetItemId": tid,
            "type": {"_": "AssemblyRecipeRegularTypeModule"},
            "status": status(p, key, tid, now),
        }));
    }
    out
}
