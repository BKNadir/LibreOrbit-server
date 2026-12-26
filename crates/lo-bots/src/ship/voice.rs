//! What happens on the map and reaches the chat: a call for help, something seen nearby, the trail of a hunted pilot (`bot/ship.py`).

use super::{Body, View};
use crate::crowd::Crowd;
use crate::talk::chat::Cry;
use lo_core::EntityId;
use lo_world::Pos;
use serde_json::{Value, json};

/// Under fire below this share it calls its clan or its group.
const CALL_HP: f64 = 0.45;
const CALL_SEC: f64 = 600.0;
/// A pilot this many levels above it is asked for help at most once an hour, with this chance at each look.
const STRONG_LEVELS: i64 = 3;
const STRONG_SEC: f64 = 3600.0;
const STRONG_P: f64 = 0.08;
/// What it sees around it.
const WITNESS_RANGE: f64 = 1500.0;
const TRAIL_SEC: f64 = 30.0;

impl Crowd {
    pub(super) fn ask_for_help(&mut self, i: usize, body: &mut Body, v: &View, ratio: f64) {
        if !self.talk.open || !self.may("assist") {
            return;
        }
        let now = v.now;
        let hit = !body.attackers(now).is_empty();
        let b = &self.bots[i];
        let mates = || b.has_clan() || self.society.squad(b.uid()).is_some();
        if hit && ratio < CALL_HP && now - b.social.called_at > CALL_SEC && mates() {
            self.bots[i].social.called_at = now;
            return self.call_for_help(i);
        }
        let on_boss = body.target.and_then(|t| v.scene.alien(EntityId(t)));
        let hard = on_boss.is_some_and(|a| a.boss) || hit && ratio < 0.6;
        if !hard || now - b.social.asked_at < STRONG_SEC || body.r.random() > STRONG_P {
            return;
        }
        let b = &self.bots[i];
        let clan = b.int("clan");
        for s in &v.scene.ships {
            let uid = s.player.0;
            let near = s.alive && s.at.distance(body.at) < WITNESS_RANGE;
            if !near || self.pilot_of(uid).is_some() {
                continue;
            }
            let ours = s.faction == b.company()
                || clan != 0 && (clan == s.clan || self.society.relation(clan, s.clan) == 1);
            let level = self.society.person(uid as i64).map_or(1, |p| p.level);
            if ours && level >= b.level() + STRONG_LEVELS {
                let cry = Cry::Strong {
                    uid: uid as i64,
                    name: s.name.clone(),
                };
                self.bots[i].social.asked_at = now;
                self.talk.cries.push((i, cry));
                return;
            }
        }
    }

    /// The one it was sent after flew to another map: it follows -> is it on its way?
    pub(super) fn trail(&mut self, i: usize, body: &mut Body, v: &View) -> bool {
        let now = v.now;
        let order = self.hunted(i, now);
        if let Some((name, _)) = &order {
            self.bots[i].plan.name = Some(name.clone());
        }
        let Some(name) = self.bots[i].plan.name.clone() else {
            return false;
        };
        let low = name.to_lowercase();
        let here = |s: &lo_world::scene::SeenShip| s.alive && s.name.to_lowercase() == low;
        if now < body.trail_at || v.scene.ships.iter().any(here) {
            return false;
        }
        let there = self.person_named(&name).filter(|p| p.online && p.map != 0);
        let Some(map) = there.map(|p| p.map).filter(|m| *m != v.map) else {
            return false;
        };
        if self.distance(i, map) >= 99 {
            return false;
        }
        body.trail_at = now + TRAIL_SEC;
        self.bots[i].plan.map = Some(map);
        self.go(i, map, now);
        true
    }

    /// A bot destroyed a boss.
    pub fn boss_killed(&mut self, i: usize, map: i64, at: Pos, name: &str, now: f64) {
        let b = &mut self.bots[i];
        b.event_at("i_killed_boss", now, json!({"name": name}));
        let what = json!({"sub": "boss", "name": name, "who": b.name()});
        self.witness(map, at, Some(i), &what, now);
    }

    /// Something happened on a map: "boss", "player_died" or "spawn". At most two of the bots nearby talk about it.
    pub fn witness(&mut self, map: i64, at: Pos, exclude: Option<usize>, what: &Value, now: f64) {
        if !self.talk.open {
            return;
        }
        let mut left = 2;
        for b in &mut self.bots {
            let here = b.map() == map && Some(b.slot) != exclude;
            let near = |p: Pos| p.distance(at) <= WITNESS_RANGE;
            if left == 0 || !here || !b.body.as_ref().is_some_and(|x| near(x.at)) {
                continue;
            }
            if self.r.random() <= 0.35 * b.trait_of("talkativeness") {
                b.event_at("witness", now, what.clone());
                left -= 1;
            }
        }
    }
}
