//! What a bot's equipment is worth (`catalog.outfit` / `catalog.values`, and the effects of `progression.py`, `modules.py`, `particles.py`,
//! `pet.py` and `extras.py` on it). The gear is the save's own dictionary: `{ship, laser: {loot: count}, shield, speed, drone, ammunition, ...}`.

use crate::catalog::Catalog;
use crate::number;
use lo_game::qfc::{self, Qfc};
use lo_save::truthy;
use serde_json::{Map, Value, json};

pub const PHOENIX: &str = "ship_phoenix";
const CARGO_CPU: &str = "equipment_extra_cpu_g3x-crgo-x";
/// The multipliers a bot's cannon and drive are valued with.
const SLUG_ESTIMATE: f64 = 3.0;
const GSP_ESTIMATE: f64 = 2.0;
/// An upgrade level's gain on the lasers and the shield generators.
const LASER_STEP: f64 = 0.005;
const SHIELD_STEP: f64 = 0.01;

pub fn new_gear() -> Value {
    json!({
        "ship": PHOENIX, "laser": {"equipment_weapon_laser_lf-1": 1}, "shield": {}, "speed": {}, "drone": {},
        "ammunition": "ammunition_laser_lcb-10",
    })
}

/// The combat values of an equipment, against aliens.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values {
    /// Damage per second.
    pub dps: f64,
    pub hp: f64,
    pub shield: f64,
    pub absorb: f64,
    /// Effective hit points: with the shield, which refills between targets.
    pub ehp: f64,
    pub speed: f64,
    pub power: f64,
    pub lasers: i64,
    pub laser_slots: i64,
    pub generators: i64,
    pub generator_slots: i64,
}

/// The items in the slots.
pub struct Outfit {
    /// Damage of the fitted lasers, the strongest first.
    pub lasers: Vec<f64>,
    /// Their flat damage against aliens.
    pub laser_extra: f64,
    /// Shield, absorption.
    pub shields: Vec<(f64, f64)>,
    pub speeds: Vec<f64>,
    pub laser_slots: i64,
    pub generator_slots: i64,
}

/// `{loot: count}` of a kind of item.
pub(crate) fn counts<'a>(gear: &'a Value, kind: &str) -> impl Iterator<Item = (&'a String, i64)> {
    gear[kind]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, n)| (k, n.as_i64().unwrap_or(0)))
}

pub(crate) fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// Effects in the order they were met.
pub type Effects = Map<String, Value>;

fn add(out: &mut Effects, key: &str, v: f64) {
    let have = out.get(key).map_or(0.0, number);
    out.insert(key.to_string(), json!(have + v));
}

fn effect(e: &Effects, key: &str) -> f64 {
    e.get(key).map_or(0.0, number)
}

/// How much the effects help in a fight.
pub(crate) fn weight(e: &Effects) -> f64 {
    let gains = e
        .iter()
        .filter(|(k, _)| !["ep", "honor"].contains(&k.as_str()));
    gains.map(|(_, v)| number(v)).sum()
}

/// The geometric mean of the damage per second and the effective hit points.
pub fn power_score(dps: f64, ehp: f64) -> f64 {
    (dps.max(0.0) * ehp.max(0.0)).sqrt() / 490.0
}

impl Catalog {
    /// The gear's ship, a Phoenix when it is unknown.
    pub fn ship(&self, gear: &Value) -> &Value {
        let all = &self.items["ships"];
        gear["ship"]
            .as_str()
            .and_then(|s| all.get(s))
            .unwrap_or(&all[PHOENIX])
    }

    fn drone_slots(&self, gear: &Value) -> i64 {
        counts(gear, "drone")
            .map(|(d, n)| self.items["drones"][d]["slot"].as_i64().unwrap_or(1) * n)
            .sum()
    }

    /// The P.E.T.'s laser slots at its level.
    fn pet_lasers(&self, gear: &Value) -> i64 {
        let level = gear["pet"]["level"].as_i64().unwrap_or(0);
        let rows = list(&self.items["pet"]["levels"]);
        if level == 0 || rows.is_empty() {
            return 0;
        }
        let row = (level.max(1) as usize).min(rows.len()) - 1;
        rows[row]["slot"]["lasers"].as_i64().unwrap_or(0)
    }

    /// The items at hand in the slots: lasers on the ship, the drones and the P.E.T.; `shield_share` of the generators are shields.
    pub fn outfit(&self, gear: &Value, shield_share: f64) -> Outfit {
        let ship = self.ship(gear);
        // Every copy of the known items, the best first.
        let fitted = |kind: &str, table: &str, first: &str, second: &str| {
            let mut all: Vec<(f64, f64)> = counts(gear, kind)
                .filter_map(|(loot, n)| Some((self.items[table].get(loot)?, n)))
                .filter(|(v, _)| kind == "speed" || !truthy(&v["pet_only"]))
                .flat_map(|(v, n)| {
                    let row = (number(&v[first]), number(&v[second]));
                    std::iter::repeat_n(row, n.max(0) as usize)
                })
                .collect();
            all.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.total_cmp(&a.1)));
            all
        };
        let laser_slots =
            number(&ship["laser"]) as i64 + self.drone_slots(gear) + self.pet_lasers(gear);
        let mut lasers = fitted("laser", "lasers", "damage", "alien_extra");
        lasers.truncate(laser_slots.max(0) as usize);
        let mut shields = fitted("shield", "shield_generators", "shield", "absorb");
        let mut speeds = fitted("speed", "speed_generators", "speed", "");
        let slots = number(&ship["generators"]) as i64;
        let wanted = (slots as f64 * shield_share).round_ties_even() as i64;
        let n = wanted
            .max(slots - speeds.len() as i64)
            .min(shields.len() as i64);
        shields.truncate(n.max(0) as usize);
        speeds.truncate((slots - n).max(0) as usize);
        Outfit {
            laser_extra: lasers.iter().map(|l| l.1).sum(),
            lasers: lasers.into_iter().map(|l| l.0).collect(),
            shields,
            speeds: speeds.into_iter().map(|s| s.0).collect(),
            laser_slots,
            generator_slots: slots,
        }
    }

    /// The set's bonus when every drone has the same design.
    pub(crate) fn drone_set(&self, gear: &Value) -> &Value {
        let n = counts(gear, "drone").map(|(_, n)| n).sum::<i64>().max(0) as usize;
        let all = list(&gear["drone_design"]["design"]);
        let all = &all[..n.min(all.len())];
        match all.first() {
            Some(first) if all.len() == n && truthy(first) && all.iter().all(|d| d == first) => {
                &self.items["drone_designs"][first.as_str().unwrap_or_default()]["set_bonus"]
            }
            _ => &Value::Null,
        }
    }

    /// The combat values of an equipment.
    pub fn values(&self, gear: &Value, shield_share: f64) -> Values {
        let hit = number(&self.combat()["laser_hit_chance"]);
        let y = self.outfit(gear, shield_share);
        let ammo = gear["ammunition"].as_str().unwrap_or_default();
        let multiplier = self.items["laser_ammo"][ammo]["multiplier"]
            .as_f64()
            .unwrap_or(1.0);
        // 0.88: the mean of the random roll
        let mut damage = (y.lasers.iter().sum::<f64>() * multiplier + y.laser_extra) * 0.88 * hit;
        let set = self.drone_set(gear);
        let on_drones = self.drone_slots(gear) as f64 / y.lasers.len().max(1) as f64;
        damage *= 1.0 + number(&set["drone_laser"]) * on_drones.min(1.0);
        let mut dps = damage / number(&self.combat()["laser_interval_sec"]);
        if truthy(&gear["particle"]) {
            dps += self.particle_dps(gear);
        }
        let shield: f64 = y.shields.iter().map(|s| s.0).sum();
        let absorb = if shield != 0.0 {
            y.shields.iter().map(|s| s.0 * s.1).sum::<f64>() / shield
        } else {
            0.0
        };
        let ship = self.ship(gear);
        let hp = number(&ship["hp"]) * (1.0 + number(&set["hp"]));
        let ehp = hp + shield * 2.5 * (absorb + 0.2).min(1.0);
        let mut v = Values {
            dps,
            hp,
            shield,
            absorb,
            ehp,
            speed: number(&ship["base_speed"]) + y.speeds.iter().sum::<f64>(),
            power: power_score(dps, ehp),
            lasers: y.lasers.len() as i64,
            laser_slots: y.laser_slots,
            generators: (y.shields.len() + y.speeds.len()) as i64,
            generator_slots: y.generator_slots,
        };
        self.apply_skills(gear, &mut v, hit);
        self.apply_modules(gear, &mut v, hit);
        v
    }

    // ------------------------------------------------------------ skills and upgrades
    /// The total of one skill effect: percents as a ratio, points as they are.
    pub fn skill_value(&self, gear: &Value, effect: &str) -> f64 {
        let mut out = 0.0;
        for (sid, level) in counts(gear, "skills").filter(|(_, l)| *l != 0) {
            let s = &self.skills[sid];
            let values = list(&s["values"]);
            if s["effect"] == effect && !values.is_empty() {
                let v = number(&values[(level.max(1) as usize).min(values.len()) - 1]);
                out += if s["unit"] == "absolute" {
                    v
                } else {
                    v / 100.0
                };
            }
        }
        out
    }

    /// The laser damage multiplier of the upgrades and the hunting skills.
    pub fn laser_factor(&self, gear: &Value, pvp: bool) -> f64 {
        let hunting = if pvp { "pvp_laser" } else { "npc_laser" };
        (1.0 + LASER_STEP * number(&gear["upgrade"]["laser"]))
            * (1.0 + self.skill_value(gear, hunting))
    }

    fn apply_skills(&self, gear: &Value, v: &mut Values, hit: f64) {
        if !truthy(&gear["skills"]) && !truthy(&gear["upgrade"]) {
            return;
        }
        let upgrade = SHIELD_STEP * number(&gear["upgrade"]["shield"]);
        v.shield *= 1.0 + upgrade + self.skill_value(gear, "shield");
        v.absorb = if v.shield != 0.0 {
            (v.absorb + self.skill_value(gear, "absorb")).min(1.0)
        } else {
            0.0
        };
        v.hp += self.skill_value(gear, "hp_flat");
        let better = (hit + self.skill_value(gear, "laser_hit_chance")).min(1.0);
        v.dps = v.dps * self.laser_factor(gear, false) * better / hit.max(0.01);
        let evasion = self.skill_value(gear, "evasion").min(0.5);
        v.ehp = (v.hp + v.shield * 2.5 * (v.absorb + 0.2).min(1.0)) / (1.0 - evasion);
        v.power = power_score(v.dps, v.ehp);
    }

    // ------------------------------------------------------------ ship modules and Quantum Fluid Cores
    /// A module's effects on this ship, `None` when it does not count there.
    pub(crate) fn module_effect(&self, m: &Value, ship: &str) -> Option<Effects> {
        let info = self.modules.info(m["loot"].as_str()?)?;
        let on = |ships: &Value| list(ships).iter().any(|s| s == ship);
        if info.get("unstable").is_none() {
            return on(&info["ships"])
                .then(|| info["effects"].as_object().cloned().unwrap_or_default());
        }
        if !on(&m["ships"]) {
            return None;
        }
        let mut out = Effects::new();
        for a in list(&m["attribute"]) {
            for k in lo_game::ship_module::attr_keys(a[0].as_str().unwrap_or_default()) {
                add(&mut out, k, number(&a[1]));
            }
        }
        Some(out)
    }

    /// The modules that count on the current ship: the best of each type, as many as its slots.
    fn fitted_modules(&self, gear: &Value) -> Vec<(f64, Effects)> {
        let ship = gear["ship"].as_str().unwrap_or_default();
        let mut best: Vec<(&str, f64, Effects)> = Vec::new();
        for m in list(&gear["modules"]) {
            let Some(e) = self.module_effect(m, ship) else {
                continue;
            };
            let kind = m["loot"].as_str().and_then(|l| self.modules.kind(l));
            let kind = kind.unwrap_or_default();
            let weight = weight(&e);
            match best.iter_mut().find(|b| b.0 == kind) {
                Some(b) if weight > b.1 => (b.1, b.2) = (weight, e),
                Some(_) => {}
                None => best.push((kind, weight, e)),
            }
        }
        best.sort_by(|a, b| b.1.total_cmp(&a.1));
        best.truncate(self.modules.slots(ship).max(0) as usize);
        best.into_iter().map(|(_, w, e)| (w, e)).collect()
    }

    /// The bonuses of the fitted modules and of the cores bound to the current ship, as ratios.
    pub fn module_effects(&self, gear: &Value) -> Effects {
        let mut out = Effects::new();
        for (_, e) in self.fitted_modules(gear) {
            for (k, v) in &e {
                add(&mut out, k, number(v));
            }
        }
        let total = |c: &Value| -> f64 {
            let all = list(&c["attributes"]);
            all.iter().map(|a| number(&a[1])).sum()
        };
        let mut cores: Vec<&Value> = list(&gear["qfc"]).iter().collect();
        cores.sort_by(|a, b| total(b).total_cmp(&total(a)));
        let mut seen = Vec::new();
        for c in cores {
            let kind = Qfc::kind(c["loot"].as_str().unwrap_or_default());
            if c["ship"] != gear["ship"] || seen.contains(&kind) {
                continue;
            }
            seen.push(kind);
            for a in list(&c["attributes"]) {
                for k in qfc::attr_keys(a[0].as_str().unwrap_or_default()) {
                    add(&mut out, k, number(&a[1]) / 100.0);
                }
            }
        }
        out
    }

    fn apply_modules(&self, gear: &Value, v: &mut Values, hit: f64) {
        let e = self.module_effects(gear);
        if e.is_empty() {
            return;
        }
        let (hp, shield) = (1.0 + effect(&e, "hp"), 1.0 + effect(&e, "shield"));
        let better = (hit + effect(&e, "laser_hit_chance")).min(1.0);
        v.dps = v.dps * (1.0 + effect(&e, "laser") + effect(&e, "npc")) * better / hit.max(0.01);
        let (hull, cover) = (v.hp, v.shield * 2.5 * (v.absorb + 0.2).min(1.0));
        let evasion = effect(&e, "evasion").min(0.5);
        v.ehp = v.ehp * (hull * hp + cover * shield) / (hull + cover).max(1.0) / (1.0 - evasion);
        v.hp *= hp;
        v.shield *= shield;
        v.speed *= 1.0 + effect(&e, "speed");
        v.power = power_score(v.dps, v.ehp);
    }

    // ------------------------------------------------------------ particle weapons
    /// Damage per hit of these drives together, and the radius of their field.
    pub fn drive_power(&self, loots: &[&str]) -> (f64, f64) {
        let p = &self.particle;
        let common = &p["drive_common"];
        let big = |l: &str| number(&p["drives"][l]["shot"]) >= 2.0;
        let n = loots.iter().filter(|l| big(l)).count() as f64;
        let (mut multiplier, mut area) = (1.0, number(&common["area"]));
        for row in list(&common["set"]) {
            if n >= number(&row[0]) {
                (multiplier, area) = (number(&row[1]), number(&row[2]));
            }
        }
        let damage = loots
            .iter()
            .map(|l| number(&p["drives"][*l]["damage"]) * if big(l) { multiplier } else { 1.0 })
            .sum();
        (damage, area)
    }

    /// The best cannon every 4 s, the drives' field every 10 s.
    fn particle_dps(&self, gear: &Value) -> f64 {
        let (p, g) = (&self.particle, &gear["particle"]);
        let (c, d) = (&p["cannon_common"], &p["drive_common"]);
        let mut out = 0.0;
        let cannons = g["cannons"].as_object().into_iter().flatten();
        let best = cannons
            .filter_map(|(_, l)| p["cannons"].get(l.as_str()?))
            .map(|row| number(&row["base"]))
            .fold(0.0, f64::max);
        if best != 0.0 {
            let roll = number(&c["damage_range"][0]) + number(&c["damage_range"][1]);
            let crit = 1.0 + number(&c["crit"]) * number(&c["crit_damage"]);
            let average = roll / 2.0 * number(&c["hit"]) * crit;
            out += best * SLUG_ESTIMATE * average / number(&c["interval_sec"]);
        }
        let drives: Vec<&str> = list(&g["drives"])
            .iter()
            .filter_map(Value::as_str)
            .filter(|l| p["drives"].get(l).is_some())
            .collect();
        if !drives.is_empty() {
            let field = self.drive_power(&drives).0 * GSP_ESTIMATE * number(&d["hit"]);
            out += field * number(&d["duration_sec"]) / number(&d["cooldown_sec"]);
        }
        out
    }

    // ------------------------------------------------------------ drones and cargo
    /// Can `n` more of this drone fly? Apis and Zeus are one of each, the others share the ordinary places.
    pub fn drone_room(&self, drones: &Value, loot: &str, n: i64) -> bool {
        let single = |l: &str| truthy(&self.items["drones"][l]["single"]);
        if single(loot) {
            return drones[loot].as_i64().unwrap_or(0) + n <= 1;
        }
        let all = drones.as_object().into_iter().flatten();
        let have: i64 = all
            .filter(|(l, _)| !single(l))
            .map(|(_, v)| v.as_i64().unwrap_or(0))
            .sum();
        have + n <= number(&self.items["max_drones"]) as i64
    }

    /// An old save's drones within the rule: the extra ones are dropped.
    pub fn fix_drones(&self, drones: &mut Value) {
        let mut out = json!({});
        for (loot, n) in drones.as_object().into_iter().flatten() {
            for _ in 0..n.as_i64().unwrap_or(0) {
                if self.items["drones"].get(loot).is_none() || !self.drone_room(&out, loot, 1) {
                    break;
                }
                out[loot] = json!(out[loot].as_i64().unwrap_or(0) + 1);
            }
        }
        *drones = out;
    }

    pub fn cargo_capacity(&self, gear: &Value) -> i64 {
        let cargo = number(&self.ship(gear)["cargo"]) as i64;
        let base = if cargo == 0 { 100 } else { cargo };
        let double = if truthy(&gear["extras"][CARGO_CPU]) {
            number(&self.items["extras"][CARGO_CPU]["cargo_multiplier"])
        } else {
            1.0
        };
        (base as f64 * double) as i64
    }
}
