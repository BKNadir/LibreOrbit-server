//! The player's weapons, computed from the real data: `items.json` (lasers, ammo, rockets), `lasers.rs`'s
//! multipliers and `npc.json`'s `combat` block (range, cadence, damage roll).
//!
//! The map only receives the result (`Weapon`), so the simulation stays free of game rules.

use crate::items::ItemData;
use crate::lasers::Lasers;
use lo_core::pyrandom::Random;
use lo_save::Profile;
use serde_json::Value;

/// The damage/range/cadence of one shot, and the protocol's attack type (0 rocket, 1 laser).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeaponStats {
    pub damage: i64,
    pub range: f64,
    pub cooldown: f64,
    pub attack_type: i32,
}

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

fn equipped_lasers(p: &Profile, lasers: &Lasers) -> Vec<String> {
    p.d["equipment"]["laser"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|l| lasers.has(l))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The laser's shot: each fitted laser's damage, the ammo multiplier and the damage roll (`laser_damage`).
pub fn laser_weapon(
    items: &ItemData,
    lasers: &Lasers,
    p: &Profile,
    target: Option<&str>,
    rng: &mut Random,
    cfg: &CombatCfg,
    weapon_range: f64,
) -> WeaponStats {
    let ship = equipped_lasers(p, lasers);
    let base: f64 = ship.iter().map(|l| lasers.hit(l, target, false, rng)).sum();
    let base = if base > 0.0 { base } else { 65.0 };
    let ammo = p.d["selected"]
        .get("laser")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mult = items
        .e
        .get("laser_ammo")
        .and_then(|a| a.get(ammo))
        .and_then(|a| a.get("multiplier"))
        .and_then(Value::as_f64)
        .unwrap_or(1.0);
    let roll = rng.uniform(cfg.damage_random.0, cfg.damage_random.1);
    let (lo, hi) = (cfg.damage_random.0, cfg.damage_random.1);
    let _ = (lo, hi);
    WeaponStats {
        damage: (base * mult * roll) as i64,
        range: (cfg.laser_range * weapon_range * lasers.range_factor(&ship)).trunc(),
        cooldown: cfg.laser_interval,
        attack_type: 1,
    }
}

/// The selected rocket's shot (`AttackRocketRequest`): its own damage and range, a 4 s cooldown.
pub fn rocket_weapon(
    items: &ItemData,
    p: &Profile,
    npc: &Value,
    rng: &mut Random,
    cfg: &CombatCfg,
    weapon_range: f64,
) -> Option<WeaponStats> {
    let ammo = p.d["selected"].get("rocket").and_then(Value::as_str)?;
    let r = items.e.get("rockets")?.get(ammo)?;
    let damage = r.get("damage").and_then(Value::as_f64)?;
    let range = npc["combat"]["rocket_ranges"]
        .get(ammo)
        .and_then(Value::as_f64)
        .unwrap_or(cfg.rocket_range);
    let range = (range * weapon_range).trunc();
    let roll = rng.uniform(cfg.damage_random.0, cfg.damage_random.1);
    Some(WeaponStats {
        damage: (damage * roll) as i64,
        range,
        cooldown: cfg.rocket_cooldown,
        attack_type: 0,
    })
}
