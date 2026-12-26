//! With a group's leader or a duel's rival on the map (`Group.concrete`, `Duel.concrete`).

use super::{Body, View};
use crate::crowd::Crowd;
use crate::society::orders::NEAR_HERO;
use lo_core::PlayerId;
use lo_world::Pos;

/// The reach of the lasers.
const RANGE: f64 = 700.0;

impl Crowd {
    /// It fires at the player's target, else hunts the aliens of the order near them, and stays close -> did it take care of the ship?
    pub(super) fn beside_leader(&mut self, i: usize, body: &mut Body, v: &View) -> bool {
        let leader = self.bots[i].plan.leader;
        let leader = leader.filter(|u| self.pilot_of(*u as u64).is_none());
        let hero = leader.and_then(|u| v.scene.ship(PlayerId(u as u64)));
        let Some(hero) = hero.filter(|s| s.alive) else {
            return false;
        };
        let aim = hero.aim.filter(|_| hero.firing);
        if let Some(a) = aim.and_then(|a| v.scene.alien(a)) {
            body.target = Some(a.id.0);
        }
        if body.target.is_none()
            && let Some(order) = self.order(i, v.now)
        {
            let wanted = v.scene.aliens.iter();
            let wanted = wanted.filter(|a| !a.hidden && order.aliens.contains(&a.tip));
            let near = wanted.map(|a| (a.at.distance(hero.at), a.id.0));
            let near = near.filter(|a| a.0 < NEAR_HERO);
            if let Some((_, id)) = near.min_by(|a, b| a.0.total_cmp(&b.0)) {
                body.target = Some(id);
                return false;
            }
        }
        if body.target.is_some() || hero.at.distance(body.at) <= RANGE {
            return false;
        }
        let to = body.scattered(hero.at, 300.0);
        body.fly(v, to, 150.0);
        true
    }

    /// The rival is here: to them; in sight it takes them for its target.
    pub(super) fn beside_rival(&mut self, i: usize, body: &mut Body, v: &View) -> bool {
        let Some(name) = self.bots[i].plan.name.as_ref().map(|n| n.to_lowercase()) else {
            return false;
        };
        let mut ships = v.scene.ships.iter();
        let rival = ships.find(|s| s.alive && s.name.to_lowercase() == name);
        let Some(rival) = rival.filter(|s| s.at.distance(body.at) > 500.0) else {
            return false;
        };
        let to = body.scattered(rival.at, 200.0);
        body.fly(v, to, 150.0);
        true
    }
}

impl Body {
    /// Somewhere around a place.
    fn scattered(&mut self, at: Pos, by: f64) -> Pos {
        let x = at.x + self.r.uniform(-by, by);
        Pos::new(x, at.y + self.r.uniform(-by, by))
    }
}
