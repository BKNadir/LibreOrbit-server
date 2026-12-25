//! Key boxes, boosters, the aliens' extra loot and the Assembly's recipes (`bot/loot.py`).

use crate::bot::{Bot, Gain};
use crate::catalog::{Catalog, Currency};
use crate::gear::list;
use crate::number;
use lo_game::cargo::extra_count;
use lo_game::loot::GREEN_KEY;
use lo_save::truthy;
use serde_json::{Value, json};
use std::sync::Arc;

/// A reward of several items.
const PACKAGE: &str = "package";
const ASSEMBLY_SEC: f64 = 600.0;

/// The money behind a currency's loot.
fn currency(loot: &str) -> Option<&'static str> {
    Some(match loot {
        "currency_credits" => "credits",
        "currency_uridium" => "uridium",
        "currency_experience" => "ep",
        "currency_honour" => "honor",
        _ => return None,
    })
}

/// The items of a reward row.
fn items(row: &Value) -> Vec<(&str, f64)> {
    let one = |v: &'_ Value| number(v);
    if row[0] == PACKAGE {
        list(&row[1])
            .iter()
            .map(|x| (x[0].as_str().unwrap_or_default(), one(&x[1])))
            .collect()
    } else {
        vec![(row[0].as_str().unwrap_or_default(), one(&row[1]))]
    }
}

impl Catalog {
    /// The cargo ore behind an item.
    fn ore_of(&self, loot: &str) -> Option<i64> {
        let kinds = self.items["ores"]["kinds"].as_object()?;
        let (id, _) = kinds.iter().find(|(_, l)| *l == loot)?;
        id.parse().ok()
    }

    /// What an item is worth to a bot, in credits. `depth`: a box's own keys are not counted twice.
    pub fn loot_worth(&self, loot: &str, n: f64, depth: usize) -> f64 {
        if let Some(c) = currency(loot) {
            return n * match c {
                "credits" => 1.0,
                "uridium" => self.exchange_rate,
                "ep" => 0.3,
                _ => 3.0,
            };
        }
        if let Some(ore) = self.ore_of(loot) {
            let price = self.ore_prices(0, 1.0).get(&ore).copied();
            return n * price.unwrap_or(0) as f64;
        }
        if loot.starts_with("resource_booty-key") && depth < 1 {
            let mut boxes = self.boxes.as_object().into_iter().flatten();
            let kind = boxes.find(|(_, b)| b["key"] == loot);
            return kind.map_or(0.0, |(k, _)| n * self.box_worth(k, depth + 1));
        }
        if loot.starts_with("booster_") {
            return n * 3000.0;
        }
        let Some((c, price)) = self.price(loot, 0).filter(|p| p.1 > 0.0) else {
            return 0.0;
        };
        let rate = match c {
            Currency::Credits => 1.0,
            Currency::Uridium => self.exchange_rate,
        };
        let v = n * price * rate;
        let gear = ["ship_", "equipment_", "drone_"];
        // Of no use, it would be sold.
        if gear.iter().any(|p| loot.starts_with(p)) {
            v * 0.3
        } else {
            v
        }
    }

    /// The mean worth of what a key box holds.
    pub fn box_worth(&self, kind: &str, depth: usize) -> f64 {
        let known = || self.box_worth.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = known().get(kind) {
            return *v;
        }
        let rows = list(&self.boxes[kind]["reward"]);
        let total: f64 = rows.iter().map(|r| number(&r[2])).sum();
        let worth = |r: &Value| -> f64 {
            let all = items(r).into_iter();
            all.map(|(l, n)| self.loot_worth(l, n, depth)).sum()
        };
        let sum: f64 = rows.iter().map(|r| number(&r[2]) * worth(r)).sum();
        let v = sum / if total == 0.0 { 1.0 } else { total };
        known().insert(kind.to_string(), v);
        v
    }
}

impl Bot {
    /// A reward: money is income, ore goes to the cargo, a booster starts, the rest to the equipment or the stock.
    pub fn give(&mut self, loot: &str, n: i64) {
        if let Some(c) = currency(loot) {
            let v = n as f64;
            let mut g = Gain::default();
            match c {
                "credits" => g.credits = v,
                "uridium" => g.uridium = v,
                "ep" => g.ep = v,
                _ => g.honor = v,
            }
            self.reward(Some("box"), 1.0, g);
        } else if let Some(ore) = self.catalog().ore_of(loot) {
            self.add_cargo(&[(ore, n)], false);
        } else if loot.starts_with("booster_") {
            self.start_booster(loot);
        } else {
            let gear = ["ship_", "equipment_", "ammunition_", "tech_", "drone_"];
            let fits = gear.iter().any(|p| loot.starts_with(p));
            if !(fits && self.add_item(loot, n)) {
                self.stock_add(loot, n);
            }
        }
    }

    /// Ten hours; a second one adds its time.
    fn start_booster(&mut self, loot: &str) {
        let now = self.now();
        let catalog = self.pack.catalog.clone();
        let rule = &catalog.items["boosters"];
        for (kind, v) in rule["kinds"][loot].as_object().into_iter().flatten() {
            let v = number(v);
            let cap = rule["cap"][kind].as_f64().unwrap_or(v);
            let end = number(&self.k["booster"][kind][1]).max(now);
            self.k["booster"][kind] = json!([v.min(cap), end + number(&rule["duration_sec"])]);
        }
        self.loadout_changed();
    }

    /// What `n` aliens of a type leave besides their reward.
    pub fn extra_loot(&mut self, tip: &str, n: f64) {
        let catalog = self.pack.catalog.clone();
        let times = (n as i64).min(20);
        let scale = if n > 20.0 { n / times as f64 } else { 1.0 };
        let extra = &catalog.npc["types"][tip]["extra_reward"];
        for (loot, spec) in extra.as_object().into_iter().flatten() {
            let won: i64 = (0..times)
                .map(|_| extra_count(spec, 1.0, &mut self.r))
                .sum();
            let won = won as f64 * scale;
            if won > 0.0 {
                self.give(loot, won as i64);
            }
        }
    }

    // ------------------------------------------------------------ boxes
    /// Has it the key, or does it buy a green one because the box is worth it?
    pub fn can_open(&mut self, kind: &str) -> bool {
        if !self.may("booty") {
            return false;
        }
        let catalog = self.pack.catalog.clone();
        let key = catalog.boxes[kind]["key"].as_str().unwrap_or_default();
        if self.stock(key) > 0 {
            return true;
        }
        let Some((_, price)) = catalog.price(key, 0) else {
            return false;
        };
        if key != GREEN_KEY || !self.may("shop") {
            return false;
        }
        let price = price * self.pack.rules.multiplier("shop_price", None);
        let t = self.trait_of("frugality");
        let worth = catalog.box_worth(kind, 0);
        if worth < price * catalog.exchange_rate * (0.8 + 0.8 * t)
            || (self.uridium() as f64) < price * (2.0 + 4.0 * t)
            || !self.pay(Currency::Uridium, price)
        {
            return false;
        }
        self.stock_add(key, 1);
        self.count("key_pickup", 1);
        true
    }

    /// Opens a box with its key -> what was inside.
    pub fn open_box(&mut self, kind: &str) -> Vec<(String, i64)> {
        let catalog = self.pack.catalog.clone();
        let spec = &catalog.boxes[kind];
        let key = spec["key"].as_str().unwrap_or_default();
        if self.stock(key) <= 0 {
            return Vec::new();
        }
        self.stock_add(key, -1);
        let rows: Vec<&Value> = list(&spec["reward"]).iter().collect();
        if rows.is_empty() {
            return Vec::new();
        }
        let weights: Vec<f64> = rows.iter().map(|r| number(&r[2])).collect();
        let row = self.r.choices(&rows, &weights, 1)[0];
        let out: Vec<(String, i64)> = items(row)
            .into_iter()
            .map(|(l, n)| (l.to_string(), n as i64))
            .collect();
        for (loot, n) in &out {
            self.give(loot, *n);
        }
        self.count("box_opened", 1);
        self.event("box_opened", json!({"box": spec["name"]}));
        out
    }

    /// The keyed boxes met on its map while it hunts there without a ship. `pilots`: the bots on the map.
    pub fn find_boxes(&mut self, dt: f64, pilots: usize) {
        if !self.may("booty") {
            return;
        }
        let (map, now) = (self.map(), self.now());
        let catalog = self.pack.catalog.clone();
        let mut known = catalog.boxes_on.lock().unwrap_or_else(|e| e.into_inner());
        let here = match known.get(&map) {
            Some((t, all)) if now - t <= 60.0 => all.clone(),
            _ => {
                let name = catalog.links.name(map);
                let all = Arc::new(catalog.key_boxes.spawns(&name, &catalog.calendar, now));
                known.insert(map, (now, all.clone()));
                all
            }
        };
        drop(known);
        for (kind, count) in here.iter() {
            let back = &catalog.boxes[kind]["renew_sec"];
            let gap = ((number(&back[0]) + number(&back[1])) / 2.0).max(60.0);
            let ratio = *count as f64 * dt / gap / (0.3 * pilots as f64).max(1.0);
            if self.r.random() < ratio && self.can_open(kind) {
                self.open_box(kind);
            }
        }
    }

    // ------------------------------------------------------------ the Assembly
    fn has_part(&self, part: &str, n: f64) -> bool {
        if let Some(c) = currency(part) {
            self.int(c) as f64 >= n
        } else if part.starts_with("equipment_") {
            let mut gear = self.gear().as_object().into_iter().flatten();
            gear.any(|(kind, v)| v.get(part).is_some() || kind == "launcher" && v == part)
        } else {
            self.stock(part) as f64 >= n
        }
    }

    /// Makes the most valuable of the recipes it has the materials of, once in ten minutes.
    pub fn use_assembly(&mut self) -> Option<String> {
        let now = self.now();
        if !self.may("assembly") || now < self.next_assembly {
            return None;
        }
        self.next_assembly = now + ASSEMBLY_SEC;
        let mut stock = self.k["stock"].as_object().into_iter().flatten();
        if !stock.any(|(l, _)| l.starts_with("resource_")) {
            return None;
        }
        let catalog = self.pack.catalog.clone();
        let mut best: Option<(f64, &String, &Value)> = None;
        for (key, r) in catalog.recipes.as_object().into_iter().flatten() {
            let parts = || r["parts"].as_object().into_iter().flatten();
            // Those that only take money are technologies.
            let materials = parts().any(|(p, _)| currency(p).is_none());
            let once = r["usage"] == "USABLE_ONCE" && truthy(&self.k["assembly"][key]);
            if !materials
                || key.contains("test")
                || truthy(&r["disabled"])
                || once
                || !parts().all(|(p, n)| self.has_part(p, number(n)))
            {
                continue;
            }
            let result = r["result"].as_object().into_iter().flatten();
            let earnings: f64 = result
                .map(|(l, n)| {
                    let v = catalog.loot_worth(l, number(n), 0);
                    v.max(self.black_light_worth(l))
                })
                .sum();
            let cost: f64 = parts()
                .filter(|(p, _)| !p.starts_with("resource_collectable"))
                .map(|(p, n)| catalog.loot_worth(p, number(n), 0))
                .sum();
            let gain = earnings - cost;
            if gain > best.map_or(0.0, |b| b.0) {
                best = Some((gain, key, r));
            }
        }
        let (_, key, r) = best?;
        for (part, n) in r["parts"].as_object().into_iter().flatten() {
            let n = number(n) as i64;
            if let Some(c) = currency(part) {
                self.k[c] = json!(self.int(c) - n);
            } else if part.starts_with("equipment_") {
                if self.gear()["launcher"] == **part {
                    self.k["gear"]["launcher"] = Value::Null;
                }
            } else {
                self.stock_add(part, -n);
            }
        }
        for (loot, n) in r["result"].as_object().into_iter().flatten() {
            self.give(loot, number(n) as i64);
        }
        let made = self.k["assembly"][key].as_i64().unwrap_or(0);
        self.k["assembly"][key] = json!(made + 1);
        self.count("assembly", 1);
        Some(key.clone())
    }
}
