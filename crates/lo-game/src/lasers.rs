//! Special properties of the lasers (`lasers.py`): the hit damage, the flat and set bonuses, critical hits, overdrive,
//! range and HP changes, the Anchorlock slow and the Asmodeus Fervor. The data is `items.json` (`lasers`, `event_ammo`).

use lo_core::pyrandom::Random;
use serde_json::{Map, Value};

pub struct Lasers {
    /// `items.json`'s `lasers` (lootId -> properties).
    ls: Map<String, Value>,
    /// `items.json`'s `event_ammo` without the `_description` row.
    event_ammo: Map<String, Value>,
}

fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

/// The first multiplier in a `{name: multiplier}` table that matches the target's name with a word boundary (case
/// insensitive), as `lasers.name_match`.
fn name_match(table: &Map<String, Value>, target: Option<&str>) -> Option<f64> {
    let target = target?;
    let hay = target.to_lowercase();
    for (name, c) in table {
        let needle = name.to_lowercase();
        if needle.is_empty() {
            continue;
        }
        let mut start = 0;
        while let Some(pos) = hay[start..].find(&needle) {
            let i = start + pos;
            let j = i + needle.len();
            let before = i == 0 || !hay.as_bytes()[i - 1].is_ascii_alphabetic();
            let after = j >= hay.len() || !hay.as_bytes()[j].is_ascii_alphabetic();
            if before && after {
                return Some(num(Some(c)));
            }
            start = i + 1;
        }
    }
    None
}

/// `name_match` on a JSON table (an ammo's `target_multiplier`).
pub fn name_match_in(table: &Value, target: Option<&str>) -> Option<f64> {
    name_match(table.as_object()?, target)
}

/// `[count, chance, slow, sec]` of a laser's `slow`.
fn slow_rows(v: &Value) -> Vec<(i64, f64, f64, f64)> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let a = r.as_array()?;
            Some((
                a.first()?.as_i64()?,
                num(a.get(1)),
                num(a.get(2)),
                num(a.get(3)),
            ))
        })
        .collect()
}

impl Lasers {
    pub fn load(data: &lo_data::GameData) -> Result<Lasers, String> {
        let e = data
            .raw("items.json")
            .map_err(|err| format!("items.json: {err}"))?;
        let event_ammo = e["event_ammo"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| !k.starts_with('_'))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Ok(Lasers {
            ls: e["lasers"].as_object().cloned().unwrap_or_default(),
            event_ammo,
        })
    }

    fn laser<'a>(&'a self, loot: &str) -> Option<&'a Map<String, Value>> {
        self.ls.get(loot)?.as_object()
    }

    /// `name_match` on a laser's `target_multiplier` table (for the windows and the tests).
    pub fn target_multiplier(&self, loot: &str, target: Option<&str>) -> Option<f64> {
        let d = self.laser(loot)?;
        name_match(d.get("target_multiplier")?.as_object()?, target)
    }

    /// `hit`: a laser's hit damage on an alien (before the ammo and formation multipliers).
    /// Whether `items.json` knows this laser.
    pub fn has(&self, loot: &str) -> bool {
        self.ls.contains_key(loot)
    }

    pub fn hit(&self, loot: &str, target: Option<&str>, pvp: bool, rng: &mut Random) -> f64 {
        let Some(d) = self.laser(loot) else {
            return 0.0;
        };
        let h = if let Some(range) = d.get("damage_range").and_then(Value::as_array) {
            let lo = range
                .first()
                .map(|v| v.as_f64().unwrap_or(0.0) as i64)
                .unwrap_or(0);
            let hi = range
                .get(1)
                .map(|v| v.as_f64().unwrap_or(0.0) as i64)
                .unwrap_or(lo);
            rng.randint(lo, hi) as f64
        } else {
            num(d.get("damage"))
        };
        if pvp {
            return d.get("pvp_damage").map(|v| num(Some(v))).unwrap_or(h);
        }
        let h = h * (1.0 + num(d.get("alien_bonus")));
        if let Some(table) = d.get("target_multiplier").and_then(Value::as_object) {
            if let Some(c) = name_match(table, target) {
                return h * c;
            }
        }
        h
    }

    /// `flat_extra`: the flat extra damage per laser, added after the multipliers.
    pub fn flat_extra(&self, loots: &[String], pvp: bool) -> f64 {
        let key = if pvp { "pvp_extra" } else { "alien_extra" };
        loots
            .iter()
            .filter_map(|l| self.laser(l))
            .map(|d| num(d.get(key)))
            .sum()
    }

    /// `event_ammo`: the largest event multiplier of an ammo against a target, if its event is open.
    pub fn event_ammo(
        &self,
        ammo: &str,
        target_tip: Option<&str>,
        target_name: Option<&str>,
        is_active: &dyn Fn(&str) -> bool,
    ) -> Option<f64> {
        if target_tip.is_none() && target_name.is_none() {
            return None;
        }
        let mut best: Option<f64> = None;
        for (ev, tab) in &self.event_ammo {
            let Some(row) = tab.get(ammo).and_then(Value::as_object) else {
                continue;
            };
            if !is_active(ev) {
                continue;
            }
            let by_type = target_tip.is_some_and(|tip| {
                row.get("types")
                    .and_then(Value::as_array)
                    .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(tip)))
            });
            let by_name = row
                .get("names")
                .and_then(Value::as_array)
                .map(|names| {
                    let table: Map<String, Value> = names
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|n| (n.to_string(), serde_json::json!(1)))
                        .collect();
                    name_match(&table, target_name).is_some()
                })
                .unwrap_or(false);
            if by_type || by_name {
                let m = num(row.get("multiplier"));
                best = Some(best.map_or(m, |b| b.max(m)));
            }
        }
        best
    }

    /// `_table`: the value of the count's row (the last value after the table).
    fn table(tab: &Value, n: usize) -> f64 {
        let rows = tab.as_array().map(Vec::as_slice).unwrap_or(&[]);
        if n == 0 || rows.is_empty() {
            return 0.0;
        }
        num(rows.get((n - 1).min(rows.len() - 1)))
    }

    fn counts(ship: &[String]) -> Vec<(&str, usize)> {
        let mut out: Vec<(&str, usize)> = Vec::new();
        for l in ship {
            if let Some(e) = out.iter_mut().find(|(x, _)| *x == l.as_str()) {
                e.1 += 1;
            } else {
                out.push((l.as_str(), 1));
            }
        }
        out
    }

    /// `set_bonus`: the damage bonus by the count on the ship (and the PvP set bonus).
    pub fn set_bonus(&self, ship: &[String], pvp: bool) -> f64 {
        let mut bonus: f64 = 0.0;
        for (l, n) in Self::counts(ship) {
            let Some(d) = self.laser(l) else { continue };
            if let Some(tab) = d.get("set_bonus") {
                bonus += Self::table(tab, n);
            }
            if pvp && let Some(tab) = d.get("pvp_set") {
                bonus += Self::table(tab, n);
            }
        }
        bonus
    }

    /// `crit_chance`: the critical-hit chance (the best laser).
    pub fn crit_chance(&self, ship: &[String]) -> f64 {
        let mut out: f64 = 0.0;
        for (l, n) in Self::counts(ship) {
            let Some(k) = self
                .laser(l)
                .and_then(|d| d.get("crit"))
                .and_then(Value::as_object)
            else {
                continue;
            };
            let threshold = num(k.get("set_threshold"));
            let value = n as f64 * num(k.get("per_laser"))
                + if (n as f64) >= threshold {
                    num(k.get("set"))
                } else {
                    0.0
                };
            out = out.max(value.min(num(k.get("maximum"))));
        }
        out
    }

    /// `crit_damage`: the extra damage of the critical hits.
    pub fn crit_damage(&self, ship: &[String]) -> f64 {
        ship.iter()
            .filter_map(|l| {
                let d = self.laser(l)?;
                let c = d.get("crit")?.as_object()?;
                Some(num(d.get("damage")) * num(c.get("multiplier")))
            })
            .sum()
    }

    /// `overdrive`: the flat damage added every 5 s (the target multiplier applies, not the alien bonus).
    pub fn overdrive(&self, ship: &[String], target: Option<&str>, pvp: bool) -> f64 {
        ship.iter()
            .filter_map(|l| {
                let d = self.laser(l)?;
                let extra = d.get("extra_damage_5sec")?;
                let c = if pvp {
                    None
                } else {
                    d.get("target_multiplier")
                        .and_then(Value::as_object)
                        .and_then(|t| name_match(t, target))
                };
                let c = c.filter(|c| *c != 0.0).unwrap_or(1.0);
                Some(num(Some(extra)) * c)
            })
            .sum()
    }

    /// `range_factor`: the lasers' range change.
    pub fn range_factor(&self, ship: &[String]) -> f64 {
        let min = ship
            .iter()
            .filter_map(|l| self.laser(l).map(|d| num(d.get("range"))))
            .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |a| a.min(v))))
            .unwrap_or(0.0);
        1.0 + min
    }

    /// `hp_bonus`: the HP bonus for each laser on the ship.
    pub fn hp_bonus(&self, ship: &[String]) -> f64 {
        ship.iter()
            .filter_map(|l| self.laser(l))
            .map(|d| num(d.get("hp_per_laser")))
            .sum()
    }

    /// `slow_proc`: the Anchorlock chance, slow and duration by the count on the ship.
    pub fn slow_proc(&self, ship: &[String]) -> Option<(f64, f64, f64)> {
        let mut best: Option<(f64, f64, f64)> = None;
        for (l, n) in Self::counts(ship) {
            let Some(d) = self.laser(l) else { continue };
            let Some(rows) = d.get("slow") else { continue };
            for (count, chance, slow, sec) in slow_rows(rows) {
                if n as i64 >= count {
                    best = Some((chance, slow, sec));
                }
            }
        }
        best
    }

    fn fervor_cfg(&self, ship: &[String]) -> Option<&Value> {
        ship.iter()
            .find_map(|l| self.laser(l).and_then(|d| d.get("anger")))
    }

    /// The Asmodeus "Fervor" tier (`lasers.Fervor`).
    pub fn fervor_kill(&self, ship: &[String], level: &mut i64, until: &mut f64, now: f64) {
        let Some(cfg) = self.fervor_cfg(ship) else {
            return;
        };
        if now >= *until {
            *level = 0;
        }
        let tiers = cfg["tier"].as_array().map_or(0, |a| a.len()) as i64;
        *level = tiers.min(*level + 1);
        let first = num(cfg.get("first_sec"));
        let next = num(cfg.get("next_sec"));
        *until = now + if *level == 1 { first } else { next };
    }

    pub fn fervor_bonus(&self, ship: &[String], level: &mut i64, until: f64, now: f64) -> f64 {
        let Some(cfg) = self.fervor_cfg(ship) else {
            return 0.0;
        };
        if now >= until {
            *level = 0;
            return 0.0;
        }
        cfg["tier"]
            .as_array()
            .into_iter()
            .flatten()
            .take(*level as usize)
            .map(|v| num(Some(v)))
            .sum()
    }
}
