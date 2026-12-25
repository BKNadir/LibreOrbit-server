//! Keyed loot boxes (`loot.py`): the data, the spawning boxes, the unique rewards and the reward draw from the
//! contents. The collection itself (the world's boxes) comes with `world.py`.

use crate::event_appearances::Appearances;
use crate::event_calendar::EventCalendar;
use lo_core::pyrandom::Random;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value};
use std::collections::HashMap;

/// The Epic package row (`PACKAGE`).
const PACKAGE: &str = "package";
const BL_CACHE: &str = "UNSTABLE_BLACKLIGHT_CACHE";
pub const GREEN_KEY: &str = "resource_booty-key";
/// How long a box takes to open: whole seconds, for the client's counter.
pub const OPEN_SEC: i64 = 3;

pub struct Loot {
    /// `boxes.json`'s `boxes`.
    boxes: Map<String, Value>,
    /// `boxes.json`'s `single` (the prefixes of the unique rewards).
    single: Vec<String>,
    /// `boxes.json`'s `bl_repeat_uridium`.
    bl_repeat_uridium: i64,
    /// `boxes.json`'s `maps` compiled.
    maps: HashMap<String, regex::Regex>,
    /// The boxes' local design rows (`EG.box_rows`).
    local: HashMap<String, Vec<Value>>,
}

fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

fn int(v: Option<&Value>) -> i64 {
    v.map(|v| v.as_f64().unwrap_or(0.0) as i64).unwrap_or(0)
}

/// A number, or one between two.
pub fn amount(v: &Value, rng: &mut Random) -> i64 {
    match v.as_array() {
        Some(a) if a.len() == 2 => {
            rng.randint(a[0].as_i64().unwrap_or(0), a[1].as_i64().unwrap_or(0))
        }
        _ => v.as_f64().unwrap_or(0.0) as i64,
    }
}

/// `event_maps.roll`: what an event's box holds: all of `guaranteed`, `additional` by chance, and of `contents` one by weight
/// or (`mod` all) each by its own chance. The Proxium boosters raise the chance and the count in a `proxium` box.
pub fn roll(spec: &Value, mods: &Value, rng: &mut Random) -> Vec<(String, i64)> {
    const PROXIUM: &str = "resource_collectable_proxium";
    let bonus = |k: &str| {
        let on = lo_core::settings::truthy(&spec["proxium"]);
        if on {
            mods[k].as_f64().unwrap_or(0.0)
        } else {
            0.0
        }
    };
    let rows = |k: &str| spec[k].as_array().cloned().unwrap_or_default();
    let is_proxium = |r: &Value| r[0].as_str() == Some(PROXIUM);
    let pct = |r: &Value, d: f64| {
        r[2].as_f64().unwrap_or(d)
            + if is_proxium(r) {
                bonus("proxium_chance") * 100.0
            } else {
                0.0
            }
    };
    let take = |r: &Value, rng: &mut Random| {
        let k = if is_proxium(r) {
            1.0 + bonus("proxium")
        } else {
            1.0
        };
        let n = (amount(&r[1], rng) as f64 * k) as i64;
        (r[0].as_str().unwrap_or("").to_string(), n)
    };
    let mut out: Vec<_> = rows("guaranteed").iter().map(|r| take(r, rng)).collect();
    for r in rows("additional") {
        if rng.random() * 100.0 < pct(&r, 0.0) {
            out.push(take(&r, rng));
        }
    }
    let contents = rows("contents");
    if spec["mod"] == "all" {
        for r in &contents {
            if rng.random() * 100.0 < pct(r, 100.0) {
                out.push(take(r, rng));
            }
        }
        return out;
    }
    let weights: Vec<f64> = contents.iter().map(|r| pct(r, 1.0)).collect();
    if weights.iter().sum::<f64>() > 0.0 {
        out.push(take(&rng.choices(&contents, &weights, 1)[0], rng));
    }
    out
}

impl Loot {
    pub fn load(data: &GameData) -> Result<Loot, String> {
        let k = data
            .raw("boxes.json")
            .map_err(|e| format!("boxes.json: {e}"))?;
        let boxes = k["boxes"].as_object().cloned().unwrap_or_default();
        let single: Vec<String> = k["single"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let maps = k["maps"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(name, p)| Some((name.clone(), regex::Regex::new(p.as_str()?).ok()?)))
            .collect();
        let app = Appearances::load(data)?;
        let local = boxes
            .keys()
            .map(|kind| (kind.clone(), app.box_rows(kind)))
            .collect();
        Ok(Loot {
            boxes,
            single,
            bl_repeat_uridium: k["bl_repeat_uridium"].as_i64().unwrap_or(0),
            maps,
            local,
        })
    }

    fn box_<'a>(&'a self, kind: &str) -> Option<&'a Map<String, Value>> {
        self.boxes.get(kind)?.as_object()
    }

    /// `box_event`: the active event of the box's calendar.
    fn box_event(&self, kind: &str, cal: &EventCalendar, now: f64) -> Option<String> {
        let b = self.box_(kind)?;
        let events: Vec<String> = match b.get("calendar") {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            _ => return None,
        };
        events
            .into_iter()
            .find(|k| cal.event(k).is_some() && cal.is_active(k, now))
    }

    /// `active`: no calendar, or its event is open.
    pub fn active(&self, kind: &str, cal: &EventCalendar, now: f64) -> bool {
        self.box_(kind).is_some_and(|b| {
            b.get("calendar").is_none_or(Value::is_null) || self.box_event(kind, cal, now).is_some()
        })
    }

    /// `spawns`: the boxes that spawn on this map -> `[(type, count)]`.
    pub fn spawns(&self, map_name: &str, cal: &EventCalendar, now: f64) -> Vec<(String, i64)> {
        let mut out = Vec::new();
        for (kind, b) in &self.boxes {
            if !self.active(kind, cal, now) {
                continue;
            }
            let matches = b["maps"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|m| self.maps.get(m).is_some_and(|re| re.is_match(map_name)));
            if matches {
                out.push((kind.clone(), b["count"].as_i64().unwrap_or(0)));
            }
        }
        out
    }

    /// `respawn_delay`: the seconds before the box comes back.
    pub fn respawn_delay(&self, kind: &str, rng: &mut Random) -> f64 {
        let Some(r) = self
            .box_(kind)
            .and_then(|b| b.get("renew_sec"))
            .and_then(Value::as_array)
        else {
            return 0.0;
        };
        rng.uniform(num(r.first()), num(r.get(1)))
    }

    /// `owned`: does the player own the unique reward.
    pub fn owned(&self, p: &Profile, loot: &str) -> bool {
        if loot.contains("_design_") {
            if p.d["ships"]
                .as_object()
                .into_iter()
                .flatten()
                .any(|(_, s)| {
                    s["designs"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|d| d.as_str() == Some(loot)))
                })
            {
                return true;
            }
            return p.resource(loot) > 0.0;
        }
        if loot.starts_with("ship_") {
            return p.d["ships"]
                .as_object()
                .into_iter()
                .flatten()
                .any(|(_, s)| s["lootId"].as_str() == Some(loot));
        }
        if loot.starts_with("drone_")
            && p.d["drones"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|d| d["lootId"].as_str() == Some(loot))
        {
            return true;
        }
        p.resource(loot) > 0.0
            || p.d["items"]
                .as_object()
                .into_iter()
                .flatten()
                .any(|(_, v)| v.as_str() == Some(loot))
    }

    /// `unique`: a ship, a design or a drone (the rows that are not drawn twice).
    pub fn unique(&self, loot: &str) -> bool {
        self.single.iter().any(|p| loot.starts_with(p)) || loot.contains("_design_")
    }

    /// `design`: a row of the design bucket (a unique reward or an Epic package).
    fn design(&self, row: &Value) -> bool {
        row.as_array()
            .and_then(|a| a.first())
            .and_then(Value::as_str)
            == Some(PACKAGE)
            || row
                .as_array()
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                .is_some_and(|l| self.unique(l))
    }

    /// `gone`: an owned unique reward or a package all of whose parts are owned.
    pub fn gone(&self, p: &Profile, row: &Value) -> bool {
        let r = row.as_array().map(Vec::as_slice).unwrap_or(&[]);
        if r.first().and_then(Value::as_str) == Some(PACKAGE) {
            return r
                .get(1)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|part| {
                    part.as_array()
                        .and_then(|x| x.first())
                        .and_then(Value::as_str)
                })
                .all(|l| self.owned(p, l));
        }
        let loot = r.first().and_then(Value::as_str).unwrap_or("");
        self.unique(loot) && self.owned(p, loot)
    }

    /// `pick_all`: a reward from the box's contents -> `[(lootId, count)]`.
    pub fn pick_all(
        &self,
        p: &Profile,
        kind: &str,
        cal: &EventCalendar,
        now: f64,
        rng: &mut Random,
    ) -> Vec<(String, i64)> {
        let Some(b) = self.box_(kind) else {
            return Vec::new();
        };
        let mut rows: Vec<Value> = b["reward"].as_array().cloned().unwrap_or_default();
        if rows.is_empty()
            && let Some(event) = self.box_event(kind, cal, now)
        {
            rows = b["reward_event"][event]
                .as_array()
                .cloned()
                .unwrap_or_default();
        }
        if rows.is_empty() {
            return vec![(b["key"].as_str().unwrap_or("").to_string(), 1)];
        }
        if kind == BL_CACHE {
            let loot = rng.choice(&rows)[0].clone();
            let loot = loot.as_str().unwrap_or("");
            return if self.owned(p, loot) {
                vec![("currency_uridium".to_string(), self.bl_repeat_uridium)]
            } else {
                vec![(loot.to_string(), 1)]
            };
        }
        let mut pool: Vec<Value> = rows.iter().filter(|r| !self.gone(p, r)).cloned().collect();
        if pool.is_empty() {
            pool = rows.iter().filter(|r| !self.design(r)).cloned().collect();
        }
        let local: Vec<Value> = self
            .local
            .get(kind)
            .into_iter()
            .flatten()
            .filter(|r| {
                r.as_array()
                    .and_then(|a| a.first())
                    .and_then(Value::as_str)
                    .is_some_and(|l| !self.owned(p, l))
            })
            .cloned()
            .collect();
        let weight = |r: &Value| {
            r.as_array()
                .and_then(|a| a.get(2))
                .map(|v| num(Some(v)))
                .unwrap_or(0.0)
        };
        let wd: f64 = pool.iter().filter(|r| self.design(r)).map(weight).sum();
        let wl: f64 = local.iter().map(weight).sum();
        let k = if wd != 0.0 { wd / (wd + wl) } else { 1.0 };
        pool.extend(local);
        let weights: Vec<f64> = pool
            .iter()
            .map(|r| {
                if self.design(r) {
                    weight(r) * k
                } else {
                    weight(r)
                }
            })
            .collect();
        let row = rng.choices(&pool, &weights, 1)[0].clone();
        let r = row.as_array().map(Vec::as_slice).unwrap_or(&[]);
        if r.first().and_then(Value::as_str) == Some(PACKAGE) {
            return r
                .get(1)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_array)
                .filter_map(|x| {
                    let loot = x.first()?.as_str()?.to_string();
                    if self.unique(&loot) && self.owned(p, &loot) {
                        return None;
                    }
                    Some((loot, int(x.get(1))))
                })
                .collect();
        }
        let loot = r.first().and_then(Value::as_str).unwrap_or("").to_string();
        let amount = match r.get(1) {
            Some(Value::Array(a)) => {
                let lo = int(a.first());
                let hi = a
                    .get(1)
                    .map(|v| v.as_f64().unwrap_or(0.0) as i64)
                    .unwrap_or(lo);
                rng.randint(lo, hi)
            }
            Some(v) => int(Some(v)),
            None => 0,
        };
        vec![(loot, amount)]
    }

    /// `pick`: the first reward of `pick_all`.
    pub fn pick(
        &self,
        p: &Profile,
        kind: &str,
        cal: &EventCalendar,
        now: f64,
        rng: &mut Random,
    ) -> (String, i64) {
        self.pick_all(p, kind, cal, now, rng)
            .into_iter()
            .next()
            .unwrap_or_default()
    }

    /// The client's text when the box's key is missing (`boxes[kind].missing_message`).
    pub fn missing_message(&self, kind: &str) -> Option<String> {
        self.box_(kind)?
            .get("missing_message")
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    /// The lootId of the key the box needs (`boxes[kind].key`).
    pub fn key(&self, kind: &str) -> Option<String> {
        self.box_(kind)?
            .get("key")
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    pub fn name<'a>(&'a self, kind: &'a str) -> &'a str {
        let name = self.box_(kind).and_then(|b| b.get("name"));
        name.and_then(Value::as_str).unwrap_or(kind)
    }

    /// The logbook's line for its key.
    pub fn ledger(&self, kind: &str) -> Option<&str> {
        self.box_(kind)?.get("ledger")?.as_str()
    }

    /// Another one appears after it.
    pub fn comes_back(&self, kind: &str) -> bool {
        self.box_(kind)
            .is_some_and(|b| b.get("renew_sec").is_some_and(Value::is_array))
    }

    /// `key_line`: the HUD key counter (`0|A|<code>|<count>`), or None for a key with no counter.
    pub fn key_line(&self, p: &Profile, kind: &str) -> Option<String> {
        let b = self.box_(kind)?;
        let code = b.get("code").and_then(Value::as_str)?;
        let key = b.get("key").and_then(Value::as_str).unwrap_or("");
        Some(format!("0|A|{code}|{}", p.resource(key) as i64))
    }
}
