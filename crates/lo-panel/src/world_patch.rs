//! `worlds.py`'s `patch`/`clean_up`: one editor change (file + JSON Pointer -> full value), cleaned to the form the game
//! reads, written to the world's patches (the standard world's draft). Gates and events come next.

use crate::worlds_api;
use lo_core::Layout;
use serde_json::{Map, Value, json};

pub const NEW_ALIEN: &str = "custom_";
pub const NEW_QUEST: i64 = 900_000;
const REWARD: [&str; 4] = ["ep", "honor", "credits", "uridium"];
const ALIEN_EDITED: [&str; 9] = [
    "name",
    "hp",
    "shield",
    "damage",
    "speed",
    "aggressive",
    "reward",
    "cargo",
    "model",
];

fn int(v: Option<&Value>, lo: i64, hi: i64) -> i64 {
    let n = v
        .and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
        .unwrap_or(0);
    n.clamp(lo, hi)
}

fn truthy(v: Option<&Value>) -> bool {
    v.is_some_and(lo_core::settings::truthy)
}

fn raw(layout: &Layout, file: &str) -> Value {
    if file == "shop" || file == "upgrades" {
        return json!({});
    }
    std::fs::read_to_string(layout.data.join(file))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null)
}

/// JSON Pointer parts (`~1` -> `/`, `~0` -> `~`).
fn parts(route: &str) -> Vec<String> {
    route
        .trim_start_matches('/')
        .split('/')
        .map(|p| p.replace("~1", "/").replace("~0", "~"))
        .collect()
}

fn allowed(file: &str, route: &str) -> bool {
    let p = parts(route);
    let is_num = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    match file {
        "npc.json" => {
            (p.len() == 2 && p[0] == "types")
                || (p.len() == 3
                    && p[0] == "maps"
                    && is_num(&p[1])
                    && (p[2] == "npc" || p[2] == "bonus_boxes"))
                || (p.len() == 1 && (p[0] == "bonus_boxes" || p[0] == "bonus_box_4x"))
        }
        "map_layout.json" => p.len() == 2 && p[0] == "maps" && is_num(&p[1]),
        "quests.json" | "quest_extras.json" => p.len() == 2 && p[0] == "quests" && is_num(&p[1]),
        "shop" => p.len() == 2 && p[0] == "products",
        "social.json" => p.len() == 2 && p[0] == "auction" && p[1] == "lots",
        "boxes.json" => p.len() == 2 && p[0] == "boxes",
        "gates.json" => p.len() == 2 && p[0] == "gates",
        "events.json" => p.len() == 2 && p[0] == "events",
        "levels.json" => p.len() == 1 && p[0] == "levels",
        "recipes.json" => p.len() == 2 && p[0] == "recipes" && !p[1].is_empty(),
        "upgrades" => {
            p.len() == 2
                && ((p[0] == "classes" && p[1].len() > 8 && p[1].starts_with("upgrade_"))
                    || (p[0] == "bonus" && !p[1].is_empty()))
        }
        "ranks.json" => p.len() == 1 && (p[0] == "formula" || p[0] == "thresholds"),
        "items.json" => {
            (p.len() == 3 && p[0] == "ores" && p[1] == "maps")
                || (p.len() == 2 && p[0] == "ores" && p[1] == "respawn_sec")
        }
        _ => false,
    }
}

fn get_path<'a>(mut d: &'a Value, route: &str) -> Option<&'a Value> {
    for p in parts(route) {
        d = match d {
            Value::Array(a) => a.get(p.parse::<usize>().ok()?)?,
            Value::Object(m) => m.get(&p)?,
            _ => return None,
        };
    }
    Some(d)
}

fn loot_ids(layout: &Layout) -> std::collections::HashSet<String> {
    // The same set the editor's reward tables check against (`worlds.loot_ids`).
    let mut out: std::collections::HashSet<String> = lo_game::shop_catalog::catalog(layout)
        .as_object()
        .map(|m| {
            m.values()
                .filter_map(Value::as_array)
                .flatten()
                .filter_map(|i| i.get("lootId").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    for c in [
        "currency_credits",
        "currency_uridium",
        "currency_honour",
        "currency_experience",
    ] {
        out.insert(c.to_string());
    }
    let push = |out: &mut std::collections::HashSet<String>, rows: Option<&Value>| {
        for r in rows.and_then(Value::as_array).into_iter().flatten() {
            if let Some(x) = r.get(0) {
                out.insert(match x {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                });
            }
        }
    };
    for f in ["quests.json", "quest_extras.json"] {
        for q in raw(layout, f)["quests"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, q)| q)
        {
            push(&mut out, q.get("rewards"));
        }
    }
    let npc = raw(layout, "npc.json");
    push(&mut out, npc.get("bonus_boxes"));
    push(&mut out, npc.get("bonus_box_4x"));
    for b in raw(layout, "boxes.json")["boxes"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, b)| b)
    {
        push(&mut out, b.get("reward"));
    }
    for g in raw(layout, "gates.json")["gates"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, g)| g)
    {
        for l in g["reward"]["ammunition"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(l, _)| l)
        {
            out.insert(l.clone());
        }
    }
    for l in raw(layout, "social.json")["auction"]["lots"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(x) = l.get(0) {
            out.insert(match x {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            });
        }
    }
    out
}

fn alien_values(layout: &Layout) -> Map<String, Value> {
    // field -> the values the game's aliens have (a new alien's other fields must be one of them)
    let mut out: Map<String, Value> = Map::new();
    for t in raw(layout, "npc.json")["types"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, t)| t)
    {
        for (k, x) in t.as_object().into_iter().flatten() {
            let list = out.entry(k.clone()).or_insert_with(|| json!([]));
            if let Some(a) = list.as_array_mut()
                && !a.iter().any(|v| v == x)
            {
                a.push(x.clone());
            }
        }
    }
    out
}

/// `clean_up`: the value in the form the game reads; an impossible value is refused.
pub fn clean_up(
    layout: &Layout,
    did: &str,
    file: &str,
    route: &str,
    v: &Value,
) -> Result<Value, String> {
    let p = parts(route);
    let delete = v.get("$delete").is_some_and(|x| truthy(Some(x)));
    if delete {
        if file == "npc.json" && p.first().map(String::as_str) == Some("types") {
            if !p.get(1).is_some_and(|t| t.starts_with(NEW_ALIEN)) {
                return Err(
                    "The game's own aliens can't be deleted; you can remove them from spawn lists."
                        .into(),
                );
            }
            return Ok(json!({"$delete": true}));
        }
        if (file == "quests.json" || file == "quest_extras.json")
            && p.get(1)
                .and_then(|x| x.parse::<i64>().ok())
                .is_some_and(|n| n < NEW_QUEST)
        {
            return Err("The game's own quests can't be deleted; you can switch them off.".into());
        }
        if file == "npc.json" && p.first().map(String::as_str) == Some("types") {
            return Ok(json!({"$delete": true}));
        }
        return Err("This content can't be edited.".into());
    }
    if file == "recipes.json" || file == "upgrades" {
        let data = lo_data::GameData::new(layout.data.clone(), None);
        return if file == "recipes.json" {
            crate::assembly_api::clean_recipe(&data, &p[1], v)
        } else {
            crate::assembly_api::clean_upgrade(&data, &p[0], &p[1], v)
        };
    }
    if file == "npc.json" && p.first().map(String::as_str) == Some("types") {
        if !v.is_object() {
            return Err("Alien data is corrupt.".into());
        }
        let base = raw(layout, "npc.json")["types"].clone();
        let tip = &p[1];
        let mut out: Map<String, Value> = if let Some(b) = base.get(tip).and_then(Value::as_object)
        {
            let mut o = b.clone();
            for k in ALIEN_EDITED {
                if let Some(x) = v.get(k) {
                    o.insert(k.to_string(), x.clone());
                }
            }
            o
        } else {
            if !tip.starts_with(NEW_ALIEN) {
                return Err("Alien data is corrupt.".into());
            }
            let seen = alien_values(layout);
            let mut o = Map::new();
            for (k, x) in v.as_object().into_iter().flatten() {
                let keep = ALIEN_EDITED.contains(&k.as_str())
                    || (k == "model"
                        && x.as_str().is_some_and(|s| {
                            !s.is_empty()
                                && s.len() <= 40
                                && s.chars()
                                    .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
                        }))
                    || (k.starts_with('_') && x.is_string())
                    || (k != "npc_id"
                        && k != "event"
                        && k != "maps"
                        && seen
                            .get(k)
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.contains(x)));
                if keep {
                    o.insert(k.clone(), x.clone());
                }
            }
            o
        };
        let name = out
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        out.insert(
            "name".into(),
            json!(if name.is_empty() {
                "?".to_string()
            } else {
                name.chars().take(60).collect()
            }),
        );
        for (k, hi) in [
            ("hp", 50_000_000),
            ("shield", 50_000_000),
            ("damage", 1_000_000),
            ("speed", 2000),
        ] {
            out.insert(k.into(), json!(int(out.get(k), 0, hi)));
        }
        out.insert("aggressive".into(), json!(truthy(out.get("aggressive"))));
        let mut reward = Map::new();
        for k in REWARD {
            reward.insert(
                k.into(),
                json!(int(
                    out.get("reward").and_then(|r| r.get(k)),
                    0,
                    1_000_000_000
                )),
            );
        }
        out.insert("reward".into(), Value::Object(reward));
        let mut cargo = Map::new();
        for (k, n) in out
            .get("cargo")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let key = int(Some(&json!(k)), 0, 99);
            let n = int(Some(n), 0, 100_000);
            if n > 0 {
                cargo.insert(key.to_string(), json!(n));
            }
        }
        out.insert("cargo".into(), Value::Object(cargo));
        if tip.starts_with(NEW_ALIEN) && !truthy(out.get("model")) {
            return Err("The new alien needs a model.".into());
        }
        return Ok(Value::Object(out));
    }
    if (file == "npc.json" || file == "map_layout.json")
        && p.first().map(String::as_str) == Some("maps")
        && !raw(layout, file)["maps"].get(&p[1]).is_some()
    {
        return Err("Map not found.".into());
    }
    if file == "npc.json" && p.first().map(String::as_str) == Some("maps") {
        if p.len() == 3 && p[2] == "bonus_boxes" {
            return Ok(json!(int(Some(v), 0, 300)));
        }
        if p.len() == 3 && p[2] == "npc" {
            let Some(rows) = v.as_array() else {
                return Err("The spawn list is corrupt.".into());
            };
            let types = worlds_api::patched_types(layout, did);
            let mut out = Vec::new();
            for g in rows {
                let tip = g.get("tip").and_then(Value::as_str).unwrap_or("");
                if !types.contains(tip) {
                    continue;
                }
                let mut e = Map::new();
                e.insert("tip".into(), json!(tip));
                e.insert("count".into(), json!(int(g.get("count"), 0, 300)));
                if let Some(b) = g
                    .get("region")
                    .and_then(Value::as_array)
                    .filter(|b| b.len() == 3)
                {
                    e.insert(
                        "region".into(),
                        json!([
                            int(b.first(), 0, 42000),
                            int(b.get(1), 0, 26200),
                            int(b.get(2), 200, 15000)
                        ]),
                    );
                }
                out.push(Value::Object(e));
            }
            return Ok(Value::Array(out));
        }
        return Err("This content can't be edited.".into());
    }
    if file == "map_layout.json" {
        if !v.is_object() {
            return Err("The map layout is corrupt.".into());
        }
        let base = raw(layout, "map_layout.json")["maps"]
            .get(&p[1])
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mut out = base.as_object().cloned().unwrap_or_default();
        for k in ["safe", "lairs", "portals"] {
            out.remove(k);
        }
        if let Some(safe) = v.get("safe").and_then(Value::as_array) {
            let rows: Vec<Value> = safe
                .iter()
                .map(|r| {
                    let a = r.as_array().cloned().unwrap_or_default();
                    json!([
                        int(a.first(), 0, 42000),
                        int(a.get(1), 0, 26200),
                        int(a.get(2), 100, 6000)
                    ])
                })
                .collect();
            out.insert("safe".into(), Value::Array(rows));
        }
        if let Some(lairs) = v.get("lairs").and_then(Value::as_object) {
            let mut m = Map::new();
            for (t, pts) in lairs {
                if pts.as_array().is_some_and(|a| !a.is_empty()) {
                    let rows: Vec<Value> = pts
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|r| {
                            let a = r.as_array().cloned().unwrap_or_default();
                            json!([int(a.first(), 0, 42000), int(a.get(1), 0, 26200)])
                        })
                        .collect();
                    m.insert(t.clone(), Value::Array(rows));
                }
            }
            out.insert("lairs".into(), Value::Object(m));
        }
        if let Some(portals) = v.get("portals").and_then(Value::as_object) {
            let mut m = Map::new();
            for (k, pt) in portals {
                let a = pt.as_array().cloned().unwrap_or_default();
                m.insert(
                    k.clone(),
                    json!([int(a.first(), 0, 42000), int(a.get(1), 0, 26200)]),
                );
            }
            out.insert("portals".into(), Value::Object(m));
        }
        return Ok(Value::Object(out));
    }
    if file == "shop" {
        if !v.is_object() {
            return Err("Product data is corrupt.".into());
        }
        let mut out = Map::new();
        if let Some(price) = v.get("price").filter(|x| !x.is_null()) {
            out.insert("price".into(), json!(int(Some(price), 0, 10_000_000_000)));
            out.insert(
                "currency".into(),
                json!(if v.get("currency").and_then(Value::as_str) == Some("C") {
                    "C"
                } else {
                    "U"
                }),
            );
        }
        if v.get("on_sale").is_some_and(|x| x == &json!(false)) {
            out.insert("on_sale".into(), json!(false));
        }
        return Ok(Value::Object(out));
    }
    if file == "npc.json"
        && (p.first().map(String::as_str) == Some("bonus_boxes")
            || p.first().map(String::as_str) == Some("bonus_box_4x"))
    {
        let loots = loot_ids(layout);
        let out: Vec<Value> = v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let a = r.as_array()?;
                let id = match a.first()? {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                loots
                    .contains(&id)
                    .then(|| json!([id, int(a.get(1), 1, 10_000_000)]))
            })
            .collect();
        if out.is_empty() {
            return Err("A bonus box needs at least one reward.".into());
        }
        return Ok(Value::Array(out));
    }
    if file == "boxes.json" {
        return clean_box(layout, &p[1], v);
    }
    if file == "gates.json" {
        let types = worlds_api::patched_types_map(layout, did);
        return clean_gate(layout, &p[1], v, &types);
    }
    if file == "levels.json" {
        let base = raw(layout, "levels.json")["levels"].clone();
        let base_rows = base.as_array().cloned().unwrap_or_default();
        let ep: Vec<i64> = v
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| {
                int(
                    Some(x.as_array().and_then(|a| a.get(1)).unwrap_or(x)),
                    0,
                    i64::MAX,
                )
            })
            .collect();
        let mut out = Vec::new();
        let mut prev = 0i64;
        for (i, n) in ep.iter().enumerate() {
            let b = base_rows
                .get(i)
                .and_then(|r| r.get(1))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let n = if (*n as f64 - b as f64).abs() <= (b as f64) * 1e-12 {
                b
            } else {
                *n
            };
            let lv = base_rows
                .get(i)
                .and_then(|r| r.get(0))
                .cloned()
                .unwrap_or(json!(i));
            if i == 0 && n != 0 || i > 0 && n <= prev {
                return Err("Level thresholds must start at zero and increase.".into());
            }
            prev = n;
            out.push(json!([lv, n]));
        }
        if out.len() != base_rows.len() {
            return Err("Level thresholds must start at zero and increase.".into());
        }
        return Ok(Value::Array(out));
    }
    if file == "ranks.json" && p[0] == "thresholds" {
        let base = raw(layout, "ranks.json")["thresholds"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0);
        let n: Vec<i64> = v
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| int(Some(x), 0, 1_000_000_000_000))
            .collect();
        if n.len() != base || n.first() != Some(&0) || n.windows(2).any(|w| w[1] <= w[0]) {
            return Err("Rank thresholds must start at zero and increase.".into());
        }
        return Ok(json!(n));
    }
    if file == "ranks.json" && p[0] == "formula" {
        let base = raw(layout, "ranks.json")["formula"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let mut out = Map::new();
        for (k, _d) in &base {
            let n = v
                .get(k)
                .and_then(|x| x.as_f64())
                .ok_or_else(|| "A number was expected.".to_string())?;
            out.insert(k.clone(), json!(n.clamp(-1_000_000.0, 1_000_000.0)));
        }
        return Ok(Value::Object(out));
    }
    if file == "events.json" {
        let types = worlds_api::patched_types_map(layout, did);
        return clean_event(layout, &p[1], v, &types);
    }
    if file == "items.json" {
        if p.last().map(String::as_str) == Some("respawn_sec") {
            let a = v.as_array().filter(|a| a.len() == 2);
            let (Some(a), true) = (a, true) else {
                return Ok(json!([15, 30]));
            };
            let mut n = [int(a.first(), 1, 86400), int(a.get(1), 1, 86400)];
            n.sort();
            return Ok(json!(n));
        }
        let kinds: Vec<String> = raw(layout, "items.json")["ores"]["kinds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect();
        let mut out = Map::new();
        for (t, n) in v.as_object().into_iter().flatten() {
            if kinds.contains(t) {
                out.insert(t.clone(), json!(int(Some(n), 0, 1000)));
            }
        }
        if out.is_empty() {
            out.insert("0".into(), json!(0));
        }
        return Ok(Value::Object(out));
    }
    if file == "social.json" {
        let Some(rows) = v.as_array() else {
            return Err("The lot list is corrupt.".into());
        };
        let loots = loot_ids(layout);
        let mut out: Vec<Value> = Vec::new();
        for l in rows {
            let a = l.as_array().cloned().unwrap_or_default();
            let loot = match a.first() {
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => continue,
            };
            if !loots.contains(&loot) {
                continue;
            }
            let kind = a
                .get(2)
                .and_then(Value::as_str)
                .filter(|k| matches!(*k, "hour" | "day" | "week"))
                .unwrap_or("hour");
            out.push(json!([
                loot,
                a.get(1)
                    .and_then(Value::as_str)
                    .unwrap_or("other")
                    .to_string(),
                kind,
                int(a.get(3), 1, 10_000_000),
                truthy(a.get(4)),
                int(a.get(5), 0, 1_000_000_000)
            ]));
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|l| {
            let key = (
                l[2].as_str().unwrap_or("").to_string(),
                l[0].as_str().unwrap_or("").to_string(),
            );
            seen.insert(key)
        });
        return Ok(Value::Array(out));
    }
    Ok(v.clone())
}

fn v_delete(v: &Value) -> bool {
    v.get("$delete").is_some_and(|x| truthy(Some(x)))
}

fn collect_leaves(case: &Value, out: &mut Vec<Value>) {
    for el in case
        .get("modifier")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(c) = el.get("condition").filter(|c| c.is_object()) {
            if let Some(id) = c.get("id") {
                let maps: Vec<Value> = c["subConditions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|s| s.get("type").and_then(Value::as_i64) == Some(77))
                    .flat_map(|s| {
                        s.get("matches")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                    })
                    .collect();
                out.push(json!({"id": id, "target": c.get("targetValue"),
                                "matches": c.get("matches"), "map": maps}));
            }
        }
        if let Some(q) = el.get("questCase") {
            collect_leaves(q, out);
        }
    }
}

fn py_round(x: f64) -> f64 {
    // Python's round: ties to even.
    x.round_ties_even()
}

/// `_groups`: scales alien `i`'s counts in the wave's subgroups from `old` to `new` (each row at least 1).
fn scale_groups(groups: &mut Value, i: usize, old: i64, new_: i64) {
    let Some(rows) = groups.as_array_mut() else {
        return;
    };
    let mut place: Vec<(usize, usize)> = Vec::new();
    for (g, grp) in rows.iter().enumerate() {
        for (k, pair) in grp.as_array().into_iter().flatten().enumerate() {
            if pair.get(0).and_then(Value::as_i64) == Some(i as i64) {
                place.push((g, k));
            }
        }
    }
    if place.is_empty() || old <= 0 {
        return;
    }
    let new_ = new_.max(place.len() as i64);
    let mut pay: Vec<i64> = place
        .iter()
        .map(|(g, k)| {
            let n = rows[*g][*k].get(1).and_then(Value::as_i64).unwrap_or(0);
            (py_round(n as f64 * new_ as f64 / old as f64) as i64).max(1)
        })
        .collect();
    let mut diff = new_ - pay.iter().sum::<i64>();
    let mut order: Vec<usize> = (0..pay.len()).collect();
    order.sort_by_key(|x| -pay[*x]);
    while diff != 0 {
        for x in &order {
            if diff > 0 {
                pay[*x] += 1;
                diff -= 1;
            } else if diff < 0 && pay[*x] > 1 {
                pay[*x] -= 1;
                diff += 1;
            }
            if diff == 0 {
                break;
            }
        }
    }
    for ((g, k), n) in place.into_iter().zip(pay) {
        rows[g][k] = json!([i, n]);
    }
}

fn strip_name(name: &str) -> String {
    let re = regex::Regex::new(r"^[-=\[\]:.{}\s]+|[-=\[\]:.{}\s]+$").expect("regex");
    re.replace_all(name, "").to_string()
}

/// `_clean_gate`: the gate's numbers, rewards and waves (the structure from the standard).
fn clean_gate(
    layout: &Layout,
    key: &str,
    v: &Value,
    types: &Map<String, Value>,
) -> Result<Value, String> {
    let base = raw(layout, "gates.json")["gates"].get(key).cloned();
    let Some(base) = base.filter(Value::is_object) else {
        return Err("Gate not found.".into());
    };
    if !v.is_object() {
        return Err("Gate not found.".into());
    }
    let mut out = base.as_object().cloned().unwrap_or_default();
    for k in ["part", "hp"] {
        if let Some(x) = v.get(k) {
            out.insert(k.into(), json!(int(Some(x), 1, 10000)));
        }
    }
    let value_reward = v
        .get("reward")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    {
        let reward = out
            .entry("reward".to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("reward");
        for k in ["ep", "honor", "uridium", "xenomit", "log_disk", "voucher"] {
            if let Some(x) = value_reward.get(k)
                && reward.contains_key(k)
            {
                reward.insert(k.into(), json!(int(Some(x), 0, 10_000_000_000)));
            }
        }
        if let Some(ammo) = value_reward.get("ammunition").and_then(Value::as_object) {
            let loots = loot_ids(layout);
            let mut m = Map::new();
            for (l, n) in ammo {
                if loots.contains(l) {
                    m.insert(l.clone(), json!(int(Some(n), 1, 100_000_000)));
                }
            }
            reward.insert("ammunition".into(), Value::Object(m));
        }
        if let Some(chance) = value_reward.get("chance").and_then(Value::as_array)
            && let Some(list) = reward.get_mut("chance").and_then(Value::as_array_mut)
        {
            for (i, x) in chance.iter().enumerate() {
                let Some(row) = list.get_mut(i) else { break };
                if !x.is_object() {
                    continue;
                }
                if let Some(p) = x.get("probability").and_then(Value::as_f64) {
                    row["probability"] = json!(p.clamp(0.0, 1.0));
                }
                if x.get("count").is_some() && row.get("count").is_some_and(Value::is_i64) {
                    row["count"] = json!(int(x.get("count"), 1, 10_000_000));
                }
            }
        }
    }
    if let Some(waves) = v.get("waves").and_then(Value::as_array)
        && let Some(list) = out.get_mut("waves").and_then(Value::as_array_mut)
    {
        for (n, vw) in waves.iter().enumerate() {
            if n >= list.len() || !vw.is_object() {
                continue;
            }
            let w = &mut list[n];
            let mut spawns_value = w
                .as_object_mut()
                .and_then(|o| o.remove("alien_spawns"))
                .unwrap_or_else(|| json!([]));
            let Some(spawns) = spawns_value.as_array_mut() else {
                continue;
            };
            for (i, va) in vw
                .get("alien_spawns")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
            {
                if i >= spawns.len() || !va.is_object() {
                    continue;
                }
                let a = &mut spawns[i];
                let old_type = a
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let kind = va
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or(&old_type)
                    .to_string();
                if kind != old_type
                    && !truthy(a.get("permanent"))
                    && old_type != "player"
                    && kind.chars().all(|c| c.is_ascii_digit())
                    && let Some(t) = types.get(&kind)
                {
                    let name = t.get("name").and_then(Value::as_str).unwrap_or("");
                    let display = json!(name);
                    let clean = strip_name(name);
                    a["type"] = json!(kind);
                    a["name"] = json!(if clean.is_empty() {
                        kind.clone()
                    } else {
                        clean
                    });
                    a["display_name"] = display;
                    a["npc_id"] = t
                        .get("npc_id")
                        .cloned()
                        .or_else(|| a.get("npc_id").cloned())
                        .unwrap_or(Value::Null);
                    for k in ["hp", "shield", "damage", "speed"] {
                        a[k] = t.get(k).cloned().unwrap_or(Value::Null);
                    }
                    a["reward"] = t.get("reward").cloned().unwrap_or_else(|| json!({}));
                    a["cargo"] = t.get("cargo").cloned().unwrap_or_else(|| json!({}));
                    if let Some(m) = a.as_object_mut() {
                        m.remove("behavior");
                    }
                }
                for k in ["count", "hp", "shield", "damage", "speed"] {
                    if !va.get(k).is_some() {
                        continue;
                    }
                    let new_ = int(va.get(k), if k == "count" { 1 } else { 0 }, 50_000_000);
                    if k == "count" {
                        let old: i64 = w["groups"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .flat_map(|g| g.as_array().into_iter().flatten())
                            .filter(|p| p.get(0).and_then(Value::as_i64) == Some(i as i64))
                            .map(|p| p.get(1).and_then(Value::as_i64).unwrap_or(0))
                            .sum();
                        scale_groups(&mut w["groups"], i, old, new_);
                        let after: i64 = w["groups"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .flat_map(|g| g.as_array().into_iter().flatten())
                            .filter(|p| p.get(0).and_then(Value::as_i64) == Some(i as i64))
                            .map(|p| p.get(1).and_then(Value::as_i64).unwrap_or(0))
                            .sum();
                        a["count"] = json!(if after == 0 { new_ } else { after });
                    } else {
                        a[k] = json!(new_);
                    }
                }
                if let Some(r) = va.get("reward").and_then(Value::as_object) {
                    let mut m = Map::new();
                    for k in REWARD {
                        let cur = a["reward"].get(k).cloned().unwrap_or(json!(0));
                        m.insert(
                            k.into(),
                            json!(int(r.get(k).or(Some(&cur)), 0, 1_000_000_000)),
                        );
                    }
                    a["reward"] = Value::Object(m);
                }
            }
            w["alien_spawns"] = spawns_value;
        }
    }
    Ok(Value::Object(out))
}

fn valid_date(x: &str) -> Option<&'static str> {
    use chrono::NaiveDate;
    if NaiveDate::parse_from_str(x, "%Y-%m-%d").is_ok() {
        Some("full")
    } else if NaiveDate::parse_from_str(&format!("2024-{x}"), "%Y-%m-%d").is_ok() {
        Some("short")
    } else {
        None
    }
}

fn event_classes(h: &Value, types: &Map<String, Value>) -> Vec<String> {
    let kinds: Vec<String> = h["alien_spawns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a.get("type").and_then(Value::as_str).map(str::to_string))
        .chain(
            h.get("boss")
                .and_then(|b| b.get("kinds"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|k| k.as_str().map(str::to_string)),
        )
        .collect();
    (1..=8)
        .map(|n| format!("X-{n}"))
        .filter(|m| {
            let suffix = m.trim_start_matches("X-");
            kinds
                .iter()
                .all(|t| types.contains_key(&t.replace("{x}", &format!("x{suffix}"))))
        })
        .collect()
}

/// `_clean_event`: state, periods, map section (maps, counts, quotas, boss); the rest from the standard.
fn clean_event(
    layout: &Layout,
    key: &str,
    v: &Value,
    types: &Map<String, Value>,
) -> Result<Value, String> {
    let base = raw(layout, "events.json")["events"].get(key).cloned();
    let Some(base) = base.filter(Value::is_object) else {
        return Err("Event not found.".into());
    };
    if !v.is_object() {
        return Err("Event not found.".into());
    }
    let mut out = base.as_object().cloned().unwrap_or_default();
    if let Some(s) = v.get("world_status").and_then(Value::as_str)
        && (s == "on" || s == "off")
    {
        out.insert("world_status".into(), json!(s));
    }
    if let Some(periods) = v.get("periods").and_then(Value::as_array)
        && base.get("periods").is_some()
    {
        let mut queue: std::collections::HashMap<(String, String), Vec<Value>> =
            std::collections::HashMap::new();
        for r in base["periods"].as_array().into_iter().flatten() {
            let a = r.get(0).and_then(Value::as_str).unwrap_or("").to_string();
            let b = r.get(1).and_then(Value::as_str).unwrap_or("").to_string();
            queue.insert(
                (a, b),
                r.as_array()
                    .map(|x| x.iter().skip(2).cloned().collect())
                    .unwrap_or_default(),
            );
        }
        let mut rows = Vec::new();
        for r in periods {
            let Some(a) = r.get(0) else { continue };
            let Some(b) = r.get(1) else { continue };
            if let (Some(a), Some(b)) = (a.as_str(), b.as_str())
                && let Some(tail) = queue.get(&(a.to_string(), b.to_string()))
            {
                let mut row = vec![json!(a), json!(b)];
                row.extend(tail.clone());
                rows.push(Value::Array(row));
                continue;
            }
            let a_text = match a {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let b_text = match b {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let Some(ka) = valid_date(&a_text) else {
                return Err(format!("Invalid date: {a_text}"));
            };
            let Some(kb) = valid_date(&b_text) else {
                return Err(format!("Invalid date: {b_text}"));
            };
            if ka != kb {
                return Err(
                    "Both ends of the period must use the same format (with a year or every year)."
                        .into(),
                );
            }
            if ka == "full" && a_text > b_text {
                return Err("A period can't end before it starts.".into());
            }
            rows.push(json!([a_text, b_text]));
        }
        out.insert("periods".into(), Value::Array(rows));
    }
    let value_map = v.get("map");
    let has_map = out.get("map").is_some_and(Value::is_object);
    if has_map && let Some(vm) = value_map.filter(|m| m.is_object()) {
        {
            let h = out
                .get_mut("map")
                .and_then(Value::as_object_mut)
                .expect("map");
            if let Some(maps) = vm.get("maps").and_then(Value::as_array) {
                let permission = event_classes(&Value::Object(h.clone()), types);
                let mut list: Vec<Value> = (1..=8)
                    .map(|n| format!("X-{n}"))
                    .filter(|m| {
                        maps.iter().any(|x| x.as_str() == Some(m.as_str()))
                            && permission.contains(m)
                    })
                    .map(|m| json!(m))
                    .collect();
                for m in h["maps"].as_array().into_iter().flatten() {
                    if !m.as_str().is_some_and(|s| s.starts_with("X-")) {
                        list.push(m.clone());
                    }
                }
                h.insert("maps".into(), Value::Array(list));
            }
            if let Some(spawns) = vm.get("alien_spawns").and_then(Value::as_array)
                && let Some(list) = h.get_mut("alien_spawns").and_then(Value::as_array_mut)
            {
                for (i, a) in spawns.iter().enumerate() {
                    if i < list.len() && a.is_object() && a.get("count").is_some() {
                        list[i]["count"] = json!(int(a.get("count"), 0, 200));
                    }
                }
            }
            if let Some(quota) = vm.get("quota").and_then(Value::as_object)
                && h.get("quota").is_some()
            {
                let old = h["quota"].as_object().cloned().unwrap_or_default();
                let maps: Vec<String> = h["maps"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m.as_str().map(str::to_string))
                    .collect();
                let mut m = Map::new();
                for (k, n) in &old {
                    if !k.starts_with("X-") {
                        m.insert(k.clone(), n.clone());
                    }
                }
                let default = old.values().filter_map(Value::as_i64).max().unwrap_or(20);
                for k in maps.iter().filter(|k| k.starts_with("X-")) {
                    let fallback = old.get(k).and_then(Value::as_i64).unwrap_or(default);
                    m.insert(
                        k.clone(),
                        json!(int(quota.get(k).or(Some(&json!(fallback))), 0, 10000)),
                    );
                }
                h.insert("quota".into(), Value::Object(m));
            }
            if let Some(boss) = vm.get("boss").and_then(Value::as_object)
                && h.get("boss").is_some_and(Value::is_object)
            {
                let b = h
                    .get_mut("boss")
                    .and_then(Value::as_object_mut)
                    .expect("boss");
                for (k, hi) in [("count", 50), ("duration_sec", 86400)] {
                    if let Some(x) = boss.get(k) {
                        b.insert(
                            k.into(),
                            json!(int(Some(x), if k == "count" { 0 } else { 60 }, hi)),
                        );
                    }
                }
            }
        }
    }
    Ok(Value::Object(out))
}

fn clean_box(layout: &Layout, kind: &str, v: &Value) -> Result<Value, String> {
    let base = raw(layout, "boxes.json")["boxes"].get(kind).cloned();
    let Some(base) = base else {
        return Err("Box not found.".into());
    };
    if !v.is_object() {
        return Err("Box not found.".into());
    }
    let mut out = base.as_object().cloned().unwrap_or_default();
    if v.get("count").is_some() {
        out.insert("count".into(), json!(int(v.get("count"), 0, 100)));
    }
    if let Some(r) = v
        .get("renew_sec")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 2)
    {
        let mut n = [int(r.first(), 10, 86400), int(r.get(1), 10, 86400)];
        n.sort();
        out.insert("renew_sec".into(), json!(n));
    }
    if let Some(m) = v.get("maps").and_then(Value::as_array) {
        let classes = raw(layout, "boxes.json")["maps"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let list: Vec<Value> = m
            .iter()
            .filter(|x| x.as_str().is_some_and(|s| classes.contains_key(s)))
            .cloned()
            .collect();
        out.insert("maps".into(), Value::Array(list));
    }
    if let Some(rows) = v.get("reward").and_then(Value::as_array)
        && base.get("reward").is_some_and(|x| truthy(Some(x)))
    {
        let loots = loot_ids(layout);
        let base_rows = base["reward"].as_array().cloned().unwrap_or_default();
        let mut keep = Vec::new();
        for r in rows {
            let Some(a) = r.as_array().filter(|a| a.len() == 3) else {
                continue;
            };
            let w = a
                .get(2)
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .clamp(0.0, 1e6);
            if w <= 0.0 {
                continue;
            }
            if a[0].as_str() == Some("package") {
                let same = base_rows.iter().any(|b| {
                    b.get(0).and_then(Value::as_str) == Some("package") && b.get(1) == a.get(1)
                });
                if same {
                    keep.push(json!(["package", a.get(1), w]));
                }
                continue;
            }
            let id = match &a[0] {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            if !loots.contains(&id) {
                continue;
            }
            let n = if let Some(pair) = a.get(1).and_then(Value::as_array).filter(|p| p.len() == 2)
            {
                let mut v = [
                    int(pair.first(), 1, 10_000_000),
                    int(pair.get(1), 1, 10_000_000),
                ];
                v.sort();
                json!(v)
            } else {
                json!(int(a.get(1), 1, 10_000_000))
            };
            keep.push(json!([id, n, w]));
        }
        if keep.is_empty() {
            return Err("A box needs at least one reward.".into());
        }
        out.insert("reward".into(), Value::Array(keep));
    }
    Ok(Value::Object(out))
}

/// `patch`: one change to the world (the draft for the standard world); a value equal to the standard removes it.
pub fn patch(
    layout: &Layout,
    did: &str,
    file: &str,
    route: &str,
    value: &Value,
) -> Result<Value, String> {
    if !allowed(file, route) {
        return Err("This content can't be edited.".into());
    }
    if (file == "quests.json" || file == "quest_extras.json") && !v_delete(value) {
        if !value.get("root").is_some_and(Value::is_object) {
            return Err("Quest data is corrupt.".into());
        }
        // `_clean_quest`: the quest's changed leaves and fields, saved by the quest editor's own cleaner.
        let qid = parts(route).get(1).cloned().unwrap_or_default();
        let root = value.get("root").cloned().unwrap_or(Value::Null);
        let mut leaves = Vec::new();
        collect_leaves(&root, &mut leaves);
        let mut changes = Map::new();
        for k in [
            "level",
            "previous",
            "rewards",
            "off",
            "name",
            "title",
            "description",
        ] {
            if let Some(x) = value.get(k) {
                changes.insert(k.to_string(), x.clone());
            }
        }
        changes.insert("conditions".into(), Value::Array(leaves));
        crate::worlds_api::save_quest(
            layout,
            &json!({"world": did, "id": qid, "changes": Value::Object(changes)}),
        )?;
        return worlds_api::world(layout, &format!("world={did}"));
    }
    let value = clean_up(layout, did, file, route, value)?;
    let mut patches = worlds_api::patches_of(layout, did);
    let default = get_path(&raw(layout, file), route).cloned();
    let rows = patches
        .entry(file.to_string())
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("patches");
    if Some(&value) == default.as_ref() || (value.is_null() && default.is_none()) {
        rows.remove(route);
    } else {
        rows.insert(route.to_string(), value);
    }
    if rows.is_empty() {
        patches.remove(file);
    }
    worlds_api::save_patches(layout, did, patches);
    worlds_api::world(layout, &format!("world={did}"))
}
