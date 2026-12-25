//! The ammunition (`bot/weapons.py`): what the pilot has, what it fires at a target, what a hunt uses up, and buying more.

use crate::bot::{Bot, Gain};
use crate::catalog::Currency;
use crate::extras::{AIM1, AIM2};
use crate::lab::Part;
use crate::{floor_div, number};
use lo_save::truthy;
use serde_json::json;

pub const LCB: &str = "ammunition_laser_lcb-10";
pub const MCB25: &str = "ammunition_laser_mcb-25";
pub const MCB50: &str = "ammunition_laser_mcb-50";
pub const RSB: &str = "ammunition_laser_rsb-75";
pub const UCB: &str = "ammunition_laser_ucb-100";
/// Standard, and direct damage.
pub const MINES: [&str; 2] = ["ammunition_mine_acm-01", "ammunition_mine_ddm-01"];
/// The weakest first.
pub const ROCKETS: [&str; 4] = [
    "ammunition_rocket_r-310",
    "ammunition_rocket_plt-2026",
    "ammunition_rocket_plt-2021",
    "ammunition_rocket_plt-3030",
];
const EMP: &str = "ammunition_specialammo_emp-01";
/// What slows or freezes another pilot.
pub const SLOWERS: [&str; 2] = [
    "ammunition_specialammo_dcr-250",
    "ammunition_specialammo_r-ic3",
];
const TARGETER: &str = "tech_precision-targeter";
/// An alien that takes longer than this with LCB-10 is a tough one.
pub(crate) const HARD_SEC: f64 = 90.0;
/// The share of the time spent firing.
const FIRING: f64 = 0.35;

/// What a hunt fires, and the damage per second it makes.
#[derive(Clone, Debug, Default)]
pub struct HuntPlan {
    pub laser: Option<&'static str>,
    pub rocket: Option<&'static str>,
    pub launcher: Option<&'static str>,
    pub dps: f64,
    pub laser_dps: f64,
    /// An AIM CPU works: ten Xenomit a shot.
    pub aim: bool,
}

impl Bot {
    // ------------------------------------------------------------ the stock
    pub fn stock(&self, loot: &str) -> i64 {
        self.k["stock"][loot].as_i64().unwrap_or(0)
    }

    /// Puts whole items in the stock, or takes them out; nothing left, no entry.
    pub fn stock_add(&mut self, loot: &str, n: i64) {
        let left = self.stock(loot) + n;
        if left != 0 {
            self.k["stock"][loot] = json!(left);
        } else if let Some(all) = self.k["stock"].as_object_mut() {
            all.shift_remove(loot);
        }
    }

    /// Fires `n` rounds, as many as there are -> how many.
    pub fn spend(&mut self, loot: &str, n: f64) -> f64 {
        if self.pack.rules.switch("infinite_ammo") {
            return n.min(self.stock(loot) as f64).max(0.0);
        }
        let part = self.spent_parts.entry(loot.to_string()).or_default();
        let v = n + *part;
        *part = v - v.trunc();
        let n = (v as i64).min(self.stock(loot));
        if n > 0 {
            self.stock_add(loot, -n);
        }
        n as f64
    }

    /// Wins or buys rounds; the parts of one add up.
    pub fn restock(&mut self, loot: &str, n: f64) {
        let part = self.won_parts.entry(loot.to_string()).or_default();
        let v = n + *part;
        *part = v - v.trunc();
        if v as i64 > 0 {
            self.stock_add(loot, v as i64);
        }
    }

    // ------------------------------------------------------------ choice
    pub fn has_laser(&mut self) -> bool {
        self.pick_laser(0.0, false).is_some()
    }

    /// The laser ammunition for a target of `ehp` effective hit points, or for a pilot.
    pub fn pick_laser(&mut self, ehp: f64, pvp: bool) -> Option<&'static str> {
        let frugal = self.thrift();
        let dps = self.value().dps;
        let has = |l: &&'static str| self.stock(l) > 0;
        if self.may("custom_ammunition") {
            if pvp && let Some(l) = [RSB, UCB, MCB50, MCB25].into_iter().find(has) {
                return Some(l);
            }
            if ehp != 0.0 && dps > 0.0 && ehp / dps > HARD_SEC {
                let best = frugal < 0.5 || ehp / dps > 3.0 * HARD_SEC;
                let strong = [UCB, MCB50].into_iter().filter(|_| best);
                if let Some(l) = strong.chain([MCB25]).find(has) {
                    return Some(l);
                }
            }
        }
        [LCB, MCB25, MCB50, UCB, RSB].into_iter().find(has)
    }

    pub fn pick_rocket(&self) -> Option<&'static str> {
        let mut all = ROCKETS.into_iter().rev();
        all.find(|r| self.may("rocket") && self.stock(r) > 0)
    }

    pub fn pick_mine(&self) -> Option<&'static str> {
        let mut all = MINES.into_iter();
        all.find(|m| self.may("mine") && self.stock(m) > 0)
    }

    pub fn rocket_cooldown(&self) -> f64 {
        let usual = number(&self.catalog().combat()["rocket_cooldown_ms"]) / 1000.0;
        let extras = &self.gear()["extras"];
        let faster = extras.get(crate::extras::ROCKET_CPU).is_some();
        usual * if faster { 0.5 } else { 1.0 }
    }

    fn rocket_dps(&self, rocket: &str) -> f64 {
        let c = self.catalog();
        let r = &c.items["rockets"][rocket];
        let hit = r["hit"]
            .as_f64()
            .unwrap_or_else(|| number(&c.combat()["rocket_hit_chance"]));
        number(&r["damage"]) * 0.92 * hit / self.rocket_cooldown()
    }

    pub(crate) fn laser_multiplier(&self, loot: &str) -> f64 {
        self.catalog().items["laser_ammo"][loot]["multiplier"]
            .as_f64()
            .unwrap_or(1.0)
    }

    fn fitted_lasers(&self) -> f64 {
        let fitted = self.catalog().outfit(self.gear(), self.shield_share());
        fitted.lasers.len().max(1) as f64
    }

    // ------------------------------------------------------------ hunting off the map
    /// What it fires at aliens of `ehp` effective hit points.
    pub fn hunt_plan(&mut self, ehp: f64) -> HuntPlan {
        let v = self.value();
        let laser = self.pick_laser(ehp, false);
        let rocket = self.pick_rocket();
        let fitted = self.gear()["ammunition"].as_str().unwrap_or_default();
        let usual = self.laser_multiplier(fitted).max(1.0);
        let mut laser_dps = laser.map_or(0.0, |l| {
            v.dps * self.laser_multiplier(l) / usual * (1.0 + self.lab_bonus(Part::Laser))
        });
        let hard = v.dps > 0.0 && ehp / v.dps > HARD_SEC;
        let mut rocket_dps = rocket.map_or(0.0, |r| {
            self.rocket_dps(r) * (1.0 + self.lab_bonus(Part::Rocket))
        });
        let now = self.now();
        if rocket_dps != 0.0 && hard && (self.targeter_until > now || self.use_technology(TARGETER))
        {
            let items = &self.pack.catalog.items;
            if self.targeter_until <= now {
                let lasts = &items["technology"]["items"][TARGETER]["duration_sec"];
                self.targeter_until = now + number(lasts);
            }
            // The rockets always hit.
            let row = &items["rockets"][rocket.unwrap_or_default()];
            rocket_dps /= row["hit"].as_f64().unwrap_or(0.8);
        }
        let aim = [AIM2, AIM1]
            .into_iter()
            .find(|c| hard && self.may("extras") && self.has_extra(c))
            .filter(|_| self.cargo(3) >= 1000);
        if let Some(cpu) = aim {
            let c = self.catalog();
            let hit = number(&c.combat()["laser_hit_chance"]);
            let share = number(&c.items["extras"][cpu]["aim"]);
            laser_dps *= (1.0 - (1.0 - hit) * (1.0 - share)) / hit;
        }
        let launcher = self.pick_launcher_rocket().filter(|_| hard);
        HuntPlan {
            laser,
            rocket,
            launcher,
            dps: laser_dps + rocket_dps + launcher.map_or(0.0, |r| self.launcher_dps(r)),
            laser_dps,
            aim: aim.is_some(),
        }
    }

    /// The rounds and rockets that `ehp` hit points take -> the share there was enough for.
    pub fn consume(&mut self, ehp: f64, plan: &HuntPlan) -> f64 {
        if plan.dps <= 0.0 || ehp <= 0.0 {
            return 1.0;
        }
        let time = ehp / plan.dps;
        let mut ratio = 1.0;
        if let Some(laser) = plan.laser.filter(|_| plan.laser_dps > 0.0) {
            let lasers = self.fitted_lasers();
            let interval = number(&self.catalog().combat()["laser_interval_sec"]);
            let shots = time / interval * lasers;
            let spent = self.spend(laser, shots);
            ratio = if shots != 0.0 { spent / shots } else { 1.0 };
            if plan.aim {
                let left = self.cargo(3) - (spent / lasers * 10.0) as i64;
                self.k["cargo"]["3"] = json!(left.max(0));
            }
            self.lab_spend(Part::Laser, spent);
        }
        if let Some(rocket) = plan.rocket {
            let spent = self.spend(rocket, time * ratio / self.rocket_cooldown());
            self.lab_spend(Part::Rocket, spent);
        }
        if let Some(rocket) = plan.launcher {
            let (capacity, gap) = self.salvo();
            self.spend(rocket, time * ratio * capacity / gap);
        }
        ratio
    }

    /// The bonus boxes of an abstract hunt: the mean of their table.
    pub fn bonus_boxes(&mut self, boxes: f64) {
        let catalog = self.pack.catalog.clone();
        let table = crate::gear::list(&catalog.npc["bonus_boxes"]);
        let mut mean: Vec<(&str, f64)> = Vec::new();
        for row in table {
            let (loot, n) = (row[0].as_str().unwrap_or_default(), number(&row[1]));
            let part = n / table.len() as f64;
            match mean.iter_mut().find(|m| m.0 == loot) {
                Some(m) => m.1 += part,
                None => mean.push((loot, part)),
            }
        }
        for (loot, n) in mean {
            let won = boxes * n;
            if loot.starts_with("ammunition") {
                self.restock(loot, won);
            } else if loot == "credits" {
                let g = Gain {
                    credits: won,
                    ..Gain::default()
                };
                self.reward(Some("box"), 1.0, g);
            } else if loot == "energy" {
                self.restock("resource_extra-energy", won);
            }
        }
    }

    // ------------------------------------------------------------ buying
    /// Rounds fired in an hour of hunting.
    pub fn hourly_ammo(&self) -> f64 {
        let interval = number(&self.catalog().combat()["laser_interval_sec"]);
        3600.0 / interval * self.fitted_lasers() * FIRING
    }

    /// Up to `count` for at most `share` of the money it does not keep.
    fn buy_ammo(&mut self, loot: &str, count: f64, share: f64) -> bool {
        let Some((currency, price)) = self.catalog().price(loot, 0) else {
            return false;
        };
        let (credits, uridium) = self.reserve();
        let kept = match currency {
            Currency::Credits => credits,
            Currency::Uridium => uridium,
        };
        let budget = self.money(currency) * share * (1.0 - kept);
        let n = count.min(floor_div(budget, price.max(1e-9))).trunc();
        let bought = n > 0.0 && self.pay(currency, n * price);
        if bought {
            self.restock(loot, n);
        }
        bought
    }

    /// Buys what runs low, before it is out: LCB-10 first, then by money and character.
    pub fn resupply(&mut self) {
        if !self.may("shop") {
            return;
        }
        let mut bought = self.auto_buy();
        let t = self.thrift();
        let hourly = self.hourly_ammo();
        let level = self.level();
        let [patience, aggression, risk] =
            ["patience", "aggression", "risk"].map(|x| self.trait_of(x));
        // One after the other: each purchase leaves less for the next.
        let mut buy = |b: &mut Bot, loot: &str, count: f64, share: f64| {
            bought |= b.buy_ammo(loot, count, share);
        };
        let rich = |b: &Bot, uridium: f64| b.uridium() as f64 > uridium * (1.0 + t);
        if (self.stock(LCB) as f64) < hourly * (0.5 + t) {
            buy(self, LCB, hourly * (2.2 + 1.2 * patience), 0.6);
        }
        if self.may("rocket") && ROCKETS.iter().map(|r| self.stock(r)).sum::<i64>() < 30 {
            let affordable = |r: &&str| match self.catalog().price(r, 0) {
                Some((Currency::Credits, p)) => self.credits() as f64 > p * 400.0,
                Some((Currency::Uridium, p)) => rich(self, p * 300.0),
                None => false,
            };
            if let Some(r) = ROCKETS.into_iter().rfind(affordable) {
                buy(self, r, 100.0 + 400.0 * (1.0 - t), 0.15);
            }
        }
        if self.may("custom_ammunition") && level >= 3 {
            if self.stock(MCB25) < 200 && rich(self, 300.0) {
                buy(self, MCB25, 500.0 + 1500.0 * (1.0 - t), 0.25);
            }
            if level >= 8 && self.stock(MCB50) < 200 && rich(self, 3000.0) {
                buy(self, MCB50, 1000.0 + 3000.0 * (1.0 - t), 0.2);
            }
            if level >= 10 && self.stock(UCB) < 200 && rich(self, 8000.0) {
                buy(self, UCB, 500.0 + 1500.0 * (1.0 - t), 0.2);
            }
            if level >= 8 && aggression > 0.5 && self.stock(RSB) < 50 && rich(self, 5000.0) {
                buy(self, RSB, 200.0, 0.1);
            }
        }
        if self.may("mine")
            && level >= 8
            && aggression + risk > 0.9
            && MINES.iter().map(|m| self.stock(m)).sum::<i64>() < 5
            && rich(self, 4000.0)
        {
            let direct = self.r.random() < 0.3;
            buy(
                self,
                MINES[usize::from(direct)],
                10.0 + 20.0 * (1.0 - t),
                0.1,
            );
        }
        if self.may("extras")
            && self.may("pvp")
            && level >= 8
            && self.stock(EMP) < 2
            && rich(self, 5000.0)
            && risk < 0.7
        {
            buy(self, EMP, 5.0, 0.1);
        }
        if self.may("custom_ammunition") && self.may("pvp") && level >= 8 && rich(self, 4000.0) {
            for c in SLOWERS {
                if self.stock(c) < 3 && aggression + risk > 0.8 {
                    buy(self, c, 3.0, 0.05);
                }
            }
        }
        if bought {
            self.count("resupply", 1);
        }
    }

    /// The ore of a kind in the cargo.
    pub fn cargo(&self, ore: i64) -> i64 {
        let n = &self.k["cargo"][ore.to_string()];
        if truthy(n) { number(n) as i64 } else { 0 }
    }
}
