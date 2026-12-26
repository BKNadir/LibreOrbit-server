//! Particle weapons (`bot/particles.py`): cannons and slugs, drives and spools, breakers and lenses in `gear.particle`. A pilot buys each
//! quality step from the shop.

use crate::bot::Bot;
use crate::catalog::{Catalog, Currency};
use crate::gear::{counts, list};
use crate::shopping::Candidate;
use crate::{best_by, floor_div, number};
use serde_json::{Value, json};

/// The order the cannon slots are filled in, with the name of each element's cannon.
pub const ELEMENTS: [(&str, &str); 4] = [
    ("aurum", "midas"),
    ("corrosive", "nidhogg"),
    ("thermal", "helios"),
    ("electro", "indra"),
];
/// The place of an element in what a player's breakers keep off.
pub fn element_index(element: &str) -> usize {
    ELEMENTS.iter().position(|e| e.0 == element).unwrap_or(0)
}

const QUALITIES: [&str; 7] = ["c", "uc", "r", "ep", "ma", "leg", "ul"];
/// Uridium for each quality step.
const CANNON_PRICE: [f64; 7] = [1e4, 3e4, 8e4, 2e5, 5e5, 1.2e6, 3e6];
const BREAKER_PRICE: [f64; 6] = [5e3, 1.5e4, 4e4, 1e5, 2.5e5, 6e5];
const DRIVES: [&str; 3] = [
    "equipment_weapon_drive_igd-l01",
    "equipment_weapon_drive_igd-l02",
    "equipment_weapon_drive_igd-p",
];
const DRIVE_PRICE: [f64; 3] = [2e4, 1e5, 5e5];
const LENSES: [&str; 2] = ["equipment_lens_gl-chron", "equipment_lens_gl-omega"];
const LENS_PRICE: [f64; 2] = [3e4, 1.5e5];
/// The levels: cannons and breakers, then drives and lenses.
const FIRST_LEVEL: i64 = 12;
const SECOND_LEVEL: i64 = 15;

fn breaker(element: &str, order: usize) -> String {
    format!("equipment_cannon_shield_mr-{}0{}", &element[..1], order + 1)
}

fn rank(all: &[&str], v: &Value) -> usize {
    all.iter().position(|l| v == l).unwrap_or(all.len())
}

/// Takes the least of a list out.
fn drop_least(all: &mut Vec<Value>, worth: impl Fn(&Value) -> f64) {
    let least = best_by(0..all.len(), |i| -worth(&all[*i]));
    if let Some(i) = least {
        all.remove(i);
    }
}

fn slot_list<'a>(p: &'a mut Value, key: &str) -> &'a mut Vec<Value> {
    if !p[key].is_array() {
        p[key] = json!([]);
    }
    p[key].as_array_mut().expect("a list")
}

/// A drive in a free slot, or in place of the weakest.
fn equip_drive(p: &mut Value, loot: &str, room: usize) {
    let all = slot_list(p, "drives");
    if all.len() >= room && !all.is_empty() {
        drop_least(all, |d| rank(&DRIVES, d) as f64);
    }
    all.push(json!(loot));
}

struct Room {
    cannons: usize,
    breakers: usize,
    drives: usize,
    lenses: usize,
}

impl Catalog {
    fn particle_room(&self, ship: &str) -> Room {
        let slots = &self.client_items[ship]["slots"];
        let n = |k: &str| slots[k].as_u64().unwrap_or(0) as usize;
        Room {
            cannons: n("cannons"),
            breakers: n("cannon_shields"),
            drives: n("drives"),
            lenses: n("lenses"),
        }
    }
}

impl Bot {
    /// The empty slots of a gear that has none yet.
    pub(crate) fn fit_particle_slots(&mut self) {
        let p = &mut self.k["gear"]["particle"];
        for (key, empty) in [
            ("cannons", json!({})),
            ("breakers", json!([])),
            ("drives", json!([])),
            ("lenses", json!([])),
        ] {
            if p.get(key).is_none() {
                p[key] = empty;
            }
        }
    }

    fn particle_room(&self) -> Room {
        let ship = self.gear()["ship"].as_str().unwrap_or_default();
        self.catalog().particle_room(ship)
    }

    /// The power a change of the particle weapons adds.
    fn particle_gain(&mut self, change: impl Fn(&mut Value)) -> f64 {
        let power = self.value().power;
        let mut gear = self.gear().clone();
        change(&mut gear["particle"]);
        let with = self.catalog().values(&gear, self.shield_share());
        (with.power - power).max(0.0)
    }

    /// The next quality of each cannon, a breaker, a drive, a lens.
    pub(crate) fn particle_candidates(&mut self) -> Vec<Candidate> {
        if !self.may("particle") || !self.may("shop") {
            return Vec::new();
        }
        self.fit_particle_slots();
        let catalog = self.pack.catalog.clone();
        let table = &catalog.particle;
        let room = self.particle_room();
        let (level, power) = (self.level(), self.value().power);
        let m = self.pack.rules.multiplier("shop_price", None);
        let fights = if self.may("pvp") {
            0.6 + 0.8 * self.trait_of("aggression")
        } else {
            0.3
        };
        let p = self.gear()["particle"].clone();
        let mut out = Vec::new();
        let mut offer = |gain: f64, price: f64, loot: &str| {
            if gain > 0.0 {
                out.push(Candidate::new(gain, Currency::Uridium, price * m, loot));
            }
        };
        if level >= FIRST_LEVEL {
            for (element, kind) in ELEMENTS.into_iter().take(room.cannons) {
                let have = p["cannons"][element].as_str();
                let known = have.and_then(|l| table["cannons"].get(l));
                let next = known.map_or(0, |c| rank(&QUALITIES, &c["quality"]) + 1);
                if next >= QUALITIES.len() {
                    continue;
                }
                let loot = format!("equipment_weapon_cannon_{}-{kind}", QUALITIES[next]);
                let mut gain = self.particle_gain(|x| x["cannons"][element] = json!(loot.clone()));
                if have.is_none() {
                    // Another kind: its own effect and slugs.
                    gain = gain.max(power * 0.01);
                }
                offer(gain, CANNON_PRICE[next], &loot);
            }
            let fitted = list(&p["breakers"]);
            if room.breakers > 0 && fitted.len() < room.breakers {
                offer(
                    power * 0.01 * fights,
                    BREAKER_PRICE[0],
                    &breaker("aurum", 0),
                );
            } else if room.breakers > 0 {
                let row = |l: &Value| &table["breakers"][l.as_str().unwrap_or_default()];
                let low = best_by(fitted, |l| -number(&row(l)["order"])).map(row);
                if let Some(low) = low {
                    let o = number(&low["order"]) as usize + 1;
                    if o < BREAKER_PRICE.len() {
                        let element = low["element"].as_str().unwrap_or("aurum");
                        let gain = power * 0.006 * (o + 1) as f64 * fights;
                        offer(gain, BREAKER_PRICE[o], &breaker(element, o));
                    }
                }
            }
        }
        if level >= SECOND_LEVEL {
            let fitted = list(&p["drives"]);
            let next = if fitted.len() < room.drives {
                0
            } else {
                fitted.iter().map(|d| rank(&DRIVES, d)).min().unwrap_or(0) + 1
            };
            if room.drives > 0
                && let Some(loot) = DRIVES.get(next)
            {
                let gain = self.particle_gain(|x| equip_drive(x, loot, room.drives));
                offer(gain, DRIVE_PRICE[next], loot);
            }
            let fitted = list(&p["lenses"]);
            if room.lenses > 0 && fitted.len() < room.lenses {
                offer(power * 0.005 * fights, LENS_PRICE[0], LENSES[0]);
            } else if room.lenses > 0 && fitted.iter().any(|l| l == LENSES[0]) {
                offer(power * 0.005 * fights, LENS_PRICE[1], LENSES[1]);
            }
        }
        out
    }

    /// A particle item bought or found goes to its slot -> was it one?
    pub(crate) fn equip_particle(&mut self, loot: &str) -> bool {
        self.fit_particle_slots();
        let catalog = self.pack.catalog.clone();
        let table = &catalog.particle;
        let room = self.particle_room();
        let p = &mut self.k["gear"]["particle"];
        if let Some(new) = table["cannons"].get(loot) {
            let element = new["element"].as_str().unwrap_or_default();
            let slot = &mut p["cannons"][element];
            let have = slot.as_str().and_then(|l| table["cannons"].get(l));
            if have.is_none_or(|h| number(&new["base"]) >= number(&h["base"])) {
                *slot = json!(loot);
            }
        } else if table["breakers"].get(loot).is_some() {
            let all = slot_list(p, "breakers");
            if all.len() >= room.breakers.max(1) {
                drop_least(all, |l| {
                    let row = &table["breakers"][l.as_str().unwrap_or_default()];
                    number(&row["order"]) * 1e6 + number(&row["defense"])
                });
            }
            all.push(json!(loot));
        } else if table["drives"].get(loot).is_some() {
            equip_drive(p, loot, room.drives.max(1));
        } else if table["lenses"].get(loot).is_some() {
            let all = slot_list(p, "lenses");
            if all.len() >= room.lenses.max(1) {
                drop_least(all, |l| rank(&LENSES, l) as f64);
            }
            all.push(json!(loot));
        } else {
            return false;
        }
        self.loadout_changed();
        true
    }

    /// `n` of an ammunition for at most 15 % of the money, when it has `reserve` times the price.
    fn buy_particle_ammo(&mut self, loot: &str, n: f64, reserve: f64) -> bool {
        let Some((currency, price)) = self.catalog().price(loot, 0) else {
            return false;
        };
        let has = self.money(currency);
        if has <= price * reserve * (1.0 + self.trait_of("frugality")) {
            return false;
        }
        let n = n.min(floor_div(has * 0.15, price.max(1e-9))).trunc();
        let bought = n > 0.0 && self.pay(currency, n * price);
        if bought {
            self.restock(loot, n);
        }
        bought
    }

    /// Slugs for its cannons, spools for its drives.
    pub fn resupply_particles(&mut self) {
        if !self.may("particle") || !self.may("shop") {
            return;
        }
        self.fit_particle_slots();
        let catalog = self.pack.catalog.clone();
        let mine = self.gear()["particle"].clone();
        for (element, _) in mine["cannons"].as_object().into_iter().flatten() {
            let slugs = catalog.particle["slugs"].as_object().into_iter().flatten();
            let mut fits: Vec<(&String, f64)> = slugs
                .filter(|(_, v)| v["element"] == **element)
                .map(|(l, v)| (l, number(&v["multiplier"])))
                .collect();
            if fits.iter().map(|f| self.stock(f.0)).sum::<i64>() >= 50 {
                continue;
            }
            fits.sort_by(|a, b| b.1.total_cmp(&a.1));
            for (loot, _) in fits {
                if self.buy_particle_ammo(loot, 150.0, 200.0) {
                    break;
                }
            }
        }
        let drives = list(&mine["drives"]).len();
        let mut spools: Vec<(&String, f64)> = catalog.particle["gsp"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(l, v)| (l, number(v)))
            .collect();
        let left: i64 = spools.iter().map(|s| self.stock(s.0)).sum();
        if drives > 0 && left < 20 * drives as i64 {
            spools.sort_by(|a, b| b.1.total_cmp(&a.1));
            for (loot, _) in spools {
                if self.buy_particle_ammo(loot, 40.0 * drives as f64, 400.0) {
                    break;
                }
            }
        }
    }

    /// The breakers' points against a cannon of an element.
    pub fn breaker_defense(&self, element: &str) -> f64 {
        let table = &self.catalog().particle["breakers"];
        let on = list(&self.gear()["particle"]["breakers"]).iter();
        on.filter_map(|l| table.get(l.as_str()?))
            .filter(|b| b["element"] == element)
            .map(|b| number(&b["defense"]))
            .sum()
    }

    pub fn lens_defense(&self) -> f64 {
        let table = &self.catalog().particle["lenses"];
        let on = list(&self.gear()["particle"]["lenses"]).iter();
        on.filter_map(|l| table.get(l.as_str()?))
            .map(|b| number(&b["defense"]))
            .sum()
    }

    pub fn shell(&self) -> lo_world::msg::Shell {
        lo_world::msg::Shell {
            points: ELEMENTS.map(|e| self.breaker_defense(e.0)),
            lens: self.lens_defense(),
        }
    }

    /// The cannon and the slug that do the most damage among those it has slugs for.
    pub fn pick_slug(&self) -> Option<(String, String)> {
        let p = &self.catalog().particle;
        let mut all = Vec::new();
        for (element, loot) in self.gear()["particle"]["cannons"]
            .as_object()
            .into_iter()
            .flatten()
        {
            let Some(loot) = loot.as_str() else { continue };
            let Some(cannon) = p["cannons"].get(loot) else {
                continue;
            };
            for (slug, v) in p["slugs"].as_object().into_iter().flatten() {
                if v["element"] == **element && self.stock(slug) > 0 {
                    let score = number(&cannon["base"]) * number(&v["multiplier"]);
                    all.push((score, loot.to_string(), slug.clone()));
                }
            }
        }
        best_by(all, |x| x.0).map(|(_, cannon, slug)| (cannon, slug))
    }

    /// How many drives of each kind, for the field.
    pub fn fitted_drives(&self) -> Vec<&str> {
        let table = &self.catalog().particle["drives"];
        let on = list(&self.gear()["particle"]["drives"]).iter();
        on.filter_map(Value::as_str)
            .filter(|l| table.get(l).is_some())
            .collect()
    }

    /// All it owns of a kind of item.
    pub fn owned(&self, kind: &str) -> i64 {
        counts(self.gear(), kind).map(|(_, n)| n).sum()
    }
}
