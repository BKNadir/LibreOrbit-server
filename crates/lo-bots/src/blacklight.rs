//! The Black Light raids (`bot/blacklight.py`): who can go, how a team fares there, and what its lasers and ammunition are worth to a raider.

use crate::bot::Bot;
use crate::catalog::MapValue;
use crate::number;
use lo_save::truthy;
use std::sync::Arc;

pub const PROMETHEUS: &str = "equipment_weapon_laser_pr-l";
pub const A_BL: &str = "ammunition_laser_a-bl";

/// The companies' own maps, from the first company's.
pub const BL_MAPS: [i64; 3] = [306, 307, 308];
/// X-8, with the portal to them.
pub const GATEWAYS: [i64; 3] = [20, 24, 28];
/// 5-1 to 5-3, where a group hunts as a team too.
pub const PIRATE_MAPS: [i64; 3] = [91, 92, 93];
/// Pilots a raid starts with, and the most in a team.
pub const RAID_MIN: usize = 3;
pub const TEAM_MAX: usize = 8;

impl Bot {
    pub fn black_light_map(&self) -> i64 {
        BL_MAPS[(self.company() - 1).clamp(0, 2) as usize]
    }

    pub fn gateway(&self) -> i64 {
        GATEWAYS[(self.company() - 1).clamp(0, 2) as usize]
    }

    /// Its damage against the aliens of the Black Light, for the lasers made for them.
    pub fn black_light_factor(&self) -> f64 {
        let catalog = self.catalog();
        let table = &catalog.items["lasers"];
        let slots = catalog.outfit(self.gear(), 0.6).laser_slots.max(0) as usize;
        let mut fitted: Vec<(f64, &String)> = crate::gear::counts(self.gear(), "laser")
            .filter(|(l, _)| table.get(l).is_some_and(|v| !truthy(&v["pet_only"])))
            .flat_map(|(l, n)| {
                std::iter::repeat_n((number(&table[l]["damage"]), l), n.max(0) as usize)
            })
            .collect();
        fitted.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(a.1)));
        fitted.truncate(slots);
        let total: f64 = fitted.iter().map(|f| f.0).sum();
        if total == 0.0 {
            return 1.0;
        }
        let best = |l: &str| {
            let all = table[l]["target_multiplier"].as_object();
            let all = all.into_iter().flatten().map(|(_, v)| number(v));
            all.fold(1.0, f64::max)
        };
        fitted.iter().map(|(d, l)| d * best(l)).sum::<f64>() / total
    }

    /// How a team of pilots like it would fare on its company's map.
    pub fn judge_raid(&mut self, team: usize) -> Arc<MapValue> {
        let v = self.value();
        let n = team as f64;
        let dps = v.dps * self.black_light_factor() * n;
        let courage = self.courage();
        let map = self.black_light_map();
        self.catalog().evaluate_map(map, dps, v.ehp * n, courage)
    }

    pub fn can_raid(&mut self) -> bool {
        let c = self.catalog();
        let map = self.black_light_map();
        let entry = c
            .links
            .level_required(map, Some(self.company()), &c.settings);
        self.level() >= entry && self.may("group") && !self.judge_raid(RAID_MIN).targets.is_empty()
    }

    /// In credits; nothing to a pilot that does not raid.
    pub(crate) fn black_light_worth(&self, loot: &str) -> f64 {
        if !truthy(&self.k["bl_raids"]) {
            return 0.0;
        }
        match loot {
            PROMETHEUS => {
                let have = self.gear()["laser"][PROMETHEUS].as_i64().unwrap_or(0);
                // The outfit without the pilot's preferences: only the lasers count here.
                let slots = self.catalog().outfit(self.gear(), 0.6).laser_slots;
                if have < slots { 3e8 } else { 0.0 }
            }
            A_BL if self.stock(A_BL) < 25000 => 4e7,
            _ => 0.0,
        }
    }
}
