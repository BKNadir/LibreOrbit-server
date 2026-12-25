//! The simple mode (`bot/simple.py`): the bots stay on a map that fits their level, hunt there and come back there when destroyed.

use crate::blacklight::BL_MAPS;
use crate::catalog::{Catalog, maps};
use crate::crowd::Crowd;
use crate::gear::new_gear;
use crate::number;
use crate::stock::{LCB, MCB25};
use lo_core::pyrandom::Random;
use lo_save::truthy;
use serde_json::{Value, json};

/// How many bots on each map of a class, when the pack does not say.
const PLACES: [(&str, i64); 12] = [
    ("X-1", 2),
    ("X-2", 2),
    ("X-3", 2),
    ("X-4", 2),
    ("4-X", 3),
    ("X-5", 1),
    ("X-6", 1),
    ("X-7", 1),
    ("X-8", 1),
    ("4-5", 2),
    ("5-X", 4),
    ("BL", 8),
];

/// The usual pilot of a class: ship, laser, share of the slots filled, shield generator, drones, drone, level.
type Usual = (
    &'static str,
    &'static str,
    f64,
    &'static str,
    i64,
    Option<&'static str>,
    i64,
);

const FLAX: Option<&str> = Some("drone_flax");
const IRIS: Option<&str> = Some("drone_iris");

fn usual(class: &str) -> Usual {
    match class {
        "X-2" => ("ship_piranha", "mp-1", 0.8, "a02", 0, None, 5),
        "X-3" => ("ship_nostromo", "mp-1", 1.0, "a02", 2, FLAX, 7),
        "X-4" => ("ship_bigboy", "sll-01", 1.0, "a03", 3, FLAX, 9),
        "4-X" => ("ship_vengeance", "lf-2", 1.0, "a03", 4, FLAX, 11),
        "X-5" => ("ship_goliath", "lf-2", 0.9, "b02", 6, IRIS, 13),
        "X-6" => ("ship_goliath", "lf-3", 0.9, "b02", 7, IRIS, 14),
        "X-7" => ("ship_goliath", "lf-3", 1.0, "b02", 8, IRIS, 15),
        "X-8" => ("ship_goliath", "lf-3", 1.0, "b02", 8, IRIS, 16),
        "4-5" => ("ship_goliath", "lf-3", 1.0, "b02", 8, IRIS, 17),
        "5-X" => ("ship_goliath", "lf-4", 1.0, "b02", 8, IRIS, 18),
        "BL" => ("ship_goliath", "pr-l", 1.0, "b03", 8, IRIS, 24),
        _ => ("ship_phoenix", "lf-1", 1.0, "a01", 0, None, 3),
    }
}

/// A stronger pilot has the next one, a weak one the one before.
const LASERS: [&str; 5] = ["lf-1", "mp-1", "sll-01", "lf-2", "lf-3"];
/// Several teams a map, on the Black Light.
const TEAM: (i64, i64) = (3, 4);

fn map_class(c: &Catalog, map: i64) -> String {
    let class = c.links.map_class(map);
    match class.as_str() {
        "5-1" | "5-2" | "5-3" => "5-X".to_string(),
        "BL-1" | "BL-2" | "BL-3" => "BL".to_string(),
        "4-1" | "4-2" | "4-3" | "4-4" => "4-X".to_string(),
        _ => class,
    }
}

/// The places of a pack: map and company, none on the shared maps.
pub fn places(c: &Catalog, counts: &Value) -> Vec<(i64, Option<i64>)> {
    let own: Vec<(String, i64)> = match counts.as_object().filter(|o| !o.is_empty()) {
        Some(o) => o
            .iter()
            .map(|(k, n)| (k.clone(), number(n) as i64))
            .collect(),
        None => PLACES.iter().map(|(k, n)| (k.to_string(), *n)).collect(),
    };
    let mut out = Vec::new();
    for (class, n) in own {
        for m in maps().filter(|m| map_class(c, *m) == class) {
            out.extend((0..n).map(|_| (m, c.links.company(m))));
        }
    }
    out
}

fn gear(c: &Catalog, map: i64, power: f64, r: &mut Random) -> Value {
    let class = map_class(c, map);
    let (ship, mut laser, share, shield, drones, drone, _) = usual(&class);
    if let Some(at) = LASERS.iter().position(|l| *l == laser) {
        if power >= 1.5 && at + 1 < LASERS.len() {
            laser = LASERS[at + 1];
        } else if power <= 0.6 && at > 0 {
            laser = LASERS[at - 1];
        }
    }
    let mut full = (share * power * r.uniform(0.8, 1.1)).clamp(0.25, 1.0);
    let mut count = 0;
    if drone.is_some() {
        let n = drones as f64 * power.min(1.3) * r.uniform(0.7, 1.2);
        count = (n.round_ties_even() as i64).clamp(0, 8);
    }
    let mut strong = power;
    if class == "5-X" || class == "BL" {
        // Weaker pilots would not last there.
        full = 1.0;
        count = 8;
        strong = power.max(1.4);
    }
    let row = &c.items["ships"][ship];
    let slots = number(&row["laser"]) + (count * if drone == IRIS { 2 } else { 1 }) as f64;
    let whole = |v: f64| (v.round_ties_even() as i64).max(1);
    let mut out = new_gear();
    out["ship"] = json!(ship);
    out["laser"] = json!({format!("equipment_weapon_laser_{laser}"): whole(slots * full)});
    let generators = number(&row["generators"]);
    out["shield"] = json!({format!("equipment_generator_shield_sg3n-{shield}"): whole(generators * full * 0.8)});
    out["speed"] = json!({});
    out["drone"] = match drone {
        Some(d) if count > 0 => json!({d: count}),
        _ => json!({}),
    };
    out["ammunition"] = json!(if strong >= 1.4 { MCB25 } else { LCB });
    out
}

impl Crowd {
    /// Every bot on its map, equipped for it and online.
    pub(crate) fn place_all(&mut self, now: f64) {
        let catalog = self.pack.catalog.clone();
        let power = self.real("simple_power");
        let friendly = self.real("simple_friendly");
        let places = places(&catalog, &self.settings["simple_maps"]);
        for i in 0..self.bots.len() {
            let b = &mut self.bots[i];
            let mut r = Random::from_str_seed(&format!("basit|{}|{}", b.name(), b.int("no")));
            let map = match b.int("simple_map") {
                0 => {
                    if places.is_empty() {
                        break;
                    }
                    let (map, owner) = places[i % places.len()];
                    b.k["simple_map"] = json!(map);
                    if let Some(owner) = owner {
                        let theirs: Vec<i64> = (1..=3).filter(|c| *c != owner).collect();
                        let company = if r.random() < friendly {
                            owner
                        } else {
                            *r.choice(&theirs)
                        };
                        b.k["company"] = json!(company);
                    }
                    b.k["simple_company"] = b.k["company"].clone();
                    map
                }
                map => {
                    if truthy(&b.k["simple_company"]) {
                        b.k["company"] = b.k["simple_company"].clone();
                    }
                    map
                }
            };
            b.k["map"] = json!(map);
            let own = power * r.uniform(0.85, 1.15);
            b.k["gear"] = gear(&catalog, map, own, &mut r);
            let level = usual(&map_class(&catalog, map)).6 + r.randint(-1, 2);
            b.k["level"] = json!(level.max(1));
            b.loadout_changed();
            self.enter(i, now, false);
            self.bots[i].session_end = f64::INFINITY;
        }
    }

    /// On the Black Light the bots of a company form teams of three or four.
    pub(crate) fn simple_team(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        let (map, company) = (b.map(), b.company());
        if !BL_MAPS.contains(&map) || now < b.next_team {
            return;
        }
        b.next_team = now + b.r.uniform(120.0, 300.0);
        if self.group_of(i).is_some() {
            return;
        }
        let mut free = self.pilots_on(map).to_vec();
        free.retain(|o| {
            let b = &self.bots[*o];
            *o != i && b.online && b.company() == company && self.group_of(*o).is_none()
        });
        if (free.len() as i64) + 1 < TEAM.0 {
            return;
        }
        let n = self.bots[i].r.randint(TEAM.0, TEAM.1) - 1;
        free.truncate(n as usize);
        free.insert(0, i);
        self.gather(i, &free, f64::INFINITY);
    }
}
