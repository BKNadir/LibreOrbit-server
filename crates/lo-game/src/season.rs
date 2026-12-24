//! Season Pass (`season.py`): the save's season, its daily/weekly missions, the status, mission, points and reward
//! windows, the claims, the refreshes and the level purchase. The save-specific season starts at the first login
//! and lasts the panel's `season_duration` days; the reward tracks and quest pool come from `tickets.json`, the
//! season's designs from `event_appearances`.

use crate::bundles::Msg;
use crate::event_appearances::Appearances;
use crate::event_calendar::EventCalendar;
use crate::items::ItemData;
use crate::quest;
use crate::ranks::gain_currency;
use crate::shop::Shop;
use chrono::Datelike;
use lo_core::pyrandom::Random;
use lo_core::pytime;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

const DAILY: i64 = 3;
const WEEKLY: i64 = 6;
const SEASON: i64 = 9;
/// (normal, Gold) daily and weekly counts (`DAILY_N`, `WEEKLY_N`).
const DAILY_N: [i64; 2] = [3, 2];
const WEEKLY_N: [i64; 2] = [5, 3];
/// (`free`, gold, extra) reward tracks.
const TRACKS: [(&str, bool, bool); 3] = [
    ("free", false, false),
    ("gold", true, false),
    ("ext", false, true),
];
const GOLD_ITEM: &str = "resource_gold-pass";
const EXT_ITEM: &str = "resource_ext-gold-pass";
const POINT_ITEM: &str = "resource_season-pass-point";
/// Kept in the season state when the running season changes (`SHARED`).
const SHARED: [&str; 4] = ["played", "saved", "results", "pending"];
/// The window's title by the season's month (`NAME_BY_MONTH`).
const NAME_BY_MONTH: [(i64, &str); 4] = [
    (5, "sp_season-name_1"),
    (8, "sp_season-name_2"),
    (11, "sp_season-name_3"),
    (2, "sp_season-name_4"),
];

pub struct Season {
    /// `tickets.json`'s `season`.
    s: Value,
    missions: std::collections::BTreeMap<i64, Value>,
    app: Appearances,
    max_roster: i64,
}

fn int(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_f64().map(|f| f as i64))
        .unwrap_or(0)
}

fn truthy(v: &Value) -> bool {
    lo_core::settings::truthy(v)
}

impl Season {
    pub fn load(data: &GameData) -> Result<Season, String> {
        let d = data
            .raw("tickets.json")
            .map_err(|e| format!("tickets.json: {e}"))?;
        let s = d["season"].clone();
        let missions = s["quests"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.parse::<i64>().ok()?, v.clone())))
            .collect();
        let nova = data.raw("new_systems.json").unwrap_or(Value::Null);
        Ok(Season {
            s,
            missions,
            app: Appearances::load(data)?,
            max_roster: nova["nova"]["max_roster"].as_i64().unwrap_or(0),
        })
    }

    fn costs(&self) -> Vec<i64> {
        self.s["point_cost"]
            .as_array()
            .into_iter()
            .flatten()
            .map(int)
            .collect()
    }

    fn ucosts(&self) -> Vec<i64> {
        self.s["uridium_cost"]
            .as_array()
            .into_iter()
            .flatten()
            .map(int)
            .collect()
    }

    pub fn max_level(&self) -> i64 {
        self.costs().len() as i64 - 1
    }

    /// `level_of`: the level reached with a number of points.
    pub fn level_of(&self, points: i64) -> i64 {
        let mut total = 0;
        let mut lv = 0;
        for (i, c) in self.costs().into_iter().enumerate() {
            total += c;
            if points >= total {
                lv = i as i64;
            } else {
                break;
            }
        }
        lv
    }

    /// `finished`: the seasons the save played to the end (started, neither running nor paused).
    fn finished(&self, st: &Value) -> std::collections::BTreeSet<String> {
        let played: std::collections::BTreeSet<String> = st["played"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        let mut out = played;
        if let Some(p) = st["period"].as_str() {
            out.remove(p);
        }
        for k in st["saved"].as_object().into_iter().flat_map(|m| m.keys()) {
            out.remove(k);
        }
        out
    }

    /// `pool(SEASON, gold)`: the season missions of a gold class, sorted.
    fn season_pool(&self, gold: bool) -> Vec<Value> {
        let mut ids: Vec<i64> = self
            .missions
            .iter()
            .filter(|(_, m)| {
                m.get("type").and_then(Value::as_i64) == Some(9)
                    && truthy(m.get("gold").unwrap_or(&Value::Null)) == gold
            })
            .map(|(id, _)| *id)
            .collect();
        ids.sort();
        ids.into_iter().map(|id| json!(id)).collect()
    }

    /// `begin`: makes `sid` the running season (a paused one continues with its used time) -> true if resumed.
    fn begin_state(&self, st: &mut Value, sid: &str, now: f64) -> bool {
        let shared = ["played", "saved", "results", "pending"];
        let mut keep = Map::new();
        if let Some(o) = st.as_object() {
            for k in shared {
                if let Some(v) = o.get(k) {
                    keep.insert(k.to_string(), v.clone());
                }
            }
        }
        let snap = keep
            .get_mut("saved")
            .and_then(Value::as_object_mut)
            .and_then(|m| m.remove(sid));
        let resumed = snap.is_some();
        let mut next = keep;
        if let Some(mut snap) = snap {
            let used = snap.get("used").and_then(Value::as_f64).unwrap_or(0.0);
            if let Some(o) = snap.as_object_mut() {
                o.remove("used");
            }
            if let Some(o) = snap.as_object() {
                for (k, v) in o {
                    next.insert(k.clone(), v.clone());
                }
            }
            next.insert("period".into(), json!(sid));
            next.insert("start".into(), json!(now - used));
        } else {
            next.insert("period".into(), json!(sid));
            next.insert("start".into(), json!(now));
            next.insert("points".into(), json!(0));
            next.insert("gold".into(), json!(false));
            next.insert("ext".into(), json!(false));
            next.insert("claimed".into(), json!({"free": [], "gold": [], "ext": []}));
            next.insert("value".into(), json!({}));
            next.insert("done".into(), json!([]));
            let mut seasonal = self.season_pool(false);
            seasonal.extend(self.season_pool(true));
            next.insert("seasonal".into(), Value::Array(seasonal));
            next.insert("renewal".into(), json!({"day": 0, "week": 0}));
        }
        let mut played: Vec<Value> = next
            .get("played")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !played.iter().any(|x| x.as_str() == Some(sid)) {
            played.push(json!(sid));
        }
        next.insert("played".into(), Value::Array(played));
        next.insert("begin".into(), json!(true));
        *st = Value::Object(next);
        resumed
    }

    /// `switch_state` (season.py, panel): the running season is paused and `sid` runs -> `resumed` | `started`.
    pub fn switch_state(
        &self,
        st: &mut Value,
        sid: &str,
        now: f64,
    ) -> Result<&'static str, String> {
        let ids = self.seasons(now);
        if !ids.iter().any(|s| s == sid) {
            return Err("Unknown season.".into());
        }
        if st["period"].as_str() == Some(sid) {
            return Err("This season is already running.".into());
        }
        if self.finished(st).contains(sid) {
            return Err("This season is over for this save.".into());
        }
        if let Some(period) = st["period"].as_str().map(str::to_string) {
            let start = st["start"].as_f64().unwrap_or(now);
            let mut snap = Map::new();
            if let Some(o) = st.as_object() {
                for (k, v) in o {
                    if ![
                        "played", "saved", "results", "pending", "period", "start", "begin",
                    ]
                    .contains(&k.as_str())
                    {
                        snap.insert(k.clone(), v.clone());
                    }
                }
            }
            snap.insert("used".into(), json!((now - start).max(0.0)));
            if let Some(m) = st
                .as_object_mut()
                .and_then(|o| o.get_mut("saved"))
                .and_then(Value::as_object_mut)
            {
                m.insert(period, Value::Object(snap));
            } else if let Some(o) = st.as_object_mut() {
                o.insert("saved".into(), json!({period: Value::Object(snap)}));
            }
        }
        Ok(if self.begin_state(st, sid, now) {
            "resumed"
        } else {
            "started"
        })
    }

    /// `catalog`: the seasons for the panel (oldest first), with the state, level, gold, time left, ship and banner.
    pub fn catalog(&self, st: &Value, now: f64, length: f64) -> Value {
        let fin = self.finished(st);
        let saved = st["saved"].as_object().cloned().unwrap_or_default();
        let results = st["results"].as_object().cloned().unwrap_or_default();
        let mut out = Vec::new();
        for (i, sid) in self.seasons(now).iter().enumerate() {
            let running = st["period"].as_str() == Some(sid.as_str());
            let d = if running {
                Some(st.clone())
            } else {
                saved.get(sid).cloned()
            };
            let state = if running {
                "running"
            } else if d.is_some() {
                "paused"
            } else if fin.contains(sid) {
                "finished"
            } else {
                "new"
            };
            let used = if running {
                now - st["start"].as_f64().unwrap_or(now)
            } else {
                d.as_ref()
                    .and_then(|d| d.get("used").and_then(Value::as_f64))
                    .unwrap_or(0.0)
            };
            let r = if state == "finished" {
                results.get(sid)
            } else {
                None
            };
            let level = if let Some(d) = &d {
                d.get("points")
                    .and_then(Value::as_i64)
                    .map(|p| self.level_of(p))
                    .map_or(Value::Null, |l| json!(l))
            } else {
                r.and_then(|r| r.get("level").cloned())
                    .unwrap_or(Value::Null)
            };
            let gold = d
                .as_ref()
                .and_then(|d| d.get("gold").map(truthy))
                .or_else(|| r.and_then(|r| r.get("gold").map(truthy)))
                .unwrap_or(false);
            let left = if state == "finished" {
                Value::Null
            } else {
                json!((length - used).max(0.0) as i64)
            };
            let season = self.app.season(sid);
            out.push(json!({
                "id": sid,
                "name": season.get("name").cloned().unwrap_or_else(|| json!(sid)),
                "no": i + 1,
                "state": state,
                "ship": season.get("ship").is_some_and(truthy),
                "banner": self.s["images"].get(sid).cloned().unwrap_or(Value::Null),
                "level": level,
                "gold": gold,
                "left_sec": left,
            }));
        }
        json!({"seasons": out, "max_level": self.max_level()})
    }

    /// `threshold`: the points of a level.
    fn threshold(&self, lv: i64) -> i64 {
        self.costs().into_iter().take(lv.max(0) as usize + 1).sum()
    }

    pub fn duration(&self, settings: &Settings) -> f64 {
        (settings.get("season_duration").as_f64().unwrap_or(90.0) as i64).max(1) as f64 * 86400.0
    }

    // ------------------------------------------------------------ the real season and the save's one
    /// `season_span`: the calendar season's id (`2026-11`) around a moment.
    fn season_id(&self, now: f64) -> String {
        let t = pytime::from_timestamp(now);
        let Some(t) = t else {
            return "1970-01".to_string();
        };
        let (y, m) = (i64::from(t.year()), i64::from(t.month()));
        let rule = (y - i64::from(m < 2), (m - 2).rem_euclid(12) / 3 * 3 + 2);
        let windows: Vec<((i64, i64), f64, Option<f64>)> = self.s["calendar"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| {
                let id = w["id"].as_str()?;
                let (yy, mm) = id.split_once('-')?;
                let ym = (yy.parse().ok()?, mm.parse().ok()?);
                let start = chrono::NaiveDate::parse_from_str(w["start"].as_str()?, "%Y-%m-%d")
                    .ok()?
                    .and_hms_opt(0, 0, 0)
                    .map(pytime::timestamp)?;
                let end = w["end_time"].as_str().and_then(|s| {
                    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                        .ok()
                        .and_then(|d| (d + chrono::TimeDelta::days(1)).and_hms_opt(0, 0, 0))
                        .map(pytime::timestamp)
                });
                Some((ym, start, end))
            })
            .collect();
        for (ym, a, b) in windows {
            let open = match b {
                Some(b) => now < b,
                None => rule <= ym,
            };
            if a <= now && open {
                return format!("{}-{:02}", ym.0, ym.1);
            }
        }
        format!("{}-{:02}", rule.0, rule.1)
    }

    /// `seasons`: the known seasons' ids up to the current one (oldest first).
    pub fn seasons(&self, now: f64) -> Vec<String> {
        let cur = self.season_id(now);
        let mut ids: Vec<String> = self
            .app
            .season_ids()
            .into_iter()
            .filter(|s| s.as_str() <= cur.as_str())
            .collect();
        if ids.last().is_none_or(|last| cur > *last) {
            ids.push(cur);
        }
        ids
    }

    /// `next_season`: the oldest unfinished season (progressive) or the newest, else the newest again.
    fn next_season(&self, done: &BTreeSet<String>, progressive: bool, now: f64) -> String {
        let ids = self.seasons(now);
        let left: Vec<&String> = ids.iter().filter(|i| !done.contains(*i)).collect();
        if left.is_empty() {
            return ids.last().cloned().unwrap_or_else(|| self.season_id(now));
        }
        if progressive {
            left[0].clone()
        } else {
            left[left.len() - 1].clone()
        }
    }

    fn season_name(&self, sid: &str) -> Value {
        self.app
            .season(sid)
            .get("name")
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `pool`: the mission ids of a type, sorted.
    fn pool(&self, qtype: i64, gold: bool) -> Vec<i64> {
        let mut out: Vec<i64> = self
            .missions
            .iter()
            .filter(|(_, m)| int(&m["type"]) == qtype && truthy(&m["gold"]) == gold)
            .map(|(q, _)| *q)
            .collect();
        out.sort_unstable();
        out
    }

    /// `pick`: `counts` missions of a type drawn with `random.Random(seed).sample` (nothing repeated).
    fn pick(&self, qtype: i64, seed: &str, counts: [i64; 2], exclude: &[i64]) -> Vec<i64> {
        let mut rng = Random::from_str_seed(seed);
        let mut out = Vec::new();
        for (gold, n) in [(false, counts[0]), (true, counts[1])] {
            let cands: Vec<i64> = self
                .pool(qtype, gold)
                .into_iter()
                .filter(|q| !exclude.contains(q))
                .collect();
            let k = (n as usize).min(cands.len());
            out.extend(rng.sample(&cands, k));
        }
        out
    }

    fn refresh_price(&self, n: i64) -> i64 {
        for r in self.s["refresh_ladder"].as_array().into_iter().flatten() {
            let last = r.as_array().and_then(|a| a.first()).and_then(Value::as_i64);
            if last.is_none_or(|last| n < last) {
                return int(&r[1]);
            }
        }
        0
    }

    fn st(p: &mut Profile) -> &mut Map<String, Value> {
        if p.d.get("season").is_none() {
            p.d["season"] = json!({});
        }
        p.d["season"].as_object_mut().expect("season")
    }

    fn state(p: &Profile) -> Option<&Map<String, Value>> {
        p.d.get("season").and_then(Value::as_object)
    }

    fn period(p: &Profile) -> Option<String> {
        Self::state(p)?
            .get("period")
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    fn points(p: &Profile) -> i64 {
        Self::state(p).map_or(0, |st| int(st.get("points").unwrap_or(&Value::Null)))
    }

    fn level(&self, p: &Profile) -> i64 {
        self.level_of(Self::points(p))
    }

    fn end(&self, settings: &Settings, p: &Profile, now: f64) -> f64 {
        let start = Self::state(p)
            .and_then(|st| st.get("start"))
            .and_then(Value::as_f64)
            .unwrap_or(now);
        start + self.duration(settings)
    }

    fn ended(&self, settings: &Settings, p: &Profile, now: f64) -> bool {
        Self::period(p).is_some()
            && Self::state(p)
                .is_some_and(|st| st.get("start").is_none() || now >= self.end(settings, p, now))
    }

    fn done(p: &Profile) -> Vec<i64> {
        ints(Self::state(p).and_then(|st| st.get("done")))
    }

    fn field(p: &Profile, key: &str) -> Vec<i64> {
        ints(Self::state(p).and_then(|st| st.get(key)))
    }

    fn missions(p: &Profile) -> Vec<i64> {
        let mut out = Self::field(p, "daily");
        out.extend(Self::field(p, "weekly"));
        out.extend(Self::field(p, "seasonal"));
        out
    }

    fn status_code(&self, p: &Profile, qid: i64) -> i64 {
        let gold = self.missions.get(&qid).is_some_and(|m| truthy(&m["gold"]));
        let done = Self::done(p).contains(&qid);
        if !gold {
            return if done { 3 } else { 0 };
        }
        let has_gold =
            Self::state(p).is_some_and(|st| truthy(st.get("gold").unwrap_or(&Value::Null)));
        if has_gold {
            if done { 4 } else { 1 }
        } else if done {
            5
        } else {
            2
        }
    }

    fn image(&self, p: &Profile) -> Value {
        let period = Self::period(p).or_else(|| self.seasons(pytime::now()).last().cloned());
        period
            .and_then(|sid| self.s["images"].get(&sid).cloned())
            .unwrap_or_else(|| self.s["visual"].clone())
    }

    fn name(&self, p: &Profile) -> Value {
        let period = Self::period(p)
            .or_else(|| self.seasons(pytime::now()).last().cloned())
            .unwrap_or_default();
        let month = period
            .split_once('-')
            .and_then(|(_, m)| m.parse::<i64>().ok());
        month
            .and_then(|m| NAME_BY_MONTH.iter().find(|(k, _)| *k == m).map(|(_, v)| *v))
            .map(|v| json!(v))
            .unwrap_or_else(|| self.s["name"].clone())
    }

    /// `track`: a reward track with the running season's designs (`[[level, lootId, count]]`).
    fn track(&self, key: &str, p: &Profile, now: f64) -> Vec<Value> {
        let rows = self.s["reward"][key]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let sid = Self::period(p)
            .or_else(|| self.seasons(now).last().cloned())
            .unwrap_or_default();
        self.app.season_track(key, &rows, &sid)
    }

    // ------------------------------------------------------------ the season's state
    fn begin(
        &self,
        st: &mut Map<String, Value>,
        sid: &str,
        now: f64,
        pending: Option<Vec<Value>>,
    ) -> bool {
        let mut keep = Map::new();
        for k in SHARED {
            if let Some(v) = st.get(k) {
                keep.insert(k.to_string(), v.clone());
            }
        }
        if let Some(p) = pending {
            keep.insert("pending".to_string(), Value::Array(p));
        }
        let snap = keep
            .get_mut("saved")
            .and_then(Value::as_object_mut)
            .and_then(|m| m.remove(sid));
        st.clear();
        for (k, v) in keep {
            st.insert(k, v);
        }
        let resumed = if let Some(mut snap) = snap.and_then(|s| s.as_object().cloned()) {
            let used = snap.remove("used").and_then(|v| v.as_f64()).unwrap_or(0.0);
            for (k, v) in snap {
                st.insert(k, v);
            }
            st.insert("period".into(), json!(sid));
            st.insert("start".into(), json!(now - used));
            true
        } else {
            st.insert("period".into(), json!(sid));
            st.insert("start".into(), json!(now));
            st.insert("points".into(), json!(0));
            st.insert("gold".into(), json!(false));
            st.insert("ext".into(), json!(false));
            st.insert("claimed".into(), json!({"free": [], "gold": [], "ext": []}));
            st.insert("value".into(), json!({}));
            st.insert("done".into(), json!([]));
            let mut seasonal = self.pool(SEASON, false);
            seasonal.extend(self.pool(SEASON, true));
            st.insert("seasonal".into(), json!(seasonal));
            st.insert("renewal".into(), json!({"day": 0, "week": 0}));
            false
        };
        let played = st.entry("played").or_insert_with(|| json!([]));
        if let Some(a) = played.as_array_mut()
            && !a.iter().any(|v| v.as_str() == Some(sid))
        {
            a.push(json!(sid));
        }
        st.insert("begin".into(), json!(true));
        resumed
    }

    fn reset_list(
        &self,
        st: &mut Map<String, Value>,
        key: &str,
        qtype: i64,
        counts: [i64; 2],
        stamp_key: &str,
        stamp: &str,
    ) {
        let period = st
            .get("period")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let old = ints(st.get(key));
        let mut done = ints(st.get("done"));
        if let Some(values) = st.get_mut("value").and_then(Value::as_object_mut) {
            for q in &old {
                values.shift_remove(&q.to_string());
            }
        }
        done.retain(|q| !old.contains(q));
        st.insert("done".into(), json!(done));
        let picked = self.pick(qtype, &format!("{period}|{stamp}"), counts, &[]);
        st.insert(key.to_string(), json!(picked));
        st.insert(stamp_key.to_string(), json!(stamp));
        if let Some(r) = st.get_mut("renewal").and_then(Value::as_object_mut) {
            r.insert(stamp_key.to_string(), json!(0));
        } else {
            st.insert("renewal".into(), json!({stamp_key: 0}));
        }
    }

    /// `activate_items`: the Gold / Extra Gold Pass waiting in storage.
    fn activate_items(&self, p: &mut Profile, log: &dyn Fn(&str)) -> Vec<Msg> {
        let msgs = Vec::new();
        let (gold, ext, period) = {
            let st = Self::st(p);
            (
                truthy(st.get("gold").unwrap_or(&Value::Null)),
                truthy(st.get("ext").unwrap_or(&Value::Null)),
                st.get("period")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            )
        };
        if !gold && p.resource(GOLD_ITEM) > 0.0 {
            consume(p, GOLD_ITEM);
            let st = Self::st(p);
            st.insert("gold".into(), json!(true));
            p.mark_dirty();
            log(&format!("   Gold Pass active ({period})"));
        }
        let gold = Self::state(p).is_some_and(|st| truthy(st.get("gold").unwrap_or(&Value::Null)));
        if gold && !ext && p.resource(EXT_ITEM) > 0.0 {
            consume(p, EXT_ITEM);
            let st = Self::st(p);
            st.insert("ext".into(), json!(true));
            p.mark_dirty();
            log(&format!("   Extra Gold Pass active ({period})"));
        }
        msgs
    }

    /// `ensure`: the season, day and week renewals (closing an ended season and giving what it owed).
    #[allow(clippy::too_many_arguments)]
    pub fn ensure(
        &self,
        settings: &Settings,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let mut msgs = Vec::new();
        // old quarter format: the season of the quarter's first day
        let quarter = Self::state(p)
            .and_then(|st| st.get("period"))
            .and_then(Value::as_str)
            .filter(|x| x.contains("-Q"))
            .map(str::to_string);
        if let Some(period) = quarter
            && let Some((y, q)) = period.split_once("-Q")
            && let (Ok(y), Ok(q)) = (y.parse::<i32>(), q.parse::<i64>())
            && let Some(d) = chrono::NaiveDate::from_ymd_opt(y, (q * 3 - 2) as u32, 1)
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        {
            let sid = self.season_id(pytime::timestamp(d));
            Self::st(p).insert("period".into(), json!(sid));
            p.mark_dirty();
        }
        {
            let st = Self::st(p);
            if st
                .get("period")
                .and_then(Value::as_str)
                .is_some_and(|x| !x.is_empty())
                && st.get("start").is_none()
            {
                let period = st.get("period").cloned().unwrap_or(Value::Null);
                st.insert("start".into(), json!(now));
                st.entry("played").or_insert_with(|| json!([]));
                if let Some(a) = st.get_mut("played").and_then(Value::as_array_mut) {
                    a.push(period);
                }
                p.mark_dirty();
            }
        }
        let ended = self.ended(settings, p, now);
        if Self::period(p).is_none() || ended {
            let mut wait: Vec<Value> = Vec::new();
            if Self::period(p).is_some() {
                let (m, w) = self.close_season(items, p, now, grant, log);
                msgs.extend(m);
                wait = w;
                let level = self.level(p);
                let gold = truthy(
                    &Self::state(p)
                        .and_then(|st| st.get("gold"))
                        .cloned()
                        .unwrap_or(json!(false)),
                );
                let period = Self::period(p).unwrap_or_default();
                let st = Self::st(p);
                st.entry("results")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .expect("results")
                    .insert(period, json!({"level": level, "gold": gold}));
                p.mark_dirty();
            }
            let done: BTreeSet<String> = {
                let played: BTreeSet<String> = Self::state(p)
                    .and_then(|st| st.get("played"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                let saved: BTreeSet<String> = Self::state(p)
                    .and_then(|st| st.get("saved"))
                    .and_then(Value::as_object)
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default();
                let period = Self::period(p);
                let mut fin: BTreeSet<String> = played.difference(&saved).cloned().collect();
                fin.remove(&period.clone().unwrap_or_default());
                if let Some(period) = period {
                    fin.insert(period);
                }
                fin
            };
            let progressive = p.d.get("progressive").is_some_and(truthy);
            let sid = self.next_season(&done, progressive, now);
            let resumed = {
                let st = Self::st(p);
                self.begin(
                    st,
                    &sid,
                    now,
                    if wait.is_empty() { None } else { Some(wait) },
                )
            };
            p.mark_dirty();
            log(&format!(
                "   Season Pass season {}: {} ({}, {} days)",
                if resumed { "resumed" } else { "started" },
                sid,
                self.season_name(&sid).as_str().unwrap_or(""),
                (self.duration(settings) / 86400.0) as i64
            ));
        }
        let begin = Self::st(p)
            .shift_remove("begin")
            .is_some_and(|v| truthy(&v));
        if begin {
            msgs.extend(self.activate_items(p, log));
        }
        // quest ids removed from the pool: the list is drawn again
        {
            let st = Self::st(p);
            if ints(st.get("daily"))
                .iter()
                .any(|q| !self.missions.contains_key(q))
            {
                st.insert("day".into(), Value::Null);
            }
            if ints(st.get("weekly"))
                .iter()
                .any(|q| !self.missions.contains_key(q))
            {
                st.insert("week".into(), Value::Null);
            }
        }
        let today = day_id(now);
        let week = week_id(now);
        let redraw_daily = Self::state(p)
            .and_then(|st| st.get("day"))
            .and_then(Value::as_str)
            .is_none_or(|d| today.as_str() > d);
        if redraw_daily {
            let st = Self::st(p);
            self.reset_list(st, "daily", DAILY, DAILY_N, "day", &today);
            p.mark_dirty();
        }
        let redraw_weekly = Self::state(p)
            .and_then(|st| st.get("week"))
            .and_then(Value::as_str)
            .is_none_or(|w| week.as_str() > w);
        if redraw_weekly {
            let st = Self::st(p);
            self.reset_list(st, "weekly", WEEKLY, WEEKLY_N, "week", &week);
            p.mark_dirty();
        }
        msgs
    }

    /// `close_season`: the levels reached give their rewards; N.O.V.A. captains wait.
    fn close_season(
        &self,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> (Vec<Msg>, Vec<Value>) {
        let mut msgs = Vec::new();
        let mut n = 0;
        let mut wait: Vec<Value> = Vec::new();
        for (key, _, _) in TRACKS {
            for row in self.track(key, p, now) {
                let r = row.as_array().cloned().unwrap_or_default();
                let lv = int(r.first().unwrap_or(&Value::Null));
                let Some((loot, amount)) = self.claimable(p, key, lv, now) else {
                    continue;
                };
                if loot.starts_with("captain_") {
                    wait.push(json!([loot, amount]));
                    continue;
                }
                if let Some(m) = self.give(p, key, lv, now, grant, log) {
                    msgs.extend(m);
                    n += 1;
                }
            }
        }
        let period = Self::period(p).unwrap_or_default();
        log(&format!(
            "   Season Pass season ended ({period}): {n} rewards given, {} N.O.V.A. pending",
            wait.len()
        ));
        let (name, line) = items.legacy("0|A|STM|sp_season-has-ended_description");
        msgs.push((name.to_string(), line));
        (msgs, wait)
    }

    // ------------------------------------------------------------ messages
    fn status_cmd(&self, settings: &Settings, p: &mut Profile, now: f64, tips: bool) -> Msg {
        let (gold, ext) = Self::state(p).map_or((false, false), |st| {
            (
                truthy(st.get("gold").unwrap_or(&Value::Null)),
                truthy(st.get("ext").unwrap_or(&Value::Null)),
            )
        });
        let left = (self.end(settings, p, now) - now) as i64;
        (
            "SeasonPassStatusCommand".to_string(),
            json!({"pointsCost": self.costs(), "uridiumCost": self.ucosts(),
                   "goldPass": gold, "showTips": tips,
                   "marketingImage": self.image(p), "seasonName": self.name(p),
                   "extGoldPass": ext, "timeToEventEnd": left.max(0)}),
        )
    }

    fn refresh_info(&self, p: &Profile) -> Value {
        let renewal = Self::state(p)
            .and_then(|st| st.get("renewal"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let day = renewal.get("day").map(int).unwrap_or(0);
        let week = renewal.get("week").map(int).unwrap_or(0);
        let free_left = 0.max(1 - day);
        let paid_daily = 0.max(day - 1);
        json!({"_": "RefreshQuestInfo",
               "nextDailyUridium": if free_left > 0 { -1 } else { self.refresh_price(paid_daily) },
               "weeklyCount": 0, "dailyLeft": free_left, "dailyCount": 1,
               "nextWeeklyUridium": self.refresh_price(week), "weeklyLeft": 0})
    }

    fn mission_cmd(&self, p: &Profile, now: f64) -> Msg {
        let value = Self::state(p)
            .and_then(|st| st.get("value"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let done = Self::done(p);
        let items: Vec<Value> = Self::missions(p)
            .into_iter()
            .filter_map(|q| {
                let m = self.missions.get(&q)?;
                let vals = value
                    .get(&q.to_string())
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                Some(json!({
                    "_": "SeasonPassMissionModule",
                    "missionStatus": {"_": "SeasonPassMissionStatusModule", "type": self.status_code(p, q)},
                    "questDefinitionModule": quest::with_state(&m["definition"], &vals, done.contains(&q)),
                }))
            })
            .collect();
        let _ = now;
        (
            "SeasonPassMissionInfoCommand".to_string(),
            json!({"refreshInfo": self.refresh_info(p), "missionInfoType": 0, "missionItems": items}),
        )
    }

    fn points_cmd(&self, p: &Profile) -> Msg {
        (
            "SeasonPointsInfoCommand".to_string(),
            json!({"points": Self::points(p)}),
        )
    }

    fn reward_cmd(&self, p: &Profile, now: f64) -> Msg {
        let claimed = Self::state(p)
            .and_then(|st| st.get("claimed"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let rows = |key: &str, gold: bool, ext: bool| -> Vec<Value> {
            let cl = claimed.get(key).map(|v| ints(Some(v))).unwrap_or_default();
            self.track(key, p, now)
                .into_iter()
                .filter_map(|row| {
                    let r = row.as_array()?;
                    let lv = int(r.first()?);
                    Some(json!({"_": "SeasonPassRewardModule",
                                 "amount": int(r.get(2)?), "goldPass": gold,
                                 "claimed": cl.contains(&lv), "level": lv,
                                 "extGoldPass": ext, "lootId": r.get(1)?}))
                })
                .collect()
        };
        (
            "SeasonPassRewardInfoCommand".to_string(),
            json!({"goldPassRewardItems": rows("gold", true, false),
                   "freeRewardItems": rows("free", false, false),
                   "extGoldPassRewardItems": rows("ext", false, true)}),
        )
    }

    fn roster_full(&self, p: &Profile, loot: &str, n: i64) -> bool {
        loot.starts_with("captain_")
            && (p
                .d
                .get("nova")
                .and_then(|n| n.get("roster"))
                .and_then(Value::as_array)
                .map_or(0, |r| r.len()) as i64
                + n)
                > self.max_roster
    }

    fn unclaimed_msgs(&self, p: &Profile) -> Vec<Msg> {
        let pending: Vec<Value> = Self::state(p)
            .and_then(|st| st.get("pending"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let wait: i64 = pending
            .iter()
            .filter_map(Value::as_array)
            .filter_map(|r| r.get(1))
            .map(int)
            .sum();
        if wait == 0 {
            return Vec::new();
        }
        let roster =
            p.d.get("nova")
                .and_then(|n| n.get("roster"))
                .and_then(Value::as_array)
                .map_or(0, |r| r.len()) as i64;
        vec![(
            "SeasonPassRewardUnclaimedInfoCommand".to_string(),
            json!({"captainLimit": self.max_roster, "captainPending": wait,
                   "captainOwned": roster, "captainWarning": self.roster_full(p, "captain_", wait),
                   "spcId": 0, "marketingImage": self.image(p),
                   "seasonName": self.name(p)}),
        )]
    }

    /// `event`: advances the season's missions with a game event (`season.py: event`) -> the messages (the caller
    /// sends them). Not ported here yet: `level_event`, the Armory Token
    /// of a finished daily mission, and the "finish N Battle Pass quests" recursion.
    pub fn event(
        &self,
        kind: &str,
        kw: &Map<String, Value>,
        cal: &EventCalendar,
        p: &mut Profile,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        if Self::state(p).is_none() {
            return Vec::new();
        }
        let map_id = p.d["position"].get("mapId").and_then(Value::as_i64);
        let mut msgs = Vec::new();
        let mut done = Vec::new();
        for q in Self::missions(p) {
            if Self::done(p).contains(&q) {
                continue;
            }
            let Some(def) = self.missions.get(&q).cloned() else {
                continue;
            };
            let mut root = def["definition"]["rootCase"].clone();
            let mut vals = Self::st(p)
                .entry("value")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .expect("season value")
                .entry(q.to_string())
                .or_insert_with(|| json!({}))
                .as_object()
                .cloned()
                .unwrap_or_default();
            let (m, fin) = crate::quest_tracker::advance_with(
                p,
                &mut root,
                &mut vals,
                kind,
                kw,
                map_id,
                true,
                cal,
                now,
                None,
                &crate::quest_tracker::measure,
            );
            {
                let st = Self::st(p);
                if !st.get("value").is_some_and(Value::is_object) {
                    st.insert("value".into(), json!({}));
                }
                st["value"][q.to_string()] = json!(vals);
                p.mark_dirty();
            }
            msgs.extend(m);
            if fin {
                done.push(q);
            }
        }
        for q in done {
            msgs.extend(self.complete(q, p, now, log));
        }
        msgs
    }

    /// `complete`: one finished season mission -> its notice, the points and the completion log.
    fn complete(&self, q: i64, p: &mut Profile, now: f64, log: &dyn Fn(&str)) -> Vec<Msg> {
        let Some(def) = self.missions.get(&q) else {
            return Vec::new();
        };
        let qt = def["type"].as_i64().unwrap_or(0);
        {
            let st = Self::st(p);
            let done = st.entry("done").or_insert_with(|| json!([]));
            if let Some(a) = done.as_array_mut()
                && !a.iter().any(|v| v.as_i64() == Some(q))
            {
                a.push(json!(q));
            }
        }
        p.mark_dirty();
        let mut msgs = Vec::new();
        if let Some(text) = match qt {
            DAILY => Some("sp_daily-mission-completed"),
            WEEKLY => Some("sp_weekly-mission-completed"),
            SEASON => Some("sp_season-mission-completed"),
            _ => None,
        } {
            msgs.push((
                "LegacyModule".to_string(),
                json!({"message": format!("0|A|STM|{text}")}),
            ));
        }
        msgs.push((
            "QuestCompletedCommand".to_string(),
            json!({"id": q, "rating": 0}),
        ));
        let points: i64 = def["definition"]["rewards"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["lootId"].as_str() == Some(POINT_ITEM))
            .map(|r| r["amount"].as_i64().unwrap_or(0))
            .sum();
        let locked = truthy(&def["gold"])
            && !Self::state(p).is_some_and(|st| truthy(st.get("gold").unwrap_or(&Value::Null)));
        if !locked {
            msgs.extend(self.add_points(points, p, now, log));
        }
        let name = match qt {
            DAILY => "daily",
            WEEKLY => "weekly",
            SEASON => "season",
            _ => "?",
        };
        p.ach("quest", json!({"id": q}));
        log(&format!(
            "   Season Pass quest finished: {q} ({name}, {points} points{})",
            if locked { ", Gold Pass waiting" } else { "" }
        ));
        msgs
    }

    /// `add_points`: the season's points and, on a level-up, the points and reward windows.
    fn add_points(&self, n: i64, p: &mut Profile, now: f64, log: &dyn Fn(&str)) -> Vec<Msg> {
        let old = self.level(p);
        {
            let total = Self::points(p) + n;
            Self::st(p).insert("points".into(), json!(total));
        }
        p.mark_dirty();
        if self.level(p) > old {
            log(&format!(
                "   Season Pass level {} ({} points)",
                self.level(p),
                Self::points(p)
            ));
            vec![self.points_cmd(p), self.reward_cmd(p, now)]
        } else {
            vec![self.points_cmd(p)]
        }
    }

    /// `login_msgs`: the season renewal plus the four windows (the group `PASS_LOGIN` replaces).
    pub fn login_msgs(
        &self,
        settings: &Settings,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let mut msgs = self.ensure(settings, items, p, now, grant, log);
        let tips =
            !Self::state(p).is_some_and(|st| truthy(st.get("tooltip").unwrap_or(&Value::Null)));
        if tips {
            Self::st(p).insert("tooltip".into(), json!(true));
            p.mark_dirty();
        }
        msgs.push(self.status_cmd(settings, p, now, tips));
        msgs.push(self.mission_cmd(p, now));
        msgs.push(self.points_cmd(p));
        msgs.push(self.reward_cmd(p, now));
        msgs.extend(self.unclaimed_msgs(p));
        msgs
    }

    // ------------------------------------------------------------ requests
    fn claimable(&self, p: &Profile, key: &str, lv: i64, now: f64) -> Option<(String, i64)> {
        let st = Self::state(p)?;
        let level = self.level(p);
        let claimed = st
            .get("claimed")
            .and_then(|c| c.get(key))
            .map(|v| ints(Some(v)))
            .unwrap_or_default();
        if lv > level || claimed.contains(&lv) {
            return None;
        }
        if key == "gold" && !truthy(st.get("gold").unwrap_or(&Value::Null))
            || key == "ext" && !truthy(st.get("ext").unwrap_or(&Value::Null))
        {
            return None;
        }
        self.track(key, p, now)
            .into_iter()
            .find(|row| row.as_array().and_then(|r| r.first()).map(int) == Some(lv))
            .and_then(|row| {
                let r = row.as_array()?;
                Some((r.get(1)?.as_str()?.to_string(), int(r.get(2)?)))
            })
    }

    fn give(
        &self,
        p: &mut Profile,
        key: &str,
        lv: i64,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        let (loot, n) = self.claimable(p, key, lv, now)?;
        {
            let st = Self::st(p);
            let claimed = st.entry("claimed").or_insert_with(|| json!({}));
            if !claimed[key].is_array() {
                claimed[key] = json!([]);
            }
            claimed[key]
                .as_array_mut()
                .expect("claimed")
                .push(json!(lv));
            p.mark_dirty();
        }
        log(&format!(
            "   Season Pass reward: level {lv} {key}: {loot} x{n}"
        ));
        Some(grant(p, &loot, n))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn claim(
        &self,
        f: &Value,
        settings: &Settings,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        self.ensure(settings, items, p, now, grant, log);
        let lv = f.get("level").map(int).unwrap_or(0);
        let key = if truthy(f.get("extGoldPass").unwrap_or(&Value::Null)) {
            "ext"
        } else if truthy(f.get("goldPass").unwrap_or(&Value::Null)) {
            "gold"
        } else {
            "free"
        };
        if let Some((loot, n)) = self.claimable(p, key, lv, now)
            && self.roster_full(p, &loot, n)
        {
            return vec![("SeasonPassCaptainLimitCommand".to_string(), json!({}))];
        }
        match self.give(p, key, lv, now, grant, log) {
            None => {
                let (name, line) = items.legacy("0|A|STM|sp_error_no-claimable-rewards");
                vec![(name.to_string(), line)]
            }
            Some(mut msgs) => {
                msgs.push((
                    "SeasonPassRewardClaimCommand".to_string(),
                    json!({"extGoldPass": key == "ext", "goldPass": key == "gold",
                           "claimed": true, "level": lv}),
                ));
                msgs
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn claim_all(
        &self,
        settings: &Settings,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        self.ensure(settings, items, p, now, grant, log);
        let mut msgs = Vec::new();
        let mut n = 0;
        let mut full = false;
        let pending: Vec<Value> = Self::state(p)
            .and_then(|st| st.get("pending"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for row in pending {
            let r = row.as_array().cloned().unwrap_or_default();
            let loot = r.first().and_then(Value::as_str).unwrap_or("").to_string();
            let amount = r.get(1).map(int).unwrap_or(0);
            if self.roster_full(p, &loot, amount) {
                full = true;
                continue;
            }
            let removed = {
                let st = Self::st(p);
                if let Some(a) = st.get_mut("pending").and_then(Value::as_array_mut) {
                    a.iter()
                        .position(|v| v == &row)
                        .map(|i| a.remove(i))
                        .is_some()
                } else {
                    false
                }
            };
            if removed {
                p.mark_dirty();
            }
            msgs.extend(grant(p, &loot, amount));
            n += 1;
        }
        for (key, gold, ext) in TRACKS {
            let rows = self.track(key, p, now);
            for row in rows {
                let lv = row.as_array().and_then(|r| r.first()).map(int).unwrap_or(0);
                if let Some((loot, amount)) = self.claimable(p, key, lv, now)
                    && self.roster_full(p, &loot, amount)
                {
                    full = true;
                    continue;
                }
                if let Some(mut got) = self.give(p, key, lv, now, grant, log) {
                    n += 1;
                    got.push((
                        "SeasonPassRewardClaimCommand".to_string(),
                        json!({"extGoldPass": ext, "goldPass": gold, "claimed": true, "level": lv}),
                    ));
                    msgs.extend(got);
                }
            }
        }
        if full {
            msgs.push(("SeasonPassCaptainLimitCommand".to_string(), json!({})));
        }
        if n == 0 {
            if !msgs.is_empty() {
                return msgs;
            }
            let (name, line) = items.legacy("0|A|STM|sp_error_no-claimable-rewards");
            return vec![(name.to_string(), line)];
        }
        msgs.push(self.reward_cmd(p, now));
        msgs
    }

    #[allow(clippy::too_many_arguments)]
    pub fn refresh(
        &self,
        f: &Value,
        settings: &Settings,
        items: &ItemData,
        shop: &Shop,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        self.ensure(settings, items, p, now, grant, log);
        let qid = f.get("questId").map(int).unwrap_or(0);
        let daily = Self::field(p, "daily");
        let weekly = Self::field(p, "weekly");
        let key = if daily.contains(&qid) {
            "daily"
        } else if weekly.contains(&qid) {
            "weekly"
        } else {
            return vec![self.mission_cmd(p, now)];
        };
        if Self::done(p).contains(&qid) || !self.missions.contains_key(&qid) {
            return vec![self.mission_cmd(p, now)];
        }
        let renewal = Self::state(p)
            .and_then(|st| st.get("renewal"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let day_n = renewal.get("day").map(int).unwrap_or(0);
        let week_n = renewal.get("week").map(int).unwrap_or(0);
        let free = key == "daily" && day_n < 1;
        let cost = if free {
            0
        } else {
            self.refresh_price(if key == "daily" {
                0.max(day_n - 1)
            } else {
                week_n
            })
        };
        let m = self.missions.get(&qid).cloned().unwrap_or(Value::Null);
        let qt = int(&m["type"]);
        let gold = truthy(&m["gold"]);
        let listed = Self::field(p, key);
        let cands: Vec<i64> = self
            .pool(qt, gold)
            .into_iter()
            .filter(|q| !listed.contains(q))
            .collect();
        if cands.is_empty() {
            return vec![self.mission_cmd(p, now)];
        }
        if cost > 0 {
            let uridium = p.d["pilot"]
                .get("uridium")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as i64;
            if uridium < cost {
                let (name, line) = items.legacy("0|A|STM|not_enough_uridium");
                return vec![(name.to_string(), line), self.mission_cmd(p, now)];
            }
            gain_currency(
                p,
                "uridium",
                -cost,
                Some("buy_SPECIAL"),
                "season_pass_refresh",
            );
        }
        // Python draws from the module's global `random` (unseeded): the new quest is not comparable
        let mut rng = Random::default();
        let new = *rng.choice(&cands);
        let stamp = if key == "daily" { "day" } else { "week" };
        {
            let st = Self::st(p);
            if let Some(a) = st.get_mut(key).and_then(Value::as_array_mut)
                && let Some(i) = a.iter().position(|v| int(v) == qid)
            {
                a[i] = json!(new);
            }
            if let Some(v) = st.get_mut("value").and_then(Value::as_object_mut) {
                v.shift_remove(&qid.to_string());
            }
            let r = st
                .get_mut("renewal")
                .and_then(Value::as_object_mut)
                .expect("renewal");
            let cur = r.get(stamp).map(int).unwrap_or(0);
            r.insert(stamp.to_string(), json!(cur + 1));
            p.mark_dirty();
        }
        log(&format!(
            "   Season Pass quest refreshed: {qid} -> {new}{}",
            if free {
                String::new()
            } else {
                format!(" ({cost} U)")
            }
        ));
        let mut msgs = vec![self.mission_cmd(p, now)];
        if cost > 0 {
            msgs.extend(shop.money_msgs(items, p));
        }
        msgs
    }

    /// `buy_levels`: the level purchase (refusal without uridium; the success sets the points and sends the grid).
    #[allow(clippy::too_many_arguments)]
    fn buy_levels(
        &self,
        f: &Value,
        settings: &Settings,
        items: &ItemData,
        shop: &Shop,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        self.ensure(settings, items, p, now, grant, log);
        let cur = self.level(p);
        let n = f
            .get("amount")
            .map(int)
            .unwrap_or(0)
            .max(0)
            .min(self.max_level() - cur);
        let ucosts = self.ucosts();
        let cost: i64 = ucosts.iter().skip(cur as usize + 1).take(n as usize).sum();
        let uridium = p.d["pilot"]
            .get("uridium")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as i64;
        if n == 0 || uridium < cost {
            log(&format!(
                "   Season Pass level could not be bought: {n} levels, {cost} U"
            ));
            return vec![(
                "SeasonPassLevelPurchaseCommand".to_string(),
                json!({"success": false}),
            )];
        }
        gain_currency(
            p,
            "uridium",
            -cost,
            Some("buy_SPECIAL"),
            "season_pass_level",
        );
        {
            let points = Self::points(p).max(self.threshold(cur + n));
            let st = Self::st(p);
            st.insert("points".into(), json!(points));
            p.mark_dirty();
        }
        log(&format!(
            "   Season Pass: {n} levels bought ({cost} U) -> {}",
            self.level_of(Self::points(p))
        ));
        let mut msgs = vec![
            (
                "SeasonPassLevelPurchaseCommand".to_string(),
                json!({"success": true}),
            ),
            self.points_cmd(p),
            self.reward_cmd(p, now),
        ];
        msgs.extend(shop.money_msgs(items, p));
        msgs
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &self,
        name: &str,
        f: &Value,
        settings: &Settings,
        items: &ItemData,
        shop: &Shop,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        match name {
            "SeasonPassRewardClaimRequest" => {
                Some(self.claim(f, settings, items, p, now, grant, log))
            }
            "SeasonPassRewardClaimAllRequest" => {
                Some(self.claim_all(settings, items, p, now, grant, log))
            }
            "SeasonPassRefreshRequest" => {
                Some(self.refresh(f, settings, items, shop, p, now, grant, log))
            }
            "SeasonPassLevelPurchaseRequest" => {
                Some(self.buy_levels(f, settings, items, shop, p, now, grant, log))
            }
            _ => None,
        }
    }

    pub fn handles(name: &str) -> bool {
        matches!(
            name,
            "SeasonPassRewardClaimRequest"
                | "SeasonPassRewardClaimAllRequest"
                | "SeasonPassRefreshRequest"
                | "SeasonPassLevelPurchaseRequest"
        )
    }
}

fn ints(v: Option<&Value>) -> Vec<i64> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(int)
        .collect()
}

fn day_id(now: f64) -> String {
    pytime::from_timestamp(now)
        .map(|t| t.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn week_id(now: f64) -> String {
    pytime::from_timestamp(now)
        .map(|t| {
            let w = t.iso_week();
            format!("{}-W{:02}", w.year(), w.week())
        })
        .unwrap_or_default()
}

/// `add_resource(loot, -1)`: remove one (the key goes when empty).
fn consume(p: &mut Profile, loot: &str) {
    let left = p.resource(loot) as i64 - 1;
    if left <= 0 {
        if let Some(o) = p.d.get_mut("other_items").and_then(Value::as_object_mut) {
            o.shift_remove(loot);
        }
    } else if let Some(o) = p.d.get_mut("other_items").and_then(Value::as_object_mut) {
        o.insert(loot.to_string(), json!(left));
    }
}
