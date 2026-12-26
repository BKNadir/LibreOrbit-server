//! Sector Control for a player (`sector_control.py`): the lobby, the standby, the match with its tickets and its four control points.
//!
//! As in Team Deathmatch the other pilots are bots, and the match (`Match`) is shared by the player's session, which runs its clock, and by
//! the bots' task, which flies the ships.

use crate::bundles::Msg;
use crate::deathmatch::{self, Pilot, Rows, asset_cmd, company};
use lo_core::pyrandom::Random;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::f64::consts::TAU;

pub const EVENT: &str = "sector_control";
pub const BATTLEMASTER: i64 = 42;
pub const EXIT_POINT: i64 = 40;
/// The death screen's free respawn at the start area.
pub const REPAIR: i64 = 4;
/// The stations' ids: + the map for the beacon, + 1000 + the company for a door.
pub const ASSET_BASE: i64 = 158_900_000;
/// After a reload of the map its window opens again this much later.
pub const HUD_AGAIN: f64 = 2.0;
pub const COMPANIES: [i64; 3] = [1, 2, 3];

const WAITING: i64 = 0;
const RUNNING: i64 = 1;
const ERR_LEVEL: i64 = 0;
const ERR_NO_TICKETS: i64 = 1;
const HOME_ZONE: (i64, i64) = (12, 7);
const SECTOR_ZONE: (i64, i64) = (13, 8);
/// The only boosted attribute the window reads.
const DAMAGE: i64 = 2;

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn faction(c: i64) -> Value {
    json!({"_": "FactionModule", "faction": c})
}

fn side(company: i64) -> usize {
    (company - 1).clamp(0, 2) as usize
}

pub fn name(company: i64) -> &'static str {
    ["MMO", "EIC", "VRU"][side(company)]
}

fn three(v: &Value) -> [i64; 3] {
    [0, 1, 2].map(|i| int(&v[i]))
}

/// A round zone of the map; `more`: a control point's state.
fn poi(id: &str, (kind, design): (i64, i64), at: (f64, f64), r: f64, more: Option<Value>) -> Msg {
    let mut f = json!({
        "inverted": false, "poiTypeSpecification": "", "poiType": {"_": "POITypeModule", "typeValue": kind}, "shape": 0, "active": true,
        "design": {"_": "POIDesignModule", "designValue": design}, "poiId": id,
        "shapeCoordinates": [at.0 as i64, at.1 as i64, r as i64],
    });
    let Some(Value::Object(more)) = more else {
        return ("MapAddPOICommand".to_string(), f);
    };
    for (k, v) in more {
        f[k] = v;
    }
    ("MapAddControlPOIZoneCommand".to_string(), f)
}

/// `bleed`: a company loses more by how many more points each other company holds than it.
fn bleed(held: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let of = |c: i64, n: i64| {
        let others = held.iter().filter(|o| o.0 != c);
        others.map(|o| (o.1 - n).max(0)).sum()
    };
    held.iter().map(|(c, n)| (*c, of(*c, *n))).collect()
}

/// What the pilot's own match or queue puts in place of a row; the numbers are by company.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Own {
    pub mid: i64,
    /// `false`: still on standby.
    pub running: bool,
    pub players: [i64; 3],
    pub tickets: [i64; 3],
    /// The seconds since it began.
    pub for_sec: i64,
}

/// A bots' match the pilot joins: it goes on as the pilot's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taken {
    pub tickets: [i64; 3],
    pub start: f64,
}

/// The pilot is on standby.
#[derive(Clone, Debug)]
pub struct Queue {
    pub mid: i64,
    /// The band's map.
    pub map: i64,
    pub teams: [Vec<Pilot>; 3],
    pub taken: Option<Taken>,
    since: f64,
    next: f64,
    /// The confirmation window is open since then.
    pub draft: Option<f64>,
}

impl Queue {
    pub fn as_own(&self, own: i64) -> Own {
        let mut players = [0, 1, 2].map(|i| self.teams[i].len() as i64);
        players[side(own)] += 1;
        Own {
            mid: self.mid,
            players,
            ..Own::default()
        }
    }
}

/// What a request to join gives.
#[derive(Debug)]
pub enum Entry {
    Nothing,
    Refused(Msg),
    Queue(Box<Queue>),
}

/// What a standby asks for at a step.
#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Nothing,
    /// The pilot rose above the band.
    Out,
    /// One more pilot for each of these companies.
    Need(Vec<i64>),
}

pub struct SectorControl {
    pub d: Value,
}

impl SectorControl {
    pub fn load(data: &GameData) -> Result<SectorControl, String> {
        let all = data.raw("extra_events.json");
        let all = all.map_err(|e| format!("extra_events.json: {e}"))?;
        Ok(SectorControl {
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
        let level = p.d["pilot"]["level"].as_i64().unwrap_or(1);
        self.brackets()
            .find(|b| (int(&b["min_level"])..=int(&b["max_level"])).contains(&level))
    }

    fn shown_band(&self, p: &Profile) -> &Value {
        let first = || self.brackets().next();
        self.band(p).or_else(first).unwrap_or(&Value::Null)
    }

    /// Near the middle of an X-1.
    pub fn beacon_at(&self, size: (f64, f64)) -> (i64, i64) {
        let off = &self.d["beacon_offset"];
        let at = |v: f64, i: usize| (v / 2.0 + num(&off[i])) as i64;
        (at(size.0, 0), at(size.1, 1))
    }

    fn matches(&self) -> i64 {
        int(&self.d["matches"])
    }

    /// `sim`: the band's matches the pilot is not in, as the bots play them.
    pub fn follow(&self, p: &mut Profile, rows: &Rows, now: f64) {
        let map = int(&self.shown_band(p)["map"]);
        if !p.d["sc"].is_object() {
            p.d["sc"] = json!({});
        }
        if !p.d["sc"]["matches"].is_object() {
            p.d["sc"]["matches"] = json!({});
        }
        for mid in 1..=self.matches() {
            let m = &mut p.d["sc"]["matches"][format!("{map}_{mid}")];
            if !m.is_object() {
                *m = json!({});
            }
            let of = |all: &HashMap<i64, i64>| COMPANIES.map(|c| all.get(&c).copied().unwrap_or(0));
            match rows.get(&(map, mid)) {
                Some(r) if r.running && now < r.end => {
                    m["state"] = json!(RUNNING);
                    m["start"] = json!(r.start);
                    m["end"] = json!(r.end);
                    m["queue"] = json!([0, 0, 0]);
                    m["players"] = json!(of(&r.size));
                    let left = of(&r.points);
                    let there = |i: usize| r.size.contains_key(&COMPANIES[i]);
                    m["tickets"] = json!([0, 1, 2].map(|i| if there(i) { left[i] } else { 0 }));
                }
                row => {
                    m["state"] = json!(WAITING);
                    let waits = row.filter(|r| !r.running);
                    m["queue"] = json!(waits.map_or([0, 0, 0], |r| of(&r.queue)));
                }
            }
        }
    }

    fn row<'a>(&self, p: &'a Profile, mid: i64) -> &'a Value {
        &p.d["sc"]["matches"][format!("{}_{mid}", int(&self.shown_band(p)["map"]))]
    }

    /// The window while the event is over.
    pub fn closed() -> Msg {
        let f = json!({"minLevel": 0, "maxLevel": 0, "minPlayersPerTeam": 0, "queuedForMatch": -1, "overviewModules": []});
        ("SectorControlMatchOverviewCommand".to_string(), f)
    }

    /// `overview`: the lobby.
    pub fn overview(&self, p: &Profile, own: Option<Own>) -> Msg {
        let b = self.shown_band(p);
        let at = side(company(p));
        let all = int(&self.d["tickets"]);
        let row = |mid: i64| {
            let m = self.row(p, mid);
            let state = int(&m["state"]);
            let running = state == RUNNING;
            let (state, players, tickets, waiting) = match own.filter(|o| o.mid == mid) {
                Some(o) if o.running => (RUNNING, o.players[at], o.tickets[at], 0),
                Some(o) => (state, o.players[at], all, o.players.iter().sum()),
                None if running => (state, int(&m["players"][at]), int(&m["tickets"][at]), 0),
                None => {
                    let queue = three(&m["queue"]);
                    (state, queue[at], all, queue.iter().sum())
                }
            };
            json!({
                "_": "SectorControlMatchOverviewModule", "matchId": mid, "matchState": state, "playersOfOwnFaction": players,
                "maxPlayerPerFaction": self.d["team_max"], "remainingTickets": tickets, "totalTickets": all, "playersInQueue": waiting,
            })
        };
        let queued = own.filter(|o| !o.running).map_or(-1, |o| o.mid);
        let f = json!({
            "minLevel": b["min_level"], "maxLevel": b["max_level"], "minPlayersPerTeam": self.d["team_min"], "queuedForMatch": queued,
            "overviewModules": (1..=self.matches()).map(row).collect::<Vec<_>>(),
        });
        ("SectorControlMatchOverviewCommand".to_string(), f)
    }

    /// `detail`: `None` for an unknown match.
    pub fn detail(&self, p: &Profile, own: Option<Own>, mid: i64, now: f64) -> Option<Msg> {
        if !(1..=self.matches()).contains(&mid) {
            return None;
        }
        let all = int(&self.d["tickets"]);
        let m = self.row(p, mid);
        let (tickets, players, sec) = match own.filter(|o| o.mid == mid) {
            Some(o) if o.running => (o.tickets, o.players, o.for_sec),
            Some(o) => ([all; 3], o.players, 0),
            None if int(&m["state"]) == RUNNING => {
                let sec = (now - num(&m["start"])) as i64;
                (three(&m["tickets"]), three(&m["players"]), sec.max(0))
            }
            None => ([all; 3], three(&m["queue"]), 0),
        };
        let each = |f: &dyn Fn(usize, i64) -> Value| -> Vec<Value> {
            let all = COMPANIES.iter().enumerate();
            all.map(|(i, c)| f(i, *c)).collect()
        };
        let counts = |i: usize, c: i64| json!({"_": "SectorControlTicketCountCommand", "faction": faction(c), "ticketCount": tickets[i], "maxTickets": all});
        let pilots = |i: usize, c: i64| json!({"_": "SectorControlPlayerCountModule", "faction": faction(c), "playerCount": players[i], "maxPlayers": self.d["team_max"]});
        let f = json!({"matchId": mid, "runningTimeInSecs": sec, "ticketCounts": each(&counts), "playerCounts": each(&pilots)});
        Some(("SectorControlMatchDetailCommand".to_string(), f))
    }

    /// `join`: the standby of a match, or why not; `Queue.taken`: the bots play it already.
    pub fn join(&self, p: &Profile, mid: i64, now: f64) -> Entry {
        let error = |kind: i64| {
            let f = json!({"errorType": kind});
            Entry::Refused(("SectorControlErrorCommand".to_string(), f))
        };
        let Some(band) = self.band(p) else {
            return error(ERR_LEVEL);
        };
        if !(1..=self.matches()).contains(&mid) {
            return Entry::Nothing;
        }
        let m = self.row(p, mid);
        let tickets = three(&m["tickets"]);
        let running = int(&m["state"]) == RUNNING;
        if running && tickets[side(company(p))] <= 0 {
            return error(ERR_NO_TICKETS);
        }
        let start = num(&m["start"]);
        Entry::Queue(Box::new(Queue {
            mid,
            map: int(&band["map"]),
            teams: Default::default(),
            taken: running.then_some(Taken { tickets, start }),
            since: now,
            next: now,
            draft: None,
        }))
    }

    /// The bots of that match come into the pilot's: those that play it, or those on standby.
    pub fn welcome(&self, q: &mut Queue, own: i64, pilots: Vec<Pilot>, now: f64) {
        q.teams = Default::default();
        for b in pilots {
            let room = self.room(b.company, own);
            let lost = q.taken.is_some_and(|t| t.tickets[side(b.company)] <= 0);
            let team = &mut q.teams[side(b.company)];
            if team.len() < room && !lost {
                team.push(b);
            }
        }
        if q.taken.is_some() {
            // nobody to fight: a standby like any other
            let foes = COMPANIES
                .iter()
                .any(|c| *c != own && !q.teams[side(*c)].is_empty());
            if foes {
                q.draft = Some(now);
            } else {
                q.taken = None;
                q.teams = Default::default();
            }
        }
    }

    fn room(&self, c: i64, own: i64) -> usize {
        int(&self.d["team_target"]) as usize - usize::from(c == own)
    }

    pub fn fill(&self, q: &mut Queue, p: &Profile, rng: &mut Random, now: f64) -> Fill {
        if q.draft.is_some() {
            return Fill::Nothing;
        }
        if self.band(p).is_none_or(|b| int(&b["map"]) != q.map) {
            return Fill::Out;
        }
        if now < q.next {
            return Fill::Nothing;
        }
        let every = &self.d["queue_fill_sec"];
        q.next = now + rng.uniform(num(&every[0]), num(&every[1]));
        let own = company(p);
        let short = |c: &i64| q.teams[side(*c)].len() < self.room(*c, own);
        Fill::Need(COMPANIES.into_iter().filter(short).collect())
    }

    /// With two companies ready the confirmation window opens -> its message, and each company's pilots.
    pub fn ready(&self, q: &mut Queue, own: i64, now: f64) -> Option<(Msg, String)> {
        let size = q.as_own(own).players;
        let (least, most) = (int(&self.d["team_min"]), int(&self.d["team_target"]));
        let there = size.iter().filter(|n| **n >= least).count();
        let full = size.iter().all(|n| *n >= most);
        let waited = now - q.since >= self.sec("fill_wait_sec");
        if size[side(own)] < least || there < 2 || !(full || waited) {
            return None;
        }
        q.draft = Some(now);
        let text = format!("{{1: {}, 2: {}, 3: {}}}", size[0], size[1], size[2]);
        Some((self.confirmation(), text))
    }

    pub fn confirmation(&self) -> Msg {
        let f = json!({"seconds": self.d["draft_sec"]});
        ("SectorControlDraftConfirmationCommand".to_string(), f)
    }
}

// ---------------------------------------------------------------- the match
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    pub name: String,
    pub company: i64,
    pub kills: i64,
    pub deaths: i64,
    /// A bot's ship comes back at this moment.
    pub respawn: f64,
}

/// What happens to a control point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Action {
    #[default]
    None = 0,
    Capturing = 1,
    Neutralizing = 2,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sector {
    pub id: String,
    pub at: (f64, f64),
    /// The company that captured it; 0: neutral.
    pub owner: i64,
    /// Whose progress it is.
    pub gains: i64,
    pub progress: f64,
    pub action: Action,
    pub invaders: Vec<i64>,
}

/// What the session does after a step of the clock.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// A text of the client, with its replacements.
    Say(String),
    Log(String),
    Msgs(Vec<Msg>),
    /// The start area repairs the pilot's hull.
    Repair(f64),
    /// The match is over; `true`: the pilot's company won.
    Over(bool),
}

/// A pilot who counts at the control points.
#[derive(Clone, Copy, Debug)]
pub struct Unit {
    pub company: i64,
    pub at: (f64, f64),
}

/// The pilot at a step: where its ship is.
#[derive(Clone, Copy, Debug)]
pub struct Hero {
    pub at: (f64, f64),
    pub dead: bool,
    pub hidden: bool,
}

/// What the winners get for their kills.
#[derive(Clone, Debug, PartialEq)]
pub struct Prize {
    pub percent: i64,
    pub ep: i64,
    pub honor: i64,
    pub text: String,
    pub log: String,
}

pub struct Match {
    pub mid: i64,
    pub map: i64,
    pub own: i64,
    pub hero: i64,
    pub player: Score,
    pub bots: Vec<(i64, Score)>,
    /// Those that are logged in; the bots' task keeps it.
    pub online: HashSet<i64>,
    pub companies: Vec<i64>,
    pub tickets: [f64; 3],
    /// The companies without tickets.
    pub out: BTreeSet<i64>,
    pub sectors: Vec<Sector>,
    pub begin: Option<f64>,
    pub attack_at: f64,
    pub started_at: f64,
    pub over: bool,
    pub winner: Option<i64>,
    /// The way back was not taken in time.
    pub removed: bool,
    /// The client's map is loaded.
    pub ready: bool,
    before: (i64, i64),
    /// When the pilot was destroyed; `None` once it is back.
    fell: Option<f64>,
    fast: bool,
    said: BTreeSet<i64>,
    warned: BTreeSet<i64>,
    shown: HashMap<String, (i64, i64, Action, Vec<i64>)>,
    capturing: Option<String>,
    next_step: f64,
    news: Vec<Step>,
    rules: Value,
}

impl Match {
    pub fn new(rules: &SectorControl, p: &Profile, q: &Queue) -> Match {
        let own = company(p);
        let companies: Vec<i64> = COMPANIES
            .into_iter()
            .filter(|c| *c == own || !q.teams[side(*c)].is_empty())
            .collect();
        let score = |name: &str, company: i64| Score {
            name: name.to_string(),
            company,
            ..Score::default()
        };
        let bots = q.teams.iter().flatten();
        let bots: Vec<_> = bots.map(|b| (b.uid, score(&b.name, b.company))).collect();
        let all = int(&rules.d["tickets"]);
        let tickets = q.taken.map_or([all; 3], |t| t.tickets);
        let points = rules.d["sectors"].as_array().into_iter().flatten();
        let sectors = points.enumerate().map(|(i, at)| Sector {
            id: format!("sc_sector_{}", i + 1),
            at: (num(&at[0]), num(&at[1])),
            ..Sector::default()
        });
        Match {
            mid: q.mid,
            map: q.map,
            own,
            hero: p.user_id().unwrap_or(0),
            player: score(p.d["pilot"]["userName"].as_str().unwrap_or(""), own),
            online: bots.iter().map(|b| b.0).collect(),
            bots,
            out: companies
                .iter()
                .copied()
                .filter(|c| tickets[side(*c)] <= 0)
                .collect(),
            companies,
            tickets: tickets.map(|t| t as f64),
            sectors: sectors.collect(),
            begin: None,
            attack_at: 0.0,
            started_at: q.taken.map_or(0.0, |t| t.start),
            over: false,
            winner: None,
            removed: false,
            ready: false,
            before: (int(&p.d["pilot"]["ep"]), int(&p.d["pilot"]["honourPoints"])),
            fell: None,
            fast: false,
            said: BTreeSet::new(),
            warned: BTreeSet::new(),
            shown: HashMap::new(),
            capturing: None,
            next_step: 0.0,
            news: Vec::new(),
            rules: rules.d.clone(),
        }
    }

    pub fn rule(&self, key: &str) -> f64 {
        num(&self.rules[key])
    }

    pub fn spawn(&self, company: i64) -> (f64, f64) {
        let at = &self.rules["homes"][company.to_string()];
        (num(&at[0]), num(&at[1]))
    }

    pub fn scattered(&self, company: i64, scatter: Option<f64>, rng: &mut Random) -> (f64, f64) {
        let (x, y) = self.spawn(company);
        let far = scatter.unwrap_or_else(|| self.rule("spawn_scatter"));
        let (a, d) = (rng.uniform(0.0, TAU), rng.uniform(0.0, far));
        ((x + a.cos() * d).trunc(), (y + a.sin() * d).trunc())
    }

    /// The pilot is on the map: the countdown begins.
    pub fn arrive(&mut self, now: f64) {
        if self.begin.is_none() {
            self.begin = Some(now);
            if self.started_at == 0.0 {
                self.started_at = now;
            }
            self.attack_at = now + self.rule("start_sec");
        }
    }

    /// `enter_msgs`: the start areas, the control points, the doors.
    pub fn places(&self) -> Vec<Msg> {
        let mut out = Vec::new();
        for c in &self.companies {
            let id = format!("sc_home_{c}");
            let r = self.rule("home_radius");
            out.push(poi(&id, HOME_ZONE, self.spawn(*c), r, None));
        }
        for s in &self.sectors {
            let more = json!({
                "captureProgress": s.progress as i64, "timeTillUnlock": 0, "progressOwner": faction(s.gains),
                "captureThreshold": self.rules["capture_threshold"], "captured": s.owner != 0,
            });
            let r = self.rule("sector_radius");
            out.push(poi(&s.id, SECTOR_ZONE, s.at, r, Some(more)));
        }
        for c in &self.companies {
            let (x, y) = self.spawn(*c);
            let at = (x as i64, y as i64);
            out.push(asset_cmd(ASSET_BASE + 1000 + c, EXIT_POINT, at, "", *c));
        }
        out
    }

    /// The client cleared its map: the capture bar comes again.
    pub fn again(&mut self) -> Vec<Msg> {
        self.capturing = None;
        self.places()
    }

    fn team(&self, c: i64) -> i64 {
        let bots = self.bots.iter();
        let there = bots.filter(|(u, s)| s.company == c && self.online.contains(u));
        there.count() as i64 + i64::from(c == self.own && !self.removed)
    }

    pub fn as_own(&self, now: f64) -> Own {
        Own {
            mid: self.mid,
            running: true,
            players: COMPANIES.map(|c| self.team(c)),
            tickets: COMPANIES.map(|c| {
                let there = self.companies.contains(&c);
                if there {
                    self.tickets[side(c)] as i64
                } else {
                    0
                }
            }),
            for_sec: self.begin.map_or(0, |b| (now - b) as i64),
        }
    }

    // ------------------------------------------------------------ the bots' side
    pub fn bot(&self, uid: i64) -> Option<&Score> {
        self.bots.iter().find(|b| b.0 == uid).map(|b| &b.1)
    }

    /// The bots that should have a ship on the map now.
    pub fn roster(&self, now: f64) -> Vec<i64> {
        if self.over || self.begin.is_none() {
            return Vec::new();
        }
        let here = self.bots.iter();
        here.filter(|(u, s)| {
            !self.out.contains(&s.company) && now >= s.respawn && self.online.contains(u)
        })
        .map(|b| b.0)
        .collect()
    }

    /// How long nobody can hurt a bot's new ship: the countdown, or as after a repair on the spot (`spot` seconds).
    pub fn protection(&self, uid: i64, spot: f64, now: f64) -> f64 {
        if now < self.attack_at {
            return self.attack_at - now;
        }
        let fell = self.bot(uid).is_some_and(|s| s.deaths > 0);
        if fell { spot } else { 0.0 }
    }

    fn score(&mut self, uid: i64) -> Option<&mut Score> {
        if uid == self.hero {
            return Some(&mut self.player);
        }
        let found = self.bots.iter_mut().find(|b| b.0 == uid);
        found.map(|b| &mut b.1)
    }

    fn kill(&mut self, by: Option<i64>, victim: i64) {
        let Some(v) = self.score(victim) else { return };
        v.deaths += 1;
        let c = v.company;
        if !self.out.contains(&c) {
            self.tickets[side(c)] -= 1.0;
        }
        let killer = by.filter(|k| *k != victim).and_then(|k| self.score(k));
        if let Some(k) = killer.filter(|k| k.company != c) {
            k.kills += 1;
        }
    }

    /// `bot_died`: a ticket less, and back at its start area after a few seconds.
    pub fn bot_fell(&mut self, uid: i64, by: Option<i64>, rng: &mut Random, now: f64) {
        if self.over || self.bot(uid).is_none() {
            return;
        }
        self.kill(by, uid);
        let every = &self.rules["bot_respawn_sec"];
        let back = now + rng.uniform(num(&every[0]), num(&every[1]));
        if let Some(s) = self.score(uid) {
            s.respawn = back;
        }
        self.check_tickets();
    }

    // ------------------------------------------------------------ the pilot's side
    pub fn hero_fell(&mut self, by: Option<i64>, now: f64) {
        self.kill(by, self.hero);
        self.fell = Some(now);
        self.check_tickets();
    }

    /// The seconds left to take the free respawn.
    pub fn repair_left(&self, now: f64) -> f64 {
        self.rule("respawn_sec") - self.fell.map_or(0.0, |t| now - t)
    }

    pub fn can_repair(&self, now: f64) -> bool {
        self.fell.is_some() && !self.over && !self.removed && self.repair_left(now) > -0.5
    }

    /// The offer of the death screen.
    pub fn offers_repair(&self, now: f64) -> bool {
        self.can_repair(now) && !self.out.contains(&self.own) && self.repair_left(now) > 0.0
    }

    /// `repair`: the pilot is back.
    pub fn repaired(&mut self) {
        self.fell = None;
    }

    /// The pilot did not come back in time: out of the match -> once.
    pub fn too_late(&mut self, now: f64) -> bool {
        let late =
            self.fell.is_some() && !self.over && !self.removed && self.repair_left(now) <= -0.3;
        self.removed |= late;
        late
    }

    /// The countdown: outside of the start area is radiation.
    pub fn safe(&self, at: (f64, f64), now: f64) -> bool {
        if self.begin.is_none() || now >= self.attack_at {
            return true;
        }
        self.at_home(self.own, at)
    }

    pub fn at_home(&self, c: i64, at: (f64, f64)) -> bool {
        let home = self.spawn(c);
        (at.0 - home.0).hypot(at.1 - home.1) <= self.rule("home_radius")
    }

    /// The control points of each company still in the match.
    pub fn held(&self) -> Vec<(i64, i64)> {
        let live = self.companies.iter().filter(|c| !self.out.contains(c));
        let of = |c: i64| self.sectors.iter().filter(|s| s.owner == c).count() as i64;
        live.map(|c| (*c, of(*c))).collect()
    }

    /// `underdog`: the damage bonus of a company behind.
    pub fn underdog(&self, c: i64) -> f64 {
        let held = self.held();
        let own = held.iter().find(|h| h.0 == c).map_or(0, |h| h.1);
        let top = held.iter().filter(|h| h.0 != c).map(|h| h.1).max();
        let (top, steps) = (top.unwrap_or(0), &self.rules["underdog"]);
        if top >= int(&self.rules["sectors_count"]) {
            return num(&steps[2]);
        }
        match top - own {
            3.. => num(&steps[1]),
            2 => num(&steps[0]),
            _ => 0.0,
        }
    }

    /// `hud_msgs`: the window, and the control points that changed; `full`: all of them.
    pub fn hud(&mut self, full: bool) -> Vec<Msg> {
        let each = |f: &dyn Fn(i64) -> Value| -> Vec<Value> {
            self.companies.iter().map(|c| f(*c)).collect()
        };
        let bonus = |c: i64| {
            json!({"_": "SectorControlBonusCommand", "faction": faction(c), "bonusFactor": self.underdog(c),
                   "bonusType": {"_": "BoostedAttributeTypeModule", "typeValue": DAMAGE}})
        };
        let tickets = |c: i64| {
            json!({"_": "SectorControlTicketCountCommand", "faction": faction(c), "maxTickets": self.rules["tickets"],
                   "ticketCount": (self.tickets[side(c)].ceil() as i64).max(0)})
        };
        let pilots = |c: i64| {
            json!({"_": "SectorControlPlayerCountModule", "faction": faction(c), "maxPlayers": self.rules["team_max"],
                   "playerCount": if self.out.contains(&c) { 0 } else { self.team(c) }})
        };
        let state = json!({"bonusInformation": each(&bonus), "ticketCounts": each(&tickets), "playerCounts": each(&pilots)});
        let mut out = vec![("SectorControlMatchStateInfoCommand".to_string(), state)];
        for s in &self.sectors {
            let now = (s.progress as i64, s.gains, s.action, s.invaders.clone());
            if !full && self.shown.get(&s.id) == Some(&now) {
                continue;
            }
            let f = json!({
                "sectorId": s.id, "captureProgress": now.0, "timeTillUnlock": 0, "progressOwner": faction(s.gains),
                "invaders": s.invaders.iter().map(|c| faction(*c)).collect::<Vec<_>>(), "actionType": s.action as i64,
            });
            out.push(("SectorControlSectorStateCommand".to_string(), f));
            self.shown.insert(s.id.clone(), now);
        }
        out
    }

    /// Its step of each second is due: it needs the ships' places.
    pub fn due(&self, now: f64) -> bool {
        self.begin.is_some() && !self.over && now >= self.next_step
    }

    /// The clock; `units`: the bots' ships that are not cloaked.
    pub fn tick(&mut self, now: f64, hero: Hero, units: &[Unit]) -> Vec<Step> {
        if self.begin.is_none() || self.over {
            return std::mem::take(&mut self.news);
        }
        if now < self.attack_at {
            let left = (self.attack_at - now).ceil() as i64;
            if matches!(left, 30 | 20 | 10 | 5 | 3) && self.said.insert(left) {
                self.say(format!("msg_sectorcontrol_countdown|%SECONDS%|{left}"));
            }
        } else if self.said.insert(0) {
            self.say("msg_sectorcontrol_match_start".to_string());
        }
        if now >= self.next_step {
            let dt = if self.next_step == 0.0 {
                1.0
            } else {
                (now - self.next_step + 1.0).min(3.0)
            };
            self.next_step = now + 1.0;
            if now >= self.attack_at {
                self.step(now, dt, hero, units);
            }
            if !hero.dead && self.at_home(self.own, hero.at) {
                let hp = self.rule("home_repair") * dt;
                self.news.push(Step::Repair(hp));
            }
            if self.ready {
                let hud = self.hud(false);
                self.news.push(Step::Msgs(hud));
            }
            self.participation(hero);
        }
        std::mem::take(&mut self.news)
    }

    fn say(&mut self, text: String) {
        self.news.push(Step::Say(text));
    }

    /// The control points and the tickets.
    fn step(&mut self, now: f64, dt: f64, hero: Hero, units: &[Unit]) {
        let (radius, whole) = (self.rule("sector_radius"), self.rule("capture_threshold"));
        let counts = !hero.dead && !self.removed && !hero.hidden;
        let own = counts.then_some(Unit {
            company: self.own,
            at: hero.at,
        });
        let units: Vec<Unit> = own.into_iter().chain(units.iter().copied()).collect();
        let mut sectors = std::mem::take(&mut self.sectors);
        for s in &mut sectors {
            let inside = |u: &&Unit| (u.at.0 - s.at.0).hypot(u.at.1 - s.at.1) <= radius;
            let mut n = [0i64; 3];
            for u in units.iter().filter(inside) {
                n[side(u.company)] += 1;
            }
            let there = |c: &i64| n[side(*c)] > 0 && *c != s.owner;
            s.invaders = COMPANIES.into_iter().filter(there).collect();
            let holder = if s.owner == 0 { 0 } else { n[side(s.owner)] };
            let mut rivals: Vec<(i64, i64)> = COMPANIES
                .into_iter()
                .filter(|c| *c != s.owner)
                .map(|c| (n[side(c)], c))
                .collect();
            rivals.sort_by(|a, b| b.cmp(a));
            let (top, by) = rivals[0];
            let tie = rivals[1].0 == top;
            if top > 0 && top > holder && !tie {
                let speed = self.capture_speed(top - holder) * dt;
                if s.progress > 0.0 && s.gains != by {
                    // first back to neutral
                    s.progress = (s.progress - speed).max(0.0);
                    s.action = Action::Neutralizing;
                    if s.progress <= 0.0 {
                        if s.owner != 0 {
                            let line = format!("   SC: {} neutralized by {}", s.id, name(by));
                            self.news.push(Step::Log(line));
                        }
                        (s.owner, s.gains) = (0, by);
                    }
                } else {
                    s.gains = by;
                    s.progress = (s.progress + speed).min(whole);
                    s.action = Action::Capturing;
                    if s.progress >= whole && s.owner != by {
                        s.owner = by;
                        let line = format!("   SC: {} captured by {}", s.id, name(by));
                        self.news.push(Step::Log(line));
                    }
                }
            } else if s.owner != 0 && holder >= top || top == 0 {
                // nobody pushes: back to the holder, or to neutral
                let back = self.capture_speed(1) * dt;
                if s.owner != 0 && s.progress < whole {
                    s.gains = s.owner;
                    s.progress = (s.progress + back).min(whole);
                    s.action = Action::Capturing;
                } else if s.owner == 0 && s.progress > 0.0 {
                    s.progress = (s.progress - back).max(0.0);
                    s.action = Action::Neutralizing;
                    if s.progress <= 0.0 {
                        s.gains = 0;
                    }
                } else {
                    s.action = Action::None;
                }
            } else {
                s.action = Action::None;
            }
        }
        self.sectors = sectors;
        let late = now - self.started_at >= self.rule("late_sec");
        let factor = if late { self.rule("late_factor") } else { 1.0 };
        if late && !self.fast {
            self.fast = true;
            let text = "msg_sectorcontrol_ticket_bleed_acceleration|%FACTOR%|";
            self.say(format!("{text}{factor}"));
        }
        for (c, extra) in bleed(&self.held()) {
            let rate = self.rule("bleed_base") + self.rule("bleed_point") * extra as f64;
            self.tickets[side(c)] -= rate * factor * dt;
        }
        self.check_tickets();
    }

    /// Progress per second with `n` more pilots than the other side: each one shortens the capture.
    fn capture_speed(&self, n: i64) -> f64 {
        let n = (n as f64).min(self.rule("capture_max_pilots"));
        let sec = self.rule("capture_sec") - (n - 1.0) * self.rule("capture_step_sec");
        self.rule("capture_threshold") / sec.max(1.0)
    }

    fn check_tickets(&mut self) {
        if self.over {
            return;
        }
        let (mine, all) = (self.tickets[side(self.own)], self.rule("tickets"));
        for percent in [25, 10] {
            if mine > 0.0 && mine <= all * percent as f64 / 100.0 && self.warned.insert(percent) {
                let text = "msg_sectorcontrol_ticket_warning|%PERCENTAGE%|";
                self.say(format!("{text}{percent}"));
            }
        }
        for c in self.companies.clone() {
            if self.out.contains(&c) || self.tickets[side(c)] > 0.0 {
                continue;
            }
            self.out.insert(c);
            self.tickets[side(c)] = 0.0;
            self.say(format!("msg_sectorcontrol_team_lost|%COMPANY%|{}", name(c)));
            self.news
                .push(Step::Log(format!("   SC: {} is out", name(c))));
            for s in &mut self.sectors {
                if s.owner == c || s.gains == c {
                    (s.owner, s.gains, s.progress, s.action) = (0, 0, 0.0, Action::None);
                }
            }
            if c == self.own {
                let left = self.left();
                let winner = left.first().copied().filter(|_| left.len() == 1);
                return self.end(false, winner);
            }
        }
        let left = self.left();
        if left.len() <= 1 {
            self.end(left == [self.own], left.first().copied());
        }
    }

    fn left(&self) -> Vec<i64> {
        let live = self.companies.iter().copied();
        live.filter(|c| !self.out.contains(c)).collect()
    }

    fn end(&mut self, won: bool, winner: Option<i64>) {
        self.over = true;
        self.winner = winner;
        self.news.push(Step::Over(won && !self.removed));
    }

    /// The capture bar follows the control point the pilot is in.
    fn participation(&mut self, hero: Hero) {
        let r = self.rule("sector_radius");
        let inside = |s: &&Sector| (hero.at.0 - s.at.0).hypot(hero.at.1 - s.at.1) <= r;
        let at = self.sectors.iter().find(inside).filter(|_| !hero.dead);
        let at = at.map(|s| s.id.clone());
        if at == self.capturing {
            return;
        }
        let msg = |id: &String, on: bool| {
            let f = json!({"sectorId": id, "capturing": on});
            ("SectorControlCaptureParticipationCommand".to_string(), f)
        };
        let old = self.capturing.iter().map(|s| msg(s, false));
        let msgs = old.chain(at.iter().map(|s| msg(s, true))).collect();
        self.news.push(Step::Msgs(msgs));
        self.capturing = at;
    }

    /// The winners' bonus: a share of what they earned in the match, by their kills.
    pub fn prize(&self, p: &Profile) -> Prize {
        let (k, d) = (self.player.kills, self.player.deaths);
        let r = |key: &str| int(&self.rules[key]);
        let percent = r("bonus_max_percent").min(r("bonus_percent_per_kill") * k);
        let earned = |key: &str, before: i64| (int(&p.d["pilot"][key]) - before).max(0);
        let share = |n: i64| ((n * percent) as f64 / 100.0) as i64;
        let ep = share(earned("ep", self.before.0));
        let honor = share(earned("honourPoints", self.before.1));
        let ratio = if d != 0 {
            format!("{:.2}", k as f64 / d as f64)
        } else {
            k.to_string()
        };
        Prize {
            percent,
            ep,
            honor,
            text: format!(
                "msg_sectorcontrol_kill_statistics|%KILLS%|{k}|%PERCENTAGE%|{percent}|%DEATHS%|{d}|%KILL_DEATH_RATIO%|{ratio}"
            ),
            log: format!("   SC: won ({k} kills, +{percent}% EP {ep} Honor {honor})"),
        }
    }

    /// `close`: the pilot left; the company with the most tickets counts as the winner.
    pub fn close(&mut self) {
        if self.over {
            return;
        }
        self.over = true;
        let mut left: Vec<(f64, i64)> = self
            .left()
            .into_iter()
            .map(|c| (self.tickets[side(c)], c))
            .collect();
        left.sort_by(|a, b| b.0.total_cmp(&a.0));
        self.winner = match left[..] {
            [] => None,
            [a] => Some(a.1),
            [a, b, ..] => (a.0 > b.0).then_some(a.1),
        };
    }
}

/// How near a station's action is offered.
pub const NEAR: f64 = deathmatch::NEAR;
