//! `npc.json`'s `combat` block: ranges, cadences and damage roll. The pilot's own shots are in `shot.rs`.

use serde_json::Value;

/// `npc.json`'s `combat` block (the values combat uses).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombatCfg {
    pub laser_range: f64,
    pub laser_interval: f64,
    pub rocket_range: f64,
    pub rocket_cooldown: f64,
    pub npc_range: f64,
    pub npc_fixed_range: f64,
    /// Seconds between two alien shots (`npc_attack_interval_sec`).
    pub npc_period: f64,
    /// The share of a hit an alien's shield absorbs (`npc_shield_absorb`).
    pub npc_shield_absorb: f64,
    /// The distance at which an aggressive alien notices a ship (`npc_notice_distance`).
    pub npc_notice_distance: f64,
    /// The seconds before an ordinary alien comes back after death (`respawn_sec`).
    pub respawn_sec: (f64, f64),
    pub sight_range: f64,
    /// `harvest_distance`: how close the ship must be to take a box or mine an ore.
    pub harvest_distance: f64,
    pub damage_random: (f64, f64),
}

impl CombatCfg {
    pub fn load(npc: &Value, items: &Value) -> CombatCfg {
        let c = &npc["combat"];
        let f = |v: &Value, k: &str, d: f64| v.get(k).and_then(Value::as_f64).unwrap_or(d);
        let dr = items
            .get("damage_random")
            .and_then(Value::as_array)
            .map(|a| {
                (
                    a.first().and_then(Value::as_f64).unwrap_or(0.76),
                    a.get(1).and_then(Value::as_f64).unwrap_or(1.0),
                )
            })
            .unwrap_or((0.76, 1.0));
        CombatCfg {
            laser_range: f(c, "laser_range", 600.0),
            laser_interval: f(c, "laser_interval_sec", 1.1),
            rocket_range: f(c, "rocket_range", 525.0),
            rocket_cooldown: f(c, "rocket_cooldown_ms", 4000.0) / 1000.0,
            npc_range: f(c, "npc_range", 450.0),
            npc_fixed_range: f(c, "npc_fixed_range", 1000.0),
            npc_period: f(c, "npc_attack_interval_sec", 1.1),
            npc_shield_absorb: f(c, "npc_shield_absorb", 0.7),
            npc_notice_distance: f(c, "npc_notice_distance", 1000.0),
            respawn_sec: c["respawn_sec"]
                .as_array()
                .map(|a| {
                    (
                        a.first().and_then(Value::as_f64).unwrap_or(12.0),
                        a.get(1).and_then(Value::as_f64).unwrap_or(25.0),
                    )
                })
                .unwrap_or((12.0, 25.0)),
            sight_range: f(c, "sight_range", 1800.0),
            harvest_distance: f(c, "harvest_distance", 250.0),
            damage_random: dr,
        }
    }
}
