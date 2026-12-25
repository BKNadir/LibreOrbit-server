//! Several ships for a pilot (`bot/builds.py`): its hangar, what a ship is worth to it, and the ship of its role. The groups' plans come
//! with the groups.

use crate::abilities::used;
use crate::best_by;
use crate::bot::Bot;
use crate::catalog::{Catalog, Currency};
use crate::gear::list;
use crate::shopping::Candidate;
use serde_json::{Value, json};

/// The ships of each role, the best first.
pub const ROLE_SHIPS: [(&str, &[&str]); 9] = [
    (
        "tank",
        &[
            "ship_citadel-plus",
            "ship_c-elite",
            "ship_c-veteran",
            "ship_citadel",
        ],
    ),
    (
        "engineer",
        &[
            "ship_hammerclaw-plus",
            "ship_hammerclaw",
            "ship_a-elite",
            "ship_a-veteran",
            "ship_aegis",
        ],
    ),
    ("healer", &["ship_solace-plus", "ship_solace"]),
    (
        "marker",
        &[
            "ship_spearhead-plus",
            "ship_s-elite",
            "ship_s-veteran",
            "ship_spearhead",
        ],
    ),
    ("shieldbreak", &["ship_disruptor", "ship_diminisher"]),
    (
        "control",
        &[
            "ship_hyperion",
            "ship_goliath-x",
            "ship_pusat-plus",
            "ship_keres",
        ],
    ),
    (
        "aoe",
        &[
            "ship_solaris-plus",
            "ship_solaris",
            "ship_paladin",
            "ship_tempest",
            "ship_zephyr",
        ],
    ),
    (
        "boss",
        &[
            "ship_hecate-plus",
            "ship_retiarus-plus",
            "ship_venom",
            "ship_cyborg",
            "ship_retiarus",
            "ship_tartarus-plus",
            "ship_tartarus",
        ],
    ),
    (
        "bulwark",
        &[
            "ship_berserker",
            "ship_spectrum-plus",
            "ship_sentinel",
            "ship_spectrum",
        ],
    ),
];
/// A role ship is bought with that many times its price, from this level.
const ROLE_KEEP: f64 = 3.0;
const ROLE_LEVEL: i64 = 12;
/// What an ability adds to a ship's worth: alone, in a group.
const ABILITY_WORTH: [f64; 2] = [0.04, 0.25];

pub fn role_ships(role: &str) -> &'static [&'static str] {
    let all = ROLE_SHIPS.iter().find(|r| r.0 == role);
    all.map_or(&[], |r| r.1)
}

/// 0 for the best ship of the role.
pub fn role_rank(ship: &str, role: &str) -> Option<usize> {
    role_ships(role).iter().position(|s| *s == ship)
}

impl Catalog {
    pub fn ship_skills(&self, ship: &str) -> impl Iterator<Item = &str> {
        let all = list(&self.abilities[ship]["skills"]).iter();
        all.filter_map(Value::as_str)
    }

    fn used_abilities(&self, ship: &str) -> usize {
        self.ship_skills(ship).filter(|a| used(a)).count()
    }
}

impl Bot {
    pub fn ship(&self) -> &str {
        self.gear()["ship"].as_str().unwrap_or_default()
    }

    /// Its ships, the one it flies with them.
    pub fn hangar(&mut self) -> Vec<String> {
        if !self.k["hangar"].is_array() {
            self.k["hangar"] = json!([]);
        }
        let ship = self.gear()["ship"].clone();
        if let Some(all) = self.k["hangar"].as_array_mut()
            && !all.contains(&ship)
        {
            all.push(ship);
        }
        self.owned_ships()
    }

    pub(crate) fn owned_ships(&self) -> Vec<String> {
        let all = list(&self.k["hangar"]).iter();
        all.filter_map(Value::as_str).map(str::to_string).collect()
    }

    /// The power with this ship, and a share for each ability: more in a group.
    pub fn ship_worth(&self, ship: &str, grouped: bool) -> f64 {
        let c = self.catalog();
        let mut gear = self.gear().clone();
        gear["ship"] = json!(ship);
        let abilities = c.used_abilities(ship) as f64;
        let share = ABILITY_WORTH[usize::from(grouped)] * abilities;
        c.values(&gear, self.shield_share()).power * (1.0 + share)
    }

    /// Its ship worth most.
    pub fn best_ship(&mut self, grouped: bool) -> Option<String> {
        best_by(self.hangar(), |s| self.ship_worth(s, grouped))
    }

    /// Its best ship of a role.
    pub fn best_for(&mut self, role: &str) -> Option<String> {
        let ranked = self
            .hangar()
            .into_iter()
            .filter_map(|s| Some((role_rank(&s, role)?, s)));
        ranked.min_by_key(|r| r.0).map(|r| r.1)
    }

    /// The second build it goes for.
    pub fn role(&self) -> &'static str {
        let helps = self.trait_of("helpfulness");
        if helps >= 0.75 {
            "healer"
        } else if helps >= 0.6 {
            "engineer"
        } else if self.trait_of("risk") <= 0.4 {
            "tank"
        } else if self.trait_of("aggression") >= 0.65 && self.trait_of("rivalry") >= 0.5 {
            "shieldbreak"
        } else if self.trait_of("ambition") >= 0.6 {
            "boss"
        } else {
            "marker"
        }
    }

    /// Takes another ship of its hangar.
    pub fn fly(&mut self, ship: &str) -> bool {
        let change = !ship.is_empty() && ship != self.ship();
        if !change || !self.hangar().iter().any(|s| s == ship) {
            return false;
        }
        self.k["gear"]["ship"] = json!(ship);
        self.loadout_changed();
        true
    }

    /// The first ship of a role, or a better one than it has, when it is comfortable. `money`: credits, uridium.
    pub(crate) fn role_candidate(&mut self, money: (f64, f64)) -> Option<Candidate> {
        if self.level() < ROLE_LEVEL {
            return None;
        }
        let affordable = |b: &Bot, ship: &str| -> Option<Candidate> {
            let (currency, price) = b.catalog().price(ship, 0)?;
            let has = match currency {
                Currency::Credits => money.0,
                Currency::Uridium => money.1,
            };
            (has >= price * ROLE_KEEP).then(|| Candidate::new(1e-3, currency, price, ship))
        };
        let role = self.role();
        if self.may("shop") && self.best_for(role).is_none() {
            // The cheapest one first.
            let mut all = role_ships(role).iter().rev();
            if let Some(c) = all.find_map(|s| affordable(self, s)) {
                return Some(c);
            }
        }
        for (role, ships) in ROLE_SHIPS {
            let Some(rank) = self.best_for(role).and_then(|s| role_rank(&s, role)) else {
                continue;
            };
            let owned = self.owned_ships();
            for ship in &ships[..rank] {
                if !owned.iter().any(|o| o == ship)
                    && let Some(c) = affordable(self, ship)
                {
                    return Some(c);
                }
            }
        }
        None
    }
}
