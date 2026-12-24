//! `panel.py`'s event calendar: `/api/calendar?start=&bit=` (at most 62 days) -> the events with their ranges,
//! sessions, the current or next period and the panel's own fields (`event_calendar.py`, `event_schedule.py`).

use lo_core::Layout;
use lo_core::settings::{Settings, Values};
use lo_data::GameData;
use lo_game::event_calendar::EventCalendar;
use lo_game::event_schedule::EventSchedule;
use serde_json::{Map, Value, json};
use std::sync::Arc;

const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const EVENT_DESCRIPTIONS: &str = include_str!("event_descriptions.json");

fn descriptions() -> Map<String, Value> {
    serde_json::from_str(EVENT_DESCRIPTIONS).unwrap_or_default()
}

fn session_name(uid: &str, kind: &str) -> String {
    let name = if kind == "session" { uid } else { kind };
    match name {
        "vortex" => "Vortex session",
        "world_boss" => "Boss fight",
        "kristallon" => "Apotheosis window",
        "mimesis" => "Mimesis run",
        "title_hunt" => "Prestige title hunt",
        "alien" => "Event aliens",
        "box" => "Event boxes",
        "map" => "Map event",
        _ => name,
    }
    .to_string()
}

fn period_text(start: f64, end: f64) -> String {
    let (Some(a), Some(b)) = (
        lo_core::pytime::localtime(start as i64),
        lo_core::pytime::localtime((end - 86400.0) as i64),
    ) else {
        return String::new();
    };
    use chrono::Datelike;
    format!(
        "{} {} – {} {}",
        MONTHS[(a.at.month() as usize - 1).min(11)],
        a.at.day(),
        MONTHS[(b.at.month() as usize - 1).min(11)],
        b.at.day()
    )
}

fn truthy(v: Option<&Value>) -> bool {
    v.is_some_and(lo_core::settings::truthy)
}

fn i(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

/// `/api/calendar`.
pub fn calendar(layout: &Layout, query: &str) -> Result<Value, String> {
    let q = |k: &str| {
        query
            .split('&')
            .find_map(|p| p.strip_prefix(&format!("{k}=")))
            .map(|v| v.to_string())
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let (Some(a), Some(b)) = (
        q("start").and_then(|v| v.parse::<f64>().ok()),
        q("bit").and_then(|v| v.parse::<f64>().ok()),
    ) else {
        return Err("Invalid date range.".into());
    };
    if !(b - a > 0.0 && b - a <= 62.0 * 86400.0) {
        return Err("Invalid date range.".into());
    }
    let vals = crate::settings_api::game_values(layout);
    let hep = truthy(vals.get("session_always_open"));
    let statuses = vals
        .get("events")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let data = GameData::new(layout.data.clone(), None);
    let settings = Settings::fixed(Values::clean(&vals));
    let cal = EventCalendar::load(&data, Arc::new(settings)).map_err(|e| e.to_string())?;
    let schedule = EventSchedule::load(&data).map_err(|e| e.to_string())?;
    let c = schedule.schedule(&cal, a, b, hep, &statuses);
    let descs = descriptions();
    let mut rows: Vec<Value> = Vec::new();
    for key in cal.event_keys() {
        let Some(e) = cal.event(&key) else { continue };
        let d = &e.data;
        let yearly = d.get("periods").is_some();
        let when = if yearly {
            let spans = cal.upcoming(&key, now, 366);
            let parts: Vec<String> = spans
                .iter()
                .take(4)
                .map(|s| {
                    period_text(
                        lo_core::pytime::timestamp(s.0),
                        lo_core::pytime::timestamp(s.1),
                    )
                })
                .collect();
            if parts.is_empty() {
                "No upcoming dates".to_string()
            } else {
                parts.join(", ") + if spans.len() > 4 { " …" } else { "" }
            }
        } else {
            let days: Vec<i64> = d
                .get("days")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_else(|| (0..7).collect());
            let mut w = if days.len() == 7 {
                "Every day".to_string()
            } else {
                days.iter()
                    .filter_map(|x| DAYS.get(*x as usize))
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            if let Some(hrs) = d.get("hours").and_then(Value::as_array) {
                let text: Vec<String> = hrs
                    .iter()
                    .filter_map(|r| Some((r.get(0)?.as_f64()?, r.get(1)?.as_f64()?)))
                    .map(|(x, y)| format!("{x:02.0}:00–{y:02.0}:00"))
                    .collect();
                if !text.is_empty() {
                    w.push(' ');
                    w.push_str(&text.join(", "));
                }
            }
            if let Some(n) = d.get("nth_of_month").and_then(Value::as_array) {
                w.push_str(&format!(
                    " (week {} of the month)",
                    n.iter()
                        .map(|x| i(x).to_string())
                        .collect::<Vec<_>>()
                        .join("/")
                ));
            }
            if let Some(wc) = d.get("week_cycle").and_then(Value::as_array) {
                w.push_str(&format!(
                    " (every {} weeks)",
                    wc.first().map(i).unwrap_or(0)
                ));
            }
            w
        };
        let per = cal.period(&key, now);
        let nxt = if yearly && per.is_none() {
            let t = lo_core::pytime::from_timestamp(now);
            cal.upcoming(&key, now, 366)
                .iter()
                .filter_map(|s| {
                    let t = t?;
                    (s.0 > t).then_some((s.0 - t).num_days() + 1)
                })
                .next()
        } else {
            None
        };
        // the length of the current or next run by the calendar (the duration field's hint)
        let stock_days = if yearly {
            cal.upcoming_stock(&key, now, 366).first().map(|(a, b)| {
                let start = a.date().and_time(Default::default());
                let secs = (*b - start).num_seconds();
                secs.div_euclid(86400) + i64::from(secs.rem_euclid(86400) > 0)
            })
        } else {
            None
        };
        let st = statuses.get(&key).and_then(Value::as_str);
        let kinds: Vec<&str> = e.kinds().iter().map(String::as_str).collect();
        let mut features: Vec<&str> = Vec::new();
        if kinds.contains(&"BattlePass") {
            features.push("pass");
        }
        let has_map =
            d.get("map").is_some() || d.get("map_extra").is_some() || kinds.contains(&"NpcEvent");
        if has_map {
            features.push("map");
        }
        if d.contains_key("gate_reward") {
            features.push("gate");
        }
        if d.contains_key("currency") {
            features.push("currency");
        }
        if d.contains_key("decor") {
            features.push("decor");
        }
        let category = if !yearly {
            "weekly"
        } else if features.contains(&"pass") {
            "pass"
        } else if features.contains(&"map") || features.contains(&"decor") {
            "map"
        } else {
            "special"
        };
        let enabled = match st {
            Some("on") => true,
            Some("off") => false,
            _ => per.is_some(),
        };
        let conflicts: Vec<String> = cal
            .conflicts(&key)
            .map(|c| {
                let mut out: Vec<String> = c
                    .iter()
                    .map(|j| {
                        cal.event(j)
                            .and_then(|e| e.data.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or(j)
                            .to_string()
                    })
                    .collect();
                out.sort();
                out
            })
            .unwrap_or_default();
        let name = d.get("name").and_then(Value::as_str).unwrap_or(&key);
        rows.push(json!({
            "key": key,
            "name": name,
            "type": if yearly { "yearly" } else { "weekly" },
            "time": when,
            "category": category,
            "features": features,
            "in_calendar": per.is_some(),
            "time_left_sec": per.map(|(_, e)| (e - now) as i64),
            "next_day": nxt,
            "state": st,
            "enabled": enabled,
            "duration_days": if yearly { cal.duration(&key) } else { None },
            "stock_days": stock_days,
            // map content with its own dates (Santa, the Ice Meteoroids): a longer run does not stretch it
            "own_dates": e.sections.iter().any(|s| s.own_dates()),
            "pass_left_sec": Value::Null,
            "description": descs.get(&key).and_then(Value::as_str).unwrap_or(""),
            "conflicting": conflicts,
        }));
    }
    // of those open at the same time, the one opened by hand stays, then the one kept open by the Battle Pass, else
    // the one that started first (`event_calendar.resolve`).
    let index: std::collections::BTreeMap<String, usize> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r["key"].as_str().unwrap_or("").to_string(), i))
        .collect();
    let rank = |k: &String| -> (i64, f64, String) {
        let r = &rows[index[k]];
        let st = r["state"].as_str();
        let first = if st == Some("on") { 0 } else { 2 };
        let start = cal.period(k, now).map_or(0.0, |(s, _)| s);
        (first, start, k.clone())
    };
    let on: std::collections::BTreeSet<String> = rows
        .iter()
        .filter(|r| r["enabled"] == Value::Bool(true))
        .filter_map(|r| r["key"].as_str().map(str::to_string))
        .collect();
    let mut keep = on.clone();
    let mut order: Vec<String> = on.iter().cloned().collect();
    order.sort_by(|a, b| {
        let (fa, sa, _) = rank(a);
        let (fb, sb, _) = rank(b);
        fa.cmp(&fb)
            .then(sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal))
            .then(a.cmp(b))
    });
    for k in &order {
        if !keep.contains(k) {
            continue;
        }
        if let Some(c) = cal.conflicts(k) {
            for j in c {
                keep.remove(j);
            }
        }
    }
    for k in on.difference(&keep) {
        if let Some(&i) = index.get(k) {
            let names: Vec<String> = keep
                .iter()
                .filter(|j| cal.conflicts(k).is_some_and(|c| c.contains(*j)))
                .filter_map(|j| rows[index[j]]["name"].as_str().map(str::to_string))
                .collect();
            let mut sorted = names;
            sorted.sort();
            if let Some(first) = sorted.first()
                && let Some(m) = rows[i].as_object_mut()
            {
                m.insert("enabled".into(), json!(false));
                m.insert("suppressed_by".into(), json!(first));
            }
        }
    }
    rows.sort_by(|x, y| {
        let kx = (
            x["type"].as_str() != Some("yearly"),
            x["enabled"] != Value::Bool(true),
            x["name"].as_str().unwrap_or("").to_lowercase(),
        );
        let ky = (
            y["type"].as_str() != Some("yearly"),
            y["enabled"] != Value::Bool(true),
            y["name"].as_str().unwrap_or("").to_lowercase(),
        );
        kx.cmp(&ky)
    });
    // the sessions' names and the current or next period of each event
    for row in rows.iter_mut() {
        let key = row["key"].as_str().unwrap_or("").to_string();
        let mut x = c.get(&key).cloned().unwrap_or_else(|| json!({}));
        if let Some(list) = x.get_mut("sessions").and_then(Value::as_array_mut) {
            for s in list {
                let uid = s
                    .get("uid")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let kind = s
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if let Some(m) = s.as_object_mut() {
                    m.insert("name".into(), json!(session_name(&uid, &kind)));
                }
            }
        }
        let nxt = schedule
            .next(
                &cal,
                &key,
                now,
                if row["type"] == "yearly" { 400 } else { 70 },
            )
            .map(|v| json!(v))
            .unwrap_or(Value::Null);
        if let Some(m) = row.as_object_mut() {
            m.insert(
                "ranges".into(),
                x.get("ranges").cloned().unwrap_or_else(|| json!([])),
            );
            m.insert(
                "active_ranges".into(),
                x.get("enabled").cloned().unwrap_or_else(|| json!([])),
            );
            m.insert(
                "sessions".into(),
                x.get("sessions").cloned().unwrap_or_else(|| json!([])),
            );
            m.insert("next".into(), nxt);
        }
    }
    Ok(json!({"now": now, "start": a, "bit": b, "always_open": hep, "events": rows}))
}
