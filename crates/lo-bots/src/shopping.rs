//! Shopping (`bot/goals/shopping.py`): what each purchase would gain, the ship a pilot saves for, and one trip to the shop.

use crate::abilities::kinds;
use crate::best_by;
use crate::bot::Bot;
use crate::catalog::{Catalog, Currency};
use crate::gear::{Values, counts, list};
use crate::number;
use crate::personality::{Emotion, taste};
use crate::playstyle::{Activity, Quirk, Spend};
use lo_save::truthy;
use serde_json::{Value, json};

/// Items in one trip, at most.
const TRIP_ITEMS: i64 = 15;
const DAY: f64 = 86400.0;
const FLAX: &str = "drone_flax";
const IRIS: &str = "drone_iris";
/// The roles of a ship, by what its abilities do, with the least share of the present power a pilot accepts for them.
const ROLES: [(&str, &[&str], f64); 4] = [
    ("support", &["heal_ally", "shield_ally"], 0.7),
    ("tank", &["taunt", "defense"], 0.7),
    (
        "hunter",
        &["debuff", "burst", "control", "area", "cloak"],
        0.5,
    ),
    ("runner", &["speed"], 0.7),
];

/// Something to buy, and the power it adds.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub gain: f64,
    pub currency: Currency,
    pub price: f64,
    pub loot: String,
}

impl Candidate {
    pub fn new(gain: f64, currency: Currency, price: f64, loot: &str) -> Candidate {
        Candidate {
            gain,
            currency,
            price,
            loot: loot.to_string(),
        }
    }
}

/// What to buy now, and what the pilot saves for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choice {
    pub now: Option<Candidate>,
    pub saving: Option<String>,
    /// The same with its price, unless it is only a wish.
    pub goal: Option<Candidate>,
}

/// The place of an item in the gear.
fn slot_of(c: &Catalog, loot: &str) -> &'static str {
    if c.items["lasers"].get(loot).is_some() {
        "laser"
    } else if c.items["shield_generators"].get(loot).is_some() {
        "shield"
    } else if c.items["speed_generators"].get(loot).is_some() {
        "speed"
    } else {
        "drone"
    }
}

/// The ship's roles: an escort's taunt makes it a tank, speed alone a runner.
fn ship_roles(c: &Catalog, ship: &str) -> Vec<usize> {
    let mut all: Vec<&str> = c.ship_skills(ship).flat_map(kinds).copied().collect();
    if all.contains(&"taunt") {
        all.retain(|k| *k != "shield_ally");
    }
    let fits = |i: &usize| ROLES[*i].1.iter().any(|k| all.contains(k));
    let out: Vec<usize> = (0..3).filter(fits).collect();
    if out.is_empty() && fits(&3) {
        return vec![3];
    }
    out
}

/// What a purchase would come on top of.
struct Now<'a> {
    c: &'a Catalog,
    gear: Value,
    share: f64,
    values: Values,
    money: (f64, f64),
}

impl Now<'_> {
    fn has(&self, currency: Currency) -> f64 {
        match currency {
            Currency::Credits => self.money.0,
            Currency::Uridium => self.money.1,
        }
    }

    /// An Iris can take the place of a Flax when the eight places are full.
    fn replaces_flax(&self, loot: &str) -> bool {
        replaces_flax(self.c, &self.gear["drone"], loot)
    }

    /// The new drone gets the design the others share, when the pilot can pay for it.
    fn keep_set(&self, with: &mut Value) {
        if !truthy(self.c.drone_set(&self.gear)) {
            return;
        }
        let mut all = list(&self.gear["drone_design"]["design"]).to_vec();
        let Some(first) = all.first().cloned() else {
            return;
        };
        let price = self.c.price(first.as_str().unwrap_or_default(), 0);
        if price.is_some_and(|(c, p)| self.has(c) < 2.0 * p) {
            return;
        }
        let n = counts(with, "drone").map(|(_, n)| n).sum::<i64>().max(0);
        all.resize(n as usize, first);
        with["drone_design"]["design"] = json!(all);
    }
}

fn replaces_flax(c: &Catalog, drones: &Value, loot: &str) -> bool {
    loot == IRIS && drones[FLAX].as_i64().unwrap_or(0) > 0 && !c.drone_room(drones, loot, 1)
}

fn add_one(gear: &mut Value, slot: &str, loot: &str, n: i64) {
    let have = gear[slot][loot].as_i64().unwrap_or(0);
    gear[slot][loot] = json!(have + n);
}

impl Bot {
    /// A number between 0 and 1 that stays the same for this pilot.
    fn lasting(&self, key: &str) -> f64 {
        let text = format!("{}|{key}", self.name());
        f64::from(crc32fast::hash(text.as_bytes()) % 10000) / 9999.0
    }

    // ------------------------------------------------------------ the ship it dreams of
    fn role_fit(&self, role: usize) -> f64 {
        let t = |name| self.trait_of(name);
        match role {
            0 => {
                let social = 0.15 * (self.likes(Activity::Social) - 1.0);
                0.6 * t("helpfulness") + 0.3 * t("sociability") + social
            }
            1 => 0.35 * t("patience") + 0.25 * t("loyalty") + 0.15 * (1.0 - t("risk")),
            2 => {
                let fights = 0.15 * (self.likes(Activity::Pvp) - 1.0);
                0.5 * t("aggression") + 0.35 * t("rivalry") + fights
            }
            _ => 0.35 * t("risk") + 0.2 * (1.0 - t("patience")),
        }
    }

    /// Uridium a day: its hunt, its usual hours, its packs.
    fn daily_uridium(&mut self) -> f64 {
        let hours = self.style.daily_hours.unwrap_or(4.0);
        self.income().1 * hours + self.style.wallet_week / 7.0
    }

    fn pick_wish(&mut self, now: f64) -> Value {
        let day = (now / DAY).floor() as i64;
        let next = now + DAY * (3.0 + 7.0 * self.lasting(&format!("rethink{day}")));
        let never = match self.style.spend {
            Spend::Saver => 0.04,
            Spend::Balanced => 0.12,
            Spend::Spender => 0.35,
            Spend::Impulsive => 0.6,
        };
        if self.lasting("never") < never && !self.has(Quirk::Hoarder) {
            return json!({"ship": null, "next": next});
        }
        let old = &self.k["ship_wish"]["ship"];
        if truthy(old)
            && *old != self.gear()["ship"]
            && self.lasting(&format!("switch{day}")) >= 0.25
        {
            return json!({"ship": old, "next": next});
        }
        let catalog = self.pack.catalog.clone();
        let share = self.shield_share();
        let gear = self.gear().clone();
        let base = catalog.values(&gear, share).power;
        let current = catalog.price(self.ship(), 0);
        let days = 12.0 + 48.0 * self.trait_of("patience");
        let reach = self.uridium() as f64 + self.daily_uridium() * days;
        let liked = taste(&mut self.k["personality"]);
        let season = (now / 864_000.0).floor() as i64;
        let mut best: Option<(f64, &str)> = None;
        for (ship, _) in catalog.ships() {
            let roles = ship_roles(&catalog, ship);
            let Some((Currency::Uridium, price)) = catalog.price(ship, 0) else {
                continue;
            };
            let cheaper = current.is_some_and(|(c, p)| c == Currency::Uridium && price <= p);
            if roles.is_empty() || gear["ship"] == ship || price > reach || cheaper {
                continue;
            }
            let least = roles.iter().map(|r| ROLES[*r].2).fold(1.0, f64::min);
            let mut with = gear.clone();
            with["ship"] = json!(ship);
            if catalog.values(&with, share).power < least * base {
                continue;
            }
            let fit = roles.iter().map(|r| self.role_fit(*r));
            let mut score = fit.fold(f64::NEG_INFINITY, f64::max)
                + if ship.contains(&liked) { 0.35 } else { 0.0 }
                + 0.25 * self.lasting(&format!("{ship}{season}"));
            score -= 0.25 * price / reach.max(1.0);
            if best.is_none_or(|b| score > b.0) {
                best = Some((score, ship));
            }
        }
        json!({"ship": best.map(|b| b.1), "next": next})
    }

    /// The ship with abilities this pilot keeps uridium for.
    pub fn wish(&mut self) -> Option<String> {
        if !self.may("shop") {
            return None;
        }
        let now = self.now();
        let w = &self.k["ship_wish"];
        if !w.is_object() || now >= number(&w["next"]) {
            let old = w["ship"].clone();
            let new = self.pick_wish(now);
            let ship = new["ship"].clone();
            self.k["ship_wish"] = new;
            if old != ship {
                self.candidates = None;
                if truthy(&ship) {
                    self.event("ship_wish", json!({"item": ship}));
                }
            }
        }
        let ship = self.k["ship_wish"]["ship"].as_str()?;
        (ship != self.ship()).then(|| ship.to_string())
    }

    /// The uridium it does not spend on anything else.
    pub fn held_uridium(&mut self) -> i64 {
        let Some(ship) = self.wish() else {
            return 0;
        };
        let keep = match self.style.spend {
            _ if self.has(Quirk::Hoarder) => 1.0,
            Spend::Saver => 0.95,
            Spend::Balanced => 0.85,
            Spend::Spender => 0.6,
            Spend::Impulsive => 0.4,
        };
        let price = self.catalog().price(&ship, 0).map_or(0.0, |p| p.1);
        ((self.uridium() as f64).min(price) * keep) as i64
    }

    // ------------------------------------------------------------ the offers
    /// Every purchase that has a place or is better, until the equipment changes.
    pub fn shop_candidates(&mut self) -> Vec<Candidate> {
        if self.candidates.is_none() {
            let all = self.all_candidates();
            self.candidates = Some(all);
        }
        self.candidates.clone().unwrap_or_default()
    }

    /// Its taste for a ship: the family it likes, and a lasting feeling for each other one.
    fn ship_affinity(&mut self, ship: &str) -> f64 {
        if ship.contains(&taste(&mut self.k["personality"])) {
            return 1.25;
        }
        let text = format!("{}|{ship}", self.name());
        0.92 + 0.16 * f64::from(crc32fast::hash(text.as_bytes()) % 1000) / 999.0
    }

    /// One offer. `filler`: the lasers still to buy for a new drone's empty slots. `force`: even when it adds nothing.
    fn offer(
        &mut self,
        now: &Now,
        loot: &str,
        owned: i64,
        filler: Option<(&str, i64)>,
        force: bool,
    ) -> Option<Candidate> {
        let c = now.c;
        let laser = c.items["lasers"].get(loot);
        let row = laser.unwrap_or(&c.items["shield_generators"][loot]);
        let drone = c.items["drones"].get(loot).is_some();
        let replacing = now.replaces_flax(loot);
        if truthy(&row["pet_only"])
            || drone && !replacing && !c.drone_room(&now.gear["drone"], loot, 1)
        {
            return None;
        }
        let (currency, price) = c.price(loot, owned).filter(|p| p.1 > 0.0)?;
        let mut with = now.gear.clone();
        let ship = loot.starts_with("ship_");
        if ship {
            with["ship"] = json!(loot);
        } else {
            let slot = slot_of(c, loot);
            if replacing {
                add_one(&mut with, "drone", FLAX, -1);
            }
            add_one(&mut with, slot, loot, 1);
            if slot == "drone" {
                now.keep_set(&mut with);
            }
        }
        if let Some((l, n)) = filler {
            add_one(&mut with, "laser", l, n);
        }
        let (old, new) = (&now.values, c.values(&with, now.share));
        // Never a step back.
        if new.power < old.power && !force {
            return None;
        }
        let mut power = new.power - old.power;
        if ship {
            // A ship is judged with its taste, and by its damage more than by its hull.
            let damage = |v: &Values| v.dps / v.ehp.max(1.0);
            let lean = damage(&new) / damage(old).max(1e-9);
            let flown = now.gear["ship"].as_str().unwrap_or_default();
            power = new.power * lean.powf(0.15) * self.ship_affinity(loot)
                - old.power * self.ship_affinity(flown);
        }
        let mut gain = power + 0.02 * (new.speed - old.speed) * (0.5 + self.trait_of("risk"));
        if let Some((l, n)) = filler {
            let worth = |(currency, price): (Currency, f64)| match currency {
                Currency::Credits => price,
                Currency::Uridium => price * c.exchange_rate,
            };
            let own = worth((currency, price));
            let lasers = n as f64 * c.price(l, 0).map_or(0.0, worth);
            gain *= own / (own + lasers);
        }
        (gain > 1e-6 || force).then(|| Candidate::new(gain.max(1e-3), currency, price, loot))
    }

    fn all_candidates(&mut self) -> Vec<Candidate> {
        let catalog = self.pack.catalog.clone();
        let c = &*catalog;
        let gear = self.gear().clone();
        let share = self.shield_share();
        let fitted = c.outfit(&gear, share);
        let now = Now {
            c,
            values: c.values(&gear, share),
            share,
            money: (self.credits() as f64, self.uridium() as f64),
            gear,
        };
        let mut out = Vec::new();
        let mut lasers: Vec<(&str, f64)> = c
            .lasers()
            .into_iter()
            .map(|(l, v)| (l, number(&v["damage"])))
            .collect();
        lasers.sort_by(|a, b| a.1.total_cmp(&b.1));
        let weakest = fitted
            .lasers
            .iter()
            .copied()
            .reduce(f64::min)
            .unwrap_or(0.0);
        let room = (fitted.lasers.len() as i64) < fitted.laser_slots;
        for (loot, damage) in &lasers {
            if room || *damage > weakest {
                out.extend(self.offer(&now, loot, 0, None, false));
            }
        }
        for (loot, _) in c
            .shield_generators()
            .into_iter()
            .chain(c.speed_generators())
        {
            out.extend(self.offer(&now, loot, 0, None, false));
        }
        // A drone only opens laser slots: those left empty count as filled with its best laser.
        let known = &c.items["lasers"];
        let fits = |l: &str| known.get(l).is_some_and(|v| !truthy(&v["pet_only"]));
        let spare = counts(&now.gear, "laser")
            .filter(|(l, _)| fits(l))
            .map(|(_, n)| n)
            .sum::<i64>()
            - fitted.lasers.len() as i64;
        let sold = |l: &str| lasers.iter().find(|x| x.0 == l).copied();
        let best = best_by(
            counts(&now.gear, "laser").filter_map(|(l, _)| sold(l)),
            |x| x.1,
        );
        let drones = |loot: &str| now.gear["drone"][loot].as_i64().unwrap_or(0);
        let iris = c.price(IRIS, drones(IRIS));
        let iris = iris.is_some_and(|(_, p)| now.money.1 >= p);
        let slots = |loot: &str| c.items["drones"][loot]["slot"].as_i64().unwrap_or(1);
        for loot in c.items["drones"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|d| d.0)
        {
            if loot == FLAX && iris {
                continue;
            }
            let replacing = now.replaces_flax(loot);
            let place = replacing || c.drone_room(&now.gear["drone"], loot, 1);
            if place && c.price(loot, drones(loot)).is_some() {
                let old = if replacing { slots(FLAX) } else { 0 };
                let missing = (slots(loot) - old - spare).max(0);
                let filler = best.map(|b| (b.0, missing)).filter(|f| f.1 > 0);
                out.extend(self.offer(&now, loot, drones(loot), filler, false));
            }
        }
        let owned = self.owned_ships();
        for (loot, _) in c.ships() {
            if now.gear["ship"] != loot && !owned.iter().any(|o| o == loot) {
                out.extend(self.offer(&now, loot, 0, None, false));
            }
        }
        let wanted = self.savings().or_else(|| self.wish());
        if let Some(loot) = wanted.filter(|w| !out.iter().any(|c| c.loot == *w)) {
            let tables = ["lasers", "shield_generators", "speed_generators", "drones"];
            let known = tables.iter().any(|t| c.items[*t].get(&loot).is_some());
            if known || loot.starts_with("ship_") {
                out.extend(self.offer(&now, &loot, drones(&loot), None, true));
            }
        }
        out.extend(self.extra_candidates());
        out.extend(self.launcher_candidates());
        out.extend(self.particle_candidates());
        out.extend(self.module_candidates());
        out
    }

    /// What it was told to save for.
    fn savings(&self) -> Option<String> {
        let s = self.k["savings"].as_str().filter(|s| !s.is_empty());
        s.map(str::to_string)
    }

    /// Credits and uridium an hour, hunting on its map.
    pub fn income(&mut self) -> (f64, f64) {
        let v = self.value();
        let hunt = self.catalog().evaluate_map(self.map(), v.dps, v.ehp, 0.5);
        // 25: the bonus boxes and the quests
        (hunt.per_hour[1], hunt.per_hour[2] + 25.0)
    }

    // ------------------------------------------------------------ the choice
    /// The drones to buy first: an Iris for a Flax, then the Apis and the Zeus.
    fn drone_first(&self, all: &[Candidate], uridium: f64) -> Option<Candidate> {
        let flies_flax = self.gear()["drone"][FLAX].as_i64().unwrap_or(0) > 0;
        let order = [IRIS, "drone_apis", "drone_zeus"];
        order[usize::from(!flies_flax)..].iter().find_map(|loot| {
            let has = if *loot == IRIS {
                self.uridium() as f64
            } else {
                uridium
            };
            let fits = |c: &&Candidate| {
                c.loot == *loot && c.currency == Currency::Uridium && has >= c.price
            };
            all.iter().find(fits).cloned()
        })
    }

    /// The best it can buy now, or nothing while it saves for something better.
    pub fn choose_purchase(&mut self) -> Choice {
        let mut all = self.shop_candidates();
        if all.is_empty() {
            return Choice::default();
        }
        let m = self.pack.rules.multiplier("shop_price", None);
        for c in &mut all {
            c.price *= m;
        }
        let (keep_credits, keep_uridium) = self.reserve();
        let credits = (self.credits() as f64 - self.clan_savings()).max(0.0) * (1.0 - keep_credits);
        let uridium = self.uridium() as f64 * (1.0 - keep_uridium);
        let has = |c: Currency| match c {
            Currency::Credits => credits,
            Currency::Uridium => uridium,
        };
        let rate = self.catalog().exchange_rate;
        let worth = |c: &Candidate| match c.currency {
            Currency::Credits => c.price,
            Currency::Uridium => c.price * rate,
        };
        let savings = self.savings();
        let wished = if savings.is_none() { self.wish() } else { None };
        if savings.is_none()
            && let Some(c) = self.drone_first(&all, uridium)
        {
            return Choice {
                now: Some(c),
                saving: wished,
                goal: None,
            };
        }
        if let Some(c) = self.role_candidate((credits, uridium)) {
            return Choice {
                now: Some(c),
                saving: wished,
                goal: None,
            };
        }
        let t = self.thrift();
        let reserve = 1.0 + 0.3 * t;
        let wanted = savings.as_ref().or(wished.as_ref());
        if let Some(goal) = wanted.and_then(|w| all.iter().find(|c| c.loot == *w)) {
            let saving = Some(goal.loot.clone());
            let kept = Some(goal.clone());
            let kept_for_it = wished.is_some() && self.money(goal.currency) >= goal.price;
            if has(goal.currency) >= goal.price || kept_for_it {
                return Choice {
                    now: Some(goal.clone()),
                    saving,
                    goal: kept,
                };
            }
            // What does not delay it.
            let free = all.iter().filter(|c| {
                if c.currency == goal.currency {
                    has(c.currency) - c.price >= goal.price
                } else {
                    has(c.currency) >= c.price * reserve
                }
            });
            return Choice {
                now: best_by(free, |c| c.gain).cloned(),
                saving,
                goal: kept,
            };
        }
        // With little money the gain for each credit counts, with a lot the gain itself.
        let income = self.income();
        let (hours, good) = self.shop_horizon();
        let horizon = hours * (0.6 + 0.8 * t);
        let impulse = self.whim(&all, |c| has(c.currency) >= c.price * reserve);
        let wealth = credits + uridium * rate;
        let efficiency = |c: &&Candidate| {
            c.gain * self.misjudge(&c.loot) / (worth(c) + 0.25 * wealth).max(1.0) * 1e5
        };
        let affordable = |c: &&Candidate| has(c.currency) >= c.price * reserve;
        let reachable = all.iter().filter(|c| {
            let hourly = match c.currency {
                Currency::Credits => income.0,
                Currency::Uridium => income.1,
            };
            c.price * reserve <= has(c.currency) + hourly * horizon
        });
        let goal = best_by(reachable, efficiency);
        // Otherwise the biggest gain that is out of reach, for later.
        let far = all.iter().filter(|c| !affordable(c));
        let mut saving = best_by(far, |c| c.gain * (0.5 + t) - worth(c) / 5e6);
        if goal.is_some_and(|g| !affordable(&g)) {
            saving = goal;
        }
        let kept = saving.cloned();
        let saving = kept.as_ref().map(|c| c.loot.clone());
        if let Some(i) = impulse {
            return Choice {
                now: Some(all[i].clone()),
                saving,
                goal: kept,
            };
        }
        let good_enough = match goal {
            Some(g) if !affordable(&g) => good * efficiency(&g),
            _ => f64::NEG_INFINITY,
        };
        let now = all
            .iter()
            .filter(affordable)
            .filter(|c| efficiency(c) >= good_enough);
        Choice {
            now: best_by(now, efficiency).cloned(),
            saving,
            goal: kept,
        }
    }

    /// Now and then something else than the best (a mood, a poor sense of money).
    fn whim(
        &mut self,
        all: &[Candidate],
        affordable: impl Fn(&Candidate) -> bool,
    ) -> Option<usize> {
        let of: Vec<usize> = (0..all.len()).filter(|i| affordable(&all[*i])).collect();
        if of.is_empty() || self.r.random() >= self.impulse_chance() {
            return None;
        }
        Some(*self.r.choice(&of))
    }

    /// One trip to the shop, from a first purchase on.
    pub fn shop(&mut self, first: Candidate) {
        let mut next = Some(first);
        for _ in 0..self.trip_items(TRIP_ITEMS) {
            let Some(c) = next.take() else { break };
            let catalog = self.pack.catalog.clone();
            let drones = &self.gear()["drone"];
            let replacing = replaces_flax(&catalog, drones, &c.loot);
            let drone = catalog.items["drones"].get(&c.loot).is_some();
            if drone && !replacing && !catalog.drone_room(drones, &c.loot, 1) {
                break;
            }
            if !self.pay(c.currency, c.price) {
                break;
            }
            if replacing {
                let flax = &mut self.k["gear"]["drone"];
                let left = flax[FLAX].as_i64().unwrap_or(0) - 1;
                if left > 0 {
                    flax[FLAX] = json!(left);
                } else if let Some(all) = flax.as_object_mut() {
                    all.shift_remove(FLAX);
                }
                let sold = number(&catalog.client_items[FLAX]["selling"]) as i64;
                self.k["credits"] = json!(self.credits() + sold);
            }
            self.add_item(&c.loot, 1);
            self.count("purchase", 1);
            let joy = c.gain / self.value().power.max(1.0);
            self.mood.push(Emotion::Morale, 0.12 + joy.min(0.3));
            self.event(
                "purchase",
                json!({"item": c.loot, "price": c.price, "currency": c.currency.code()}),
            );
            if c.loot.starts_with("ship_") {
                self.event("new_ship", json!({"item": c.loot}));
            }
            if self.savings().as_deref() == Some(c.loot.as_str()) {
                self.k["savings"] = Value::Null;
            }
            self.candidates = None;
            next = self.choose_purchase().now;
        }
    }
}
