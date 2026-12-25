//! The extra portals of the event systems (`world.extra_gates`): the event gates' entries
//! (`event_gate.entry_portals`) and the windowed portals of Fiesta, Mimesis Mutiny and the World Boss.
//!
//! Only the portals are here: the event gates' rules are in `event_gates`, their waves in `gate_run`; the windowed gates' runs belong to
//! their modules.

use crate::event_calendar::EventCalendar;
use crate::map_links::MapLinks;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(crate) const PORTAL_BASE: i64 = 151_900_000;
const RESET_LOCK_SEC: f64 = 300.0;

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn i(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

/// The event gate data and the windowed portals' data.
pub struct EventPortals {
    pub(crate) gates: Value,
    fiesta: Value,
    mimesis: Value,
    world_boss: Value,
}

impl EventPortals {
    pub fn load(data: &GameData) -> Result<EventPortals, String> {
        let mut gates = data
            .raw("event_gates.json")
            .map_err(|e| format!("event_gates.json: {e}"))?["gates"]
            .clone();
        let extra = data
            .raw("extra_events.json")
            .map_err(|e| format!("extra_events.json: {e}"))?;
        // `fiesta.py` and `invasion.py` add theirs to the engine
        for (key, g) in ["fiesta", "invasion"]
            .iter()
            .flat_map(|e| extra[*e]["gates"].as_object().into_iter().flatten())
        {
            gates[key] = g.clone();
        }
        let fiesta = extra["fiesta"].clone();
        let major = data
            .raw("major_content.json")
            .map_err(|e| format!("major_content.json: {e}"))?;
        Ok(EventPortals {
            gates,
            fiesta,
            mimesis: major["mimesis"].clone(),
            world_boss: major["world_boss"].clone(),
        })
    }

    /// Every event gate, with those of Fiesta and of the Invasion.
    pub fn all(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.gates.as_object().into_iter().flatten()
    }

    fn home(&self, p: &Profile) -> i64 {
        crate::extra_portals::home_map(p.d["pilot"].get("factionId").and_then(Value::as_i64))
    }

    pub fn is_here(&self, want: &str, links: &MapLinks, p: &Profile, map_id: i64) -> bool {
        if want == "X-1" {
            return map_id == self.home(p);
        }
        links.map_class(map_id) == want
            && links.company(map_id) == p.d["pilot"].get("factionId").and_then(Value::as_i64)
    }

    pub(crate) fn today(now: f64) -> String {
        lo_core::pytime::localtime(now as i64)
            .map(|t| t.at.date().to_string())
            .unwrap_or_default()
    }

    /// Seconds until the next local midnight (`reset_in`).
    pub(crate) fn reset_in(now: f64) -> f64 {
        let Some(t) = lo_core::pytime::localtime(now as i64) else {
            return 86400.0;
        };
        let next = t.at.date() + chrono::Duration::days(1);
        next.and_hms_opt(0, 0, 0)
            .map(|dt| lo_core::pytime::timestamp(dt) - now)
            .unwrap_or(86400.0)
    }

    fn gate_state<'a>(&self, p: &'a Profile, key: &str) -> &'a Value {
        p.d.get("event_gates")
            .and_then(|g| g.get(key))
            .unwrap_or(&Value::Null)
    }

    /// `EventGates.running`: a run of the event's current edition is set up.
    pub fn running(&self, key: &str, p: &Profile, cal: &EventCalendar, now: f64) -> bool {
        let st = self.gate_state(p, key);
        if !st.get("ready").is_some_and(lo_core::settings::truthy) {
            return false;
        }
        let event = self.gates[key].get("event").and_then(Value::as_str);
        let cur = event.and_then(|e| cal.period(e, now).map(|(s, _)| s));
        // a run saved before the period was kept counts as this edition's
        let same_period = st.get("period").is_none_or(|v| v.as_f64() == cur);
        let daily_passed = self.reset_passed(p, key, now);
        (event.is_none() || (cal.is_active(event.unwrap_or(""), now) && same_period))
            && !daily_passed
    }

    /// `EventGates.allowed`: can the gate be entered now (the reason is only logged by OpenOrbit).
    fn allowed(
        &self,
        key: &str,
        p: &Profile,
        cal: &EventCalendar,
        settings: &Settings,
        now: f64,
    ) -> bool {
        if self.running(key, p, cal, now) {
            return true;
        }
        let g = &self.gates[key];
        if g.get("event")
            .and_then(Value::as_str)
            .is_some_and(|e| !cal.is_active(e, now))
        {
            return false;
        }
        let st = self.gate_state(p, key);
        let mut rule = g["rule"].clone();
        if settings.switch("no_entry_limit")
            && let Some(r) = rule.as_object_mut()
        {
            for k in ["once", "daily", "yearly", "cooldown_sec"] {
                r.remove(k);
            }
        }
        let r = |k: &str| rule.get(k).cloned().unwrap_or(Value::Null);
        if lo_core::settings::truthy(&r("cpu")) {
            return false;
        }
        if let Some(q) = rule
            .get("quest")
            .map(|q| q.to_string().trim_matches('"').to_string())
        {
            let active = p.d.get("quests").and_then(|q| q.get("active"));
            if !active.and_then(|a| a.get(&q)).is_some() {
                return false;
            }
        }
        let level = p.d["pilot"]
            .get("level")
            .and_then(Value::as_i64)
            .unwrap_or(1);
        if let Some(l) = r("level").as_i64()
            && level < l
        {
            return false;
        }
        if let Some(l) = r("max_level").as_i64()
            && level > l
        {
            return false;
        }
        if let Some(c) = r("company").as_i64()
            && Some(c) != p.d["pilot"].get("factionId").and_then(Value::as_i64)
        {
            return false;
        }
        if lo_core::settings::truthy(&r("once")) && i(st.get("done").unwrap_or(&Value::Null)) > 0 {
            return false;
        }
        let group = rule
            .get("group")
            .and_then(Value::as_str)
            .unwrap_or(key)
            .to_string();
        if lo_core::settings::truthy(&r("daily")) {
            let today = Self::today(now);
            let entered = self.gates.as_object().into_iter().flatten().any(|(k, v)| {
                (v["rule"].get("group").and_then(Value::as_str).unwrap_or(k) == group)
                    && self
                        .gate_state(p, k)
                        .get("last_day")
                        .and_then(Value::as_str)
                        == Some(today.as_str())
            });
            if entered {
                return false;
            }
        }
        if lo_core::settings::truthy(&r("yearly")) {
            let year = &Self::today(now)[..4];
            if st.get("last_year").and_then(Value::as_str) == Some(year) {
                return false;
            }
        }
        if lo_core::settings::truthy(&r("daily")) && Self::reset_in(now) <= RESET_LOCK_SEC {
            return false;
        }
        if let Some(period) = rule.get("period")
            && !cal.forced(g.get("event").and_then(Value::as_str).unwrap_or(""))
            && !span_at(period, now)
        {
            return false;
        }
        if let Some(cd) = r("cooldown_sec").as_f64() {
            let last_end = st.get("last_end").and_then(Value::as_f64).unwrap_or(0.0);
            if now < last_end + cd {
                return false;
            }
        }
        true
    }

    /// `EventGates.dest`: the map of the wave the run is on (the first if it is not set up).
    pub fn dest(&self, key: &str, p: &Profile) -> i64 {
        let g = &self.gates[key];
        let st = self.gate_state(p, key);
        let waves = g["waves"].as_array().cloned().unwrap_or_default();
        if waves.is_empty() {
            return 0;
        }
        if !st.get("ready").is_some_and(lo_core::settings::truthy) {
            return i(&waves[0]["map"]);
        }
        let order: Vec<i64> = st
            .get("order")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_else(|| (0..waves.len() as i64).collect());
        let wave = i(st.get("wave").unwrap_or(&Value::Null)).max(0) as usize;
        let idx = *order
            .get(wave.min(order.len().saturating_sub(1)))
            .unwrap_or(&0);
        waves.get(idx as usize).map(|w| i(&w["map"])).unwrap_or(0)
    }

    /// `EventGates.entry_portals`: the event gates' entry portals on this map (windowed ones have their own portal).
    #[allow(clippy::too_many_arguments)]
    pub fn event_entries(
        &self,
        links: &MapLinks,
        p: &Profile,
        cal: &EventCalendar,
        settings: &Settings,
        map_id: i64,
        faction: Option<i64>,
        now: f64,
        labyrinth: Option<Value>,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        let keys: BTreeSet<String> = self
            .gates
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        for key in keys {
            let g = &self.gates[&key];
            if g["rule"]
                .get("windowed")
                .is_some_and(lo_core::settings::truthy)
            {
                continue;
            }
            let entry = g.get("entry").and_then(Value::as_str).unwrap_or("X-1");
            if !self.is_here(entry, links, p, map_id) || !self.allowed(&key, p, cal, settings, now)
            {
                continue;
            }
            let dest = self.dest(&key, p);
            out.push(json!({
                "gateId": PORTAL_BASE + i(&g["uid"]), "x": 0, "y": 0, "target": dest,
                "designId": g["portal"], "gate": key, "event_gate": true,
                "arrival": center(links, dest),
            }));
        }
        // the Frozen Labyrinth's (`labyrinth::entry`)
        out.extend(labyrinth.filter(|_| map_id == self.home(p)));
        // open portals side by side on an arc above the middle of the map (the recording: 2-1's in the middle column)
        let cx = crate::extra_portals::MAP_W / 2;
        let cy = crate::extra_portals::MAP_H / 2;
        let n = out.len();
        for (k, g) in out.iter_mut().enumerate() {
            let a = -std::f64::consts::PI / 2.0 + (k as f64 - (n as f64 - 1.0) / 2.0) * 0.55;
            let mut x = (cx as f64 + a.cos() * 2400.0) as i64;
            let mut y = (cy as f64 + a.sin() * 2400.0) as i64;
            let pos = self.gates[g["gate"].as_str().unwrap_or("")]["position"]
                .get(faction.unwrap_or(0).to_string());
            if let Some(p) = pos.and_then(Value::as_array)
                && p.len() >= 2
            {
                x = i(&p[0]);
                y = i(&p[1]);
            }
            g["x"] = json!(x);
            g["y"] = json!(y);
        }
        out
    }

    /// `fiesta.portals`: the Fiesta portal with a window in X-1 while the event runs.
    pub fn fiesta(
        &self,
        links: &MapLinks,
        _p: &Profile,
        cal: &EventCalendar,
        map_id: i64,
        station: Option<&Value>,
        now: f64,
    ) -> Vec<Value> {
        let Some(st) = station else {
            return Vec::new();
        };
        let event = self
            .fiesta
            .get("event")
            .and_then(Value::as_str)
            .unwrap_or("fiesta");
        if !cal.is_active(event, now) || links.map_class(map_id) != "X-1" {
            return Vec::new();
        }
        let (sx, sy) = (f(&st["posX"]), f(&st["posY"]));
        let (cx, cy) = (
            (crate::extra_portals::MAP_W / 2) as f64,
            (crate::extra_portals::MAP_H / 2) as f64,
        );
        vec![json!({
            "gateId": 151_900_090, "x": (sx + (cx - sx) * 0.3) as i64,
            "y": (sy + (cy - sy) * 0.3 + 900.0) as i64, "target": 0,
            "designId": self.fiesta.get("portal_design").cloned().unwrap_or(json!(15)),
            "windowed": "fiesta",
            "tooltip": self.fiesta.get("tooltip").and_then(Value::as_str).unwrap_or("ttip_jumpgate_bday2025"),
        })]
    }

    /// `mimesis.portals`: the Escort portal at X-1/X-8 while the event runs.
    pub fn mimesis(
        &self,
        links: &MapLinks,
        p: &Profile,
        cal: &EventCalendar,
        map_id: i64,
        station: Option<&Value>,
        now: f64,
    ) -> Vec<Value> {
        let Some(st) = station else {
            return Vec::new();
        };
        let event = self
            .mimesis
            .get("event")
            .and_then(Value::as_str)
            .unwrap_or("mimesis_mutiny");
        let maps: Vec<i64> = self.mimesis["maps"]
            .as_object()
            .map(|o| o.values().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        let entries: Vec<&str> = self.mimesis["entries"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_else(|| vec!["X-1", "X-8"]);
        let cls = links.map_class(map_id);
        if !cal.is_active(event, now)
            || maps.contains(&map_id)
            || !entries.contains(&cls.as_str())
            || links.company(map_id) != p.d["pilot"].get("factionId").and_then(Value::as_i64)
        {
            return Vec::new();
        }
        let (sx, sy) = (f(&st["posX"]), f(&st["posY"]));
        let (cx, cy) = (
            (crate::extra_portals::MAP_W / 2) as f64,
            (crate::extra_portals::MAP_H / 2) as f64,
        );
        vec![json!({
            "gateId": 151_900_095, "x": (sx + (cx - sx) * 0.35) as i64,
            "y": (sy + (cy - sy) * 0.35 - 1500.0) as i64, "target": 0,
            "designId": self.mimesis.get("portal_design").cloned().unwrap_or(json!(1)),
            "windowed": "mimesis",
            "tooltip": self.mimesis.get("tooltip").and_then(Value::as_str).unwrap_or("ttip_jumpgate_escort"),
        })]
    }

    /// `world_boss.portals`: the temporary portal at X-1/X-8 while the window is open.
    #[allow(clippy::too_many_arguments)]
    pub fn world_boss(
        &self,
        links: &MapLinks,
        p: &Profile,
        cal: &EventCalendar,
        settings: &Settings,
        map_id: i64,
        station: Option<&Value>,
        now: f64,
    ) -> Vec<Value> {
        let Some(st) = station else {
            return Vec::new();
        };
        let map = i(&self.world_boss["map"]);
        let event = self
            .world_boss
            .get("event")
            .and_then(Value::as_str)
            .unwrap_or("world_boss");
        let entries: Vec<&str> = self.world_boss["entries"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_else(|| vec!["X-1", "X-8"]);
        let cls = links.map_class(map_id);
        if map_id == map
            || !cal.is_active(event, now)
            || !boss_window(&self.world_boss, settings, now).0
            || !entries.contains(&cls.as_str())
            || links.company(map_id) != p.d["pilot"].get("factionId").and_then(Value::as_i64)
        {
            return Vec::new();
        }
        let (sx, sy) = (f(&st["posX"]), f(&st["posY"]));
        let (cx, cy) = (
            (crate::extra_portals::MAP_W / 2) as f64,
            (crate::extra_portals::MAP_H / 2) as f64,
        );
        vec![json!({
            "gateId": 151_900_093, "x": (sx + (cx - sx) * 0.4) as i64,
            "y": (sy + (cy - sy) * 0.4 + 1300.0) as i64, "target": 0,
            "designId": self.world_boss.get("portal_design").cloned().unwrap_or(json!(1)),
            "windowed": "world_boss", "hint_target": map,
        })]
    }
}

/// `center(dest)`: the middle of the target map.
pub(crate) fn center(links: &MapLinks, map_id: i64) -> Value {
    let (w, h) = links.map_size(map_id);
    json!([w / 2, h / 2])
}

/// `world_boss.window`'s open flag: the always-open setting or one of the daily windows.
pub(crate) fn boss_window(d: &Value, settings: &Settings, now: f64) -> (bool, f64, f64, f64) {
    if settings.switch("session_always_open") {
        // `world_boss.WINDOW`: the always-open mode turns the window every 30 minutes.
        let w = 30.0 * 60.0;
        let a = now - now.rem_euclid(w);
        return (true, a, a + w, a + w);
    }
    let Some(t) = lo_core::pytime::localtime(now as i64) else {
        return (false, 0.0, 0.0, now + 86400.0);
    };
    let day = t.at.date();
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for delta in [-1i64, 0, 1] {
        let base = day + chrono::Duration::days(delta);
        for row in d["windows"].as_array().into_iter().flatten() {
            let Some(a) = row.get(0).and_then(Value::as_str) else {
                continue;
            };
            let Some(b) = row.get(1).and_then(Value::as_str) else {
                continue;
            };
            let (ah, am) = parse_hm(a);
            let (bh, bm) = parse_hm(b);
            if let (Some(s), Some(e)) = (base.and_hms_opt(ah, am, 0), base.and_hms_opt(bh, bm, 0)) {
                spans.push((lo_core::pytime::timestamp(s), lo_core::pytime::timestamp(e)));
            }
        }
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (a, b) in &spans {
        if *a <= now && now < *b {
            let next = spans
                .iter()
                .find(|(x, _)| *x > *a)
                .map(|(x, _)| *x)
                .unwrap_or(a + 86400.0);
            return (true, *a, *b, next);
        }
    }
    let next = spans
        .iter()
        .find(|(x, _)| *x > now)
        .map(|(x, _)| *x)
        .unwrap_or(now + 86400.0);
    (false, 0.0, 0.0, next)
}

fn parse_hm(s: &str) -> (u32, u32) {
    s.split_once(':')
        .and_then(|(h, m)| Some((h.parse().ok()?, m.parse().ok()?)))
        .unwrap_or((0, 0))
}

/// `event_calendar._span_at` for a month-day period list (`The Breach`'s 12-11 - 01-01).
fn span_at(period: &Value, now: f64) -> bool {
    use chrono::Datelike;
    let Some(t) = lo_core::pytime::localtime(now as i64) else {
        return false;
    };
    let date = t.at.date();
    for row in period.as_array().into_iter().flatten() {
        let Some(a) = row.get(0).and_then(Value::as_str) else {
            continue;
        };
        let Some(b) = row.get(1).and_then(Value::as_str) else {
            continue;
        };
        for dy in [-1i64, 0, 1] {
            let year = date.year() + dy as i32;
            let Some(start) = month_day(year, a) else {
                continue;
            };
            let Some(mut end) = month_day(year, b) else {
                continue;
            };
            if end <= start {
                end = month_day(year + 1, b).unwrap_or(end);
            }
            if start <= date && date < end {
                return true;
            }
        }
    }
    false
}

fn month_day(year: i32, s: &str) -> Option<chrono::NaiveDate> {
    let (m, d) = s.split_once('-')?;
    chrono::NaiveDate::from_ymd_opt(year, m.parse().ok()?, d.parse().ok()?)
}
