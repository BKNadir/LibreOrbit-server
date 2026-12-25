//! What a bot looks like (`bot/appearance.py`): the ship's design, the drones' designs, the formation and the title.

use crate::bot::Bot;
use crate::catalog::{Catalog, Currency};
use crate::gear::{counts, list};
use crate::number;
use crate::personality::clamp;
use serde_json::{Value, json};

const HAVOC: &str = "drone_designs_havoc";
const HERCULES: &str = "drone_designs_hercules";
const DEFAULT: &str = "drone_formation_default";
const TURTLE: &str = "drone_formation_f-01-tu";
const ARROW: &str = "drone_formation_f-02-ar";
const STAR: &str = "drone_formation_f-04-st";
const PINCER: &str = "drone_formation_f-05-pi";
const LOOK_SEC: f64 = 1800.0;

/// The client's number of a formation.
pub fn formation_id(loot: &str) -> i64 {
    match loot {
        TURTLE => 1,
        ARROW => 2,
        STAR => 4,
        PINCER => 5,
        _ => 0,
    }
}

/// The drones a bot wants before it flies a formation.
fn least_drones(formation: &str) -> i64 {
    match formation {
        PINCER => 6,
        TURTLE | ARROW | STAR => 4,
        _ => 0,
    }
}

/// The titles of the achievements, the highest first.
const TITLES: [(&str, &str, i64); 6] = [
    ("title_achievement_honor-2", "honor", 2_500_000),
    ("title_achievement_experience-2", "ep", 10_000_000_000),
    ("title_achievement_destroy_aliens-2", "npc", 1_000_000),
    ("title_achievement_honor-1", "honor", 450_000),
    ("title_achievement_experience-1", "ep", 100_000_000),
    ("title_achievement_destroy_aliens-1", "npc", 1000),
];

impl Catalog {
    /// The designs of a ship that only change its look.
    fn cosmetic_designs(&self, ship: &str) -> Vec<&str> {
        let prefix = format!("{ship}_design_");
        let mut out: Vec<&str> = self
            .sold()
            .filter(|l| l.starts_with(&prefix) && self.items["designs"].get(l).is_none())
            .map(String::as_str)
            .collect();
        out.sort_unstable();
        out
    }

    /// The drones' looks for sale, without the events' dear ones.
    fn drone_looks(&self) -> Vec<&str> {
        let all = self.items["drone_designs"]
            .as_object()
            .into_iter()
            .flatten();
        let mut out: Vec<&str> = all
            .filter(|(l, v)| {
                let cheap = self.price(l, 0).is_some_and(|p| p.1 <= 100_000.0);
                v["slot"] == "visual" && cheap && !lo_save::truthy(&v["per_event"])
            })
            .map(|(l, _)| l.as_str())
            .collect();
        out.sort_unstable();
        out
    }
}

impl Bot {
    /// The same choice for the same bot.
    fn lasting_pick(&self, salt: &str) -> usize {
        crc32fast::hash(format!("{salt}|{}", self.name()).as_bytes()) as usize
    }

    /// How much it likes to show off.
    pub fn showiness(&self) -> f64 {
        let modest = 0.5 * (1.0 - self.trait_of("frugality"));
        let v = modest + 0.3 * self.trait_of("rivalry") + 0.2 * self.trait_of("sociability");
        clamp(v, 0.0, 1.0)
    }

    /// Money is no object.
    fn rich_for(&self, price: Option<(Currency, f64)>) -> bool {
        price.is_some_and(|(c, p)| self.money(c) >= p * 50.0)
    }

    /// Pays for a look when it is a small part of its money.
    fn pay_look(&mut self, price: Option<(Currency, f64)>) -> bool {
        let share = 4.0 + 6.0 * self.trait_of("frugality");
        price.is_some_and(|(c, p)| self.money(c) >= p * share && self.pay(c, p))
    }

    /// Its drones, in the order of the message.
    pub fn drone_sequence(&self) -> Vec<&str> {
        let mut all: Vec<(&String, i64)> = counts(self.gear(), "drone").collect();
        all.sort();
        let known = &self.catalog().items["drones"];
        all.into_iter()
            .filter(|(l, _)| known.get(l).is_some())
            .flat_map(|(l, n)| std::iter::repeat_n(l.as_str(), n.max(0) as usize))
            .collect()
    }

    /// The client's design and look of each drone.
    pub fn drone_ids(&self) -> Vec<(i64, i64)> {
        let worn = &self.gear()["drone_design"];
        let table = &self.catalog().items["drone_designs"];
        let id = |kind: &str, i: usize| {
            let loot = worn[kind][i].as_str().unwrap_or_default();
            table[loot]["id"].as_i64().unwrap_or(0)
        };
        (0..self.drone_sequence().len())
            .map(|i| (id("design", i), id("appearance", i)))
            .collect()
    }

    /// One more drone design, or a look -> has it bought one?
    fn buy_drone_look(&mut self) -> bool {
        let n = self.drone_sequence().len();
        if n == 0 {
            return false;
        }
        let catalog = self.pack.catalog.clone();
        let worn = |b: &Bot, kind: &str| -> Vec<Value> {
            let mut all = list(&b.gear()["drone_design"][kind]).to_vec();
            all.resize(n, json!(""));
            all
        };
        let designs = worn(self, "design");
        let looks = worn(self, "appearance");
        self.k["gear"]["drone_design"] = json!({"design": designs, "appearance": looks});
        let (first, second) = if self.trait_of("aggression") >= 0.5 {
            (HAVOC, HERCULES)
        } else {
            (HERCULES, HAVOC)
        };
        let mixes = self.lasting_pick("drone") % 3 == 0;
        let free = |all: &[Value]| {
            all.iter()
                .position(|d| d.as_str().is_none_or(str::is_empty))
        };
        if let Some(i) = free(&designs) {
            let wanted = [first, second].into_iter().take(if mixes { 2 } else { 1 });
            for loot in wanted {
                if self.pay_look(catalog.price(loot, 0)) {
                    self.k["gear"]["drone_design"]["design"][i] = json!(loot);
                    self.event("new_design", json!({"item": loot}));
                    self.loadout_changed();
                    return true;
                }
            }
        }
        let options = catalog.drone_looks();
        let Some(i) = free(&looks).filter(|_| !options.is_empty()) else {
            return false;
        };
        let loot = options[self.lasting_pick("appearance") % options.len()];
        let price = catalog.price(loot, 0);
        if (self.rich_for(price) || self.r.random() < 0.5 * self.showiness())
            && self.pay_look(price)
        {
            self.k["gear"]["drone_design"]["appearance"][i] = json!(loot);
            self.event("new_design", json!({"item": loot}));
            return true;
        }
        false
    }

    /// The formation of its character, among those its drones allow.
    fn wanted_formation(&self) -> &'static str {
        let n = self.owned("drone");
        if n == 0 {
            return DEFAULT;
        }
        let order: &[&str] = if self.trait_of("aggression") > 0.65 {
            &[PINCER, ARROW]
        } else if self.trait_of("risk") < 0.35 {
            &[TURTLE]
        } else if self.trait_of("ambition") > 0.6 {
            &[STAR, ARROW]
        } else {
            &[ARROW, TURTLE]
        };
        let fits = order.iter().find(|f| n >= least_drones(f));
        fits.copied().unwrap_or(DEFAULT)
    }

    /// Every half hour: a design, drone designs, a formation.
    pub fn buy_looks(&mut self, now: f64) {
        if now < self.next_look || !self.may("shop") {
            return;
        }
        self.next_look = now + LOOK_SEC;
        let catalog = self.pack.catalog.clone();
        let ship = self.ship().to_string();
        if self.worn_design().is_none() {
            let options = catalog.cosmetic_designs(&ship);
            if !options.is_empty() {
                let loot = options[self.lasting_pick(&ship) % options.len()];
                let price = catalog.price(loot, 0);
                let wants = self.rich_for(price) || self.r.random() < 0.4 * self.showiness();
                if wants && self.pay_look(price) {
                    self.k["gear"]["design"] = json!(loot);
                    self.event("new_design", json!({"item": loot}));
                }
            }
        }
        for _ in 0..2 * number(&catalog.items["max_drones"]) as i64 {
            if !self.buy_drone_look() {
                break;
            }
        }
        if !self.k["formations"].is_array() {
            self.k["formations"] = json!([DEFAULT]);
        }
        let owns = |b: &Bot, f: &str| list(&b.k["formations"]).iter().any(|x| x == f);
        let wanted = self.wanted_formation();
        if !owns(self, wanted)
            && self.pay_look(catalog.price(wanted, 0))
            && let Some(all) = self.k["formations"].as_array_mut()
        {
            all.push(json!(wanted));
        }
        let flown = self.k["formation"].as_str().unwrap_or_default().to_string();
        if owns(self, wanted) {
            self.k["formation"] = json!(wanted);
        } else if !owns(self, &flown) || self.owned("drone") < least_drones(&flown) {
            self.k["formation"] = json!(DEFAULT);
        }
    }

    fn worn_design(&self) -> Option<&str> {
        let design = self.gear()["design"].as_str()?;
        let rest = design.strip_prefix(self.ship())?;
        rest.starts_with("_design_").then_some(design)
    }

    /// The ship's type for the client: its design, or the ship.
    pub fn look(&self) -> &str {
        self.worn_design().unwrap_or(self.ship())
    }

    /// The drones gain levels with the aliens destroyed.
    pub fn drone_level(&self) -> i64 {
        1 + ((self.stat("npc") / 200.0).sqrt() as i64).min(5)
    }

    /// The highest title it earned, when it cares to show it.
    pub fn title(&self) -> Option<&'static str> {
        if self.showiness() < 0.35 {
            return None;
        }
        let has = |what: &str| match what {
            "npc" => self.stat("npc"),
            _ => number(&self.k[what]),
        };
        let best = TITLES.iter().find(|t| has(t.1) >= t.2 as f64);
        best.map(|t| t.0)
    }
}
