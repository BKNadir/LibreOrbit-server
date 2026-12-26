//! What the server's own pilots see of a map: one reading for all of them, a few times a second.

use crate::Pos;
use crate::state::MapState;
use lo_core::status_effects::Effects;
use lo_core::{EntityId, PlayerId};
use serde_json::Value;

/// A ship of the map.
#[derive(Clone, Debug, PartialEq)]
pub struct SeenShip {
    pub player: PlayerId,
    pub name: String,
    pub at: Pos,
    /// Still flying.
    pub moving: bool,
    pub faction: i64,
    pub clan: i64,
    pub hp: i64,
    pub shield: i64,
    pub max_hp: i64,
    pub max_shield: i64,
    pub alive: bool,
    /// Jumping, cloaked, in a safe zone without fighting, or under a protection.
    pub gone: bool,
    pub cloaked: bool,
    pub protected: bool,
    pub immune: bool,
    /// Nobody new can aim at it.
    pub jammed: bool,
    pub frozen: bool,
    /// What the effects leave of its speed.
    pub pace: f64,
    /// `laser_taken`: a ratio added to 1.
    pub laser_taken: f64,
    pub evasion: f64,
    pub effects: Effects,
    /// What a player has selected.
    pub aim: Option<EntityId>,
    /// A player's lasers fire at it.
    pub firing: bool,
}

/// A living alien.
#[derive(Clone, Debug, PartialEq)]
pub struct SeenAlien {
    pub id: EntityId,
    pub tip: String,
    pub name: String,
    pub at: Pos,
    pub hp: i64,
    pub shield: i64,
    pub max_hp: i64,
    pub max_shield: i64,
    pub damage: i64,
    pub ep: i64,
    pub boss: bool,
    pub friendly: bool,
    pub hidden: bool,
    /// The pilot it is after.
    pub engaged: Option<PlayerId>,
    /// Whose alien it is: the first to fire at it.
    pub tag: Option<PlayerId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeenBox {
    pub hash: String,
    pub tip: String,
    pub at: Pos,
    pub load: Value,
    pub tag: Option<PlayerId>,
    /// Nobody else can take it.
    pub only: Option<PlayerId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SeenOre {
    pub hash: String,
    pub kind: i64,
    pub at: Pos,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub size: (f64, f64),
    pub ships: Vec<SeenShip>,
    pub aliens: Vec<SeenAlien>,
    pub boxes: Vec<SeenBox>,
    pub ores: Vec<SeenOre>,
}

impl Scene {
    pub fn ship(&self, player: PlayerId) -> Option<&SeenShip> {
        self.ships.iter().find(|s| s.player == player)
    }

    pub fn alien(&self, id: EntityId) -> Option<&SeenAlien> {
        self.aliens.iter().find(|a| a.id == id)
    }
}

impl MapState {
    pub fn scene(&self, now: f64) -> Scene {
        let ships = self.ships.values().map(|s| SeenShip {
            player: s.player,
            name: s.name.clone(),
            at: s.pos(now),
            moving: s.mover.t1 > now,
            faction: i64::from(s.faction),
            clan: self.ties.get(&s.player).map_or(s.stance.clan, |t| t.clan),
            hp: s.hp,
            shield: s.shield,
            max_hp: s.max_hp,
            max_shield: s.max_shield,
            alive: s.alive,
            gone: s.stance.gone,
            cloaked: s.stance.cloaked,
            protected: s.stance.peace.is_some() && !s.stance.fighting,
            immune: s.effects.invulnerable(now) || s.protection_on,
            jammed: now < s.jammed,
            frozen: s.effects.frozen(now),
            pace: s.effects.speed_factor(now),
            laser_taken: s.defense.laser_taken,
            evasion: s.defense.evasion,
            effects: s.effects.clone(),
            aim: self.aims.get(&s.player).map(|a| a.0),
            firing: self.aims.get(&s.player).is_some_and(|a| a.1),
        });
        let living = self.aliens.values().filter(|a| a.hp > 0);
        let aliens = living.map(|a| SeenAlien {
            id: a.id,
            tip: a.kind.tip.clone(),
            name: a.kind.name.clone(),
            at: a.pos(now),
            hp: a.hp,
            shield: a.shield,
            max_hp: a.max_hp,
            max_shield: a.max_shield,
            damage: a.kind.damage,
            ep: a.kind.reward.experience,
            boss: a.kind.name.contains("Boss")
                || a.kind.name.contains("Uber")
                || a.kind.data["boss"] == true,
            friendly: a.kind.friendly,
            hidden: a.kind.hidden,
            engaged: a.engaged,
            tag: self.tagged_by(a, now),
        });
        let boxes = self.boxes.values().map(|b| SeenBox {
            hash: b.hash.clone(),
            tip: b.tip.clone(),
            at: b.pos,
            load: b.load.clone(),
            tag: b.tag,
            only: b.only,
        });
        let ores = self.ores.values().map(|o| SeenOre {
            hash: o.hash.clone(),
            kind: o.type_id,
            at: o.pos,
        });
        // always in the same order: a map's tables have none
        let mut scene = Scene {
            size: self.map_size,
            ships: ships.collect(),
            aliens: aliens.collect(),
            boxes: boxes.collect(),
            ores: ores.collect(),
        };
        scene.ships.sort_by_key(|s| s.player.0);
        scene.aliens.sort_by_key(|a| a.id.0);
        scene.boxes.sort_by(|a, b| a.hash.cmp(&b.hash));
        scene.ores.sort_by(|a, b| a.hash.cmp(&b.hash));
        scene
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AlienKind, ShipSnapshot};

    #[test]
    fn a_scene_shows_the_living() {
        let mut state = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let ship = ShipSnapshot {
            player: PlayerId(7),
            name: "pilot".into(),
            map: 1,
            pos: Pos::new(1000.0, 1000.0),
            speed: 300.0,
            hp: 500,
            shield: 50,
            faction: 2,
        };
        state.join(ship, tx);
        let kind = |hp| AlienKind {
            name: "Boss Streuner".into(),
            hp,
            ..AlienKind::default()
        };
        let alive = state.spawn_alien(kind(10), Pos::new(0.0, 0.0));
        state.spawn_alien(kind(0), Pos::new(0.0, 0.0));
        let scene = state.scene(1.0);
        assert_eq!(scene.aliens.len(), 1);
        assert!(
            scene
                .alien(alive)
                .is_some_and(|a| a.boss && a.tag.is_none())
        );
        assert_eq!(scene.ship(PlayerId(7)).map(|s| s.faction), Some(2));
    }
}
