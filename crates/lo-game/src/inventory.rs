//! The player's items by lootId in one interface (OpenOrbit's `inventory.py`): what the shop's login counters and the
//! Assembly windows read. Ported so far: the counts (`count`, `client_count`, `free_items`, `spare_ships`), the
//! client-side filter and `missing`; `spend` (the purchases) comes with the shop.

use crate::bundles::Msg;
use crate::items::ItemData;
use crate::ship_module::ShipModules;
use crate::shop::Shop;
use crate::templates::{Ctx, MenuState};
use lo_core::pyrandom::Random;
use lo_core::settings::truthy;
use lo_save::Profile;
use lo_save::hangar::{num, py_str};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

/// `currency_credits` / `currency_uridium` -> the pilot field (`CURRENCY`).
const CURRENCY: [(&str, &str); 2] = [
    ("currency_credits", "credits"),
    ("currency_uridium", "uridium"),
];
const ITEM_PREFIXES: [&str; 3] = ["equipment_", "drone_", "pet_"];

/// `client_item_ok(loot)`: whether the item may go to the client's inventory (ores and ItemTypes without a stack limit
/// throw in the client's Assembly index).
pub fn client_item_ok(items: &ItemData, loot: &str) -> bool {
    if loot.starts_with("resource_ore_") {
        return false;
    }
    let c = items.client_items["items"].get(loot).filter(|v| truthy(v));
    if loot.starts_with("ship_")
        && let Some(c) = c
    {
        return ["slots", "selling", "equippable", "stack"]
            .iter()
            .any(|k| c.get(*k).is_some());
    }
    !c.is_some_and(|c| {
        loot.starts_with("resource_")
            && c.get("class_name").and_then(Value::as_str) == Some("ItemType")
            && c.get("stack").is_none()
    })
}

/// `client_filter(msgs)`: drops the inventory updates that would break the client's inventory.
pub fn client_filter(items: &ItemData, msgs: Vec<Msg>) -> Vec<Msg> {
    if !msgs.iter().any(|(n, _)| n == "InventoryItemUpdatedCommand") {
        return msgs;
    }
    msgs.into_iter()
        .filter(|(n, f)| {
            n != "InventoryItemUpdatedCommand"
                || f.get("item")
                    .and_then(|i| i.get("lootId"))
                    .and_then(Value::as_str)
                    .is_none_or(|loot| client_item_ok(items, loot))
        })
        .collect()
}

/// The Astral run's loan: (ship ids, item ids) that are not the player's to spend (`on_loan`).
fn on_loan(p: &Profile) -> (HashSet<String>, HashSet<i64>) {
    let run =
        p.d.get("pve")
            .and_then(|x| x.get("astral"))
            .and_then(|x| x.get("run"));
    let mut ships = HashSet::new();
    if let Some(sid) = run.and_then(|r| r.get("sid")).filter(|v| truthy(v)) {
        ships.insert(py_str(sid));
    }
    if run.and_then(|r| r.get("inside")).is_some_and(truthy)
        && let Some(active) = run
            .and_then(|r| r.get("backup"))
            .and_then(|b| b.get("active"))
            .filter(|v| !v.is_null())
    {
        ships.insert(py_str(active));
    }
    let mut items = HashSet::new();
    for key in ["items", "inventory"] {
        for v in run
            .and_then(|r| r.get(key))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(n) = num(v) {
                items.insert(n as i64);
            }
        }
    }
    (ships, items)
}

/// `free_items(p, loot)`: unequipped item instances not being upgraded or rented, lowest upgrade level first.
pub fn free_items(p: &Profile, loot: &str) -> Vec<i64> {
    let equipped = p.equipped_ids();
    let rented = on_loan(p).1;
    let levels = p.d.get("upgrade_level");
    let mut ids: Vec<i64> = p.d["items"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, l)| l.as_str() == Some(loot))
        .filter_map(|(i, _)| i.parse::<i64>().ok())
        .filter(|i| {
            !equipped.contains(i) && !rented.contains(i) && !crate::upgrades::busy(p, *i, false)
        })
        .collect();
    ids.sort_by_key(|i| {
        let lv = levels
            .and_then(|m| m.get(i.to_string()))
            .and_then(num)
            .unwrap_or(0.0);
        (lv as i64, *i)
    });
    ids
}

/// Ships of this type that can be spent: inactive, not rented or parked by an Astral run (`spare_ships`).
pub fn spare_ships(p: &Profile, loot: &str) -> Vec<String> {
    let loan = on_loan(p).0;
    let active = py_str(&p.d["active_ship"]);
    p.d["ships"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(sid, s)| {
            s.get("lootId").and_then(Value::as_str) == Some(loot)
                && sid.as_str() != active.as_str()
                && !loan.contains(*sid)
        })
        .map(|(sid, _)| sid.clone())
        .collect()
}

/// `count(p, loot)`: the amount the inventory holds of an item, by store.
pub fn count(items: &ItemData, p: &Profile, loot: &str) -> i64 {
    if let Some((_, field)) = CURRENCY.iter().find(|(k, _)| *k == loot) {
        return p.d["pilot"].get(*field).and_then(num).unwrap_or(0.0) as i64;
    }
    if let Some(t) = items.ores.get(loot) {
        return p.ore_count(*t) as i64;
    }
    if loot == "resource_logfile" {
        return p
            .d
            .get("gates")
            .and_then(|g| g.get("log_disk"))
            .and_then(num)
            .unwrap_or(0.0) as i64;
    }
    if loot.starts_with("ammunition_") {
        return p.ammo(loot) as i64;
    }
    if loot.starts_with("tech_") {
        return p
            .d
            .get("technology")
            .and_then(|t| t.get(loot))
            .and_then(num)
            .unwrap_or(0.0) as i64;
    }
    if ITEM_PREFIXES.iter().any(|pre| loot.starts_with(pre)) {
        return free_items(p, loot).len() as i64;
    }
    if loot.starts_with("ship_") {
        return spare_ships(p, loot).len() as i64;
    }
    p.resource(loot) as i64
}

/// `client_count(p, loot)`: the amount the client's Assembly counter shows (ships include the active one).
pub fn client_count(items: &ItemData, p: &Profile, loot: &str) -> i64 {
    if loot.starts_with("ship_") {
        return p.d["ships"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, s)| s.get("lootId").and_then(Value::as_str) == Some(loot))
            .count() as i64;
    }
    count(items, p, loot)
}

/// `missing(p, need)`: the shortfalls, including unspendable items (none are unspendable here).
pub fn missing(
    items: &ItemData,
    p: &Profile,
    need: &BTreeMap<String, i64>,
) -> BTreeMap<String, i64> {
    need.iter()
        .filter_map(|(loot, n)| {
            let have = count(items, p, loot);
            (have < *n).then_some((loot.clone(), *n - have))
        })
        .collect()
}

/// The records removed with an item instance (`ITEM_RECORDS`).
pub const ITEM_RECORDS: [&str; 7] = [
    "item_level",
    "upgrade_level",
    "upgrade_paid",
    "unstable",
    "particle",
    "qfc",
    "resonators",
];

fn forget(p: &mut Profile, iid: i64) {
    for k in ITEM_RECORDS {
        if let Some(m) = p.d.get_mut(k).and_then(Value::as_object_mut) {
            m.shift_remove(&iid.to_string());
        }
    }
}

/// `add_ores`: the rebuilt ore list (sorted, zeroes dropped) and the cargo space (`sync_cargo`).
fn add_ores(p: &mut Profile, ores: &[(i64, i64)]) {
    let mut cur: BTreeMap<i64, i64> = p.d["ores"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| Some((m["oreType"]["typeValue"].as_i64()?, m["count"].as_i64()?)))
        .collect();
    for (t, n) in ores {
        *cur.entry(*t).or_insert(0) += n;
    }
    let list: Vec<Value> = cur
        .iter()
        .filter(|(_, n)| **n > 0)
        .map(|(t, n)| {
            json!({"_": "OreCountModule", "oreType": {"_": "OreTypeModule", "typeValue": t}, "count": n})
        })
        .collect();
    p.d["ores"] = Value::Array(list);
    const CARGO_ORES: [i64; 9] = [0, 1, 2, 4, 5, 6, 7, 8, 28];
    let used: i64 = cur
        .iter()
        .filter(|(t, _)| CARGO_ORES.contains(t))
        .map(|(_, n)| *n)
        .sum();
    let max = p.d["ship"]
        .get("cargoSpaceMax")
        .and_then(num)
        .unwrap_or(0.0) as i64;
    if let Some(ship) = p.d["ship"].as_object_mut() {
        ship.insert("cargoSpace".into(), json!(0.max(max - used)));
    }
    p.mark_dirty();
}

fn use_ammo(p: &mut Profile, loot: &str, n: i64) {
    if let Some(d) = p.d.get_mut("ammunition").and_then(Value::as_object_mut) {
        let cur = d.get(loot).and_then(num).unwrap_or(0.0) as i64;
        d.insert(loot.to_string(), json!(cur - n));
    }
    p.mark_dirty();
}

/// `spend`: all together if all are present (`None` if one is short) -> the removed item ids.
pub fn spend(
    items: &ItemData,
    p: &mut Profile,
    need: &[(String, i64)],
    reason: &str,
    detail: &str,
) -> Option<Vec<i64>> {
    if need
        .iter()
        .any(|(loot, n)| *n > 0 && count(items, p, loot) < *n)
    {
        return None;
    }
    let mut removed = Vec::new();
    for (loot, n) in need {
        if *n <= 0 {
            continue;
        }
        p.ach("spend", json!({"loot": loot, "count": n}));
        if let Some((_, field)) = CURRENCY.iter().find(|(k, _)| *k == loot.as_str()) {
            crate::ranks::gain_currency(p, field, -*n, Some(reason), detail);
        } else if let Some(t) = items.ores.get(loot) {
            add_ores(p, &[(*t, -*n)]);
        } else if loot == "resource_logfile" {
            if let Some(g) = p.d.get_mut("gates").and_then(Value::as_object_mut) {
                let cur = g.get("log_disk").and_then(num).unwrap_or(0.0) as i64;
                g.insert("log_disk".into(), json!(cur - *n));
            }
            p.mark_dirty();
        } else if loot.starts_with("ammunition_") {
            use_ammo(p, loot, *n);
        } else if loot.starts_with("tech_") {
            if let Some(d) =
                p.d.as_object_mut()
                    .expect("profile")
                    .entry("technology")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
            {
                let cur = d.get(loot).and_then(num).unwrap_or(0.0) as i64;
                d.insert(loot.clone(), json!(0.max(cur - *n)));
            }
            p.mark_dirty();
        } else if loot.starts_with("ship_") {
            for sid in spare_ships(p, loot).into_iter().take(*n as usize) {
                if let Some(m) = p.d["ships"].as_object_mut() {
                    m.shift_remove(&sid);
                }
                p.mark_dirty();
            }
        } else if ITEM_PREFIXES.iter().any(|pre| loot.starts_with(pre)) {
            for iid in free_items(p, loot).into_iter().take(*n as usize) {
                if let Some(m) = p.d["items"].as_object_mut() {
                    m.shift_remove(&iid.to_string());
                }
                forget(p, iid);
                p.mark_dirty();
                removed.push(iid);
            }
        } else {
            crate::ranks::add_resource(items, p, loot, -*n);
        }
    }
    Some(removed)
}

fn is_currency(loot: &str) -> bool {
    CURRENCY.iter().any(|(k, _)| *k == loot)
}

fn is_instance(loot: &str) -> bool {
    ITEM_PREFIXES.iter().any(|p| loot.starts_with(p))
}

/// `update_msgs`: the UI update after items change (money, cargo, ships, ammo, technology, resources).
#[allow(clippy::too_many_arguments)]
pub fn update_msgs(
    shop: &Shop,
    modules: &ShipModules,
    ctx: &Ctx,
    menu: &MenuState,
    p: &mut Profile,
    rng: &mut Random,
    loots: &[String],
    removed: &[i64],
) -> Vec<Msg> {
    let items = ctx.items;
    let mut msgs: Vec<Msg> = removed
        .iter()
        .map(|iid| {
            (
                "InventoryItemRemovedCommand".to_string(),
                json!({"itemId": iid}),
            )
        })
        .collect();
    if loots.iter().any(|l| is_currency(l)) {
        msgs.extend(shop.money_msgs(items, p));
    }
    let ships: Vec<String> = loots
        .iter()
        .filter(|l| l.starts_with("ship_"))
        .cloned()
        .collect();
    if !ships.is_empty() {
        msgs.push(shop.ships_cmd(items, modules, ctx.settings, p, rng, ctx.now));
        msgs.extend(shop.ship_count_msgs(items, p, &ships));
    }
    let mut ores: Vec<i64> = loots
        .iter()
        .filter_map(|l| items.ores.get(l).copied())
        .collect();
    ores.sort_unstable();
    if !ores.is_empty() {
        msgs.push((
            "AttributeOreCountUpdateCommand".to_string(),
            json!({"oreCountList": p.d["ores"].clone()}),
        ));
        msgs.push(shop.ore_pack(items, modules, p, rng, &ores));
    }
    for loot in loots {
        if is_currency(loot)
            || items.ores.contains_key(loot)
            || is_instance(loot)
            || loot.starts_with("ship_")
        {
            continue;
        }
        let n = count(items, p, loot);
        if loot.starts_with("ammunition_") {
            if let Some(st) = crate::templates::menu_status(ctx, p, menu, loot) {
                msgs.push(("MenuItemStatusCommand".to_string(), Value::Object(st)));
            }
        } else if loot.starts_with("tech_") {
            if let Some(st) = crate::templates::menu_status(ctx, p, menu, loot) {
                msgs.push(("MenuItemStatusCommand".to_string(), Value::Object(st)));
            }
            continue;
        }
        let iid = shop.item_id(p, loot);
        msgs.push(shop.inv_item(p, iid, loot, n, 0, None));
        msgs.push(Shop::pack(vec![
            shop.hangar_item(items, modules, p, rng, iid, loot, n, 0, None),
        ]));
    }
    msgs
}

#[cfg(test)]
mod tests {
    use super::*;
    use lo_data::GameData;
    use serde_json::json;
    use std::path::Path;

    fn items() -> ItemData {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        ItemData::load(&GameData::new(dir.canonicalize().expect("data"), None)).expect("items")
    }

    #[test]
    fn counts_by_store() {
        let items = items();
        let ore = items
            .ores
            .iter()
            .find(|(_, t)| **t == 0)
            .map(|(l, _)| l.clone())
            .expect("an ore of type 0");
        let p = Profile::from_value(
            "x.json",
            json!({
                "pilot": {"credits": 100, "uridium": 5},
                "ores": [{"oreType": {"typeValue": 0}, "count": 7}],
                "ammunition": {"ammunition_rocketlauncher_ubr-100": 3},
                "technology": {"tech_test": 2},
                "other_items": {"resource_collectable_unstable-shard": 4},
                "items": {}, "ships": {}, "active_ship": "1",
            }),
        );
        assert_eq!(count(&items, &p, "currency_credits"), 100);
        assert_eq!(count(&items, &p, "currency_uridium"), 5);
        assert_eq!(count(&items, &p, &ore), 7);
        assert_eq!(count(&items, &p, "resource_logfile"), 0);
        assert_eq!(count(&items, &p, "ammunition_rocketlauncher_ubr-100"), 3);
        assert_eq!(count(&items, &p, "tech_test"), 2);
        assert_eq!(count(&items, &p, "resource_collectable_unstable-shard"), 4);
    }

    #[test]
    fn equipped_items_are_not_free() {
        let items = items();
        let p = Profile::from_value(
            "x.json",
            json!({
                "items": {"10": "equipment_weapon_laser_lf-3", "11": "equipment_weapon_laser_lf-3"},
                "ships": {"1": {"lootId": "ship_goliath", "hangarId": 1, "configs": {"1": {"laser": [10]}}}},
                "active_ship": "1",
            }),
        );
        assert_eq!(free_items(&p, "equipment_weapon_laser_lf-3"), vec![11]);
        assert_eq!(count(&items, &p, "equipment_weapon_laser_lf-3"), 1);
    }

    #[test]
    fn ships_count_with_and_without_the_active_one() {
        let items = items();
        let p = Profile::from_value(
            "x.json",
            json!({
                "ships": {"1": {"lootId": "ship_goliath"}, "2": {"lootId": "ship_goliath"}},
                "active_ship": "1", "items": {},
            }),
        );
        assert_eq!(count(&items, &p, "ship_goliath"), 1);
        assert_eq!(client_count(&items, &p, "ship_goliath"), 2);
    }

    #[test]
    fn client_inventory_filter() {
        let items = items();
        assert!(!client_item_ok(&items, "resource_ore_prometium"));
        assert!(client_item_ok(&items, "equipment_weapon_laser_lf-3"));
        let msgs = vec![
            (
                "InventoryItemUpdatedCommand".to_string(),
                json!({"item": {"lootId": "resource_ore_prometium"}}),
            ),
            (
                "InventoryItemUpdatedCommand".to_string(),
                json!({"item": {"lootId": "equipment_weapon_laser_lf-3"}}),
            ),
        ];
        assert_eq!(client_filter(&items, msgs).len(), 1);
    }
}
