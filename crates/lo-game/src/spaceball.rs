//! Spaceball (`spaceball.py`): the ball on 4-4, its goals per company, the day's scores and the next day's company
//! bonus. The ball itself is an alien on the map (`managed`); the session steers it from the damage of the last
//! seconds and drops the prize boxes at the goal.
//!
//! The bots play too: `lo-bots`, `ship/tactics/beacon.rs`.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::map_links::MapLinks;
use lo_core::pyrandom::Random;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, VecDeque};

pub const EVENT: &str = "spaceball";
pub const COMPANIES: [i64; 3] = [1, 2, 3];
pub const NAMES: [(i64, &str); 3] = [(1, "MMO"), (2, "EIC"), (3, "VRU")];
/// The companies' X-5: their portals on 4-4 are the goals.
pub const X5: [(i64, i64); 3] = [(1, 17), (2, 21), (3, 25)];

fn i(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn name(company: i64) -> &'static str {
    NAMES
        .iter()
        .find(|(c, _)| *c == company)
        .map(|(_, n)| *n)
        .unwrap_or("")
}

/// The event's data (`extra_events.json`'s `spaceball`).
pub struct SpaceballData {
    d: Value,
}

impl SpaceballData {
    pub fn load(data: &GameData) -> Result<SpaceballData, String> {
        let d = data
            .raw("extra_events.json")
            .map_err(|e| format!("extra_events.json: {e}"))?
            .get("spaceball")
            .cloned()
            .unwrap_or(Value::Null);
        Ok(SpaceballData { d })
    }

    pub fn active(&self, cal: &EventCalendar, now: f64) -> bool {
        !self.d.is_null() && cal.is_active(EVENT, now)
    }

    /// `pvp_factor`: during Space Cup, destroying a pilot on the match's map pays double.
    pub fn pvp_factor(&self, map_id: i64, cal: &EventCalendar, now: f64) -> f64 {
        let cup = &self.d["mayhem"];
        let on = |ev: &str| cal.is_active(ev, now);
        if map_id != self.map() || !cup["event"].as_str().is_some_and(on) {
            return 1.0;
        }
        cup["pvp_factor"].as_f64().unwrap_or(1.0)
    }

    pub fn map(&self) -> i64 {
        i(&self.d["map"])
    }

    pub fn npc(&self) -> &str {
        self.d["npc"].as_str().unwrap_or("spaceball")
    }

    /// `space_cup`: the match is Space Football.
    pub fn space_cup(&self, cal: &EventCalendar, now: f64) -> bool {
        let event = self.d["mayhem"]["event"].as_str();
        event.is_some_and(|e| cal.is_active(e, now))
    }

    /// The scorers' Mayhem boxes during Space Cup: their kind, how long they last, and for each its place around the goal and its one item.
    #[allow(clippy::type_complexity)]
    pub fn mayhem(&self, rng: &mut Random) -> (String, f64, Vec<((f64, f64), (String, i64))>) {
        let m = &self.d["mayhem"];
        let (count, radius) = (i(&m["count"]), m["radius"].as_f64().unwrap_or(0.0));
        let rows = m["contents"].as_array().cloned().unwrap_or_default();
        let items: Vec<(String, i64)> = rows
            .iter()
            .map(|r| (r[0].as_str().unwrap_or("").to_string(), i(&r[1])))
            .collect();
        let weights: Vec<f64> = rows.iter().map(|r| r[2].as_f64().unwrap_or(0.0)).collect();
        let boxes = rng
            .choices(&items, &weights, count.max(0) as usize)
            .into_iter()
            .enumerate();
        let boxes = boxes.map(|(n, item)| {
            let a = std::f64::consts::TAU * (n as f64 + 0.5) / count as f64;
            ((a.cos() * radius, a.sin() * radius), item)
        });
        let kind = m["box"].as_str().unwrap_or("").to_string();
        (kind, m["life_sec"].as_f64().unwrap_or(0.0), boxes.collect())
    }

    /// `model`: the football of Space Cup, else by the month.
    pub fn model(&self, cal: &EventCalendar, now: f64) -> String {
        if self.space_cup(cal, now) {
            return self.d["mayhem"]["model"].as_str().unwrap_or("").to_string();
        }
        let month = lo_core::pytime::localtime(now as i64)
            .map(|t| {
                use chrono::Datelike;
                t.at.month()
            })
            .unwrap_or(0);
        let look = match month {
            6 | 7 => 444,
            11 | 12 | 1 | 2 => 443,
            _ => 442,
        };
        look.to_string()
    }

    pub fn start(&self, map_w: i64, map_h: i64) -> (f64, f64) {
        self.d["start"]
            .as_array()
            .filter(|a| a.len() >= 2)
            .map(|a| (a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)))
            .unwrap_or((map_w as f64 / 2.0, map_h as f64 / 2.0))
    }

    pub fn speeds(&self) -> Vec<f64> {
        self.d["speeds"]
            .as_array()
            .map(|a| a.iter().map(f).collect())
            .unwrap_or_else(|| vec![80.0, 130.0, 180.0])
    }

    pub fn goal_radius(&self) -> f64 {
        f(&self.d["goal_radius"])
    }

    pub fn window_sec(&self) -> f64 {
        f(&self.d["window_sec"])
    }

    pub fn box_life_sec(&self) -> f64 {
        f(&self.d["box_life_sec"])
    }

    pub fn box_type(&self) -> &str {
        self.d["box"].as_str().unwrap_or("FROM_SPACEBALL")
    }

    pub fn prizes(&self) -> Vec<(String, i64)> {
        self.d["prizes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| Some((r.get(0)?.as_str()?.to_string(), i(r.get(1)?))))
            .collect()
    }

    /// `goals`: company -> (x, y, gate id) of its portal to its X-5 on this map.
    pub fn goals(&self, links: &MapLinks, map_id: i64) -> BTreeMap<i64, (f64, f64, i64)> {
        let mut out = BTreeMap::new();
        for (company, dest) in X5 {
            for g in links.gates(map_id, Some(company)) {
                if g.get("target").and_then(Value::as_i64) == Some(dest) {
                    out.insert(
                        company,
                        (f(&g["x"]), f(&g["y"]), g.get("id").map(i).unwrap_or(dest)),
                    );
                    break;
                }
            }
        }
        out
    }

    /// `state(p)`: the day's scores.
    fn state(p: &mut Profile) -> &mut Map<String, Value> {
        let d = p.d.as_object_mut().expect("profile");
        let st = d
            .entry("spaceball")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("spaceball");
        if !st.get("scores").is_some_and(Value::is_object) {
            st.insert("scores".into(), json!({"1": 0, "2": 0, "3": 0}));
        }
        st
    }

    fn day(now: f64) -> String {
        lo_core::pytime::localtime(now as i64)
            .map(|t| t.at.date().to_string())
            .unwrap_or_default()
    }

    /// `roll_day`: a new day; yesterday's winning company gets the day's bonus. Returns whether the day changed.
    pub fn roll_day(&self, p: &mut Profile, company: i64, now: f64) -> bool {
        let today = Self::day(now);
        let st = Self::state(p);
        if st.get("day").and_then(Value::as_str) == Some(today.as_str()) {
            return false;
        }
        let yesterday = lo_core::pytime::localtime(now as i64)
            .map(|t| (t.at.date() - chrono::Duration::days(1)).to_string())
            .unwrap_or_default();
        if st.get("day").and_then(Value::as_str) == Some(yesterday.as_str()) {
            let sc = st.get("scores").cloned().unwrap_or_else(|| json!({}));
            let mut top = 0;
            let mut leaders = Vec::new();
            for c in COMPANIES {
                let v = i(sc.get(c.to_string()).unwrap_or(&Value::Null));
                if v > top {
                    top = v;
                    leaders = vec![c];
                } else if v == top && v > 0 {
                    leaders.push(c);
                }
            }
            if top > 0 && leaders.len() == 1 && leaders[0] == company {
                st.insert("bonus_until".into(), json!(now + 24.0 * 3600.0));
            }
        }
        st.insert("day".into(), json!(today));
        st.insert("scores".into(), json!({"1": 0, "2": 0, "3": 0}));
        p.mark_dirty();
        true
    }

    /// `init_cmd`.
    pub fn init_cmd(&self, p: &mut Profile, owner: i64, speed: i64) -> Msg {
        let sc = Self::state(p)
            .get("scores")
            .cloned()
            .unwrap_or_else(|| json!({}));
        (
            "SpaceBallInitializeScoreCommand".to_string(),
            json!({
                "scoreMars": i(sc.get("1").unwrap_or(&Value::Null)),
                "scoreEarth": i(sc.get("2").unwrap_or(&Value::Null)),
                "scoreVenus": i(sc.get("3").unwrap_or(&Value::Null)),
                "ownerFactionId": owner,
                "speed": speed,
            }),
        )
    }

    /// `login_msgs`: the window's scores (0-0-0) when the event runs.
    pub fn login_msgs(&self, cal: &EventCalendar, p: &mut Profile, now: f64) -> Vec<Msg> {
        if !self.active(cal, now) {
            return Vec::new();
        }
        let company = i(p.d["pilot"].get("factionId").unwrap_or(&Value::Null));
        self.roll_day(p, company, now);
        vec![self.init_cmd(p, 0, 0)]
    }

    /// `update_score`: the goal's score message.
    pub fn score_cmd(&self, p: &mut Profile, company: i64, gate: i64) -> Msg {
        let sc = Self::state(p)
            .get("scores")
            .cloned()
            .unwrap_or_else(|| json!({}));
        (
            "SpaceBallUpdateScoreCommand".to_string(),
            json!({
                "factionId": company,
                "score": i(sc.get(company.to_string()).unwrap_or(&Value::Null)),
                "gateId": gate,
            }),
        )
    }

    /// A goal: one more for the company (`goal`).
    pub fn score(&self, p: &mut Profile, company: i64) {
        let st = Self::state(p);
        let sc = st
            .get_mut("scores")
            .and_then(Value::as_object_mut)
            .expect("scores");
        let v = i(sc.get(&company.to_string()).unwrap_or(&Value::Null));
        sc.insert(company.to_string(), json!(v + 1));
        p.mark_dirty();
    }

    /// In place of the recorded `SpaceBallInitializeScoreCommand` in a bundle: the scores when the event runs, nothing
    /// otherwise (`extra_events.login_replace`).
    pub fn replace_login(
        &self,
        msgs: Vec<Msg>,
        cal: &EventCalendar,
        p: &mut Profile,
        now: f64,
    ) -> Vec<Msg> {
        let mut out = Vec::with_capacity(msgs.len());
        for (n, f) in msgs {
            if n == "SpaceBallInitializeScoreCommand" {
                out.extend(self.login_msgs(cal, p, now));
            } else {
                out.push((n, f));
            }
        }
        out
    }

    /// `msg_spaceball_company_scored` (`stm`).
    pub fn scored_msg(&self, items: &crate::items::ItemData, company: i64) -> Msg {
        items.stm(
            "msg_spaceball_company_scored",
            &[("%COMPANY%", name(company).to_string())],
        )
    }
}

/// One session's Spaceball state.
#[derive(Debug, Default)]
pub struct Spaceball {
    /// `(time, company, damage)` of the last hits.
    pub hits: VecDeque<(f64, i64, i64)>,
    /// The company the ball heads for (0: none) and its speed (1-3).
    pub owner: i64,
    pub speed: i64,
    /// The ball's map entity id.
    pub ball: Option<u64>,
    /// The ball's prize boxes: hash -> (loot, amount).
    pub boxes: BTreeMap<String, Vec<(String, i64)>>,
    /// The next goal's box hash suffix.
    pub seq: u64,
}

impl Spaceball {
    pub fn new() -> Spaceball {
        Spaceball::default()
    }

    pub fn hit(&mut self, company: i64, damage: i64, now: f64) {
        if damage > 0 {
            self.hits.push_back((now, company, damage));
        }
    }

    /// `lead`: the company the ball heads for and its speed (1-3) from the last `window_sec` of damage.
    pub fn lead(&mut self, now: f64, window_sec: f64) -> (i64, i64) {
        while self
            .hits
            .front()
            .is_some_and(|(t, _, _)| now - t > window_sec)
        {
            self.hits.pop_front();
        }
        let mut dmg = [0i64; 4];
        for (_, company, d) in &self.hits {
            if (1..=3).contains(company) {
                dmg[*company as usize] += d;
            }
        }
        let mut top = (0, 0);
        let mut second = (0, 0);
        for c in COMPANIES {
            let v = dmg[c as usize];
            if v > top.1 {
                second = top;
                top = (c, v);
            } else if v > second.1 {
                second = (c, v);
            }
        }
        if top.1 <= 0 || top.1 == second.1 {
            return (0, 0);
        }
        let share = (top.1 - second.1) as f64 / top.1 as f64;
        (top.0, 1 + ((share * 3.0) as i64).min(2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lead_is_the_dominant_company_of_the_window() {
        let mut sb = Spaceball::new();
        sb.hit(1, 100, 10.0);
        sb.hit(2, 40, 11.0);
        assert_eq!(sb.lead(12.0, 10.0), (1, 2));
        sb.hit(1, 1000, 12.0);
        assert_eq!(sb.lead(13.0, 10.0), (1, 3));
        // Outside the window: no owner.
        assert_eq!(sb.lead(25.0, 10.0), (0, 0));
    }

    #[test]
    fn a_mayhem_box_holds_one_item() {
        let d = json!({"mayhem": {"count": 10, "radius": 250, "box": "MAYHEM_BOX", "life_sec": 120,
                                  "contents": [["currency_uridium", 1500, 15], ["never", 1, 0]]}});
        let (kind, life, boxes) = SpaceballData { d }.mayhem(&mut Random::new(3));
        assert_eq!(
            (kind.as_str(), life, boxes.len()),
            ("MAYHEM_BOX", 120.0, 10)
        );
        for ((x, y), item) in boxes {
            assert!((x.hypot(y) - 250.0).abs() < 1e-6);
            assert_eq!(item, ("currency_uridium".to_string(), 1500));
        }
    }

    #[test]
    fn a_goal_counts_and_a_new_day_starts_over() {
        let data = SpaceballData { d: json!({}) };
        let mut p = Profile::from_value("x.json", json!({"pilot": {"factionId": 1}}));
        data.score(&mut p, 1);
        data.score(&mut p, 1);
        data.score(&mut p, 2);
        assert_eq!(p.d["spaceball"]["scores"]["1"], 2);
        assert_eq!(p.d["spaceball"]["scores"]["2"], 1);
        // The next day starts from zero.
        data.roll_day(&mut p, 1, 1_800_000_000.0);
        data.roll_day(&mut p, 1, 1_800_000_000.0 + 86400.0);
        assert_eq!(p.d["spaceball"]["scores"]["1"], 0);
    }

    #[test]
    fn a_tie_has_no_owner() {
        let mut sb = Spaceball::new();
        sb.hit(1, 50, 1.0);
        sb.hit(2, 50, 2.0);
        assert_eq!(sb.lead(3.0, 10.0), (0, 0));
    }
}
