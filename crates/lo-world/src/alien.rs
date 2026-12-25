//! Aliens: their kinds, their state on a map, their pursuit and their wandering (`world.py`'s `npc_think`, the
//! aggressive/notice/keep part; `alien.py`'s abilities come later).

use crate::Pos;
use crate::mover::Mover;
use crate::msg::{PeaceZone, RewardDelta, Stance};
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
    /// A gate map's wave alien (`n.gate`): at low hull it flees to a corner, and it steps back onto its circle.
    pub gate: bool,
    /// The wave's boss (`Run.keep`): it does not flee.
    pub permanent: bool,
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
    /// `passive_follow`: a peaceful alien wanders towards a ship (distance, nearby, spread).
    pub follow: Option<(f64, f64, f64)>,
    /// Seconds before it comes back after death (0: it does not respawn).
    pub respawn: f64,
    /// A system-managed object (the Spaceball): never moves on its own, never loses HP, never dies.
    pub managed: bool,
    /// The type's key in `npc.json` (`n.tip`), for the summoned helpers' counts.
    pub tip: String,
    /// `alien_abilities.json`'s behaviour of the type (`n.behavior`).
    pub abilities: Value,
}

/// A wave alien this far off its circle steps back onto it.
const RING_SLACK: f64 = 10.0;

/// The low-HP flight: the corner it runs to, whether it has parked, and its next regeneration.
#[derive(Clone, Debug)]
pub struct FleeState {
    pub target: Pos,
    pub reload: f64,
    pub park: bool,
}

/// A ship as the aliens see it.
#[derive(Clone, Debug)]
pub struct Prey {
    pub player: PlayerId,
    pub pos: Pos,
    pub stance: Stance,
}

/// `path_near_zone`: the way goes through a zone; an alien already inside may leave outwards.
pub(crate) fn crosses(zones: &[&PeaceZone], from: Pos, to: Pos) -> bool {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let len2 = dx * dx + dy * dy;
    zones.iter().any(|z| {
        let t = if len2 > 0.0 {
            (((z.x - from.x) * dx + (z.y - from.y) * dy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let near = (from.x + t * dx - z.x).hypot(from.y + t * dy - z.y);
        let start = (from.x - z.x).hypot(from.y - z.y);
        near < z.r && !(start < z.r && t == 0.0 && (to.x - z.x).hypot(to.y - z.y) > start)
    })
}

pub(crate) fn near_zone(zones: &[&PeaceZone], p: Pos, margin: f64) -> bool {
    zones.iter().any(|z| z.holds(p.x, p.y, margin))
}

/// `spot_away`: a point of the map away from the zones and the ship.
fn spot_away(
    rng: &mut lo_core::Rng,
    w: f64,
    h: f64,
    zones: &[&PeaceZone],
    ship: Option<Pos>,
) -> Pos {
    let mut best = None;
    for _ in 0..20 {
        let mut p = Pos::new(w / 2.0, h / 2.0);
        for _ in 0..50 {
            let q = Pos::new(
                rng.uniform(600.0, (w - 600.0).max(600.0)),
                rng.uniform(600.0, (h - 600.0).max(600.0)),
            );
            if !near_zone(zones, q, 700.0) {
                p = q;
                break;
            }
        }
        if ship.is_none_or(|s| s.distance(p) > 3000.0) {
            return p;
        }
        best = best.or(Some(p));
    }
    best.unwrap_or(Pos::new(w / 2.0, h / 2.0))
}

impl AlienKind {
    /// Its data with its type (`tip`), for the session of the pilot who destroyed it.
    pub(crate) fn tagged(&self) -> Value {
        let mut d = self.data.clone();
        d["tip"] = self.tip.clone().into();
        d
    }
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
    /// Who tagged it and when they last hit it.
    pub tag: Option<(PlayerId, f64)>,
    /// The damage of each pilot, for an alien fought together.
    pub dealt: Vec<(PlayerId, i64)>,
    /// All the damage it took (`damage_hook`).
    pub taken: i64,
    /// The pilot whose poison works in it.
    pub poisoner: Option<lo_core::PlayerId>,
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
    /// Not one of the map's own population (a mode's, an event's): it does not flee when its hull is low.
    pub visitor: bool,
    pub mover: Mover,
    /// When the alien chooses its next destination (`next_think`, in seconds).
    pub next_think: f64,
    /// When the alien may fire again.
    pub next_shot: f64,
    /// It waits at its place: the radius that wakes it, its group.
    pub ambush: Option<(f64, u64)>,
    /// The angle it comes from and the distance it keeps, its own for its whole life (`n.spread`, `n.keep`).
    pub post: Option<(f64, f64)>,
    /// It gave up a chase: at its next move it goes far away (`n.flee`), or it waits at the edge of this zone (`n.park`).
    pub leaving: bool,
    pub parked: Option<(f64, f64)>,
    /// No new chase before this (`n.blocked`).
    pub blocked: f64,
    /// The pilot who has just escaped it, for the message.
    pub escaped: Option<PlayerId>,
    /// The ship its laser is on: the client must be told when it ends (`alien_ceasefire`).
    pub firing: Option<PlayerId>,
    /// The damage of the shots that hit since the last second, and when it goes out as one hit (`npc_hit_tick`).
    pub pending_hit: Option<(f64, PlayerId, i64)>,
    /// The ship it is chasing (`world.py: engaged`); set by aggression or by being hit.
    pub engaged: Option<PlayerId>,
    /// A roaming alien flies straight there, to arrive at that time; it chases nobody (`n.route`).
    pub route: Option<(Pos, f64)>,
    /// Protected by its escort: no damage.
    pub guard: bool,
    /// Its hull does not go below this (`hp_floor`).
    pub floor: i64,
    /// The share of the damage it does not take.
    pub reduce: f64,
    /// The destination of its last move and its duration (`MoveCommand.timeToTarget`), 0 when it stands still.
    pub goal: Option<(f64, f64, i64)>,
    /// Its timed effects (`status_effects.py`: slow, frozen, poison, damage bonus …).
    pub effects: lo_core::status_effects::Effects,
    /// The effect of the rocket in flight (`items.json` `rockets`: Hexor's `slow`/`frozen`), applied on impact.
    pub rocket_effect: Option<Value>,
    /// Effects sent again each time it comes into view (`n.images`).
    pub images: Vec<crate::msg::OutPacket>,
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
            ambush: None,
            post: None,
            leaving: false,
            parked: None,
            blocked: 0.0,
            escaped: None,
            firing: None,
            pending_hit: None,
            engaged: None,
            route: None,
            guard: false,
            floor: 0,
            reduce: 0.0,
            goal: None,
            ab: std::collections::HashMap::new(),
            children: std::collections::HashSet::new(),
            tag: None,
            dealt: Vec::new(),
            taken: 0,
            poisoner: None,
            pending: Vec::new(),
            next_summon: 0.0,
            kamikaze_at: None,
            kamikaze_approach: None,
            flee: None,
            last_hit: 0.0,
            summoned: false,
            visitor: false,
            effects: lo_core::status_effects::Effects::new(),
            rocket_effect: None,
            images: Vec::new(),
        }
    }

    /// Its speed: the matched player's speed (`player_speed`) or the type's own (`n.speed`).
    pub(crate) fn speed(&self) -> f64 {
        self.ab.get("speed").copied().unwrap_or(self.kind.speed)
    }

    pub fn pos(&self, now: f64) -> Pos {
        let (x, y) = self.mover.pos(now);
        Pos::new(x, y)
    }

    fn go(&mut self, to: Pos, speed: f64, now: f64) -> i64 {
        let here = self.pos(now);
        let v = (speed * self.effects.speed_factor(now)).max(1.0);
        let ms = self.mover.go(to.x, to.y, v, now, Some((here.x, here.y)));
        self.goal = Some((to.x, to.y, ms));
        ms
    }

    /// `stop_npc_motion`.
    fn stop(&mut self, now: f64) -> bool {
        let here = self.pos(now);
        self.mover
            .go(here.x, here.y, 1.0, now, Some((here.x, here.y)));
        self.goal = Some((here.x, here.y, 0));
        self.next_think = now + 2.0;
        true
    }

    /// `disengage`.
    fn disengage(&mut self, now: f64, leave: bool) {
        self.escaped = self.engaged.take();
        self.leaving = leave;
        self.parked = None;
        self.next_think = now;
    }

    /// Counts the damage it takes and loses nothing (Plutus' tower).
    pub(crate) fn unbreakable(&self) -> bool {
        self.kind.data["unbreakable"] == true
    }

    /// Plutus' runaway: it never fires, it keeps away (`flee_step`).
    pub fn runs_away(&self) -> bool {
        self.kind.data["fugitive"] == true
    }

    /// `npc_think`: chase the ship it noticed (or the one that hit it) unless a zone protects it, else wander to a nearby point.
    /// Returns `true` when it chose a new destination (the map then sends the `MoveCommand`).
    pub fn think(
        &mut self,
        now: f64,
        rng: &mut lo_core::Rng,
        w: f64,
        h: f64,
        ships: &[Prey],
    ) -> bool {
        // the low-HP flight has its own moves (`alien.low_health`)
        if self.kind.managed || self.kind.friendly || self.ambush.is_some() || self.flee.is_some() {
            return false;
        }
        if self.runs_away() {
            self.engaged = None;
            return false;
        }
        let zones: Vec<&PeaceZone> = ships.iter().flat_map(|s| s.stance.zones.iter()).collect();
        let here = self.pos(now);
        let in_map = |x: f64, y: f64| {
            Pos::new(
                x.clamp(300.0, (w - 300.0).max(300.0)),
                y.clamp(300.0, (h - 300.0).max(300.0)),
            )
        };
        let hunt = self.kind.hunt && !self.kind.passive;
        let frozen = self.effects.frozen(now);
        let nearest = |cloaked: bool| {
            ships
                .iter()
                .filter(|s| !s.stance.safe() && (cloaked || !s.stance.cloaked))
                .min_by(|a, b| a.pos.distance(here).total_cmp(&b.pos.distance(here)))
        };
        if self.kind.passive {
            self.engaged = None;
        } else if hunt && now >= self.next_think {
            // a wave alien goes after the nearest ship, wherever it is; it goes on after one that hides
            let chased =
                nearest(false).or_else(|| nearest(true).filter(|s| self.engaged == Some(s.player)));
            if let Some(s) = chased {
                self.engaged = Some(s.player);
            }
        } else if self.engaged.is_none()
            && self.kind.aggressive
            && now >= self.blocked
            && let Some(s) = nearest(false)
            && s.pos.distance(here) < self.kind.notice_distance
            && !near_zone(&zones, here, 0.0)
        {
            self.engaged = Some(s.player);
            self.next_think = self.next_think.min(now);
        }
        // it lets go of a ship that fled, or that a zone protects
        if let Some(p) = self.engaged {
            let far = (self.kind.notice_distance * 1.1).max(2500.0);
            match ships.iter().find(|s| s.player == p) {
                None => self.disengage(now, !hunt),
                Some(s) if s.stance.safe() || (!hunt && s.pos.distance(here) > far) => {
                    self.disengage(now, !hunt);
                    if let Some(z) = s.stance.peace
                        && s.stance.safe()
                        && !s.stance.gone
                        && !hunt
                        && !frozen
                        && self.speed() > 0.0
                    {
                        // `park_at_zone`: it waits just outside the zone, then goes away
                        let a = (here.y - z.y).atan2(here.x - z.x);
                        let edge = z.r + rng.uniform(90.0, 150.0);
                        let to = Pos::new(z.x + a.cos() * edge, z.y + a.sin() * edge);
                        if in_map(to.x, to.y) == to
                            && !near_zone(&zones, to, 0.0)
                            && !crosses(&zones, here, to)
                        {
                            self.leaving = false;
                            self.parked = Some((z.x, z.y));
                            let ms = self.go(to, self.speed(), now);
                            self.next_think =
                                now + (ms as f64 / 1000.0).max(rng.uniform(6.0, 13.0));
                            return true;
                        }
                    }
                }
                Some(_) => {}
            }
        }
        if frozen {
            // frozen: it neither moves nor chooses a new destination
            self.goal = None;
            return false;
        }
        if now < self.next_think {
            return false;
        }
        if let Some((to, until)) = self.route {
            self.next_think = now + 10.0;
            let left = to.distance(here);
            if left <= 50.0 || self.effects.immobile(now) {
                self.goal = None;
                return false;
            }
            let speed = (left / (until - now).max(1.0)).max(30.0).min(self.speed());
            self.go(to, speed, now);
            return true;
        }
        if let Some(p) = self.engaged
            && let Some(s) = ships.iter().find(|s| s.player == p)
        {
            let ship = s.pos;
            let d = ship.distance(here);
            let (spread, own) = *self
                .post
                .get_or_insert_with(|| (rng.uniform(-0.8, 0.8), rng.uniform(90.0, 310.0)));
            let keep = if hunt && self.kind.keep > 0.0 {
                self.kind.keep
            } else {
                own
            };
            // a shorter firing range (panel): it comes closer
            let base = self.kind.data.get("range").and_then(Value::as_f64);
            let k = (self.kind.range / base.unwrap_or(450.0)).clamp(0.05, 1.0);
            let (keep, near) = (keep * k, (keep + 150.0).min(450.0) * k);
            self.next_think = now + 1.0;
            self.goal = None;
            let off = self.kind.gate && (d - keep).abs() > RING_SLACK && self.mover.t1 <= now;
            if (d <= near && !off) || self.speed() <= 0.0 || self.effects.immobile(now) {
                // in position, immobile (Cubikon, Behemoth) or held in place (Aurum cannon): it fires from where it stands
                return false;
            }
            let spread = if off && d <= near { 0.0 } else { spread };
            let a = (here.y - ship.y).atan2(here.x - ship.x) + spread;
            let to = in_map(ship.x + a.cos() * keep, ship.y + a.sin() * keep);
            // the pilot fights on in the zone: the alien follows him in; else it stays out
            let fights = s.stance.fighting;
            let follows = fights && near_zone(&zones, ship, 0.0);
            if !hunt && !follows {
                let walls: Vec<&PeaceZone> = zones
                    .iter()
                    .copied()
                    .filter(|z| !(fights && z.station))
                    .collect();
                if crosses(&walls, here, to) || near_zone(&walls, to, 0.0) {
                    self.disengage(now, true);
                    self.blocked = now + 6.0;
                    return self.stop(now);
                }
            }
            if hunt && !follows && near_zone(&zones, to, 0.0) {
                return false; // a wave alien waits at the zone's edge
            }
            self.go(to, self.speed(), now);
            return true;
        }
        if hunt {
            self.next_think = now + 1.0;
            self.goal = None;
            return false; // after the player again once reachable
        }
        // Wander: a nearby point every few seconds (`think`, the wander branch).
        if self.speed() <= 0.0 {
            self.next_think = now + 3600.0;
            self.goal = None;
            return false;
        }
        let seen = nearest(false).map(|s| s.pos);
        // A follower wanders around its guard target (`alien.follow`), the others around themselves.
        if let (Some(x), Some(y)) = (self.ab.get("guard_x"), self.ab.get("guard_y")) {
            let (x, y) = (*x, *y);
            let lo = self.ab.get("guard_lo").copied().unwrap_or(0.0);
            let hi = self.ab.get("guard_hi").copied().unwrap_or(400.0).max(lo);
            let r = rng.uniform(lo, hi);
            let turn = if rng.float() < 0.5 { -1.0 } else { 1.0 } * rng.uniform(0.5, 1.5);
            let a = (here.y - y).atan2(here.x - x) + turn;
            let to = in_map(x + a.cos() * r, y + a.sin() * r);
            if crosses(&zones, here, to) {
                return self.stop(now);
            }
            self.leaving = false;
            let ms = self.go(to, self.speed() * 0.6, now);
            self.next_think = now + ms as f64 / 1000.0 + rng.uniform(0.2, 1.0);
            return true;
        }
        let park = self.parked.take();
        let mut r = (self.speed() * 0.9 * rng.uniform(0.1, 2.9)).max(30.0);
        let mut a = match park {
            Some((x, y)) => (here.y - y).atan2(here.x - x) + rng.uniform(-1.2, 1.2),
            None => rng.uniform(0.0, std::f64::consts::TAU),
        };
        if park.is_none()
            && !self.kind.aggressive
            && let Some((distance, nearby, spread)) = self.kind.follow
            && let Some(ship) = seen
        {
            // a peaceful alien watches the player
            let d = ship.distance(here);
            if nearby < d && d <= distance {
                a = (ship.y - here.y).atan2(ship.x - here.x) + rng.uniform(-spread, spread);
                r = r.min(d - nearby);
            }
        }
        let mut to = in_map(here.x + a.cos() * r, here.y + a.sin() * r);
        let leaving = self.leaving || (park.is_none() && near_zone(&zones, here, 500.0));
        let margin = if park.is_some() { 0.0 } else { 500.0 };
        let any = ships
            .iter()
            .map(|s| s.pos)
            .min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)));
        if leaving || near_zone(&zones, to, margin) {
            to = spot_away(rng, w, h, &zones, any);
        }
        let mut tries = 0;
        while crosses(&zones, here, to) {
            tries += 1;
            if tries > 5 {
                return self.stop(now); // stuck at the edge of a structure
            }
            to = spot_away(rng, w, h, &zones, any);
        }
        self.leaving = false;
        let ms = self.go(to, self.speed() * if leaving { 1.0 } else { 0.9 }, now);
        self.next_think = now + ms as f64 / 1000.0 + rng.uniform(0.0, 1.0);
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
        let ships = [Prey {
            player: PlayerId(1),
            pos: Pos::new(2500.0, 1000.0),
            stance: Stance::default(),
        }];
        let mut rng = lo_core::Rng::seeded(1);
        assert!(!a.think(1.0, &mut rng, 20000.0, 20000.0, &ships));
        assert!(a.goal.is_none());
        // still engaged and not frozen: the shot loop goes on; it chases again once the hold is over
        assert_eq!(a.engaged, Some(PlayerId(1)));
        assert!(!a.effects.frozen(1.0));
        assert!(a.think(4.0, &mut rng, 20000.0, 20000.0, &ships));
    }

    #[test]
    fn a_zone_ends_the_chase_unless_the_pilot_fights() {
        let zone = PeaceZone {
            x: 3000.0,
            y: 1000.0,
            r: 500.0,
            station: true,
        };
        let mut ship = Prey {
            player: PlayerId(1),
            pos: Pos::new(3000.0, 1000.0),
            stance: Stance {
                peace: Some(zone),
                fighting: true,
                zones: std::sync::Arc::new(vec![zone]),
                ..Stance::default()
            },
        };
        let mut rng = lo_core::Rng::seeded(1);
        let mut a = AlienEntity::new(EntityId(1), kind(), Pos::new(2000.0, 1000.0));
        a.engaged = Some(PlayerId(1));
        assert!(a.think(1.0, &mut rng, 20000.0, 12000.0, std::slice::from_ref(&ship)));
        assert_eq!(a.engaged, Some(PlayerId(1)));
        // he stops: the alien lets go at once and waits just outside the zone
        ship.stance.fighting = false;
        assert!(a.think(1.1, &mut rng, 20000.0, 12000.0, std::slice::from_ref(&ship)));
        assert_eq!((a.engaged, a.escaped), (None, Some(PlayerId(1))));
        let (x, y, _) = a.goal.unwrap();
        assert!((590.0..=650.0).contains(&(x - 3000.0).hypot(y - 1000.0)));
    }

    #[test]
    fn a_fleeing_alien_does_not_turn_back() {
        let mut a = AlienEntity::new(EntityId(1), kind(), Pos::new(2000.0, 1000.0));
        a.engaged = Some(PlayerId(1));
        a.flee = Some(FleeState {
            target: Pos::new(19000.0, 11000.0),
            reload: 0.0,
            park: false,
        });
        let ship = Prey {
            player: PlayerId(1),
            pos: Pos::new(3000.0, 1000.0),
            stance: Stance::default(),
        };
        let mut rng = lo_core::Rng::seeded(1);
        assert!(!a.think(1.0, &mut rng, 20000.0, 12000.0, &[ship]));
        assert!(a.goal.is_none());
    }

    #[test]
    fn a_hidden_ship_is_not_noticed_but_still_chased() {
        let mut k = kind();
        k.aggressive = true;
        k.notice_distance = 1000.0;
        let ship = [Prey {
            player: PlayerId(1),
            pos: Pos::new(5500.0, 5000.0),
            stance: Stance {
                cloaked: true,
                ..Stance::default()
            },
        }];
        let mut rng = lo_core::Rng::seeded(1);
        let mut a = AlienEntity::new(EntityId(1), k, Pos::new(5000.0, 5000.0));
        a.think(1.0, &mut rng, 20000.0, 12000.0, &ship);
        assert_eq!(a.engaged, None);
        a.engaged = Some(PlayerId(1));
        a.think(9.0, &mut rng, 20000.0, 12000.0, &ship);
        assert_eq!(a.engaged, Some(PlayerId(1)));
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
