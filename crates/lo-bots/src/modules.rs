//! Ship modules and Quantum Fluid Cores (`bot/modules.py`): what is bought or found goes in `gear.modules` and `gear.qfc`. What they are
//! worth is in `gear.rs`.

use crate::bot::Bot;
use crate::catalog::Currency;
use crate::gear::{list, weight};
use crate::shopping::Candidate;
use crate::{number, round_to};
use lo_core::pyrandom::Random;
use lo_game::qfc::Qfc;
use lo_save::truthy;
use serde_json::{Value, json};

/// The level a pilot buys modules from.
const LEVEL: i64 = 12;
const MAX_KEPT: usize = 12;
const SHARD: &str = "resource_unstable-shard";
/// It buys an Echo key, or Luminaflux, with that many times the price.
const KEY_RESERVE: f64 = 3.0;
const FORGE_RESERVE: f64 = 4.0;

/// One attribute of a core: the first from its own list, none twice.
fn core_attribute(qfc: &Qfc, loot: &str, have: &[Value], r: &mut Random) -> Value {
    let pool = if have.is_empty() {
        &qfc.d["initial_attributes"]
    } else {
        &qfc.d["extra_attribute"]
    };
    let free: Vec<&Value> = list(&pool[Qfc::kind(loot)])
        .iter()
        .filter(|a| !have.iter().any(|h| h[0] == **a))
        .collect();
    let ((lo, hi), _, _) = qfc.ranges(loot, have.is_empty());
    let name = *r.choice(&free);
    json!([name, round_to(r.uniform(lo, hi), 2)])
}

impl Bot {
    /// A ship module bought or found -> was it one? An unstable one is rolled, and recycled when it fits none of its ships.
    pub(crate) fn equip_module(&mut self, loot: &str) -> bool {
        let catalog = self.pack.catalog.clone();
        let all = &catalog.modules;
        if all.info(loot).is_none() {
            return false;
        }
        let mut m = json!({"loot": loot});
        if all.unstable(loot) {
            let rolled = all.roll(loot, &mut self.r);
            m["attribute"] = rolled["attribute"].clone();
            m["ships"] = rolled["ships"].clone();
            let owned = self.hangar();
            let fits = list(&m["ships"])
                .iter()
                .any(|s| owned.iter().any(|o| s == o));
            if !fits {
                let refund = number(&all.restab(loot)["refund"]) as i64;
                self.stock_add(SHARD, refund);
                self.count("module_recycled", 1);
                return true;
            }
        }
        let gear = &mut self.k["gear"];
        if !gear["modules"].is_array() {
            gear["modules"] = json!([]);
        }
        let ship = gear["ship"].as_str().unwrap_or_default().to_string();
        if let Some(kept) = gear["modules"].as_array_mut() {
            kept.push(m);
            if kept.len() > MAX_KEPT {
                // Those that count on no ship here go first.
                let worth = |m: &Value| catalog.module_effect(m, &ship).map_or(0.0, |e| weight(&e));
                kept.sort_by(|a, b| worth(b).total_cmp(&worth(a)));
                kept.truncate(MAX_KEPT);
            }
        }
        self.count("module", 1);
        self.loadout_changed();
        true
    }

    /// The modules sold for its ship that would help.
    pub(crate) fn module_candidates(&mut self) -> Vec<Candidate> {
        if self.level() < LEVEL || !self.may("shop") {
            return Vec::new();
        }
        let catalog = self.pack.catalog.clone();
        let power = self.value().power;
        let gear = self.gear().clone();
        let share = self.shield_share();
        let m = self.pack.rules.multiplier("shop_price", None);
        let mut out = Vec::new();
        for (loot, info) in catalog.modules.all() {
            let here = list(&info["ships"]).contains(&gear["ship"]);
            let have = list(&gear["modules"]).iter().any(|m| m["loot"] == *loot);
            if info.get("unstable").is_some() || !here || have {
                continue;
            }
            let Some((currency, price)) = catalog.price(loot, 0) else {
                continue;
            };
            let mut with = gear.clone();
            let mut all = list(&gear["modules"]).to_vec();
            all.push(json!({"loot": loot}));
            with["modules"] = json!(all);
            let mut gain = catalog.values(&with, share).power - power;
            let e = &info["effects"];
            let side = ["pvp", "ep", "honor"].iter().any(|k| truthy(&e[*k]));
            if gain <= 0.0 && side {
                // Not in the power.
                let liked = if truthy(&e["pvp"]) {
                    1.0 + self.trait_of("aggression")
                } else {
                    1.0
                };
                gain = power * 0.004 * liked;
            }
            if gain > 0.0 {
                out.push(Candidate::new(gain, currency, price * m, loot));
            }
        }
        out
    }

    /// The Echo chest of a boss level of the Deep Space Echoes, with a key it has or buys -> what was inside.
    pub fn echo_chest(&mut self, level: i64) -> Vec<(String, i64)> {
        let catalog = self.pack.catalog.clone();
        let Some(chest) = catalog.qfc.echo_box(level).filter(|_| self.may("booty")) else {
            return Vec::new();
        };
        let key = catalog.boxes[&chest]["key"].as_str().unwrap_or_default();
        if self.stock(key) <= 0 {
            let Some((_, price)) = catalog.price(key, 0).filter(|_| self.may("shop")) else {
                return Vec::new();
            };
            let price = price * self.pack.rules.multiplier("shop_price", None);
            if (self.uridium() as f64) < price * KEY_RESERVE || !self.pay(Currency::Uridium, price)
            {
                return Vec::new();
            }
            self.stock_add(key, 1);
        }
        self.open_box(&chest)
    }

    /// A core from a chest, bound to the ship the pilot flies.
    pub(crate) fn add_core(&mut self, loot: &str) -> bool {
        let catalog = self.pack.catalog.clone();
        if catalog.qfc.d["kinds"].get(loot).is_none() {
            return false;
        }
        let first = core_attribute(&catalog.qfc, loot, &[], &mut self.r);
        let gear = &mut self.k["gear"];
        let core = json!({"loot": loot, "ship": gear["ship"], "level": 1, "attributes": [first]});
        match gear["qfc"].as_array_mut() {
            Some(all) => all.push(core),
            None => gear["qfc"] = json!([core]),
        }
        self.count("qfc", 1);
        self.loadout_changed();
        true
    }

    /// One level at the Hyperforge for the cheapest core of its ship.
    pub fn forge(&mut self) -> bool {
        if !self.may("shop") {
            return false;
        }
        let catalog = self.pack.catalog.clone();
        let qfc = &catalog.qfc;
        let gear = self.gear();
        let cost = |c: &Value| {
            let level = c["level"].as_i64().unwrap_or(0);
            qfc.cost(c["loot"].as_str().unwrap_or_default(), level)
                .filter(|n| *n != 0)
        };
        let mut best: Option<(i64, usize)> = None;
        for (i, c) in list(&gear["qfc"]).iter().enumerate() {
            if c["ship"] == gear["ship"]
                && let Some(n) = cost(c)
                && best.is_none_or(|b| n < b.0)
            {
                best = Some((n, i));
            }
        }
        let Some((need, i)) = best else {
            return false;
        };
        let alloy = qfc.d["luminaflux"].as_str().unwrap_or_default();
        let have = self.stock(alloy);
        if have < need {
            let Some((_, price)) = catalog.price(alloy, 0) else {
                return false;
            };
            let price =
                (need - have) as f64 * price * self.pack.rules.multiplier("shop_price", None);
            if (self.uridium() as f64) < price * FORGE_RESERVE
                || !self.pay(Currency::Uridium, price)
            {
                return false;
            }
        }
        self.stock_add(alloy, -need.min(have));
        let core = &mut self.k["gear"]["qfc"][i];
        let loot = core["loot"].as_str().unwrap_or_default().to_string();
        let level = core["level"].as_i64().unwrap_or(0) + 1;
        core["level"] = json!(level);
        let r = &mut self.r;
        if let Some(all) = core["attributes"].as_array_mut() {
            for (n, a) in all.iter_mut().enumerate() {
                let (_, (lo, hi), top) = qfc.ranges(&loot, n == 0);
                a[1] = json!(round_to((number(&a[1]) + r.uniform(lo, hi)).min(top), 2));
            }
            let opens = list(&qfc.d["unlocked_levels"]).contains(&json!(level));
            if opens && (all.len() as f64) < number(&qfc.d["max_attributes"]) {
                let more = core_attribute(qfc, &loot, all, r);
                all.push(more);
            }
        }
        self.count("forge", 1);
        self.loadout_changed();
        true
    }
}
