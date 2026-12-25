//! What comes in (`state.add`, `add_cargo`, `sell_cargo`): items to the equipment or the stock, ores to the cargo and to the station.

use crate::bot::{Bot, Gain};
use crate::catalog::CARGO_ORES;
use crate::number;
use lo_game::admin_mode::MOD_SHIPS;
use lo_game::cargo::{Ores, cargo_take, ores, recipes, refine_ores};
use lo_save::truthy;
use serde_json::{Value, json};

impl Bot {
    /// An item bought or won goes to the equipment -> has it a place there (or in the ammunition)?
    pub fn add_item(&mut self, loot: &str, n: i64) -> bool {
        let catalog = self.pack.catalog.clone();
        let items = &catalog.items;
        let known = |table: &str| items[table].get(loot).is_some();
        let combat = &items["combat_items"];
        let starts = |all: &[&str]| all.iter().any(|p| loot.starts_with(p));
        let kind = [
            ("lasers", "laser"),
            ("shield_generators", "shield"),
            ("speed_generators", "speed"),
        ]
        .into_iter()
        .find(|(table, _)| known(table))
        .map(|k| k.1);
        if loot.starts_with("ship_") {
            // A design is not a ship, and the moderators' ships are not for bots.
            if !truthy(&items["ships"][loot]["hp"]) || MOD_SHIPS.contains(&loot) {
                return false;
            }
            if !self.hangar().iter().any(|s| s == loot)
                && let Some(all) = self.k["hangar"].as_array_mut()
            {
                all.push(json!(loot));
            }
            if self.ship_worth(loot, false) >= self.ship_worth(self.ship(), false) {
                self.k["gear"]["ship"] = json!(loot);
            }
        } else if let Some(kind) = kind {
            let slot = &mut self.k["gear"][kind][loot];
            *slot = json!(slot.as_i64().unwrap_or(0) + n);
        } else if known("drones") {
            if !catalog.drone_room(&self.gear()["drone"], loot, n) {
                return false;
            }
            let slot = &mut self.k["gear"]["drone"][loot];
            *slot = json!(slot.as_i64().unwrap_or(0) + n);
        } else if combat["launcher"]["kinds"].get(loot).is_some() {
            self.k["gear"]["launcher"] = json!(loot);
        } else if loot.starts_with("equipment_shipupgrade_") {
            return self.equip_module(loot);
        } else if loot.starts_with("equipment_core_") {
            return self.add_core(loot);
        } else if starts(&[
            "equipment_weapon_cannon_",
            "equipment_cannon_shield_",
            "equipment_weapon_drive_",
            "equipment_lens_",
        ]) {
            return self.equip_particle(loot);
        } else if known("extras") || known("repair_robots") {
            self.equip_extra(loot);
            return true;
        } else if known("laser_ammo")
            || known("rockets")
            || combat["launcher_ammo"].get(loot).is_some()
            || starts(&["tech_", "ammunition_"])
        {
            self.restock(loot, n as f64);
            return true;
        } else {
            return false;
        }
        self.loadout_changed();
        true
    }

    // ------------------------------------------------------------ the cargo
    fn cargo_used(&self) -> i64 {
        let all = ores(&self.k["cargo"]).into_iter();
        all.filter(|(t, _)| CARGO_ORES.contains(t))
            .map(|(_, n)| n)
            .sum()
    }

    pub fn cargo_room(&self) -> i64 {
        self.catalog().cargo_capacity(self.gear())
    }

    /// How full it is, 0 to 1.
    pub fn cargo_fill(&self) -> f64 {
        self.cargo_used() as f64 / self.cargo_room().max(1) as f64
    }

    /// Takes ores as far as they fit -> what was taken. `refine`: a cargo box that does not fit raw is refined on the way in.
    pub fn add_cargo(&mut self, contents: &[(i64, i64)], refine: bool) -> Vec<(i64, i64)> {
        let catalog = self.pack.catalog.clone();
        let mut free = self.cargo_room() - self.cargo_used();
        let takes_room = |t: i64| CARGO_ORES.contains(&t);
        let wanted: i64 = contents
            .iter()
            .filter(|c| takes_room(c.0))
            .map(|c| c.1)
            .sum();
        if refine && wanted > free {
            let recipes = recipes(&catalog.items);
            let mut have: Ores = ores(&self.k["cargo"]);
            let want: Ores = contents.iter().copied().collect();
            let taken: Vec<(i64, i64)> = cargo_take(&have, &want, self.cargo_room(), &recipes)
                .into_iter()
                .filter(|(_, n)| *n > 0)
                .collect();
            for (t, n) in &taken {
                *have.entry(*t).or_default() += n;
            }
            let (have, made) = refine_ores(&have, &recipes);
            self.k["cargo"] = have
                .into_iter()
                .filter(|(_, n)| *n > 0)
                .map(|(t, n)| (t.to_string(), json!(n)))
                .collect::<serde_json::Map<_, _>>()
                .into();
            let made: i64 = made.iter().map(|m| m.1).sum();
            if made > 0 {
                self.count("refining", made);
            }
            return taken;
        }
        let prices = catalog.ore_prices(0, 1.0);
        let mut order = contents.to_vec();
        order.sort_by_key(|(t, _)| -prices.get(t).copied().unwrap_or(0));
        let mut taken = Vec::new();
        for (t, v) in order {
            let n = if takes_room(t) { v.min(free).max(0) } else { v };
            if n > 0 {
                self.k["cargo"][t.to_string()] = json!(self.cargo(t) + n);
                taken.push((t, n));
                if takes_room(t) {
                    free -= n;
                }
            }
        }
        taken
    }

    /// At the station: ore of the Skylab comes in, the laboratory takes its share, the rest is sold -> the credits.
    pub fn sell_cargo(&mut self) -> i64 {
        let now = self.now();
        self.skylab_carry(now, self.cargo_room() * 3);
        self.use_lab(self.hourly_ammo());
        let catalog = self.pack.catalog.clone();
        let multiplier = self.pack.rules.multiplier("ore_price", None);
        let prices = catalog.ore_prices(self.int("honor"), multiplier);
        let cargo = self.k["cargo"].as_object().cloned().unwrap_or_default();
        let mut credits = 0;
        for (key, v) in cargo {
            let ore: i64 = key.parse().unwrap_or(-1);
            let n = number(&v) as i64;
            if let Some(price) = prices.get(&ore) {
                credits += price * n;
            } else if CARGO_ORES.contains(&ore) {
                // The refinery does not buy it: to the stock.
                let name = catalog.items["ores"]["kinds"][&key].as_str();
                let name = name.map_or_else(|| format!("resource_ore_{key}"), str::to_string);
                self.stock_add(&name, n);
            } else {
                continue;
            }
            if let Some(all) = self.k["cargo"].as_object_mut() {
                all.shift_remove(&key);
            }
        }
        if credits != 0 {
            self.play.sold = Some(now);
            self.earn(Gain {
                credits: credits as f64,
                ..Gain::default()
            });
            self.count("ore_credits", Value::from(credits));
            self.event("sold_ore", json!({"credits": credits}));
        }
        credits
    }
}
