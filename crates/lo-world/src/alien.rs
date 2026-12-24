//! Aliens: their kinds, their state on a map, their pursuit and their wandering (`world.py`'s `npc_think`, the
//! aggressive/notice/keep part; `alien.py`'s abilities come later).

use crate::Pos;
use crate::mover::Mover;
use crate::msg::RewardDelta;
use lo_core::{EntityId, PlayerId};
use serde_json::Value;

/// An alien's kind, as the map data describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AlienKind {
    pub name: String,
    pub hp: i64,
    /// The shield (`npc.json`'s `shield`) and the share of a hit it absorbs (`shield_absorb`).
    pub shield: i64,
    pub shield_absorb: f64,
    pub speed: f64,
    pub damage: i64,
    /// Firing range (`npc.json`: the type's own, else the combat block's).
    pub range: f64,
    /// Seconds between two shots.
    pub period: f64,
    /// What killing one gives the player.
    pub reward: RewardDelta,
    /// The client's `ShipCreateCommand` fields, without `x`/`y` (filled in when it enters a view).
    pub create: Value,
    /// The client's model (`ShipCreateCommand.typeId`), kept for the selection.
    pub model: Value,
    /// The alien type's data (`npc.json`'s `types[tip]`), kept for the selection.
    pub data: Value,
    /// A friendly ship (no chase, no reward) — `npc.json`'s `friendly`.
    pub friendly: bool,
    /// Chases a ship on its own (`world.py: aggressive`).
    pub aggressive: bool,
    /// A wave alien (gate, mode): always after the nearest ship, whatever its aggression and the distance, and it
    /// does not wander (`world.py: n.hunt`).
    pub hunt: bool,
    /// A passive alien (`world.py: n.passive`): does not chase and does not fire (Infiltration's commandos).
    pub passive: bool,
    /// A hidden alien (`world.py: n.hidden`): the client gets `cloaked` and the hit reveals it (`0|n|INV`).
    pub hidden: bool,
    /// The reward multiplier (`n.reward_multiplier`, Infiltration: 2); 0 means 1.
    pub reward_multiplier: f64,
    /// The distance at which it notices a ship (`npc_notice_distance` × `npc_notice`).
    pub notice_distance: f64,
    /// The distance it keeps from its target while firing (`n.keep`).
    pub keep: f64,
    /// Seconds before it comes back after death (0: it does not respawn).
    pub respawn: f64,
    /// A system-managed object (the Spaceball): never moves on its own, never loses HP, never dies.
    pub managed: bool,
    /// The type's key in `npc.json` (`n.tip`), for the summoned helpers' counts.
    pub tip: String,
    /// `alien_abilities.json`'s behaviour of the type (`n.behavior`).
    pub abilities: Value,
}

/// The low-HP flight: the corner it runs to, whether it has parked, and its next regeneration.
#[derive(Clone, Debug)]
pub struct FleeState {
    pub target: Pos,
    pub reload: f64,
    pub park: bool,
}

/// An alien on the map.
pub struct AlienEntity {
    pub id: EntityId,
    pub kind: AlienKind,
    pub hp: i64,
    pub shield: i64,
    pub max_shield: i64,
    /// The type's HP at spawn (the ratios are taken from it).
    pub max_hp: i64,
    /// The ability timers and flags (`n.ab`).
    pub ab: std::collections::HashMap<String, f64>,
    /// The helpers it summoned (`n.children`).
    pub children: std::collections::HashSet<EntityId>,
    /// Summons waiting for their moment: `(due, tip)`.
    pub pending: Vec<(f64, String)>,
    /// When the next summon wave may come.
    pub next_summon: f64,
    /// The kamikaze's wait end and approach deadline (`n.ab['kamikaze']`, `n.ab['approach']`).
    pub kamikaze_at: Option<f64>,
    pub kamikaze_approach: Option<f64>,
    /// The low-HP flight (`n.ab['flee']`).
    pub flee: Option<FleeState>,
    /// When the alien was last hit (`n.last_hit`).
    pub last_hit: f64,
    /// A summoned helper (it does not respawn; it counts for its parent's limits).
    pub summoned: bool,
    pub mover: Mover,
    /// When the alien chooses its next destination (`next_think`, in seconds).
    pub next_think: f64,
    /// When the alien may fire again.
    pub next_shot: f64,
    /// The ship its laser is on: the client must be told when it ends (`alien_ceasefire`).
    pub firing: Option<PlayerId>,
    /// The damage of the shots that hit since the last second, and when it goes out as one hit (`npc_hit_tick`).
    pub pending_hit: Option<(f64, PlayerId, i64)>,
    /// The ship it is chasing (`world.py: engaged`); set by aggression or by being hit.
    pub engaged: Option<PlayerId>,
    /// The destination of its last move and its duration (`MoveCommand.timeToTarget`), 0 when it stands still.
    pub goal: Option<(f64, f64, i64)>,
    /// Its timed effects (`status_effects.py`: slow, frozen, poison, damage bonus …).
    pub effects: lo_core::status_effects::Effects,
    /// The effect of the rocket in flight (`items.json` `rockets`: Hexor's `slow`/`frozen`), applied on impact.
    pub rocket_effect: Option<Value>,
}

impl AlienEntity {
    /// A fresh alien at `pos`.
    pub fn new(id: EntityId, kind: AlienKind, pos: Pos) -> AlienEntity {
        AlienEntity {
            id,
            hp: kind.hp,
            max_hp: kind.hp,
            shield: kind.shield,
            max_shield: kind.shield,
            kind,
            mover: Mover::new(pos.x, pos.y),
            next_think: 0.0,
            next_shot: 0.0,
            firing: None,
            pending_hit: None,
            engaged: None,
            goal: None,
            ab: std::collections::HashMap::new(),
            children: std::collections::HashSet::new(),
            pending: Vec::new(),
            next_summon: 0.0,
            kamikaze_at: None,
            kamikaze_approach: None,
            flee: None,
            last_hit: 0.0,
            summoned: false,
            effects: lo_core::status_effects::Effects::new(),
            rocket_effect: None,
        }
    }

    /// Its speed: the matched player's speed (`player_speed`) or the type's own (`n.speed`).
    fn speed(&self) -> f64 {
        self.ab.get("speed").copied().unwrap_or(self.kind.speed)
    }

    pub fn pos(&self, now: f64) -> Pos {
        let (x, y) = self.mover.pos(now);
        Pos::new(x, y)
    }

    /// `alien.think`: chase the ship it noticed (or the one that hit it), else wander to a nearby point every few
    /// seconds. Returns `true` when it chose a new destination (the map then sends the `MoveCommand`).
    pub fn think(
        &mut self,
        now: f64,
        rng: &mut lo_core::Rng,
        w: f64,
        h: f64,
        ships: &[(PlayerId, Pos)],
    ) -> bool {
        if self.kind.managed || self.flee.as_ref().is_some_and(|f| f.park) {
            return false;
        }
        if self.effects.frozen(now) {
            // frozen: it neither moves nor chooses a new destination
            self.next_think = now + 0.5;
            self.goal = None;
            return false;
        }
        if now < self.next_think {
            return false;
        }
        let here = self.pos(now);
        let nearest = ships
            .iter()
            .min_by(|a, b| a.1.distance(here).total_cmp(&b.1.distance(here)));
        // The target: the ship it chases, or an aggressive alien's nearest ship within its notice distance.
        let mut target = self
            .engaged
            .and_then(|p| ships.iter().find(|(q, _)| *q == p).map(|(_, pos)| *pos));
        if self.kind.passive {
            // a passive commando only wanders; it never notices, chases or fires
        } else if self.kind.hunt {
            // a wave alien goes after the nearest ship, wherever it is
            match nearest {
                Some((player, pos)) => {
                    self.engaged = Some(*player);
                    target = Some(*pos);
                }
                None => {
                    self.next_think = now + 1.0;
                    self.goal = None;
                    return false;
                }
            }
        }
        if !self.kind.passive
            && target.is_none()
            && self.kind.aggressive
            && let Some((player, pos)) = nearest
            && pos.distance(here) <= self.kind.notice_distance
        {
            self.engaged = Some(*player);
            target = Some(*pos);
        }
        if let Some(ship) = target {
            let d = ship.distance(here);
            if d > 2500.0 && !self.kind.hunt {
                // the player fled: let go of the chase (`disengage`); a wave alien never does
                self.engaged = None;
            } else {
                let keep = self.kind.keep.max(1.0);
                let near = keep + 150.0;
                if d > near && d > 0.0 {
                    if self.speed() <= 0.0 || self.effects.immobile(now) {
                        // immobile (Cubikon, Behemoth) or held in place (Aurum cannon): it fires from where it stands
                        self.next_think = now + 1.0;
                        self.goal = None;
                        return false;
                    }
                    let (ux, uy) = ((here.x - ship.x) / d, (here.y - ship.y) / d);
                    let tx = (ship.x + ux * keep).clamp(300.0, w - 300.0);
                    let ty = (ship.y + uy * keep).clamp(300.0, h - 300.0);
                    let speed = self.speed().max(1.0) * self.effects.speed_factor(now);
                    let ms = self
                        .mover
                        .go(tx, ty, speed.max(1.0), now, Some((here.x, here.y)));
                    self.next_think = now + 1.0;
                    self.goal = Some((tx, ty, ms));
                    return true;
                }
                // in position: fire (the map's shot loop), do not wander away
                self.next_think = now + 1.0;
                self.goal = None;
                return false;
            }
        }
        // Wander: a nearby point every few seconds (`think`, the wander branch).
        if self.speed() <= 0.0 {
            self.next_think = now + 3600.0;
            self.goal = None;
            return false;
        }
        // A follower wanders around its guard target (`alien.follow`), the others around themselves.
        let (cx, cy) = match (self.ab.get("guard_x"), self.ab.get("guard_y")) {
            (Some(x), Some(y)) => (*x, *y),
            _ => (here.x, here.y),
        };
        let lo = self.ab.get("guard_lo").copied().unwrap_or(0.0);
        let hi = self.ab.get("guard_hi").copied().unwrap_or(400.0);
        let angle = rng.uniform(0.0, std::f64::consts::TAU);
        let dist = rng.uniform(lo, hi.max(lo));
        let tx = (cx + angle.cos() * dist).clamp(300.0, w - 300.0);
        let ty = (cy + angle.sin() * dist).clamp(300.0, h - 300.0);
        let speed = self.speed().max(1.0) * self.effects.speed_factor(now);
        let ms = self
            .mover
            .go(tx, ty, speed.max(1.0), now, Some((here.x, here.y)));
        self.next_think = now + rng.uniform(2.0, 6.0);
        self.goal = Some((tx, ty, ms));
        true
    }
}

#[cfg(test)]
mod effect_tests {
    use super::*;
    use lo_core::EntityId;
    use serde_json::Map;

    fn kind() -> AlienKind {
        AlienKind {
            speed: 100.0,
            ..AlienKind::default()
        }
    }

    #[test]
    fn a_frozen_alien_does_not_move() {
        let mut a = AlienEntity::new(EntityId(1), kind(), Pos::new(1000.0, 1000.0));
        a.effects.add(
            "frozen",
            10.0,
            serde_json::json!(1.0),
            None,
            0.0,
            Map::new(),
        );
        let mut rng = lo_core::Rng::seeded(1);
        assert!(!a.think(1.0, &mut rng, 20000.0, 20000.0, &[]));
        assert!(a.goal.is_none());
    }

    #[test]
    fn a_held_alien_fires_from_where_it_stands() {
        let mut a = AlienEntity::new(EntityId(1), kind(), Pos::new(1000.0, 1000.0));
        a.engaged = Some(PlayerId(1));
        a.effects.add(
            "immobile",
            3.0,
            serde_json::json!(1.0),
            Some("aurum"),
            0.0,
            Map::new(),
        );
        let ships = [(PlayerId(1), Pos::new(2500.0, 1000.0))];
        let mut rng = lo_core::Rng::seeded(1);
        assert!(!a.think(1.0, &mut rng, 20000.0, 20000.0, &ships));
        assert!(a.goal.is_none());
        // still engaged and not frozen: the shot loop goes on; it chases again once the hold is over
        assert_eq!(a.engaged, Some(PlayerId(1)));
        assert!(!a.effects.frozen(1.0));
        assert!(a.think(4.0, &mut rng, 20000.0, 20000.0, &ships));
    }

    #[test]
    fn a_slowed_alien_moves_later() {
        let mut fast = AlienEntity::new(EntityId(1), kind(), Pos::new(1000.0, 1000.0));
        let mut slow = AlienEntity::new(EntityId(1), kind(), Pos::new(1000.0, 1000.0));
        slow.effects
            .add("slow", 10.0, serde_json::json!(0.5), None, 0.0, Map::new());
        let mut r1 = lo_core::Rng::seeded(7);
        let mut r2 = lo_core::Rng::seeded(7);
        assert!(fast.think(1.0, &mut r1, 20000.0, 20000.0, &[]));
        assert!(slow.think(1.0, &mut r2, 20000.0, 20000.0, &[]));
        let f = fast.goal.expect("fast goal").2;
        let s = slow.goal.expect("slow goal").2;
        assert!(s > f, "slow move {s} ms should exceed {f} ms");
    }
}
