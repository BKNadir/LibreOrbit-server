//! Map events (`event_maps.py`): the active events' map sections, what they put on a map, their indicator, their drops and the
//! roaming motherships' routes. The map itself runs them (`lo_world::events`).

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::map_links::MapLinks;
use lo_core::pytime;
use lo_core::settings::{Settings, truthy};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The client's mine model of Curcubitor's Trick, and how long after its death it appears.
pub const TRICK_MINE: &str = "curcubitor_mayini";
pub const TRICK_DELAY: f64 = 1.4;

/// The texts of an indicator's bosses: they came, they fled (`BOSS_TEXT`).
const BOSS_TEXT: [(&str, &str, &str); 4] = [
    (
        "curcubitor",
        "curcubitor_boss_spawn",
        "msg_curcubitor_ran_away",
    ),
    ("agatusbreach", "agatusbreach_boss_spawn", ""),
    ("npc_valentine", "npc_valentine_boss_spawn", ""),
    ("npc_hitacAssault", "npc_hitacAssault_boss_spawn", ""),
];

/// An open map section of an active event.
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    pub event: String,
    /// Its place among the event's sections.
    index: usize,
    pub section: Value,
}

impl Open {
    /// Is it for the maps of this class (`X-2`, `4-4` …)?
    pub fn on(&self, class: &str) -> bool {
        list(&self.section["maps"]).any(|m| m == class)
    }
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// Every map section of an event: `map`, then `map_extra`.
fn raw(data: &serde_json::Map<String, Value>) -> Vec<&Value> {
    let map = data.get("map").filter(|m| m.is_object());
    let extra = data.get("map_extra").and_then(Value::as_array);
    map.into_iter().chain(extra.into_iter().flatten()).collect()
}

/// The currently open map sections of the active events -> `[(event, section)]` (`event_maps.py: specs`). A forced
/// event has all of its sections open.
pub fn specs(cal: &EventCalendar, now: f64) -> Vec<(String, Value)> {
    let all = open(cal, now).into_iter();
    all.map(|o| (o.event, o.section)).collect()
}

pub fn open(cal: &EventCalendar, now: f64) -> Vec<Open> {
    let mut out = Vec::new();
    for key in cal.active(now) {
        let Some(event) = cal.event(&key) else {
            continue;
        };
        for (index, section) in raw(&event.data).into_iter().enumerate() {
            let Some(parsed) = event.sections.get(index) else {
                continue;
            };
            if cal.forced(&key) || cal.window(parsed, now) {
                out.push(Open {
                    event: key.clone(),
                    index,
                    section: section.clone(),
                });
            }
        }
    }
    out
}

/// A type's version for the map class: `event_curcubitor_{x}` on X-5 is `event_curcubitor_x5`.
fn typed(v: &Value, class: &str) -> Value {
    json!(text(v).replace("{x}", &class.to_lowercase().replace('-', "")))
}

/// A section as the map runs it: its types and counts for this map class, with the panel's multipliers.
pub fn plan(s: &Value, class: &str, settings: &Settings) -> Value {
    let kind = |v: &Value| typed(v, class);
    let call = |c: &Value| {
        let mut c = c.clone();
        if c.is_object() {
            c["type"] = kind(&c["type"]);
        }
        c
    };
    let count = |setting: &str, n: &Value, d: i64| {
        settings.count(setting, n.as_i64().unwrap_or(d), Some("event"))
    };
    let spawns: Vec<Value> = list(&s["alien_spawns"])
        .map(|u| json!([kind(&u["type"]), count("npc_count", &u["count"], 0)]))
        .collect();
    let boxes: Vec<Value> = list(&s["boxes"])
        .map(|b| {
            let mut b = b.clone();
            b["count"] = json!(count("box_abundance", &b["count"], 1));
            b
        })
        .collect();
    let mut boss = s["boss"].clone();
    if boss.is_object() {
        boss["kinds"] = list(&s["boss"]["kinds"]).map(kind).collect();
        boss["call"] = call(&s["boss"]["call"]);
    }
    let mut group = s["group"].clone();
    if group.is_object() {
        group["kinds"] = list(&s["group"]["kinds"])
            .map(|k| json!([kind(&k[0]), k[1]]))
            .collect();
    }
    let calls = s["call"].as_object().into_iter().flatten();
    let calls: serde_json::Map<String, Value> = calls.map(|(b, c)| (b.clone(), call(c))).collect();
    json!({"spawns": spawns, "boxes": boxes, "quota": s["quota"][class], "boss": boss, "group": group, "call": calls,
           "spawn_on_death": s["spawn_on_death"]})
}

/// Aliens that never leave a cargo box, whatever runs (`no_cargo`): Curcubitor drops only its chest.
pub fn no_cargo(cal: &EventCalendar, base: &str) -> bool {
    let events = cal.keys().filter_map(|k| cal.event(k));
    let mut sections = events.flat_map(|e| raw(&e.data));
    sections.any(|s| list(&s["no_cargo"]).any(|b| b == base))
}

// ------------------------------------------------------------ the indicator
/// Seconds to the end of the spawn window open now and to the start of the next (`spawn_times`); a forced event has no windows.
fn spawn_times(cal: &EventCalendar, settings: &Settings, o: &Open, now: f64) -> (i64, i64) {
    if cal.forced(&o.event) {
        return (cal.time_left(&o.event, now), 0);
    }
    let (Some(a), Some(section)) = (
        pytime::from_timestamp(now),
        cal.event(&o.event).and_then(|e| e.sections.get(o.index)),
    ) else {
        return (0, 0);
    };
    let b = a + chrono::TimeDelta::days(8);
    let always = settings.switch("session_always_open");
    let iv = crate::event_calendar::intersect(
        &cal.intervals(&o.event, a, b),
        &cal.section_intervals(section, a, b, always),
    );
    let cur = iv.iter().find(|(s, e)| *s <= a && a < *e).map(|x| x.1);
    let next = iv
        .iter()
        .map(|x| x.0)
        .find(|s| *s > a && cur.is_none_or(|c| *s >= c));
    let sec = |t: Option<chrono::NaiveDateTime>| t.map_or(0, |t| (t - a).num_seconds().max(0));
    (sec(cur), sec(next))
}

/// The indicator of every open event (`info_msgs`): this map's counters, or zeros where the event is not on this map.
/// `counts`: event -> (kills since the last bosses, bosses alive).
pub fn info_msgs(
    cal: &EventCalendar,
    settings: &Settings,
    open: &[Open],
    class: &str,
    counts: &BTreeMap<String, (i64, i64)>,
    now: f64,
) -> Vec<Msg> {
    let mut sent = BTreeSet::new();
    let mut msgs = Vec::new();
    for here in [true, false] {
        for o in open {
            let info = &o.section["info"];
            let id = (
                text(&info["command"]).to_string(),
                text(&info["text"]).to_string(),
            );
            if !info.is_object() || (here && !o.on(class)) || (!here && sent.contains(&id)) {
                continue;
            }
            let (kills, bosses) = counts
                .get(&o.event)
                .copied()
                .filter(|_| here)
                .unwrap_or_default();
            let quota = o.section["quota"][class]
                .as_i64()
                .filter(|_| here)
                .unwrap_or(0);
            let pre = if id.0 == "AgatusEventInfoCommand" {
                "AgatusEvent"
            } else {
                "NpcEvent"
            };
            // 0 has a boss, 1 has none: with 0 the client says there are no aliens on this map
            let kind = i64::from(here && !truthy(&o.section["boss"]));
            let (end, next) = spawn_times(cal, settings, o, now);
            let left = if quota == 0 {
                0
            } else {
                (quota - kills).max(0)
            };
            msgs.push((
                id.0.clone(),
                json!({
                    "textKey": info["text"], "type": kind, "npcID": info["npc"],
                    "bossInfoCommand": {"_": format!("{pre}BossInfoCommand"), "bossCount": bosses, "leftToKill": left},
                    "timeInfoCommand": {"_": format!("{pre}TimeInfoCommand"), "timeToNextSpawn": next, "timeToEndSpawn": end},
                }),
            ));
            sent.insert(id);
        }
    }
    msgs
}

/// The text when an event's bosses come (`fled` false) or run away.
pub fn boss_text(open: &[Open], event: &str, fled: bool) -> Option<&'static str> {
    let mut infos = open
        .iter()
        .filter(|o| o.event == event)
        .map(|o| text(&o.section["info"]["text"]));
    let name = infos.find(|t| !t.is_empty()).unwrap_or("");
    let row = BOSS_TEXT.iter().find(|r| r.0 == name);
    match row {
        Some(r) if !fled => Some(r.1),
        Some(r) if !r.2.is_empty() => Some(r.2),
        _ if fled => Some("npc_event_boss_ran_away"),
        _ => None,
    }
}

// ------------------------------------------------------------ the roaming motherships
/// Where a mothership is on its route.
#[derive(Clone, Debug, PartialEq)]
pub struct Leg {
    /// The map's name; empty while the next mothership is on its way.
    pub at: String,
    pub before: String,
    pub after: String,
    pub until: f64,
}

/// The motherships of the events that run: `(key, its data)`; the first bears the event's name.
pub fn rovers(cal: &EventCalendar, now: f64) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for k in cal.active(now) {
        let r = cal.event(&k).and_then(|e| e.data.get("rover")).cloned();
        let all = match r {
            Some(Value::Array(a)) => a,
            Some(v) if truthy(&v) => vec![v],
            _ => continue,
        };
        for (i, g) in all.into_iter().enumerate() {
            out.push((
                if i == 0 {
                    k.clone()
                } else {
                    format!("{k}#{i}")
                },
                g,
            ));
        }
    }
    out
}

/// `route_at`, `route_leg`: `start` is when the route began, in the future after a mothership was destroyed.
pub fn leg(g: &Value, start: f64, now: f64) -> Leg {
    let route: Vec<&str> = list(&g["route"]).map(text).collect();
    if now < start || route.is_empty() {
        return Leg {
            at: String::new(),
            before: String::new(),
            after: String::new(),
            until: start,
        };
    }
    let stay = g["duration_sec"].as_f64().unwrap_or(600.0);
    let i = ((now - start) / stay).floor();
    let at = |d: i64| route[(i as i64 + d).rem_euclid(route.len() as i64) as usize].to_string();
    Leg {
        at: at(0),
        before: at(-1),
        after: at(1),
        until: start + (i + 1.0) * stay,
    }
}

/// The portal to a map (`gate_to`).
pub fn gate_to(links: &MapLinks, gates: &[Value], name: &str) -> Option<(f64, f64)> {
    let to = |g: &&Value| g["target"].as_i64().is_some_and(|t| links.name(t) == name);
    let g = gates.iter().find(to)?;
    Some((g["x"].as_f64()?, g["y"].as_f64()?))
}
