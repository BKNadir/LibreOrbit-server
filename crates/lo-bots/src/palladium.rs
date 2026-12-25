//! Palladium for the gate generator's energy (`bot/palladium.py`): collected in the fog of 5-1 and 5-3, traded on 5-2.

use crate::bot::Bot;
use crate::galaxy_gates::ENERGY;
use crate::number;
use crate::quests::QuestKind;
use serde_json::json;

pub(crate) const PALLADIUM: i64 = 8;
pub const LOOT: &str = "resource_ore_palladium";
/// 5-2, the pirate trader's.
pub const MARKET: i64 = 92;
/// Palladium an hour, by map.
pub const FIELDS: [(i64, f64); 2] = [(91, 500.0), (93, 1500.0)];
/// With a ship, it collects and hunts in turns of this length.
pub(crate) const COLLECT_PHASE_SEC: f64 = 90.0;
/// The part of the time spent collecting instead of hunting.
pub const COLLECT_SHARE: f64 = 0.5;
/// It goes to the trader with this much energy's worth.
const TRADE_ENERGY: i64 = 20;
const LEAST_LEVEL: i64 = 10;

pub(crate) fn field(map: i64) -> Option<f64> {
    FIELDS.iter().find(|f| f.0 == map).map(|f| f.1)
}

impl Bot {
    fn palladium_rate(&self) -> i64 {
        let rate = &self.catalog().items["ores"]["palladium_energy"];
        rate.as_i64().unwrap_or(15)
    }

    /// Does it want energy for a gate it can still build? A bot of the simple mode never leaves its map.
    pub fn wants_palladium(&mut self) -> bool {
        if self.pack.simple || !self.may("gate") || !self.may("cargo") || self.level() < LEAST_LEVEL
        {
            return false;
        }
        let now = self.now();
        match self.palladium_wish {
            Some((t, wants)) if (now - t).abs() <= 300.0 => wants,
            _ => {
                let wants = self.target_gate().is_some();
                self.palladium_wish = Some((now, wants));
                wants
            }
        }
    }

    /// How much a pilot that wants gates is drawn to those maps.
    pub fn palladium_pull(&self) -> f64 {
        0.6 + 0.4 * self.trait_of("ambition") + 0.3 * self.trait_of("rivalry")
    }

    pub(crate) fn quest_wants_palladium(&mut self) -> bool {
        self.may("cargo")
            && self
                .next_objective()
                .is_some_and(|s| s.kind == QuestKind::Collect)
    }

    /// Does it pick up the Palladium of its map?
    pub fn collects_palladium(&mut self) -> bool {
        field(self.map()).is_some() && (self.quest_wants_palladium() || self.wants_palladium())
    }

    /// In the hold and in the storage.
    pub fn palladium(&self) -> i64 {
        self.cargo(PALLADIUM) + self.stock(LOOT)
    }

    /// The uridium one Palladium saves.
    pub fn palladium_worth(&self) -> f64 {
        let price = number(&self.catalog().gates["energy_price"]);
        price * self.pack.rules.multiplier("shop_price", None) / self.palladium_rate() as f64
    }

    pub fn palladium_per_hour(&self, map: i64) -> f64 {
        field(map).unwrap_or(0.0) * self.pack.rules.multiplier("collecting", Some("ore"))
    }

    /// Hours of play on its map without a ship.
    pub fn collect_palladium(&mut self, hours: f64) {
        let map = self.map();
        let n = self.palladium_per_hour(map) * COLLECT_SHARE * hours + self.r.random();
        if n < 1.0 {
            return;
        }
        let taken = self.add_cargo(&[(PALLADIUM, n as i64)], false);
        let got = taken.iter().find(|t| t.0 == PALLADIUM).map_or(0, |t| t.1);
        if got > 0 {
            self.count("palladium", got);
            self.palladium_collected(got);
        }
    }

    pub fn palladium_collected(&mut self, n: i64) {
        self.advance_quest(QuestKind::Collect, n, Some(LOOT));
    }

    /// At the trader's: energy for the hold's Palladium first, then for the storage's -> the energy.
    pub fn trade_palladium(&mut self) -> i64 {
        let rate = self.palladium_rate();
        let units = self.palladium() / rate;
        if units <= 0 {
            return 0;
        }
        let used = units * rate;
        let held = self.cargo(PALLADIUM);
        let from_hold = used.min(held);
        if from_hold > 0 {
            let key = PALLADIUM.to_string();
            if held > from_hold {
                self.k["cargo"][key] = json!(held - from_hold);
            } else if let Some(all) = self.k["cargo"].as_object_mut() {
                all.shift_remove(&key);
            }
        }
        if used > from_hold {
            self.stock_add(LOOT, from_hold - used);
        }
        let energy = units as f64 * self.pack.rules.multiplier("gate_energy", None);
        let energy = (energy.round_ties_even() as i64).max(1);
        self.stock_add(ENERGY, energy);
        self.count("palladium_energy", energy);
        self.event("palladium_traded", json!({"energy": energy}));
        energy
    }

    /// Enough for the trip?
    pub fn palladium_trade_due(&self) -> bool {
        let (n, rate) = (self.palladium(), self.palladium_rate());
        n >= rate
            && (n >= rate * TRADE_ENERGY
                || self.cargo_fill() >= 0.8 && n as f64 >= 0.5 * self.cargo_room() as f64)
    }
}
