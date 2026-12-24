//! The World Editor's Assembly section (`worlds.py`: `assembly`, `upgrades`, `recipe_items`, `_clean_recipe`, `_clean_upgrade`): the world's
//! recipes (build time, ingredients, results, off) and its item upgrades (highest level, cost growth, bonus per level).

use lo_core::settings::truthy;
use lo_data::GameData;
use lo_game::upgrades::{GROWTH_MAX, MAX_SHOWN};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// Longest build time (`RECIPE_SEC_MAX`).
const SEC_MAX: i64 = 30 * 86400;
/// The most ingredients and results a game recipe has (`RECIPE_PARTS_MAX`, `RECIPE_RESULTS_MAX`).
const PARTS_MAX: usize = 10;
const RESULTS_MAX: usize = 2;
const NOT_FOUND: &str = "Recipe not found.";
const NO_NUMBER: &str = "A number was expected.";
const LOCKED: &str = "This content can't be edited.";

/// `float(v)`: a number, a numeric text or a boolean.
fn float(v: Option<&Value>) -> Result<f64, String> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        Some(Value::Bool(b)) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
    .filter(|f| !f.is_nan())
    .ok_or_else(|| NO_NUMBER.to_string())
}

/// `_int`: rounded and clamped; infinity is refused.
fn int(v: Option<&Value>, lo: i64, hi: i64) -> Result<i64, String> {
    let f = float(v)?;
    if f.is_infinite() {
        return Err(NO_NUMBER.into());
    }
    Ok((f.round_ties_even() as i64).clamp(lo, hi))
}

/// `round(max(lo, min(hi, float(v))), 3)`.
fn rounded(v: Option<&Value>, lo: f64, hi: f64) -> Result<f64, String> {
    Ok((float(v)?.clamp(lo, hi) * 1000.0).round_ties_even() / 1000.0)
}

fn raw(data: &GameData, file: &str) -> Result<Value, String> {
    Ok(data.raw(file).map_err(|e| e.to_string())?.clone())
}

fn stacks(loot: &str) -> bool {
    loot.starts_with("ammunition_") || loot.starts_with("resource_")
}

/// Whether the recipe is the world's own (`recipe_custom_<n>`, `NEW_RECIPE`).
fn is_custom(key: &str) -> bool {
    key.strip_prefix("recipe_custom_")
        .is_some_and(|n| (1..=5).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit()))
}

/// `recipe_items`: the ingredients the game's recipes ask for, and the results a recipe may give (what the game's recipes give, those
/// ingredients, any ammunition or resource).
fn recipe_items(data: &GameData) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    let recipes = raw(data, "recipes.json")?;
    let of = |field: &str| -> BTreeSet<String> {
        recipes["recipes"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, r)| r[field].as_object())
            .flat_map(|m| m.keys().cloned())
            .collect()
    };
    let parts = of("parts");
    let mut results = of("result");
    results.extend(
        parts
            .iter()
            .filter(|l| !l.starts_with("recipe_") && !l.starts_with("currency_"))
            .cloned(),
    );
    results.extend(
        raw(data, "client_items.json")?["items"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(l, _)| l)
            .filter(|l| stacks(l))
            .cloned(),
    );
    Ok((parts, results))
}

/// `_recipe_rows`.
fn recipe_rows(
    v: Option<&Value>,
    allowed: &BTreeSet<String>,
    most: usize,
) -> Result<Value, String> {
    let v = v.and_then(Value::as_object).ok_or(NOT_FOUND)?;
    let mut rows = Map::new();
    for (l, n) in v.iter().filter(|(l, _)| allowed.contains(*l)) {
        rows.insert(l.clone(), json!(int(Some(n), 1, 1_000_000_000)?));
    }
    if rows.is_empty() || rows.len() != v.len() || rows.len() > most {
        return Err(format!(
            "A recipe needs 1 to {PARTS_MAX} ingredients and 1 or 2 results from the lists."
        ));
    }
    Ok(Value::Object(rows))
}

/// `_clean_recipe`: a game recipe with its build time, ingredients, results or availability changed, or the world's own recipe.
pub fn clean_recipe(data: &GameData, key: &str, v: &Value) -> Result<Value, String> {
    let base = raw(data, "recipes.json")?["recipes"].get(key).cloned();
    if (base.is_none() && !is_custom(key)) || !v.is_object() {
        return Err(NOT_FOUND.into());
    }
    let mut out = base.clone().unwrap_or_else(|| {
        json!({"usage": "ALWAYS_USABLE", "visibility": "ALWAYS_VISIBLE", "max_count": null, "scale": 1.0, "stackable": true,
               "duration_sec": 60, "level": 0, "parts": {}, "result": {}, "custom": true})
    });
    let (ingredients, results) = recipe_items(data)?;
    for (field, allowed, most) in [
        ("parts", &ingredients, PARTS_MAX),
        ("result", &results, RESULTS_MAX),
    ] {
        let changed = match &base {
            None => true,
            Some(b) => v.get(field).is_some_and(|x| *x != b[field]),
        };
        if changed {
            out[field] = recipe_rows(v.get(field), allowed, most)?;
        }
    }
    if base.as_ref().is_none_or(|b| out["result"] != b["result"]) {
        // several at once only for things that stack
        let all = out["result"]
            .as_object()
            .is_some_and(|m| m.keys().all(|l| stacks(l)));
        out["stackable"] = json!(all);
    }
    if let Some(sec) = v.get("duration_sec") {
        out["duration_sec"] = json!(int(Some(sec), 1, SEC_MAX)?);
    }
    if v.get("disabled").is_some_and(truthy) {
        out["disabled"] = json!(true);
    }
    Ok(out)
}

/// Clan Battle Station modules take their HP and damage from per-level tables: their highest level cannot be raised (`fixed`).
fn fixed(class: &str) -> bool {
    class.ends_with("-cbs")
}

/// The class's standard highest level as the client shows it (`standard_max`).
fn standard_max(class: &Value) -> i64 {
    class["levels"].as_array().map_or(0, Vec::len) as i64 + 1
}

/// `_clean_upgrade`: a class's highest level and cost growth, or an item's bonus per level by type; null when equal to the standard (the
/// patch is removed).
pub fn clean_upgrade(data: &GameData, kind: &str, key: &str, v: &Value) -> Result<Value, String> {
    let changes = v.as_object().ok_or(NO_NUMBER)?;
    let client = raw(data, "client_items.json")?;
    let classes = &client["upgrades"];
    if kind == "classes" {
        let class = classes.get(key).filter(|_| !fixed(key)).ok_or(LOCKED)?;
        let standard = standard_max(class);
        let top = int(v.get("max_level"), standard, MAX_SHOWN)?;
        let growth = rounded(
            Some(v.get("growth").unwrap_or(&json!(1.0))),
            1.0,
            GROWTH_MAX,
        )?;
        return Ok(if top > standard {
            json!({"max_level": top, "growth": growth})
        } else {
            Value::Null
        });
    }
    let own = client["items"][key]["upgrade"]
        .as_array()
        .filter(|u| !u.is_empty())
        .ok_or(LOCKED)?;
    let upgradable = classes.as_object().into_iter().flatten().any(|(_, c)| {
        c["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|l| l == key))
    });
    if !upgradable {
        return Err(LOCKED.into());
    }
    let mut out = Map::new();
    for (t, x) in changes {
        // the last row of a type counts, as in Python's dict
        let Some(standard) = own.iter().rev().find(|u| u["type"] == t.as_str()) else {
            continue;
        };
        let x = rounded(Some(x), 0.0, 100.0)?;
        if Some(x) != standard["percent"].as_f64() {
            out.insert(t.clone(), json!(x));
        }
    }
    Ok(if out.is_empty() {
        Value::Null
    } else {
        Value::Object(out)
    })
}

/// `assembly`: the recipes in the world (test recipes left out), the world's own first.
fn recipes(data: &GameData) -> Result<Vec<Value>, String> {
    let base = raw(data, "recipes.json")?;
    let base = &base["recipes"];
    let world = data.load("recipes.json").map_err(|e| e.to_string())?;
    let mut rows: Vec<Value> = world["recipes"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| !k.starts_with("recipe_recipe-test"))
        .map(|(k, r)| {
            let own = base.get(k);
            let standard = own.map(|b| {
                json!({"parts": b["parts"], "result": b["result"], "duration_sec": b["duration_sec"]})
            });
            json!({"key": k, "result": r["result"], "parts": r["parts"], "duration_sec": r["duration_sec"],
                   "disabled": r.get("disabled").is_some_and(truthy), "custom": own.is_none(), "changed": Some(r) != own,
                   "standard": standard})
        })
        .collect();
    rows.sort_by_key(|r| r["custom"] != json!(true));
    Ok(rows)
}

/// `upgrades`: the upgrade classes with the standard's and the world's highest level, growth and bonuses.
fn upgrades(data: &GameData) -> Result<Value, String> {
    let client = raw(data, "client_items.json")?;
    let world = data.load("upgrades").map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (k, c) in client["upgrades"].as_object().into_iter().flatten() {
        let cfg = &world["classes"][k];
        let set = |v: &Value| v.as_object().is_some_and(|m| !m.is_empty());
        let mut changed = set(cfg);
        let mut items = Vec::new();
        for l in c["items"].as_array().into_iter().flatten() {
            let bonus = &world["bonus"][l.as_str().unwrap_or("")];
            let rows: Vec<Value> = client["items"][l.as_str().unwrap_or("")]["upgrade"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|u| {
                    let own = &u["percent"];
                    let now = bonus.get(u["type"].as_str().unwrap_or("")).unwrap_or(own);
                    json!({"type": u["type"], "standard": own, "percent": now})
                })
                .collect();
            changed |= set(bonus);
            items.push(json!({"loot": l, "bonus": rows, "changed": set(bonus)}));
        }
        let standard = standard_max(c);
        let last = c["levels"]
            .as_array()
            .and_then(|l| l.last())
            .cloned()
            .unwrap_or(Value::Null);
        out.push(json!({
            "key": k, "items": items, "fixed": fixed(k), "standard_max": standard,
            "max_level": cfg.get("max_level").cloned().unwrap_or(json!(standard)),
            "growth": cfg.get("growth").cloned().unwrap_or(json!(1.0)),
            "last": {"duration_sec": last["duration_sec"], "cost": last["cost"]},
            "changed": changed,
        }));
    }
    Ok(json!({"classes": out, "max_shown": MAX_SHOWN, "growth_max": GROWTH_MAX}))
}

/// `/api/world/section?section=assembly`.
pub fn section(data: &GameData) -> Result<Value, String> {
    let (ingredients, results) = recipe_items(data)?;
    Ok(json!({
        "recipes": recipes(data)?, "ingredients": ingredients, "results": results,
        "max_parts": PARTS_MAX, "max_results": RESULTS_MAX, "upgrades": upgrades(data)?,
    }))
}
