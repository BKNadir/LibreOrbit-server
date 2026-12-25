//! The bots' P.E.T. (`bot/pet.py`): `gear.pet` = `{ep, level}`. Its share of the EP is in `Bot::earn`, its lasers in `gear.rs`.

use crate::bot::Bot;
use lo_save::truthy;
use serde_json::json;

impl Bot {
    /// Buys the P.E.T. once it has uridium to spare.
    pub fn buy_pet(&mut self) -> bool {
        if truthy(&self.gear()["pet"]) || self.level() < 8 || !self.may("shop") {
            return false;
        }
        let c = self.catalog();
        let loot = c.items["pet"]["loot"].as_str().unwrap_or_default();
        let Some((currency, price)) = c.price(loot, 0) else {
            return false;
        };
        let cost = price * self.pack.rules.multiplier("shop_price", None);
        let keep = 1.5 + 1.5 * self.trait_of("frugality") - 0.4 * self.trait_of("ambition");
        if self.money(currency) < cost * keep.max(1.1) || !self.pay(currency, cost) {
            return false;
        }
        self.k["gear"]["pet"] = json!({"ep": 0, "level": 1});
        self.loadout_changed();
        self.count("pet_bought", 1);
        self.event("pet_bought", json!({}));
        true
    }

    /// The P.E.T.'s model at its level.
    pub fn pet_design(&self) -> i64 {
        let level = self.gear()["pet"]["level"].as_i64().unwrap_or(0);
        let rows = crate::gear::list(&self.catalog().items["pet"]["ship_type"]).iter();
        rows.filter(|r| level > r[0].as_i64().unwrap_or(0))
            .filter_map(|r| r[1].as_i64())
            .next_back()
            .unwrap_or(12)
    }
}
