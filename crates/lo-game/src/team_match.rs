//! What the bots' task needs of a player's team match, Team Deathmatch or Sector Control.

use crate::deathmatch::{self, Pilot};
use crate::sector_control::{self, Sector};
use lo_core::pyrandom::Random;
use std::collections::HashSet;

/// The control points of a match, and how it goes for each company.
#[derive(Clone, Debug, Default)]
pub struct Front {
    pub points: Vec<Sector>,
    pub radius: f64,
    /// The companies still in it, with how many points each holds.
    pub held: Vec<(i64, i64)>,
    pub tickets: [f64; 3],
    /// The damage bonus of each company behind.
    pub bonus: [f64; 3],
    /// From then on the tickets melt faster.
    pub late_at: f64,
}

pub trait TeamMatch: Send {
    fn hero(&self) -> i64;
    fn hero_name(&self) -> String;
    fn map(&self) -> i64;
    /// The hero's company first.
    fn companies(&self) -> Vec<i64>;
    fn pilots(&self) -> Vec<Pilot>;
    fn spawn(&self, company: i64) -> (f64, f64);
    /// Of the start area.
    fn radius(&self) -> f64;
    fn attack_at(&self) -> f64;
    fn over(&self) -> bool;
    fn winner(&self) -> Option<i64>;
    /// Companies that are out before the end: their bots go home.
    fn out(&self) -> Vec<i64> {
        Vec::new()
    }
    /// How long its bots are kept at least.
    fn hold(&self, now: f64) -> f64;
    fn set_online(&mut self, online: HashSet<i64>);
    /// The bots that should have a ship on the map now.
    fn roster(&self, now: f64) -> Vec<i64>;
    fn arrival(&self, company: i64, rng: &mut Random) -> (f64, f64);
    /// How long nobody can hurt a new ship; `spot`: as after a repair on the spot.
    fn protection(&self, uid: i64, spot: f64, now: f64) -> f64;
    /// Kills and deaths.
    fn score(&self, uid: i64) -> (i64, i64);
    fn hit(&mut self, _from: i64, _to: i64, _damage: i64) {}
    fn bot_fell(&mut self, uid: i64, by: Option<i64>, rng: &mut Random, now: f64);
    /// The mode's short name.
    fn mode(&self) -> &'static str;
    /// A kill pays as on any map.
    fn pays(&self) -> bool {
        false
    }
    /// The hull the start area gives back each second.
    fn home_repair(&self) -> f64 {
        0.0
    }
    fn front(&self) -> Option<Front> {
        None
    }
}

impl TeamMatch for deathmatch::Match {
    fn hero(&self) -> i64 {
        self.hero
    }
    fn hero_name(&self) -> String {
        self.player.name.clone()
    }
    fn map(&self) -> i64 {
        self.map
    }
    fn companies(&self) -> Vec<i64> {
        vec![self.own, self.opp]
    }
    fn pilots(&self) -> Vec<Pilot> {
        let bots = self.bots.iter();
        bots.map(|(uid, s)| Pilot {
            uid: *uid,
            name: s.name.clone(),
            company: s.company,
        })
        .collect()
    }
    fn spawn(&self, company: i64) -> (f64, f64) {
        self.spawn(company)
    }
    fn radius(&self) -> f64 {
        self.start_radius()
    }
    fn attack_at(&self) -> f64 {
        self.attack_at
    }
    fn over(&self) -> bool {
        self.over
    }
    fn winner(&self) -> Option<i64> {
        self.winner
    }
    fn hold(&self, now: f64) -> f64 {
        self.left(now) + 900.0
    }
    fn set_online(&mut self, online: HashSet<i64>) {
        self.online = online;
    }
    fn roster(&self, now: f64) -> Vec<i64> {
        self.roster(now)
    }
    fn arrival(&self, company: i64, rng: &mut Random) -> (f64, f64) {
        self.scattered(company, None, rng)
    }
    fn protection(&self, uid: i64, _spot: f64, now: f64) -> f64 {
        self.protection(uid, now)
    }
    fn score(&self, uid: i64) -> (i64, i64) {
        self.bot(uid).map_or((0, 0), |s| (s.kills, s.deaths))
    }
    fn hit(&mut self, from: i64, to: i64, damage: i64) {
        self.hit(from, to, damage);
    }
    fn bot_fell(&mut self, uid: i64, by: Option<i64>, rng: &mut Random, now: f64) {
        self.bot_fell(uid, by, rng, now);
    }
    fn mode(&self) -> &'static str {
        "tdm"
    }
}

impl TeamMatch for sector_control::Match {
    fn hero(&self) -> i64 {
        self.hero
    }
    fn hero_name(&self) -> String {
        self.player.name.clone()
    }
    fn map(&self) -> i64 {
        self.map
    }
    fn companies(&self) -> Vec<i64> {
        let others = self.companies.iter().copied().filter(|c| *c != self.own);
        std::iter::once(self.own).chain(others).collect()
    }
    fn pilots(&self) -> Vec<Pilot> {
        let bots = self.bots.iter();
        bots.map(|(uid, s)| Pilot {
            uid: *uid,
            name: s.name.clone(),
            company: s.company,
        })
        .collect()
    }
    fn spawn(&self, company: i64) -> (f64, f64) {
        self.spawn(company)
    }
    fn radius(&self) -> f64 {
        self.rule("home_radius")
    }
    fn attack_at(&self) -> f64 {
        self.attack_at
    }
    fn over(&self) -> bool {
        self.over
    }
    fn winner(&self) -> Option<i64> {
        self.winner
    }
    fn out(&self) -> Vec<i64> {
        self.out.iter().copied().collect()
    }
    fn hold(&self, _now: f64) -> f64 {
        3600.0
    }
    fn set_online(&mut self, online: HashSet<i64>) {
        self.online = online;
    }
    fn roster(&self, now: f64) -> Vec<i64> {
        self.roster(now)
    }
    fn arrival(&self, company: i64, rng: &mut Random) -> (f64, f64) {
        self.scattered(company, None, rng)
    }
    fn protection(&self, uid: i64, spot: f64, now: f64) -> f64 {
        self.protection(uid, spot, now)
    }
    fn score(&self, uid: i64) -> (i64, i64) {
        self.bot(uid).map_or((0, 0), |s| (s.kills, s.deaths))
    }
    fn bot_fell(&mut self, uid: i64, by: Option<i64>, rng: &mut Random, now: f64) {
        self.bot_fell(uid, by, rng, now);
    }
    fn mode(&self) -> &'static str {
        "sc"
    }
    fn pays(&self) -> bool {
        true
    }
    fn home_repair(&self) -> f64 {
        self.rule("home_repair")
    }
    fn front(&self) -> Option<Front> {
        Some(Front {
            points: self.sectors.clone(),
            radius: self.rule("sector_radius"),
            held: self.held(),
            tickets: self.tickets,
            bonus: sector_control::COMPANIES.map(|c| self.underdog(c)),
            late_at: self.started_at + self.rule("late_sec"),
        })
    }
}
