//! Galactic Strife (`galactic_strife.py`): the reputation of the pilots who fight on 4-1 to 4-4, its milestones and the Reputation Fever.
//!
//! Not ported yet: the player's side (windows, labels, crates, protections).

use crate::event_calendar::EventCalendar;
use crate::map_links::MapLinks;
use crate::ranks::today;
use lo_core::pytime;
use lo_data::GameData;
use serde_json::{Value, json};

/// A pilot of a fight and its `galactic_strife` record.
pub struct Fighter<'a> {
    pub name: &'a str,
    pub level: i64,
    /// 0: none.
    pub clan: i64,
    pub state: &'a mut Value,
}

pub struct Strife {
    d: Value,
}

impl Strife {
    pub fn load(data: &GameData) -> Result<Strife, String> {
        let mut all = data
            .raw("extra_events.json")
            .map_err(|e| format!("extra_events.json: {e}"))?;
        Ok(Strife {
            d: all["galactic_strife"].take(),
        })
    }

    fn whole(&self, key: &str, usual: i64) -> i64 {
        self.d[key].as_i64().unwrap_or(usual)
    }

    fn event(&self) -> &str {
        self.d["event"].as_str().unwrap_or("galactic_strife")
    }

    pub fn active(&self, cal: &EventCalendar, now: f64) -> bool {
        self.d.is_object() && cal.is_active(self.event(), now)
    }

    /// The names of its maps.
    pub fn maps(&self) -> impl Iterator<Item = &str> {
        let all = self.d["maps"].as_array().into_iter().flatten();
        all.filter_map(Value::as_str)
    }

    pub fn on_map(&self, links: &MapLinks, map: i64) -> bool {
        let name = links.name(map);
        self.maps().any(|m| m == name)
    }

    /// Milestone, rewards: the fixed ones, then one every step, up to the reputation at least.
    pub fn milestones(&self, up_to: i64) -> Vec<(i64, &Value)> {
        let all = self.d["milestones"].as_object().into_iter().flatten();
        let mut out: Vec<(i64, &Value)> = all
            .filter_map(|(k, v)| Some((k.parse().ok()?, v)))
            .collect();
        out.sort_by_key(|m| m.0);
        let step = self.whole("milestone_step", 250).max(1);
        let rows = self.whole("milestone_rows", 8) as usize;
        let mut last = out.last().map_or(500, |m| m.0);
        while out.len() < rows || last < up_to {
            last += step;
            out.push((last, &self.d["milestones"]["every"]));
        }
        out
    }

    /// The record brought up to date: a new event starts again from 500, the victims are counted by day.
    pub fn state<'a>(&self, st: &'a mut Value, cal: &EventCalendar, now: f64) -> &'a mut Value {
        let period = cal
            .period(self.event(), now)
            .map_or(0, |p| p.0.trunc() as i64);
        if st["period"] != period {
            let start = self.whole("start", 500);
            *st = json!({"period": period, "rep": start, "paid": start, "day": "", "unique": [], "victims": {}, "losses": []});
        }
        let day = today(now);
        if st["day"] != day.as_str() {
            st["day"] = json!(day);
            st["unique"] = json!([]);
            st["victims"] = json!({});
        }
        st
    }

    /// Is the Reputation Fever on?
    pub fn fever(&self, now: f64) -> bool {
        let Some(t) = pytime::from_timestamp(now) else {
            return false;
        };
        let weekend = pytime::weekday(t.date()) >= 5;
        let hours = &self.d["fever"][if weekend { "weekend" } else { "weekday" }];
        let hour = f64::from(chrono::Timelike::hour(&t));
        let mut all = hours.as_array().into_iter().flatten();
        all.any(|h| {
            h[0].as_f64().is_some_and(|a| a <= hour) && h[1].as_f64().is_some_and(|b| hour < b)
        })
    }

    /// What a kill is worth between two reputations: like Elo, nothing when the winner is far ahead.
    pub fn base_amount(&self, winner: i64, loser: i64) -> i64 {
        if winner - loser > self.whole("max_gap", 400) {
            return 0;
        }
        let expected = 1.0 / (1.0 + 10f64.powf((loser - winner) as f64 / 400.0));
        (2.0 * self.whole("k", 20) as f64 * (1.0 - expected)).round_ties_even() as i64
    }

    /// One pilot destroyed another, alone.
    pub fn duel(&self, winner: &mut Fighter, loser: &mut Fighter, cal: &EventCalendar, now: f64) {
        let lost_from = self.state(loser.state, cal, now)["rep"]
            .as_i64()
            .unwrap_or(0);
        if winner.clan != 0 && winner.clan == loser.clan {
            return;
        }
        let st = self.state(winner.state, cal, now);
        let has = st["rep"].as_i64().unwrap_or(0);
        let base = self.base_amount(has, lost_from);
        if base == 0 {
            return;
        }
        let least = self.whole("rated_level", 6);
        if winner.level >= least {
            let before = st["victims"][loser.name].as_i64().unwrap_or(0);
            let mut gain = base as f64 / (1 + before) as f64;
            if let Some(met) = st["unique"].as_array_mut()
                && !met.iter().any(|n| n == loser.name)
                && (met.len() as i64) < self.whole("unique_count", 10)
            {
                met.push(json!(loser.name));
                gain *= self.d["unique_bonus"].as_f64().unwrap_or(1.5);
            }
            if self.fever(now) {
                gain *= 2.0;
            }
            st["victims"][loser.name] = json!(before + 1);
            st["rep"] = json!(has + gain.round_ties_even() as i64);
        }
        if loser.level >= least {
            loser.state["rep"] = json!((lost_from - base).max(0));
            let window = self.d["loss_window_sec"].as_f64().unwrap_or(3600.0);
            if let Some(all) = loser.state["losses"].as_array_mut() {
                all.retain(|t| t.as_f64().is_some_and(|t| now - t < window));
                all.push(json!(now));
            }
        }
    }

    /// The rewards of the milestones reached for the first time.
    pub fn reached(&self, st: &mut Value, cal: &EventCalendar, now: f64) -> Vec<&Value> {
        let st = self.state(st, cal, now);
        let (rep, paid) = (&st["rep"], &st["paid"]);
        let (rep, paid) = (rep.as_i64().unwrap_or(0), paid.as_i64().unwrap_or(0));
        let mut new = self.milestones(rep);
        new.retain(|(m, _)| paid < *m && *m <= rep);
        if let Some((last, _)) = new.last() {
            st["paid"] = json!(last);
        }
        new.into_iter().map(|m| m.1).collect()
    }
}
