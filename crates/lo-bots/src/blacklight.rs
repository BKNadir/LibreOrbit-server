//! The Black Light raids (`bot/blacklight.py`): so far what its lasers and ammunition are worth to a raider.

use crate::bot::Bot;
use lo_save::truthy;

pub const PROMETHEUS: &str = "equipment_weapon_laser_pr-l";
pub const A_BL: &str = "ammunition_laser_a-bl";

impl Bot {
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
