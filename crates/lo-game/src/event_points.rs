//! Event points (`event_points.py`): the scoring events' points and progress thresholds, the kills' points, the
//! participation and the rewards when an event ends.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::map_links::MapLinks;
use crate::rankings::Rankings;
use crate::shop::Shop;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};

/// `LOOT`: the progress points' content line.
pub const LOOT: &str = "olay_puani:";
/// `RK.DEFAULT_REWARD`: the congratulation window's own reward type.
const DEFAULT_REWARD: i64 = 3;

#[derive(Clone)]
pub struct EventPoints {
    /// `events.json` (the events' names and `scoring`).
    d: Value,
    /// The next tick (5 s, `EventPoints.next`).
    next: f64,
}

fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

fn int(v: Option<&Value>) -> i64 {
    num(v) as i64
}

/// `format(n, ",")`: the thousands separators of the threshold's message.
fn grouped(n: i64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out.chars().rev().collect()
}

impl EventPoints {
    pub fn load(data: &GameData) -> Result<EventPoints, String> {
        let d = data
            .raw("events.json")
            .map_err(|e| format!("events.json: {e}"))?;
        Ok(EventPoints {
            d: d["events"].clone(),
            next: 0.0,
        })
    }

    /// `cfg`: an event's `scoring`.
    fn cfg(&self, ev: &str) -> Option<&Value> {
        self.d.get(ev)?.get("scoring").filter(|v| v.is_object())
    }

    fn name(&self, ev: &str) -> String {
        self.d[ev]["name"].as_str().unwrap_or(ev).to_string()
    }

    /// `events`: the events with scoring, sorted.
    pub fn events(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .d
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| v.get("scoring").is_some_and(|s| s.is_object()))
            .map(|(k, _)| k.clone())
            .collect();
        out.sort();
        out
    }

    /// `state`: the period's record (a new period moves the last one to `_unpaid`).
    fn state(p: &mut Profile, ev: &str, cal: &EventCalendar, now: f64) {
        let per = cal
            .is_active(ev, now)
            .then(|| cal.period(ev, now).map(|(a, _)| a))
            .flatten();
        if p.d.get("event_points").and_then(Value::as_object).is_none() {
            p.d["event_points"] = json!({});
        }
        let old = p.d["event_points"].get(ev).cloned();
        let needs = match &old {
            None => true,
            Some(st) => {
                per.is_some_and(|per| st.get("period").and_then(Value::as_f64) != Some(per))
            }
        };
        if !needs {
            return;
        }
        let unpaid = old.filter(|st| {
            num(st.get("points")) != 0.0
                || lo_core::settings::truthy(st.get("joined").unwrap_or(&Value::Null))
        });
        if let Some(old) = unpaid
            && let Some(root) = p.d["event_points"].as_object_mut()
        {
            root.entry("_unpaid")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .expect("unpaid")
                .push(json!([ev, old]));
        }
        p.d["event_points"][ev] = json!({"period": per, "points": 0, "progress": 0,
                                          "threshold": 0, "joined": false});
        p.mark_dirty();
    }

    fn st<'a>(p: &'a Profile, ev: &str) -> Option<&'a Map<String, Value>> {
        p.d.get("event_points")?.get(ev)?.as_object()
    }

    /// `add`: progress points, the thresholds' rewards and the EPP line.
    pub fn add(
        &self,
        p: &mut Profile,
        ev: &str,
        n: i64,
        cal: &EventCalendar,
        now: f64,
        give: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
    ) -> Vec<Msg> {
        let Some(c) = self.cfg(ev) else {
            return Vec::new();
        };
        if n <= 0 || !cal.is_active(ev, now) {
            return Vec::new();
        }
        let c = c.clone();
        Self::state(p, ev, cal, now);
        if let Some(st) = p.d["event_points"][ev].as_object_mut() {
            let progress = int(st.get("progress")) + n;
            st.insert("progress".into(), json!(progress));
        }
        p.mark_dirty();
        let name = self.name(ev);
        let mut msgs = vec![(
            "LegacyModule".to_string(),
            json!({"message": format!("0|LM|ST|EPP|{n}")}),
        )];
        let steps = c["thresholds"].as_array().cloned().unwrap_or_default();
        loop {
            let (threshold, progress) = p.d["event_points"][ev].as_object().map_or((0, 0), |st| {
                (int(st.get("threshold")), int(st.get("progress")))
            });
            let Some(step) = steps.get(threshold as usize) else {
                break;
            };
            let lim = int(step.get(0));
            if progress < lim {
                break;
            }
            if let Some(st) = p.d["event_points"][ev].as_object_mut() {
                st.insert("threshold".into(), json!(threshold + 1));
            }
            p.mark_dirty();
            for item in step.get(1).and_then(Value::as_array).into_iter().flatten() {
                if let Some(row) = item.as_array() {
                    let loot = row.first().and_then(Value::as_str).unwrap_or("");
                    let k = int(row.get(1));
                    msgs.extend(give(p, loot, k));
                }
            }
            msgs.push(Shop::screen_big(&format!(
                "{name} - {} points reached!",
                grouped(lim)
            )));
            if threshold + 1 == steps.len() as i64
                && c.get("reset").is_some_and(lo_core::settings::truthy)
            {
                let last = int(steps.last().and_then(|s| s.get(0)));
                if let Some(st) = p.d["event_points"][ev].as_object_mut() {
                    let progress = int(st.get("progress")) - last;
                    st.insert("progress".into(), json!(progress));
                    st.insert("threshold".into(), json!(0));
                }
                p.mark_dirty();
            }
        }
        msgs
    }

    /// `score`: the ranking points.
    pub fn score(&self, p: &mut Profile, ev: &str, n: i64, cal: &EventCalendar, now: f64) {
        if n > 0 && self.cfg(ev).is_some() && cal.is_active(ev, now) {
            Self::state(p, ev, cal, now);
            if let Some(st) = p.d["event_points"][ev].as_object_mut() {
                let points = int(st.get("points")) + n;
                st.insert("points".into(), json!(points));
            }
            p.mark_dirty();
        }
    }

    /// `on_kill`: the points of a killed alien (all active scoring events).
    #[allow(clippy::too_many_arguments)]
    pub fn on_kill(
        &self,
        p: &mut Profile,
        links: &MapLinks,
        map_id: i64,
        npc_id: &str,
        cal: &EventCalendar,
        now: f64,
        give: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
    ) -> Vec<Msg> {
        let mut msgs = Vec::new();
        let faction = p.d["pilot"].get("factionId").and_then(Value::as_i64);
        for ev in self.events() {
            if !cal.is_active(&ev, now) {
                continue;
            }
            let Some(c) = self.cfg(&ev).cloned() else {
                continue;
            };
            let mut pts = c["npc"].get(npc_id).cloned();
            if let Some(arr) = pts.as_ref().and_then(Value::as_array) {
                let own = links.company(map_id) == faction;
                pts = arr.get(if own { 0 } else { 1 }).cloned();
            }
            if let Some(pts) = pts.filter(|v| int(Some(v)) != 0) {
                self.score(p, &ev, int(Some(&pts)), cal, now);
            }
            let progress = int(c["progress"].get(npc_id));
            msgs.extend(self.add(p, &ev, progress, cal, now, give));
        }
        msgs
    }

    /// `gate`: the event's points when a gate is completed.
    pub fn gate(
        &self,
        p: &mut Profile,
        key: &str,
        cal: &EventCalendar,
        now: f64,
        give: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
    ) -> Vec<Msg> {
        let mut msgs = Vec::new();
        for ev in self.events() {
            let points = self
                .cfg(&ev)
                .and_then(|c| c["gate"].get(key))
                .map(|v| int(Some(v)))
                .unwrap_or(0);
            msgs.extend(self.add(p, &ev, points, cal, now, give));
        }
        msgs
    }

    /// `finish`: the participation and ranking reward of an ended event.
    #[allow(clippy::too_many_arguments)]
    fn finish(
        &self,
        ev: &str,
        old: Option<&Value>,
        p: &mut Profile,
        ranks: &Rankings,
        now: f64,
        give: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        money: &mut dyn FnMut(&Profile) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let Some(c) = self.cfg(ev).cloned() else {
            return Vec::new();
        };
        let st = old
            .cloned()
            .or_else(|| p.d["event_points"].get(ev).cloned())
            .unwrap_or(json!({}));
        let mut msgs = Vec::new();
        let joined = lo_core::settings::truthy(st.get("joined").unwrap_or(&Value::Null));
        if joined && let Some(k) = c.get("participation") {
            for item in k["items"].as_array().into_iter().flatten() {
                if let Some(row) = item.as_array() {
                    msgs.extend(give(
                        p,
                        row.first().and_then(Value::as_str).unwrap_or(""),
                        int(row.get(1)),
                    ));
                }
            }
        }
        let points = int(st.get("points"));
        let ok = points > 0
            || (c.get("rank_metric").and_then(Value::as_str) == Some("participation") && joined);
        let r = if ok {
            c["ranking"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| num(r.get("from_")) <= 1.0 && 1.0 <= num(r.get("e")))
                .cloned()
        } else {
            None
        };
        if let Some(r) = &r {
            for item in r["items"].as_array().into_iter().flatten() {
                if let Some(row) = item.as_array() {
                    msgs.extend(give(
                        p,
                        row.first().and_then(Value::as_str).unwrap_or(""),
                        int(row.get(1)),
                    ));
                }
            }
            msgs.push(ranks.confirmation(1, DEFAULT_REWARD, r, now));
        }
        log(&format!(
            "   {} ended: points {}, progress {}{}",
            self.name(ev),
            points,
            int(st.get("progress")),
            if r.is_some() {
                ", 1st place reward"
            } else {
                ""
            }
        ));
        if old.is_none()
            && let Some(root) = p.d["event_points"].as_object_mut()
        {
            root.shift_remove(ev);
        }
        p.mark_dirty();
        if !msgs.is_empty() {
            msgs.extend(money(p));
        }
        msgs
    }

    /// `tick`: every 5 s, the period changes and the ended events' rewards.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        p: &mut Profile,
        cal: &EventCalendar,
        ranks: &Rankings,
        now: f64,
        give: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        money: &mut dyn FnMut(&Profile) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        if now < self.next {
            return Vec::new();
        }
        self.next = now + 5.0;
        let events = self.events();
        for ev in &events {
            if cal.is_active(ev, now) {
                Self::state(p, ev, cal, now);
            }
        }
        let mut msgs = Vec::new();
        let unpaid =
            p.d.get("event_points")
                .and_then(|r| r.get("_unpaid"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
        if let Some(root) = p.d["event_points"].as_object_mut() {
            root.shift_remove("_unpaid");
        }
        for pair in unpaid {
            if let Some([ev, old]) = pair.as_array().map(|a| [a[0].clone(), a[1].clone()]) {
                if self.cfg(ev.as_str().unwrap_or("")).is_some() {
                    msgs.extend(self.finish(
                        ev.as_str().unwrap_or(""),
                        Some(&old),
                        p,
                        ranks,
                        now,
                        give,
                        money,
                        log,
                    ));
                }
            }
        }
        for ev in &events {
            if cal.is_active(ev, now) {
                Self::state(p, ev, cal, now);
                let joined = Self::st(p, ev).is_some_and(|st| {
                    lo_core::settings::truthy(st.get("joined").unwrap_or(&Value::Null))
                });
                if !joined {
                    if let Some(st) = p.d["event_points"][ev.as_str()].as_object_mut() {
                        st.insert("joined".into(), json!(true));
                    }
                    p.mark_dirty();
                }
            } else if p.d["event_points"].get(ev).is_some() {
                msgs.extend(self.finish(ev, None, p, ranks, now, give, money, log));
            }
        }
        msgs
    }
}
