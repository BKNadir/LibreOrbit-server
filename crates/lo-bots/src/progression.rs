//! The pilot skill tree and the equipment upgrades (`bot/progression.py`). What they are worth is in `gear.rs`.

use crate::bot::Bot;
use crate::catalog::Currency;
use crate::gear::{counts, list};
use crate::number;
use serde_json::{Value, json};

const UPGRADE_MAX: i64 = 16;
/// The old upgrade system's uridium price of an item: the first level, then more each level.
const UPGRADE_PRICE: (i64, i64) = (3905, 435);
const COMBAT_ORDER: [&str; 25] = [
    "18a", "17", "13", "20", "2", "4", "1", "5a", "6", "18b", "11", "16a", "22a", "8", "9", "14",
    "19", "16b", "22b", "21a", "23a", "5b", "15", "21b", "23b",
];

impl Bot {
    /// Two points a level from level 5.
    pub fn skill_points(&self) -> i64 {
        let all = self.catalog().skills.as_object().into_iter().flatten();
        let total: usize = all.map(|(_, s)| list(&s["values"]).len()).sum();
        ((self.level() - 4) * 2).min(total as i64).max(0)
    }

    fn skill_order(&self) -> Vec<&'static str> {
        let mut o = COMBAT_ORDER.to_vec();
        let mut early = |all: [&'static str; 2]| {
            for s in all {
                o.retain(|x| *x != s);
                o.insert(4, s);
            }
        };
        if self.trait_of("aggression") > 0.6 {
            early(["22b", "22a"]);
        }
        if self.trait_of("frugality") > 0.6 {
            early(["23a", "9"]);
        }
        o
    }

    fn may_learn(&self, s: &Value) -> bool {
        let have = |x: &Value| {
            self.gear()["skills"][x.as_str().unwrap_or_default()]
                .as_i64()
                .unwrap_or(0)
        };
        list(&s["prerequisite"]).iter().all(|r| {
            let need = r["points"].as_i64().unwrap_or(0);
            let mut of = list(&r["skills"]).iter().map(have);
            match r["type"].as_str() {
                Some("total") => of.sum::<i64>() >= need,
                Some("each") => of.all(|n| n >= need),
                _ => true,
            }
        })
    }

    /// Spends the free points while the money lasts.
    pub fn invest_skills(&mut self) {
        if !self.may("skills") {
            return;
        }
        if self.k["gear"].get("skills").is_none() {
            self.k["gear"]["skills"] = json!({});
        }
        let catalog = self.pack.catalog.clone();
        let reserve = 2.0 + 2.0 * self.trait_of("frugality");
        let order = self.skill_order();
        let (points, mut learned) = (self.skill_points(), false);
        while counts(self.gear(), "skills").map(|s| s.1).sum::<i64>() < points {
            let next = order.iter().find_map(|sid| {
                let s = catalog.skills.get(sid)?;
                let level = self.gear()["skills"][*sid].as_i64().unwrap_or(0);
                if level >= list(&s["values"]).len() as i64 || !self.may_learn(s) {
                    return None;
                }
                let cost = &s["cost"][level as usize];
                let (credits, seprom) = (number(&cost["credits"]), number(&cost["seprom"]));
                let rich = self.credits() as f64 >= credits * reserve
                    && self.uridium() as f64 >= seprom * reserve;
                rich.then_some((*sid, level, credits, seprom))
            });
            let Some((sid, level, credits, seprom)) = next else {
                break;
            };
            // What the Seprom is worth, in uridium.
            self.pay(Currency::Credits, credits);
            if seprom != 0.0 {
                self.pay(Currency::Uridium, seprom);
            }
            self.k["gear"]["skills"][sid] = json!(level + 1);
            learned = true;
        }
        if learned {
            self.count("skill", 1);
            self.loadout_changed();
        }
    }

    /// One level more for its lasers or its shield generators, the cheaper first.
    pub fn invest_upgrades(&mut self) {
        if !self.may("upgrade") || self.level() < 6 {
            return;
        }
        if self.k["gear"].get("upgrade").is_none() {
            self.k["gear"]["upgrade"] = json!({});
        }
        let fitted = self.catalog().outfit(self.gear(), self.shield_share());
        let m = self.pack.rules.multiplier("shop_price", None);
        let reserve = 3.0 + 3.0 * self.trait_of("frugality");
        let mut choices = Vec::new();
        for (kind, n) in [
            ("laser", fitted.lasers.len()),
            ("shield", fitted.shields.len()),
        ] {
            let level = self.gear()["upgrade"][kind].as_i64().unwrap_or(0);
            if n > 0 && level < UPGRADE_MAX {
                let one = UPGRADE_PRICE.0 + UPGRADE_PRICE.1 * level;
                choices.push(((one * n as i64) as f64 * m, kind, level));
            }
        }
        choices.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)));
        for (price, kind, level) in choices {
            if self.uridium() as f64 > price * reserve && self.pay(Currency::Uridium, price) {
                self.k["gear"]["upgrade"][kind] = json!(level + 1);
                self.count("upgrade", 1);
                self.loadout_changed();
                return;
            }
        }
    }
}
