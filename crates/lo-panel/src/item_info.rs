//! `panel.py`'s `/api/item_info` (`save_editor.info`): each item's hint lines from the client's and the server's item data.

use lo_core::Layout;
use lo_core::settings::fmt_g;
use serde_json::{Map, Value, json};

fn read(layout: &Layout, file: &str) -> Value {
    std::fs::read_to_string(layout.data.join(file))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null)
}

fn int(v: Option<&Value>) -> i64 {
    v.and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
        .unwrap_or(0)
}

fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

pub(crate) fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

/// Python's `str(list)`-joined values (`' / '.join(str(x) for x in v)`).
fn joined(v: &Value) -> String {
    v.as_array()
        .into_iter()
        .flatten()
        .map(py_str)
        .collect::<Vec<_>>()
        .join(" / ")
}

fn stats(out: &mut Map<String, Value>, l: &str, tag: &str, v: Option<&Value>, style: &str) {
    if let Some(v) = v.filter(|x| !x.is_null()) {
        let row = row(out, l);
        row.entry("stats".to_string()).or_insert_with(|| json!([]));
        if let Some(a) = row.get_mut("stats").and_then(Value::as_array_mut) {
            a.push(json!([tag, v, style]));
        }
    }
}

const ATTRIBUTE_NAME: [(&str, &str); 13] = [
    ("laser", "dmg_laser"),
    ("rocket", "dmg_rockets"),
    ("hp", "hitpoints"),
    ("shield", "shield"),
    ("speed", "speed"),
    ("ep", "experience"),
    ("honor", "honour"),
    ("evasion", "evasion"),
    ("npc", "dmg_npc"),
    ("pvp", "dmg_pvp"),
    ("laser_hit_chance", "hitchance_laser"),
    ("rocket_hit_chance", "hitchance_rocket"),
    ("shield_penetration", "shield_penetration"),
];
const BOOSTER_NAME: [(&str, &str); 5] = [
    ("DAMAGE", "damage"),
    ("HITPOINTS", "hitpoints"),
    ("SHIELD", "shield"),
    ("EXPERIENCE_POINTS", "experience"),
    ("HONOUR_POINTS", "honour"),
];

fn bonus(row: &mut Map<String, Value>, b: Option<&Value>) {
    for (k, v) in b.and_then(Value::as_object).into_iter().flatten() {
        if let Some((_, name)) = ATTRIBUTE_NAME.iter().find(|(a, _)| a == k)
            && v.as_f64().is_some_and(|x| x != 0.0)
        {
            row.entry("m".to_string()).or_insert_with(|| json!([]));
            if let Some(a) = row.get_mut("m").and_then(Value::as_array_mut) {
                a.push(json!([name, v]));
            }
        }
    }
}

fn row<'a>(out: &'a mut Map<String, Value>, l: &str) -> &'a mut Map<String, Value> {
    out.entry(l.to_string())
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("row")
}

fn bonus_at(out: &mut Map<String, Value>, l: &str, b: Option<&Value>) {
    for (k, v) in b.and_then(Value::as_object).into_iter().flatten() {
        if let Some((_, name)) = ATTRIBUTE_NAME.iter().find(|(a, _)| a == k)
            && v.as_f64().is_some_and(|x| x != 0.0)
        {
            let row = row(out, l);
            row.entry("m".to_string()).or_insert_with(|| json!([]));
            if let Some(a) = row.get_mut("m").and_then(Value::as_array_mut) {
                a.push(json!([name, v]));
            }
        }
    }
}

/// `/api/item_info`.
pub fn item_info(layout: &Layout) -> Value {
    let ist = read(layout, "client_items.json")["items"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let e = read(layout, "items.json");
    let e6 = read(layout, "items_o6.json");
    let modules = read(layout, "ship_modules.json")["modules"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let pc = read(layout, "particle.json");
    let qf = read(layout, "new_systems.json")["qfc"].clone();
    let pet = e["pet"].clone();
    let data = lo_data::GameData::new(layout.data.clone(), None);
    let items = lo_game::items::ItemData::load(&data).ok();
    let particle = lo_game::particle::Particle::load(&data).ok();
    let mut out: Map<String, Value> = Map::new();
    for (l, v) in &ist {
        if l.starts_with("shipId_") || l.starts_with("paymentItem_") {
            continue;
        }
        if v.get("selling").is_some_and(|x| !x.is_null()) {
            row(&mut out, l).insert("sell".into(), json!(int(v.get("selling"))));
        }
        if let Some(tk) = v
            .get("equippable")
            .filter(|x| x.as_array().is_some_and(|a| !a.is_empty()))
        {
            row(&mut out, l).insert("tk".into(), tk.clone());
        }
        let up: Vec<&Value> = v["upgrade"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|u| num(u.get("percent")) != 0.0)
            .collect();
        if !up.is_empty()
            && let Some(items) = &items
            && lo_game::upgrades::max_level(items, l) > 0
        {
            let n = lo_game::upgrades::max_level(items, l);
            row(&mut out, l).insert(
                "up".into(),
                Value::Array(
                    up.iter()
                        .map(|u| json!([num(u.get("percent")) / 100.0, n, u.get("type")]))
                        .collect(),
                ),
            );
        }
        let class = v.get("class_name").and_then(Value::as_str).unwrap_or("");
        if class == "ShipType" || class == "ShipDesignType" {
            let base = e["ships"]
                .get(l)
                .cloned()
                .or_else(|| {
                    e["ships"]
                        .get(l.split("_design_").next().unwrap_or(l))
                        .cloned()
                })
                .unwrap_or_else(|| json!({}));
            stats(
                &mut out,
                l,
                "hp",
                v.get("hp").or_else(|| base.get("hp")),
                "n",
            );
            stats(
                &mut out,
                l,
                "speed",
                v.get("speed").or_else(|| base.get("base_speed")),
                "n",
            );
            stats(
                &mut out,
                l,
                "cargo",
                v.get("cargo").or_else(|| base.get("cargo")),
                "n",
            );
            {
                let r = row(&mut out, l);
                if let Some(slots) = v.get("slots").and_then(Value::as_object) {
                    let m: Map<String, Value> = slots
                        .iter()
                        .filter(|(_, n)| int(Some(n)) != 0)
                        .map(|(k, n)| (k.clone(), n.clone()))
                        .collect();
                    r.insert("slot_info".into(), Value::Object(m));
                }
                bonus(r, base.get("bonus"));
                bonus(r, e["designs"].get(l).and_then(|d| d.get("bonus")));
            }
        }
        if e["drones"].get(l).is_some()
            && let Some(slot) = e["drones"][l].get("slot")
        {
            row(&mut out, l).insert("slot_info".into(), json!({"default": slot}));
        }
    }
    for (l, v) in e["lasers"].as_object().into_iter().flatten() {
        stats(&mut out, l, "damage", v.get("damage"), "n");
        stats(&mut out, l, "pvp_damage", v.get("pvp_damage"), "n");
    }
    for (l, v) in e["shield_generators"].as_object().into_iter().flatten() {
        stats(&mut out, l, "shield", v.get("shield"), "n");
        stats(&mut out, l, "absorb", v.get("absorb"), "p");
    }
    for (l, v) in e["speed_generators"].as_object().into_iter().flatten() {
        stats(&mut out, l, "speed", v.get("speed"), "n");
    }
    for (l, v) in e["laser_ammo"].as_object().into_iter().flatten() {
        stats(&mut out, l, "laser_multiplier", v.get("multiplier"), "x");
    }
    for (l, v) in e["rockets"].as_object().into_iter().flatten() {
        if v.is_object() {
            stats(&mut out, l, "damage", v.get("damage"), "n");
            stats(&mut out, l, "hit", v.get("hit"), "p");
        }
    }
    for (l, v) in e["repair_robots"].as_object().into_iter().flatten() {
        stats(&mut out, l, "full_repair", v.get("full_repair_sec"), "sec");
        stats(&mut out, l, "hp_per_minute", v.get("hp_per_minute"), "n");
    }
    for (l, v) in e["extras"].as_object().into_iter().flatten() {
        if !v.is_object() {
            continue;
        }
        stats(&mut out, l, "right", v.get("right"), "n");
        stats(&mut out, l, "extra_slot", v.get("extra_slot"), "n");
        stats(&mut out, l, "cooldown", v.get("cooldown_sec"), "sec");
        stats(
            &mut out,
            l,
            "cargo_multiplier",
            v.get("cargo_multiplier"),
            "x",
        );
    }
    for (l, v) in e["formations"].as_object().into_iter().flatten() {
        let filtered: Map<String, Value> = v
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| k.as_str() != "id")
            .map(|(k, x)| (k.clone(), x.clone()))
            .collect();
        bonus_at(&mut out, l, Some(&Value::Object(filtered)));
    }
    for (l, v) in e["drone_designs"].as_object().into_iter().flatten() {
        if v.is_object() {
            bonus_at(&mut out, l, v.get("set_bonus"));
            stats(&mut out, l, "drone_shield", v.get("drone_shield"), "p");
            stats(
                &mut out,
                l,
                "drone_laser",
                v.get("set_bonus").and_then(|b| b.get("drone_laser")),
                "p",
            );
        }
    }
    let kinds = e["boosters"]["kinds"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let kinds6 = e6["boosters"]["kinds"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let alias = e6["boosters"]["alias"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let hour = e["boosters"]["hour"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let duration = num(e["boosters"].get("duration_sec")) / 3600.0;
    let mut names: Vec<String> = kinds.keys().cloned().collect();
    names.extend(alias.keys().cloned());
    for l in names {
        let effect = kinds
            .get(&l)
            .or_else(|| kinds6.get(&l))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (k, x) in &effect {
            let n = num(Some(x));
            if let Some((_, name)) = BOOSTER_NAME.iter().find(|(a, _)| a == k) {
                let r = row(&mut out, &l);
                r.entry("m".to_string()).or_insert_with(|| json!([]));
                if let Some(a) = r.get_mut("m").and_then(Value::as_array_mut) {
                    a.push(json!([name, n / 100.0]));
                }
            } else {
                stats(
                    &mut out,
                    &l,
                    &format!("booster_{}", k.to_lowercase()),
                    Some(&json!(n / 100.0)),
                    "p",
                );
            }
        }
        let h_val = hour.get(&l).cloned().unwrap_or_else(|| json!(duration));
        stats(&mut out, &l, "duration", Some(&h_val), "sa");
        let h = h_val.as_f64().unwrap_or(duration);
        if !effect.is_empty() {
            if let Some(first) = effect.values().next() {
                row(&mut out, &l).insert(
                    "ph".into(),
                    json!({"HOURS": fmt_g(h), "BOOSTERVALUE": first}),
                );
            }
        }
    }
    for (l, v) in &modules {
        let r = row(&mut out, l);
        if let Some(u) = v.get("unstable") {
            r.insert(
                "gm".into(),
                u.get("preference").cloned().unwrap_or_else(|| json!([])),
            );
            stats(&mut out, l, "min_value", u.get("min_value"), "p");
            let a = &u["interval"];
            let caps = a
                .get("caps")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut text = format!("{}-{}%", int(caps.first()), int(caps.get(1)));
            if let Some(low) = a.get("lowercase").and_then(Value::as_array) {
                text.push_str(&format!(" / {}-{}%", int(low.first()), int(low.get(1))));
            }
            stats(&mut out, l, "value_range", Some(&json!(text)), "t");
            stats(
                &mut out,
                l,
                "reroll",
                u.get("restabilize").and_then(|x| x.get("right")),
                "n",
            );
        } else {
            r.insert(
                "gm".into(),
                v.get("ships").cloned().unwrap_or_else(|| json!([])),
            );
            bonus(r, v.get("effects"));
        }
    }
    for (l, v) in pc["cannons"].as_object().into_iter().flatten() {
        stats(&mut out, l, "base_damage", v.get("base"), "n");
        stats(&mut out, l, "element", v.get("element"), "e");
        stats(&mut out, l, "extra_attribute", v.get("extra"), "n");
        if let Some(p) = &particle {
            stats(&mut out, l, "reroll", Some(&json!(p.rerolls(l))), "n");
        }
    }
    for (l, v) in pc["breakers"].as_object().into_iter().flatten() {
        stats(&mut out, l, "defense", v.get("defense"), "n");
        stats(&mut out, l, "element", v.get("element"), "e");
        stats(&mut out, l, "extra_attribute", v.get("extra"), "n");
        if let Some(p) = &particle {
            stats(&mut out, l, "reroll", Some(&json!(p.rerolls(l))), "n");
        }
    }
    for (l, v) in pc["drives"].as_object().into_iter().flatten() {
        stats(&mut out, l, "damage", v.get("damage"), "n");
        stats(&mut out, l, "shot", v.get("shot"), "n");
    }
    for (l, v) in pc["lenses"].as_object().into_iter().flatten() {
        stats(&mut out, l, "defense", v.get("defense"), "n");
    }
    let max_lv = qf["max_level"].clone();
    for (l, v) in qf["kinds"].as_object().into_iter().flatten() {
        stats(&mut out, l, "quality", v.get("quality"), "n");
        let interval = v
            .get("interval")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        stats(
            &mut out,
            l,
            "value_range",
            Some(&json!(format!(
                "{}-{}%",
                fmt_g(num(interval.first())),
                fmt_g(num(interval.get(1)))
            ))),
            "t",
        );
        stats(&mut out, l, "max_level", Some(&max_lv), "n");
    }
    for (l, v) in pet["gears"].as_object().into_iter().flatten() {
        for (k, label) in [
            ("range", "range"),
            ("duration_sec", "duration_sec"),
            ("cooldown_sec", "cooldown"),
        ] {
            if let Some(x) = v.get(k).filter(|x| x.is_array()) {
                stats(&mut out, l, label, Some(&json!(joined(x))), "t");
            }
        }
    }
    for (l, v) in pet["protocols"].as_object().into_iter().flatten() {
        for (k, x) in v.as_object().into_iter().flatten() {
            if k == "price"
                || !x
                    .as_array()
                    .is_some_and(|a| a.iter().all(|y| y.is_number()))
            {
                continue;
            }
            let a = x.as_array().cloned().unwrap_or_default();
            let text = a
                .iter()
                .map(|y| format!("{}%", fmt_g(num(Some(y)) * 100.0)))
                .collect::<Vec<_>>()
                .join(" / ");
            stats(&mut out, l, "level_bonus", Some(&json!(text)), "t");
            if let Some(first) = a.first() {
                row(&mut out, l).insert(
                    "ph".into(),
                    json!({"amount": fmt_g(num(Some(first)) * 100.0)}),
                );
            }
        }
    }
    json!({"items": Value::Object(out)})
}
