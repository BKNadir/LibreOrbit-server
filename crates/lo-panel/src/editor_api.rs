//! `panel.py`'s character editor catalog (`save_editor.catalog`): every lootId the editor can give, with its category, its
//! ship and P.E.T. slot, whether it fits a drone and its drone-design slot.

use lo_core::Layout;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const SHOP_SLOTS: [(&str, &str); 10] = [
    ("equipment_weapon_laser_", "laser"),
    ("equipment_weapon_rocketlauncher_", "rocket"),
    ("equipment_generator_", "generators"),
    ("equipment_extra_", "extra"),
    ("equipment_shipupgrade_", "upgrades"),
    ("equipment_core_", "QuantumFluidCore"),
    ("equipment_weapon_cannon_", "cannon"),
    ("equipment_cannon_shield_", "cannonShield"),
    ("equipment_weapon_drive_", "drive"),
    ("equipment_lens_", "lens"),
];
const PET_SLOTS: [(&str, &str); 5] = [
    ("lasers", "equipment_weapon_laser_"),
    ("generators", "equipment_generator_shield_"),
    ("gears", "equipment_petgear_"),
    ("protocols", "equipment_aiprotocol_"),
    ("visual", "pet_designs_"),
];
/// (id, the client's item classes, lootId prefixes), in the selection window's order.
const CATEGORIES: [(&str, &[&str], &[&str]); 14] = [
    ("ship", &["ShipType"], &[]),
    ("design", &["ShipDesignType"], &[]),
    ("laser", &["LaserType"], &["equipment_weapon_laser_"]),
    (
        "rocket_launcher",
        &["HellstormLauncherType"],
        &["equipment_weapon_rocketlauncher_"],
    ),
    (
        "generator",
        &["ShieldType", "EngineType"],
        &["equipment_generator_"],
    ),
    (
        "extras",
        &[
            "CPUType",
            "ExtraType",
            "HardwareType",
            "RobotType",
            "TechType",
        ],
        &["equipment_extra_"],
    ),
    (
        "module",
        &["ShipUpgradeType", "QuantumFluidCoreType"],
        &["equipment_shipupgrade_", "equipment_core_"],
    ),
    (
        "heavy",
        &["CannonType", "CannonShieldType", "DriveType", "LensType"],
        &["equipment_cannon", "equipment_lens_", "equipment_drive"],
    ),
    (
        "drone",
        &[
            "DroneType",
            "DroneFormationType",
            "DroneDesignType",
            "DroneCustomizationType",
        ],
        &["drone_"],
    ),
    (
        "pet",
        &[
            "PetGearType",
            "AIProtocolType",
            "PetCustomizationType",
            "PetType",
        ],
        &["equipment_petgear_", "equipment_aiprotocol_", "pet_"],
    ),
    ("ammunition", &["AmmunitionType"], &["ammunition_"]),
    ("booster", &[], &["booster_"]),
    (
        "source",
        &["OreType", "ItemType", "SynthesisResourceType"],
        &["resource_"],
    ),
    ("package", &[], &["package_", "deal_"]),
];
const DRONE_ITEMS: [&str; 2] = ["equipment_weapon_laser_", "equipment_generator_shield_"];

fn read(layout: &Layout, file: &str) -> Value {
    std::fs::read_to_string(layout.data.join(file))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null)
}

fn category(loot: &str, ist: &HashMap<String, Value>) -> String {
    let class = ist
        .get(loot)
        .and_then(|i| i.get("class_name"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if loot.starts_with("booster_") {
        return "booster".into();
    }
    for (id, classes, prefixes) in CATEGORIES {
        if classes.contains(&class) || prefixes.iter().any(|p| loot.starts_with(p)) {
            return id.to_string();
        }
    }
    "other".into()
}

/// `known_loots`: lootId -> type (the client's item data plus the server's item tables).
pub(crate) fn known_loots(layout: &Layout) -> HashMap<String, String> {
    let items = read(layout, "client_items.json");
    let mut out: HashMap<String, String> = HashMap::new();
    for (k, v) in items["items"].as_object().into_iter().flatten() {
        if k.starts_with("shipId_") || k.starts_with("paymentItem_") {
            continue;
        }
        out.insert(
            k.clone(),
            v.get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        );
    }
    let mut prefixes: HashSet<String> = out
        .keys()
        .filter_map(|k| k.split_once('_').map(|(p, _)| p.to_string()))
        .collect();
    prefixes.insert("package".into());
    prefixes.insert("deal".into());
    let es = read(layout, "items.json");
    for sec in [
        "lasers",
        "laser_ammo",
        "rockets",
        "repair_robots",
        "speed_generators",
        "shield_generators",
        "ships",
        "drones",
        "formations",
        "drone_designs",
        "boosters",
        "extras",
        "combat_items",
        "payment_packages",
    ] {
        for k in es[sec].as_object().into_iter().flatten().map(|(k, _)| k) {
            if k.starts_with('_') {
                continue;
            }
            let prefix = k.split_once('_').map_or(k.as_str(), |(p, _)| p);
            if prefixes.contains(prefix) {
                out.entry(k.clone()).or_insert_with(|| sec.to_string());
            }
        }
    }
    out
}

fn drone_extras(layout: &Layout) -> HashSet<String> {
    let data = lo_data::GameData::new(layout.data.clone(), None);
    let items = lo_game::items::ItemData::load(&data).ok();
    read(layout, "client_items.json")["items"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| {
            let drone = v
                .get("equippable")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("DRONE")));
            let special = v.get("type").and_then(Value::as_str) == Some("MERCHANT_DRONE")
                || items
                    .as_ref()
                    .is_some_and(|i| lo_game::extras::slot_bonus_of(i, &[k.to_string()]) != 0.0);
            k.starts_with("equipment_extra_") && drone && !special
        })
        .map(|(k, _)| k.clone())
        .collect()
}

/// `/api/editor/catalog`.
pub fn catalog(layout: &Layout) -> Value {
    let ist: HashMap<String, Value> = read(layout, "client_items.json")["items"]
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    let designs = read(layout, "items.json")["drone_designs"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let extras = drone_extras(layout);
    let mut rows: Vec<[Value; 6]> = known_loots(layout)
        .keys()
        .map(|loot| {
            let slot = SHOP_SLOTS
                .iter()
                .find(|(p, _)| loot.starts_with(p))
                .map(|(_, s)| json!(s))
                .unwrap_or(Value::Null);
            let pet = PET_SLOTS
                .iter()
                .find(|(_, p)| loot.starts_with(p))
                .map(|(s, _)| json!(s))
                .unwrap_or(Value::Null);
            let drone = DRONE_ITEMS.iter().any(|p| loot.starts_with(p))
                || extras.contains(loot)
                || designs.contains_key(loot);
            let design = designs.get(loot).map_or(Value::Null, |d| {
                json!(
                    d.get("slot")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("design")
                )
            });
            [
                json!(loot),
                json!(category(loot, &ist)),
                slot,
                pet,
                json!(drone),
                design,
            ]
        })
        .collect();
    rows.sort_by(|a, b| a[0].as_str().unwrap_or("").cmp(b[0].as_str().unwrap_or("")));
    let mut cats: Vec<Value> = CATEGORIES.iter().map(|(id, _, _)| json!(id)).collect();
    cats.push(json!("other"));
    json!({"items": rows.iter().map(|r| Value::Array(r.to_vec())).collect::<Vec<_>>(),
           "categories": cats})
}
