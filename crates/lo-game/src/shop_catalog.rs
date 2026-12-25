//! `worlds.catalog`: the standard shop catalog for the World Editor (no profile, no world): category -> items with
//! their price, currency and whether the price is fixed by its own rule (drones, P.E.T. products, fuel).

use lo_core::Layout;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

fn read(layout: &Layout, f: &str) -> Value {
    std::fs::read_to_string(layout.data.join(f))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null)
}

fn truthy(v: Option<&Value>) -> bool {
    v.is_some_and(lo_core::settings::truthy)
}

fn thousands(n: f64) -> String {
    let s = format!("{}", n as i64);
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn update_item(it: &mut Map<String, Value>, price: f64, currency: &str, cost: String) {
    it.insert("price".into(), json!([price]));
    it.insert("currency".into(), json!(currency));
    it.insert("cost".into(), json!(cost));
}

/// The catalog (`worlds.catalog`).
pub fn catalog(layout: &Layout) -> Value {
    let responses = read(layout, "defaults/responses.json");
    let items = read(layout, "items.json");
    let prices = read(layout, "prices.json");
    let pet = items["pet"].clone();
    let mut lists: Vec<(String, Vec<Map<String, Value>>)> = Vec::new();
    let mut index: HashMap<String, (usize, usize)> = HashMap::new();
    let mut known: HashSet<String> = HashSet::new();
    let mut payment: HashMap<String, f64> = HashMap::new();
    let mut credit: HashMap<String, f64> = HashMap::new();
    let mut extra_entry: HashSet<String> = HashSet::new();
    let pp = &items["payment_prices"];
    let pay_price = |cat: &str, loot: &str| -> f64 {
        pp["special"]
            .get(loot)
            .or_else(|| pp.get(cat))
            .or_else(|| pp.get("default"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    };
    for e in responses["ShopItemListRequest"]
        .as_array()
        .into_iter()
        .flatten()
    {
        for m in e["response"].as_array().into_iter().flatten() {
            if m["_m"] != "ShopItemListCommand" {
                continue;
            }
            let cat = m["category"].as_str().unwrap_or("").to_string();
            let known_cat = lists.iter().position(|(c, _)| *c == cat);
            let ci = known_cat.unwrap_or_else(|| {
                lists.push((cat.clone(), Vec::new()));
                lists.len() - 1
            });
            for it in m["itemList"].as_array().into_iter().flatten() {
                let Some(obj) = it.as_object() else { continue };
                let loot = obj.get("lootId").and_then(Value::as_str).unwrap_or("");
                // Python keeps the first command's list per category (`setdefault`), but the catalog and the
                // payment set see every command's items.
                if known_cat.is_none() {
                    let at = lists[ci].1.len();
                    lists[ci].1.push(obj.clone());
                    index.entry(loot.to_string()).or_insert((ci, at));
                }
                known.insert(loot.to_string());
                if obj.get("cost").and_then(Value::as_str) == Some("Payment")
                    || truthy(obj.get("isPaymentItem"))
                {
                    payment.insert(loot.to_string(), pay_price(&cat, loot));
                }
            }
        }
    }
    // The extra shop rows (items not in the save; single player).
    if let Some(extra) = items["extra_shop"].as_object() {
        for (cat, rows) in extra {
            if cat.starts_with('_') {
                continue;
            }
            let Some(ci) = lists.iter().position(|(c, _)| c == cat) else {
                continue;
            };
            for x in rows.as_array().into_iter().flatten() {
                let loot = x.get("lootId").and_then(Value::as_str).unwrap_or("");
                extra_entry.insert(loot.to_string());
                let Some(tpl_loot) = x.get("template").and_then(Value::as_str) else {
                    continue;
                };
                if known.contains(loot) {
                    continue;
                }
                let Some(&(tci, ti)) = index.get(tpl_loot) else {
                    continue;
                };
                let mut it = lists[tci].1[ti].clone();
                let is_credit = x.get("credits").is_some();
                let amount = if is_credit {
                    x.get("credits").and_then(Value::as_f64).unwrap_or(0.0)
                } else {
                    x.get("uridium").and_then(Value::as_f64).unwrap_or(0.0)
                };
                it.insert("lootId".into(), json!(loot));
                it.insert("price".into(), json!([amount]));
                it.insert(
                    "currency".into(),
                    json!(if is_credit { "virtual" } else { "real" }),
                );
                it.insert("isPaymentItem".into(), json!(0));
                it.insert(
                    "cost".into(),
                    json!(format!(
                        "{} {}",
                        thousands(amount),
                        if is_credit { "C." } else { "U." }
                    )),
                );
                let at = lists[ci].1.len();
                lists[ci].1.push(it);
                index.insert(loot.to_string(), (ci, at));
                known.insert(loot.to_string());
            }
        }
    }
    // P.E.T. fuel on the PET/GEAR tab, at the shortcut's unit price.
    let fuel = "resource_pet-fuel";
    if let Some(ci) = lists.iter().position(|(c, _)| c == "petgear")
        && !known.contains(fuel)
        && let Some(&(tci, ti)) = index.get("ammunition_rocketlauncher_ubr-100")
    {
        let count = pet["fuel_buy"]["count"].as_f64().unwrap_or(1.0);
        let uridium = pet["fuel_buy"]["uridium"].as_f64().unwrap_or(0.0);
        let mut it = lists[tci].1[ti].clone();
        it.insert("lootId".into(), json!(fuel));
        it.insert("category".into(), json!("petgear"));
        it.insert("price".into(), json!([uridium / count]));
        it.insert("currency".into(), json!("real"));
        it.insert(
            "cost".into(),
            json!(format!("{} U.", lo_core::settings::fmt_g(uridium / count))),
        );
        let at = lists[ci].1.len();
        lists[ci].1.push(it);
        index.insert(fuel.to_string(), (ci, at));
        known.insert(fuel.to_string());
    }
    // Market balance prices.
    for (loot, r) in prices["prices"].as_object().into_iter().flatten() {
        let price = r.get("price").and_then(Value::as_f64).unwrap_or(0.0);
        if r.get("currency").and_then(Value::as_str) == Some("C") {
            payment.remove(loot);
            if let Some(&(ci, ti)) = index.get(loot) {
                let is_payment = lists[ci].1[ti].get("cost").and_then(Value::as_str)
                    == Some("Payment")
                    || truthy(lists[ci].1[ti].get("isPaymentItem"));
                if is_payment {
                    credit.insert(loot.clone(), price);
                } else {
                    update_item(
                        &mut lists[ci].1[ti],
                        price,
                        "virtual",
                        format!("{} C.", thousands(price)),
                    );
                }
            }
        } else if payment.contains_key(loot) {
            payment.insert(loot.clone(), price);
        } else if extra_entry.contains(loot)
            && let Some(&(ci, ti)) = index.get(loot)
        {
            update_item(
                &mut lists[ci].1[ti],
                price,
                "real",
                format!("{} U.", thousands(price)),
            );
        }
    }
    let drones: HashSet<String> = items["drones"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let hull = pet["hp_upgrade"]["loot"].as_str().unwrap_or("");
    let level_priced = |loot: &str| -> bool {
        for sec in ["gears", "protocols"] {
            if let Some(info) = pet[sec].get(loot)
                && info.get("price").is_some_and(|v| truthy(Some(v)))
            {
                return true;
            }
        }
        false
    };
    let mut out = Map::new();
    for (cat, rows) in &lists {
        let mut list = Vec::new();
        for it in rows {
            let loot = it.get("lootId").and_then(Value::as_str).unwrap_or("");
            let (currency, price) = if let Some(v) = payment.get(loot) {
                ("U", *v)
            } else if let Some(v) = credit.get(loot) {
                ("C", *v)
            } else {
                let c = if it.get("currency").and_then(Value::as_str) == Some("real") {
                    "U"
                } else {
                    "C"
                };
                let p = it
                    .get("price")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                (c, p)
            };
            let fixed = drones.contains(loot) || loot == hull || loot == fuel || level_priced(loot);
            list.push(
                json!({"lootId": loot, "price": price, "currency": currency, "fixed": fixed}),
            );
        }
        out.insert(cat.clone(), Value::Array(list));
    }
    Value::Object(out)
}
