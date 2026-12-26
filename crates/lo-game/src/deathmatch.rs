//! Team Deathmatch for a player (`team_deathmatch.py`): the lobby, the queue, the match with its lives, points and rewards.
//!
//! The other pilots are bots. The match itself (`Match`) is shared by the player's session, which runs its clock and pays, and by the bots'
//! task, which flies the ships and tells it who hit and destroyed whom; neither the profile nor the map is known here.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use lo_core::pyrandom::Random;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

pub const EVENT: &str = "team_deathmatch";
pub const BATTLEMASTER: i64 = 43;
pub const EXIT_POINT: i64 = 44;
/// The death screen's free repair at the spawn.
pub const REPAIR: i64 = 8;
/// The stations' ids: + the map for the battlemaster, + 1000 + the company for an exit point.
pub const ASSET_BASE: i64 = 158_800_000;
/// How near a station's action is offered.
pub const NEAR: f64 = 600.0;
/// The companies of each match.
const PAIRS: [[i64; 2]; 3] = [[1, 2], [2, 3], [1, 3]];

const WAITING: i64 = 0;
const RUNNING: i64 = 1;
const ERR_LEVEL: i64 = 0;
const ERR_NO_MATCH: i64 = 2;
const ERR_ENDED: i64 = 3;

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn faction(c: i64) -> Value {
    json!({"_": "FactionModule", "faction": c})
}

fn level(p: &Profile) -> i64 {
    p.d["pilot"]["level"].as_i64().unwrap_or(1)
}

pub fn company(p: &Profile) -> i64 {
    let own = p.d["pilot"]["factionId"].as_i64();
    own.filter(|c| *c != 0).unwrap_or(1)
}

/// Each company's X-1.
pub fn home(company: i64) -> i64 {
    match company {
        2 => 5,
        3 => 9,
        _ => 1,
    }
}

pub fn is_home(map: i64) -> bool {
    matches!(map, 1 | 5 | 9)
}

/// A station of a mode on the map.
pub fn asset_cmd(id: i64, kind: i64, at: (i64, i64), name: &str, company: i64) -> Msg {
    let fields = json!({
        "designId": 0, "clanId": 0, "showBubble": true, "userName": name, "assetId": id, "expansionStage": 0, "modifier": [],
        "type": {"_": "AssetTypeModule", "typeValue": kind}, "detectedByWarnRadar": false, "invisible": false, "posY": at.1,
        "clanRelation": {"_": "ClanRelationModule", "type": 0}, "clanTag": "", "factionId": company, "posX": at.0,
        "visibleOnWarnRadar": false,
    });
    ("AssetCreateCommand".to_string(), fields)
}

pub fn asset_gone(id: i64, kind: i64) -> Msg {
    (
        "AssetRemoveCommand".to_string(),
        json!({"assetType": {"_": "AssetTypeModule", "typeValue": kind}, "uid": id}),
    )
}

pub fn error(kind: i64) -> Msg {
    (
        "TeamDeathMatchErrorCommand".to_string(),
        json!({"errorType": kind}),
    )
}

/// One of the bots' own queues or matches, as the lobby shows it; the numbers are by company.
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub running: bool,
    pub start: f64,
    pub end: f64,
    pub queue: HashMap<i64, i64>,
    pub size: HashMap<i64, i64>,
    /// Points so far, or tickets left.
    pub points: HashMap<i64, i64>,
}

/// (map of the band, match) -> its row.
pub type Rows = HashMap<(i64, i64), Row>;

/// What the pilot's own match or queue puts in place of a row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Own {
    pub mid: i64,
    pub running: bool,
    /// Pilots of each side, the own one first.
    pub size: [i64; 2],
    pub points: [i64; 2],
    pub left: i64,
}

/// A bot in a queue.
#[derive(Clone, Debug, PartialEq)]
pub struct Pilot {
    pub uid: i64,
    pub name: String,
    pub company: i64,
}

/// The pilot waits for a match.
#[derive(Clone, Debug)]
pub struct Queue {
    pub mid: i64,
    /// The band's map.
    pub map: i64,
    pub opponent: i64,
    pub own: Vec<Pilot>,
    pub opp: Vec<Pilot>,
    since: f64,
    next: f64,
    /// The bots' match that must end first.
    pub wait: f64,
    /// The confirmation window is open since then.
    pub draft: Option<f64>,
}

/// What a queue asks for at a step.
#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Nothing,
    /// The pilot rose above the band.
    Out,
    /// One more pilot for each of these companies.
    Need(Vec<i64>),
}

pub struct Deathmatch {
    pub d: Value,
}

impl Deathmatch {
    pub fn load(data: &GameData) -> Result<Deathmatch, String> {
        let all = data.raw("extra_events.json");
        let all = all.map_err(|e| format!("extra_events.json: {e}"))?;
        Ok(Deathmatch {
            d: all[EVENT].clone(),
        })
    }

    pub fn sec(&self, key: &str) -> f64 {
        num(&self.d[key])
    }

    fn brackets(&self) -> impl Iterator<Item = &Value> {
        self.d["brackets"].as_array().into_iter().flatten()
    }

    pub fn on_map(&self, map: i64) -> bool {
        self.brackets().any(|b| int(&b["map"]) == map)
    }

    /// The band of the pilot's level.
    pub fn band(&self, p: &Profile) -> Option<&Value> {
        let level = level(p);
        self.brackets()
            .find(|b| (int(&b["min_level"])..=int(&b["max_level"])).contains(&level))
    }

    fn shown_band(&self, p: &Profile) -> &Value {
        let first = || self.brackets().next();
        self.band(p).or_else(first).unwrap_or(&Value::Null)
    }

    /// Beside the X-1's station, towards the middle of the map.
    pub fn battlemaster_at(&self, station: (f64, f64), size: (f64, f64)) -> (i64, i64) {
        let a = (size.1 / 2.0 - station.1).atan2(size.0 / 2.0 - station.0);
        let d = self.sec("battlemaster_distance");
        let at = |v: f64, k: f64| (v + k * d) as i64;
        (at(station.0, a.cos()), at(station.1, a.sin()))
    }

    // ------------------------------------------------------------ the event's record
    /// `state`: the period's scores of the companies.
    pub fn record(&self, cal: &EventCalendar, p: &mut Profile, now: f64) {
        let period = cal.is_active(EVENT, now).then(|| {
            let date = |t: f64, form: &str| {
                lo_core::pytime::from_timestamp(t).map(|d| d.format(form).to_string())
            };
            let span = cal.period(EVENT, now);
            span.and_then(|s| date(s.0, "%Y-%m-%d"))
                .or_else(|| date(now, "%Y"))
        });
        if !p.d["tdm"].is_object() {
            p.d["tdm"] = json!({});
        }
        let st = &mut p.d["tdm"];
        let none = || json!({"1": 0, "2": 0, "3": 0});
        let mut new = false;
        if let Some(period) = period.flatten()
            && st["period"] != json!(period)
        {
            st["period"] = json!(period);
            st["overall"] = none();
            st["matches"] = json!({});
            st["settled"] = Value::Null;
            new = true;
        }
        for (k, v) in [("overall", none()), ("matches", json!({}))] {
            if st.get(k).is_none_or(Value::is_null) {
                st[k] = v;
            }
        }
        if new {
            p.mark_dirty();
        }
    }

    /// `sim`: the matches the pilot is not in, as the bots play them; their points count for the event once they are over.
    pub fn follow(&self, cal: &EventCalendar, p: &mut Profile, rows: &Rows, now: f64) {
        self.record(cal, p, now);
        let maps: Vec<i64> = self.brackets().map(|b| int(&b["map"])).collect();
        let st = &mut p.d["tdm"];
        for map in maps {
            for (n, pair) in PAIRS.iter().enumerate() {
                let mid = n as i64 + 1;
                let key = format!("{map}_{mid}");
                if !st["matches"][&key].is_object() {
                    st["matches"][&key] = json!({});
                }
                let row = rows.get(&(map, mid));
                let of = |all: &HashMap<i64, i64>| pair.map(|c| all.get(&c).copied().unwrap_or(0));
                let Some(r) = row.filter(|r| r.running) else {
                    let m = &mut st["matches"][&key];
                    m["state"] = json!(WAITING);
                    m["queue"] = json!(row.map_or([0, 0], |r| of(&r.queue)));
                    continue;
                };
                if now >= r.end && st["matches"][&key]["settled"] != json!(r.start) {
                    for (c, n) in pair.iter().zip(of(&r.points)) {
                        let k = c.to_string();
                        st["overall"][&k] = json!(int(&st["overall"][&k]) + n);
                    }
                    st["matches"][&key]["settled"] = json!(r.start);
                }
                let m = &mut st["matches"][&key];
                m["state"] = json!(if now < r.end { RUNNING } else { WAITING });
                m["start"] = json!(r.start);
                m["end"] = json!(r.end);
                m["queue"] = json!([0, 0]);
                m["size"] = json!(of(&r.size));
                m["points"] = json!(of(&r.points));
            }
        }
    }

    /// `settle`: the event is over, the company with the most points has a day of bonuses -> whether it is the pilot's.
    pub fn settle(&self, p: &mut Profile, now: f64) -> bool {
        let own = company(p);
        let st = &mut p.d["tdm"];
        let period = st["period"].clone();
        if !period.as_str().is_some_and(|k| !k.is_empty()) || st["settled"] == period {
            return false;
        }
        st["settled"] = period;
        let all = [1, 2, 3].map(|c| int(&st["overall"][c.to_string()]));
        let top = all.into_iter().max().unwrap_or(0);
        let leads = all.iter().filter(|v| **v == top).count();
        let won = top > 0 && leads == 1 && all[(own - 1).clamp(0, 2) as usize] == top;
        if won {
            let hours = self.d["company_reward"]["hours"].as_f64().unwrap_or(24.0);
            st["bonus_until"] = json!(now + hours * 3600.0);
        }
        p.mark_dirty();
        won
    }

    // ------------------------------------------------------------ the lobby
    /// `overview`: a row for each match of the company.
    pub fn overview(&self, p: &Profile, own: Option<Own>, first: bool) -> Msg {
        let b = self.shown_band(p);
        let company = company(p);
        let most = &self.d["team_max"];
        let mut rows = Vec::new();
        for (n, pair) in PAIRS.iter().enumerate() {
            let Some(side) = pair.iter().position(|c| *c == company) else {
                continue;
            };
            let mid = n as i64 + 1;
            let m = &p.d["tdm"]["matches"][format!("{}_{mid}", int(&b["map"]))];
            let running = int(&m["state"]) == RUNNING;
            let of = |k: &str| [int(&m[k][side]), int(&m[k][1 - side])];
            let row = own.filter(|o| o.mid == mid).unwrap_or(Own {
                mid,
                running,
                size: of(if running { "size" } else { "queue" }),
                points: if running { of("points") } else { [0, 0] },
                left: 0,
            });
            rows.push(json!({
                "_": "TeamDeathMatchOverviewModule", "matchId": mid, "opponent": faction(pair[1 - side]),
                "matchState": i64::from(row.running), "playersInOwnTeam": row.size[0], "maxPlayerPerTeam": most,
                "pointsOfOwnTeam": row.points[0], "pointsOfOpponentTeam": row.points[1],
                "playersInQueue": if row.running { 0 } else { row.size[0] + row.size[1] },
            }));
        }
        let queued = own.filter(|o| !o.running).map_or(-1, |o| o.mid);
        let name = if first {
            "TeamDeathMatchOverviewInitCommand"
        } else {
            "TeamDeathMatchOverviewCommand"
        };
        let fields = json!({"minLevel": b["min_level"], "maxLevel": b["max_level"], "queuedForMatch": queued, "overviewModules": rows});
        (name.to_string(), fields)
    }

    /// The other company of a match, `None` when the pilot's own is not in it.
    fn opponent(p: &Profile, mid: i64) -> Option<i64> {
        let pair = PAIRS.get(usize::try_from(mid - 1).ok()?)?;
        let side = pair.iter().position(|c| *c == company(p))?;
        Some(pair[1 - side])
    }

    pub fn detail(&self, p: &Profile, own: Option<Own>, mid: i64, now: f64) -> Msg {
        let Some(opponent) = Self::opponent(p, mid) else {
            return error(ERR_NO_MATCH);
        };
        let whole = int(&self.d["match_sec"]);
        let m = &p.d["tdm"]["matches"][format!("{}_{mid}", int(&self.shown_band(p)["map"]))];
        let pair = PAIRS[(mid - 1) as usize];
        let side = usize::from(pair[1] == company(p));
        let of = |k: &str| [int(&m[k][side]), int(&m[k][1 - side])];
        let row = own.filter(|o| o.mid == mid).unwrap_or_else(|| {
            let running = int(&m["state"]) == RUNNING;
            Own {
                mid,
                running,
                size: of(if running { "size" } else { "queue" }),
                points: if running { of("points") } else { [0, 0] },
                left: if running {
                    (num(&m["end"]) - now).max(0.0) as i64
                } else {
                    whole
                },
            }
        });
        let fields = json!({
            "matchId": mid, "ownFaction": faction(company(p)), "opponentFaction": faction(opponent),
            "playersInOwnTeam": row.size[0], "playersInOpponentTeam": row.size[1], "pointsOfOwnTeam": row.points[0],
            "pointsOfOpponentTeam": row.points[1], "minPlayersPerTeam": self.d["team_min"], "maxPlayersPerTeam": self.d["team_max"],
            "remainingTimeInSecs": if row.running { row.left } else { whole }, "maxTimeInSecs": whole,
        });
        ("TeamDeathMatchDetailCommand".to_string(), fields)
    }

    /// `join`: the queue of a match, or why not.
    pub fn join(
        &self,
        p: &Profile,
        mid: i64,
        rng: &mut Random,
        now: f64,
    ) -> Result<Queue, Box<Msg>> {
        let Some(band) = self.band(p) else {
            return Err(Box::new(error(ERR_LEVEL)));
        };
        let Some(opponent) = Self::opponent(p, mid) else {
            return Err(Box::new(error(ERR_NO_MATCH)));
        };
        let map = int(&band["map"]);
        let m = &p.d["tdm"]["matches"][format!("{map}_{mid}")];
        let running = int(&m["state"]) == RUNNING;
        Ok(Queue {
            mid,
            map,
            opponent,
            own: Vec::new(),
            opp: Vec::new(),
            since: now,
            next: now + self.pace(rng),
            wait: if running { num(&m["end"]) } else { 0.0 },
            draft: None,
        })
    }

    pub fn ended() -> Msg {
        error(ERR_ENDED)
    }

    fn pace(&self, rng: &mut Random) -> f64 {
        let every = &self.d["queue_fill_sec"];
        rng.uniform(num(&every[0]), num(&every[1]))
    }

    fn most(&self) -> usize {
        int(&self.d["team_max"]) as usize
    }

    /// The bots that waited for this match come into the pilot's queue.
    pub fn welcome(&self, q: &mut Queue, own: Vec<Pilot>, opp: Vec<Pilot>) {
        (q.own, q.opp) = (own, opp);
        q.own.truncate(self.most() - 1);
        q.opp.truncate(self.most());
    }

    /// `fill`, first part: is it time for more pilots?
    pub fn fill(&self, q: &mut Queue, p: &Profile, rng: &mut Random, now: f64) -> Fill {
        if q.draft.is_some() {
            return Fill::Nothing;
        }
        if self.band(p).is_none_or(|b| int(&b["map"]) != q.map) {
            return Fill::Out;
        }
        if now < q.wait || now < q.next {
            return Fill::Nothing;
        }
        q.next = now + self.pace(rng);
        let mut need = Vec::new();
        if q.own.len() < self.most() - 1 {
            need.push(company(p));
        }
        if q.opp.len() < self.most() {
            need.push(q.opponent);
        }
        Fill::Need(need)
    }

    /// `fill`, second part: with enough pilots the confirmation window opens -> its message.
    pub fn ready(&self, q: &mut Queue, now: f64) -> Option<Msg> {
        let full = q.own.len() + 1 >= self.most() && q.opp.len() >= self.most();
        let least = int(&self.d["team_min"]) as usize;
        let enough = q.own.len() + 1 >= least && q.opp.len() >= least;
        if !enough || !(full || now - q.since.max(q.wait) >= self.sec("fill_wait_sec")) {
            return None;
        }
        q.draft = Some(now);
        Some((
            "TeamDeathMatchDraftConfirmationCommand".to_string(),
            json!({"seconds": self.d["draft_sec"]}),
        ))
    }

    /// `reward_for`: by the kills; the losers' when the pilot fell as often as it won.
    pub fn reward(&self, kills: i64, deaths: i64) -> Vec<(String, i64)> {
        let rewards = &self.d["rewards"];
        let mut best = &Value::Null;
        if kills <= deaths {
            best = &rewards["loser"];
        } else {
            for tier in rewards["tiers"].as_array().into_iter().flatten() {
                if kills >= int(&tier[0]) {
                    best = &tier[1];
                }
            }
        }
        let rows = best.as_array().into_iter().flatten();
        rows.map(|r| (r[0].as_str().unwrap_or("").to_string(), int(&r[1])))
            .collect()
    }
}

// ---------------------------------------------------------------- the match
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    pub name: String,
    pub company: i64,
    pub kills: i64,
    pub deaths: i64,
    pub lives: i64,
    pub given: i64,
    pub taken: i64,
    pub peak: i64,
    pub streak: i64,
    pub best: i64,
    /// A bot's ship comes back at this moment.
    pub respawn: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Win = 0,
    Lose = 1,
    NoLives = 2,
    Draw = 3,
}

/// What the match asks of the pilot's session.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Say(&'static str),
    Log(String),
    /// The status window again.
    Status,
    /// The pilot destroyed another.
    Kill,
    /// The match is over; whether the reward is paid.
    Over(Outcome, bool),
}

/// A running match.
pub struct Match {
    pub mid: i64,
    pub map: i64,
    /// The pilot's company, and the other one.
    pub own: i64,
    pub opp: i64,
    pub hero: i64,
    pub player: Score,
    /// The bots, in the order they came.
    pub bots: Vec<(i64, Score)>,
    /// Those that are logged in; the bots' task keeps it.
    pub online: HashSet<i64>,
    pub points: [i64; 2],
    pub over: bool,
    /// The pilot reached the map: from then on the clock runs.
    pub begin: Option<f64>,
    pub attack_at: f64,
    pub end: f64,
    /// The company that won, once it is over.
    pub winner: Option<i64>,
    /// The way back was not taken in time.
    pub removed: bool,
    pub paid: bool,
    /// The result window was shown.
    pub told: bool,
    /// The client's map is loaded: the status window can open.
    pub ready: bool,
    fell: f64,
    alone: Option<f64>,
    attacking: bool,
    next_status: f64,
    warned: bool,
    /// Its points are in the event's score.
    counted: bool,
    news: Vec<Step>,
    rules: Value,
}

impl Match {
    pub fn new(rules: &Deathmatch, p: &Profile, q: &Queue) -> Match {
        let lives = int(&rules.d["lives"]);
        let score = |name: &str, company: i64| Score {
            name: name.to_string(),
            company,
            lives,
            ..Score::default()
        };
        let bots = q.own.iter().chain(&q.opp);
        let bots: Vec<_> = bots.map(|b| (b.uid, score(&b.name, b.company))).collect();
        Match {
            mid: q.mid,
            map: q.map,
            own: company(p),
            opp: q.opponent,
            hero: p.user_id().unwrap_or(0),
            player: score(p.d["pilot"]["userName"].as_str().unwrap_or(""), company(p)),
            online: bots.iter().map(|b| b.0).collect(),
            bots,
            points: [0, 0],
            over: false,
            begin: None,
            attack_at: 0.0,
            end: 0.0,
            winner: None,
            removed: false,
            paid: false,
            told: false,
            ready: false,
            fell: 0.0,
            alone: None,
            attacking: false,
            next_status: 0.0,
            warned: false,
            counted: false,
            news: Vec::new(),
            rules: rules.d.clone(),
        }
    }

    fn rule(&self, key: &str) -> f64 {
        num(&self.rules[key])
    }

    pub fn start_radius(&self) -> f64 {
        self.rule("start_zone_radius")
    }

    pub fn spawn(&self, company: i64) -> (f64, f64) {
        let at = &self.rules["spawn"][if company == self.own { "own" } else { "opp" }];
        (num(&at[0]), num(&at[1]))
    }

    /// A point around a side's spawn.
    pub fn scattered(&self, company: i64, scatter: Option<f64>, rng: &mut Random) -> (f64, f64) {
        let (x, y) = self.spawn(company);
        let far = scatter.unwrap_or_else(|| self.rule("spawn_scatter"));
        let (a, d) = (rng.uniform(0.0, TAU), rng.uniform(0.0, far));
        ((x + a.cos() * d).trunc(), (y + a.sin() * d).trunc())
    }

    /// The pilot is on the map: the start phase begins.
    pub fn arrive(&mut self, now: f64) {
        if self.begin.is_none() {
            self.begin = Some(now);
            self.attack_at = now + self.rule("start_phase_sec");
            self.end = self.attack_at + self.rule("match_sec");
        }
    }

    pub fn exits(&self) -> Vec<Msg> {
        let point = |c: i64| {
            let (x, y) = self.spawn(c);
            asset_cmd(
                ASSET_BASE + 1000 + c,
                EXIT_POINT,
                (x as i64, y as i64),
                "",
                c,
            )
        };
        vec![point(self.own), point(self.opp)]
    }

    pub fn left(&self, now: f64) -> f64 {
        let whole = self.rule("match_sec");
        if self.begin.is_none() {
            return whole;
        }
        (self.end - now.max(self.attack_at)).clamp(0.0, whole)
    }

    pub fn as_own(&self, now: f64) -> Own {
        let side = |c: i64| self.bots.iter().filter(|b| b.1.company == c).count() as i64;
        Own {
            mid: self.mid,
            running: true,
            size: [side(self.own) + 1, side(self.opp)],
            points: self.points,
            left: self.left(now) as i64,
        }
    }

    // ------------------------------------------------------------ the bots' side
    pub fn bot(&self, uid: i64) -> Option<&Score> {
        self.bots.iter().find(|b| b.0 == uid).map(|b| &b.1)
    }

    fn score(&mut self, uid: i64) -> Option<&mut Score> {
        if uid == self.hero {
            return Some(&mut self.player);
        }
        let found = self.bots.iter_mut().find(|b| b.0 == uid);
        found.map(|b| &mut b.1)
    }

    /// The bots that should have a ship on the map now.
    pub fn roster(&self, now: f64) -> Vec<i64> {
        if self.over || self.begin.is_none() {
            return Vec::new();
        }
        let here = self.bots.iter();
        here.filter(|(u, s)| s.lives > 0 && now >= s.respawn && self.online.contains(u))
            .map(|b| b.0)
            .collect()
    }

    /// How long nobody can hurt a bot's new ship: the start phase, or a while after a respawn.
    pub fn protection(&self, uid: i64, now: f64) -> f64 {
        let fell = self.bot(uid).is_some_and(|s| s.deaths > 0);
        let own = if fell {
            self.rule("respawn_protection_sec")
        } else {
            0.0
        };
        own.max(self.attack_at - now)
    }

    /// `hit`: the damage statistics.
    pub fn hit(&mut self, from: i64, to: i64, damage: i64) {
        if damage <= 0 || self.over {
            return;
        }
        if let Some(a) = self.score(from) {
            a.given += damage;
            a.peak = a.peak.max(damage);
        }
        if let Some(b) = self.score(to) {
            b.taken += damage;
        }
    }

    fn kill(&mut self, by: Option<i64>, victim: i64) {
        let Some(v) = self.score(victim) else { return };
        v.deaths += 1;
        v.lives = (v.lives - 1).max(0);
        v.streak = 0;
        let side = v.company;
        let hero = self.hero;
        let killer = by.filter(|k| *k != victim);
        if let Some(k) = killer.and_then(|k| self.score(k))
            && k.company != side
        {
            k.kills += 1;
            k.streak += 1;
            k.best = k.best.max(k.streak);
            let at = usize::from(k.company != self.own);
            self.points[at] += 1;
            if by == Some(hero) {
                self.news.push(Step::Kill);
            }
        }
        if self.ready {
            self.news.push(Step::Status);
        }
    }

    /// `bot_died`: a life less, and back at its spawn after a few seconds.
    pub fn bot_fell(&mut self, uid: i64, by: Option<i64>, rng: &mut Random, now: f64) {
        if self.over || self.bot(uid).is_none() {
            return;
        }
        self.kill(by, uid);
        let every = &self.rules["bot_respawn_sec"];
        let back = now + rng.uniform(num(&every[0]), num(&every[1]));
        let Some(s) = self.score(uid) else { return };
        s.respawn = back;
        let line = format!("   TDM: {} destroyed ({} lives left)", s.name, s.lives);
        self.news.push(Step::Log(line));
    }

    // ------------------------------------------------------------ the pilot's side
    /// `hero_killed` -> the lives left.
    pub fn hero_fell(&mut self, by: Option<i64>, now: f64) -> i64 {
        self.kill(by, self.hero);
        self.fell = now;
        self.player.lives
    }

    /// The seconds left to take the free repair.
    pub fn repair_left(&self, now: f64) -> f64 {
        self.rule("respawn_sec") - (now - self.fell)
    }

    pub fn can_repair(&self, now: f64) -> bool {
        let out = self.over || self.removed || self.player.lives <= 0;
        // the choice may come a little late
        !out && self.repair_left(now) > -0.5
    }

    /// The free repair was not taken in time: the pilot is out of the match.
    pub fn too_late(&mut self, now: f64) -> bool {
        let late = self.player.lives > 0 && self.fell > 0.0 && self.repair_left(now) <= -0.3;
        if self.over || self.removed || !late {
            return false;
        }
        self.removed = true;
        true
    }

    pub fn repaired(&mut self) -> f64 {
        self.fell = 0.0;
        self.rule("respawn_protection_sec")
    }

    /// `safe_at`: in the start phase there is radiation outside of the start zone -> safe, and whether to warn.
    pub fn safe(&mut self, at: (f64, f64), now: f64) -> (bool, bool) {
        if self.over || self.begin.is_none() || now >= self.attack_at {
            return (true, false);
        }
        let (x, y) = self.spawn(self.own);
        let inside = (at.0 - x).hypot(at.1 - y) <= self.start_radius();
        let warn = !inside && !self.warned;
        self.warned = !inside;
        (inside, warn)
    }

    pub fn status(&self, overall: &Value, now: f64) -> Msg {
        let score =
            |c: i64, n: i64| json!({"_": "FactionScoreModule", "faction": faction(c), "score": n});
        let running = |c: i64| match c {
            _ if self.counted => 0,
            c if c == self.own => self.points[0],
            c if c == self.opp => self.points[1],
            _ => 0,
        };
        let all = [1, 2, 3].map(|c| score(c, int(&overall[c.to_string()]) + running(c)));
        let fields = json!({
            "currentFactionScores": [score(self.own, self.points[0]), score(self.opp, self.points[1])],
            "maxScore": self.rules["max_score"], "remainingLifes": self.player.lives, "remainingSeconds": self.left(now) as i64,
            "initSeconds": self.rules["match_sec"], "overallEventScores": all,
        });
        ("TeamDeathMatchStatusUpdateCommand".to_string(), fields)
    }

    pub fn result(&self, outcome: Outcome, rewards: &[(String, i64)], rng: &mut Random) -> Msg {
        let row = |s: &Score| {
            json!({
                "_": "TeamDeathMatchResultScreenPlayerModule", "name": s.name, "kills": s.kills, "deaths": s.deaths,
                "pointsDelta": s.kills - s.deaths, "totalDamageGiven": s.given, "totalDamageTaken": s.taken,
                "peakDamageGiven": s.peak, "winningStreak": s.best,
            })
        };
        let side = |c: i64| -> Vec<Value> {
            let hero = (c == self.own).then_some(&self.player);
            let bots = self.bots.iter().map(|b| &b.1).filter(|s| s.company == c);
            let mut all: Vec<&Score> = hero.into_iter().chain(bots).collect();
            all.sort_by_key(|s| s.deaths - s.kills);
            all.into_iter().map(row).collect()
        };
        let hint = *rng.choice(&[
            "jackpot_result_window_hint_1",
            "jackpot_result_window_hint_2",
        ]);
        let rewards = rewards.iter();
        let rewards = rewards.map(|(l, n)| json!({"_": "RewardModule", "lootId": l, "amount": n}));
        let fields = json!({
            "resultState": outcome as i64, "ownFaction": faction(self.own), "opponentFaction": faction(self.opp),
            "ownPlayers": side(self.own), "opponentPlayers": side(self.opp), "playerSessionKills": self.player.kills,
            "playerSessionDeaths": self.player.deaths, "rewards": rewards.collect::<Vec<_>>(),
            "hint": {"_": "HintModule", "messageKey": hint, "replacements": []},
        });
        ("TeamDeathMatchResultScreenCommand".to_string(), fields)
    }

    pub fn tick(&mut self, now: f64) -> Vec<Step> {
        let mut out = std::mem::take(&mut self.news);
        if self.begin.is_none() || self.over {
            return out;
        }
        if !self.attacking && now >= self.attack_at {
            self.attacking = true;
            out.push(Step::Say("tdm_attack_phase"));
            out.push(Step::Log("   TDM: attack phase".to_string()));
        }
        if self.ready && now >= self.next_status {
            self.next_status = now + 1.0;
            out.push(Step::Status);
        }
        if now >= self.attack_at {
            let alive = |c: i64, online: bool| {
                let mut side = self.bots.iter().filter(|b| b.1.company == c);
                side.any(|(u, s)| s.lives > 0 && (!online || self.online.contains(u)))
            };
            let mine = self.player.lives > 0 || alive(self.own, false);
            if mine && alive(self.opp, true) {
                self.alone = None;
            } else if now - *self.alone.get_or_insert(now) >= self.rule("no_opponent_sec") {
                out.extend(self.finish(Some(mine)));
                return out;
            }
        }
        let top = self.points[0].max(self.points[1]);
        if now >= self.end || top >= int(&self.rules["max_score"]) {
            out.extend(self.finish(None));
        }
        out
    }

    /// `finish`; `alone`: a side had nobody left for a while, whether it is the other one.
    fn finish(&mut self, alone: Option<bool>) -> Vec<Step> {
        self.over = true;
        let [a, b] = self.points;
        let outcome = match alone {
            Some(true) => Outcome::Win,
            Some(false) => Outcome::Lose,
            None if a > b => Outcome::Win,
            None if a < b => Outcome::Lose,
            None => Outcome::Draw,
        };
        let word = match outcome {
            Outcome::Win => "won",
            Outcome::Draw => "draw",
            _ => "lost",
        };
        self.winner = match outcome {
            Outcome::Win => Some(self.own),
            Outcome::Draw => None,
            _ => Some(self.opp),
        };
        vec![
            Step::Log(format!("   TDM: match over {a}:{b} ({word})")),
            Step::Over(outcome, alone.is_none() && !self.paid),
        ]
    }

    /// `close`: the pilot left -> whether the match was still running.
    pub fn close(&mut self) -> bool {
        if self.over {
            return false;
        }
        self.over = true;
        let [a, b] = self.points;
        self.winner = match a.cmp(&b) {
            std::cmp::Ordering::Greater => Some(self.own),
            std::cmp::Ordering::Less => Some(self.opp),
            std::cmp::Ordering::Equal => None,
        };
        true
    }

    /// The match's points count for the event.
    pub fn count(&mut self, p: &mut Profile) {
        self.counted = true;
        for (c, n) in [(self.own, self.points[0]), (self.opp, self.points[1])] {
            let all = &mut p.d["tdm"]["overall"][c.to_string()];
            *all = json!(int(all) + n);
        }
        p.mark_dirty();
    }
}
