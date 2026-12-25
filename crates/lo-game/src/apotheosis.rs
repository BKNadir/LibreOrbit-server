//! Kristallon Apotheosis (`apotheosis.Apotheosis`): the week and its ranking, the collection windows and their aliens, the boss' level and
//! rewards, the window. The fight itself is `apotheosis_run`.

use crate::apotheosis_run::Fight;
use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::gate_run::Point;
use crate::map_links::MapLinks;
use crate::mode_run::{Act, Scale};
use crate::shop::Shop;
use crate::world_boss::{f, i, list, prizes, rewards};
use chrono::Datelike;
use lo_core::pyrandom::Random;
use lo_core::pytime;
use lo_core::settings::Settings;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// `2 * 3600`: the always-open slices.
const SLICE: f64 = 7200.0;
const PORTAL: i64 = 151_900_097;
pub const BOSS: &str = "apo_emperor";
/// What the copies of the maps' aliens are called.
const COPY: &str = "apo_";
pub const KEY: &str = "resource_booty-key-apotheosis";
const WAITING: i64 = 0;
const COLLECTING: i64 = 1;
const FIGHT: i64 = 2;

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// `probs`: a reward with its chance.
fn probs<'a>(rows: impl Iterator<Item = (&'a Value, i64, f64)>) -> Value {
    rows.map(|(loot, n, chance)| {
        json!({"_": "LootProbabilityModule", "lootId": loot, "probabilityPercentage": chance, "minLootAmount": n, "maxLootAmount": n})
    })
    .collect()
}

/// What an alien's end changes: the messages, the same alien to come back, or all of them gone.
#[derive(Default)]
pub struct Collected {
    pub acts: Vec<Act>,
    /// After so many seconds.
    pub again: Option<f64>,
    pub over: bool,
}

pub struct Apotheosis {
    /// `major_content.json`'s `kristallon_apotheosis`.
    pub(crate) d: Value,
}

impl Apotheosis {
    pub fn load(data: &lo_data::GameData) -> Result<Apotheosis, String> {
        let all = data
            .raw("major_content.json")
            .map_err(|e| format!("major_content.json: {e}"))?;
        Ok(Apotheosis {
            d: all["kristallon_apotheosis"].clone(),
        })
    }

    /// `_register`: the copies of the maps' aliens, and Emperor Kristallon.
    pub fn register(&self, types: &mut Map<String, Value>) {
        for rows in self.d["collecting"].as_object().into_iter().flatten() {
            for row in list(rows.1) {
                let tip = text(&row[0]);
                let Some(mut d) = types.get(tip).and_then(Value::as_object).cloned() else {
                    continue;
                };
                d.shift_remove("maps");
                d.shift_remove("event");
                // the client does not draw a copy's own name
                d.entry("model").or_insert(tip.into());
                types.insert(format!("{COPY}{tip}"), d.into());
            }
        }
        if self.d["boss"].is_object() {
            types.insert(BOSS.into(), self.d["boss"].clone());
        }
    }

    fn event(&self) -> &str {
        self.d["event"].as_str().unwrap_or("kristallon_apotheosis")
    }

    pub fn map(&self) -> i64 {
        self.d["map"].as_i64().unwrap_or(510)
    }

    /// `active`: the event is open on the calendar.
    pub fn active(&self, cal: &EventCalendar, now: f64) -> bool {
        cal.active(now).contains(self.event())
    }

    /// (the open window's start and end, the next start).
    pub fn window(&self, set: &Settings, now: f64) -> (Option<(f64, f64)>, f64) {
        if set.switch("session_always_open") {
            let a = now - now.rem_euclid(SLICE);
            return (Some((a, a + SLICE)), a + SLICE);
        }
        let Some(t) = pytime::localtime(now as i64) else {
            return (None, now + 86400.0);
        };
        let days = list(&self.d["days"]);
        let hm = |v: &Value| {
            let (h, m) = text(v).split_once(':')?;
            Some((h.parse().ok()?, m.parse().ok()?))
        };
        let mut spans = Vec::new();
        for day in -1..3 {
            let date = t.at.date() + chrono::Duration::days(day);
            if !self.d["days"].is_null() && !days.contains(&json!(pytime::weekday(date))) {
                continue;
            }
            let at = |v: &Value| {
                let (h, m) = hm(v)?;
                Some(pytime::timestamp(date.and_hms_opt(h, m, 0)?))
            };
            let rows = list(&self.d["windows"]).iter();
            spans.extend(rows.filter_map(|w| Some((at(&w[0])?, at(&w[1])?))));
        }
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let next = |after: f64| spans.iter().map(|s| s.0).find(|a| *a > after);
        match spans.iter().find(|(a, b)| *a <= now && now < *b) {
            Some(s) => (Some(*s), next(s.0).unwrap_or(s.0 + 86400.0)),
            None => (None, next(now).unwrap_or(now + 86400.0)),
        }
    }

    /// `week_id`: `%d-W%02d` from the ISO calendar.
    pub fn week_id(now: f64) -> String {
        let Some(t) = pytime::localtime(now.floor() as i64) else {
            return String::new();
        };
        let iso = t.at.date().iso_week();
        format!("{}-W{:02}", iso.year(), iso.week())
    }

    /// `week_end`: next Monday, 00:00.
    fn week_end(now: f64) -> f64 {
        let Some(t) = pytime::localtime(now.floor() as i64) else {
            return now;
        };
        let date = t.at.date();
        let monday = date + chrono::Duration::days(7 - pytime::weekday(date));
        monday.and_hms_opt(0, 0, 0).map_or(now, pytime::timestamp)
    }

    pub(crate) fn st<'a>(&self, p: &'a mut Profile) -> &'a mut Map<String, Value> {
        if !p.d["apotheosis"].is_object() {
            p.d["apotheosis"] = json!({});
        }
        p.mark_dirty();
        p.d["apotheosis"].as_object_mut().expect("an object")
    }

    fn count(p: &Profile, key: &str) -> i64 {
        i(&p.d["apotheosis"][key])
    }

    fn state(p: &Profile) -> &str {
        text(&p.d["apotheosis"]["state"])
    }

    pub fn collecting(p: &Profile) -> bool {
        Self::state(p) == "collecting"
    }

    pub(crate) fn level(&self, p: &Profile) -> usize {
        let lv = p.d["apotheosis"]["level"].as_i64().unwrap_or(1).max(1) as usize;
        lv.min(list(&self.d["participation"]).len())
    }

    /// `virtual_rank`, then its row.
    fn rank(&self, kills: i64) -> Option<(i64, &Value)> {
        let mut rows = list(&self.d["virtual_rank"]).iter();
        let rank = rows.find(|r| kills >= i(&r[0])).map(|r| i(&r[1]))?;
        let within = |r: &&Value| i(&r["from_"]) <= rank && rank <= i(&r["e"]);
        let row = list(&self.d["ranking"]).iter().find(within)?;
        Some((rank, row))
    }

    /// `ensure`: the changes of the week and of the window. `running`: a fight is under way.
    pub fn ensure(&self, p: &mut Profile, set: &Settings, running: bool, now: f64) -> Vec<Act> {
        let mut acts = Vec::new();
        let week = Self::week_id(now);
        let last = text(&p.d["apotheosis"]["week"]).to_string();
        if last != week {
            if !last.is_empty() {
                acts.extend(self.week_rewards(p));
            }
            let st = self.st(p);
            st.insert("week".into(), week.into());
            for (k, v) in [
                ("level", 1),
                ("defeats", 0),
                ("participation", 0),
                ("last_hit", 0),
                ("damage", 0),
            ] {
                st.insert(k.into(), v.into());
            }
        }
        let (open, _) = self.window(set, now);
        let state = Self::state(p).to_string();
        let windowed = p.d["apotheosis"]["windowed"].as_f64();
        if let Some((start, _)) = open.filter(|w| windowed != Some(w.0) && state != "boss") {
            let st = self.st(p);
            st.insert("windowed".into(), start.into());
            st.insert("points".into(), 0.into());
            st.insert("state".into(), "collecting".into());
            st.shift_remove("resume");
            acts.push(Act::Line("kristallon_apotheosis_start_event".into()));
            acts.push(Act::Log(
                "   Kristallon Apotheosis: collection started".into(),
            ));
        } else if state == "collecting" && open.is_none() {
            self.st(p).insert("state".into(), "finished".into());
            acts.push(Act::Line("kristallon_apotheosis_not_completed".into()));
        } else if state == "boss" && !running {
            let times = ["cooldown_sec", "combat_sec", "closing_sec"].iter();
            let all: f64 = times.map(|k| f(&self.d[*k])).sum();
            if now >= f(&p.d["apotheosis"]["boss_start"]) + all {
                self.st(p).insert("state".into(), "finished".into());
            }
        }
        acts
    }

    /// The finished week's ranking (from the number of defeats).
    fn week_rewards(&self, p: &mut Profile) -> Vec<Act> {
        let Some((rank, row)) = self.rank(Self::count(p, "defeats")) else {
            return Vec::new();
        };
        let mut acts: Vec<Act> = prizes(&row["rewards"]).collect();
        crate::ranks::grant_title(p, text(&row["title"]));
        let line = format!("Kristallon Apotheosis weekly rank: {rank}");
        acts.push(Act::Send(vec![Shop::screen_big(&line)]));
        acts.push(Act::Log(format!(
            "   Kristallon Apotheosis weekly ranking {rank}"
        )));
        acts
    }

    // ------------------------------------------------------------ the window
    /// `ApotheosisProgressCommand`. `left`: what is left of the boss in the fight under way or just left.
    pub fn progress_cmd(
        &self,
        p: &Profile,
        cal: &EventCalendar,
        set: &Settings,
        left: Option<f64>,
        now: f64,
    ) -> Msg {
        let d = &self.d;
        let st = &p.d["apotheosis"];
        let (open, next) = self.window(set, now);
        let active = self.active(cal, now);
        let phase = match Self::state(p) {
            "collecting" if active => COLLECTING,
            "boss" if active => FIGHT,
            _ => WAITING,
        };
        let end = open.map(|w| w.1);
        let wait = match phase {
            COLLECTING => end.unwrap_or(now) - now,
            FIGHT => {
                let from = st["boss_start"].as_f64().unwrap_or(now);
                from + f(&d["cooldown_sec"]) + f(&d["combat_sec"]) - now
            }
            _ => end.unwrap_or(next) - now,
        };
        let lv = self.level(p);
        let kills = Self::count(p, "defeats");
        let left = left
            .or_else(|| st["resume"]["ratio"].as_f64())
            .unwrap_or(1.0);
        let cap = &d["weekly_limit"];
        let sure = |rows: &'_ Value| -> Vec<(Value, i64)> {
            let row = |r: &Value| (r[0].clone(), i(&r[1]));
            list(rows).iter().map(row).collect()
        };
        let reward = |rows: Value, key: &str| json!({"_": "ApotheosisRewardModule", "rewards": rows, "claimedCount": Self::count(p, key), "weeklyLimit": i(&cap[key])});
        let part = sure(&d["participation"][lv - 1]);
        let mut last = sure(&d["last_hit"]["rewards"]);
        last.push((d["last_hit"]["title"].clone(), 1));
        let always = |rows: &[(Value, i64)]| probs(rows.iter().map(|(l, n)| (l, *n, 100.0)));
        let defeats = list(&d["defeats"]).iter();
        let damage = Self::count(p, "damage");
        let me = json!({"_": "ApotheosisRankingEntryModule", "userId": p.user_id(), "name": text(&p.d["pilot"]["userName"]), "damage": damage,
                        "rewards": self.rank(kills).map_or(json!([]), |(_, row)| rewards(&row["rewards"]))});
        (
            "ApotheosisProgressCommand".into(),
            json!({
                "phase": phase, "currentPoints": Self::count(p, "points").min(i(&d["target_points"])), "totalPoints": d["target_points"],
                "remainingSeconds": (wait as i64).max(0), "hpPercent": crate::upgrades::round_half_even(left * 100.0), "bossLevel": lv,
                "rewardStatusIncluded": true, "nextResetTime": (Self::week_end(now) * 1000.0) as i64,
                "timeToEventEndSeconds": if active { cal.time_left(self.event(), now) } else { 0 },
                "participationReward": reward(always(&part), "participation"),
                "victoryReward": reward(probs(defeats.map(|r| (&r[0], i(&r[1]), f(&r[2])))), "defeats"),
                "lastHitReward": reward(always(&last), "last_hit"),
                "weeklyRanking": if damage != 0 { vec![me] } else { Vec::new() },
            }),
        )
    }

    // ------------------------------------------------------------ the collection
    /// The aliens to bring to a map: type, points, how many; and their strength there.
    pub fn harvest(&self, links: &MapLinks, map_id: i64) -> (Vec<(String, i64)>, Scale) {
        let class = links.map_class(map_id);
        let mut all = Vec::new();
        for r in list(&self.d["collecting"][&class]) {
            let row = (format!("{COPY}{}", text(&r[0])), i(&r[1]));
            all.extend(std::iter::repeat_n(row, i(&r[2]).max(0) as usize));
        }
        let g = self.d["power"][&class].as_f64().unwrap_or(1.0);
        let scale = Scale {
            hp: g,
            damage: g,
            reward: g,
            extra: Value::Null,
        };
        (all, scale)
    }

    /// One of them fell: its points. The target reached opens the portals.
    pub fn collected(&self, p: &mut Profile, points: i64, now: f64) -> Collected {
        let mut out = Collected::default();
        if !Self::collecting(p) {
            out.over = true;
            return out;
        }
        let target = i(&self.d["target_points"]);
        let total = Self::count(p, "points") + points;
        self.st(p).insert("points".into(), total.into());
        let line = format!(
            "Kristallon Apotheosis: +{points} ({}/{target})",
            total.min(target)
        );
        out.acts.push(Act::Send(vec![Shop::screen(&line)]));
        if total < target {
            out.again = Some(self.d["renew_sec"].as_f64().unwrap_or(15.0));
            return out;
        }
        let st = self.st(p);
        st.insert("state".into(), "boss".into());
        st.insert("boss_start".into(), now.into());
        st.shift_remove("resume");
        out.over = true;
        let line = "kristallon_apotheosis_start_portal";
        out.acts.push(Act::Log(
            "   Kristallon Apotheosis: target points reached, portals opened".into(),
        ));
        out.acts.push(Act::Line(line.into()));
        out.acts
            .push(Act::Send(vec![Shop::screen_key(line, true, &[])]));
        out
    }

    // ------------------------------------------------------------ the portal and the map
    /// Whether the portal can open on this map.
    pub fn entry(&self, links: &MapLinks, map_id: i64) -> bool {
        let name = links.name(map_id);
        map_id != self.map() && list(&self.d["entries"]).iter().any(|e| *e == *name)
    }

    pub fn portals(
        &self,
        links: &MapLinks,
        p: &Profile,
        cal: &EventCalendar,
        map_id: i64,
        station: Option<&Value>,
        now: f64,
    ) -> Vec<Value> {
        let Some(at) = station.filter(|_| {
            self.entry(links, map_id) && self.active(cal, now) && Self::state(p) == "boss"
        }) else {
            return Vec::new();
        };
        let (sx, sy) = (f(&at["posX"]), f(&at["posY"]));
        let cx = (crate::extra_portals::MAP_W / 2) as f64;
        let cy = (crate::extra_portals::MAP_H / 2) as f64;
        vec![json!({
            "gateId": PORTAL, "x": (sx + (cx - sx) * 0.35) as i64, "y": (sy + (cy - sy) * 0.35 - 1200.0) as i64, "target": 0,
            "designId": self.d["portal_design"].as_i64().unwrap_or(307), "windowed": "apotheosis", "hint_target": self.map(),
        })]
    }

    /// `portal_window`: where the portal leads, if the boss is there.
    pub fn enter(
        &self,
        p: &Profile,
        cal: &EventCalendar,
        rng: &mut Random,
        now: f64,
    ) -> Option<Point> {
        if !self.active(cal, now) || Self::state(p) != "boss" {
            return None;
        }
        let (w, h) = (crate::extra_portals::MAP_W, crate::extra_portals::MAP_H);
        let x = (w / 2 + rng.randint(-800, 800)) as f64;
        Some((x, (h / 2 + 2500) as f64))
    }

    /// `attach` on the boss' map; `None`: no fight, the pilot goes home. `saved`: this session's own copy of the fight. `power`: the pilot's
    /// strength.
    #[allow(clippy::too_many_arguments)]
    pub fn arrive(
        self: &Arc<Self>,
        p: &mut Profile,
        cal: &EventCalendar,
        set: &Settings,
        size: Point,
        saved: Option<Value>,
        power: f64,
        now: f64,
    ) -> Option<(Vec<Act>, Fight)> {
        if !self.active(cal, now) || Self::state(p) != "boss" {
            return None;
        }
        let left = self.st(p).shift_remove("resume");
        let left = saved.or(left);
        Some(Fight::arrive(self.clone(), p, set, size, left, power, now))
    }

    // ------------------------------------------------------------ the rewards
    /// `boss_defeated`: the counters, the defeat's and the last hit's rewards up to the week's limits, the level.
    pub(crate) fn defeated(&self, p: &mut Profile, set: &Settings, rng: &mut Random) -> Vec<Act> {
        let lv = self.level(p);
        let limit = |key: &str| self.d["weekly_limit"][key].as_i64().unwrap_or(i64::MAX);
        let kills = Self::count(p, "defeats") + 1;
        let hits = Self::count(p, "last_hit");
        let (win, last) = (kills <= limit("defeats"), hits < limit("last_hit"));
        let top = list(&self.d["participation"]).len().min(lv + 1);
        let st = self.st(p);
        st.insert("defeats".into(), kills.into());
        st.insert("level".into(), top.into());
        if last {
            st.insert("last_hit".into(), (hits + 1).into());
        }
        let rows = list(&self.d["defeats"]);
        let chances: Vec<f64> = rows.iter().map(|r| f(&r[2])).collect();
        let row = rng.choices(rows, &chances, 1).remove(0);
        let (loot, n) = (text(&row[0]).to_string(), i(&row[1]));
        let mut acts = Vec::new();
        let said = if win {
            acts.push(Act::Prize(loot.clone(), n));
            format!("defeat reward {loot} x{n}")
        } else {
            "weekly limit of the defeat reward reached".to_string()
        };
        if last {
            let mut keys = 0;
            for r in list(&self.d["last_hit"]["rewards"]) {
                if text(&r[0]) == KEY {
                    // the text tells what the panel's multiplier really gives
                    let n = set.amount("mode_reward", i(&r[1]), Some("mod"), rng);
                    keys += n;
                    if n > 0 {
                        acts.push(Act::Grant(KEY.into(), n));
                    }
                } else {
                    acts.push(Act::Prize(text(&r[0]).into(), i(&r[1])));
                }
            }
            if keys == 1 {
                acts.push(Act::Line("msg_booty-key-apotheosis_received_s".into()));
            } else if keys > 1 {
                acts.push(Act::Line(format!(
                    "msg_booty-key-apotheosis_received_p|%AMOUNT%|{keys}"
                )));
            }
            crate::ranks::grant_title(p, text(&self.d["last_hit"]["title"]));
        }
        acts.push(Act::Log(format!(
            "   Kristallon Apotheosis: boss defeated (level {lv}), {said}"
        )));
        acts
    }

    /// `participation`: its reward, up to the week's limit.
    pub(crate) fn took_part(&self, p: &mut Profile, lv: usize) -> Vec<Act> {
        let n = Self::count(p, "participation");
        let limit = self.d["weekly_limit"]["participation"].as_i64();
        if n >= limit.unwrap_or(i64::MAX) {
            return Vec::new();
        }
        self.st(p).insert("participation".into(), (n + 1).into());
        prizes(&self.d["participation"][lv - 1]).collect()
    }
}
