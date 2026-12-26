//! What a bot can decide to do (`bot/goals/`): when it is possible, how much it wants it, how it starts, what it does without a ship on a map
//! and when it is over. The choice itself is in `brain.rs`.

mod group;
mod pvp;
mod quest;
mod raid;

use crate::brain::Context;
use crate::catalog::{home, maps, roamed, sell_maps};
use crate::crowd::{Crowd, Kind};
use crate::matches::LobbyKey;
use crate::modes::Run;
use crate::palladium::MARKET;
use crate::personality::{Emotion, clamp, softmax_pick};
use crate::playstyle::Quirk;
use crate::{gear::list, number};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    Shopping,
    Resting,
    /// Against a player who challenged it.
    Duel,
    Quest,
    /// Beside the leader of its group.
    Group,
    Gate,
    Grinding,
    Exploring,
    Mode,
    Pvp,
    Selling,
    Assist,
    Raid,
    Palladium,
    /// In a team match: only the match puts it there.
    Match,
    /// Waiting for a team match.
    Queue,
    /// The only goal of the simple mode.
    Simple,
    /// In the crew at its clan's asteroid.
    Station,
}

/// How a goal is carried out.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub finished: bool,
    /// It holds on to the goal at least this long.
    pub min: Option<f64>,
    pub map: Option<i64>,
    pub until: f64,
    /// Seconds spent where it wanted to go.
    pub arrived: f64,
    /// Who it goes to: the pilot that called, or the one it hunts.
    pub name: Option<String>,
    /// The condition of its quest and the alien it wants; the last place a visit was counted.
    pub condition: Option<String>,
    pub tip: Option<String>,
    pub seek_pilots: bool,
    pub visit: Option<(String, i64)>,
    pub gate: Option<GateRun>,
    pub mode: Option<(usize, Run)>,
    pub raid: Option<Raid>,
    pub queue: Option<Queue>,
    pub in_match: Option<LobbyKey>,
    /// The pilot it follows, and since when the order it carries out holds.
    pub leader: Option<i64>,
    pub crew: Option<Crew>,
    pub order: Option<f64>,
}

/// Its place at the asteroid its clan builds on.
#[derive(Clone, Copy, Debug)]
pub struct Crew {
    pub asteroid: i64,
    pub seat: i64,
    /// The clan's row among those that race there.
    pub row: i64,
}

#[derive(Clone, Debug)]
pub struct GateRun {
    pub gate: String,
    pub won: bool,
    pub duration: f64,
}

/// A raid on the Black Light: gathering since then, or under way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Raid {
    Gathering(f64),
    Hunting,
}

#[derive(Clone, Debug)]
pub struct Queue {
    pub key: LobbyKey,
    pub joined: f64,
    pub joins: usize,
}

const HOUR: f64 = 3600.0;

impl Goal {
    /// In the order they are weighed.
    pub const ALL: [Goal; 18] = [
        Goal::Shopping,
        Goal::Resting,
        Goal::Duel,
        Goal::Quest,
        Goal::Group,
        Goal::Gate,
        Goal::Grinding,
        Goal::Exploring,
        Goal::Mode,
        Goal::Pvp,
        Goal::Selling,
        Goal::Assist,
        Goal::Raid,
        Goal::Palladium,
        Goal::Match,
        Goal::Queue,
        Goal::Simple,
        Goal::Station,
    ];

    /// Its name in the records, what the pack must allow, the least time it lasts.
    fn row(self) -> (&'static str, Option<&'static str>, f64) {
        match self {
            Goal::Shopping => ("shopping", Some("shop"), 5.0),
            Goal::Resting => ("resting", None, HOUR),
            Goal::Quest => ("quest", Some("quest"), 600.0),
            Goal::Duel => ("duel", Some("pvp"), 300.0),
            Goal::Group => ("group", Some("group"), 300.0),
            Goal::Gate => ("gate", Some("gate"), 3.0 * HOUR),
            Goal::Grinding => ("grinding", None, 900.0),
            Goal::Exploring => ("exploring", None, 60.0),
            Goal::Mode => ("mod", Some("modes"), 2.0 * HOUR),
            Goal::Pvp => ("pvp", Some("pvp"), 240.0),
            Goal::Selling => ("selling", Some("cargo"), 30.0),
            Goal::Assist => ("assist", Some("assist"), 240.0),
            Goal::Raid => ("bl_raid", Some("group"), 600.0),
            Goal::Palladium => ("palladium_trade", Some("gate"), 30.0),
            Goal::Match => ("pvp_match", Some("pvp"), HOUR),
            Goal::Queue => ("pvp_event", Some("pvp"), 600.0),
            Goal::Simple => ("simple", None, 1e9),
            Goal::Station => ("station", Some("clan_cbs"), 300.0),
        }
    }

    pub fn name(self) -> &'static str {
        self.row().0
    }

    pub fn min_sec(self) -> f64 {
        self.row().2
    }

    pub(crate) fn allowed(self, crowd: &Crowd) -> bool {
        (self == Goal::Simple) == (crowd.kind == Kind::Simple)
            && self.row().1.is_none_or(|p| crowd.may(p))
    }

    /// A run or a match that is paid for: no way out of it.
    pub(crate) fn is_run(self) -> bool {
        matches!(self, Goal::Gate | Goal::Mode | Goal::Match)
    }
}

impl Crowd {
    /// The plan of the request behind a goal, when it is the one asked for.
    fn asked(&self, i: usize, goal: Goal) -> Option<&Value> {
        let wish = &self.bots[i].k["intent"];
        (wish["target"] == goal.name()).then(|| &wish["plan"])
    }

    /// The maps it has not seen yet and dares to visit.
    fn new_maps(&self, i: usize) -> Vec<i64> {
        let b = &self.bots[i];
        let seen = list(&b.k["seen"]);
        maps()
            .filter(|m| *m != b.map() && !seen.iter().any(|s| *s == *m))
            .filter(|m| b.catalog().can_enter(*m, b.company(), b.level()))
            .filter(|m| {
                let owner = b.catalog().links.company(*m);
                owner.is_none_or(|c| c == b.company()) || b.trait_of("risk") > 0.6
            })
            .collect()
    }

    /// Its own station nearest to it.
    fn nearest_station(&self, i: usize) -> i64 {
        let (first, last) = sell_maps(self.bots[i].company());
        if self.distance(i, last) < self.distance(i, first) {
            last
        } else {
            first
        }
    }

    pub(crate) fn distance(&self, i: usize, to: i64) -> usize {
        let b = &self.bots[i];
        b.catalog().distance(b.map(), to, b.company(), b.level())
    }

    /// May it enter the map, and is there a way?
    pub(crate) fn reaches(&self, i: usize, to: i64) -> bool {
        let b = &self.bots[i];
        b.catalog().can_enter(to, b.company(), b.level()) && self.distance(i, to) < 99
    }

    pub(crate) fn eligible(&mut self, i: usize, goal: Goal, c: &mut Context) -> bool {
        let now = c.now;
        match goal {
            Goal::Shopping => self.shopping(i, c).now.is_some(),
            Goal::Resting | Goal::Simple => true,
            Goal::Duel => self
                .asked(i, goal)
                .is_some_and(|p| lo_save::truthy(&p["name"])),
            Goal::Group => self.leader(i).is_some() && self.bots[i].social.break_until <= now,
            Goal::Quest => self.quest_eligible(i, now),
            Goal::Gate => self.bots[i].level() >= 10 && self.bots[i].ready_gate().is_some(),
            Goal::Grinding => !self.hunting_maps(i, c).is_empty(),
            Goal::Exploring => !self.new_maps(i).is_empty(),
            Goal::Mode => {
                let b = &mut self.bots[i];
                if b.level() < 8 {
                    return false;
                }
                if now >= b.next_modes {
                    b.next_modes = now + 300.0;
                    b.mode = b.best_mode(now);
                }
                b.mode.is_some()
            }
            Goal::Pvp => {
                let least = self.whole("pvp_level");
                let b = &mut self.bots[i];
                b.level() >= if least == 0 { 1 } else { least }
                    && b.value().power >= 8.0
                    && b.has_laser()
                    && !b.is_warned("pvp", now)
            }
            Goal::Selling => {
                let b = &mut self.bots[i];
                let full = 0.55 + 0.3 * b.trait_of("patience") + 0.15 * b.trait_of("frugality");
                let fill = b.cargo_fill();
                fill >= clamp(full + b.sell_shift(), 0.3, 1.0)
                    && (now - b.play.sold.unwrap_or(0.0) >= b.sell_gap() || b.wants_to_sell(fill))
            }
            Goal::Assist => self
                .asked(i, goal)
                .is_some_and(|p| lo_save::truthy(&p["map"])),
            Goal::Station => self
                .asked(i, goal)
                .is_some_and(|p| lo_save::truthy(&p["asteroid"])),
            Goal::Raid => {
                let b = &mut self.bots[i];
                now >= number(&b.k["bl_next"]) && b.can_raid()
            }
            Goal::Palladium => {
                let b = &self.bots[i];
                b.may("cargo") && b.palladium_trade_due() && self.reaches(i, MARKET)
            }
            Goal::Match => false,
            Goal::Queue => {
                self.bots[i].level() >= 8
                    && self.bots[i].has_laser()
                    && !self.open_matches(i, now).is_empty()
            }
        }
    }

    pub(crate) fn points(&mut self, i: usize, goal: Goal, c: &mut Context) -> f64 {
        let now = c.now;
        let asked_gain = match goal {
            Goal::Shopping => self.shopping(i, c).now.as_ref().map_or(0.0, |c| c.gain),
            _ => 0.0,
        };
        let b = &mut self.bots[i];
        let o = |name: &str| number(&b.k["personality"]["traits"][name]);
        let mood = |e| b.mood.get(e);
        let is = |archetype: &str, v: f64| if b.archetype() == archetype { v } else { 0.0 };
        match goal {
            Goal::Shopping => {
                let ambition = o("ambition");
                (0.45 + asked_gain / b.value().power.max(1.0) * 3.0 + 0.2 * ambition).min(1.6)
            }
            Goal::Resting => {
                let p = 0.06
                    + 0.5 * mood(Emotion::Fatigue)
                    + 0.15 * (1.0 - o("ambition"))
                    + 0.1 * o("sociability") * mood(Emotion::Boredom)
                    + 0.2 * (0.4 - mood(Emotion::Morale)).max(0.0);
                // It has just rested, or nobody logs in to rest at once.
                let since = now - b.play.rested.unwrap_or(0.0);
                let fresh = now - b.play.login.unwrap_or(0.0) < 900.0 && !b.has(Quirk::Afk);
                p * (0.2 + 0.8 * (since / 2400.0).min(1.0)) * if fresh { 0.15 } else { 1.0 }
            }
            Goal::Quest => {
                let mut p = 0.45 + 0.35 * o("ambition") * o("patience") + is("quester", 0.35);
                if !b.k["quest"].is_null() {
                    p += 0.15;
                }
                let bored = mood(Emotion::Boredom);
                if !b.has_laser() {
                    p *= 0.3;
                }
                p * (1.0 - 0.3 * bored)
            }
            Goal::Gate => {
                0.9 + 0.4 * o("ambition") + 0.2 * o("rivalry") - 0.5 * mood(Emotion::Fatigue)
            }
            Goal::Grinding => {
                let mut p = 0.35 + 0.35 * o("ambition") + 0.25 * o("patience") + is("grinder", 0.2);
                let (tired, bored) = (mood(Emotion::Fatigue), mood(Emotion::Boredom));
                if !b.has_laser() {
                    p *= 0.3;
                }
                p * (1.0 - 0.5 * tired) * (1.0 - 0.3 * bored)
            }
            Goal::Duel => 0.5 + 0.4 * o("rivalry"),
            Goal::Group => 0.5 + 0.4 * o("sociability") + 0.3 * o("loyalty"),
            Goal::Exploring => 0.12 + 0.25 * (1.0 - o("patience")) + 0.15 * o("ambition"),
            Goal::Mode => {
                0.7 + 0.5 * o("ambition") + 0.3 * o("rivalry") - 0.5 * mood(Emotion::Fatigue)
                    + 0.2 * mood(Emotion::Boredom)
            }
            Goal::Pvp => self.hunt_points(i, now),
            Goal::Selling => 0.6 + 1.2 * b.cargo_fill().min(1.0) + 0.2 * o("frugality"),
            Goal::Assist => 0.3 + 0.5 * o("helpfulness"),
            Goal::Station => 0.4 + 0.4 * o("helpfulness"),
            Goal::Raid => {
                let mut p =
                    0.55 + 0.35 * o("ambition") + 0.25 * o("sociability") + 0.15 * o("risk");
                let tired = mood(Emotion::Fatigue);
                if self.raiders_wait(i) {
                    p += 0.5;
                }
                p * (1.0 - 0.4 * tired)
            }
            Goal::Palladium => {
                // More than selling when the hold is mostly Palladium.
                let share = b.palladium() as f64 / b.cargo_room().max(1) as f64;
                0.9 + 1.4 * share.min(1.0) + 0.3 * o("ambition")
            }
            Goal::Match => 0.0,
            Goal::Queue => self.queue_points(i, now),
            Goal::Simple => 1.0,
        }
    }

    pub(crate) fn start(&mut self, i: usize, goal: Goal, c: &mut Context) {
        let now = c.now;
        match goal {
            Goal::Shopping => {
                if let Some(first) = self.shopping(i, c).now.clone() {
                    self.bots[i].shop(first);
                }
                self.bots[i].plan.finished = true;
            }
            Goal::Resting => {
                let b = &mut self.bots[i];
                b.plan.until = now + b.rest_minutes() * 60.0;
                b.play.rested = Some(now);
                if b.r.random() < 0.6 {
                    let base = home(b.company());
                    self.go(i, base, now);
                }
            }
            Goal::Duel => self.duel_start(i, now),
            Goal::Group => self.group_start(i, now),
            Goal::Quest => self.quest_start(i, now),
            Goal::Gate => self.gate_start(i, now),
            Goal::Grinding => {
                let plan = &self.bots[i].k["intent"]["plan"]["map"];
                let map = plan.as_i64().filter(|m| *m != 0).unwrap_or_else(|| {
                    // Not all of them on the best map.
                    let first = self.hunting_maps(i, c);
                    let peak = first.first().map_or(1.0, |m| m.utility);
                    let peak = if peak == 0.0 { 1.0 } else { peak };
                    let few: Vec<(i64, f64)> = first
                        .iter()
                        .take(3)
                        .map(|m| (m.map, m.utility / peak))
                        .collect();
                    softmax_pick(&few, 0.15, &mut self.bots[i].r).unwrap_or(1)
                });
                self.bots[i].plan.map = Some(map);
                self.go(i, map, now);
            }
            Goal::Exploring => {
                let mut all = self.new_maps(i);
                all.sort_by_cached_key(|m| self.distance(i, *m));
                let Some(map) = all.first().copied() else {
                    return;
                };
                self.bots[i].plan.map = Some(map);
                if !self.go(i, map, now) {
                    self.bots[i].seen(map);
                    self.bots[i].plan.finished = true;
                }
            }
            Goal::Mode => self.mode_start(i, now),
            Goal::Pvp => self.hunt_start(i, now),
            Goal::Selling => {
                let b = &mut self.bots[i];
                if b.use_extra(crate::extras::TRADE_DRONE) {
                    b.sell_cargo();
                    b.plan.finished = true;
                    return;
                }
                let map = self.nearest_station(i);
                self.bots[i].plan.map = Some(map);
                self.go(i, map, now);
            }
            Goal::Assist => {
                let plan = self.asked(i, goal).cloned().unwrap_or_default();
                let map = plan["map"].as_i64().unwrap_or(0);
                let own = &mut self.bots[i].plan;
                own.map = Some(map);
                own.name = plan["name"].as_str().map(str::to_string);
                if !self.go(i, map, now) {
                    self.bots[i].plan.finished = true;
                }
            }
            Goal::Station => {
                let plan = self.asked(i, goal).cloned().unwrap_or_default();
                let of = |k: &str| plan[k].as_i64().unwrap_or(0);
                let own = &mut self.bots[i].plan;
                own.map = Some(of("map"));
                own.crew = Some(Crew {
                    asteroid: of("asteroid"),
                    seat: of("seat"),
                    row: of("row"),
                });
                if !self.go(i, of("map"), now) {
                    self.bots[i].plan.finished = true;
                }
            }
            Goal::Raid => self.raid_start(i, now),
            Goal::Palladium => {
                self.bots[i].plan.map = Some(MARKET);
                self.go(i, MARKET, now);
            }
            Goal::Queue => self.queue_start(i, now),
            Goal::Match | Goal::Simple => {}
        }
    }

    /// `dt` seconds of its goal without a ship on a map.
    pub(crate) fn step(&mut self, i: usize, dt: f64) {
        let Some(goal) = self.bots[i].goal else {
            return;
        };
        let now = self.now;
        match goal {
            Goal::Shopping => {}
            Goal::Resting => {
                if !self.journey(i) {
                    let mood = &mut self.bots[i].mood;
                    mood.push(Emotion::Boredom, -dt / 900.0);
                    mood.push(Emotion::Anger, -dt / 1200.0);
                    mood.push(Emotion::Morale, dt / 3600.0 * 0.2);
                }
            }
            Goal::Duel => self.duel_step(i, dt, now),
            Goal::Group => self.group_step(i, dt, now),
            Goal::Quest => self.quest_step(i, dt),
            Goal::Gate => self.gate_step(i),
            Goal::Grinding => {
                if !self.journey(i) {
                    self.farm(i, dt, None);
                }
            }
            Goal::Exploring => {
                if self.journey(i) {
                    return;
                }
                self.farm(i, dt, None);
                let b = &mut self.bots[i];
                if Some(b.map()) == b.plan.map {
                    b.plan.arrived += dt;
                    b.plan.finished |= b.plan.arrived > 120.0;
                }
            }
            Goal::Mode => self.mode_step(i),
            Goal::Pvp => {
                self.bots[i].strife_milestones(now);
                if !self.journey(i) && self.has_aliens(i) && self.bots[i].r.random() < 0.5 {
                    self.farm(i, dt * 0.5, None);
                }
            }
            Goal::Selling | Goal::Palladium => {
                if self.journey(i) {
                    return;
                }
                let to = self.bots[i].plan.map;
                let b = &mut self.bots[i];
                if Some(b.map()) == to {
                    if goal == Goal::Selling {
                        b.sell_cargo();
                    } else {
                        b.trade_palladium();
                    }
                    b.plan.finished = true;
                } else {
                    let to = to.unwrap_or_else(|| self.nearest_station(i));
                    if !self.go(i, to, now) {
                        self.bots[i].plan.finished = true;
                    }
                }
            }
            Goal::Assist => {
                if !self.journey(i) && self.has_aliens(i) {
                    self.farm(i, dt * 0.5, None);
                }
            }
            Goal::Station => {
                if self.journey(i) {
                    return;
                }
                // a ship would appear there
                let b = &self.bots[i];
                let there = Some(b.map()) == b.plan.map;
                let spot = b.plan.crew.filter(|_| there);
                if let Some((x, y)) = spot.and_then(|c| self.crew_spot(c)) {
                    let k = &mut self.bots[i].k;
                    k["x"] = json!(x as i64);
                    k["y"] = json!(y as i64);
                }
            }
            Goal::Raid => {
                if self.journey(i) {
                    return;
                }
                self.raid_step(i, now);
                let b = &self.bots[i];
                if !b.plan.finished && b.en_route.is_empty() {
                    self.farm(i, dt, None);
                }
            }
            Goal::Match => {
                let plan = &self.bots[i].plan;
                if plan.in_match.is_some() && !plan.finished && now >= plan.until {
                    self.settle_match(i, now);
                }
            }
            Goal::Queue => self.queue_step(i, dt, now),
            Goal::Simple => {
                self.simple_team(i, now);
                self.farm(i, dt, None);
            }
        }
    }

    pub(crate) fn finished(&mut self, i: usize, goal: Goal, c: &mut Context) -> bool {
        let now = c.now;
        if goal == Goal::Group {
            return self.group_over(i);
        }
        if goal == Goal::Station {
            // built, taken by others, or the call ran out: the clan calls again while it needs a crew
            let b = &self.bots[i];
            let over = b.k["intent"]["target"] != goal.name();
            let aid = b.plan.crew.map_or(0, |c| c.asteroid);
            return b.plan.finished
                || over && now - b.goal_start > goal.min_sec()
                || !self.society.vacant(aid);
        }
        let b = &mut self.bots[i];
        match goal {
            Goal::Duel => b.plan.finished || b.k["intent"]["target"] != goal.name(),
            Goal::Resting => now >= b.plan.until,
            Goal::Simple => false,
            Goal::Quest => b.plan.finished || b.k["quest"].is_null() && b.plan.condition.is_some(),
            Goal::Grinding => {
                // A full hold, or a map that no longer suits it.
                let fill = b.cargo_fill();
                if b.wants_to_sell(fill) && b.may("cargo") {
                    return true;
                }
                let all = self.hunting_maps(i, c);
                let first: Vec<i64> = all.iter().take(5).map(|m| m.map).collect();
                let b = &self.bots[i];
                !first.is_empty()
                    && b.en_route.is_empty()
                    && b.plan.map.is_some_and(|m| !first.contains(&m))
            }
            Goal::Match => {
                // A match that was never closed must not keep it.
                let longest = b.plan.min.unwrap_or(goal.min_sec());
                let away = b.plan.map.is_some_and(|m| m != b.map());
                b.plan.finished |= away || now - b.goal_start > longest;
                b.plan.finished
            }
            Goal::Raid => b.plan.finished && self.raid_over(i, now),
            Goal::Pvp => false,
            _ => b.plan.finished,
        }
    }

    pub(crate) fn has_aliens(&self, i: usize) -> bool {
        let b = &self.bots[i];
        !b.catalog().map_aliens(b.map()).is_empty()
    }

    // ------------------------------------------------------------ gates and modes
    fn gate_start(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        let Some(gate) = b.ready_gate() else {
            b.plan.finished = true;
            return;
        };
        let (won, duration) = b.run_gate(&gate);
        b.plan.until = now + duration;
        let data = b.catalog().gates["gates"][&gate].clone();
        b.plan.gate = Some(GateRun {
            gate,
            won,
            duration,
        });
        if let Some(map) = data["map"].as_i64().filter(|m| *m != 0) {
            self.jump_to(i, map, now);
        }
        self.bots[i].event("entered_gate", json!({"gate": data["name"]}));
    }

    fn gate_step(&mut self, i: usize) {
        let now = self.now;
        let b = &mut self.bots[i];
        if b.plan.finished || now < b.plan.until {
            return;
        }
        if let Some(run) = b.plan.gate.clone() {
            b.use_gate(&run.gate);
            if run.won {
                b.gate_reward(&run.gate);
                b.gate_time(&run.gate, run.duration);
            } else {
                b.count("gate_lost", 1);
                let name = b.catalog().gates["gates"][&run.gate]["name"].clone();
                b.event("gate_lost", json!({"gate": name}));
            }
        }
        self.jump_to(i, home(self.bots[i].company()), now);
        self.bots[i].plan.finished = true;
    }

    fn mode_start(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        let catalog = b.pack.catalog.clone();
        let entered = b
            .mode
            .take()
            .filter(|m| b.enter_mode(&catalog.modes[*m], now));
        let Some(n) = entered else {
            // Something else for half an hour.
            b.next_modes = now + 1800.0;
            b.plan.finished = true;
            return;
        };
        let m = &catalog.modes[n];
        let run = b.run_mode(m);
        b.plan.mode = Some((n, run));
        b.plan.until = now + run.duration;
        // It is paid for: a restart in the middle settles it when the bots are loaded.
        let g = run.reward;
        b.k["mode_run"] = json!({
            "mod": m.uid, "ul": run.reached, "top": run.total, "duration": run.duration, "end_time": b.plan.until,
            "reward": {"ep": g.ep, "credits": g.credits, "uridium": g.uridium, "honor": g.honor},
        });
        b.next_modes = 0.0;
        if m.map != 0 {
            self.jump_to(i, m.map, now);
        }
        self.bots[i].event("entered_mode", json!({"mod": m.name}));
    }

    fn mode_step(&mut self, i: usize) {
        let now = self.now;
        let b = &mut self.bots[i];
        if b.plan.finished || now < b.plan.until {
            return;
        }
        if let Some((n, run)) = b.plan.mode.take() {
            b.end_mode(n, &run);
        }
        if !roamed(b.map()) {
            self.jump_to(i, home(self.bots[i].company()), now);
        }
        self.bots[i].plan.finished = true;
    }
}

impl crate::bot::Bot {
    pub(crate) fn seen(&mut self, map: i64) {
        if !self.k["seen"].is_array() {
            self.k["seen"] = json!([]);
        }
        if let Some(all) = self.k["seen"].as_array_mut()
            && !all.iter().any(|m| *m == map)
        {
            all.push(json!(map));
        }
    }

    fn end_mode(&mut self, n: usize, run: &Run) {
        if let Some(k) = self.k.as_object_mut() {
            k.shift_remove("mode_run");
        }
        let catalog = self.pack.catalog.clone();
        self.settle_mode(&catalog.modes[n], run);
    }

    /// The run a restart interrupted: its result was known when it started.
    pub(crate) fn resume_mode(&mut self) {
        let Some(kept) = self
            .k
            .as_object_mut()
            .and_then(|k| k.shift_remove("mode_run"))
        else {
            return;
        };
        let catalog = self.pack.catalog.clone();
        let Some(n) = catalog.modes.iter().position(|m| kept["mod"] == m.uid) else {
            return;
        };
        let whole = |k: &str| kept[k].as_u64().unwrap_or(0) as usize;
        let run = Run {
            reached: whole("ul"),
            total: whole("top"),
            duration: number(&kept["duration"]),
            reward: crate::bot::Gain::of(&kept["reward"]),
        };
        self.end_mode(n, &run);
    }
}
