//! Extras and CPUs (`bot/extras.py`): `gear.extras` holds what is installed, with the uses left of those that have some.

use crate::bot::Bot;
use crate::catalog::{Catalog, Currency, home};
use crate::number;
use crate::shopping::Candidate;
use crate::stock::{LCB, ROCKETS};
use lo_save::truthy;
use serde_json::{Map, Value, json};

/// The repair robots, the slowest first.
pub const REPAIR_BOTS: [&str; 5] = [
    "equipment_extra_repbot_rep-s",
    "equipment_extra_repbot_rep-1",
    "equipment_extra_repbot_rep-2",
    "equipment_extra_repbot_rep-3",
    "equipment_extra_repbot_rep-4",
];
pub const ROCKET_CPU: &str = "equipment_extra_cpu_rok-t01";
const CARGO_CPU: &str = "equipment_extra_cpu_g3x-crgo-x";
pub const TRADE_DRONE: &str = "equipment_extra_hmd-07";
const JUMPS: [&str; 2] = ["equipment_extra_cpu_jp-01", "equipment_extra_cpu_jp-02"];
const CLOAKS: [&str; 3] = [
    "equipment_extra_cpu_cl04k-xs",
    "equipment_extra_cpu_cl04k-m",
    "equipment_extra_cpu_cl04k-xl",
];
pub(crate) const INSTA_SHIELD: &str = "equipment_extra_cpu_ish-01";
pub(crate) const SMART_BOMB: &str = "equipment_extra_cpu_smb-01";
pub const AIM1: &str = "equipment_extra_cpu_aim-01";
pub const AIM2: &str = "equipment_extra_cpu_aim-02";
const SLOT_CPUS: [&str; 4] = [
    "equipment_extra_cpu_sle-01",
    "equipment_extra_cpu_sle-02",
    "equipment_extra_cpu_sle-03",
    "equipment_extra_cpu_sle-04",
];
pub const ADVANCED_JUMP: &str = "equipment_extra_cpu_ajp-01";
const MINE1: &str = "equipment_extra_cpu_min-t01";
const MINE2: &str = "equipment_extra_cpu_min-t02";
const BUY_LASER: &str = "equipment_extra_cpu_alb-x";
const BUY_ROCKET: &str = "equipment_extra_cpu_rb-x";
const FIRE_ROCKET: &str = "equipment_extra_cpu_arol-x";
const FIRE_LAUNCHER: &str = "equipment_extra_cpu_rllb-x";
const FIRE_CANNON: &str = "equipment_extra_cpu_rg-sl";
const FIRE_DRIVE: &str = "equipment_extra_cpu_ags-x";

fn repair_rank(loot: &str) -> Option<usize> {
    REPAIR_BOTS.iter().position(|r| *r == loot)
}

/// The uses an extra is sold with.
fn uses(c: &Catalog, loot: &str) -> i64 {
    c.items["extras"][loot]["right"].as_i64().unwrap_or(1)
}

impl Bot {
    fn extras(&mut self) -> &mut Map<String, Value> {
        let e = &mut self.k["gear"]["extras"];
        if !e.is_object() {
            *e = json!({});
        }
        e.as_object_mut().expect("an object")
    }

    pub fn has_extra(&self, loot: &str) -> bool {
        self.gear()["extras"][loot].as_i64().unwrap_or(0) > 0
    }

    /// The slots the installed SLE CPU adds.
    fn slot_bonus(&self) -> i64 {
        let all = &self.catalog().items["extras"];
        let on = SLOT_CPUS.iter().filter(|s| self.has_extra(s));
        on.map(|s| all[*s]["extra_slot"].as_i64().unwrap_or(0))
            .max()
            .unwrap_or(0)
    }

    pub fn extra_slots(&self) -> i64 {
        let ship = self.gear()["ship"].as_str().unwrap_or_default();
        let own = self.catalog().items["ships"][ship]["extra"].as_i64();
        own.filter(|n| *n != 0).unwrap_or(1) + self.slot_bonus()
    }

    fn free_slots(&self) -> i64 {
        let used = self.gear()["extras"].as_object().map_or(0, Map::len);
        self.extra_slots() - used as i64
    }

    /// Uses one: the last use empties the slot; the advanced jump takes a voucher or uridium.
    pub fn use_extra(&mut self, loot: &str) -> bool {
        if !self.has_extra(loot) {
            return false;
        }
        if loot == ADVANCED_JUMP {
            let jump = &self.pack.catalog.items["combat_items"]["advanced_jump"];
            let price = jump["price"].as_f64().unwrap_or(850.0);
            let voucher = jump["voucher"].as_str().unwrap_or_default().to_string();
            return self.spend(&voucher, 1.0) > 0.0 || self.pay(Currency::Uridium, price);
        }
        let left = self.gear()["extras"][loot].as_i64().unwrap_or(0) - 1;
        let counted = self.catalog().items["extras"][loot].get("right").is_some();
        if left <= 0 && counted {
            self.extras().shift_remove(loot);
            self.loadout_changed();
        } else {
            self.extras().insert(loot.to_string(), json!(left));
        }
        true
    }

    /// The best repair robot: 0 for none, 5 for the REP-4.
    pub fn repair_level(&self) -> usize {
        let best = REPAIR_BOTS.iter().rposition(|r| self.has_extra(r));
        best.map_or(0, |i| i + 1)
    }

    /// The time of a full repair.
    pub fn repair_sec(&mut self) -> Option<f64> {
        let best = REPAIR_BOTS.iter().rfind(|r| self.has_extra(r))?;
        let hp = self.value().hp;
        let v = &self.catalog().items["repair_robots"][*best];
        let sec = number(&v["full_repair_sec"]);
        if sec != 0.0 {
            return Some(sec);
        }
        let rate = v["hp_per_minute"].as_f64().unwrap_or(1000.0);
        Some(hp / rate.max(1.0) * 60.0)
    }

    // ------------------------------------------------------------ the shop
    /// What an extra brings, as a share of the pilot's power.
    fn extra_worth(&mut self, loot: &str) -> f64 {
        let level = self.level();
        let [risk, aggression, patience, rivalry] =
            ["risk", "aggression", "patience", "rivalry"].map(|t| self.trait_of(t));
        let when = |ok: bool, worth: f64| if ok { worth } else { 0.0 };
        if let Some(i) = repair_rank(loot) {
            let better = 0.04 * (i + 1) as f64 - 0.04 * self.repair_level() as f64;
            return better.max(0.0) * (0.6 + 0.6 * (1.0 - risk));
        }
        let none = |b: &Bot, all: &[&str]| !all.iter().any(|x| b.has_extra(x));
        match loot {
            ROCKET_CPU => when(self.may("rocket") && level >= 6, 0.06 + 0.08 * aggression),
            CARGO_CPU => when(self.may("cargo") && level >= 5, 0.08),
            TRADE_DRONE => when(self.may("cargo") && level >= 8, 0.1),
            INSTA_SHIELD | SMART_BOMB => when(level >= 12 && self.may("pvp"), 0.05 * aggression),
            AIM1 | AIM2 => {
                let xenomit = self.k["skylab"]["mod"]["XENO_MODULE"].as_i64().unwrap_or(0);
                let ok = level >= 14 && xenomit >= 3 && none(self, &[AIM1, AIM2]);
                when(ok, 0.06 * rivalry)
            }
            ADVANCED_JUMP => when(level >= 15 && none(self, &[loot]), 0.04 + 0.04 * patience),
            MINE1 | MINE2 => {
                let ok = level >= 12 && self.pick_mine().is_some() && none(self, &[MINE1, MINE2]);
                when(ok, 0.03 + when(loot == MINE2, 0.03))
            }
            BUY_LASER => when(level >= 10, 0.03),
            BUY_ROCKET => when(level >= 10 && self.may("rocket"), 0.02),
            FIRE_ROCKET | FIRE_LAUNCHER | FIRE_CANNON | FIRE_DRIVE => {
                self.fit_particle_slots();
                let p = &self.gear()["particle"];
                let drives = match loot {
                    FIRE_ROCKET => self.may("rocket"),
                    FIRE_LAUNCHER => self.launcher().is_some(),
                    FIRE_CANNON => truthy(&p["cannons"]),
                    _ => truthy(&p["drives"]),
                };
                when(drives && level >= 12, 0.015)
            }
            l if JUMPS.contains(&l) => {
                when(level >= 5 && none(self, &JUMPS), 0.05 + 0.04 * patience)
            }
            l if CLOAKS.contains(&l) => {
                let ok = level >= 8 && self.may("pvp") && none(self, &CLOAKS);
                when(ok, 0.05 * (1.0 - risk))
            }
            l if SLOT_CPUS.contains(&l) => {
                let own = self.catalog().items["extras"][l]["extra_slot"].as_i64();
                let more = own.unwrap_or(0) - self.slot_bonus();
                when(self.free_slots() <= 0 && more > 0, 0.02 * more as f64)
            }
            _ => 0.0,
        }
    }

    /// The extras worth buying, with a slot for them.
    pub(crate) fn extra_candidates(&mut self) -> Vec<Candidate> {
        if !self.may("extras") {
            return Vec::new();
        }
        let power = self.value().power;
        let free = self.free_slots();
        // A beginner does not know the CPUs yet.
        let beginner = self.level() < self.gadget_level();
        let others = [
            ROCKET_CPU,
            CARGO_CPU,
            TRADE_DRONE,
            JUMPS[0],
            JUMPS[1],
            ADVANCED_JUMP,
            CLOAKS[1],
            INSTA_SHIELD,
            SMART_BOMB,
            AIM2,
            AIM1,
            MINE2,
            MINE1,
            BUY_LASER,
            BUY_ROCKET,
            FIRE_ROCKET,
            FIRE_LAUNCHER,
            FIRE_CANNON,
            FIRE_DRIVE,
        ];
        let mut out = Vec::new();
        for loot in REPAIR_BOTS.into_iter().chain(others).chain(SLOT_CPUS) {
            let robot = repair_rank(loot).is_some();
            if self.has_extra(loot)
                || free <= 0 && !SLOT_CPUS.contains(&loot) && !robot
                || beginner && !robot
            {
                continue;
            }
            let worth = self.extra_worth(loot);
            if let Some((currency, price)) = self.catalog().price(loot, 0)
                && price > 0.0
                && worth > 0.0
            {
                out.push(Candidate::new(power * worth, currency, price, loot));
            }
        }
        out
    }

    /// Installs one: a repair robot or a slot CPU replaces the old one, a full ship drops the least useful.
    pub(crate) fn equip_extra(&mut self, loot: &str) {
        self.extras();
        let slot_cpu = SLOT_CPUS.contains(&loot);
        let family: &[&str] = if repair_rank(loot).is_some() {
            &REPAIR_BOTS
        } else if slot_cpu {
            &SLOT_CPUS
        } else {
            &[]
        };
        for l in family {
            self.extras().shift_remove(*l);
        }
        if self.free_slots() <= 0 && !slot_cpu {
            let on: Vec<String> = self.extras().keys().cloned().collect();
            let mut least: Option<(f64, String)> = None;
            for l in on {
                let w = if repair_rank(&l).is_some() {
                    1.0
                } else {
                    self.extra_worth(&l)
                };
                if least.as_ref().is_none_or(|x| w < x.0) {
                    least = Some((w, l));
                }
            }
            if let Some((_, l)) = least {
                self.extras().shift_remove(&l);
            }
        }
        let n = uses(self.catalog(), loot);
        self.extras().insert(loot.to_string(), json!(n));
        self.loadout_changed();
    }

    // ------------------------------------------------------------ in use
    /// The jump CPU that shortens a trip: to the first map of its company, or anywhere with the advanced one.
    pub fn jump_cpu(&self, target: i64) -> Option<&'static str> {
        if !self.may("extras") {
            return None;
        }
        let c = self.catalog();
        let rule = |cpu: &str| &c.items["extras"][cpu]["jump"];
        let banned = |cpu: &str, name: &str| {
            let mut all = crate::gear::list(&rule(cpu)["ban"]).iter();
            all.any(|p| p.as_str().is_some_and(|p| name.starts_with(p)))
        };
        if target == home(self.company()) {
            let name = c.links.name(self.map());
            let class = c.links.map_class(self.map());
            let goes = |cpu: &&str| {
                let maps = &rule(cpu)["maps"];
                let from = maps.is_null() || crate::gear::list(maps).iter().any(|m| *m == *class);
                self.has_extra(cpu) && from && !banned(cpu, &name)
            };
            if let Some(cpu) = JUMPS.into_iter().rfind(goes) {
                return Some(cpu);
            }
        }
        let price = c.items["combat_items"]["advanced_jump"]["price"].as_f64();
        let pays = self.uridium() as f64 > price.unwrap_or(850.0) * 3.0;
        (self.has_extra(ADVANCED_JUMP) && !banned(ADVANCED_JUMP, &c.links.name(target)) && pays)
            .then_some(ADVANCED_JUMP)
    }

    /// Escapes a stronger enemy.
    pub fn cloak(&mut self) -> bool {
        self.may("extras") && CLOAKS.iter().any(|c| self.use_extra(c))
    }

    /// What Insta-Shield and Smart Bomb add to its power against pilots.
    pub fn extras_pvp_factor(&self) -> f64 {
        let has = |l| f64::from(self.has_extra(l));
        1.0 + 0.12 * has(INSTA_SHIELD) + 0.1 * has(SMART_BOMB)
    }

    pub fn mine_cooldown_factor(&self) -> f64 {
        let all = &self.catalog().items["extras"];
        let on = [MINE1, MINE2].into_iter().filter(|c| self.has_extra(c));
        let best = on
            .map(|c| number(&all[c]["mine_cooldown"]))
            .reduce(f64::min);
        1.0 + best.unwrap_or(0.0)
    }

    /// The CPUs that buy a batch by themselves -> have they?
    pub(crate) fn auto_buy(&mut self) -> bool {
        let mut bought = false;
        for (cpu, kinds) in [(BUY_LASER, &[LCB][..]), (BUY_ROCKET, &ROCKETS[..])] {
            if !self.has_extra(cpu) {
                continue;
            }
            let rule = &self.catalog().items["extras"][cpu]["auto_pickup"];
            let (least, batch) = (number(&rule["threshold"]), number(&rule["count"]));
            if kinds.iter().map(|k| self.stock(k)).sum::<i64>() as f64 >= least {
                continue;
            }
            for k in kinds {
                if let Some((currency, price)) = self.catalog().price(k, 0)
                    && self.pay(currency, price * batch)
                {
                    self.restock(k, batch);
                    bought = true;
                    break;
                }
            }
        }
        bought
    }
}
