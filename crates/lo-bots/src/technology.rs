//! Technology items and the rocket launcher (`bot/technology.py`).

use crate::bot::Bot;
use crate::catalog::Currency;
use crate::floor_div;
use crate::number;
use crate::shopping::Candidate;

pub(crate) const SHIELDS: &str = "tech_backup-shields";
pub(crate) const REPAIR: &str = "tech_battle-repair-bot";
pub(crate) const IMPULSE: &str = "tech_chain-impulse";
pub(crate) const LEECH: &str = "tech_energy-leech";
const TARGETER: &str = "tech_precision-targeter";
/// HST-1, HST-2.
const LAUNCHERS: [&str; 2] = [
    "equipment_weapon_rocketlauncher_hst-1",
    "equipment_weapon_rocketlauncher_hst-2",
];
/// ECO-10 for credits, HSTRM-01 for uridium.
const LAUNCHER_ROCKETS: [&str; 2] = [
    "ammunition_rocketlauncher_eco-10",
    "ammunition_rocketlauncher_hstrm-01",
];

/// The Assembly's price of a technology, in uridium.
fn assembly_price(tech: &str) -> f64 {
    match tech {
        IMPULSE => 1800.0,
        LEECH => 6500.0,
        TARGETER => 250.0,
        _ => 2800.0,
    }
}

impl Bot {
    /// Makes the useful technologies it runs out of.
    pub fn make_technologies(&mut self) {
        if !self.may("technology") || self.level() < 8 {
            return;
        }
        let mut wanted = Vec::new();
        if self.may("rocket") {
            wanted.push(TARGETER);
        }
        if self.may("pvp") && self.trait_of("aggression") + self.trait_of("risk") > 0.8 {
            wanted.extend([SHIELDS, REPAIR]);
        }
        if self.level() >= 12 {
            wanted.extend([IMPULSE, LEECH]);
        }
        let reserve = 3.0 + 3.0 * self.trait_of("frugality");
        for tech in wanted {
            let price = assembly_price(tech) * self.pack.rules.multiplier("shop_price", None);
            if self.stock(tech) < 2
                && self.uridium() as f64 > price * reserve
                && self.pay(Currency::Uridium, price)
            {
                self.stock_add(tech, 1);
                self.count("assembly", 1);
            }
        }
    }

    pub fn use_technology(&mut self, tech: &str) -> bool {
        if self.stock(tech) <= 0 || !self.may("technology") {
            return false;
        }
        if !self.pack.rules.switch("infinite_technology") {
            self.stock_add(tech, -1);
        }
        self.count("technology", 1);
        true
    }

    /// The defense technologies in a fight against a pilot, one of each used.
    pub fn technology_pvp_factor(&mut self) -> f64 {
        let mut k = 1.0;
        for (tech, v) in [(SHIELDS, 0.15), (REPAIR, 0.12)] {
            if self.use_technology(tech) {
                k += v;
            }
        }
        k
    }

    // ------------------------------------------------------------ the launcher
    pub fn launcher(&self) -> Option<&str> {
        let kinds = &self.catalog().items["combat_items"]["launcher"]["kinds"];
        let on = self.gear()["launcher"].as_str();
        on.filter(|l| kinds.get(l).is_some())
    }

    pub fn pick_launcher_rocket(&self) -> Option<&'static str> {
        if !self.may("rocket") || self.launcher().is_none() {
            return None;
        }
        LAUNCHER_ROCKETS.into_iter().rfind(|r| self.stock(r) > 0)
    }

    /// Rockets in a salvo, seconds from one to the next.
    pub fn salvo(&self) -> (f64, f64) {
        let rule = &self.catalog().items["combat_items"]["launcher"];
        let on = self.launcher();
        let capacity = on.map_or(0.0, |l| number(&rule["kinds"][l]["capacity"]));
        (capacity, capacity * number(&rule["refill_sec"]) + 1.3)
    }

    pub fn launcher_dps(&self, rocket: &str) -> f64 {
        let (capacity, gap) = self.salvo();
        let row = &self.catalog().items["combat_items"]["launcher_ammo"][rocket];
        number(&row["damage"]) * capacity / gap
    }

    pub(crate) fn launcher_candidates(&mut self) -> Vec<Candidate> {
        if !self.may("rocket") || self.launcher() == Some(LAUNCHERS[1]) {
            return Vec::new();
        }
        let power = self.value().power;
        let liked = 0.6 + 0.8 * self.trait_of("aggression");
        [(LAUNCHERS[0], 8, 0.12), (LAUNCHERS[1], 10, 0.25)]
            .into_iter()
            .filter(|(l, level, _)| self.level() >= *level && self.launcher() != Some(l))
            .filter_map(|(l, _, share)| {
                let (currency, price) = self.catalog().price(l, 0)?;
                Some(Candidate::new(power * share * liked, currency, price, l))
            })
            .collect()
    }

    /// Launcher rockets: the better ones when it is rich.
    pub fn resupply_launcher(&mut self) {
        if self.launcher().is_none() || !self.may("rocket") || !self.may("shop") {
            return;
        }
        if LAUNCHER_ROCKETS.iter().map(|r| self.stock(r)).sum::<i64>() >= 50 {
            return;
        }
        let t = 1.0 + self.trait_of("frugality");
        for (rocket, currency, least) in [
            (LAUNCHER_ROCKETS[1], Currency::Uridium, 20000.0),
            (LAUNCHER_ROCKETS[0], Currency::Credits, 2_000_000.0),
        ] {
            let has = self.money(currency);
            let Some((paid_in, price)) = self.catalog().price(rocket, 0) else {
                continue;
            };
            if has > least * t {
                let n = floor_div(has * 0.1, price).min(200.0).trunc();
                if n > 0.0 && self.pay(paid_in, n * price) {
                    self.stock_add(rocket, n as i64);
                    return;
                }
            }
        }
    }
}
