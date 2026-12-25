//! Refining and the laboratory (`bot/lab.py`): ores of the cargo refined and loaded on the lasers, the rockets and the shield. `k.lab` holds
//! `{part: [ore, what is left]}`: shots, rockets or seconds.

use crate::bot::Bot;
use crate::catalog::Catalog;
use crate::number;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Laser = 0,
    Rocket = 1,
    Shield = 2,
}

impl Part {
    fn key(self) -> String {
        (self as i64).to_string()
    }
}

pub const PROMETID: i64 = 4;
pub const DURANIUM: i64 = 5;
pub const PROMERIUM: i64 = 6;

fn ore(cargo: &Value, t: &str) -> i64 {
    cargo[t].as_i64().unwrap_or(0)
}

fn take(cargo: &mut Value, t: &str, n: i64) {
    let left = ore(cargo, t) - n;
    if left > 0 {
        cargo[t] = json!(left);
    } else if let Some(all) = cargo.as_object_mut() {
        all.shift_remove(t);
    }
}

impl Catalog {
    /// Up to `count` of a product, from the ores of a cargo -> how many.
    fn refine_in(&self, cargo: &mut Value, product: i64, count: i64) -> i64 {
        let recipe = &self.items["lab"]["recipes"][product.to_string()];
        let parts = || recipe.as_object().into_iter().flatten();
        let most = parts().map(|(t, n)| ore(cargo, t) / n.as_i64().unwrap_or(1).max(1));
        let n = most.fold(count, i64::min);
        if n <= 0 {
            return 0;
        }
        for (t, each) in parts() {
            take(cargo, t, each.as_i64().unwrap_or(0) * n);
        }
        let key = product.to_string();
        cargo[&key] = json!(ore(cargo, &key) + n);
        n
    }

    fn lab_bonus_of(&self, part: Part, ore: &str) -> f64 {
        number(&self.items["lab"]["bonuses"][part.key()][ore])
    }
}

impl Bot {
    /// What a loaded part gains now.
    pub fn lab_bonus(&self, part: Part) -> f64 {
        let v = &self.k["lab"][part.key()];
        if number(&v[1]) <= 0.0 {
            return 0.0;
        }
        let ore = number(&v[0]) as i64;
        self.catalog().lab_bonus_of(part, &ore.to_string())
    }

    /// Uses up shots, rockets or seconds of a load.
    pub fn lab_spend(&mut self, part: Part, n: f64) {
        let key = part.key();
        let v = &self.k["lab"][&key];
        if !v.is_array() {
            return;
        }
        let left = number(&v[1]) - n;
        if left > 0.0 {
            self.k["lab"][&key][1] = json!(left);
        } else if let Some(all) = self.k["lab"].as_object_mut() {
            all.shift_remove(&key);
        }
    }

    pub fn refine(&mut self, product: i64, count: i64) -> i64 {
        let catalog = self.pack.catalog.clone();
        let n = catalog.refine_in(&mut self.k["cargo"], product, count);
        if n > 0 {
            self.count("refining", n);
        }
        n
    }

    /// Loads ore of the cargo on a part: the same ore adds up, another one replaces it.
    fn lab_load(&mut self, part: Part, product: i64, count: i64) {
        let key = product.to_string();
        let count = count.min(ore(&self.k["cargo"], &key));
        if count <= 0 {
            return;
        }
        take(&mut self.k["cargo"], &key, count);
        let lab = &self.catalog().items["lab"];
        let minute = if part == Part::Shield {
            lab["minute_sec"].as_f64().unwrap_or(60.0)
        } else {
            1.0
        };
        let more = count as f64 * number(&lab["unit"][part.key()]) * minute;
        let v = &self.k["lab"][part.key()];
        let same = v.is_array() && number(&v[0]) as i64 == product;
        let had = if same { number(&v[1]) } else { 0.0 };
        self.k["lab"][part.key()] = json!([product, had + more]);
        self.count("lab_load", count);
    }

    fn upgrades_ore(&self) -> bool {
        if !self.may("lab") || self.level() < 4 {
            return false;
        }
        let eager = self.trait_of("ambition") * 0.5 + self.trait_of("rivalry") * 0.3;
        eager + (1.0 - self.trait_of("frugality")) * 0.4 > 0.55
    }

    /// Does Promerium gain more than Prometid with this cargo?
    fn promerium_pays(&self, need: i64) -> bool {
        let c = self.catalog();
        let mut one = self.k["cargo"].clone();
        let mut other = one.clone();
        c.refine_in(&mut one, PROMETID, need * 10);
        c.refine_in(&mut one, DURANIUM, need * 10);
        let promerium = c.refine_in(&mut one, PROMERIUM, need) as f64;
        let prometid = c.refine_in(&mut other, PROMETID, need) as f64;
        c.lab_bonus_of(Part::Laser, "6") * promerium > c.lab_bonus_of(Part::Laser, "4") * prometid
    }

    /// Loads what runs low from the cargo, before the rest is sold.
    pub fn use_lab(&mut self, hourly_ammo: f64) {
        if !self.upgrades_ore() {
            return;
        }
        if !self.k["lab"].is_object() {
            self.k["lab"] = json!({});
        }
        let low = |b: &Bot, part: Part, least: f64| {
            let v = &b.k["lab"][part.key()];
            !v.is_array() || number(&v[1]) < least
        };
        let target = hourly_ammo * (1.0 + self.trait_of("ambition"));
        if low(self, Part::Laser, target * 0.3) {
            let unit = number(&self.catalog().items["lab"]["unit"]["0"]);
            let need = (target / unit) as i64 + 1;
            if self.cargo(3) > 0 && self.promerium_pays(need) {
                self.refine(PROMETID, need * 10);
                self.refine(DURANIUM, need * 10);
                if self.refine(PROMERIUM, need) > 0 {
                    self.lab_load(Part::Laser, PROMERIUM, need);
                }
            } else {
                self.refine(PROMETID, need);
                self.lab_load(Part::Laser, PROMETID, need);
            }
        }
        if self.trait_of("risk") < 0.6 && low(self, Part::Shield, 1800.0) {
            self.refine(DURANIUM, 60);
            self.lab_load(Part::Shield, DURANIUM, 60);
        }
        if self.may("rocket") && low(self, Part::Rocket, 50.0) {
            self.refine(PROMETID, 10);
            self.lab_load(Part::Rocket, PROMETID, 10);
        }
    }
}
