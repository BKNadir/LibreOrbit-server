//! Status effects (`status_effects.py`): the timed effects of an entity, the combined values the world reads and the
//! profile bonuses they produce. `world.py` applies them.

use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effects {
    /// type -> the effects (`[{end_time, value, source, …}]`).
    d: Map<String, Value>,
}

fn value(e: &Value, key: &str, default: f64) -> f64 {
    e.get(key).and_then(Value::as_f64).unwrap_or(default)
}

impl Effects {
    pub fn new() -> Effects {
        Effects::default()
    }

    /// `add`: a timed effect (`extra` fields go with it).
    pub fn add(
        &mut self,
        kind: &str,
        sec: f64,
        val: Value,
        source: Option<&str>,
        now: f64,
        extra: Map<String, Value>,
    ) -> Value {
        let mut e = extra;
        e.insert("end_time".into(), json!(now + sec));
        e.insert("value".into(), val);
        e.insert("source".into(), source.map_or(Value::Null, |s| json!(s)));
        let row = Value::Object(e);
        self.d
            .entry(kind.to_string())
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .expect("effects")
            .push(row.clone());
        row
    }

    /// `get`: the ongoing effects (the expired ones stay until `expired` reports them).
    pub fn get(&self, kind: &str, now: f64) -> Vec<&Value> {
        self.d
            .get(kind)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|e| now < value(e, "end_time", 0.0))
            .collect()
    }

    /// `remove`: by type (everything of it) and/or by source (the effects from it).
    pub fn remove(&mut self, kind: Option<&str>, source: Option<&str>) {
        let keys: Vec<String> = kind
            .map(|k| vec![k.to_string()])
            .unwrap_or_else(|| self.d.keys().cloned().collect());
        for k in keys {
            let kept: Vec<Value> = self
                .d
                .get(&k)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|e| {
                    source.is_some_and(|s| e.get("source").and_then(Value::as_str) != Some(s))
                })
                .cloned()
                .collect();
            if kept.is_empty() {
                self.d.shift_remove(&k);
            } else {
                self.d.insert(k, Value::Array(kept));
            }
        }
    }

    /// `expired`: the types with an ended effect (pruned) -> the types to recalculate.
    pub fn expired(&mut self, now: f64) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let keys: Vec<String> = self.d.keys().cloned().collect();
        for k in keys {
            let rows = self
                .d
                .get(&k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if rows.iter().any(|e| now >= value(e, "end_time", 0.0)) {
                out.insert(k.clone());
                let alive: Vec<Value> = rows
                    .into_iter()
                    .filter(|e| now < value(e, "end_time", 0.0))
                    .collect();
                if alive.is_empty() {
                    self.d.shift_remove(&k);
                } else {
                    self.d.insert(k, Value::Array(alive));
                }
            }
        }
        out
    }

    fn max_value(&self, kind: &str, now: f64, default: f64) -> f64 {
        self.get(kind, now)
            .into_iter()
            .map(|e| value(e, "value", 0.0))
            .fold(default, f64::max)
    }

    fn min_value(&self, kind: &str, now: f64) -> Option<f64> {
        self.get(kind, now)
            .into_iter()
            .map(|e| value(e, "value", 0.0))
            .reduce(f64::min)
    }

    fn sum(&self, kind: &str, now: f64) -> f64 {
        self.get(kind, now)
            .into_iter()
            .map(|e| value(e, "value", 0.0))
            .sum()
    }

    pub fn slow(&self, now: f64) -> f64 {
        self.max_value("slow", now, 0.0)
            .max(if self.get("infection", now).is_empty() {
                0.0
            } else {
                0.1
            })
    }

    pub fn frozen(&self, now: f64) -> bool {
        !self.get("frozen", now).is_empty()
    }

    /// `immobile`: held in place without being frozen (Aurum cannon): no movement, but it still fires.
    pub fn immobile(&self, now: f64) -> bool {
        !self.get("immobile", now).is_empty()
    }

    pub fn accuracy_loss(&self, now: f64) -> f64 {
        self.sum("hit", now).min(1.0)
    }

    pub fn shield_damage(&self, now: f64) -> f64 {
        self.max_value("shield_damage_taken", now, 1.0)
    }

    pub fn damage_bonus(&self, now: f64) -> f64 {
        self.sum("damage_bonus", now)
    }

    /// The player's damage reduction (`weakness`: Emperor Sibelon's damage capsules add up).
    pub fn weakness(&self, now: f64) -> f64 {
        self.sum("weakness", now)
    }

    /// The sources of the ongoing effects of one type (`capsule_tick` lifts a dead Emperor's weakness).
    pub fn sources(&self, kind: &str, now: f64) -> Vec<String> {
        self.get(kind, now)
            .into_iter()
            .filter_map(|e| e.get("source").and_then(Value::as_str).map(str::to_string))
            .collect()
    }

    pub fn invulnerable(&self, now: f64) -> bool {
        !self.get("immune_until", now).is_empty()
    }

    pub fn speed_cap(&self, now: f64) -> Option<f64> {
        self.min_value("speed_limit", now)
    }

    /// `ability`: one key of the active `skill` effects (`mirror`, `absorb_hp` …).
    pub fn ability(&self, key: &str, now: f64) -> Option<Value> {
        self.get("skill", now)
            .into_iter()
            .find_map(|e| e.get("value")?.get(key).cloned())
    }

    pub fn speed_factor(&self, now: f64) -> f64 {
        if self.frozen(now) || self.immobile(now) {
            0.0
        } else {
            1.0 - self.slow(now)
        }
    }

    /// `poison_due`: the damage hits whose time has come (the effect advances).
    pub fn poison_due(&mut self, now: f64) -> Vec<f64> {
        let mut hits = Vec::new();
        let Some(rows) = self.d.get_mut("poison").and_then(Value::as_array_mut) else {
            return hits;
        };
        for e in rows.iter_mut() {
            let end = value(e, "end_time", 0.0);
            if now >= end {
                continue;
            }
            let next_field = e.get("next").and_then(Value::as_f64);
            let next = next_field.unwrap_or(0.0);
            let remaining = value(e, "remaining", 1.0);
            if now < next || remaining <= 0.0 {
                continue;
            }
            let dmg = value(e, "value", 0.0).min(remaining);
            hits.push(dmg);
            let rem = e.get("remaining").and_then(Value::as_f64).unwrap_or(dmg) - dmg;
            let val = value(e, "value", 0.0);
            let inc = value(e, "increase", 0.0);
            let max = value(e, "max_count", val);
            if let Some(o) = e.as_object_mut() {
                o.insert("remaining".into(), json!(rem));
                o.insert("value".into(), json!((val + inc).min(max)));
                o.insert("next".into(), json!(next_field.unwrap_or(now) + 1.0));
            }
        }
        hits
    }

    /// `mods`: the player's effects into the profile's bonuses.
    pub fn mods(&self, now: f64) -> Map<String, Value> {
        let mut out = Map::new();
        let add = |out: &mut Map<String, Value>, k: &str, v: f64| {
            let cur = out.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            out.insert(k.to_string(), json!(cur + v));
        };
        if !self.get("infection", now).is_empty() {
            out.insert("laser".into(), json!(0.1));
            out.insert("rocket".into(), json!(0.1));
            out.insert("hp_multiplier".into(), json!(0.85));
        }
        if self.slow(now) != 0.0 {
            add(&mut out, "speed", -self.slow(now));
        }
        if self.frozen(now) || self.immobile(now) {
            out.insert("fixed_speed".into(), json!(0));
        }
        if self.accuracy_loss(now) != 0.0 {
            add(&mut out, "hit", -self.accuracy_loss(now));
        }
        let burst = self.max_value("speed_up", now, 0.0);
        if burst != 0.0 {
            out.insert("floor_speed".into(), json!(burst));
        }
        if let Some(cap) = self.speed_cap(now) {
            out.insert("max_speed".into(), json!(cap));
        }
        for e in self.get("skill", now) {
            if let Some(mods) = e
                .get("value")
                .and_then(|v| v.get("mods"))
                .and_then(Value::as_object)
            {
                for (k, v) in mods {
                    add(&mut out, k, v.as_f64().unwrap_or(0.0));
                }
            }
        }
        let weak: f64 = self.sum("weakness", now);
        if weak != 0.0 {
            add(&mut out, "laser", -weak);
            add(&mut out, "rocket", -weak);
        }
        out
    }
}
