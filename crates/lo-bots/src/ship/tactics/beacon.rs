//! Capture the Beacon and Spaceball: what bots do around a stolen beacon, and around the ball.

use super::super::{Act, Body, View};
use super::PLAN_SEC;
use crate::crowd::Crowd;
use crate::drafts::Draft;
use crate::goals::Goal;
use crate::number;
use crate::playstyle::Domain;
use lo_core::PlayerId;
use lo_world::Pos;
use serde_json::json;
use std::collections::HashMap;

/// At most this many bots of a map hunt the carrier of a beacon.
const CARRIER_HUNT: usize = 4;
/// Bots of the map this far from the raiders notice the raid.
const RAID_NOTICE: f64 = 6000.0;
const RAID_ESCORTS: usize = 2;
/// Whoever comes this near to the carrier is shot by its escorts.
const SCREEN: f64 = 1000.0;
/// How long the raiders are held for a raid, at most.
const HOLD_SEC: f64 = 1800.0;
/// How long a bot plays for the ball, or leaves it alone, before it decides again.
const JOIN_SEC: (f64, f64) = (60.0, 180.0);

/// A raid on the beacon of a player's X-2.
#[derive(Clone, Debug)]
pub struct Raid {
    pub map: i64,
    pub beacon: i64,
    /// Where it rests, and how near is enough.
    pub at: Pos,
    pub radius: f64,
    /// The share of its speed the carrier loses.
    pub slow: f64,
    pub until: f64,
    /// The bot that goes for the beacon, and those who screen it.
    pub lead: usize,
    pub party: Vec<usize>,
    pub carrying: bool,
    /// It ends after this look.
    pub done: bool,
    watch: f64,
}

/// What the player hears of a raid.
#[derive(Clone, Debug, PartialEq)]
pub enum RaidNews {
    Began {
        name: String,
        escorts: usize,
    },
    Taken {
        uid: i64,
        name: String,
    },
    /// The beacon goes home; `escaped`: the thief delivered it.
    Freed {
        uid: i64,
        name: String,
        escaped: bool,
    },
    Over,
}

/// What a raid needs to begin.
#[derive(Clone, Debug)]
pub struct RaidPlan {
    pub map: i64,
    pub beacon: i64,
    pub thieves: i64,
    pub at: Pos,
    pub radius: f64,
    pub slow: f64,
    pub min_level: i64,
    pub sec: f64,
}

/// A player who carries a beacon stolen from this company.
#[derive(Clone, Copy, Debug)]
struct Carrier {
    home: i64,
    company: i64,
    watch: f64,
}

/// The ball on its map, and the company it heads for (0: none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    pub id: u64,
    pub map: i64,
    pub owner: i64,
}

/// What goes on around the beacons and the ball.
#[derive(Debug, Default)]
pub struct Contests {
    /// The raids, by the uid of the player whose X-2 it is.
    pub raids: HashMap<i64, Raid>,
    carriers: HashMap<i64, Carrier>,
    news: Vec<(i64, RaidNews)>,
    pub ball: Option<Ball>,
    ball_look: f64,
}

fn busy(goal: Option<Goal>) -> bool {
    goal.is_some_and(Goal::is_run)
}

impl Crowd {
    // ------------------------------------------------------------ Capture the Beacon
    /// Whose raid this bot is in, on this map.
    pub(crate) fn raid_of(&self, i: usize, map: i64) -> Option<i64> {
        let hero = self.bots[i].draft.as_ref()?.hero;
        let raid = self.contests.raids.get(&hero)?;
        let part = raid.lead == i || raid.party.contains(&i);
        (part && raid.map == map && !raid.done).then_some(hero)
    }

    /// Does it carry a stolen beacon -> which one.
    pub fn stolen_by(&self, i: usize) -> Option<i64> {
        let raids = self.contests.raids.values();
        let mut held = raids.filter(|r| r.carrying && r.lead == i);
        held.next().map(|r| r.beacon)
    }

    /// `ctb_start_raid`: a carrier, and by what the bots fit up to two escorts -> who comes.
    pub fn start_raid(&mut self, hero: i64, plan: &RaidPlan, now: f64) -> Vec<usize> {
        let levels = (plan.min_level, 999);
        let level = plan.min_level + 5;
        let mut taken = Vec::new();
        let mut come = Vec::new();
        let mut wanted = 1;
        while come.len() < wanted {
            let next = self.pick_pilot_for(plan.thieves, levels, level, &taken, now);
            let Some(p) = next else { break };
            let Some(i) = self.pilot_of(p.uid as u64) else {
                break;
            };
            if come.is_empty() {
                let social = self.bots[i].trait_of("sociability");
                let most = 1.0 + RAID_ESCORTS as f64 * (0.3 + social);
                wanted += RAID_ESCORTS.min((self.r.random() * most) as usize);
            }
            taken.push(p.uid);
            come.push(i);
        }
        let Some(&lead) = come.first() else {
            return come;
        };
        let raid = Raid {
            map: plan.map,
            beacon: plan.beacon,
            at: plan.at,
            radius: plan.radius,
            slow: plan.slow,
            until: now + plan.sec,
            lead,
            party: come[1..].to_vec(),
            carrying: false,
            done: false,
            watch: 0.0,
        };
        for i in &come {
            let others = come.iter().filter(|o| *o != i);
            let mates = others.map(|o| self.bots[*o].name().to_string()).collect();
            self.draft(*i, plan.map, HOLD_SEC, Draft { hero, mates }, now);
        }
        let name = self.bots[lead].name().to_string();
        let escorts = raid.party.len();
        self.contests.raids.insert(hero, raid);
        let began = RaidNews::Began { name, escorts };
        self.contests.news.push((hero, began));
        come
    }

    /// `ctb_end_raid`: the beacon goes home, and so do the raiders.
    pub fn end_raid(&mut self, hero: i64, now: f64) {
        let Some(raid) = self.contests.raids.remove(&hero) else {
            return;
        };
        if raid.carrying {
            self.freed(hero, raid.lead, false);
        }
        self.contests.news.push((hero, RaidNews::Over));
        for i in std::iter::once(raid.lead).chain(raid.party) {
            if self.bots[i].draft.as_ref().is_some_and(|d| d.hero == hero) {
                self.release(i, raid.map, "ctb_done", json!({"mode": "ctb"}), now);
            }
        }
    }

    fn freed(&mut self, hero: i64, lead: usize, escaped: bool) {
        let b = &self.bots[lead];
        let (uid, name) = (b.uid(), b.name().to_string());
        let news = RaidNews::Freed { uid, name, escaped };
        self.contests.news.push((hero, news));
    }

    /// Those that are over: escaped, too long, or the thief logged off.
    pub fn close_raids(&mut self, now: f64) {
        let bots = &self.bots;
        let over = self.contests.raids.iter();
        let over = over.filter(|(_, r)| r.done || now > r.until || !bots[r.lead].online);
        let mut over: Vec<i64> = over.map(|r| *r.0).collect();
        over.sort_unstable();
        for hero in over {
            self.end_raid(hero, now);
        }
    }

    /// What the players must hear, by uid.
    pub fn raid_news(&mut self) -> Vec<(i64, RaidNews)> {
        std::mem::take(&mut self.contests.news)
    }

    /// `ctb_bot_died`: without its thief the raid is over; a lost escort leaves the party.
    pub fn raider_fell(&mut self, i: usize, now: f64) {
        let Some(hero) = self.bots[i].draft.as_ref().map(|d| d.hero) else {
            return;
        };
        let Some(raid) = self.contests.raids.get_mut(&hero) else {
            return;
        };
        if raid.lead == i {
            self.end_raid(hero, now);
        } else if raid.party.contains(&i) {
            raid.party.retain(|p| *p != i);
            self.bots[i].draft = None;
            self.bots[i].plan.finished = true;
        }
    }

    /// A player took a beacon (with the company it belongs to and its own), or no longer has it.
    pub fn carries(&mut self, hero: i64, beacon: Option<(i64, i64)>) {
        let new = beacon.map(|(home, company)| Carrier {
            home,
            company,
            watch: 0.0,
        });
        match new {
            Some(c) => self.contests.carriers.insert(hero, c),
            None => self.contests.carriers.remove(&hero),
        };
    }

    /// The bots able to fight on this map, with their distance to a point.
    fn free_near(&self, v: &View, at: Pos, company: i64, reach: f64) -> Vec<(f64, usize)> {
        let mut out = Vec::new();
        for i in self.bodies(v.map) {
            let b = &self.bots[i];
            let ship = v.scene.ship(PlayerId(b.uid() as u64));
            let Some(ship) = ship.filter(|s| s.alive) else {
                continue;
            };
            let d = ship.at.distance(at);
            if b.company() == company && !busy(b.goal) && d < reach {
                out.push((d, i));
            }
        }
        out
    }

    fn aims_at(&self, i: usize) -> Option<u64> {
        self.bots[i].body.as_ref()?.target
    }

    /// May its ship fire at that one, from where it is?
    fn could_hit(&self, i: usize, v: &View, uid: u64) -> bool {
        let body = self.bots[i].body.as_ref();
        body.is_some_and(|b| self.can_hit(i, b, v, uid))
    }

    fn set_target(&mut self, i: usize, uid: Option<u64>) {
        if let Some(b) = &mut self.bots[i].body {
            b.target = uid;
        }
    }

    /// What the bots of a map notice, once a second each: raiders, a player with a beacon, the ball.
    pub(crate) fn notice(&mut self, v: &View) {
        let raids = self.contests.raids.iter();
        let here = raids.filter(|(_, r)| r.map == v.map && !r.done && v.now >= r.watch);
        let mut here: Vec<i64> = here.map(|r| *r.0).collect();
        here.sort_unstable();
        for hero in here {
            self.raid_watch(hero, v);
        }
        let carriers = self.contests.carriers.iter();
        let due = carriers.filter(|(_, c)| v.now >= c.watch);
        let mut due: Vec<i64> = due.map(|c| *c.0).collect();
        due.sort_unstable();
        for hero in due {
            self.carrier_watch(hero, v);
        }
        self.ball_watch(v);
    }

    /// `raid_watch`: the company of the X-2 goes for the thief once it has the beacon, before for the raider nearest to it.
    fn raid_watch(&mut self, hero: i64, v: &View) {
        let Some(raid) = self.contests.raids.get_mut(&hero) else {
            return;
        };
        raid.watch = v.now + PLAN_SEC;
        let raid = raid.clone();
        if !self.may("pvp") {
            return;
        }
        let ship = |i: usize| {
            let uid = self.bots[i].uid() as u64;
            let ship = v.scene.ship(PlayerId(uid)).filter(|s| s.alive);
            ship.map(|s| (uid, s.at))
        };
        let lead = ship(raid.lead);
        let party = raid.party.iter().filter_map(|i| ship(*i));
        let nearest = lead
            .into_iter()
            .chain(party)
            .min_by(|a, b| a.1.distance(raid.at).total_cmp(&b.1.distance(raid.at)));
        let thief = lead.filter(|_| raid.carrying);
        let Some((goal, at)) = thief.or(nearest) else {
            return;
        };
        let home = raid.beacon / 10 % 10;
        let mut near = self.free_near(v, at, home, RAID_NOTICE);
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let aimed = near.iter().filter(|n| self.aims_at(n.1) == Some(goal));
        let mut on = aimed.count();
        for (_, i) in near {
            if on >= CARRIER_HUNT {
                break;
            }
            let target = self.aims_at(i);
            if target == Some(goal) {
                continue;
            }
            let duels = target
                .is_some_and(|t| self.pilot_of(t).is_some() && v.scene.ship(PlayerId(t)).is_some());
            // A skilled pilot leaves the escort it fights for the thief.
            let sharp = 0.2 + 0.5 * self.bots[i].skill(Domain::Pvp);
            if duels && !(thief.is_some() && self.r.random() < sharp) {
                continue;
            }
            let b = &self.bots[i];
            let [bold, kind] = ["aggression", "helpfulness"].map(|t| b.trait_of(t));
            let goes = self.r.random() < 0.3 + 0.35 * bold + 0.35 * kind;
            if goes && self.could_hit(i, v, goal) {
                self.set_target(i, Some(goal));
                on += 1;
                if raid.carrying {
                    self.bots[i].tell_team("carrier", v.now);
                }
            }
        }
    }

    /// `carrier_watch`: the beacon's company hunts the player who carries it, the player's company goes for the hunters.
    fn carrier_watch(&mut self, hero: i64, v: &View) {
        let uid = hero as u64;
        let Some(ship) = v.scene.ship(PlayerId(uid)).filter(|s| s.alive) else {
            return;
        };
        let Some(c) = self.contests.carriers.get_mut(&hero) else {
            return;
        };
        c.watch = v.now + PLAN_SEC;
        let c = *c;
        if !self.may("pvp") {
            return;
        }
        let mut hunters = Vec::new();
        if self.may("attack_player") {
            hunters = self.free_near(v, ship.at, c.home, 4000.0);
            hunters.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        let mut on = Vec::new();
        for (_, i) in hunters {
            if on.len() >= CARRIER_HUNT {
                break;
            }
            let keen = 0.3 + 0.6 * self.bots[i].trait_of("aggression");
            let goes = self.aims_at(i) == Some(uid) || self.r.random() < keen;
            if goes && self.could_hit(i, v, uid) {
                self.set_target(i, Some(uid));
                on.push(i);
                self.bots[i].tell_team("carrier", v.now);
            }
        }
        let place = |c: &Crowd, i: usize| {
            let uid = c.bots[i].uid() as u64;
            v.scene.ship(PlayerId(uid)).map(|s| (uid, s.at))
        };
        let foes = on.into_iter().filter_map(|i| place(self, i));
        let foes: Vec<(u64, Pos)> = foes.collect();
        let helpers = self.free_near(v, ship.at, c.company, 3000.0);
        for (_, i) in helpers.into_iter().take(CARRIER_HUNT) {
            let duels = |t: u64| self.pilot_of(t).is_some() && v.scene.ship(PlayerId(t)).is_some();
            if self.aims_at(i).is_some_and(duels) {
                continue;
            }
            let Some((_, me)) = place(self, i) else {
                continue;
            };
            let near = foes.iter();
            let near = near.min_by(|a, b| a.1.distance(me).total_cmp(&b.1.distance(me)));
            let Some(&(foe, _)) = near else { continue };
            let helps = 0.4 + 0.5 * self.bots[i].trait_of("helpfulness");
            if self.could_hit(i, v, foe) && self.r.random() < helps {
                self.set_target(i, Some(foe));
            }
        }
    }

    /// `ctb_think`: the thief flies to the beacon and runs with it, its escorts fire at whoever comes near it -> did it act?
    pub(crate) fn steal(&mut self, i: usize, body: &mut Body, v: &View, hero: i64) -> bool {
        let Some(raid) = self.contests.raids.get(&hero).cloned() else {
            return false;
        };
        if i != raid.lead {
            return self.screen(i, body, v, &raid);
        }
        let now = v.now;
        let attacked = body.attackers.iter().any(|a| now - a.1 < super::HIT_SEC);
        let uid = self.bots[i].uid();
        if !raid.carrying {
            let near = |o: &usize| {
                let uid = self.bots[*o].uid() as u64;
                let ship = v.scene.ship(PlayerId(uid)).filter(|s| s.alive);
                ship.is_some_and(|s| s.at.distance(body.at) < 1200.0)
            };
            if attacked && !raid.party.iter().any(near) {
                return false;
            }
            if body.at.distance(raid.at) > raid.radius * 0.7 {
                body.fly(v, raid.at, 60.0);
                return true;
            }
            if let Some(r) = self.contests.raids.get_mut(&hero) {
                r.carrying = true;
            }
            body.decloak(uid as u64);
            body.acts.push(Act::Afflict {
                target: uid as u64,
                kind: "slow",
                sec: 3600.0,
                value: json!(raid.slow),
                source: "ctb".to_string(),
            });
            let name = self.bots[i].name().to_string();
            self.contests
                .news
                .push((hero, RaidNews::Taken { uid, name }));
            self.bots[i].tell_team("carrier", now);
            return true;
        }
        if attacked {
            self.request(i, body, v, "speed", None);
        }
        let exits = v.ground(self.bots[i].company()).exits.iter();
        let near = exits.min_by(|a, b| a.at.distance(body.at).total_cmp(&b.at.distance(body.at)));
        let Some(at) = near.map(|e| e.at) else {
            return true;
        };
        if at.distance(body.at) > 200.0 {
            body.fly(v, at, 60.0);
            return true;
        }
        if let Some(r) = self.contests.raids.get_mut(&hero) {
            (r.carrying, r.done) = (false, true);
        }
        self.freed(hero, i, true);
        true
    }

    /// An escort's part.
    fn screen(&mut self, i: usize, body: &mut Body, v: &View, raid: &Raid) -> bool {
        let thief = self.bots[raid.lead].uid() as u64;
        let Some(at) = v.scene.ship(PlayerId(thief)).filter(|s| s.alive) else {
            return false;
        };
        let at = at.at;
        let company = self.bots[i].company();
        let near = v.scene.ships.iter().filter(|s| s.faction != company);
        let near = near.filter(|s| s.at.distance(at) < SCREEN && self.may_attack(i, body, v, s));
        let foe = near.min_by(|a, b| a.at.distance(at).total_cmp(&b.at.distance(at)));
        body.target = foe.map(|s| s.player.0);
        match foe {
            Some(s) => self.approach(i, body, v, s.at),
            None => {
                let to = self.bots[i].spot("escort", at, 350.0);
                body.fly(v, to, 150.0);
            }
        }
        true
    }

    // ------------------------------------------------------------ Spaceball
    /// `spaceball_bots`: who plays for the ball, who fires at the company that leads the push, once a second.
    fn ball_watch(&mut self, v: &View) {
        let Some(ball) = self.contests.ball.filter(|b| b.map == v.map) else {
            return;
        };
        if v.now < self.contests.ball_look {
            return;
        }
        let Some(at) = v.scene.alien(lo_core::EntityId(ball.id)).map(|a| a.at) else {
            return;
        };
        self.contests.ball_look = v.now + PLAN_SEC;
        let rules = &self.pack.catalog.extra["spaceball"];
        let (range, chance) = (number(&rules["bot_range"]), number(&rules["bot_chance"]));
        let here: Vec<usize> = self.bodies(v.map).collect();
        let place = |c: &Crowd, i: usize| {
            let ship = v.scene.ship(PlayerId(c.bots[i].uid() as u64));
            ship.filter(|s| s.alive).map(|s| s.at)
        };
        // Those who fire at the ball for the company that leads.
        let leads = here.iter().copied();
        let leads = leads
            .filter(|i| self.aims_at(*i) == Some(ball.id) && self.bots[*i].company() == ball.owner);
        let leads: Vec<(u64, Pos)> = leads
            .filter_map(|i| Some((self.bots[i].uid() as u64, place(self, i)?)))
            .collect();
        for i in here {
            let Some(me) = place(self, i) else { continue };
            let b = &self.bots[i];
            let Some(body) = &b.body else { continue };
            let mut plays = body.mind.ball;
            if plays.is_none_or(|p| v.now >= p.1) {
                let [social, bold, eager] =
                    ["sociability", "aggression", "ambition"].map(|t| b.trait_of(t));
                let want = 0.15 + 0.35 * social + 0.25 * bold + 0.15 * eager;
                let taken = busy(b.goal) || b.goal == Some(Goal::Resting) || !b.en_route.is_empty();
                let joins = !taken && self.r.random() < want;
                plays = Some((joins, v.now + self.r.uniform(JOIN_SEC.0, JOIN_SEC.1)));
                if let Some(body) = &mut self.bots[i].body {
                    body.mind.ball = plays;
                    if !joins && body.target == Some(ball.id) {
                        body.target = None;
                    }
                }
            }
            if !plays.is_some_and(|p| p.0) {
                continue;
            }
            let target = self.aims_at(i);
            // Busy with a pilot: that fight comes first.
            let duels = |t: u64| self.pilot_of(t).is_some_and(|o| place(self, o).is_some());
            if target.is_some_and(duels) {
                continue;
            }
            let (mine, d) = (self.bots[i].company(), me.distance(at));
            let bold = 0.25 + 0.5 * self.bots[i].trait_of("aggression");
            if d <= range && ball.owner != 0 && ball.owner != mine && self.r.random() < bold {
                let near = leads.iter();
                let near = near.min_by(|a, b| a.1.distance(me).total_cmp(&b.1.distance(me)));
                if let Some(&(foe, _)) = near
                    && self.could_hit(i, v, foe)
                {
                    self.set_target(i, Some(foe));
                    continue;
                }
            }
            let ours = ball.owner == mine;
            let chance = chance * if ours { 1.5 } else { 1.0 };
            if target != Some(ball.id) && (d > range || self.r.random() < chance) {
                self.set_target(i, Some(ball.id));
                if ours {
                    self.bots[i].tell_team("goal_push", v.now);
                }
            }
        }
    }
}

/// `raiders_company`: which company a simulated delivery is for, by how many of its pilots could steal a beacon now; 0: none could.
pub fn deliverers(crowd: &Crowd, maps: &[i64], min_level: i64, now: f64) -> [i64; 3] {
    let mut n = [0; 3];
    for i in maps.iter().flat_map(|m| crowd.pilots_on(*m)) {
        let b = &crowd.bots[*i];
        if b.level() >= min_level && b.dead_until <= now {
            n[(b.company() - 1).clamp(0, 2) as usize] += 1;
        }
    }
    n
}
