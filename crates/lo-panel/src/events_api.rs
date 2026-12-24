//! `panel.py`'s Events page: `/api/events` (the event list and the pass cards) and its POST (the panel's event choices).

use lo_core::Layout;
use lo_core::settings::{self, Settings, Values, schema};
use lo_data::GameData;
use lo_game::event_appearances::Appearances;
use lo_game::event_calendar::EventCalendar;
use serde_json::{Map, Value, json};
use std::sync::Arc;

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// The event list (`event_list`): the calendar rows without the schedule's own fields.
pub fn event_list(layout: &Layout) -> Result<Vec<Value>, String> {
    let t = now();
    let q = format!("start={t}&bit={}", t + 1.0);
    let v = crate::calendar_api::calendar(layout, &q)?;
    let mut rows = v["events"].as_array().cloned().unwrap_or_default();
    for r in &mut rows {
        if let Some(m) = r.as_object_mut() {
            for k in ["ranges", "active_ranges", "sessions", "next"] {
                m.remove(k);
            }
        }
    }
    Ok(rows)
}

fn default_of(key: &str) -> Value {
    schema().get(key).map_or(Value::Null, |s| s.default.clone())
}

fn active_profile(layout: &Layout) -> Value {
    std::fs::read_to_string(layout.profile_path(None))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({}))
}

/// The calendar, for `running_pass`'s period checks.
fn calendar_of(layout: &Layout, vals: &Value) -> Option<EventCalendar> {
    let data = GameData::new(layout.data.clone(), None);
    let settings = Settings::fixed(Values::clean(vals));
    EventCalendar::load(&data, Arc::new(settings)).ok()
}

/// `running_pass`: the active save's running Battle Pass (event key, end, record).
fn running_pass(
    evs: &[Value],
    vals: &Value,
    cal: &EventCalendar,
    t: f64,
    profile: &Value,
) -> Option<(String, f64, Value)> {
    let bp = profile
        .get("battle_pass")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let period = bp.get("period").and_then(Value::as_str).unwrap_or("");
    let ev = period
        .rsplit_once('-')
        .map_or(period, |(a, _)| a)
        .to_string();
    let duration = vals
        .get("battle_pass_duration")
        .cloned()
        .unwrap_or_else(|| default_of("battle_pass_duration"))
        .as_f64()
        .unwrap_or(14.0);
    let end = bp.get("start").and_then(Value::as_f64).unwrap_or(0.0) + duration * 86400.0;
    let known = evs.iter().any(|e| e["key"].as_str() == Some(ev.as_str()));
    let sel = vals.get("events").and_then(Value::as_object);
    if !known || end <= t || sel.and_then(|s| s.get(&ev)).and_then(Value::as_str) == Some("off") {
        return None;
    }
    let start = bp.get("start").and_then(Value::as_f64).unwrap_or(0.0);
    if sel.and_then(|s| s.get(&ev)).and_then(Value::as_str) != Some("on")
        && cal.period(&ev, start).is_none()
        && cal.period(&ev, t).is_none()
    {
        return None;
    }
    Some((ev, end, bp))
}

/// `pass_status`: the season and Battle Pass cards.
fn pass_status(layout: &Layout, evs: &[Value]) -> Value {
    let t = now();
    let vals = crate::settings_api::game_values(layout);
    let days = |k: &str| {
        vals.get(k)
            .cloned()
            .unwrap_or_else(|| default_of(k))
            .as_i64()
            .unwrap_or(0)
    };
    let profile = active_profile(layout);
    let season = profile.get("season").cloned().unwrap_or_else(|| json!({}));
    let s_end = season.get("start").and_then(Value::as_f64).unwrap_or(0.0)
        + days("season_duration") as f64 * 86400.0;
    let season_card = match season.get("period").and_then(Value::as_str) {
        Some(period) if s_end > t => {
            let data = GameData::new(layout.data.clone(), None);
            let name = Appearances::load(&data)
                .ok()
                .and_then(|a| {
                    a.season(period)
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_default();
            json!({"name": name, "left_sec": (s_end - t) as i64})
        }
        _ => Value::Null,
    };
    let mut out = Map::new();
    out.insert("season".into(), season_card);
    out.insert("season_days".into(), json!(days("season_duration")));
    out.insert("pass_days".into(), json!(days("battle_pass_duration")));
    out.insert("pass".into(), Value::Null);
    let cal = calendar_of(layout, &vals);
    let run = cal
        .as_ref()
        .and_then(|c| running_pass(evs, &vals, c, t, &profile));
    if let Some((ev, end, bp)) = run
        && let Some(row) = evs.iter().find(|e| e["key"].as_str() == Some(ev.as_str()))
    {
        out.insert(
            "pass".into(),
            json!({"name": row["name"], "left_sec": (end - t) as i64,
                   "bought": bp.get("purchased").is_some_and(settings::truthy)}),
        );
    }
    let passes: Vec<&Value> = evs
        .iter()
        .filter(|e| e["category"].as_str() == Some("pass"))
        .collect();
    out.insert(
        "pass_open".into(),
        passes
            .iter()
            .find(|e| e["enabled"] == Value::Bool(true))
            .map(|e| e["name"].clone())
            .unwrap_or(Value::Null),
    );
    let mut soon: Vec<&Value> = passes
        .iter()
        .copied()
        .filter(|e| e["next_day"].is_i64() && e["state"].as_str() != Some("off"))
        .collect();
    soon.sort_by_key(|e| e["next_day"].as_i64().unwrap_or(0));
    out.insert(
        "pass_next".into(),
        soon.first().map_or(
            Value::Null,
            |e| json!({"name": e["name"], "days": e["next_day"]}),
        ),
    );
    Value::Object(out)
}

/// `events_page`.
pub fn page(layout: &Layout) -> Result<Value, String> {
    let events = event_list(layout)?;
    let passes = pass_status(layout, &events);
    Ok(json!({"events": events, "passes": passes}))
}

/// `/api/events` POST: the panel's event choices (`SET.EVENT_STATES`; anything else goes back to the calendar).
pub fn set_events(layout: &Layout, body: &Value) -> Result<Value, String> {
    let path = layout.settings_path(None);
    let mut vals = crate::settings_api::game_values(layout);
    let mut ev = vals
        .get("events")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let data = GameData::new(layout.data.clone(), None);
    let settings = Settings::fixed(Values::clean(&vals));
    let cal = EventCalendar::load(&data, Arc::new(settings)).map_err(|e| e.to_string())?;
    let states = ["on", "off"];
    if let Some(to) = body.get("all").and_then(Value::as_str) {
        let kind = body.get("type").and_then(Value::as_str);
        for key in cal.event_keys() {
            let Some(e) = cal.event(&key) else { continue };
            let yearly = e.data.get("periods").is_some();
            if kind.is_some_and(|k| k != if yearly { "yearly" } else { "weekly" }) {
                continue;
            }
            if states.contains(&to) {
                ev.insert(key.clone(), json!(to));
            } else {
                ev.remove(&key);
            }
        }
    }
    if let Some(changes) = body.get("changes").and_then(Value::as_object) {
        for (k, v) in changes {
            if cal.event(k).is_none() {
                continue;
            }
            match v.as_str().filter(|s| states.contains(s)) {
                Some(s) => {
                    ev.insert(k.clone(), json!(s));
                    if s == "on"
                        && let Some(c) = cal.conflicts(k)
                    {
                        for j in c {
                            if ev.get(j).and_then(Value::as_str) == Some("on") {
                                ev.remove(j);
                            }
                        }
                    }
                }
                None => {
                    ev.remove(k);
                }
            }
        }
    }
    // days each run of a yearly event lasts; null: the calendar's length
    let mut dur = vals
        .get("event_durations")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (k, v) in body["durations"].as_object().into_iter().flatten() {
        if cal.event(k).is_none_or(|e| !e.data.contains_key("periods")) {
            continue;
        }
        let one = Settings::fixed(Values::clean(&json!({"event_durations": {k: v}})));
        match one.event_duration(k) {
            Some(n) => dur.insert(k.clone(), json!(n)),
            None => dur.shift_remove(k),
        };
    }
    if body.get("reset_durations").is_some_and(settings::truthy) {
        dur.clear();
    }
    if let Some(map) = vals.as_object_mut() {
        map.insert("events".into(), Value::Object(ev));
        map.insert("event_durations".into(), Value::Object(dur));
    }
    let _ = settings::write(&path, &vals);
    page(layout)
}
