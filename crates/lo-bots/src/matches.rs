//! The team matches the bots play among themselves (`bot/modes.py`): Team Deathmatch and Sector Control, with the player's brackets, sides,
//! end rules and rewards. A pilot waits in a queue while it hunts; a match is played out when it starts, its pilots stay on its map until the
//! end. The matches of the players, which draft bots, are in `drafts.rs`.

use crate::bot::{Bot, Gain};
use crate::catalog::{Catalog, home, roamed};
use crate::crowd::Crowd;
use crate::gear::list;
use crate::goals::{Goal, Queue};
use crate::number;
use crate::personality::Emotion;
use crate::playstyle::Activity;
use lo_core::pyrandom::Random;
use lo_save::truthy;
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Team {
    Deathmatch,
    Sector,
}

/// A match: its mode, the map of its bracket, its number.
pub type LobbyKey = (Team, i64, i64);

const PAIRS: [&[i64]; 3] = [&[1, 2], &[2, 3], &[1, 3]];
/// How long a pilot waits in a queue that does not move, at least after it grew, and in all.
const QUEUE_SEC: (f64, f64) = (360.0, 900.0);
const QUEUE_GROW_SEC: f64 = 300.0;
const QUEUE_MAX_SEC: f64 = 2400.0;
/// What draws a pilot to a queue: each one waiting, a start that is near, a friend.
const PER_PILOT: f64 = 0.12;
const NEAR: f64 = 1.5;
const PER_FRIEND: f64 = 0.5;
const TASTE: f64 = 0.4;
/// The call of a forming queue to its company.
const CALL_SEC: f64 = 60.0;
const CALL_CHANCE: f64 = 0.35;
const CALL_FRIEND: f64 = 0.35;
const CALL_PAY: f64 = 0.7;
/// Points a second and side; control points a company can be behind; kills a second and pilot.
const DEATHMATCH_RATE: (f64, f64) = (0.03, 0.10);
const SECTOR_POINTS: f64 = 4.0;
const SECTOR_KILLS: f64 = 0.004;

impl Team {
    const ALL: [Team; 2] = [Team::Deathmatch, Team::Sector];

    pub fn name(self) -> &'static str {
        match self {
            Team::Deathmatch => "tdm",
            Team::Sector => "sc",
        }
    }

    fn event(self) -> &'static str {
        match self {
            Team::Deathmatch => "team_deathmatch",
            Team::Sector => "sector_control",
        }
    }

    pub(crate) fn data(self, c: &Catalog) -> &Value {
        &c.extra[self.event()]
    }

    /// The bracket of a level.
    fn bracket(self, c: &Catalog, level: i64) -> Option<&Value> {
        let mut all = list(&self.data(c)["brackets"]).iter();
        all.find(|b| {
            b["min_level"].as_i64().is_some_and(|l| l <= level)
                && b["max_level"].as_i64().is_some_and(|l| level <= l)
        })
    }

    fn sides(self, number: i64) -> &'static [i64] {
        match self {
            Team::Deathmatch => PAIRS[(number - 1).clamp(0, 2) as usize],
            Team::Sector => &[1, 2, 3],
        }
    }

    fn matches(self, c: &Catalog) -> i64 {
        match self {
            Team::Deathmatch => 3,
            Team::Sector => self.data(c)["matches"].as_i64().unwrap_or(2),
        }
    }

    /// The pilots of a full side.
    fn room(self, c: &Catalog) -> usize {
        let d = self.data(c);
        let most = match self {
            Team::Deathmatch => &d["team_max"],
            Team::Sector => d.get("team_target").unwrap_or(&d["team_max"]),
        };
        most.as_u64().unwrap_or(8) as usize
    }

    fn least(self, c: &Catalog) -> usize {
        self.data(c)["team_min"].as_u64().unwrap_or(3) as usize
    }
}

/// `[mode, map, number]`, in a record.
fn key_value(k: &LobbyKey) -> Value {
    json!([k.0.name(), k.1, k.2])
}

/// How a match was played.
#[derive(Clone, Debug, Default)]
pub struct Played {
    pub sec: f64,
    pub winner: Option<i64>,
    /// The points, or the tickets left, by company.
    pub score: Vec<(i64, i64)>,
    /// Pilot -> kills, deaths.
    pub count: HashMap<usize, (i64, i64)>,
    /// Pilot -> whom it destroyed.
    pub victims: HashMap<usize, Vec<usize>>,
}

#[derive(Clone, Debug)]
pub struct Running {
    pub start: f64,
    pub end: f64,
    pub result: Played,
}

/// A queue, then its match.
#[derive(Clone, Debug, Default)]
pub struct Lobby {
    /// Company -> its pilots.
    pub teams: Vec<(i64, Vec<usize>)>,
    ready: Option<f64>,
    joins: usize,
    called: f64,
    pub running: Option<Running>,
}

impl Lobby {
    fn team(&self, company: i64) -> &[usize] {
        let own = self.teams.iter().find(|t| t.0 == company);
        own.map_or(&[], |t| t.1.as_slice())
    }

    fn team_mut(&mut self, company: i64) -> Option<&mut Vec<usize>> {
        let own = self.teams.iter_mut().find(|t| t.0 == company);
        own.map(|t| &mut t.1)
    }

    fn waiting(&self) -> impl Iterator<Item = usize> {
        self.teams.iter().flat_map(|t| &t.1).copied()
    }
}

/// One of the items by weight.
fn pick(weights: &[f64], r: &mut Random) -> usize {
    let mut x = r.random() * weights.iter().sum::<f64>();
    let mut i = 0;
    while i + 1 < weights.len() && x >= weights[i] {
        x -= weights[i];
        i += 1;
    }
    i
}

impl Crowd {
    pub fn lobby(&self, key: &LobbyKey) -> Option<&Lobby> {
        self.lobbies.iter().find(|l| l.0 == *key).map(|l| &l.1)
    }

    fn lobby_mut(&mut self, key: &LobbyKey) -> Option<&mut Lobby> {
        let own = self.lobbies.iter_mut().find(|l| l.0 == *key);
        own.map(|l| &mut l.1)
    }

    /// The team modes open now for its level.
    pub(crate) fn open_matches(&self, i: usize, now: f64) -> Vec<Team> {
        let c = &self.pack.catalog;
        let level = self.bots[i].level();
        let open = |t: &Team| {
            !list(&t.data(c)["brackets"]).is_empty()
                && c.calendar.is_active(t.event(), now)
                && t.bracket(c, level).is_some()
        };
        Team::ALL.into_iter().filter(open).collect()
    }

    /// Its friends and clan mates among some pilots.
    fn mates(&self, i: usize, others: impl Iterator<Item = usize>) -> usize {
        let b = &self.bots[i];
        let friends = list(&b.k["friends"]);
        let knows = |name: &str| {
            let mut all = friends.iter().filter_map(Value::as_str);
            all.any(|f| f.to_lowercase() == name.to_lowercase())
        };
        others
            .filter(|o| *o != i)
            .filter(|o| knows(self.bots[*o].name()) || b.same_clan(&self.bots[*o]))
            .count()
    }

    /// How much the queue draws it, with the number of pilots of each side once it is in.
    fn appeal(&self, i: usize, team: Team, lobby: Option<&Lobby>, size: &[usize]) -> f64 {
        let Some(lobby) = lobby else { return 0.0 };
        let need = team.least(&self.pack.catalog);
        let mut sizes: Vec<usize> = size.iter().map(|n| (*n).min(need)).collect();
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        let ready = sizes.iter().take(2).sum::<usize>() as f64 / (2.0 * need as f64);
        let mates = self.mates(i, lobby.waiting());
        PER_PILOT * lobby.waiting().count().min(10) as f64
            + NEAR * ready.powi(2)
            + PER_FRIEND * mates.min(2) as f64
    }

    /// The queues that take it, with what draws it to them.
    fn queues(&self, i: usize, modes: &[Team]) -> Vec<(LobbyKey, f64)> {
        let c = &self.pack.catalog;
        let (level, company) = (self.bots[i].level(), self.bots[i].company());
        let mut out = Vec::new();
        for team in modes {
            let Some(bracket) = team.bracket(c, level) else {
                continue;
            };
            let map = bracket["map"].as_i64().unwrap_or(0);
            for n in 1..=team.matches(c) {
                let sides = team.sides(n);
                if !sides.contains(&company) {
                    continue;
                }
                let key = (*team, map, n);
                let lobby = self.lobby(&key);
                let has = |c: i64| lobby.map_or(0, |l| l.team(c).len());
                if lobby.is_some_and(|l| l.running.is_some()) || has(company) >= team.room(c) {
                    continue;
                }
                let size: Vec<usize> = sides
                    .iter()
                    .map(|s| has(*s) + usize::from(*s == company))
                    .collect();
                out.push((key, self.appeal(i, *team, lobby, &size)));
            }
        }
        out
    }

    /// The team matches played in the last hour.
    pub(crate) fn recent_matches(&self, i: usize, now: f64) -> f64 {
        let all = list(&self.bots[i].k["matches"]).iter();
        all.filter(|m| now - number(&m["t"]) < 3600.0).count() as f64
    }

    pub(crate) fn queue_points(&self, i: usize, now: f64) -> f64 {
        let b = &self.bots[i];
        let o = |t| b.trait_of(t);
        let mut p = 0.12
            + 0.5 * o("aggression") * (0.4 + o("rivalry"))
            + 0.15 * o("sociability")
            + 0.1 * o("ambition");
        if b.archetype() == "hunter" {
            p += 0.2;
        }
        p *= (0.6 + 0.6 * b.mood.get(Emotion::Confidence))
            * (1.0 - 0.6 * b.mood.get(Emotion::Fatigue))
            * b.likes(Activity::Pvp).powf(0.8);
        p /= 1.0 + 0.9 * self.recent_matches(i, now);
        if self.prime(now) {
            p *= 1.3;
        }
        let all = self.queues(i, &self.open_matches(i, now));
        p * (1.0 + all.iter().map(|q| q.1).fold(0.0, f64::max))
    }

    pub(crate) fn queue_start(&mut self, i: usize, now: f64) {
        let called = self.bots[i].k["intent"]["plan"]["lobby"].clone();
        let modes = self.open_matches(i, now);
        let mut best: Option<(f64, LobbyKey)> = None;
        for (key, appeal) in self.queues(i, &modes) {
            let b = &mut self.bots[i];
            let mut own = Random::from_str_seed(&format!("{}|{}", b.name(), key.0.name()));
            let mut v = appeal + own.uniform(0.0, TASTE) + 0.1 * b.r.random();
            if called == key_value(&key) {
                v += 10.0;
            }
            if best.is_none_or(|b| v > b.0) {
                best = Some((v, key));
            }
        }
        let Some((_, key)) = best else {
            self.bots[i].plan.finished = true;
            return;
        };
        if self.lobby(&key).is_none() {
            let sides = key.0.sides(key.2).iter().map(|c| (*c, Vec::new()));
            let new = Lobby {
                teams: sides.collect(),
                ..Lobby::default()
            };
            self.lobbies.push((key, new));
        }
        let company = self.bots[i].company();
        let Some(lobby) = self.lobby_mut(&key) else {
            return;
        };
        if let Some(own) = lobby.team_mut(company) {
            own.push(i);
        }
        lobby.joins += 1;
        let (joins, waiting) = (lobby.joins, lobby.waiting().count());
        let b = &mut self.bots[i];
        b.plan.queue = Some(Queue {
            key,
            joined: now,
            joins,
        });
        b.plan.until = now + b.r.uniform(QUEUE_SEC.0, QUEUE_SEC.1);
        let fields = json!({"mode": key.0.name(), "band": key.1, "waiting": waiting});
        b.event_at("pvp_queue", now, fields);
    }

    pub(crate) fn queue_step(&mut self, i: usize, dt: f64, now: f64) {
        self.match_round(now);
        let b = &self.bots[i];
        let Some(q) = b.plan.queue.clone() else {
            return;
        };
        if b.goal != Some(Goal::Queue) || b.plan.finished {
            return;
        }
        let company = b.company();
        let joins = self.lobby(&q.key).map_or(0, |l| l.joins);
        let plan = &mut self.bots[i].plan;
        if joins > q.joins {
            // It moves: worth waiting some more.
            let longer = plan.until.max(now + QUEUE_GROW_SEC);
            plan.until = longer.min(q.joined + QUEUE_MAX_SEC);
            plan.queue = Some(Queue { joins, ..q });
        }
        if now >= plan.until {
            plan.finished = true;
            if let Some(lobby) = self.lobby_mut(&q.key).filter(|l| l.running.is_none())
                && let Some(own) = lobby.team_mut(company)
            {
                own.retain(|o| *o != i);
            }
            let fields =
                json!({"mode": q.key.0.name(), "band": q.key.1, "waited": (now - q.joined) as i64});
            self.bots[i].event_at("pvp_queue_left", now, fields);
            return;
        }
        let hunts = !self.journey(i) && roamed(self.bots[i].map());
        let map = self.bots[i].map();
        if hunts && !self.pack.catalog.map_aliens(map).is_empty() {
            self.farm(i, dt, None);
        }
    }

    /// Every few seconds: the queues that are ready become matches, the matches over for a while are forgotten.
    fn match_round(&mut self, now: f64) {
        if now - self.matches_at < 5.0 {
            return;
        }
        self.matches_at = now;
        let catalog = self.pack.catalog.clone();
        let keys: Vec<LobbyKey> = self.lobbies.iter().map(|l| l.0).collect();
        for key in keys {
            let Some(at) = self.lobbies.iter().position(|l| l.0 == key) else {
                continue;
            };
            let lobby = &mut self.lobbies[at].1;
            if let Some(run) = &lobby.running {
                if now > run.end + 300.0 {
                    self.lobbies.remove(at);
                }
                continue;
            }
            for (_, team) in &mut lobby.teams {
                team.retain(|o| {
                    let b = &self.bots[*o];
                    b.online
                        && b.dead_until <= now
                        && b.goal == Some(Goal::Queue)
                        && b.plan.queue.as_ref().is_some_and(|q| q.key == key)
                        && !b.plan.finished
                });
            }
            let sizes: Vec<usize> = lobby.teams.iter().map(|t| t.1.len()).collect();
            if sizes.iter().all(|n| *n == 0) {
                self.lobbies.remove(at);
                continue;
            }
            let least = key.0.least(&catalog);
            if sizes.iter().filter(|n| **n >= least).count() < 2 {
                lobby.ready = None;
                if now - lobby.called >= CALL_SEC {
                    lobby.called = now;
                    self.call_mates(&key, now);
                }
                continue;
            }
            let ready = *lobby.ready.get_or_insert(now);
            let full = sizes.iter().all(|n| *n >= key.0.room(&catalog));
            if full || now - ready >= number(&key.0.data(&catalog)["fill_wait_sec"]) {
                self.start_match(&key, now);
            }
        }
    }

    /// A forming queue asks the free pilots of its companies.
    fn call_mates(&mut self, key: &LobbyKey, now: f64) {
        let catalog = self.pack.catalog.clone();
        let Some(teams) = self.lobby(key).map(|l| l.teams.clone()) else {
            return;
        };
        let waiting: Vec<usize> = teams.iter().flat_map(|t| t.1.clone()).collect();
        let brackets = list(&key.0.data(&catalog)["brackets"]);
        let Some(bracket) = brackets.iter().find(|b| b["map"] == key.1) else {
            return;
        };
        if waiting.len() < 2 {
            return;
        }
        let level = |k: &str| bracket[k].as_i64().unwrap_or(0);
        let levels = level("min_level")..=level("max_level");
        for (company, team) in teams {
            let least = key.0.least(&catalog);
            if team.is_empty() || team.len() >= least {
                continue;
            }
            let mut need = least - team.len();
            let busy = |g: Goal| g.is_run() || g == Goal::Queue;
            let free: Vec<usize> = (0..self.bots.len())
                .filter(|i| {
                    let b = &self.bots[*i];
                    b.online
                        && b.company() == company
                        && levels.contains(&b.level())
                        && b.dead_until <= now
                        && b.may("pvp")
                        && !b.goal.is_some_and(busy)
                        && !truthy(&b.k["intent"])
                })
                .collect();
            let mut order: Vec<(f64, usize)> = Vec::new();
            for i in free {
                let mates = self.mates(i, waiting.iter().copied()) as f64;
                let b = &mut self.bots[i];
                let keen = b.trait_of("sociability") + CALL_FRIEND * mates;
                order.push((-keen * b.r.random(), i));
            }
            order.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, i) in order.into_iter().take(need + 2) {
                if need == 0 {
                    break;
                }
                let mates = self.mates(i, waiting.iter().copied()).min(1) as f64;
                let recent = self.recent_matches(i, now);
                let b = &mut self.bots[i];
                let chance = CALL_CHANCE
                    * (0.3 + 0.7 * b.trait_of("sociability"))
                    * (0.5 + b.trait_of("aggression"))
                    + CALL_FRIEND * mates;
                if b.r.random() < chance / (1.0 + recent) {
                    let plan = json!({"lobby": key_value(key)});
                    b.force(Goal::Queue.name(), CALL_PAY, 240.0, plan, now);
                    need -= 1;
                }
            }
        }
    }

    /// The match played out: a side's strength with luck, then who destroyed whom.
    fn play_match(&mut self, team: Team, teams: &[(i64, Vec<usize>)], r: &mut Random) -> Played {
        let catalog = self.pack.catalog.clone();
        let d = team.data(&catalog);
        let of = |k: &str| number(&d[k]);
        let n = teams.len();
        let mut power = |i: usize| self.bots[i].fight_power();
        let strength: Vec<f64> = teams
            .iter()
            .map(|t| t.1.iter().map(|i| power(*i)).sum())
            .collect();
        let sum: f64 = strength.iter().map(|g| g.powf(1.5)).sum();
        let share: Vec<f64> = strength.iter().map(|g| g.powf(1.5) / sum).collect();
        let luck: Vec<f64> = (0..n).map(|_| r.uniform(0.75, 1.25)).collect();
        let mut left = vec![of("tickets"); n];
        let mut sec = 0.0;
        let kills: Vec<i64> = if team == Team::Deathmatch {
            let base = r.uniform(DEATHMATCH_RATE.0, DEATHMATCH_RATE.1);
            let rate: Vec<f64> = (0..n)
                .map(|c| base * 2.0 * (0.15 + 0.7 * share[c]) * luck[c])
                .collect();
            let most = of("max_score");
            let fastest = rate.iter().copied().fold(0.0, f64::max);
            sec = of("match_sec").min(most / fastest);
            rate.iter().map(|v| (v * sec).min(most) as i64).collect()
        } else {
            // The tickets each company loses: always, for each control point it is behind, and for each death.
            let top = share.iter().copied().fold(0.0, f64::max);
            let pilots: usize = teams.iter().map(|t| t.1.len()).sum();
            let rate = SECTOR_KILLS * pilots as f64;
            let mut out = vec![false; n];
            while out.iter().filter(|o| **o).count() + 1 < n && sec < 3.0 * 3600.0 {
                let late = if sec >= of("late_sec") {
                    of("late_factor")
                } else {
                    1.0
                };
                sec += 10.0;
                for c in 0..n {
                    if out[c] {
                        continue;
                    }
                    let behind = SECTOR_POINTS * (top - share[c]) / top * luck[c];
                    let bleeds = (of("bleed_base") + of("bleed_point") * behind) * late;
                    left[c] -= (bleeds + rate * (1.0 - share[c]) / (n - 1) as f64) * 10.0;
                    out[c] = left[c] <= 0.0;
                }
            }
            let weights: Vec<f64> = (0..n).map(|c| share[c] * luck[c]).collect();
            let mut all = vec![0; n];
            for _ in 0..(rate * sec) as i64 {
                all[pick(&weights, r)] += 1;
            }
            all
        };
        let lives = d["lives"]
            .as_i64()
            .filter(|_| team == Team::Deathmatch)
            .unwrap_or(i64::MAX);
        let strong: HashMap<usize, f64> = teams
            .iter()
            .flat_map(|t| &t.1)
            .map(|i| (*i, power(*i)))
            .collect();
        let mut out = Played::default();
        out.count.extend(strong.keys().map(|i| (*i, (0, 0))));
        let mut order: Vec<usize> = (0..n)
            .flat_map(|c| std::iter::repeat_n(c, kills[c].max(0) as usize))
            .collect();
        r.shuffle(&mut order);
        for (at, c) in order.iter().enumerate() {
            let lives_left = |i: &usize| out.count[i].1 < lives;
            let others = teams.iter().enumerate().filter(|t| t.0 != *c);
            let alive: Vec<usize> = others
                .flat_map(|t| t.1.1.iter().copied())
                .filter(lives_left)
                .collect();
            if alive.is_empty() || teams.iter().any(|t| !t.1.iter().any(lives_left)) {
                sec *= (at as f64 / order.len() as f64).max(0.2);
                break;
            }
            let weights: Vec<f64> = alive
                .iter()
                .map(|i| 1.0 / strong[i].max(0.3) * r.uniform(0.5, 1.5))
                .collect();
            let victim = alive[pick(&weights, r)];
            let side = &teams[*c].1;
            let weights: Vec<f64> = side
                .iter()
                .map(|i| strong[i].powf(1.2) * r.uniform(0.5, 1.5))
                .collect();
            let killer = side[pick(&weights, r)];
            out.count.entry(killer).or_default().0 += 1;
            out.count.entry(victim).or_default().1 += 1;
            out.victims.entry(killer).or_default().push(victim);
        }
        out.sec = sec;
        if team == Team::Deathmatch {
            let points = |t: &(i64, Vec<usize>)| t.1.iter().map(|i| out.count[i].0).sum::<i64>();
            out.score = teams.iter().map(|t| (t.0, points(t))).collect();
            let gone = |t: &(i64, Vec<usize>)| t.1.iter().all(|i| out.count[i].1 >= lives);
            let top = out.score.iter().map(|s| s.1).max().unwrap_or(0);
            let mut first = out.score.iter().filter(|s| s.1 == top);
            out.winner = if teams.iter().any(gone) {
                teams.iter().find(|t| !gone(t)).map(|t| t.0)
            } else if first.clone().count() == 1 {
                first.next().map(|s| s.0)
            } else {
                None
            };
        } else {
            let whole = |v: f64| (v as i64).max(0);
            let score = teams.iter().zip(&left).map(|(t, v)| (t.0, whole(*v)));
            out.score = score.collect();
            let best = crate::best_by(0..n, |c| left[*c]);
            out.winner = best.map(|c| teams[c].0);
        }
        out
    }

    fn start_match(&mut self, key: &LobbyKey, now: f64) {
        let catalog = self.pack.catalog.clone();
        let Some(lobby) = self.lobby(key) else { return };
        let mut teams = lobby.teams.clone();
        teams.retain(|t| !t.1.is_empty());
        let Some(first) = teams.iter().min_by_key(|t| t.0).map(|t| t.1[0]) else {
            return;
        };
        let mut r = self.bots[first].r.clone();
        let result = self.play_match(key.0, &teams, &mut r);
        let d = key.0.data(&catalog);
        let mut waits = [&d["start_phase_sec"], &d["start_sec"]].into_iter();
        let wait = waits.find(|v| truthy(v)).map_or(20.0, number);
        let start = now + wait + r.uniform(20.0, 60.0);
        self.bots[first].r = r;
        let end = start + result.sec;
        let size: usize = teams.iter().map(|t| t.1.len()).sum();
        if let Some(lobby) = self.lobby_mut(key) {
            lobby.running = Some(Running { start, end, result });
        }
        let name = format!("{}_{}_{}_{}", key.0.name(), key.1, key.2, now as i64);
        for i in teams.iter().flat_map(|t| t.1.iter().copied()) {
            let b = &mut self.bots[i];
            let joined = b.plan.queue.as_ref().map_or(now, |q| q.joined);
            b.take_goal(Goal::Match, now);
            b.plan.in_match = Some(*key);
            b.plan.map = Some(key.1);
            b.plan.until = end;
            b.plan.min = Some(end - now + 900.0);
            b.session_end = b.session_end.max(end + 120.0);
            b.en_route.clear();
            self.jump_to(i, key.1, now);
            let fields = json!({"mode": key.0.name(), "band": key.1, "match": name, "waited": (now - joined) as i64, "size": size});
            self.bots[i].event_at("match_start", now, fields);
        }
    }

    /// The end of its match: home, and the rewards of the player's rules.
    pub(crate) fn settle_match(&mut self, i: usize, now: f64) {
        self.bots[i].plan.finished = true;
        let Some(key) = self.bots[i].plan.in_match else {
            return;
        };
        if self.bots[i].map() == key.1 {
            self.jump_to(i, home(self.bots[i].company()), now);
        }
        let company = self.bots[i].company();
        let Some(lobby) = self.lobby(&key) else {
            return;
        };
        let mates = lobby.team(company).iter().filter(|o| **o != i);
        let mates: Vec<&str> = mates.map(|o| self.bots[*o].name()).take(8).collect();
        let mates = mates.join(",");
        let Some(result) = lobby.running.as_ref().map(|r| &r.result) else {
            return;
        };
        let (kills, deaths) = result.count.get(&i).copied().unwrap_or_default();
        let won = result.winner == Some(company);
        let victims: Vec<(i64, String)> = result
            .victims
            .get(&i)
            .into_iter()
            .flatten()
            .map(|o| (self.bots[*o].uid(), self.bots[*o].ship().to_string()))
            .collect();
        let catalog = self.pack.catalog.clone();
        let d = key.0.data(&catalog);
        let b = &mut self.bots[i];
        let done = if key.0 == Team::Deathmatch {
            b.give_rows(deathmatch_reward(d, kills, deaths));
            b.count("tdm_kill", kills);
            "tdm_done"
        } else {
            let mut g = Gain::default();
            for (uid, ship) in victims {
                let (ep, honor) = b.kill_reward(uid, &ship, now);
                g.ep += ep;
                g.honor += honor;
                b.pilot_destroyed(&ship);
            }
            if won {
                let bonus = number(&d["bonus_percent_per_kill"]) * kills as f64;
                let k = 1.0 + bonus.min(number(&d["bonus_max_percent"])) / 100.0;
                g.ep *= k;
                g.honor *= k;
            }
            if g != Gain::default() {
                b.reward(None, b.speed(), g);
            }
            "sc_done"
        };
        let fields = json!({"kills": kills, "deaths": deaths, "won": won, "mode": key.0.name(), "mates": mates});
        b.event_at(done, now, fields);
    }
}

/// `team_deathmatch.reward_for`: more for more kills, a consolation when it was destroyed as often.
pub(crate) fn deathmatch_reward(d: &Value, kills: i64, deaths: i64) -> &Value {
    let all = &d["rewards"];
    if kills <= deaths {
        return &all["loser"];
    }
    let tiers = list(&all["tiers"]).iter();
    let mut reached = tiers.filter(|t| t[0].as_i64().is_some_and(|n| n <= kills));
    reached.next_back().map_or(&Value::Null, |t| &t[1])
}

impl Bot {
    /// The matches that ended since its last decision: its history, its mood, the pilots it played with.
    pub(crate) fn after_match(&mut self, now: f64) {
        let mut ended = Vec::new();
        for e in &mut self.events {
            let mode = match e["type"].as_str() {
                Some("tdm_done") => "tdm",
                Some("sc_done") => "sc",
                _ => continue,
            };
            if !truthy(&e["seen"]) {
                e["seen"] = json!(true);
                ended.push((mode, e.clone()));
            }
        }
        for (mode, e) in ended {
            let [kills, deaths] = ["kills", "deaths"].map(|k| e[k].as_i64().unwrap_or(0));
            let won = &e["won"];
            let t = e["t"].as_f64().unwrap_or(now).round_ties_even() as i64;
            let row = json!({"t": t, "mode": mode, "won": won, "k": kills, "d": deaths, "drafted": truthy(&e["drafted"])});
            if !self.k["matches"].is_array() {
                self.k["matches"] = json!([]);
            }
            if let Some(all) = self.k["matches"].as_array_mut() {
                all.push(row);
                let old = all.len().saturating_sub(20);
                all.drain(..old);
            }
            self.count("matches", 1);
            if *won == true {
                self.count("matches_won", 1);
                self.mood.push(Emotion::Morale, 0.1);
                self.mood.push(Emotion::Confidence, 0.06);
                self.mood.push(Emotion::Anger, -0.1);
            } else if *won == false {
                self.mood.push(Emotion::Morale, -0.06);
                self.mood.push(Emotion::Confidence, -0.04);
                self.mood.push(Emotion::Anger, 0.04 * deaths.min(3) as f64);
            }
            if kills > deaths {
                self.mood.push(Emotion::Confidence, 0.03);
            }
            let mates = e["mates"].as_str().unwrap_or_default().split(',');
            for name in mates.filter(|n| !n.is_empty()).take(8) {
                self.memory.event(name, "hunted_together", now, 1.0);
            }
        }
    }
}
