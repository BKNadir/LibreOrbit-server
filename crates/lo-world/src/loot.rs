//! Boxes, ores and mines: what a player collects on a map and what the client sees.

use crate::Pos;
use crate::msg::{OutPacket, RewardDelta};
use crate::state::MapState;
use lo_core::{BoxKind, EntityId, GameEvent, OreKind, PlayerId};
use serde_json::Value;

/// A collectable box. `hash` is the client's `AddBoxCommand` key (and the `CollectBoxRequest` one).
pub struct BoxEntity {
    pub id: EntityId,
    pub hash: String,
    /// The client's `boxType`.
    pub tip: String,
    pub pos: Pos,
    pub kind: BoxKind,
    /// What it gives when the skeleton collects it directly; the session computes the real loot.
    pub reward: RewardDelta,
    /// When it disappears (0 lifetime: never).
    pub end_time: Option<f64>,
    /// What its session put in it (an alien's ores and resources).
    pub load: Value,
    /// Whose cargo it is: the others see it blue.
    pub tag: Option<PlayerId>,
    /// The only one who sees it: a shared kill drops a box for each.
    pub only: Option<PlayerId>,
    /// The P.E.T. leaves it alone until then (its session refused it).
    pub pet_wait: f64,
}

/// An ore field.
pub struct OreEntity {
    pub id: EntityId,
    pub hash: String,
    /// The client's `oreType.typeValue`.
    pub type_id: i64,
    pub pos: Pos,
    pub kind: OreKind,
    pub amount: u32,
    /// The cluster it belongs to: a new one grows around the same place.
    pub home: Pos,
}

/// A box or an ore as a session finds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub distance: f64,
    pub pos: Pos,
    pub home: Pos,
    /// The client's `boxType`, or the ore's type.
    pub tip: String,
    pub ore: Option<i64>,
    pub load: Value,
    /// Whose cargo it is and that pilot's company.
    pub tag: Option<(PlayerId, i64)>,
}

/// A box or an ore to put on the map.
#[derive(Clone, Debug)]
pub enum Placed {
    Box {
        tip: String,
        life: f64,
        load: Value,
        tag: Option<PlayerId>,
        only: Option<PlayerId>,
    },
    Ore {
        type_id: i64,
        loot: String,
        home: Pos,
    },
}

/// A mine of a mine field (a client object; it is not simulated).
pub struct MineEntity {
    pub hash: String,
    pub type_id: i64,
    pub pos: Pos,
}

fn remove_collectable(hash: &str, collected: bool) -> OutPacket {
    OutPacket {
        class: "RemoveCollectableCommand",
        data: serde_json::json!({"collected": collected, "hash": hash}),
    }
}

impl MapState {
    /// Collects a box next to the player; `None` when it is too far or already gone.
    pub fn collect_box(
        &mut self,
        player: PlayerId,
        target: EntityId,
        now: f64,
    ) -> Option<RewardDelta> {
        let p = self.pos_of(player, now)?;
        let b = self.boxes.get(&target)?;
        let hash = b.hash.clone();
        let reward = b.reward.clone();
        if b.pos.distance(p) > self.harvest.max(0.0) {
            return None;
        }
        self.take_box(player, &hash, now)?;
        // The skeleton's fixed reward (the session computes the real loot on `TakeBox`).
        self.reward(player, reward.clone());
        Some(reward)
    }

    /// Mines an ore field; returns the amount taken.
    pub fn collect_ore(&mut self, player: PlayerId, target: EntityId, now: f64) -> Option<u32> {
        let p = self.pos_of(player, now)?;
        let o = self.ores.get(&target)?;
        let hash = o.hash.clone();
        let amount = o.amount;
        if o.pos.distance(p) > self.harvest.max(0.0) {
            return None;
        }
        self.remove_ore(player, &hash);
        Some(amount)
    }

    /// The box's type if it is within the reach (`BoxCheck`: the box stays).
    pub fn box_check(&self, player: PlayerId, hash: &str, now: f64) -> Option<String> {
        let p = self.pos_of(player, now)?;
        let b = self.boxes.values().find(|b| b.hash == hash)?;
        (b.pos.distance(p) <= self.harvest.max(0.0)).then(|| b.tip.clone())
    }

    /// Takes a box within the reach: removes it, tells the client and returns its type.
    pub fn take_box(&mut self, player: PlayerId, hash: &str, now: f64) -> Option<String> {
        let p = self.pos_of(player, now)?;
        let id = self
            .boxes
            .values()
            .find(|b| b.hash == hash && b.pos.distance(p) <= self.harvest.max(0.0))
            .map(|b| b.id)?;
        let b = self.boxes.remove(&id)?;
        self.events.push(GameEvent::BoxCollected {
            by: player,
            kind: b.kind.clone(),
        });
        self.send_packets(player, vec![remove_collectable(hash, true)]);
        Some(b.tip)
    }

    /// The box or ore of that hash, wherever the ship is.
    pub fn find_item(&self, player: PlayerId, hash: &str, now: f64) -> Option<Found> {
        let here = self.pos_of(player, now)?;
        if let Some(b) = self.boxes.values().find(|b| b.hash == hash) {
            let faction = |p| self.ship(p).map_or(0, |s| i64::from(s.faction));
            return Some(Found {
                distance: b.pos.distance(here),
                pos: b.pos,
                home: b.pos,
                tip: b.tip.clone(),
                ore: None,
                load: b.load.clone(),
                tag: b
                    .tag
                    .filter(|p| !self.same_group(*p, player))
                    .map(|p| (p, faction(p))),
            });
        }
        let o = self.ores.values().find(|o| o.hash == hash)?;
        Some(Found {
            distance: o.pos.distance(here),
            pos: o.pos,
            home: o.home,
            tip: String::new(),
            ore: Some(o.type_id),
            load: Value::Null,
            tag: None,
        })
    }

    /// The session takes a box or an ore; `left`: what stays in the box. `false`: somebody was faster.
    pub fn take_item(
        &mut self,
        player: PlayerId,
        hash: &str,
        seen: &Value,
        left: Option<Value>,
    ) -> bool {
        if let Some(b) = self.boxes.values_mut().find(|b| b.hash == hash) {
            if b.load != *seen {
                return false;
            }
            if let Some(left) = left {
                b.load = left;
                return true;
            }
            let id = b.id;
            self.boxes.remove(&id);
            self.box_visible
                .retain(|(p, h)| !(*p == player && h == hash));
        } else if let Some(id) = self.ores.values().find(|o| o.hash == hash).map(|o| o.id) {
            self.ores.remove(&id);
            self.ore_visible
                .retain(|(p, h)| !(*p == player && h == hash));
        } else {
            return false;
        }
        true
    }

    /// Puts a box or an ore on the map, now or later.
    pub fn place(&mut self, at: f64, pos: Pos, item: Placed) {
        self.places.push((at, pos, item));
    }

    pub(crate) fn place_step(&mut self, now: f64) {
        if self.places.iter().all(|(at, ..)| *at > now) {
            return;
        }
        let (due, wait) = std::mem::take(&mut self.places)
            .into_iter()
            .partition::<Vec<_>, _>(|(at, ..)| *at <= now);
        self.places = wait;
        for (_, pos, item) in due {
            if let Placed::Box { tip, load, .. } = &item
                && self.event_box_over(tip, load)
            {
                continue;
            }
            let hash = self.new_hash();
            match item {
                Placed::Box {
                    tip,
                    life,
                    load,
                    tag,
                    only,
                } => {
                    let end = (life > 0.0).then_some(now + life);
                    let id = self.add_box(hash, tip, pos, end);
                    if let Some(b) = self.boxes.get_mut(&id) {
                        b.load = load;
                        b.tag = tag;
                        b.only = only;
                    }
                }
                Placed::Ore {
                    type_id,
                    loot,
                    home,
                } => {
                    let id = self.add_ore(hash, type_id, loot, pos, 1);
                    if let Some(o) = self.ores.get_mut(&id) {
                        o.home = home;
                    }
                }
            }
        }
    }

    /// `rand_hash`: one hash space for the boxes and the ores.
    fn new_hash(&mut self) -> String {
        const CH: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
        loop {
            let n = 4 + (self.rng.float() * 3.0) as usize;
            let h: String = (0..n.min(6))
                .map(|_| CH[((self.rng.float() * 36.0) as usize).min(35)] as char)
                .collect();
            if !self.boxes.values().any(|b| b.hash == h) && !self.ores.values().any(|o| o.hash == h)
            {
                return h;
            }
        }
    }

    /// Mines an ore within the reach: removes it, tells the client and returns its type.
    pub fn harvest_ore(&mut self, player: PlayerId, hash: &str, now: f64) -> Option<i64> {
        let p = self.pos_of(player, now)?;
        let id = self
            .ores
            .values()
            .find(|o| o.hash == hash && o.pos.distance(p) <= self.harvest.max(0.0))
            .map(|o| o.id)?;
        let o = self.ores.remove(&id)?;
        self.events.push(GameEvent::OreMined {
            by: player,
            ore: o.kind.clone(),
            amount: o.amount,
        });
        self.send_packets(player, vec![remove_collectable(hash, true)]);
        Some(o.type_id)
    }

    /// Removes an ore with its client notice (used by `collect_ore`).
    fn remove_ore(&mut self, player: PlayerId, hash: &str) {
        if let Some(id) = self.ores.values().find(|o| o.hash == hash).map(|o| o.id)
            && let Some(o) = self.ores.remove(&id)
        {
            self.events.push(GameEvent::OreMined {
                by: player,
                ore: o.kind.clone(),
                amount: o.amount,
            });
            self.send_packets(player, vec![remove_collectable(hash, true)]);
        }
    }
}
