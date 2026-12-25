//! The old Invasion, a company race (`invasion.py`; data `extra_events.json` "invasion"): endless gates by company and level range, played by
//! the event gate engine; one point per alien for the company, virtual points for all three, and a damage booster by rank at the end.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use lo_core::pyrandom::Random;
use lo_core::settings::truthy;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};

pub const EVENT: &str = "invasion";

/// What one session waits for.
#[derive(Default)]
pub struct Clock {
    next_score: f64,
    next_info: f64,
}

pub struct Invasion {
    d: Value,
}

fn i(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

impl Invasion {
    pub fn load(data: &GameData) -> Result<Invasion, String> {
        let d = data
            .raw("extra_events.json")
            .map_err(|e| format!("extra_events.json: {e}"))?["invasion"]
            .clone();
        Ok(Invasion { d })
    }

    pub fn is_gate(&self, key: &str) -> bool {
        !self.d["gates"][key].is_null()
    }

    fn on_map(&self, map_id: i64) -> bool {
        let gates = self.d["gates"].as_object().into_iter().flatten();
        gates
            .flat_map(|(_, g)| g["maps"].as_array().into_iter().flatten())
            .any(|m| *m == map_id)
    }

    fn state<'a>(&self, p: &'a mut Profile) -> &'a mut Value {
        let st = &mut p.d["invasion"];
        if !st.is_object() {
            *st = json!({});
        }
        if st["points"].is_null() {
            st["points"] = json!({"1": 0, "2": 0, "3": 0});
        }
        if st["wave"].is_null() {
            st["wave"] = json!(0);
        }
        st
    }

    fn faction(p: &Profile) -> String {
        p.d["pilot"]["factionId"].as_i64().unwrap_or(2).to_string()
    }

    fn info_cmd(&self, p: &mut Profile) -> Msg {
        let st = self.state(p);
        let s = &st["points"];
        (
            "InvasionEventInitCommand".into(),
            json!({"score_MMO": i(&s["1"]), "score_EIC": i(&s["2"]), "score_VRU": i(&s["3"]), "waveCount": i(&st["wave"])}),
        )
    }

    /// The scores at login and when the window opens.
    pub fn window(&self, p: &mut Profile, cal: &EventCalendar, now: f64) -> Vec<Msg> {
        let on = cal.is_active(EVENT, now);
        on.then(|| self.info_cmd(p)).into_iter().collect()
    }

    /// `attach`: on one of its maps.
    pub fn arrive(&self, p: &mut Profile, cal: &EventCalendar, map_id: i64, now: f64) -> Vec<Msg> {
        if self.on_map(map_id) {
            self.window(p, cal, now)
        } else {
            Vec::new()
        }
    }

    /// `on_kill`: a gate's alien, one point for the company.
    pub fn kill(&self, p: &mut Profile, cal: &EventCalendar, map_id: i64, now: f64) {
        if self.on_map(map_id) && cal.is_active(EVENT, now) {
            let own = Self::faction(p);
            let n = &mut self.state(p)["points"][own];
            *n = json!(i(n) + 1);
            p.mark_dirty();
        }
    }

    /// `on_wave`: the counter; the caller adds the message of the next attack wave.
    pub fn wave(&self, p: &mut Profile, total: i64) -> Msg {
        self.state(p)["wave"] = json!(total);
        p.mark_dirty();
        self.info_cmd(p)
    }

    /// Once a second -> the messages, and the reward of an event that is over (loot, hours).
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &self,
        p: &mut Profile,
        cal: &EventCalendar,
        rng: &mut Random,
        clock: &mut Clock,
        map_id: i64,
        now: f64,
        log: &dyn Fn(&str),
    ) -> (Vec<Msg>, Option<(String, i64)>) {
        if !cal.is_active(EVENT, now) {
            return (Vec::new(), self.event_end(p, log));
        }
        if self.state(p)["period"].is_null() {
            let start = cal.period(EVENT, now).map_or(now, |(start, _)| start);
            self.state(p)["period"] = json!(start);
            p.mark_dirty();
        }
        // virtual points: the other companies and the team of the pilot's own
        if now >= clock.next_score {
            clock.next_score = now + 60.0;
            let row = &self.d["minute_points"];
            let lo = row[0].as_i64().unwrap_or(20);
            let hi = row[1].as_i64().unwrap_or(60);
            for f in ["1", "2", "3"] {
                let n = &mut self.state(p)["points"][f];
                *n = json!(i(n) + rng.randint(lo, hi));
            }
            p.mark_dirty();
        }
        if self.on_map(map_id) && now >= clock.next_info {
            clock.next_info = now + 30.0;
            return (vec![self.info_cmd(p)], None);
        }
        (Vec::new(), None)
    }

    /// `event_end`: a damage booster by the company's rank, once.
    fn event_end(&self, p: &mut Profile, log: &dyn Fn(&str)) -> Option<(String, i64)> {
        let st = p.d.get("invasion").filter(|s| truthy(s))?;
        if st.get("period").is_none_or(Value::is_null) {
            return None;
        }
        let points = st["points"].clone();
        let mut order: Vec<(&String, i64)> =
            points.as_object()?.iter().map(|(f, n)| (f, i(n))).collect();
        order.sort_by_key(|(_, n)| -n);
        let own = Self::faction(p);
        let rank = order.iter().position(|(f, _)| **f == own)?;
        let got = self.d["reward"].get(rank).map(|row| {
            let (loot, hours) = (row[0].as_str().unwrap_or("").to_string(), i(&row[1]));
            let all: Vec<String> = points
                .as_object()
                .into_iter()
                .flatten()
                .map(|(f, n)| format!("'{f}': {n}"))
                .collect();
            log(&format!(
                "   Invasion over: company rank {} ({{{}}}), reward {loot} {hours} hours",
                rank + 1,
                all.join(", ")
            ));
            (loot, hours)
        });
        p.d["invasion"] = json!({});
        p.mark_dirty();
        got
    }
}
