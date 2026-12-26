//! An idle bot joins a player or a friend for a while: it flies beside them and fires at their target (`ship.start_escort`, `ship.escort`).

use super::{Act, Body, View};
use crate::crowd::Crowd;
use lo_core::PlayerId;
use lo_world::Pos;
use lo_world::scene::SeenShip;
use std::f64::consts::TAU;

const RANGE: f64 = 1600.0;
/// Its place beside its leader.
const BESIDE: f64 = 280.0;

#[derive(Clone, Copy, Debug)]
pub(super) struct Escort {
    leader: u64,
    until: f64,
    angle: f64,
}

impl Body {
    /// Whom it accompanies.
    pub(super) fn escorts(&self, now: f64) -> Option<u64> {
        let e = self.escort.filter(|e| now <= e.until);
        e.map(|e| e.leader)
    }
}

impl Crowd {
    fn escorted<'a>(&self, body: &Body, v: &View<'a>) -> Option<&'a SeenShip> {
        let ship = v.scene.ship(PlayerId(body.escorts(v.now)?));
        ship.filter(|s| s.alive)
    }

    /// The player whose target it helps with: the one it escorts, or of its group (`is_helping`).
    pub(super) fn help(&self, i: usize, body: &mut Body, v: &View) {
        let player = |uid: &u64| self.pilot_of(*uid).is_none();
        let led = body.escorts(v.now).filter(player);
        let whom = led.or_else(|| {
            let group = self.group_of(i)?;
            let mut mates = v.scene.ships.iter().map(|s| s.player.0);
            mates.find(|u| player(u) && group.contains(&(*u as i64)))
        });
        if whom != body.helps {
            body.helps = whom;
            body.acts.push(Act::Help(whom));
        }
    }

    /// Without anything to hunt, now and then: a player near, by its temper and what it thinks of them, or a friend -> it joined one.
    pub(super) fn start_escort(&mut self, i: usize, body: &mut Body, v: &View) -> bool {
        let now = v.now;
        if self.escorted(body, v).is_some() {
            return true;
        }
        if now < body.escort_look {
            return false;
        }
        body.escort_look = now + body.r.uniform(20.0, 40.0);
        let until = now + body.r.uniform(60.0, 180.0);
        let b = &self.bots[i];
        let (me, company) = (b.uid() as u64, b.company());
        let near = |s: &&SeenShip| {
            s.player.0 != me && s.alive && s.faction == company && s.at.distance(body.at) < RANGE
        };
        let near: Vec<&SeenShip> = v.scene.ships.iter().filter(near).collect();
        let keen = (0.3 + b.trait_of("sociability")) * (0.5 + b.trait_of("helpfulness"));
        let mut chosen = None;
        for s in near.iter().filter(|s| self.pilot_of(s.player.0).is_none()) {
            let liked = b.memory.relation(&s.name, now).max(0.0);
            if body.r.random() < 0.08 * keen * (1.0 + 3.0 * liked) {
                chosen = Some((s.player.0, Some(s.name.clone())));
                break;
            }
        }
        if chosen.is_none() {
            let friends = b.memory.allies(0.25, now);
            for s in &near {
                let Some(o) = self.pilot_of(s.player.0) else {
                    continue;
                };
                let known = friends.iter().any(|f| f == self.bots[o].name());
                if known && body.r.random() < 0.3 {
                    chosen = Some((s.player.0, None));
                    break;
                }
            }
        }
        let Some((leader, player)) = chosen else {
            return false;
        };
        let angle = body.r.uniform(0.0, TAU);
        body.escort = Some(Escort {
            leader,
            until,
            angle,
        });
        if let Some(name) = player {
            self.bots[i]
                .memory
                .event(&name, "hunted_together", now, 1.0);
        }
        true
    }

    /// Its leader's target when it is strong enough, else a place beside them -> did it take care of the ship?
    pub(super) fn escort(&mut self, i: usize, body: &mut Body, v: &View) -> bool {
        let Some(s) = self.escorted(body, v) else {
            body.escort = None;
            return false;
        };
        if body.target.is_some() {
            return false;
        }
        let aim = match self.pilot_of(s.player.0) {
            Some(o) => self.bots[o].body.as_ref().and_then(|b| b.target),
            None => s.aim.map(|a| a.0),
        };
        let alien = aim.and_then(|a| v.scene.alien(lo_core::EntityId(a)));
        let worth = self.bots[i].value();
        if let Some(a) = alien.filter(|a| !a.friendly && self.bots[i].can_kill(a, &worth)) {
            body.target = Some(a.id.0);
            return false;
        }
        let angle = body.escort.map_or(0.0, |e| e.angle);
        let to = Pos::new(s.at.x + angle.cos() * BESIDE, s.at.y + angle.sin() * BESIDE);
        if to.distance(body.at) > 200.0 {
            body.fly(v, to, 120.0);
        }
        true
    }
}
