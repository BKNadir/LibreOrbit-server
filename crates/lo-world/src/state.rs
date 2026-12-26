//! One map's state, owned by its task: the ships present, their movements and who sees whom.

use crate::Pos;
use crate::alien::{AlienEntity, AlienKind};
use crate::loot::{BoxEntity, MineEntity, OreEntity};
use crate::mover::Mover;
use crate::msg::{OutPacket, SessionMsg, ShipSnapshot};
use lo_core::{EntityId, GameEvent, MapId, PlayerId};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use tokio::sync::mpsc::UnboundedSender;

/// A ship on the map.
pub struct ShipEntity {
    pub id: EntityId,
    pub player: PlayerId,
    pub name: String,
    pub faction: i32,
    /// Recon: this many times the usual sight.
    pub vision: f64,
    pub speed: f64,
    pub hp: i64,
    pub shield: i64,
    pub max_hp: i64,
    pub max_shield: i64,
    pub alive: bool,
    pub mover: Mover,
    /// The ship's class (`lootId`), for the PvP destroy rewards.
    pub loot: String,
    /// The player's timed effects (`world.hero_effects`).
    pub effects: lo_core::status_effects::Effects,
    /// What the session knows of them.
    pub(crate) effects_told: lo_core::status_effects::Effects,
    /// Where the ship was going when an effect stopped it (`_effect_destination`).
    pub(crate) resume: Option<Pos>,
    /// The on-the-spot repair's attack protection is on (`world.invuln_until`): its visual closes when it ends.
    pub protection_on: bool,
    /// Nobody can aim at it before this (a bot's EMP).
    pub jammed: f64,
    pub defense: crate::msg::Defense,
    pub stance: crate::msg::Stance,
    /// The last combat state line and when (`combat_sent`).
    combat_sent: (i64, f64),
    /// The threat indicator's last value and when it is counted again (`threat_tick`).
    threat: (usize, f64),
    out: UnboundedSender<SessionMsg>,
}

impl ShipEntity {
    pub(crate) fn tell(&self, m: SessionMsg) {
        let _ = self.out.send(m);
    }

    pub(crate) fn pos(&self, now: f64) -> Pos {
        let (x, y) = self.mover.pos(now);
        Pos::new(x, y)
    }

    pub(crate) fn send(&self, m: SessionMsg) {
        let _ = self.out.send(m);
    }

    /// The ship and its movement under way in another player's client (`gorunum_msgs`).
    fn appear(&self, look: Option<&(Vec<OutPacket>, bool)>, now: f64) -> Vec<OutPacket> {
        let p = self.pos(now);
        let mut out = match look {
            Some((look, _)) if !look.is_empty() => {
                let mut look = look.clone();
                look[0].data["x"] = json!(p.x as i64);
                look[0].data["y"] = json!(p.y as i64);
                look
            }
            _ => vec![self.create_packet(now)],
        };
        let m = &self.mover;
        if m.t1 > now {
            out.push(OutPacket {
                class: "MoveCommand",
                data: json!({"userId": self.id.0, "x": m.x1 as i64, "y": m.y1 as i64, "timeToTarget": m.ms_left(now)}),
            });
        }
        out
    }

    fn create_packet(&self, now: f64) -> OutPacket {
        let p = self.pos(now);
        OutPacket {
            class: "ShipCreateCommand",
            data: json!({
                "userId": self.id.0,
                "playerId": self.player.0,
                "userName": self.name,
                "factionId": self.faction,
                "x": p.x as i64,
                "y": p.y as i64,
                "hp": self.hp,
                "shield": self.shield,
            }),
        }
    }
}

/// An Emperor Sibelon capsule (`alien.spawn_capsule`): where it lies, what it gives and who owns it.
#[derive(Debug, Clone)]
pub(crate) struct Capsule {
    pub(crate) id: u64,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) kind: String,
    pub(crate) owner: EntityId,
    /// When the collector's beam ends (`c['collecting']`), if it is being collected.
    pub(crate) collecting: Option<f64>,
}

impl Capsule {
    pub(crate) fn remove_packet(id: u64) -> OutPacket {
        OutPacket {
            class: "AssetRemoveCommand",
            data: json!({"assetType": {"_": "AssetTypeModule", "typeValue": 45}, "uid": id}),
        }
    }

    /// The client's `AssetCreateCommand` (the capsule is a `BUFF_CAPSULE`, design 33/34/35 by colour).
    pub(crate) fn create_packet(&self) -> OutPacket {
        let name = match self.kind.as_str() {
            "hp" => "HP-Buff",
            "shield" => "SHD-Buff",
            _ => "DMG-Buff",
        };
        let design = match self.kind.as_str() {
            "damage" => 33,
            "shield" => 34,
            _ => 35,
        };
        OutPacket {
            class: "AssetCreateCommand",
            data: json!({
                "designId": design, "clanId": 0, "showBubble": true, "userName": name,
                "assetId": self.id, "expansionStage": 0, "modifier": [],
                "type": {"_": "AssetTypeModule", "typeValue": 45},
                "detectedByWarnRadar": true, "invisible": false,
                "posY": self.y as i64, "clanRelation": {"_": "ClanRelationModule", "type": 0},
                "clanTag": "", "factionId": 0, "posX": self.x as i64, "visibleOnWarnRadar": false,
            }),
        }
    }
}

/// The state of one map. Only its task touches it.
/// An alien's mine (ACM-01 defaults: 5 s arming, 120 s lifetime, 125 trigger, 20 % shield and hull).
#[derive(Debug, Clone)]
struct DroppedMine {
    hash: String,
    x: f64,
    y: f64,
    owner: EntityId,
    armed_at: f64,
    end_time: f64,
}

pub struct MapState {
    /// Boxes and ores to come: `(when, where, what)`.
    pub(crate) places: Vec<(f64, Pos, crate::loot::Placed)>,
    /// What the last `hit` really dealt, once reduced.
    pub(crate) last_damage: i64,
    /// `shield_penetration` of the pilot whose shot is being applied.
    pub(crate) pierce: f64,
    pub map_id: MapId,
    pub tick: u64,
    /// Events produced since the last tick; the map task publishes them.
    pub events: Vec<GameEvent>,
    /// The map's random source (aliens, loot).
    pub rng: lo_core::Rng,
    /// The view distance and the harvest reach (`npc.json`'s sight_range/harvest_distance, sent by `Configure`).
    pub sight: f64,
    pub harvest: f64,
    /// Where a box or an ore appears and disappears (`box_sight` / `box_drop`).
    pub box_sight: f64,
    pub box_drop: f64,
    pub(crate) ships: HashMap<EntityId, ShipEntity>,
    pub(crate) by_player: HashMap<PlayerId, EntityId>,
    /// What a player has selected, and whether they fire at it.
    pub(crate) aims: HashMap<PlayerId, (EntityId, bool)>,
    /// A bot, and the player it helps: its hits on their target count for them.
    pub(crate) helps: HashMap<PlayerId, PlayerId>,
    /// The aliens on the map.
    pub(crate) aliens: HashMap<EntityId, AlienEntity>,
    /// The boxes to collect.
    pub(crate) boxes: HashMap<EntityId, BoxEntity>,
    /// The ore fields.
    pub(crate) ores: HashMap<EntityId, OreEntity>,
    /// When each player may fire again.
    fired: HashMap<PlayerId, f64>,
    /// The portals on the map.
    pub portals: Vec<Portal>,
    /// The kinds the map can spawn by itself (summons), and the low-HP flight's settings.
    pub(crate) kinds: HashMap<String, AlienKind>,
    pub(crate) low_hp: serde_json::Value,
    pub(crate) map_size: (f64, f64),
    /// Ordered pairs `(a, b)`: `a` sees `b`. Kept so only the changes are sent.
    pub(crate) visible: HashSet<(EntityId, EntityId)>,
    /// How each player's ship looks to the others, and whether it is cloaked.
    pub(crate) looks: HashMap<PlayerId, (Vec<OutPacket>, bool)>,
    /// The players' clans, and the relation each client shows on a ship it sees (when there is one).
    pub(crate) ties: HashMap<PlayerId, crate::msg::Ties>,
    pub(crate) shown_ties: HashMap<(EntityId, EntityId), i64>,
    pub(crate) share: crate::share::ShareRules,
    /// When the last player left (`WORLD_CACHE`).
    pub(crate) left_at: Option<f64>,
    /// `(player, alien)` pairs whose client already has the alien.
    pub(crate) alien_visible: HashSet<(PlayerId, EntityId)>,
    /// `(player, hash)` pairs whose client already has the box / the ore.
    pub(crate) box_visible: HashSet<(PlayerId, String)>,
    pub(crate) ore_visible: HashSet<(PlayerId, String)>,
    /// The mine fields' mines (client objects, sent when a ship joins).
    pub(crate) mines: Vec<MineEntity>,
    /// Aliens waiting to come back: `(due, id, kind, place)`. The id is reused so the session's alien data still
    /// answers for it.
    respawns: Vec<(f64, EntityId, AlienKind, Pos)>,
    next_entity: u64,
    /// The aliens' dropped mines (`combat_items.alien_mine`): hash, position, owner and arming/expiry times.
    dropped_mines: Vec<DroppedMine>,
    /// The pilots' mines (`combat_items.mines`).
    pub(crate) laid: Vec<crate::mines::LaidMine>,
    pub(crate) next_lure: f64,
    pub(crate) mine_seq: u64,
    pub(crate) events_here: crate::events::Events,
    /// A mode's friendly ship, which the aliens fire at too.
    pub(crate) ally: Option<EntityId>,
    /// Every alien is shown, however far (a gate map).
    pub(crate) wide: bool,
    /// The singularity's golden vortex visual is on (`alien.singularity_visual`), and for whom.
    sing_visual: bool,
    sing_player: Option<PlayerId>,
    /// The reversed controls on the player (`alien.reverse_controls`: `mirror_end`), and for whom.
    pub(crate) mirror_end: f64,
    pub(crate) mirror_player: Option<PlayerId>,
    /// The Emperor Sibelon capsules (`alien.capsules`), and the kinds one may be (`capsule_types`).
    pub(crate) capsules: HashMap<u64, Capsule>,
    pub(crate) next_capsule: u64,
    pub(crate) capsule_types: Vec<String>,
    /// `items.json`'s `rockets` (Hexor's special rockets: uid, damage, effect).
    pub(crate) rockets: Value,
    /// The P.E.T.s in space, by owner ship.
    pub(crate) pets: HashMap<EntityId, PetEntity>,
    /// The P.E.T.s' Mega Mines.
    pet_mines: Vec<PetMine>,
    pet_mine_seq: u64,
    /// `combat_items.launcher_ammo`'s ECO-10 type (the launcher salvo's `rocketType`).
    pub(crate) launcher_type: i64,
}

impl MapState {
    pub fn new(map_id: MapId) -> MapState {
        MapState {
            last_damage: 0,
            pierce: 0.0,
            places: Vec::new(),
            map_id,
            tick: 0,
            events: Vec::new(),
            rng: lo_core::Rng::seeded(0),
            sight: 0.0,
            harvest: 0.0,
            box_sight: 0.0,
            box_drop: 0.0,
            ships: HashMap::new(),
            by_player: HashMap::new(),
            aims: HashMap::new(),
            helps: HashMap::new(),
            aliens: HashMap::new(),
            boxes: HashMap::new(),
            ores: HashMap::new(),
            fired: HashMap::new(),
            portals: Vec::new(),
            kinds: HashMap::new(),
            low_hp: serde_json::Value::Null,
            map_size: (0.0, 0.0),
            visible: HashSet::new(),
            looks: HashMap::new(),
            ties: HashMap::new(),
            share: crate::share::ShareRules::default(),
            shown_ties: HashMap::new(),
            left_at: None,
            alien_visible: HashSet::new(),
            box_visible: HashSet::new(),
            ore_visible: HashSet::new(),
            mines: Vec::new(),
            respawns: Vec::new(),
            next_entity: 1,
            dropped_mines: Vec::new(),
            laid: Vec::new(),
            next_lure: 0.0,
            mine_seq: 0,
            events_here: Default::default(),
            ally: None,
            wide: false,
            sing_visual: false,
            sing_player: None,
            mirror_end: 0.0,
            mirror_player: None,
            capsules: HashMap::new(),
            // `CAPSULE_BASE`: the ids start above it, the first capsule being 152000001.
            next_capsule: 152_000_000,
            capsule_types: Vec::new(),
            rockets: Value::Null,
            launcher_type: 1,
            pets: HashMap::new(),
            pet_mines: Vec::new(),
            pet_mine_seq: 0,
        }
    }

    /// How many ships are on the map.
    pub fn len(&self) -> usize {
        self.ships.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ships.is_empty()
    }

    pub fn ships(&self) -> impl Iterator<Item = &ShipEntity> {
        self.ships.values()
    }

    pub fn ship(&self, player: PlayerId) -> Option<&ShipEntity> {
        self.by_player
            .get(&player)
            .and_then(|id| self.ships.get(id))
    }

    pub fn pos_of(&self, player: PlayerId, now: f64) -> Option<Pos> {
        self.ship(player).map(|s| s.pos(now))
    }

    pub fn set_stance(&mut self, player: PlayerId, stance: crate::msg::Stance) {
        if let Some(id) = self.by_player.get(&player).copied()
            && let Some(ship) = self.ships.get_mut(&id)
        {
            ship.stance = stance;
        }
    }

    /// The ship's protection; a new maximum (equipment, formation) brings the profile's HP and shield with it.
    pub fn set_defense(&mut self, player: PlayerId, d: crate::msg::Defense) {
        if let Some(id) = self.by_player.get(&player).copied()
            && let Some(ship) = self.ships.get_mut(&id)
        {
            if ship.alive && (d.max_hp, d.max_shield) != (ship.max_hp, ship.max_shield) {
                ship.max_hp = d.max_hp.max(1);
                ship.max_shield = d.max_shield.max(0);
                ship.hp = d.hp.clamp(1, ship.max_hp);
                ship.shield = d.shield.clamp(0, ship.max_shield);
            }
            ship.defense = d;
        }
    }

    /// What the ship's own shots give back (Shield Leech, Energy Leech); the session has already written the profile.
    pub fn refill(&mut self, player: PlayerId, hp: i64, shield: i64) {
        if let Some(id) = self.by_player.get(&player).copied()
            && let Some(ship) = self.ships.get_mut(&id)
            && ship.alive
        {
            ship.hp = (ship.hp + hp).clamp(1, ship.max_hp.max(ship.hp).max(1));
            let top = ship.max_shield.max(ship.shield);
            ship.shield = (ship.shield + shield).clamp(0, top);
        }
    }

    /// Another pilot's ability: the session is told what is left.
    pub fn mend(&mut self, player: PlayerId, hp: i64, shield: i64) {
        self.refill(player, hp, shield);
        if let Some(s) = self.ship(player).filter(|s| s.alive) {
            let (hp, shield) = (s.hp, s.shield);
            let _ = s.out.send(SessionMsg::Damaged { hp, shield });
        }
    }

    /// The P.E.T.'s repair beam heals the ship (`pet.each_second`, G-CSR2).
    pub fn heal_ship(&mut self, player: PlayerId, amount: i64) {
        if let Some(id) = self.by_player.get(&player).copied()
            && let Some(ship) = self.ships.get_mut(&id)
            && ship.alive
        {
            ship.hp = (ship.hp + amount.max(0)).min(ship.max_hp);
            let (hp, shield) = (ship.hp, ship.shield);
            let _ = ship.out.send(SessionMsg::Damaged { hp, shield });
        }
    }

    /// The ship's class (`lootId`), sent by its session after the join.
    pub fn set_ship_loot(&mut self, player: PlayerId, loot: &str) {
        if let Some(id) = self.by_player.get(&player).copied()
            && let Some(ship) = self.ships.get_mut(&id)
        {
            ship.loot = loot.to_string();
        }
    }

    /// The locator gears' target lists (`pet.targets`): enemy NPC client ids and ore types on the map.
    pub fn locator_targets(&self) -> (Vec<i64>, Vec<i64>) {
        let mut enemies: Vec<i64> = self
            .aliens
            .values()
            .filter(|a| a.hp > 0 && !a.kind.friendly)
            .filter_map(|a| a.kind.data.get("npc_id").and_then(Value::as_i64))
            .filter(|v| *v != 0)
            .collect();
        enemies.sort_unstable();
        enemies.dedup();
        let mut ores: Vec<i64> = self.ores.values().map(|o| o.type_id).collect();
        ores.sort_unstable();
        ores.dedup();
        (enemies, ores)
    }

    /// The nearest spot of a locator's target within `range` of the player (`pet.locate_target`).
    pub fn locator_spot(
        &self,
        player: PlayerId,
        enemy: Option<i64>,
        ore: Option<i64>,
        range: f64,
        now: f64,
    ) -> Option<Pos> {
        let p = self.pos_of(player, now)?;
        let mut best: Option<(f64, Pos)> = None;
        if let Some(id) = enemy {
            for a in self.aliens.values() {
                if a.hp <= 0
                    || a.kind.friendly
                    || a.kind.data.get("npc_id").and_then(Value::as_i64) != Some(id)
                {
                    continue;
                }
                let pos = a.pos(now);
                let d = pos.distance(p);
                if d <= range && best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, pos));
                }
            }
        }
        if let Some(t) = ore {
            for o in self.ores.values() {
                if o.type_id != t {
                    continue;
                }
                let d = o.pos.distance(p);
                if d <= range && best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, o.pos));
                }
            }
        }
        best.map(|(_, p)| p)
    }

    /// A ship's `(alive, faction, name)` for a player target (`player_combat.attack_error`).
    pub fn ship_info(&self, id: EntityId) -> Option<(bool, i32, String)> {
        self.ships
            .get(&id)
            .map(|s| (s.alive, s.faction, s.name.clone()))
    }

    /// A ship's live HP/shield and their maxima for another player's selection (`world.player_selection`).
    pub fn ship_selection(&self, id: EntityId, now: f64) -> Option<(i64, i64, i64, i64)> {
        self.ships
            .get(&id)
            .filter(|s| now >= s.jammed)
            .map(|s| (s.hp, s.max_hp, s.shield, s.max_shield))
    }

    /// A player enters the map (or comes back with a new snapshot).
    pub fn join(&mut self, ship: ShipSnapshot, out: UnboundedSender<SessionMsg>) -> EntityId {
        self.join_at(ship, out, 0.0)
    }

    /// The same at `now`: the ships in flight are seen where they are.
    pub fn join_at(
        &mut self,
        ship: ShipSnapshot,
        out: UnboundedSender<SessionMsg>,
        now: f64,
    ) -> EntityId {
        self.leave(ship.player);
        // The ship keeps the player's id, so the client's attackerId/victimId match its own user.
        let id = EntityId(ship.player.0);
        self.next_entity = self.next_entity.max(id.0 + 1);
        let mover = Mover::new(ship.pos.x, ship.pos.y);
        self.ships.insert(
            id,
            ShipEntity {
                id,
                player: ship.player,
                name: ship.name,
                faction: ship.faction,
                speed: ship.speed,
                hp: ship.hp,
                shield: ship.shield,
                defense: Default::default(),
                stance: Default::default(),
                combat_sent: (-1, 0.0),
                threat: (0, 0.0),
                max_hp: ship.hp.max(1),
                max_shield: ship.shield.max(0),
                alive: true,
                mover,
                loot: String::new(),
                effects: lo_core::status_effects::Effects::new(),
                effects_told: Default::default(),
                resume: None,
                vision: 1.0,
                protection_on: false,
                jammed: 0.0,
                out,
            },
        );
        self.by_player.insert(ship.player, id);
        // The mine fields' mines are static client objects, sent when a ship enters (`world.start`).
        if !self.mines.is_empty()
            && let Some(s) = self.ships.get(&id)
        {
            let packets = self
                .mines
                .iter()
                .map(|m| OutPacket {
                    class: "AddMineCommand",
                    data: json!({"hash": m.hash, "x": m.pos.x as i64, "y": m.pos.y as i64,
                                 "typeId": m.type_id, "maxSkill1": false, "maxSkill5b": false}),
                })
                .collect();
            let _ = s.out.send(SessionMsg::Packets(packets));
        }
        self.show_mines(id);
        self.refresh_visibility(now);
        id
    }

    /// Applies a new snapshot (equipment changed): keeps the position, updates the values.
    pub fn reload(&mut self, ship: ShipSnapshot) {
        let Some(id) = self.by_player.get(&ship.player).copied() else {
            return;
        };
        if let Some(e) = self.ships.get_mut(&id) {
            e.name = ship.name;
            e.speed = ship.speed;
            e.hp = ship.hp;
            e.shield = ship.shield;
            e.faction = ship.faction;
        }
    }

    /// A player leaves the map; the others stop seeing it.
    /// What the client of a player who changes map still shows of this one (`cleanup_msgs`).
    pub(crate) fn left_behind(&self, player: PlayerId) -> Vec<OutPacket> {
        let Some(me) = self.by_player.get(&player) else {
            return Vec::new();
        };
        let ships = self.visible.iter().filter(|(a, b)| a == me && b != me);
        let aliens = self.alien_visible.iter().filter(|(p, _)| *p == player);
        let ids = ships.map(|x| x.1).chain(aliens.map(|x| x.1));
        let mut out: Vec<OutPacket> = ids
            .map(|id| OutPacket {
                class: "ShipRemoveCommand",
                data: json!({"userId": id.0}),
            })
            .collect();
        let items = self.box_visible.iter().chain(&self.ore_visible);
        out.extend(
            items
                .filter(|(p, _)| *p == player)
                .map(|(_, hash)| OutPacket {
                    class: "RemoveCollectableCommand",
                    data: json!({"collected": false, "hash": hash}),
                }),
        );
        out.extend(self.capsules.values().map(|c| Capsule::remove_packet(c.id)));
        out
    }

    pub fn leave(&mut self, player: PlayerId) {
        let Some(id) = self.by_player.remove(&player) else {
            return;
        };
        self.drop_mines_of(player);
        self.aims.remove(&player);
        self.helps.remove(&player);
        self.ships.remove(&id);
        self.pets.remove(&id);
        self.visible.retain(|(a, b)| *a != id && *b != id);
        let packet = OutPacket {
            class: "ShipRemoveCommand",
            data: json!({"userId": id.0}),
        };
        for s in self.ships.values() {
            let _ = s.out.send(SessionMsg::Packets(vec![packet.clone()]));
        }
    }

    /// Starts a movement and tells the ships that see the mover.
    pub fn move_ship(
        &mut self,
        player: PlayerId,
        to: Pos,
        from: Option<Pos>,
        now: f64,
    ) -> Option<i64> {
        let id = *self.by_player.get(&player)?;
        let (speed, seen_by) = {
            let ship = self.ships.get(&id)?;
            let seen = self
                .visible
                .iter()
                .filter(|(a, b)| *b == id && *a != id)
                .map(|(a, _)| *a)
                .collect::<Vec<_>>();
            (ship.speed, seen)
        };
        let (to, stopped) = self.hold_flight(id, to, speed, now);
        let ms = if stopped {
            0
        } else {
            self.ships
                .get_mut(&id)?
                .mover
                .go(to.x, to.y, speed, now, from.map(|p| (p.x, p.y)))
        };
        let packet = OutPacket {
            class: "MoveCommand",
            data: json!({
                "userId": id.0,
                "x": to.x as i64,
                "y": to.y as i64,
                "timeToTarget": ms,
            }),
        };
        for other in seen_by {
            if let Some(s) = self.ships.get(&other) {
                let _ = s.out.send(SessionMsg::Packets(vec![packet.clone()]));
            }
        }
        Some(ms)
    }

    /// The alien kinds the map may spawn and the low-HP settings.
    pub fn set_kinds(
        &mut self,
        kinds: HashMap<String, AlienKind>,
        low_hp: serde_json::Value,
        map_size: (f64, f64),
        capsule_types: Vec<String>,
    ) {
        self.kinds = kinds;
        self.low_hp = low_hp;
        self.map_size = map_size;
        self.capsule_types = capsule_types;
    }

    /// `items.json`'s `rockets` (Hexor chooses one at each shot) and the launcher salvo's rocket type.
    pub fn set_rockets(&mut self, rockets: Value, launcher_type: i64) {
        self.rockets = rockets;
        self.launcher_type = launcher_type;
    }

    /// Applies the game data's values (`Configure`): view distances, harvest reach and the boxes' sight.
    pub fn configure(&mut self, sight: f64, harvest: f64, box_sight: f64, box_drop: f64) {
        self.sight = sight.max(0.0);
        self.harvest = harvest.max(0.0);
        self.box_sight = box_sight.max(0.0);
        self.box_drop = box_drop.max(0.0);
    }

    /// Empties the map before a new population.
    pub(crate) fn clear_population(&mut self) {
        self.aliens.clear();
        self.alien_visible.clear();
        self.boxes.clear();
        self.places.clear();
        self.ores.clear();
        self.mines.clear();
        self.respawns.clear();
        self.dropped_mines.clear();
        self.capsules.clear();
        self.events_here = Default::default();
    }

    /// Adds a box with the client's hash and type.
    pub fn add_box(
        &mut self,
        hash: String,
        tip: String,
        pos: Pos,
        end_time: Option<f64>,
    ) -> EntityId {
        let id = EntityId(self.next_entity);
        self.next_entity += 1;
        self.boxes.insert(
            id,
            BoxEntity {
                id,
                hash,
                tip,
                pos,
                kind: lo_core::BoxKind::Normal,
                reward: crate::msg::RewardDelta::default(),
                end_time,
                load: serde_json::Value::Null,
                tag: None,
                only: None,
                pet_wait: 0.0,
            },
        );
        id
    }

    /// Adds an ore field with the client's hash and type.
    pub fn add_ore(
        &mut self,
        hash: String,
        type_id: i64,
        loot: String,
        pos: Pos,
        amount: u32,
    ) -> EntityId {
        let id = EntityId(self.next_entity);
        self.next_entity += 1;
        self.ores.insert(
            id,
            OreEntity {
                id,
                hash,
                type_id,
                pos,
                kind: lo_core::OreKind::Ore(loot),
                amount,
                home: pos,
            },
        );
        id
    }

    /// Adds a mine of a mine field.
    pub fn add_mine(&mut self, hash: String, type_id: i64, pos: Pos) {
        self.mines.push(MineEntity { hash, type_id, pos });
    }

    /// An alien's fields for the session's questions; `select` is the client's target (no map state yet).
    pub fn npc_snapshot(&self, id: EntityId) -> Option<crate::msg::NpcSnapshot> {
        self.aliens.get(&id).map(|a| crate::msg::NpcSnapshot {
            alive: true,
            friendly: a.kind.friendly,
            name: a.kind.name.clone(),
            model: a.kind.model.clone(),
            data: a.kind.data.clone(),
            hp: a.hp,
            shield: a.shield,
        })
    }

    /// The names of the aliens alive on the map.
    pub fn npc_names(&self) -> Vec<String> {
        self.aliens.values().map(|a| a.kind.name.clone()).collect()
    }

    /// Adds an alien to the map.
    pub fn spawn_alien(&mut self, kind: AlienKind, pos: Pos) -> EntityId {
        let id = EntityId(self.next_entity);
        self.next_entity += 1;
        self.aliens.insert(id, AlienEntity::new(id, kind, pos));
        id
    }

    /// Adds an alien with a given id (the world's ids), keeping the next generated id above it.
    pub fn add_alien(&mut self, id: EntityId, kind: AlienKind, pos: Pos) {
        self.next_entity = self.next_entity.max(id.0 + 1);
        self.aliens.insert(id, AlienEntity::new(id, kind, pos));
    }

    /// Adds a box to the map.
    pub fn spawn_box(&mut self, pos: Pos, reward: crate::msg::RewardDelta) -> EntityId {
        let id = EntityId(self.next_entity);
        self.next_entity += 1;
        self.boxes.insert(
            id,
            BoxEntity {
                id,
                hash: format!("B{}", id.0),
                tip: String::new(),
                pos,
                kind: lo_core::BoxKind::Normal,
                reward,
                end_time: None,
                load: serde_json::Value::Null,
                tag: None,
                only: None,
                pet_wait: 0.0,
            },
        );
        id
    }

    /// Adds an ore field to the map.
    pub fn spawn_ore(&mut self, pos: Pos, kind: lo_core::OreKind, amount: u32) -> EntityId {
        let id = EntityId(self.next_entity);
        self.next_entity += 1;
        self.ores.insert(
            id,
            OreEntity {
                id,
                hash: format!("O{}", id.0),
                type_id: 0,
                pos,
                kind,
                amount,
                home: pos,
            },
        );
        id
    }

    /// Adds a portal from this map to `to` at `at`.
    pub fn spawn_portal(&mut self, to: lo_core::MapId, at: Pos) -> EntityId {
        let id = EntityId(self.next_entity);
        self.next_entity += 1;
        self.portals.push(Portal {
            id,
            from: self.map_id,
            to,
            at,
        });
        id
    }

    /// A player uses a portal next to it: emits `PortalUsed` and tells the session to change map.
    pub fn use_portal(
        &mut self,
        player: PlayerId,
        portal: EntityId,
        now: f64,
    ) -> Option<(lo_core::MapId, Pos)> {
        let p = self.pos_of(player, now)?;
        let portal = self.portals.iter().find(|x| x.id == portal)?.clone();
        if portal.at.distance(p) > 100.0 {
            return None;
        }
        self.events.push(GameEvent::PortalUsed {
            by: player,
            from: self.map_id,
            to: portal.to,
        });
        if let Some(id) = self.by_player.get(&player) {
            if let Some(ship) = self.ships.get(id) {
                let _ = ship.out.send(SessionMsg::ChangeMap {
                    to: portal.to,
                    at: portal.at,
                });
            }
        }
        Some((portal.to, portal.at))
    }

    /// `world.radiation_tick`: hull damage straight to the hull (no shield), with the client's radiation hit; at
    /// zero HP the ship dies with radiation as the cause.
    pub fn radiation_hit(&mut self, player: PlayerId, amount: i64, now: f64) -> (bool, i64, i64) {
        let Some(id) = self.by_player.get(&player).copied() else {
            return (false, 0, 0);
        };
        let Some(ship) = self.ships.get_mut(&id) else {
            return (false, 0, 0);
        };
        if !ship.alive {
            return (true, ship.hp, ship.shield);
        }
        ship.hp = (ship.hp - amount.max(0)).max(0);
        let (hp, shield) = (ship.hp, ship.shield);
        let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
            class: "AttackHitCommand",
            data: json!({
                "attackType": {"_": "AttackTypeModule", "attackTypeValue": 3},
                "attackerId": 0,
                "victimId": id.0,
                "victimHitpoints": hp,
                "victimShield": shield,
                "victimNanoHull": 0,
                "damage": amount.max(0),
                "skilled": false,
                "strike": false,
                "cannonType": 0,
            }),
        }]));
        let _ = ship.out.send(SessionMsg::Damaged { hp, shield });
        if hp > 0 {
            return (false, hp, shield);
        }
        self.ship_dies(player, id, now, None, 2);
        (true, hp, shield)
    }

    /// `world.info_request`: the client asks about an entity it does not know (`i|<id>`). In view: the alien's
    /// create (and its move) to that player; already seen: the create alone, as the recording does.
    pub fn show_alien(&mut self, player: PlayerId, id: EntityId, now: f64) {
        let Some(alien) = self.aliens.get(&id) else {
            return;
        };
        let Some(ship) = self.ships.values().find(|s| s.player == player && s.alive) else {
            return;
        };
        let seen = self.alien_visible.contains(&(player, id));
        let pos = alien.pos(now);
        if !seen && !self.wide && pos.distance(ship.pos(now)) > self.sight * ship.vision {
            return;
        }
        let mut data = alien.kind.create.clone();
        if !data.is_object() {
            data = json!({"userId": id.0, "userName": alien.kind.name, "npc": true});
        }
        data["userId"] = json!(id.0);
        data["x"] = json!(pos.x as i64);
        data["y"] = json!(pos.y as i64);
        let mut packets = vec![OutPacket {
            class: "ShipCreateCommand",
            data,
        }];
        if !seen {
            packets.extend(alien.images.iter().cloned());
        }
        if !seen
            && alien.mover.t1 > now
            && let Some((tx, ty, _)) = alien.goal
        {
            packets.push(OutPacket {
                class: "MoveCommand",
                data: json!({"userId": id.0, "x": tx as i64, "y": ty as i64,
                             "timeToTarget": alien.mover.ms_left(now)}),
            });
        }
        let _ = ship.out.send(SessionMsg::Packets(packets));
        if !seen {
            self.alien_visible.insert((player, id));
        }
    }

    /// `status_effects.Effects.add`: a timed effect on a player's ship or an alien.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_effect(
        &mut self,
        player: Option<PlayerId>,
        alien: Option<EntityId>,
        kind: &str,
        sec: f64,
        value: Value,
        source: Option<&str>,
        now: f64,
    ) {
        if let Some(a) = alien
            && let Some(e) = self.aliens.get_mut(&a)
        {
            e.effects
                .add(kind, sec, value.clone(), source, now, Default::default());
            // `world.npc_effect`: the ongoing movement is cut at that moment (the client recomputes with the new speed)
            let cut = matches!(kind, "frozen" | "immobile" | "slow") && e.mover.t1 > now;
            if cut {
                e.next_think = if kind == "slow" { now } else { now + sec };
            }
            if kind == "immobile" {
                // a standing alien does not set off to wander while held either
                e.next_think = e.next_think.max(now + sec);
            }
            let at = e.pos(now);
            if cut {
                self.teleport_alien(a, at);
            }
        }
        if let Some(p) = player
            && let Some(id) = self.by_player.get(&p).copied()
            && let Some(s) = self.ships.get_mut(&id)
        {
            if sec <= 0.0 {
                // no time: that effect of that source ends
                s.effects.remove(Some(kind), source);
                return;
            }
            if kind == "infection" {
                // it does not stack: only the duration is renewed
                s.effects.remove(Some(kind), None);
            } else if kind == "skill" {
                s.effects.remove(Some(kind), source);
            }
            s.effects
                .add(kind, sec, value, source, now, Default::default());
        }
    }

    /// Applies damage (shield first); at zero HP the player dies and `Died` is emitted.
    pub fn damage(&mut self, player: PlayerId, amount: i64) -> bool {
        self.hit(player, amount, lo_core::pytime::now(), None, 4).0
    }

    /// Applies damage and returns `(died, hp left, shield left)`; the session keeps the profile in step. `killer`
    /// names the alien that dealt it and `cause` is the death screen's `DestructionTypeModule.cause`.
    pub(crate) fn hit(
        &mut self,
        player: PlayerId,
        amount: i64,
        now: f64,
        killer: Option<(EntityId, String)>,
        cause: i32,
    ) -> (bool, i64, i64) {
        let Some(id) = self.by_player.get(&player).copied() else {
            return (false, 0, 0);
        };
        let Some(ship) = self.ships.get_mut(&id) else {
            return (false, 0, 0);
        };
        if !ship.alive {
            return (true, ship.hp, ship.shield);
        }
        let d = &ship.defense;
        let alien = cause == 1;
        let of_wave = killer
            .as_ref()
            .and_then(|(id, _)| self.aliens.get(id))
            .is_some_and(|a| a.kind.hunt);
        let k = match (alien, of_wave) {
            (true, true) => d.wave_damage,
            (true, false) => d.npc_damage,
            _ => 1.0,
        };
        let raw = amount.max(0) as f64 * k;
        let amount = if ship.effects.invulnerable(now) {
            0
        } else {
            (amount.max(0) as f64 * (1.0 + d.damage_taken).max(0.0) * k) as i64
        };
        let unhurt = amount > 0;
        let back = raw * d.mirror;
        // Assimilate turns a share of an alien's damage into hull
        let fed = if amount > 0 && killer.is_some() && cause == 1 {
            amount as f64 * d.absorb_hp
        } else {
            0.0
        };
        let amount = (amount as f64 * (1.0 - if fed > 0.0 { d.absorb_hp } else { 0.0 })) as i64;
        ship.hp = (ship.hp + fed as i64).min(ship.max_hp.max(ship.hp));
        self.last_damage = amount;
        let answered = (back > 0.0 && unhurt && cause == 1)
            .then(|| killer.as_ref().map(|k| k.0))
            .flatten();
        let mut left = amount;
        // the shield takes its share only; the nano hull melts before the hull
        let absorb = (d.absorb - self.pierce).max(0.0);
        let absorbed = ship.shield.min((left as f64 * absorb) as i64);
        ship.shield -= (absorbed as f64 * (1.0 + d.shield_damage_taken).max(0.0)) as i64;
        left -= absorbed;
        let nano = ship.defense.nano.min(left).max(0);
        if nano > 0 {
            ship.defense.nano -= nano;
            left -= nano;
            let _ = ship.out.send(SessionMsg::Nano(ship.defense.nano));
        }
        // HP Link (`pet.link_take`): the hull damage goes to the linked P.E.T. first; when its HP runs out it is
        // destroyed and the ship takes the rest.
        let mut pet_hit: Option<(i64, i64, Option<i64>)> = None;
        if left > 0
            && let Some(pet) = self.pets.get_mut(&id)
            && pet.linked
        {
            let taken = left.min(pet.hp.max(0));
            pet.hp -= taken;
            left -= taken;
            let dead = if pet.hp <= 0 { Some(pet.id) } else { None };
            pet_hit = Some((pet.hp, pet.shield, dead));
        }
        if let Some((hp, shield, dead)) = pet_hit {
            let _ = ship.out.send(SessionMsg::PetDamaged { hp, shield });
            if let Some(pid) = dead {
                self.pets.remove(&id);
                let _ = ship.out.send(SessionMsg::PetDestroyed { id: pid });
            }
        }
        let floor = if alien { ship.defense.hp_floor } else { 0 };
        ship.hp = (ship.hp - left).max(floor.min(ship.hp)).max(0);
        if ship.hp <= 0 && ship.defense.undying > 0.0 {
            // Volt Back-up
            ship.hp = 1;
            let sec = std::mem::take(&mut ship.defense.undying);
            let source = Some("ability_tempest_volt-backup");
            ship.effects.add(
                "immune_until",
                sec,
                json!(1.0),
                source,
                now,
                Default::default(),
            );
            let _ = ship.out.send(SessionMsg::Saved { last_stand: false });
        }
        if ship.hp <= 0 && std::mem::take(&mut ship.defense.last_stand) {
            ship.hp = ship.max_hp;
            let _ = ship.out.send(SessionMsg::Saved { last_stand: true });
        }
        let (hp, shield) = (ship.hp, ship.shield);
        if let Some(alien) = answered {
            self.answer(player, alien, back, now);
        }
        let Some(ship) = self.ships.get_mut(&id) else {
            return (false, hp, shield);
        };
        if hp > 0 {
            let _ = ship.out.send(SessionMsg::Damaged { hp, shield });
            return (false, hp, shield);
        }
        self.ship_dies(player, id, now, killer, cause);
        (true, hp, shield)
    }

    /// The ship is destroyed: its session shows the death screen, the ranks learn the reason.
    pub(crate) fn ship_dies(
        &mut self,
        player: PlayerId,
        id: EntityId,
        now: f64,
        killer: Option<(EntityId, String)>,
        cause: i32,
    ) {
        let Some(ship) = self.ships.get_mut(&id) else {
            return;
        };
        let (hp, shield) = (ship.hp, ship.shield);
        ship.alive = false;
        ship.resume = None;
        ship.effects.remove(Some("infection"), None);
        // the P.E.T. stops with its owner (`pet.hero_died`)
        self.pets.remove(&id);
        let _ = ship.out.send(SessionMsg::Damaged { hp, shield });
        let (killer, killer_name) = killer
            .map(|(id, name)| (Some(id), name))
            .unwrap_or((None, String::new()));
        let _ = ship.out.send(SessionMsg::Died {
            killer,
            killer_name,
            cause,
            pos: ship.pos(now),
            portals: self.portals.iter().map(|p| p.at).collect(),
        });
        // `ranks.py`'s reason: radiation, an enemy or anything else.
        let by = match (cause, killer) {
            (2, _) => Some(lo_core::KillerKind::Radiation),
            (1, Some(id)) => self
                .aliens
                .get(&id)
                .map(|a| lo_core::KillerKind::Alien(a.kind.name.clone())),
            (0, Some(id)) => self
                .ships
                .get(&id)
                .map(|s| lo_core::KillerKind::Player(s.player)),
            _ => None,
        };
        self.events.push(GameEvent::Died { player, by });
    }

    /// A P.E.T. launches `follow` away from its ship, at a random angle (`pet.launch`); it replaces this
    /// owner's previous one. Returns the spot it appears at.
    #[allow(clippy::too_many_arguments)]
    pub fn pet_activate(
        &mut self,
        player: PlayerId,
        id: i64,
        speed: f64,
        follow: f64,
        laser_range: f64,
        hp: i64,
        max_hp: i64,
        shield: i64,
        max_shield: i64,
        now: f64,
    ) -> Option<(f64, f64)> {
        let owner = self.by_player.get(&player).copied()?;
        let hero = self.ships.get(&owner)?.pos(now);
        let a = self.rng.uniform(0.0, std::f64::consts::TAU);
        let (x, y) = (hero.x + a.cos() * follow, hero.y + a.sin() * follow);
        self.pets.insert(
            owner,
            PetEntity {
                id,
                owner,
                mover: Mover::new(x, y),
                speed,
                follow,
                next_follow: now,
                gear: 1,
                range: 0.0,
                task: None,
                ore_move: None,
                ore_task: None,
                ore_until: 0.0,
                ore_delay: 0.0,
                laser_range,
                hp,
                max_hp,
                shield,
                max_shield,
                linked: false,
                charge: None,
                charge_end: 0.0,
                charge_hops: 0,
            },
        );
        Some((x, y))
    }

    /// The player's own P.E.T. for its selection (`pet.selection_msg`).
    pub fn pet_selection(&self, player: PlayerId, id: i64) -> Option<(i64, i64, i64, i64)> {
        let owner = self.by_player.get(&player).copied()?;
        let pet = self.pets.get(&owner)?;
        (pet.id == id).then_some((pet.hp, pet.max_hp, pet.shield, pet.max_shield))
    }

    /// HP Link on/off (`pet.link_end`).
    pub fn pet_link(&mut self, player: PlayerId, linked: bool) {
        if let Some(owner) = self.by_player.get(&player).copied()
            && let Some(pet) = self.pets.get_mut(&owner)
        {
            pet.linked = linked;
        }
    }

    /// The P.E.T.'s selected gear (`pet.select`), with the collector gear's range.
    pub fn pet_gear(&mut self, player: PlayerId, gear: i64, range: f64, ore_delay: f64) {
        if let Some(owner) = self.by_player.get(&player).copied()
            && let Some(pet) = self.pets.get_mut(&owner)
        {
            pet.gear = gear;
            pet.range = range;
            pet.ore_delay = ore_delay;
            if gear != 4 {
                pet.task = None;
            }
            if gear != 5 {
                pet.ore_move = None;
                pet.ore_task = None;
            }
        }
    }

    /// The P.E.T. reached a box or an ore: its session takes it (`take_box` / `finish_harvest` with `by_pet`), or leaves it there.
    fn pet_reached(&mut self, player: PlayerId, id: EntityId, now: f64) {
        const LEAVE_SEC: f64 = 30.0;
        let hash = if let Some(b) = self.boxes.get_mut(&id) {
            b.pet_wait = now + LEAVE_SEC;
            b.hash.clone()
        } else if let Some(o) = self.ores.get(&id) {
            o.hash.clone()
        } else {
            return;
        };
        self.send_msg(player, SessionMsg::PetItem(hash));
    }

    /// One P.E.T. shot at an alien (`pet.fight`): range from the P.E.T.'s own position, the alien's shield
    /// absorption, `AttackLaserRunCommand`/`AttackHitCommand` to the owner, the death's rewards and events.
    pub fn pet_attack(&mut self, player: PlayerId, target: EntityId, damage: i64, now: f64) {
        let Some(owner) = self.by_player.get(&player).copied() else {
            return;
        };
        let Some(pet) = self.pets.get(&owner) else {
            return;
        };
        if !matches!(pet.gear, 2 | 12) {
            return;
        }
        let Some(alien) = self.aliens.get(&target) else {
            return;
        };
        let (px, py) = pet.mover.pos(now);
        if Pos::new(px, py).distance(alien.pos(now)) > pet.laser_range {
            return;
        }
        let pid = pet.id;
        self.pet_damage_alien(player, target, damage, (pid, 1), now, true);
    }

    /// Heat Release's blast: every alien within `range` of the P.E.T. takes `damage` (`pet.release_step`).
    pub fn pet_blast(&mut self, player: PlayerId, range: f64, damage: i64, now: f64) {
        let Some(owner) = self.by_player.get(&player).copied() else {
            return;
        };
        let Some(pet) = self.pets.get(&owner) else {
            return;
        };
        let (px, py) = pet.mover.pos(now);
        let pid = pet.id;
        let targets: Vec<EntityId> = self
            .aliens
            .values()
            .filter(|a| a.hp > 0 && Pos::new(px, py).distance(a.pos(now)) <= range)
            .map(|a| a.id)
            .collect();
        for target in targets {
            self.pet_damage_alien(player, target, damage, (pid, 1), now, false);
        }
    }

    /// Mega Mine (`pet.drop_mine`): a mine at the P.E.T.'s spot, armed after `arm_sec`, `pulses` blasts `gap`
    /// apart hitting enemy players within `range` (`AddMineCommand`).
    #[allow(clippy::too_many_arguments)]
    pub fn pet_mine(
        &mut self,
        player: PlayerId,
        arm: f64,
        pulses: i64,
        gap: f64,
        range: f64,
        damage: i64,
        now: f64,
    ) {
        let Some(owner) = self.by_player.get(&player).copied() else {
            return;
        };
        let Some(pet) = self.pets.get(&owner) else {
            return;
        };
        let (x, y) = pet.mover.pos(now);
        self.pet_mine_seq += 1;
        let uid = self.pet_mine_seq;
        self.pet_mines.push(PetMine {
            uid,
            owner,
            player,
            x,
            y,
            next: now + arm,
            left: pulses.max(1),
            gap,
            range,
            damage,
        });
        self.broadcast_packets(vec![OutPacket {
            class: "AddMineCommand",
            data: json!({"hash": format!("pmm{uid}"), "x": x as i64, "y": y as i64,
                         "typeId": 19, "maxSkill1": false, "maxSkill5b": false}),
        }]);
        self.log(format!("   P.E.T. Mega Mine ({}, {})", x as i64, y as i64));
    }

    /// The Mega Mines' pulses (`pet.mine_step`): enemy players within range take damage; the mine leaves after
    /// its last pulse.
    fn pet_mines_step(&mut self, now: f64) {
        let mut finished: Vec<u64> = Vec::new();
        let ids: Vec<usize> = (0..self.pet_mines.len()).collect();
        for i in ids {
            let Some(mine) = self.pet_mines.get(i) else {
                continue;
            };
            if now < mine.next || mine.left <= 0 {
                continue;
            }
            let (owner, player, x, y, range, damage, gap) = (
                mine.owner,
                mine.player,
                mine.x,
                mine.y,
                mine.range,
                mine.damage,
                mine.gap,
            );
            let owner_faction = self.ships.get(&owner).map(|s| s.faction);
            let owner_name = self
                .ships
                .get(&owner)
                .map(|s| s.name.clone())
                .unwrap_or_default();
            let targets: Vec<(PlayerId, EntityId)> = self
                .ships
                .values()
                .filter(|s| s.alive && s.id != owner)
                .filter(|s| Some(s.faction) != owner_faction)
                .filter(|s| Pos::new(x, y).distance(s.pos(now)) <= range)
                .map(|s| (s.player, s.id))
                .collect();
            for (target_player, target_id) in targets {
                let (died, hp, shield) = self.hit(
                    target_player,
                    damage,
                    now,
                    Some((owner, owner_name.clone())),
                    0,
                );
                let packet = OutPacket {
                    class: "AttackHitCommand",
                    data: json!({
                        "attackType": {"_": "AttackTypeModule", "attackTypeValue": 0},
                        "attackerId": owner.0, "victimId": target_id.0,
                        "victimHitpoints": hp, "victimShield": shield, "victimNanoHull": 0,
                        "damage": damage, "skilled": false, "strike": false, "cannonType": 0,
                    }),
                };
                self.mirror(&[player, target_player], std::slice::from_ref(&packet));
                self.send_only(player, vec![packet.clone()]);
                self.send_only(target_player, vec![packet]);
                if died {
                    self.player_killed(player, target_id);
                }
            }
            if let Some(mine) = self.pet_mines.get_mut(i) {
                mine.left -= 1;
                mine.next = now + gap;
                if mine.left <= 0 {
                    finished.push(mine.uid);
                }
            }
        }
        for uid in finished {
            self.pet_mines.retain(|m| m.uid != uid);
            self.broadcast_packets(vec![OutPacket {
                class: "RemoveMineCommand",
                data: json!({"hash": format!("pmm{uid}")}),
            }]);
        }
    }

    /// Kamikaze's charge (`pet.recharge`): the P.E.T. flies at the alien target and explodes there.
    pub fn pet_charge(&mut self, player: PlayerId, target: EntityId, range: f64, damage: i64) {
        let Some(owner) = self.by_player.get(&player).copied() else {
            return;
        };
        let Some(pet) = self.pets.get_mut(&owner) else {
            return;
        };
        pet.charge = Some((target, range, damage));
        pet.charge_end = 0.0;
        pet.charge_hops = 0;
    }

    /// Kamikaze (G-KK1): the aliens around the P.E.T. take `damage`, then the P.E.T. is destroyed
    /// (`pet.kamikaze`).
    pub fn pet_kamikaze(&mut self, player: PlayerId, range: f64, damage: i64, now: f64) {
        let Some(owner) = self.by_player.get(&player).copied() else {
            return;
        };
        let Some(pet) = self.pets.get(&owner) else {
            return;
        };
        let (px, py) = pet.mover.pos(now);
        let pid = pet.id;
        let targets: Vec<EntityId> = self
            .aliens
            .values()
            .filter(|a| a.hp > 0 && Pos::new(px, py).distance(a.pos(now)) <= range)
            .map(|a| a.id)
            .collect();
        for target in targets {
            self.pet_damage_alien(player, target, damage, (pid, 1), now, false);
        }
        self.pets.remove(&owner);
        if let Some(ship) = self.ships.get(&owner) {
            let _ = ship.out.send(SessionMsg::PetDestroyed { id: pid });
        }
    }

    /// One P.E.T. hit on an alien (laser or blast): shield absorption, messages (`run`: the laser line) and death.
    fn pet_damage_alien(
        &mut self,
        player: PlayerId,
        target: EntityId,
        damage: i64,
        (pid, attack): (i64, i64),
        now: f64,
        run: bool,
    ) {
        self.helper_damage(player, target, damage, (pid, attack), now, run, true);
    }

    /// `hit_npc(engage=False)`: a Clan Battle Station's weapon hits an alien, which does not turn on the pilot.
    pub fn station_hits_alien(
        &mut self,
        player: PlayerId,
        target: EntityId,
        damage: i64,
        by: (i64, i64),
        now: f64,
    ) {
        self.helper_damage(player, target, damage, by, now, false, false);
    }

    #[allow(clippy::too_many_arguments)]
    fn helper_damage(
        &mut self,
        player: PlayerId,
        target: EntityId,
        damage: i64,
        (pid, attack): (i64, i64),
        now: f64,
        run: bool,
        engage: bool,
    ) {
        let Some(alien) = self.aliens.get(&target) else {
            return;
        };
        let (hp, shield, absorb) = (alien.hp, alien.shield, alien.kind.shield_absorb);
        let damage = if self.guarded(target) {
            0
        } else {
            self.reduced(target, damage)
        };
        let shielded = if alien.unbreakable() { 0 } else { shield };
        let to_shield = (((damage as f64) * absorb.clamp(0.0, 1.0)).round() as i64).min(shielded);
        let shield_left = shield - to_shield;
        let hp_left = self.floored(target, hp - (damage - to_shield));
        let hit = OutPacket {
            class: "AttackHitCommand",
            data: json!({
                "attackType": {"_": "AttackTypeModule", "attackTypeValue": attack},
                "attackerId": pid, "victimId": target.0,
                "victimHitpoints": hp_left.max(0), "victimShield": shield_left, "victimNanoHull": 0,
                "damage": damage, "skilled": !engage && attack == 1, "strike": false, "cannonType": 0,
            }),
        };
        if run {
            self.send_packets(
                player,
                vec![OutPacket {
                    class: "AttackLaserRunCommand",
                    data: json!({"attackerId": pid, "targetId": target.0, "laserColor": 0,
                                 "isDiminishedBySkillShield": false, "skilledLaser": false, "visualType": 0}),
                }],
            );
        }
        if engage {
            self.mark_alien(target, player, damage, now);
        }
        if hp_left > 0 {
            if let Some(a) = self.aliens.get_mut(&target) {
                a.hp = hp_left;
                a.shield = shield_left;
                a.last_hit = now;
                if engage {
                    a.engaged = Some(player);
                }
            }
            self.send_packets(player, vec![hit]);
            self.announce_selection(target);
            if engage {
                self.on_alien_hit(target, player, now);
            }
            return;
        }
        let Some(dead) = self.aliens.remove(&target) else {
            return;
        };
        let dead_pos = dead.pos(now);
        let uncounted = dead.ab.contains_key("uncounted");
        let mut reward = dead.kind.reward.clone();
        reward.alien = Some((dead.kind.name.clone(), dead.kind.tagged()));
        reward.at = Some(dead_pos);
        if !uncounted {
            self.alien_spawn_on_death(&dead.kind, dead_pos, now);
            self.event_kill(&dead, dead_pos, player, now);
        }
        self.alien_scatter_summons(&dead.children, &dead.kind.abilities, now);
        if !dead.summoned && !uncounted {
            self.schedule_respawn(target, &dead.kind, dead_pos, now);
        }
        self.send_packets(
            player,
            vec![
                hit,
                OutPacket {
                    class: "ShipDestroyedCommand",
                    data: json!({"destroyedUserId": target.0, "explosionTypeId": 0}),
                },
                OutPacket {
                    class: "ShipRemoveCommand",
                    data: json!({"userId": target.0}),
                },
            ],
        );
        self.forget_alien(target, player);
        if !uncounted {
            self.share_kill(player, &dead, reward, now);
            self.send_msg(player, SessionMsg::AlienKilled { id: target });
        }
    }

    /// The P.E.T. stops (`pet.deactivate`).
    pub fn pet_deactivate(&mut self, player: PlayerId) {
        if let Some(owner) = self.by_player.get(&player).copied() {
            self.pets.remove(&owner);
        }
    }

    /// The P.E.T.s follow their ships (`pet.follow`): behind the ship while it moves, at `follow` from where
    /// it will stand when it is still.
    fn pet_step(&mut self, now: f64) {
        let ships: HashMap<EntityId, Mover> = self
            .ships
            .values()
            .map(|s| (s.id, s.mover.clone()))
            .collect();
        let mut moves: Vec<(EntityId, i64, f64, f64, i64)> = Vec::new();
        let mut collects: Vec<(EntityId, EntityId)> = Vec::new();
        let mut ore_collects: Vec<(EntityId, EntityId)> = Vec::new();
        let mut blasts: Vec<(EntityId, f64, i64)> = Vec::new();
        for pet in self.pets.values_mut() {
            if now < pet.next_follow {
                continue;
            }
            let Some(h) = ships.get(&pet.owner) else {
                continue;
            };
            let (px, py) = pet.mover.pos(now);
            // Kamikaze's charge (`pet.recharge`): at the target, then the blast; where it is when the target is
            // gone or after four legs.
            if let Some((target, brange, bdamage)) = pet.charge {
                let pos = self.aliens.get(&target).map(|a| a.pos(now));
                let mut explode = pos.is_none();
                if let Some(tpos) = pos
                    && !explode
                    && now >= pet.charge_end
                    && pet.mover.t1 <= now
                {
                    let (tx, ty) = (tpos.x, tpos.y);
                    let dist = Pos::new(px, py).distance(tpos);
                    if dist <= brange * 0.5 || pet.charge_hops >= 4 {
                        explode = true;
                    } else {
                        let ms = pet
                            .mover
                            .go(tx, ty, pet.speed.max(1.0), now, Some((px, py)));
                        pet.charge_end = now + dist / pet.speed.max(1.0);
                        pet.charge_hops += 1;
                        moves.push((pet.owner, pet.id, tx, ty, ms));
                    }
                }
                if explode {
                    blasts.push((pet.owner, brange, bdamage));
                    pet.charge = None;
                }
                continue;
            }
            // `AUTO_LOOT` (4): boxes within the gear's range of the ship, the nearest to the P.E.T.; it flies to
            // it and collects on arrival (`pet.collect_step`).
            if pet.gear == 4 {
                let mut handled = false;
                if let Some(task) = pet.task {
                    if !self.boxes.contains_key(&task) {
                        pet.task = None;
                    } else if now >= pet.mover.t1 {
                        collects.push((task, pet.owner));
                        pet.task = None;
                    } else {
                        handled = true;
                    }
                }
                if !handled && pet.task.is_none() {
                    let (sx, sy) = h.pos(now);
                    let mut best: Option<(f64, EntityId, Pos)> = None;
                    for b in self.boxes.values() {
                        // Vortex of Greed's and the World Boss' boxes are not for it
                        if b.pet_wait > now
                            || b.tip.starts_with("SAE_")
                            || b.tip == "DREADFYRE_HARBINGER_BOX"
                            || b.tag.is_some_and(|t| {
                                let me = self.ships.get(&pet.owner).map(|s| s.player);
                                me.is_some_and(|me| {
                                    t != me && !crate::share::grouped(&self.ties, t, me)
                                })
                            })
                            || b.only
                                .is_some_and(|p| self.by_player.get(&p) != Some(&pet.owner))
                        {
                            continue;
                        }
                        if Pos::new(sx, sy).distance(b.pos) <= pet.range {
                            let d = Pos::new(px, py).distance(b.pos);
                            if best.is_none_or(|(bd, _, _)| d < bd) {
                                best = Some((d, b.id, b.pos));
                            }
                        }
                    }
                    if let Some((_, id, target)) = best {
                        pet.task = Some(id);
                        let ms =
                            pet.mover
                                .go(target.x, target.y, pet.speed * 1.5, now, Some((px, py)));
                        pet.next_follow = now + 0.5;
                        moves.push((pet.owner, pet.id, target.x, target.y, ms));
                        handled = true;
                    }
                }
                if handled {
                    continue;
                }
            }
            // `AUTO_RESOURCE` (5): ores within the gear's range of the ship, nearest to the P.E.T.; it flies there
            // and harvests with its beam (`pet.collect_step`).
            if pet.gear == 5 {
                let mut handled = false;
                if let Some(id) = pet.ore_move {
                    if !self.ores.contains_key(&id) {
                        pet.ore_move = None;
                    } else if now >= pet.mover.t1 {
                        pet.ore_move = None;
                        pet.ore_task = Some(id);
                        pet.ore_until = now + pet.ore_delay;
                        handled = true;
                    } else {
                        handled = true;
                    }
                }
                if !handled && let Some(id) = pet.ore_task {
                    if !self.ores.contains_key(&id) {
                        pet.ore_task = None;
                    } else if now >= pet.ore_until {
                        ore_collects.push((id, pet.owner));
                        pet.ore_task = None;
                        handled = true;
                    } else {
                        handled = true;
                    }
                }
                if !handled && pet.ore_move.is_none() && pet.ore_task.is_none() {
                    let (sx, sy) = h.pos(now);
                    let mut best: Option<(f64, EntityId, Pos)> = None;
                    for o in self.ores.values() {
                        if Pos::new(sx, sy).distance(o.pos) <= pet.range {
                            let d = Pos::new(px, py).distance(o.pos);
                            if best.is_none_or(|(bd, _, _)| d < bd) {
                                best = Some((d, o.id, o.pos));
                            }
                        }
                    }
                    if let Some((_, id, target)) = best {
                        pet.ore_move = Some(id);
                        let ms =
                            pet.mover
                                .go(target.x, target.y, pet.speed * 1.5, now, Some((px, py)));
                        pet.next_follow = now + 0.5;
                        moves.push((pet.owner, pet.id, target.x, target.y, ms));
                        handled = true;
                    }
                }
                if handled {
                    continue;
                }
            }
            let (tx, ty, speed) = if h.t1 > now {
                let (hx, hy) = h.pos(now + 1.0);
                let (dx, dy) = (h.x1 - h.x0, h.y1 - h.y0);
                let n = dx.hypot(dy).max(1e-9);
                let (tx, ty) = (hx - dx / n * pet.follow, hy - dy / n * pet.follow);
                let speed = ((tx - px).hypot(ty - py) / 1.0).min(pet.speed * 1.5);
                (tx, ty, speed)
            } else {
                let a = (py - h.y1).atan2(px - h.x1);
                let (tx, ty) = (h.x1 + a.cos() * pet.follow, h.y1 + a.sin() * pet.follow);
                if (tx - pet.mover.x1).hypot(ty - pet.mover.y1) < 80.0
                    && (tx - px).hypot(ty - py) < 400.0
                {
                    pet.next_follow = now + 0.5;
                    continue;
                }
                let far = (px - h.x1).hypot(py - h.y1) > 700.0;
                (tx, ty, pet.speed * if far { 1.5 } else { 1.0 })
            };
            let ms = pet.mover.go(tx, ty, speed.max(1.0), now, Some((px, py)));
            pet.next_follow = now + 0.5;
            moves.push((pet.owner, pet.id, tx, ty, ms));
        }
        for (owner, range, damage) in blasts {
            if let Some(ship) = self.ships.get(&owner) {
                let player = ship.player;
                self.pet_kamikaze(player, range, damage, now);
            }
        }
        for (ore_id, owner) in ore_collects {
            if let Some(ship) = self.ships.get(&owner) {
                let player = ship.player;
                self.pet_reached(player, ore_id, now);
            }
        }
        for (box_id, owner) in collects {
            if let Some(ship) = self.ships.get(&owner) {
                let player = ship.player;
                self.pet_reached(player, box_id, now);
            }
        }
        for (owner, id, x, y, ms) in moves {
            if let Some(ship) = self.ships.get(&owner) {
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "MoveCommand",
                    data: json!({"userId": id, "x": x as i64, "y": y as i64, "timeToTarget": ms}),
                }]));
            }
        }
    }

    /// Puts a destroyed ship back at `pos` with the death screen's values (`world.kill_screen_repair`).
    pub fn respawn_player(
        &mut self,
        player: PlayerId,
        pos: Pos,
        hp: i64,
        shield: i64,
        protection_sec: f64,
        now: f64,
    ) {
        let Some(id) = self.by_player.get(&player).copied() else {
            return;
        };
        if let Some(ship) = self.ships.get_mut(&id) {
            ship.alive = true;
            ship.hp = hp;
            ship.shield = shield;
            ship.mover = Mover::new(pos.x, pos.y);
            if protection_sec > 0.0 {
                // the in-place repair's attack protection (`invuln_until`), with the client's shield visual
                ship.effects.add(
                    "immune_until",
                    protection_sec,
                    json!(1),
                    Some("repair"),
                    now,
                    Default::default(),
                );
                ship.protection_on = true;
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "VisualModifierCommand",
                    data: json!({"userId": ship.id.0, "modifier": 33, "attribute": 0,
                                 "additionalAttribute": "", "count": 1, "activated": true}),
                }]));
            }
        }
    }

    /// `world.end_invuln`: the on-the-spot repair's attack protection ends (its time ran out or the player
    /// attacked): the effect goes and the client's shield visual closes.
    /// `flee_range`: some aliens shoot farther while they flee.
    pub(crate) fn fire_range(&self, a: &AlienEntity) -> f64 {
        let r = a.kind.range.max(1.0);
        let boost = &self.low_hp["range_boost"];
        let name = a.kind.name.to_lowercase();
        let mut names = boost["name"].as_array().into_iter().flatten();
        if a.flee.is_some() && names.any(|n| n.as_str().is_some_and(|n| name.contains(n))) {
            r * boost["multiplier"].as_f64().unwrap_or(1.0)
        } else {
            r
        }
    }

    /// `combat_state`: 0 out of range, 1 the battle continues, 2 escaped; the same one at most every 5 s.
    pub(crate) fn combat_state(&mut self, player: PlayerId, state: i64, now: f64) {
        let Some(ship) = self
            .by_player
            .get(&player)
            .copied()
            .and_then(|id| self.ships.get_mut(&id))
        else {
            return;
        };
        let (last, t) = ship.combat_sent;
        if state == last && now - t < 5.0 {
            return;
        }
        ship.combat_sent = (state, now);
        self.send_packets(
            player,
            vec![OutPacket {
                class: "CombatStateCommand",
                data: json!({"combatState": state}),
            }],
        );
    }

    /// `npc_hit_flush`: the damage of a second's shots goes out as one hit.
    fn alien_hits(&mut self, now: f64) {
        let due: Vec<(EntityId, String, PlayerId, i64)> = self
            .aliens
            .values_mut()
            .filter(|a| a.pending_hit.is_some_and(|(at, _, _)| now >= at))
            .filter_map(|a| {
                let (_, p, dmg) = a.pending_hit.take()?;
                // shots without damage (Plutus' tower) say nothing
                (dmg > 0).then(|| (a.id, a.kind.name.clone(), p, dmg))
            })
            .collect();
        for (id, name, player, damage) in due {
            let Some(ship) = self.ship(player).filter(|s| s.alive).map(|s| s.id) else {
                continue;
            };
            let (died, hp, shield) = self.hit(player, damage, now, Some((id, name)), 1);
            let nano = self.ship(player).map_or(0, |s| s.defense.nano);
            let mut packets = vec![OutPacket {
                class: "AttackHitCommand",
                data: json!({"attackType": {"_": "AttackTypeModule", "attackTypeValue": 1}, "attackerId": id.0,
                             "victimId": ship.0, "victimHitpoints": hp, "victimShield": shield, "victimNanoHull": nano,
                             "damage": self.last_damage, "skilled": false, "strike": false, "cannonType": 0}),
            }];
            if died {
                packets.push(OutPacket {
                    class: "ShipDestroyedCommand",
                    data: json!({"destroyedUserId": ship.0, "explosionTypeId": 0}),
                });
            }
            self.send_packets(player, packets);
        }
    }

    /// `alien_ceasefire`: an alien that stopped firing (gave up, out of range, frozen, its target gone) says so, or the client keeps it
    /// turned to its old target.
    fn alien_ceasefires(&mut self, now: f64) {
        let mut ended = Vec::new();
        for a in self.aliens.values() {
            let Some(p) = a.firing else {
                continue;
            };
            let ship = self
                .by_player
                .get(&p)
                .and_then(|id| self.ships.get(id))
                .filter(|s| s.alive && !s.stance.safe());
            let on = a.engaged == Some(p)
                && !a.effects.frozen(now)
                && ship.is_some_and(|s| s.pos(now).distance(a.pos(now)) <= self.fire_range(a));
            if !on {
                ended.push((a.id, p));
            }
        }
        for (id, p) in ended {
            if let Some(a) = self.aliens.get_mut(&id) {
                a.firing = None;
            }
            self.send_packets(
                p,
                vec![OutPacket {
                    class: "AttackAbortLaserCommand",
                    data: json!({"uid": id.0}),
                }],
            );
        }
    }

    /// The one who destroyed a pilot: his session pays the reward or the penalty (`player_combat.on_kill`).
    pub(crate) fn player_killed(&mut self, by: PlayerId, victim: EntityId) {
        if let Some(ship) = self.ships.get(&victim) {
            let msg = SessionMsg::PlayerKilled {
                victim_uid: ship.player.0,
                victim_name: ship.name.clone(),
                victim_loot: ship.loot.clone(),
                victim_faction: ship.faction as i64,
                victim_clan: self.ties.get(&ship.player).map_or(0, |t| t.clan),
            };
            self.send_msg(by, msg);
        }
    }

    /// `threat_tick`: once a second, how many hostile pilots are near (the minimap's indicator, 5 at most).
    fn threats(&mut self, now: f64) {
        const RADIUS: f64 = 2000.0;
        let mut changed = Vec::new();
        for s in self.ships.values().filter(|s| now >= s.threat.1) {
            let near = |o: &&ShipEntity| {
                // clan members, allies and non-aggression partners are no threat, a clan at war always is
                let tie = self.tie(s, o);
                o.id != s.id
                    && o.alive
                    && !o.stance.gone
                    && !o.stance.cloaked
                    && !matches!(tie, 1 | 2)
                    && (o.faction != s.faction || tie == 3)
                    && o.pos(now).distance(s.pos(now)) <= RADIUS
            };
            let n = self.ships.values().filter(near).take(5).count();
            changed.push((s.id, if s.alive { n } else { 0 }));
        }
        for (id, n) in changed {
            let Some(s) = self.ships.get_mut(&id) else {
                continue;
            };
            let old = std::mem::replace(&mut s.threat, (n, now + 1.0)).0;
            if old != n {
                s.send(SessionMsg::Packets(vec![OutPacket {
                    class: "LegacyModule",
                    data: json!({"message": format!("0|n|w|{n}")}),
                }]));
            }
        }
    }

    pub(crate) fn end_protection(&mut self, player: PlayerId) {
        let Some(id) = self.by_player.get(&player).copied() else {
            return;
        };
        let Some(ship) = self.ships.get_mut(&id) else {
            return;
        };
        if !ship.protection_on {
            return;
        }
        ship.protection_on = false;
        ship.effects.remove(Some("immune_until"), Some("repair"));
        let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
            class: "VisualModifierCommand",
            data: json!({"userId": ship.id.0, "modifier": 33, "attribute": 0,
                         "additionalAttribute": "", "count": 0, "activated": false}),
        }]));
        self.log("   attack protection ended".to_string());
    }

    /// Repairs a destroyed ship at full values.
    pub fn repair(&mut self, player: PlayerId) {
        let Some(id) = self.by_player.get(&player).copied() else {
            return;
        };
        if let Some(ship) = self.ships.get_mut(&id) {
            ship.hp = ship.max_hp;
            ship.shield = ship.max_shield;
            ship.alive = true;
        }
    }

    /// The map's entity id for a player's ship.
    pub(crate) fn ship_id_of(&self, player: PlayerId) -> Option<EntityId> {
        self.by_player.get(&player).copied()
    }

    /// Sends packets to one player's session.
    /// Packets for a player's client; what everyone sees (hits, explosions, effects) also goes to the others near (`world.send`).
    pub(crate) fn send_packets(&self, player: PlayerId, packets: Vec<OutPacket>) {
        self.mirror(&[player], &packets);
        self.send_only(player, packets);
    }

    /// Sends packets to every session on the map (`world.send`).
    pub(crate) fn broadcast_packets(&self, packets: Vec<OutPacket>) {
        if packets.is_empty() {
            return;
        }
        for s in self.ships.values() {
            let _ = s.out.send(SessionMsg::Packets(packets.clone()));
        }
    }

    /// A line for `gs.log` (`world.log`): the sessions on the map write it.
    pub(crate) fn log(&self, line: String) {
        for s in self.ships.values() {
            let _ = s.out.send(SessionMsg::Log(line.clone()));
        }
    }

    /// `world.selection`: the alien's live values as a `ShipSelectionCommand`.
    pub(crate) fn selection_packet(&self, id: EntityId) -> Option<OutPacket> {
        let a = self.aliens.get(&id)?;
        let stype = match &a.kind.model {
            Value::String(s) => s
                .parse::<i64>()
                .ok()
                .or_else(|| a.kind.data["npc_id"].as_i64())
                .unwrap_or(0),
            v => v.as_i64().unwrap_or(0),
        };
        let shield_max = a.kind.data["shield"].as_f64().unwrap_or(0.0) as i64;
        let hp_max = a.kind.data["hp"].as_f64().unwrap_or(0.0) as i64;
        Some(OutPacket {
            class: "ShipSelectionCommand",
            data: json!({
                "userId": id.0, "shipType": stype, "shield": a.shield,
                "shieldMax": if shield_max != 0 { shield_max + 1 } else { 0 },
                "hitpoints": a.hp, "hitpointsMax": hp_max, "nanoHull": 0,
                "maxNanoHull": 0, "shieldSkill": false,
            }),
        })
    }

    /// Tells every session the alien's new values; each forwards it only if that alien is its target.
    pub(crate) fn announce_selection(&self, id: EntityId) {
        let Some(packet) = self.selection_packet(id) else {
            return;
        };
        for s in self.ships.values() {
            let _ = s.out.send(SessionMsg::Selection {
                id: id.0 as i64,
                packet: packet.clone(),
            });
        }
    }

    /// Sends a reward to a player's session (a map never writes the profile itself).
    pub(crate) fn reward(&mut self, player: PlayerId, delta: crate::msg::RewardDelta) {
        if let Some(id) = self.by_player.get(&player) {
            if let Some(ship) = self.ships.get(id) {
                let _ = ship.out.send(SessionMsg::Reward(delta));
            }
        }
    }

    /// How many aliens are on the map.
    pub fn alien_count(&self) -> usize {
        self.aliens.len()
    }

    /// An alien's HP.
    pub fn alien_hp(&self, id: EntityId) -> Option<i64> {
        self.aliens.get(&id).map(|a| a.hp)
    }

    /// The capsules on the map (`alien.spawn_capsule`), for the tests and the panel.
    pub fn capsule_count(&self) -> usize {
        self.capsules.len()
    }

    /// A player's timed effects (`world.hero_effects`), for the tests.
    pub fn player_effects(&self, player: PlayerId) -> Option<&lo_core::status_effects::Effects> {
        self.ship(player).map(|s| &s.effects)
    }

    /// A fresh entity id (summons).
    pub(crate) fn next_entity(&mut self) -> u64 {
        let id = self.next_entity;
        self.next_entity += 1;
        id
    }

    /// The players that see an alien.
    pub(crate) fn alien_observers(&self, id: EntityId) -> Vec<PlayerId> {
        self.alien_visible
            .iter()
            .filter(|(_, a)| *a == id)
            .map(|(p, _)| *p)
            .collect()
    }

    /// An alien's position at `now` (the Spaceball).
    pub fn alien_pos(&self, id: EntityId, now: f64) -> Option<Pos> {
        self.aliens.get(&id).map(|a| a.pos(now))
    }

    /// `world.spaceball`: moves the ball and sends its `MoveCommand` to the players that see it.
    pub fn move_alien(&mut self, id: EntityId, to: Pos, speed: f64, now: f64) -> Option<i64> {
        let ms = {
            let a = self.aliens.get_mut(&id)?;
            let ms = a.mover.go(to.x, to.y, speed, now, None);
            a.goal = Some((to.x, to.y, ms));
            ms
        };
        let observers: Vec<PlayerId> = self
            .alien_visible
            .iter()
            .filter(|(_, a)| *a == id)
            .map(|(p, _)| *p)
            .collect();
        let packet = OutPacket {
            class: "MoveCommand",
            data: json!({"userId": id.0, "x": to.x as i64, "y": to.y as i64, "timeToTarget": ms}),
        };
        for player in observers {
            self.send_only(player, vec![packet.clone()]);
        }
        Some(ms)
    }

    /// `world.stop_npc_motion`: the alien stays where it is.
    pub fn stop_alien(&mut self, id: EntityId, now: f64) {
        if let Some(a) = self.aliens.get_mut(&id) {
            a.mover.stop(now);
            a.goal = None;
        }
    }

    /// `goal`: the ball back to the middle at once, with a zero-length `MoveCommand`.
    pub fn teleport_alien(&mut self, id: EntityId, pos: Pos) {
        let Some(a) = self.aliens.get_mut(&id) else {
            return;
        };
        a.mover = Mover::new(pos.x, pos.y);
        a.goal = Some((pos.x, pos.y, 0));
        let observers: Vec<PlayerId> = self
            .alien_visible
            .iter()
            .filter(|(_, x)| *x == id)
            .map(|(p, _)| *p)
            .collect();
        let packet = OutPacket {
            class: "MoveCommand",
            data: json!({"userId": id.0, "x": pos.x as i64, "y": pos.y as i64, "timeToTarget": 0}),
        };
        for player in observers {
            self.send_only(player, vec![packet.clone()]);
        }
    }

    /// How many boxes of a type lie on the map.
    pub fn box_count(&self, tip: &str) -> usize {
        self.boxes.values().filter(|b| b.tip == tip).count()
    }

    /// A box's position (`BoxPos`).
    pub fn box_pos(&self, hash: &str) -> Option<Pos> {
        self.boxes.values().find(|b| b.hash == hash).map(|b| b.pos)
    }

    /// Removes one of the player's boxes (an event box whose reward the session grants) and tells the client.
    pub fn remove_box(&mut self, player: PlayerId, hash: &str) {
        let Some(id) = self.boxes.values().find(|b| b.hash == hash).map(|b| b.id) else {
            return;
        };
        self.boxes.remove(&id);
        self.box_visible.retain(|(_, h)| h != hash);
        let _ = player;
    }

    /// Whether a weapon may fire now.
    pub(crate) fn cooldown_ready(
        &self,
        player: PlayerId,
        weapon: &crate::combat::Weapon,
        now: f64,
    ) -> bool {
        self.fired
            .get(&player)
            .is_none_or(|t| now >= *t + weapon.cooldown)
    }

    /// Records the shot.
    pub(crate) fn mark_fired(
        &mut self,
        player: PlayerId,
        _weapon: &crate::combat::Weapon,
        now: f64,
    ) {
        self.fired.insert(player, now);
    }

    /// Sends the pending events to their player's session and clears them (the map task calls it after each tick).
    pub fn flush_events(&mut self) {
        let events = std::mem::take(&mut self.events);
        for ev in events {
            let player = match &ev {
                GameEvent::Kill { by, .. }
                | GameEvent::BoxCollected { by, .. }
                | GameEvent::OreMined { by, .. }
                | GameEvent::PortalUsed { by, .. }
                | GameEvent::ItemBought { by, .. }
                | GameEvent::Damage { by, .. } => Some(*by),
                GameEvent::Died { player, .. }
                | GameEvent::PlayTime { player, .. }
                | GameEvent::QuestCompleted { player, .. } => Some(*player),
            };
            if let Some(p) = player {
                if let Some(ship) = self.by_player.get(&p).and_then(|id| self.ships.get(id)) {
                    let _ = ship.out.send(SessionMsg::Events(vec![ev]));
                }
            }
        }
    }

    /// One tick: the aliens move and fire at the ships in range, then who sees whom is updated.
    pub fn step(&mut self, now: f64) {
        self.tick += 1;
        self.place_step(now);
        let ships: Vec<(PlayerId, EntityId, Pos)> = self
            .ships
            .values()
            .filter(|s| s.alive)
            .map(|s| (s.player, s.id, s.pos(now)))
            .collect();
        // The P.E.T.s follow their ships (`pet.follow`) and their mines pulse (`pet.mine_step`).
        self.pet_step(now);
        self.pet_mines_step(now);
        self.mines_step(now);
        self.lure_step(now);
        self.effects_step(now);
        // The on-the-spot repair's protection ends when its time runs out (`world.end_invuln`).
        let expired_protection: Vec<PlayerId> = self
            .ships
            .values()
            .filter(|s| s.protection_on && !s.effects.invulnerable(now))
            .map(|s| s.player)
            .collect();
        for player in expired_protection {
            self.end_protection(player);
        }
        // The aliens whose respawn is due (`respawn_tick`).
        let due: Vec<(EntityId, AlienKind, Pos)> = self
            .respawns
            .iter()
            .filter(|(t, _, _, _)| *t <= now)
            .map(|(_, id, kind, pos)| (*id, kind.clone(), *pos))
            .collect();
        self.respawns.retain(|(t, _, _, _)| *t > now);
        for (id, kind, pos) in due {
            // the event it belongs to may be over
            if !self.event_over(&kind.tip) {
                self.respawn_alien(id, kind, pos);
            }
        }
        self.events_step(now);
        // `player_speed`: the alien matches its target's speed (+extra), or drops it above the hp_ratio
        // (`alien.match_speed`).
        let speeds: HashMap<PlayerId, f64> =
            self.ships.values().map(|s| (s.player, s.speed)).collect();
        let mut sped_up: Vec<String> = Vec::new();
        for a in self.aliens.values_mut() {
            // `speed_skill`: once its shield falls to shield_ratio, the alien speeds up (`alien.speed_skill`).
            if let Some(h) = a.kind.abilities.get("speed_skill")
                && !a.ab.contains_key("speed")
            {
                let ratio = h.get("shield_ratio").and_then(Value::as_f64).unwrap_or(0.1);
                if (a.shield as f64) <= (a.max_shield as f64) * ratio {
                    let speed = h.get("speed").and_then(Value::as_f64).unwrap_or(0.0);
                    if speed > 0.0 {
                        a.ab.insert("speed".into(), speed);
                        // the capsules start from when it sped up (`n.ab['capsule_at'] = now`)
                        a.ab.insert("capsule_at".into(), now);
                        sped_up.push(format!("   {} sped up ({})", a.kind.name, speed as i64));
                    }
                }
            }
            if let Some(h) = a.kind.abilities.get("player_speed") {
                let gated = h
                    .get("hp_ratio")
                    .and_then(Value::as_f64)
                    .is_some_and(|r| a.hp as f64 > a.max_hp as f64 * r);
                if gated {
                    a.ab.remove("speed");
                } else if let Some(p) = a.engaged
                    && let Some(sp) = speeds.get(&p)
                {
                    let extra = h.get("extra").and_then(Value::as_f64).unwrap_or(0.0);
                    a.ab.insert("speed".into(), (*sp + extra).max(1.0));
                }
            }
        }
        for line in sped_up {
            self.log(line);
        }
        let prey: Vec<crate::alien::Prey> = ships
            .iter()
            .filter_map(|(player, id, pos)| {
                let stance = self.ships.get(id)?.stance.clone();
                Some(crate::alien::Prey {
                    player: *player,
                    pos: *pos,
                    stance,
                })
            })
            .collect();
        let (w, h) = match self.map_size {
            (w, h) if w > 0.0 && h > 0.0 => (w, h),
            _ => (20000.0, 20000.0),
        };
        let mut escaped = Vec::new();
        let mut noticed = Vec::new();
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        let mut moved = HashSet::new();
        // `n.ambush`: a waiting group wakes together
        let near = |a: &AlienEntity, r: f64| {
            let seen = prey
                .iter()
                .filter(|s| !s.stance.safe() && !s.stance.cloaked);
            { seen }.any(|s| s.pos.distance(a.pos(now)) <= r)
        };
        let awake: HashSet<u64> = self
            .aliens
            .values()
            .filter_map(|a| a.ambush.map(|(r, group)| (a, r, group)))
            .filter(|(a, r, _)| a.engaged.is_some() || near(a, *r))
            .map(|(_, _, group)| group)
            .collect();
        for a in self.aliens.values_mut() {
            if a.ambush.is_some_and(|(_, g)| awake.contains(&g)) {
                (a.ambush, a.kind.hunt, a.next_think) = (None, true, now);
            }
        }
        for id in &ids {
            if let Some(a) = self.aliens.get_mut(id) {
                let before = a.engaged;
                if a.think(now, &mut self.rng, w, h, &prey) {
                    moved.insert(*id);
                }
                escaped.extend(a.escaped.take());
                // a hunter was after the pilot from the start: nothing in the log
                if before.is_none()
                    && !a.kind.hunt
                    && let Some(p) = a.engaged
                    && let Some(s) = prey.iter().find(|s| s.player == p)
                {
                    let d = s.pos.distance(a.pos(now)) as i64;
                    noticed.push(format!("   {} attacking (distance {d})", a.kind.name));
                }
            }
        }
        for line in noticed {
            self.log(line);
        }
        for p in escaped {
            self.combat_state(p, 2, now);
        }
        for id in ids {
            let Some(alien) = self.aliens.get(&id) else {
                continue;
            };
            // only an alien that noticed the player (or was hit) fires; a passive one never does (`npc_think`)
            let parked = alien.flee.as_ref().is_some_and(|f| f.park);
            if alien.kind.passive || parked || alien.engaged.is_none() || now < alien.next_shot {
                continue;
            }
            let (apos, damage, range, period) = (
                alien.pos(now),
                ((alien.kind.damage.max(0) as f64)
                    * (1.0 + alien.ab.get("damage_bonus").copied().unwrap_or(0.0)))
                .round() as i64,
                self.fire_range(alien),
                alien.kind.period.max(0.1),
            );
            let Some((player, ship_id, _)) = ships.iter().find(|(p, id, pos)| {
                Some(*p) == alien.engaged
                    && self.ships.get(id).is_some_and(|s| {
                        s.alive && !s.stance.safe() && !s.effects.invulnerable(now)
                    })
                    && pos.distance(apos) <= range
            }) else {
                continue;
            };
            if damage <= 0 || alien.effects.frozen(now) {
                continue;
            }
            let player = *player;
            if self.shot_at_ally(id, player, now) {
                continue;
            }
            let Some(alien) = self.aliens.get(&id) else {
                continue;
            };
            let data = &alien.kind.data;
            let own = data.get("hit").and_then(Value::as_f64).unwrap_or(0.7);
            let double = data.get("double_chance").and_then(Value::as_f64);
            let blind = alien.effects.accuracy_loss(now);
            let first = alien.next_shot == 0.0;
            // Disruptor's DDoL: a shot every few seconds
            let gap = alien.effects.get("shot_disrupted", now);
            let gap = gap.first().map(|e| e["interval"].clone());
            let slowed = gap.map(|g| {
                let (lo, hi) = (g[0].as_f64().unwrap_or(3.0), g[1].as_f64().unwrap_or(5.0));
                self.rng.uniform(lo, hi)
            });
            let Some(d) = self.ships.get(ship_id).map(|s| s.defense.clone()) else {
                continue;
            };
            let full = self.ships.get(ship_id).is_some_and(|s| s.shield > 0);
            if let Some(a) = self.aliens.get_mut(&id) {
                a.next_shot = now + slowed.unwrap_or(period);
                a.firing = Some(player);
            }
            // `npc_shoot`: the laser, then either the damage counted for the next second or the miss
            let mut packets = Vec::new();
            if first {
                packets.push(OutPacket {
                    class: "LegacyModule",
                    data: json!({"message": format!("0|n|LSH|{}|{}", ship_id.0, id.0)}),
                });
            }
            packets.push(OutPacket {
                class: "AttackLaserRunCommand",
                data: json!({"attackerId": id.0, "targetId": ship_id.0, "laserColor": 0,
                             "isDiminishedBySkillShield": d.laser_taken < 0.0 || (d.white_shield && full),
                             "skilledLaser": false, "visualType": 0}),
            });
            let chance = if d.npc_hit == 1.0 {
                own
            } else {
                (own * d.npc_hit).clamp(0.0, 1.0)
            };
            let aim = chance * (1.0 - blind);
            let roll = self.rng.float();
            if roll < aim * (1.0 - d.evasion) {
                let mut raw = damage as f64 * self.rng.uniform(0.8, 1.0);
                if double.is_some_and(|c| self.rng.float() < c) {
                    raw *= 2.0;
                }
                let dealt = (raw * (1.0 + d.laser_taken).max(0.0)) as i64;
                if let Some(a) = self.aliens.get_mut(&id) {
                    let (at, sum) = match a.pending_hit {
                        Some((at, p, sum)) if p == player => (at, sum),
                        _ => (now + 1.0 - now.rem_euclid(1.0), 0),
                    };
                    a.pending_hit = Some((at, player, sum + dealt));
                }
                self.send_packets(player, packets);
                if d.reflect && raw - dealt as f64 >= 1.0 {
                    self.answer(player, id, raw - dealt as f64, now);
                }
                // `alien.after_shot`: the hit reverses the controls and/or slows the ship.
                self.after_shot(id, player, now);
            } else {
                // a miss is purple, blue when the evasion skill saved the ship
                let skill = roll < aim * (1.0 - (d.evasion - d.skill_evasion));
                packets.push(OutPacket {
                    class: "AttackMissedCommand",
                    data: json!({"attackType": {"_": "AttackTypeModule", "attackTypeValue": 1},
                                 "targetUserId": ship_id.0, "skillColorId": if skill { 3 } else { 0 }}),
                });
                self.send_packets(player, packets);
            }
        }
        self.alien_hits(now);
        self.alien_ceasefires(now);
        self.threats(now);
        // `rocket`: a rocket with its own cooldown and flight (`alien.rocket`); a launcher fires a whole salvo at
        // once (`combat_items.salvo`), and Hexor picks one of its special rockets.
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        for id in &ids {
            let Some(a) = self.aliens.get(id) else {
                continue;
            };
            let Some(r) = a.kind.abilities.get("rocket") else {
                continue;
            };
            if a.engaged.is_none()
                || a.effects.frozen(now)
                || now < a.ab.get("rocket").copied().unwrap_or(0.0)
            {
                continue;
            }
            let Some((player, _, pos)) = ships.iter().find(|(p, ship, _)| {
                Some(*p) == a.engaged
                    && self
                        .ships
                        .get(ship)
                        .is_some_and(|s| s.alive && !s.stance.safe())
            }) else {
                continue;
            };
            let apos = a.pos(now);
            if pos.distance(apos) > a.kind.range {
                continue;
            }
            // Hexor: `random.choice(r['rockets'])`, then the rocket's uid, damage and effect (`items.json`).
            let special = r
                .get("rockets")
                .and_then(Value::as_array)
                .filter(|l| !l.is_empty())
                .map(|l| {
                    let i = self.rng.range(0, l.len() as i64) as usize;
                    l[i].as_str()
                        .and_then(|n| self.rockets.get(n))
                        .cloned()
                        .unwrap_or(Value::Null)
                });
            let launcher = r
                .get("launcher")
                .is_some_and(|v| v.as_bool().unwrap_or(true));
            let (base, kind, count) = if let Some(sp) = &special {
                (
                    sp.get("damage").and_then(Value::as_f64).unwrap_or(0.0),
                    sp.get("uid").and_then(Value::as_i64).unwrap_or(1),
                    1,
                )
            } else if launcher {
                (
                    r.get("damage").and_then(Value::as_f64).unwrap_or(0.0),
                    self.launcher_type,
                    r.get("count").and_then(Value::as_i64).unwrap_or(5),
                )
            } else {
                (
                    r.get("damage").and_then(Value::as_f64).unwrap_or(0.0),
                    r.get("type").and_then(Value::as_i64).unwrap_or(1),
                    1,
                )
            };
            let cooldown = r.get("cooldown_sec").and_then(Value::as_f64).unwrap_or(8.0);
            let hit = self.rng.float() < 0.8;
            let damage = (base * self.rng.uniform(0.85, 1.0)) as i64;
            // The salvo's last rocket lands after `salvo_time`; a single rocket after `rocket_flight_sec`.
            let flight = if launcher {
                salvo_time(pos.distance(apos), count)
            } else {
                0.8
            };
            if let Some(a) = self.aliens.get_mut(id) {
                a.ab.insert("rocket".into(), now + cooldown);
                a.ab.insert("rocket_pending".into(), now + flight);
                a.ab.insert("rocket_hit".into(), if hit { 1.0 } else { 0.0 });
                a.ab.insert("rocket_dmg".into(), damage as f64);
                a.rocket_effect = special.as_ref().and_then(|sp| sp.get("effect").cloned());
            }
            let packet = if launcher {
                OutPacket {
                    class: "HellstormAttackCommand",
                    data: json!({
                        "attackerId": id.0, "targetId": player.0, "hit": hit, "currentLoad": count,
                        "rocketType": {"_": "AmmunitionTypeModule", "typeValue": kind},
                    }),
                }
            } else {
                OutPacket {
                    class: "LegacyModule",
                    data: json!({"message": format!(
                        "0|v|{}|{}|{}|{}|0|0",
                        id.0,
                        player.0,
                        if hit { "H" } else { "M" },
                        kind
                    )}),
                }
            };
            self.send_packets(*player, vec![packet]);
        }
        for id in &ids {
            let Some(a) = self.aliens.get(id) else {
                continue;
            };
            let pending = a.ab.get("rocket_pending").copied().unwrap_or(0.0);
            if pending == 0.0 || now < pending {
                continue;
            }
            let hit = a.ab.get("rocket_hit").copied().unwrap_or(0.0) != 0.0;
            let damage = a.ab.get("rocket_dmg").copied().unwrap_or(0.0) as i64;
            let engaged = a.engaged;
            let effect = a.rocket_effect.clone();
            let tip = a.kind.tip.clone();
            let aname = a.kind.name.clone();
            if let Some(a) = self.aliens.get_mut(id) {
                a.ab.remove("rocket_pending");
                a.rocket_effect = None;
            }
            let Some((player, ship_id, _)) = ships.iter().find(|(p, ship, _)| {
                Some(*p) == engaged && self.ships.get(ship).is_some_and(|s| s.alive)
            }) else {
                continue;
            };
            if !hit {
                self.send_packets(
                    *player,
                    vec![OutPacket {
                        class: "AttackMissedCommand",
                        data: json!({
                            "attackType": {"_": "AttackTypeModule", "attackTypeValue": 0},
                            "targetUserId": player.0,
                            "skillColorId": 0,
                        }),
                    }],
                );
                continue;
            }
            // The special rockets (DCR-250, R-IC3) carry an effect for the ship, with or without damage.
            if let Some(eff) = effect.as_ref().and_then(Value::as_object) {
                let source = format!("rocket_{tip}");
                for (kind, v) in eff {
                    let val = v.get(0).and_then(Value::as_f64).unwrap_or(0.0);
                    let sec = v.get(1).and_then(Value::as_f64).unwrap_or(0.0);
                    self.apply_effect(
                        Some(*player),
                        None,
                        kind,
                        sec,
                        json!(val),
                        Some(&source),
                        now,
                    );
                }
            }
            if damage <= 0 {
                continue;
            }
            let (died, hp, shield) = self.hit(*player, damage, now, Some((*id, aname)), 1);
            self.send_packets(
                *player,
                vec![OutPacket {
                    class: "AttackHitCommand",
                    data: json!({
                        "attackType": {"_": "AttackTypeModule", "attackTypeValue": 0},
                        "attackerId": id.0,
                        "victimId": ship_id.0,
                        "victimHitpoints": hp,
                        "victimShield": shield,
                        "victimNanoHull": 0,
                        "damage": self.last_damage,
                        "skilled": false,
                        "strike": false,
                        "cannonType": 0,
                    }),
                }],
            );
            if died {
                self.send_packets(
                    *player,
                    vec![OutPacket {
                        class: "ShipDestroyedCommand",
                        data: json!({"destroyedUserId": ship_id.0, "explosionTypeId": 0}),
                    }],
                );
            }
        }
        // `drop_mine`: below hp_ratio, while fighting, every cooldown_sec, at most max_count mines alive
        // (`alien.drop_mines`; ACM-01 defaults for the mine itself).
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        for id in ids {
            let Some((engaged, frozen, hp, max_hp, apos, abilities, mine_at)) =
                self.aliens.get(&id).map(|a| {
                    (
                        a.engaged,
                        a.effects.frozen(now),
                        a.hp,
                        a.max_hp,
                        a.pos(now),
                        a.kind.abilities.clone(),
                        a.ab.get("mine").copied().unwrap_or(0.0),
                    )
                })
            else {
                continue;
            };
            let Some(m) = abilities.get("drop_mine") else {
                continue;
            };
            if engaged.is_none() || frozen || now < mine_at {
                continue;
            }
            let ratio = m.get("hp_ratio").and_then(Value::as_f64).unwrap_or(0.5);
            if (hp as f64) > (max_hp as f64) * ratio {
                continue;
            }
            let cooldown = m
                .get("cooldown_sec")
                .and_then(Value::as_f64)
                .unwrap_or(15.0);
            if let Some(a) = self.aliens.get_mut(&id) {
                a.ab.insert("mine".into(), now + cooldown);
            }
            let max_count = m.get("max_count").and_then(Value::as_i64).unwrap_or(4);
            let live = self.dropped_mines.iter().filter(|d| d.owner == id).count() as i64;
            if live >= max_count {
                continue;
            }
            let Some((player, _, ppos)) = ships.iter().find(|(p, ship, _)| {
                Some(*p) == engaged && self.ships.get(ship).is_some_and(|s| s.alive)
            }) else {
                continue;
            };
            let (mut x, mut y) = (apos.x, apos.y);
            if m.get("target").and_then(Value::as_bool) == Some(true) {
                let angle = self.rng.uniform(0.0, std::f64::consts::TAU);
                let radius = m["radius"].as_array().cloned().unwrap_or_default();
                let lo = radius.first().and_then(Value::as_f64).unwrap_or(250.0);
                let hi = radius.get(1).and_then(Value::as_f64).unwrap_or(500.0);
                let r = self.rng.uniform(lo, hi.max(lo));
                x = ppos.x + angle.cos() * r;
                y = ppos.y + angle.sin() * r;
            }
            let (w, h) = self.map_size;
            x = x.clamp(0.0, w.max(0.0));
            y = y.clamp(0.0, h.max(0.0));
            self.mine_seq += 1;
            let hash = format!("U{}_{}", id.0, self.mine_seq);
            self.dropped_mines.push(DroppedMine {
                hash: hash.clone(),
                x,
                y,
                owner: id,
                armed_at: now + 5.0,
                end_time: now + 120.0,
            });
            if let Some(ship) = self.ships.values().find(|s| s.player == *player) {
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "AddMineCommand",
                    data: json!({"hash": hash, "x": x as i64, "y": y as i64, "typeId": 1,
                                 "maxSkill1": false, "maxSkill5b": false}),
                }]));
            }
        }
        // The dropped mines: expire, then explode when the player is within 125 (`combat_items.mine_tick`).
        let mut exploded: Vec<DroppedMine> = Vec::new();
        self.dropped_mines.retain(|d| {
            if now >= d.end_time {
                return false;
            }
            let near = ships
                .iter()
                .any(|(_, _, pos)| pos.distance(Pos::new(d.x, d.y)) <= 125.0);
            if near && now >= d.armed_at {
                exploded.push(d.clone());
                return false;
            }
            true
        });
        for d in exploded {
            let Some((player, _, _)) = ships.iter().find(|(p, _, _)| {
                self.aliens
                    .get(&d.owner)
                    .is_some_and(|a| Some(*p) == a.engaged)
            }) else {
                continue;
            };
            let (died, _hp, _shield) = {
                let Some(ship_id) = self.by_player.get(player).copied() else {
                    continue;
                };
                let Some(ship) = self.ships.get_mut(&ship_id) else {
                    continue;
                };
                let hit_max = ship.max_hp;
                let sh = ((hit_max as f64) * 0.2 * 0.8) as i64;
                let sh = sh.min(ship.shield);
                let hull = ((hit_max as f64) * 0.2) as i64 - sh;
                let hull = hull.min((ship.hp - 1).max(0));
                ship.shield -= sh;
                ship.hp -= hull;
                let _ = ship.out.send(SessionMsg::Damaged {
                    hp: ship.hp,
                    shield: ship.shield,
                });
                (ship.hp <= 0, ship.hp, ship.shield)
            };
            let Some(ship) = self.ships.values().find(|s| s.player == *player) else {
                continue;
            };
            let mut packets = vec![
                OutPacket {
                    class: "LegacyModule",
                    data: json!({"message": format!("0|n|MIN|{}", d.hash)}),
                },
                OutPacket {
                    class: "RemoveMineCommand",
                    data: json!({"hash": d.hash}),
                },
            ];
            if died {
                packets.push(OutPacket {
                    class: "ShipDestroyedCommand",
                    data: json!({"destroyedUserId": ship.id.0, "explosionTypeId": 0}),
                });
            }
            let _ = ship.out.send(SessionMsg::Packets(packets));
        }
        // `explode_on_contact`: within its radius the alien explodes on the player and leaves without a reward
        // (`alien.kamikaze`); inverse_absorb is not modelled.
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        for id in ids {
            let Some(a) = self.aliens.get(&id) else {
                continue;
            };
            let Some(k) = a.kind.abilities.get("explode_on_contact") else {
                continue;
            };
            if a.engaged.is_none() || a.effects.frozen(now) {
                continue;
            }
            let Some((player, ship_id, pos)) = ships.iter().find(|(p, ship, _)| {
                Some(*p) == a.engaged && self.ships.get(ship).is_some_and(|s| s.alive)
            }) else {
                continue;
            };
            let radius = k.get("radius").and_then(Value::as_f64).unwrap_or(0.0);
            let dist = pos.distance(a.pos(now));
            if dist > radius || radius <= 0.0 {
                continue;
            }
            let base = k.get("damage").and_then(Value::as_f64).unwrap_or(0.0);
            let damage = match k.get("at_edge").and_then(Value::as_f64) {
                Some(edge) => (base * (1.0 - (1.0 - edge) * (dist / radius).min(1.0))) as i64,
                None => base as i64,
            };
            let aname = self
                .aliens
                .get(&id)
                .map(|a| a.kind.name.clone())
                .unwrap_or_default();
            self.aliens.remove(&id);
            self.forget_alien(id, PlayerId(u64::MAX));
            let (died, hp, shield) = self.hit(*player, damage, now, Some((id, aname)), 1);
            let mut packets = vec![OutPacket {
                class: "AttackHitCommand",
                data: json!({
                    "attackType": {"_": "AttackTypeModule", "attackTypeValue": 0},
                    "attackerId": id.0,
                    "victimId": ship_id.0,
                    "victimHitpoints": hp,
                    "victimShield": shield,
                    "victimNanoHull": 0,
                    "damage": self.last_damage,
                    "skilled": false,
                    "strike": false,
                    "cannonType": 0,
                }),
            }];
            packets.push(OutPacket {
                class: "ShipDestroyedCommand",
                data: json!({"destroyedUserId": id.0, "explosionTypeId": 0}),
            });
            if died {
                packets.push(OutPacket {
                    class: "ShipDestroyedCommand",
                    data: json!({"destroyedUserId": ship_id.0, "explosionTypeId": 0}),
                });
            }
            self.send_packets(*player, packets);
        }
        // `sticky_bomb`: a delayed hit every interval_sec while in range (`alien.bomb`).
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        for id in &ids {
            let Some(a) = self.aliens.get(id) else {
                continue;
            };
            let Some(b) = a.kind.abilities.get("sticky_bomb") else {
                continue;
            };
            if a.engaged.is_none() || a.effects.frozen(now) {
                continue;
            }
            let Some((player, _, pos)) = ships.iter().find(|(p, ship, _)| {
                Some(*p) == a.engaged && self.ships.get(ship).is_some_and(|s| s.alive)
            }) else {
                continue;
            };
            if pos.distance(a.pos(now)) > a.kind.range * 2.0 {
                continue;
            }
            let interval = b.get("interval_sec").and_then(Value::as_f64).unwrap_or(1.0);
            if !a.ab.contains_key("bomb") {
                if let Some(a) = self.aliens.get_mut(id) {
                    a.ab.insert("bomb".into(), now + interval);
                }
                continue;
            }
            if now < a.ab.get("bomb").copied().unwrap_or(0.0) {
                continue;
            }
            let damage = match b.get("damage") {
                Some(Value::Array(range)) => {
                    let lo = range.first().and_then(Value::as_i64).unwrap_or(0);
                    let hi = range.get(1).and_then(Value::as_i64).unwrap_or(lo);
                    self.rng.int(lo, hi)
                }
                Some(v) => v.as_i64().unwrap_or(0),
                None => 0,
            };
            let group = b.get("group").and_then(Value::as_i64).unwrap_or(1).max(1);
            let damage = damage / group;
            let delay = b.get("delay_sec").and_then(Value::as_f64).unwrap_or(2.0);
            if let Some(a) = self.aliens.get_mut(id) {
                a.ab.insert("bomb".into(), now + interval);
                a.ab.insert("bomb_pending".into(), now + delay);
                a.ab.insert("bomb_dmg".into(), damage as f64);
            }
            if let Some(ship) = self.ships.values().find(|s| s.player == *player) {
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "LegacyModule",
                    data: json!({"message": format!("0|v|{}|{}|H|1|0|0", id.0, player.0)}),
                }]));
            }
        }
        for id in &ids {
            let Some(a) = self.aliens.get(id) else {
                continue;
            };
            let aname = a.kind.name.clone();
            let pending = a.ab.get("bomb_pending").copied().unwrap_or(0.0);
            if pending == 0.0 || now < pending {
                continue;
            }
            let damage = a.ab.get("bomb_dmg").copied().unwrap_or(0.0) as i64;
            let Some((player, ship_id, _)) = ships.iter().find(|(p, ship, _)| {
                Some(*p) == a.engaged && self.ships.get(ship).is_some_and(|s| s.alive)
            }) else {
                if let Some(a) = self.aliens.get_mut(id) {
                    a.ab.remove("bomb_pending");
                }
                continue;
            };
            if let Some(a) = self.aliens.get_mut(id) {
                a.ab.remove("bomb_pending");
            }
            let (died, hp, shield) = self.hit(*player, damage, now, Some((*id, aname)), 1);
            self.send_packets(
                *player,
                vec![OutPacket {
                    class: "AttackHitCommand",
                    data: json!({
                        "attackType": {"_": "AttackTypeModule", "attackTypeValue": 0},
                        "attackerId": id.0,
                        "victimId": ship_id.0,
                        "victimHitpoints": hp,
                        "victimShield": shield,
                        "victimNanoHull": 0,
                        "damage": self.last_damage,
                        "skilled": false,
                        "strike": false,
                        "cannonType": 0,
                    }),
                }],
            );
            if died {
                self.send_packets(
                    *player,
                    vec![OutPacket {
                        class: "ShipDestroyedCommand",
                        data: json!({"destroyedUserId": ship_id.0, "explosionTypeId": 0}),
                    }],
                );
            }
        }
        // `singularity`: a damage-per-second field on the player, total limited (`alien.singularity`/`dot_tick`).
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        let mut started = None;
        for id in &ids {
            let Some(a) = self.aliens.get(id) else {
                continue;
            };
            let Some(s) = a.kind.abilities.get("singularity") else {
                continue;
            };
            if a.engaged.is_none()
                || a.effects.frozen(now)
                || now < a.ab.get("singularity").copied().unwrap_or(0.0)
            {
                continue;
            }
            let apos = a.pos(now);
            let Some((player, _, pos)) = ships.iter().find(|(p, ship, _)| {
                Some(*p) == a.engaged && self.ships.get(ship).is_some_and(|s| s.alive)
            }) else {
                continue;
            };
            let range = s.get("range").and_then(Value::as_f64).unwrap_or(0.0);
            if pos.distance(apos) > range {
                continue;
            }
            let cooldown = s
                .get("cooldown_sec")
                .and_then(Value::as_f64)
                .unwrap_or(30.0);
            let duration = s
                .get("duration_sec")
                .and_then(Value::as_f64)
                .unwrap_or(10.0);
            let dps = s
                .get("damage_per_sec")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let maximum = s
                .get("maximum")
                .and_then(Value::as_f64)
                .unwrap_or(dps * duration);
            let visual = s.get("visual").and_then(Value::as_bool).unwrap_or(true);
            if let Some(a) = self.aliens.get_mut(id) {
                a.ab.insert("singularity".into(), now + cooldown);
                a.ab.insert("sing_until".into(), now + duration);
                a.ab.insert("sing_remaining".into(), maximum);
                a.ab.insert("sing_next".into(), now + 1.0);
                a.ab.insert("sing_visual".into(), if visual { 1.0 } else { 0.0 });
            }
            if visual {
                started = Some(*player);
            }
        }
        let mut any_visual = false;
        for id in &ids {
            let Some(a) = self.aliens.get(id) else {
                continue;
            };
            let until = a.ab.get("sing_until").copied().unwrap_or(0.0);
            if until <= now {
                continue;
            }
            let visual = a.ab.get("sing_visual").copied().unwrap_or(0.0) != 0.0;
            if visual {
                any_visual = true;
            }
            if now < a.ab.get("sing_next").copied().unwrap_or(f64::MAX) {
                continue;
            }
            let Some((player, ship_id, pos)) = ships.iter().find(|(p, ship, _)| {
                Some(*p) == a.engaged && self.ships.get(ship).is_some_and(|s| s.alive)
            }) else {
                continue;
            };
            let range = a
                .kind
                .abilities
                .get("singularity")
                .and_then(|s| s.get("range"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let next = a.ab.get("sing_next").copied().unwrap_or(now) + 1.0;
            if a.pos(now).distance(*pos) > range {
                if let Some(a) = self.aliens.get_mut(id) {
                    a.ab.insert("sing_next".into(), next);
                }
                continue;
            }
            let dps = a
                .kind
                .abilities
                .get("singularity")
                .and_then(|s| s.get("damage_per_sec"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let remaining = a.ab.get("sing_remaining").copied().unwrap_or(0.0);
            let damage = dps.min(remaining) as i64;
            if let Some(a) = self.aliens.get_mut(id) {
                a.ab.insert("sing_next".into(), next);
                a.ab.insert("sing_remaining".into(), remaining - damage as f64);
            }
            if damage > 0 {
                let aname = self
                    .aliens
                    .get(id)
                    .map(|a| a.kind.name.clone())
                    .unwrap_or_default();
                let (died, hp, shield) = self.hit(*player, damage, now, Some((*id, aname)), 1);
                self.send_packets(
                    *player,
                    vec![OutPacket {
                        class: "AttackHitCommand",
                        data: json!({
                            "attackType": {"_": "AttackTypeModule", "attackTypeValue": 1},
                            "attackerId": id.0,
                            "victimId": ship_id.0,
                            "victimHitpoints": hp,
                            "victimShield": shield,
                            "victimNanoHull": 0,
                            "damage": self.last_damage,
                            "skilled": false,
                            "strike": false,
                            "cannonType": 0,
                        }),
                    }],
                );
                if died {
                    self.send_packets(
                        *player,
                        vec![OutPacket {
                            class: "ShipDestroyedCommand",
                            data: json!({"destroyedUserId": ship_id.0, "explosionTypeId": 0}),
                        }],
                    );
                }
            }
        }
        if let Some(player) = started
            && !self.sing_visual
        {
            if let Some(ship) = self.ships.values().find(|s| s.player == player) {
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "VisualModifierCommand",
                    data: json!({"userId": player.0, "modifier": 21, "attribute": 0,
                                 "additionalAttribute": "", "count": 0, "activated": true}),
                }]));
            }
            self.sing_visual = true;
            self.sing_player = Some(player);
        }
        if self.sing_visual && !any_visual {
            let player = self.sing_player.take().unwrap_or(PlayerId(0));
            if let Some(ship) = self.ships.values().find(|s| s.player == player) {
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "VisualModifierCommand",
                    data: json!({"userId": player.0, "modifier": 21, "attribute": 0,
                                 "additionalAttribute": "", "count": 0, "activated": false}),
                }]));
            }
            self.sing_visual = false;
        }
        // `follow`: every 5 s the alien wanders around the nearest alien named in target (`alien.follow`).
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        for id in &ids {
            let Some(a) = self.aliens.get(id) else {
                continue;
            };
            let Some(f) = a.kind.abilities.get("follow") else {
                continue;
            };
            if now < a.ab.get("follow").copied().unwrap_or(0.0) {
                continue;
            }
            let target = f
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            let apos = a.pos(now);
            let nearest = self
                .aliens
                .iter()
                .filter(|(mid, m)| {
                    *mid != id && m.hp > 0 && m.kind.name.to_lowercase().contains(&target)
                })
                .min_by(|(_, l), (_, r)| {
                    l.pos(now)
                        .distance(apos)
                        .total_cmp(&r.pos(now).distance(apos))
                })
                .map(|(_, m)| m.pos(now));
            let radius = f["radius"].as_array().cloned().unwrap_or_default();
            let lo = radius.first().and_then(Value::as_f64).unwrap_or(150.0);
            let hi = radius.get(1).and_then(Value::as_f64).unwrap_or(450.0);
            if let Some(g) = nearest
                && let Some(a) = self.aliens.get_mut(id)
            {
                a.ab.insert("follow".into(), now + 5.0);
                a.ab.insert("guard_x".into(), g.x);
                a.ab.insert("guard_y".into(), g.y);
                a.ab.insert("guard_lo".into(), lo);
                a.ab.insert("guard_hi".into(), hi);
            }
        }
        // `improvement`: every cooldown_sec the healer repairs the matching aliens' hulls in range (`alien.heal`).
        let healers: Vec<(EntityId, Pos, Value)> = self
            .aliens
            .iter()
            .filter_map(|(id, a)| {
                let h = a.kind.abilities.get("improvement")?;
                if now < a.ab.get("improvement").copied().unwrap_or(0.0) {
                    return None;
                }
                Some((*id, a.pos(now), h.clone()))
            })
            .collect();
        let mut heals: Vec<(EntityId, EntityId, i64, i64)> = Vec::new();
        for (hid, hpos, h) in &healers {
            let targets: Vec<String> = h["target"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_lowercase)
                .collect();
            let range = h.get("range").and_then(Value::as_f64).unwrap_or(0.0);
            for (mid, m) in &self.aliens {
                if mid == hid || m.hp <= 0 || m.hp >= m.max_hp {
                    continue;
                }
                if !targets.is_empty()
                    && !targets
                        .iter()
                        .any(|s| m.kind.name.to_lowercase().contains(s))
                {
                    continue;
                }
                if m.pos(now).distance(*hpos) > range {
                    continue;
                }
                let missing = m.max_hp - m.hp;
                let amount = h
                    .get("hp_sec")
                    .and_then(Value::as_f64)
                    .map_or_else(
                        || {
                            (m.max_hp as f64
                                * h.get("hp_ratio").and_then(Value::as_f64).unwrap_or(0.0))
                                as i64
                        },
                        |v| v as i64,
                    )
                    .min(missing);
                if amount > 0 {
                    heals.push((*hid, *mid, m.hp + amount, amount));
                }
            }
        }
        for (hid, _, _, _) in &heals {
            if let Some(a) = self.aliens.get_mut(hid)
                && let Some(h) = a.kind.abilities.get("improvement").cloned()
            {
                let cd = h.get("cooldown_sec").and_then(Value::as_f64).unwrap_or(1.0);
                a.ab.insert("improvement".into(), now + cd);
            }
        }
        for (hid, mid, hp_after, amount) in &heals {
            if let Some(m) = self.aliens.get_mut(mid) {
                m.hp = *hp_after;
            }
            let msg = format!("0|A|HL|{}|{}|HPT|{}|{}", hid.0, mid.0, hp_after, amount);
            let observers: Vec<PlayerId> = self
                .alien_visible
                .iter()
                .filter(|(_, a)| a == mid)
                .map(|(p, _)| *p)
                .collect();
            for player in observers {
                if let Some(ship) = self.ships.values().find(|s| s.player == player) {
                    let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                        class: "LegacyModule",
                        data: json!({"message": msg}),
                    }]));
                }
            }
            self.announce_selection(*mid);
        }
        // `periodic_emp`: while fighting, in range, every cooldown_sec (`alien.periodic_emp`).
        for id in self.aliens.keys().copied().collect::<Vec<_>>() {
            let Some(a) = self.aliens.get(&id) else {
                continue;
            };
            let Some(e) = a.kind.abilities.get("periodic_emp") else {
                continue;
            };
            if a.kind.passive
                || a.engaged.is_none()
                || a.effects.frozen(now)
                || now < a.ab.get("emp_next").copied().unwrap_or(0.0)
            {
                continue;
            }
            let apos = a.pos(now);
            let Some((player, _, pos)) = ships.iter().find(|(p, ship, _)| {
                Some(*p) == a.engaged && self.ships.get(ship).is_some_and(|s| s.alive)
            }) else {
                continue;
            };
            let range = e.get("range").and_then(Value::as_f64).unwrap_or(0.0);
            if pos.distance(apos) > range {
                continue;
            }
            let cooldown = e
                .get("cooldown_sec")
                .and_then(Value::as_f64)
                .unwrap_or(30.0);
            let name = a.kind.name.clone();
            if let Some(a) = self.aliens.get_mut(&id) {
                a.ab.insert("emp_next".into(), now + cooldown);
            }
            if let Some(ship) = self.ships.values().find(|s| s.player == *player) {
                let _ = ship.out.send(SessionMsg::Emp { name });
            }
        }
        // `death_ray`: while fighting, farther than its distance (the rays come from outside the map), every
        // interval for 80-120 % of its damage (`alien.death_ray`).
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        for id in ids {
            let Some(a) = self.aliens.get(&id) else {
                continue;
            };
            let Some(beam) = a.kind.abilities.get("death_beam") else {
                continue;
            };
            if a.kind.passive
                || a.engaged.is_none()
                || a.effects.frozen(now)
                || now < a.ab.get("beam").copied().unwrap_or(0.0)
            {
                continue;
            }
            let apos = a.pos(now);
            let Some((player, ship_id, pos)) = ships.iter().find(|(p, ship, _)| {
                Some(*p) == a.engaged && self.ships.get(ship).is_some_and(|s| s.alive)
            }) else {
                continue;
            };
            let distance = beam.get("distance").and_then(Value::as_f64).unwrap_or(0.0);
            if pos.distance(apos) <= distance {
                continue;
            }
            let aname = a.kind.name.clone();
            let interval = beam
                .get("interval_sec")
                .and_then(Value::as_f64)
                .unwrap_or(1.0);
            let base = beam.get("damage").and_then(Value::as_f64).unwrap_or(0.0);
            if let Some(a) = self.aliens.get_mut(&id) {
                a.ab.insert("beam".into(), now + interval);
            }
            let damage = (base * self.rng.uniform(0.8, 1.2)).round() as i64;
            let (died, hp, shield) = self.hit(*player, damage, now, Some((id, aname)), 1);
            self.send_packets(
                *player,
                vec![OutPacket {
                    class: "AttackHitCommand",
                    data: json!({
                        "attackType": {"_": "AttackTypeModule", "attackTypeValue": 0},
                        "attackerId": id.0,
                        "victimId": ship_id.0,
                        "victimHitpoints": hp,
                        "victimShield": shield,
                        "victimNanoHull": 0,
                        "damage": self.last_damage,
                        "skilled": false,
                        "strike": false,
                        "cannonType": 0,
                    }),
                }],
            );
            if died {
                self.send_packets(
                    *player,
                    vec![OutPacket {
                        class: "ShipDestroyedCommand",
                        data: json!({"destroyedUserId": ship_id.0, "explosionTypeId": 0}),
                    }],
                );
            }
        }
        // `regeneration` and `repair_while_summons_alive` (`world.npc_regen` / `alien.summon_repair`): one heal a
        // second, the regeneration only after its cooldown without a hit.
        let live: HashSet<EntityId> = self.aliens.keys().copied().collect();
        let mut healed: Vec<EntityId> = Vec::new();
        for (id, a) in self.aliens.iter_mut() {
            if a.hp <= 0 {
                continue;
            }
            if let Some(r) = a.kind.abilities.get("regeneration")
                && now >= a.ab.get("next_regen").copied().unwrap_or(0.0)
                && now - a.last_hit >= r.get("cooldown_sec").and_then(Value::as_f64).unwrap_or(5.0)
            {
                a.ab.insert("next_regen".into(), now + 1.0);
                let before = (a.hp, a.shield);
                let hp_sec = r.get("hp_sec").and_then(Value::as_f64).unwrap_or(0.0) as i64;
                a.hp = (a.hp + hp_sec).min(a.max_hp);
                let shield_sec = r
                    .get("shield_per_sec")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0) as i64;
                a.shield = (a.shield + shield_sec).min(a.max_shield);
                if (a.hp, a.shield) != before {
                    healed.push(*id);
                }
            }
            // Every alien refills its shield out of combat (`world.npc_shield_regen`), not its hull.
            if a.shield < a.max_shield
                && a.engaged.is_none()
                && now - a.last_hit >= 15.0
                && now >= a.ab.get("next_shield_regen").copied().unwrap_or(0.0)
            {
                a.ab.insert("next_shield_regen".into(), now + 1.0);
                let step = ((a.max_shield as f64) * 0.0025) as i64;
                a.shield = (a.shield + step.max(1)).min(a.max_shield);
                healed.push(*id);
            }
            if let Some(r) = a.kind.abilities.get("repair_while_summons_alive")
                && now >= a.ab.get("repair").copied().unwrap_or(0.0)
            {
                a.children.retain(|id| live.contains(id));
                if !a.children.is_empty() && a.hp < a.max_hp {
                    a.ab.insert("repair".into(), now + 1.0);
                    let hp_sec = r.get("hp_sec").and_then(Value::as_f64).unwrap_or(0.0) as i64;
                    a.hp = (a.hp + hp_sec).min(a.max_hp);
                    healed.push(*id);
                }
            }
        }
        for id in healed {
            self.announce_selection(id);
        }
        // Poison and expired effects (`world.step`: `n.effect.poison_due` / `expired`).
        let mut venom = Vec::new();
        let mut poisoned: Vec<(EntityId, AlienKind, Pos, HashSet<EntityId>)> = Vec::new();
        for (id, a) in self.aliens.iter_mut() {
            for dmg in a.effects.poison_due(now) {
                match a.poisoner {
                    Some(p) => venom.push((*id, p, dmg as i64)),
                    None => a.hp = (a.hp - dmg as i64).max(0),
                }
            }
            a.effects.expired(now);
            if a.hp <= 0 {
                poisoned.push((*id, a.kind.clone(), a.pos(now), a.children.clone()));
            }
        }
        for (id, kind, pos, children) in poisoned {
            self.aliens.remove(&id);
            self.alien_scatter_summons(&children, &kind.abilities, now);
            self.forget_alien(id, PlayerId(u64::MAX));
            self.schedule_respawn(id, &kind, pos, now);
        }
        for (id, player, damage) in venom {
            let blow = crate::Blow {
                damage,
                attack_type: 1,
                hull_only: true,
                ..Default::default()
            };
            self.strike(player, id, &blow, now);
        }
        self.abilities_step(now);
        self.refresh_aliens(now, &moved);
        self.refresh_items(now);
        self.refresh_visibility(now);
    }

    /// Sends the boxes and ores that entered or left a view, and the expired boxes (`item_filter`).
    fn refresh_items(&mut self, now: f64) {
        let expired: Vec<String> = self
            .boxes
            .values()
            .filter(|b| b.end_time.is_some_and(|e| now > e))
            .map(|b| b.hash.clone())
            .collect();
        for hash in expired {
            if let Some(id) = self.boxes.values().find(|b| b.hash == hash).map(|b| b.id) {
                self.boxes.remove(&id);
            }
            let observers: Vec<PlayerId> = self
                .box_visible
                .iter()
                .filter(|(_, h)| *h == hash)
                .map(|(p, _)| *p)
                .collect();
            for player in observers {
                if let Some(ship) = self.ships.values().find(|s| s.player == player) {
                    let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                        class: "RemoveCollectableCommand",
                        data: json!({"collected": false, "hash": hash}),
                    }]));
                }
            }
            self.box_visible.retain(|(_, h)| *h != hash);
        }
        let ships: Vec<(PlayerId, EntityId, Pos)> = self
            .ships
            .values()
            .filter(|s| s.alive)
            .map(|s| (s.player, s.id, s.pos(now)))
            .collect();
        let mut boxes_now = HashSet::new();
        let mut ores_now = HashSet::new();
        for (player, ship_id, ship_pos) in &ships {
            let Some(ship) = self.ships.get(ship_id) else {
                continue;
            };
            let mine = |b: &&BoxEntity| b.only.is_none_or(|p| p == *player);
            for b in self.boxes.values().filter(mine) {
                let key = (*player, b.hash.clone());
                let seen = self.box_visible.contains(&key);
                let lim = if seen { self.box_drop } else { self.box_sight };
                if b.pos.distance(*ship_pos) <= lim {
                    boxes_now.insert(key);
                    if !seen {
                        let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                            class: "AddBoxCommand",
                            data: json!({"hash": b.hash, "boxType": if b.tag.is_some_and(|t| t != *player && !self.same_group(t, *player)) { "FROM_SHIP_BLOCKED" } else { &b.tip },
                                         "x": b.pos.x as i64, "y": b.pos.y as i64}),
                        }]));
                    }
                }
            }
            for o in self.ores.values() {
                let key = (*player, o.hash.clone());
                let seen = self.ore_visible.contains(&key);
                let lim = if seen { self.box_drop } else { self.box_sight };
                if o.pos.distance(*ship_pos) <= lim {
                    ores_now.insert(key);
                    if !seen {
                        let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                            class: "AddOreCommand",
                            data: json!({"hash": o.hash,
                                         "oreType": {"_": "OreTypeModule", "typeValue": o.type_id},
                                         "x": o.pos.x as i64, "y": o.pos.y as i64}),
                        }]));
                    }
                }
            }
        }
        // out of view, or collected: the client forgets it
        for (player, hash) in self.box_visible.difference(&boxes_now) {
            if let Some(ship) = self.ships.values().find(|s| s.player == *player) {
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "RemoveCollectableCommand",
                    data: json!({"collected": false, "hash": hash}),
                }]));
            }
        }
        for (player, hash) in self.ore_visible.difference(&ores_now) {
            if let Some(ship) = self.ships.values().find(|s| s.player == *player) {
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "RemoveCollectableCommand",
                    data: json!({"collected": false, "hash": hash}),
                }]));
            }
        }
        self.box_visible = boxes_now;
        self.ore_visible = ores_now;
    }

    /// Sends the aliens that entered or left a view, and the moves of `moved` (`visible_msgs`/`show`).
    fn refresh_aliens(&mut self, now: f64, moved: &HashSet<EntityId>) {
        let ships: Vec<(PlayerId, EntityId, Pos)> = self
            .ships
            .values()
            .filter(|s| s.alive)
            .map(|s| (s.player, s.id, s.pos(now)))
            .collect();
        let mut current = HashSet::new();
        for (player, ship_id, ship_pos) in &ships {
            let Some(ship) = self.ships.get(ship_id) else {
                continue;
            };
            for (id, alien) in &self.aliens {
                let pos = alien.pos(now);
                if !self.wide && pos.distance(*ship_pos) > self.sight * ship.vision {
                    continue;
                }
                let seen = self.alien_visible.contains(&(*player, *id));
                current.insert((*player, *id));
                let mut packets = Vec::new();
                if !seen {
                    let mut data = alien.kind.create.clone();
                    if !data.is_object() {
                        data = json!({"userId": id.0, "userName": alien.kind.name, "npc": true});
                    }
                    data["userId"] = json!(id.0);
                    data["x"] = json!(pos.x as i64);
                    data["y"] = json!(pos.y as i64);
                    packets.push(OutPacket {
                        class: "ShipCreateCommand",
                        data,
                    });
                    packets.extend(alien.images.iter().cloned());
                    if alien.mover.t1 > now
                        && let Some((tx, ty, _)) = alien.goal
                    {
                        packets.push(OutPacket {
                            class: "MoveCommand",
                            data: json!({"userId": id.0, "x": tx as i64, "y": ty as i64,
                                         "timeToTarget": alien.mover.ms_left(now)}),
                        });
                    }
                } else if moved.contains(id)
                    && let Some((tx, ty, ms)) = alien.goal
                {
                    packets.push(OutPacket {
                        class: "MoveCommand",
                        data: json!({"userId": id.0, "x": tx as i64, "y": ty as i64, "timeToTarget": ms}),
                    });
                }
                if !packets.is_empty() {
                    let _ = ship.out.send(SessionMsg::Packets(packets));
                }
            }
        }
        let gone: Vec<(PlayerId, EntityId)> =
            self.alien_visible.difference(&current).copied().collect();
        for (player, id) in gone {
            if let Some(ship) = self.ships.values().find(|s| s.player == player) {
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "ShipRemoveCommand",
                    data: json!({"userId": id.0}),
                }]));
            }
        }
        self.alien_visible = current;
    }

    /// Removes a dead alien from the other clients that saw it (`kill`: the killer already got `ShipDestroyed`).
    pub(crate) fn forget_alien(&mut self, id: EntityId, except: PlayerId) {
        let observers: Vec<PlayerId> = self
            .alien_visible
            .iter()
            .filter(|(_, a)| *a == id)
            .map(|(p, _)| *p)
            .collect();
        for player in observers {
            if player == except {
                continue;
            }
            self.send_msg(player, SessionMsg::Deselect { id });
            if let Some(ship) = self.ships.values().find(|s| s.player == player) {
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "ShipRemoveCommand",
                    data: json!({"userId": id.0}),
                }]));
            }
        }
        self.alien_visible.retain(|(_, a)| *a != id);
        // `alien.on_kill`: the dead Emperor's damage capsule no longer weakens the player.
        let source = format!("kapsul_{}", id.0);
        for s in self.ships.values_mut() {
            s.effects.remove(Some("weakness"), Some(&source));
        }
    }

    /// Sends a session message outside the packet flow (the kill notice).
    pub(crate) fn send_msg(&self, player: PlayerId, msg: SessionMsg) {
        if let Some(ship) = self
            .by_player
            .get(&player)
            .and_then(|id| self.ships.get(id))
        {
            let _ = ship.out.send(msg);
        }
    }

    /// Reveals a hidden alien to every client that sees it (`0|n|INV|<id>|0`).
    pub(crate) fn reveal_alien(&mut self, id: EntityId) {
        let observers: Vec<PlayerId> = self
            .alien_visible
            .iter()
            .filter(|(_, a)| *a == id)
            .map(|(p, _)| *p)
            .collect();
        for player in observers {
            if let Some(ship) = self.ships.values().find(|s| s.player == player) {
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "LegacyModule",
                    data: json!({"message": format!("0|n|INV|{}|0", id.0)}),
                }]));
            }
        }
    }

    /// The next look around tells who saw them.
    pub(crate) fn drop_boxes(&mut self, hashes: &[String]) {
        self.boxes.retain(|_, b| !hashes.contains(&b.hash));
    }

    pub(crate) fn set_images(&mut self, id: EntityId, images: Vec<OutPacket>) {
        if let Some(a) = self.aliens.get_mut(&id) {
            a.images = images;
        }
    }

    /// Removes an alien (the Infiltration team escaped) and tells every client that saw it.
    /// An alien explodes: nobody destroyed it.
    pub(crate) fn blow_up(&mut self, id: EntityId) {
        let seen = self.alien_visible.iter().filter(|(_, a)| *a == id);
        let observers: Vec<PlayerId> = seen.map(|(p, _)| *p).collect();
        for player in observers {
            let gone = OutPacket {
                class: "ShipDestroyedCommand",
                data: json!({"destroyedUserId": id.0, "explosionTypeId": 0}),
            };
            self.send_only(player, vec![gone]);
        }
        self.remove_alien(id);
    }

    pub(crate) fn remove_alien(&mut self, id: EntityId) {
        self.aliens.remove(&id);
        let observers: Vec<PlayerId> = self
            .alien_visible
            .iter()
            .filter(|(_, a)| *a == id)
            .map(|(p, _)| *p)
            .collect();
        for player in observers {
            if let Some(ship) = self.ships.values().find(|s| s.player == player) {
                let _ = ship.out.send(SessionMsg::Deselect { id });
                let _ = ship.out.send(SessionMsg::Packets(vec![OutPacket {
                    class: "ShipRemoveCommand",
                    data: json!({"userId": id.0}),
                }]));
            }
        }
        self.alien_visible.retain(|(_, a)| *a != id);
    }

    /// Queues an alien's return after its death (`respawn_sec`; 0: it does not come back), with the same id.
    pub(crate) fn schedule_respawn(&mut self, id: EntityId, kind: &AlienKind, pos: Pos, now: f64) {
        if kind.respawn > 0.0 {
            self.respawns
                .push((now + kind.respawn, id, kind.clone(), pos));
        }
    }

    /// Puts a dead alien back on the map with its own id.
    fn respawn_alien(&mut self, id: EntityId, kind: AlienKind, pos: Pos) {
        self.next_entity = self.next_entity.max(id.0 + 1);
        self.aliens.insert(id, AlienEntity::new(id, kind, pos));
    }

    /// The client loaded the map (`world.resend`): forget what this player was already shown, so the next refresh
    /// announces the aliens, boxes, ores, mines and other ships again.
    pub fn resync(&mut self, player: PlayerId, now: f64) {
        let Some(id) = self.by_player.get(&player).copied() else {
            return;
        };
        self.visible.retain(|(a, _)| *a != id);
        self.alien_visible.retain(|(p, _)| *p != player);
        self.box_visible.retain(|(p, _)| *p != player);
        self.ore_visible.retain(|(p, _)| *p != player);
        if !self.mines.is_empty()
            && let Some(s) = self.ships.get(&id)
        {
            let packets = self
                .mines
                .iter()
                .map(|m| OutPacket {
                    class: "AddMineCommand",
                    data: json!({"hash": m.hash, "x": m.pos.x as i64, "y": m.pos.y as i64,
                                 "typeId": m.type_id, "maxSkill1": false, "maxSkill5b": false}),
                })
                .collect();
            let _ = s.out.send(SessionMsg::Packets(packets));
        }
        // `alien.capsule_msgs`: the capsules are announced again when the map reloads.
        if !self.capsules.is_empty()
            && let Some(s) = self.ships.get(&id)
        {
            let packets = self.capsules.values().map(Capsule::create_packet).collect();
            let _ = s.out.send(SessionMsg::Packets(packets));
        }
        self.refresh_visibility(now);
        self.refresh_aliens(now, &HashSet::new());
        self.refresh_items(now);
    }

    /// Sends only the visibility changes since the last call.
    pub fn refresh_visibility(&mut self, now: f64) {
        // the clans' diplomacy changed: the ship is built again for those who see it otherwise
        if !(self.ties.is_empty() && self.shown_ties.is_empty()) {
            let tie = |pair: &(EntityId, EntityId)| {
                let ships = self.ships.get(&pair.0).zip(self.ships.get(&pair.1));
                ships.map_or(0, |(a, b)| self.tie(a, b))
            };
            let shown = |pair| self.shown_ties.get(pair).copied().unwrap_or(0);
            let old: Vec<_> = self
                .visible
                .iter()
                .filter(|p| tie(p) != shown(p))
                .copied()
                .collect();
            for pair in old {
                self.visible.remove(&pair);
                self.shown_ties.remove(&pair);
                if let Some(a) = self.ships.get(&pair.0) {
                    let gone = json!({"userId": pair.1.0});
                    self.send_only(
                        a.player,
                        vec![OutPacket {
                            class: "ShipRemoveCommand",
                            data: gone,
                        }],
                    );
                }
            }
        }
        // a dead or cloaked ship is not shown to the others
        let hidden = |s: &ShipEntity| !s.alive || self.looks.get(&s.player).is_some_and(|l| l.1);
        let ships: Vec<(EntityId, Pos, bool, f64, PlayerId)> = self
            .ships
            .values()
            .map(|s| (s.id, s.pos(now), hidden(s), s.vision, s.player))
            .collect();
        let mut current = HashSet::new();
        for (a, pa, _, far, player) in &ships {
            for (b, pb, hidden, _, other) in &ships {
                if a == b || *hidden {
                    continue;
                }
                // a group member is visible wherever they are
                if pa.distance(*pb) <= self.sight * far || self.same_group(*player, *other) {
                    current.insert((*a, *b));
                }
            }
        }
        for pair in current.difference(&self.visible) {
            let (a, b) = *pair;
            if let (Some(observer), Some(seen)) = (self.ships.get(&a), self.ships.get(&b)) {
                let mut msgs = seen.appear(self.looks.get(&seen.player), now);
                let tie = self.tie(observer, seen);
                if tie != 0 {
                    msgs[0].data["clanDiplomacy"] = json!({"_": "ClanRelationModule", "type": tie});
                    self.shown_ties.insert(*pair, tie);
                }
                let _ = observer.out.send(SessionMsg::Packets(msgs));
            }
        }
        for pair in self.visible.difference(&current) {
            let (a, b) = *pair;
            if let Some(observer) = self.ships.get(&a) {
                let packet = OutPacket {
                    class: "ShipRemoveCommand",
                    data: json!({"userId": b.0}),
                };
                let _ = observer.out.send(SessionMsg::Packets(vec![packet]));
            }
        }
        self.shown_ties.retain(|pair, _| current.contains(pair));
        self.visible = current;
    }

    /// The clan relation shown on `b`'s ship in `a`'s client.
    fn tie(&self, a: &ShipEntity, b: &ShipEntity) -> i64 {
        let ties = self.ties.get(&a.player).zip(self.ties.get(&b.player));
        ties.map_or(0, |(a, b)| a.shown(b))
    }
}

/// `combat_items.salvo_time`: the last rocket of a salvo arrives after `max(1, distance/500)` seconds, plus the
/// client's curved-trajectory delay when the salvo has more than one rocket.
fn salvo_time(dist: f64, count: i64) -> f64 {
    let count = count.max(1) as f64;
    let flight = (dist.max(0.0) / 500.0).max(1.0);
    flight
        + if count > 1.0 {
            0.3 + (count - 1.0) * 0.5 / count
        } else {
            0.0
        }
}

/// The P.E.T.'s Mega Mine (`pet.drop_mine`): a mine on the map hitting enemy players in pulses.
#[derive(Debug, Clone)]
struct PetMine {
    uid: u64,
    owner: EntityId,
    player: PlayerId,
    x: f64,
    y: f64,
    next: f64,
    left: i64,
    gap: f64,
    range: f64,
    damage: i64,
}

/// A P.E.T. in space (`pet.py`): its own entity, following its owner's ship.
#[derive(Debug, Clone)]
pub struct PetEntity {
    pub id: i64,
    pub owner: EntityId,
    pub mover: Mover,
    pub speed: f64,
    /// `PET['follow_distance']`.
    pub follow: f64,
    pub next_follow: f64,
    /// The selected gear (`pet.gear`): `GUARD`/`COMBO_GUARD` fire, `AUTO_LOOT` (4) collects.
    pub gear: i64,
    /// The collector gear's range (`gear_range`).
    pub range: f64,
    /// The box being collected (`pet.task`).
    pub task: Option<EntityId>,
    /// The ore being flown to, the one being harvested and the end of its beam (`pet.task` for `AUTO_RESOURCE`).
    pub ore_move: Option<EntityId>,
    pub ore_task: Option<EntityId>,
    pub ore_until: f64,
    /// The ore collector's beam time.
    pub ore_delay: f64,
    /// The P.E.T.'s laser range.
    pub laser_range: f64,
    /// The P.E.T.'s hull and shield (HP Link takes damage from them).
    pub hp: i64,
    pub max_hp: i64,
    pub shield: i64,
    pub max_shield: i64,
    /// HP Link on: hull damage to the ship goes to the P.E.T. (`pet.link_take`).
    pub linked: bool,
    /// Kamikaze's charge: the target and the blast's range/damage (`pet.charge_at`).
    pub charge: Option<(EntityId, f64, i64)>,
    pub charge_end: f64,
    pub charge_hops: u32,
}

/// A portal from this map to another one.
#[derive(Clone, Debug)]
pub struct Portal {
    pub id: EntityId,
    pub from: MapId,
    pub to: MapId,
    pub at: Pos,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The values `Configure` sends in the tests (sight and harvest distances of `npc.json`).
    const TEST_SIGHT: f64 = 1800.0;
    const TEST_HARVEST: f64 = 250.0;

    #[test]
    fn view_pairs_are_symmetric() {
        let mut m = MapState::new(1);
        m.configure(TEST_SIGHT, TEST_HARVEST, TEST_SIGHT, TEST_SIGHT);
        let (a_tx, _a_rx) = tokio::sync::mpsc::unbounded_channel();
        let (b_tx, _b_rx) = tokio::sync::mpsc::unbounded_channel();
        let mk = |p: PlayerId, x: f64| ShipSnapshot {
            player: p,
            name: format!("p{}", p.0),
            map: 1,
            pos: Pos::new(x, 0.0),
            speed: 300.0,
            hp: 1000,
            shield: 1000,
            faction: 0,
        };
        m.join(mk(PlayerId(1), 0.0), a_tx);
        m.join(mk(PlayerId(2), 100.0), b_tx);
        assert!(m.visible.contains(&(EntityId(1), EntityId(2))));
        assert!(m.visible.contains(&(EntityId(2), EntityId(1))));
    }

    #[test]
    fn an_arrival_keeps_the_ships_in_flight_in_view() {
        let mut m = MapState::new(1);
        m.configure(TEST_SIGHT, TEST_HARVEST, TEST_SIGHT, TEST_SIGHT);
        let mk = |p: u64, x: f64| ShipSnapshot {
            player: PlayerId(p),
            name: format!("p{p}"),
            map: 1,
            pos: Pos::new(x, 0.0),
            speed: 300.0,
            hp: 1000,
            shield: 1000,
            faction: 0,
        };
        let (a_tx, mut a_rx) = tokio::sync::mpsc::unbounded_channel();
        let (b_tx, _b_rx) = tokio::sync::mpsc::unbounded_channel();
        let (c_tx, _c_rx) = tokio::sync::mpsc::unbounded_channel();
        let now = 1_700_000_000.0;
        m.join_at(mk(1, 0.0), a_tx, now);
        m.join_at(mk(2, 100.0), b_tx, now);
        let _ = m.move_ship(PlayerId(2), Pos::new(900.0, 0.0), None, now);
        m.join_at(mk(3, 200.0), c_tx, now + 1.0);
        assert!(m.visible.contains(&(EntityId(1), EntityId(2))));
        while let Ok(msg) = a_rx.try_recv() {
            if let SessionMsg::Packets(packets) = msg {
                assert!(
                    packets
                        .iter()
                        .all(|p| p.class != "ShipRemoveCommand" || p.data["userId"] != 2)
                );
            }
        }
    }

    #[test]
    fn a_command_applies_a_move() {
        let mut m = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        m.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 1,
                shield: 1,
                faction: 0,
            },
            tx,
        );
        let ms = m
            .move_ship(PlayerId(7), Pos::new(100.0, 0.0), None, 0.0)
            .unwrap();
        assert_eq!(ms, 1000);
    }

    #[test]
    fn the_pet_mega_mine_hits_enemy_players() {
        let mut s = MapState::new(1);
        for (player, faction, x) in [(7u64, 1i32, 1000.0), (8, 2, 1100.0)] {
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            s.join(
                ShipSnapshot {
                    player: PlayerId(player),
                    name: format!("p{player}"),
                    map: 1,
                    pos: Pos::new(x, 1000.0),
                    speed: 300.0,
                    hp: 100,
                    shield: 0,
                    faction,
                },
                tx,
            );
        }
        let _ = s.pet_activate(PlayerId(7), 7001, 300.0, 150.0, 600.0, 50, 100, 0, 0, 1.0);
        s.pet_mine(PlayerId(7), 0.0, 1, 0.0, 300.0, 40, 1.0);
        s.step(1.1);
        assert_eq!(s.ship(PlayerId(8)).map(|s| s.hp), Some(60));
    }

    #[test]
    fn the_kamikaze_flies_at_its_target() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(1000.0, 1000.0),
                speed: 300.0,
                hp: 100,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let alien = EntityId(2);
        s.add_alien(
            alien,
            AlienKind {
                name: "Streuner".into(),
                hp: 100,
                ..AlienKind::default()
            },
            Pos::new(1300.0, 1000.0),
        );
        let _ = s.pet_activate(PlayerId(7), 7001, 300.0, 150.0, 600.0, 50, 100, 0, 0, 1.0);
        s.pet_charge(PlayerId(7), alien, 300.0, 80);
        for t in 2..40 {
            s.step(t as f64);
            if s.pet_selection(PlayerId(7), 7001).is_none() {
                break;
            }
        }
        assert_eq!(s.alien_hp(alien), Some(20));
        assert_eq!(s.pet_selection(PlayerId(7), 7001), None);
    }

    #[test]
    fn the_kamikaze_explodes_and_dies() {
        let mut s = MapState::new(1);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(1000.0, 1000.0),
                speed: 300.0,
                hp: 100,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let alien = EntityId(2);
        s.add_alien(
            alien,
            AlienKind {
                name: "Streuner".into(),
                hp: 100,
                ..AlienKind::default()
            },
            Pos::new(1030.0, 1000.0),
        );
        let _ = s.pet_activate(PlayerId(7), 7001, 300.0, 150.0, 600.0, 50, 100, 0, 0, 1.0);
        s.pet_kamikaze(PlayerId(7), 300.0, 80, 2.0);
        assert_eq!(s.alien_hp(alien), Some(20));
        assert_eq!(s.pet_selection(PlayerId(7), 7001), None);
        let mut destroyed = false;
        while let Ok(msg) = rx.try_recv() {
            if let SessionMsg::PetDestroyed { id } = msg {
                assert_eq!(id, 7001);
                destroyed = true;
            }
        }
        assert!(destroyed);
    }

    #[test]
    fn heat_release_hits_the_aliens_around_the_pet() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(1000.0, 1000.0),
                speed: 300.0,
                hp: 100,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let near = EntityId(2);
        let far = EntityId(3);
        for (id, x) in [(near, 1020.0), (far, 1600.0)] {
            s.add_alien(
                id,
                AlienKind {
                    name: "Streuner".into(),
                    hp: 100,
                    ..AlienKind::default()
                },
                Pos::new(x, 1000.0),
            );
        }
        let _ = s.pet_activate(PlayerId(7), 7001, 300.0, 150.0, 600.0, 100, 100, 0, 0, 1.0);
        s.pet_blast(PlayerId(7), 200.0, 40, 2.0);
        assert_eq!(s.alien_hp(near), Some(60));
        assert_eq!(s.alien_hp(far), Some(100));
    }

    #[test]
    fn the_owner_selects_its_pet() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 300.0,
                hp: 100,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let _ = s.pet_activate(PlayerId(7), 7001, 300.0, 150.0, 600.0, 80, 100, 20, 50, 1.0);
        assert_eq!(s.pet_selection(PlayerId(7), 7001), Some((80, 100, 20, 50)));
        assert_eq!(s.pet_selection(PlayerId(7), 7002), None);
        assert_eq!(s.pet_selection(PlayerId(8), 7001), None);
    }

    #[test]
    fn hp_link_takes_the_ships_damage() {
        let mut s = MapState::new(1);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 300.0,
                hp: 100,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let _ = s.pet_activate(PlayerId(7), 7001, 300.0, 150.0, 600.0, 10, 10, 0, 0, 1.0);
        s.pet_link(PlayerId(7), true);
        let (died, _, _) = s.hit(PlayerId(7), 6, 1.0, None, 4);
        assert!(!died);
        assert_eq!(s.ship(PlayerId(7)).map(|s| s.hp), Some(100));
        let (died, _, _) = s.hit(PlayerId(7), 6, 2.0, None, 4);
        assert!(!died);
        // 4 of the 6 went to the P.E.T. before it was destroyed; the ship takes the other 2.
        assert_eq!(s.ship(PlayerId(7)).map(|s| s.hp), Some(98));
        let mut damaged = false;
        let mut destroyed = false;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                SessionMsg::PetDamaged { hp, .. } => {
                    assert!(hp >= 0);
                    damaged = true;
                }
                SessionMsg::PetDestroyed { id } => {
                    assert_eq!(id, 7001);
                    destroyed = true;
                }
                _ => {}
            }
        }
        assert!(damaged && destroyed);
    }

    #[test]
    fn the_pet_repair_beam_heals_the_ship() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 300.0,
                hp: 50,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let (died, hp, _) = s.hit(PlayerId(7), 20, 1.0, None, 4);
        assert!(!died);
        assert_eq!(hp, 30);
        s.heal_ship(PlayerId(7), 5);
        assert_eq!(s.ship(PlayerId(7)).map(|s| s.hp), Some(35));
        s.heal_ship(PlayerId(7), 100);
        assert_eq!(s.ship(PlayerId(7)).map(|s| s.hp), Some(50));
    }

    #[test]
    fn the_locator_lists_and_spots() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(1000.0, 1000.0),
                speed: 300.0,
                hp: 100,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let alien = EntityId(2);
        s.add_alien(
            alien,
            AlienKind {
                name: "Streuner".into(),
                hp: 100,
                data: json!({"npc_id": 71}),
                ..AlienKind::default()
            },
            Pos::new(1300.0, 1000.0),
        );
        let _o = s.spawn_ore(Pos::new(1200.0, 1000.0), lo_core::OreKind::Palladium, 50);
        let (enemies, ores) = s.locator_targets();
        assert!(enemies.contains(&71), "{enemies:?}");
        assert_eq!(ores.len(), 1);
        let spot = s.locator_spot(PlayerId(7), Some(71), None, 600.0, 1.0);
        assert_eq!(spot, Some(Pos::new(1300.0, 1000.0)));
        let ore_spot = s.locator_spot(PlayerId(7), None, Some(ores[0]), 600.0, 1.0);
        assert_eq!(ore_spot, Some(Pos::new(1200.0, 1000.0)));
    }

    #[test]
    fn a_pet_collector_takes_a_box() {
        let mut s = MapState::new(1);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(1000.0, 1000.0),
                speed: 300.0,
                hp: 100,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let _b = s.spawn_box(Pos::new(1400.0, 1000.0), crate::msg::RewardDelta::default());
        let _ = s.pet_activate(PlayerId(7), 7001, 300.0, 150.0, 600.0, 100, 100, 0, 0, 1.0);
        s.pet_gear(PlayerId(7), 4, 700.0, 0.5);
        s.step(2.0);
        for t in 3..40 {
            s.step(t as f64);
        }
        assert!(
            std::iter::from_fn(|| rx.try_recv().ok()).any(|m| matches!(m, SessionMsg::PetItem(_)))
        );
    }

    #[test]
    fn a_pet_resource_collector_mines_an_ore() {
        let mut s = MapState::new(1);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(1000.0, 1000.0),
                speed: 300.0,
                hp: 100,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let _o = s.spawn_ore(Pos::new(1400.0, 1000.0), lo_core::OreKind::Palladium, 50);
        let _ = s.pet_activate(PlayerId(7), 7001, 300.0, 150.0, 600.0, 100, 100, 0, 0, 1.0);
        s.pet_gear(PlayerId(7), 5, 700.0, 0.5);
        s.step(2.0);
        for t in 3..40 {
            s.step(t as f64);
        }
        assert!(
            std::iter::from_fn(|| rx.try_recv().ok()).any(|m| matches!(m, SessionMsg::PetItem(_)))
        );
    }

    #[test]
    fn a_pet_in_guard_mode_hits_an_alien() {
        let mut s = MapState::new(1);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(1000.0, 1000.0),
                speed: 300.0,
                hp: 100,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let alien = EntityId(2);
        s.add_alien(
            alien,
            AlienKind {
                name: "Streuner".into(),
                hp: 100,
                ..AlienKind::default()
            },
            Pos::new(1100.0, 1000.0),
        );
        let _ = s.pet_activate(PlayerId(7), 7001, 300.0, 150.0, 600.0, 100, 100, 0, 0, 1.0);
        s.pet_gear(PlayerId(7), 2, 0.0, 0.5);
        s.pet_attack(PlayerId(7), alien, 50, 2.0);
        assert_eq!(s.alien_hp(alien), Some(50));
        s.pet_attack(PlayerId(7), alien, 50, 2.1);
        assert_eq!(s.alien_count(), 0);
        let mut classes = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            if let SessionMsg::Packets(ps) = msg {
                classes.extend(ps.into_iter().map(|p| p.class.to_string()));
            }
        }
        assert!(
            classes.contains(&"AttackLaserRunCommand".to_string()),
            "{classes:?}"
        );
        assert!(
            classes.contains(&"AttackHitCommand".to_string()),
            "{classes:?}"
        );
        assert!(
            classes.contains(&"ShipDestroyedCommand".to_string()),
            "{classes:?}"
        );
        assert!(s.events.iter().any(|e| matches!(
            e,
            GameEvent::Kill { victim: lo_core::VictimKind::Alien { name, .. }, .. } if name == "Streuner"
        )));
    }

    #[test]
    fn another_players_selection_reads_its_live_values() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 300.0,
                hp: 100,
                shield: 50,
                faction: 0,
            },
            tx,
        );
        assert_eq!(s.ship_selection(EntityId(7), 0.0), Some((100, 100, 50, 50)));
        let (died, hp, shield) = s.hit(PlayerId(7), 30, 1.0, None, 4);
        assert!(!died);
        assert_eq!(
            s.ship_selection(EntityId(7), 0.0),
            Some((hp, 100, shield, 50))
        );
    }

    #[test]
    fn an_emp_makes_those_who_aim_lose_the_ship_for_a_moment() {
        let mut s = MapState::new(1);
        let mut outs = Vec::new();
        for (id, faction) in [(7, 1), (8, 2)] {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            outs.push(rx);
            s.join(
                ShipSnapshot {
                    player: PlayerId(id),
                    name: "p".into(),
                    map: 1,
                    pos: Pos::new(0.0, 0.0),
                    speed: 300.0,
                    hp: 100,
                    shield: 50,
                    faction,
                },
                tx,
            );
        }
        assert!(s.aim(PlayerId(8), EntityId(7), 1.0).is_some());
        s.jam(PlayerId(7), 3.0, 1.0);
        let mut lost = |n: usize| {
            let all = std::iter::from_fn(|| outs[n].try_recv().ok());
            let of = |m: &SessionMsg| matches!(m, SessionMsg::Deselect { id } if id.0 == 7);
            all.filter(of).count()
        };
        assert_eq!((lost(0), lost(1)), (0, 1));
        assert!(s.aim(PlayerId(8), EntityId(7), 2.0).is_none());
        assert_eq!(s.ship_selection(EntityId(7), 2.0), None);
        assert!(s.jammed(EntityId(7), 2.0) && !s.jammed(EntityId(8), 2.0));
        assert!(s.aim(PlayerId(8), EntityId(7), 4.0).is_some());
        assert!(s.ship_selection(EntityId(7), 4.0).is_some());
    }

    #[test]
    fn a_pet_follows_its_ship() {
        let mut s = MapState::new(1);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(1000.0, 1000.0),
                speed: 300.0,
                hp: 100,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let pos = s
            .pet_activate(PlayerId(7), 7001, 300.0, 150.0, 600.0, 100, 100, 0, 0, 1.0)
            .expect("the pet's spot");
        assert!((pos.0 - 1000.0).hypot(pos.1 - 1000.0) - 150.0 < 1.0);
        // The ship moves; the P.E.T. follows behind it.
        s.move_ship(PlayerId(7), Pos::new(2000.0, 1000.0), None, 1.0);
        s.step(1.2);
        let mut move_msgs = Vec::new();
        while let Ok(msg) = rx.try_recv() {
            if let SessionMsg::Packets(ps) = msg {
                for p in ps {
                    if p.class == "MoveCommand" && p.data["userId"] == json!(7001) {
                        move_msgs.push(p.data.clone());
                    }
                }
            }
        }
        assert!(!move_msgs.is_empty(), "the P.E.T. did not move");
        let x = move_msgs[0]["x"].as_i64().unwrap_or(0);
        assert!(x < 2000, "it should stay behind the ship: {move_msgs:?}");
        // A second launch replaces it; a deactivation removes it.
        s.pet_deactivate(PlayerId(7));
        s.step(1.8);
        let mut still_moving = false;
        while let Ok(msg) = rx.try_recv() {
            if let SessionMsg::Packets(ps) = msg {
                still_moving |= ps.iter().any(|p| p.class == "MoveCommand");
            }
        }
        assert!(!still_moving);
    }

    #[test]
    fn the_death_screens_repair_puts_the_ship_back() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(100.0, 100.0),
                speed: 300.0,
                hp: 100,
                shield: 50,
                faction: 0,
            },
            tx,
        );
        let (died, _, _) = s.hit(PlayerId(7), 1000, 1.0, None, 4);
        assert!(died);
        s.respawn_player(PlayerId(7), Pos::new(300.0, 200.0), 10, 0, 10.0, 2.0);
        let ship = s.ship(PlayerId(7)).expect("the ship");
        assert!(ship.alive);
        assert_eq!((ship.hp, ship.shield), (10, 0));
        assert_eq!(ship.pos(2.0), Pos::new(300.0, 200.0));
        // The in-place repair's protection: no damage for 10 s.
        let (died, _, _) = s.hit(PlayerId(7), 50, 3.0, None, 4);
        assert!(!died);
        assert_eq!(s.ship(PlayerId(7)).map(|s| s.hp), Some(10));
        // Attacking lifts it (`world.end_invuln(force=True)`), then the hits land.
        let alien = s.spawn_alien(
            AlienKind {
                name: "Streuner".into(),
                hp: 100,
                ..AlienKind::default()
            },
            Pos::new(350.0, 200.0),
        );
        let _ = s.attack(
            PlayerId(7),
            alien,
            &crate::combat::Weapon {
                damage: 1,
                range: 1000.0,
                cooldown: 0.0,
                attack_type: 1,
            },
            3.5,
        );
        assert!(!s.ship(PlayerId(7)).expect("the ship").protection_on);
        let (died, _, _) = s.hit(PlayerId(7), 50, 3.6, None, 4);
        assert!(died);
    }

    #[test]
    fn a_player_death_carries_its_killer_and_cause() {
        let mut s = MapState::new(1);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 300.0,
                hp: 10,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        s.add_alien(
            EntityId(9),
            AlienKind {
                name: "Streuner".into(),
                ..AlienKind::default()
            },
            Pos::new(500.0, 0.0),
        );
        let (died, _, _) = s.hit(
            PlayerId(7),
            50,
            1.0,
            Some((EntityId(9), "Streuner".into())),
            1,
        );
        assert!(died);
        let mut seen = None;
        while let Ok(msg) = rx.try_recv() {
            if let SessionMsg::Died {
                killer,
                killer_name,
                cause,
                ..
            } = msg
            {
                seen = Some((killer, killer_name, cause));
            }
        }
        assert_eq!(seen, Some((Some(EntityId(9)), "Streuner".to_string(), 1)));
        assert!(s.events.iter().any(|e| matches!(
            e,
            GameEvent::Died { by: Some(lo_core::KillerKind::Alien(n)), .. } if n == "Streuner"
        )));
    }

    #[test]
    fn a_dropped_mine_explodes_once_armed() {
        let mut s = MapState::new(1);
        s.set_kinds(
            std::collections::HashMap::new(),
            json!({"ratio": 0.2, "return_ratio": 0.8,
                   "regeneration": {"hp_ratio_per_sec": 0.01, "cooldown_sec": 5}}),
            (20000.0, 20000.0),
            vec!["hp".to_string(), "shield".to_string(), "damage".to_string()],
        );
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 100,
            range: 10.0,
            abilities: json!({"drop_mine": {"mine": "ammunition_mine_acm-01", "hp_ratio": 0.5,
                "cooldown_sec": 15, "max_count": 4}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(100.0, 0.0));
        s.aliens.get_mut(&id).unwrap().hp = 40;
        s.aliens.get_mut(&id).unwrap().engaged = Some(PlayerId(7));
        s.step(0.0);
        assert_eq!(s.dropped_mines.len(), 1, "dropped");
        assert_eq!(s.ships.values().next().unwrap().hp, 10_000, "not armed yet");
        s.step(4.9);
        assert_eq!(s.ships.values().next().unwrap().hp, 10_000);
        s.step(5.0);
        assert!(s.dropped_mines.is_empty(), "exploded");
        assert_eq!(s.ships.values().next().unwrap().hp, 8_000);
    }

    #[test]
    fn explode_on_contact_hurts_the_player_and_leaves_no_reward() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 100,
            abilities: json!({"explode_on_contact": {"damage": 1000, "radius": 500, "at_edge": 0.5}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(250.0, 0.0));
        s.aliens.get_mut(&id).unwrap().engaged = Some(PlayerId(7));
        s.step(0.0);
        assert_eq!(s.ships.values().next().unwrap().hp, 9_250);
        assert!(!s.aliens.contains_key(&id), "it leaves");
        assert!(
            !s.events.iter().any(|e| matches!(e, GameEvent::Kill { .. })),
            "no reward"
        );
    }

    #[test]
    fn a_follower_guards_the_nearest_matching_alien() {
        let mut s = MapState::new(1);
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 100,
            speed: 100.0,
            abilities: json!({"follow": {"target": "recruit streuner", "radius": [100, 200]}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(0.0, 0.0));
        s.add_alien(
            EntityId(2),
            AlienKind {
                hp: 100,
                name: "Recruit Streuner".into(),
                ..AlienKind::default()
            },
            Pos::new(1000.0, 1000.0),
        );
        s.step(0.0);
        let a = &s.aliens[&id];
        assert_eq!(a.ab.get("guard_x"), Some(&1000.0));
        assert_eq!(a.ab.get("guard_y"), Some(&1000.0));
        assert_eq!(a.ab.get("guard_lo"), Some(&100.0));
        assert_eq!(a.ab.get("guard_hi"), Some(&200.0));
    }

    #[test]
    fn a_rocket_lands_after_its_flight_and_hits() {
        let mut s = MapState::new(1);
        s.rng = lo_core::Rng::seeded(1); // the first draw is a hit (< 0.8)
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 100,
            range: 500.0,
            period: 999.0,
            abilities: json!({"rocket": {"damage": 1000, "cooldown_sec": 6}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(400.0, 0.0));
        s.aliens.get_mut(&id).unwrap().engaged = Some(PlayerId(7));
        s.step(0.0);
        assert_eq!(s.ships.values().next().unwrap().hp, 10_000, "in flight");
        s.step(0.8);
        let hp = s.ships.values().next().unwrap().hp;
        assert!((8_500..=9_150).contains(&hp), "hp {hp}");
        let mut hit = false;
        while let Ok(m) = rx.try_recv() {
            if matches!(m, SessionMsg::Packets(p) if p.iter().any(|x| x.class == "AttackHitCommand"))
            {
                hit = true;
            }
        }
        assert!(hit);
    }

    #[test]
    fn flee_repair_flees_at_each_hp_ratio() {
        let mut s = MapState::new(1);
        s.set_kinds(
            std::collections::HashMap::new(),
            json!({"ratio": 0.2, "return_ratio": 0.8,
                   "regeneration": {"hp_ratio_per_sec": 0.01, "cooldown_sec": 5}}),
            (20000.0, 20000.0),
            vec!["hp".to_string(), "shield".to_string(), "damage".to_string()],
        );
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 1000,
            speed: 100.0,
            abilities: json!({"flee_repair": {"ratios": [0.5, 0.25]}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(500.0, 0.0));
        s.aliens.get_mut(&id).unwrap().hp = 400;
        s.aliens.get_mut(&id).unwrap().engaged = Some(PlayerId(7));
        s.step(0.0);
        assert!(s.aliens[&id].flee.is_some(), "flees at 50 %");
        assert!(s.aliens[&id].ab.contains_key("flee_0.5"));
    }

    #[test]
    fn only_the_maps_own_aliens_flee_when_their_hull_is_low() {
        let mut s = MapState::new(1);
        s.set_kinds(
            std::collections::HashMap::new(),
            json!({"ratio": 0.2, "return_ratio": 0.8, "regeneration": {"hp_ratio_per_sec": 0.01, "cooldown_sec": 5}}),
            (20000.0, 20000.0),
            Vec::new(),
        );
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let kind = AlienKind {
            hp: 1000,
            speed: 100.0,
            ..AlienKind::default()
        };
        let stray = EntityId(1);
        s.add_alien(stray, kind.clone(), Pos::new(500.0, 0.0));
        let boss = s.wave_alien(kind, Pos::new(500.0, 500.0), 0.0, None);
        for id in [stray, boss] {
            s.aliens.get_mut(&id).unwrap().hp = 100;
        }
        s.step(0.0);
        assert!(s.aliens[&stray].flee.is_some());
        assert!(s.aliens[&boss].flee.is_none());
    }

    #[test]
    fn emp_on_shield_down_fires_once_per_shield_loss() {
        let mut s = MapState::new(1);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            name: "Obscured Mimesis".into(),
            hp: 1000,
            shield: 50,
            shield_absorb: 0.5,
            abilities: json!({"emp_on_shield_down": true}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(100.0, 0.0));
        let weapon = crate::combat::Weapon {
            damage: 100,
            range: 600.0,
            cooldown: 0.0,
            attack_type: 1,
        };
        let emp = |rx: &mut tokio::sync::mpsc::UnboundedReceiver<SessionMsg>| {
            let mut found = false;
            while let Ok(m) = rx.try_recv() {
                if matches!(m, SessionMsg::Emp { .. }) {
                    found = true;
                }
            }
            found
        };
        s.attack(PlayerId(7), id, &weapon, 0.0);
        assert!(emp(&mut rx));
        s.attack(PlayerId(7), id, &weapon, 10.0);
        assert!(!emp(&mut rx), "no second pulse while the shield is down");
    }

    #[test]
    fn critical_emp_fires_once_at_the_ratio() {
        let mut s = MapState::new(1);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            name: "Spookfish".into(),
            hp: 100,
            abilities: json!({"critical_emp": {"hp_ratio": 0.5}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(100.0, 0.0));
        let weapon = crate::combat::Weapon {
            damage: 60,
            range: 600.0,
            cooldown: 0.0,
            attack_type: 1,
        };
        let emp = |rx: &mut tokio::sync::mpsc::UnboundedReceiver<SessionMsg>| {
            let mut found = false;
            while let Ok(m) = rx.try_recv() {
                if matches!(m, SessionMsg::Emp { .. }) {
                    found = true;
                }
            }
            found
        };
        s.attack(PlayerId(7), id, &weapon, 0.0);
        assert!(emp(&mut rx));
        s.attack(PlayerId(7), id, &weapon, 10.0);
        assert!(!emp(&mut rx), "once");
    }

    #[test]
    fn speed_skill_kicks_in_when_the_shield_is_low() {
        let mut s = MapState::new(1);
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 100,
            shield: 100,
            shield_absorb: 0.5,
            abilities: json!({"speed_skill": {"speed": 380, "shield_ratio": 0.1}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(0.0, 0.0));
        s.step(0.0);
        assert_eq!(s.aliens[&id].ab.get("speed"), None, "full shield");
        s.aliens.get_mut(&id).unwrap().shield = 10;
        s.step(1.0);
        assert_eq!(s.aliens[&id].ab.get("speed"), Some(&380.0));
    }

    #[test]
    fn an_alien_refills_its_shield_out_of_combat() {
        let mut s = MapState::new(1);
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 100,
            shield: 1000,
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(0.0, 0.0));
        s.aliens.get_mut(&id).unwrap().shield = 50;
        s.step(10.0);
        assert_eq!(s.aliens[&id].shield, 50, "regen_cooldown_sec not passed");
        s.step(20.0);
        assert_eq!(
            s.aliens[&id].shield, 52,
            "0.25 % of the maximum, at least 1"
        );
    }

    #[test]
    fn an_alien_shield_absorbs_its_share_of_the_hit() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 1000,
            shield: 500,
            shield_absorb: 0.8,
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(100.0, 0.0));
        let weapon = crate::combat::Weapon {
            damage: 1000,
            range: 600.0,
            cooldown: 0.0,
            attack_type: 1,
        };
        let r = s.attack(PlayerId(7), id, &weapon, 0.0);
        assert_eq!(
            r,
            crate::combat::AttackResult::Hit {
                damage: 1000,
                hp_left: 500
            }
        );
        assert_eq!(s.aliens[&id].shield, 0);
        assert_eq!(s.aliens[&id].hp, 500);
        let r = s.attack(PlayerId(7), id, &weapon, 10.0);
        assert_eq!(r, crate::combat::AttackResult::Killed { damage: 1000 });
    }

    #[test]
    fn a_sticky_bomb_lands_after_its_delay_every_interval() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 100,
            range: 500.0,
            abilities: json!({"sticky_bomb": {"interval_sec": 2, "delay_sec": 1, "damage": 200}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(500.0, 0.0));
        s.aliens.get_mut(&id).unwrap().engaged = Some(PlayerId(7));
        let hp = |s: &MapState| s.ships.values().next().unwrap().hp;
        s.step(0.0);
        s.step(1.0);
        assert_eq!(hp(&s), 10_000);
        s.step(2.0);
        assert_eq!(hp(&s), 10_000, "scheduled, not landed");
        s.step(3.0);
        assert_eq!(hp(&s), 9_800);
        s.step(4.0);
        assert_eq!(hp(&s), 9_800, "the next bomb is scheduled");
        s.step(5.0);
        assert_eq!(hp(&s), 9_600);
    }

    #[test]
    fn a_singularity_deals_its_damage_per_second_up_to_the_maximum() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 100,
            abilities: json!({"singularity": {"damage_per_sec": 100, "duration_sec": 5,
                "maximum": 250, "range": 800, "cooldown_sec": 30, "visual": false}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(500.0, 0.0));
        s.aliens.get_mut(&id).unwrap().engaged = Some(PlayerId(7));
        let hp = |s: &MapState| s.ships.values().next().unwrap().hp;
        s.step(0.0);
        assert_eq!(hp(&s), 10_000, "the first hit comes one second later");
        s.step(1.0);
        assert_eq!(hp(&s), 9_900);
        s.step(2.0);
        assert_eq!(hp(&s), 9_800);
        s.step(3.0);
        assert_eq!(hp(&s), 9_750, "the maximum caps the total");
        s.step(4.0);
        assert_eq!(hp(&s), 9_750, "nothing left");
        s.step(5.0);
        assert_eq!(hp(&s), 9_750, "the field expired");
    }

    #[test]
    fn player_speed_matches_the_target_and_drops_above_the_ratio() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 300.0,
                hp: 1_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 1000,
            abilities: json!({"player_speed": {"extra": 20, "hp_ratio": 0.5}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(500.0, 0.0));
        s.aliens.get_mut(&id).unwrap().engaged = Some(PlayerId(7));
        s.aliens.get_mut(&id).unwrap().hp = 400;
        s.step(0.0);
        assert_eq!(s.aliens[&id].ab.get("speed"), Some(&320.0));
        s.aliens.get_mut(&id).unwrap().hp = 800;
        s.step(1.0);
        assert_eq!(s.aliens[&id].ab.get("speed"), None);
    }

    #[test]
    fn an_improvement_heals_matching_aliens_in_range() {
        let mut s = MapState::new(1);
        let healer = EntityId(1);
        let wounded = EntityId(2);
        let other = EntityId(3);
        s.add_alien(
            healer,
            AlienKind {
                hp: 100,
                abilities: json!({"improvement": {"hp_sec": 100, "cooldown_sec": 3, "range": 1000, "target": ["streuner"]}}),
                ..AlienKind::default()
            },
            Pos::new(0.0, 0.0),
        );
        s.add_alien(
            wounded,
            AlienKind {
                hp: 100,
                name: "Streuner".into(),
                ..AlienKind::default()
            },
            Pos::new(500.0, 0.0),
        );
        s.add_alien(
            other,
            AlienKind {
                hp: 100,
                name: "Sibelon".into(),
                ..AlienKind::default()
            },
            Pos::new(500.0, 0.0),
        );
        s.aliens.get_mut(&wounded).unwrap().hp = 50;
        s.aliens.get_mut(&other).unwrap().hp = 50;
        s.step(0.0);
        assert_eq!(s.aliens[&wounded].hp, 100);
        assert_eq!(s.aliens[&other].hp, 50, "not a target");
        s.aliens.get_mut(&wounded).unwrap().hp = 60;
        s.step(1.0);
        assert_eq!(s.aliens[&wounded].hp, 60, "cooldown");
        s.step(3.0);
        assert_eq!(s.aliens[&wounded].hp, 100);
    }

    #[test]
    fn a_periodic_emp_fires_in_range_every_cooldown() {
        let mut s = MapState::new(1);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 100,
            abilities: json!({"periodic_emp": {"cooldown_sec": 30, "range": 800}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(500.0, 0.0));
        s.aliens.get_mut(&id).unwrap().engaged = Some(PlayerId(7));
        let emp = |rx: &mut tokio::sync::mpsc::UnboundedReceiver<SessionMsg>| {
            let mut found = false;
            while let Ok(m) = rx.try_recv() {
                if matches!(m, SessionMsg::Emp { .. }) {
                    found = true;
                }
            }
            found
        };
        s.step(0.0);
        assert!(emp(&mut rx), "no EMP at the first tick");
        s.step(1.0);
        assert!(!emp(&mut rx), "EMP before the cooldown");
        s.step(30.0);
        assert!(emp(&mut rx), "no EMP after the cooldown");
    }

    #[test]
    fn a_death_ray_hits_from_outside_its_distance_every_interval() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 10_000,
                shield: 0,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 100,
            abilities: json!({"death_beam": {"damage": 1000, "distance": 500, "interval_sec": 2}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(1000.0, 0.0));
        s.aliens.get_mut(&id).unwrap().engaged = Some(PlayerId(7));
        s.step(10.0);
        let after = s.ships.values().next().unwrap().hp;
        assert!((8_800..=9_200).contains(&after), "hp {after}");
        s.step(11.0);
        assert_eq!(s.ships.values().next().unwrap().hp, after, "cooldown");
        s.step(12.0);
        assert!(s.ships.values().next().unwrap().hp < after);
    }

    #[test]
    fn regeneration_heals_after_its_cooldown_once_a_second() {
        let mut s = MapState::new(1);
        let id = EntityId(1);
        let kind = AlienKind {
            hp: 100,
            abilities: json!({"regeneration": {"hp_sec": 10, "cooldown_sec": 5}}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(1000.0, 1000.0));
        s.aliens.get_mut(&id).unwrap().hp = 50;
        s.step(6.0);
        assert_eq!(s.aliens[&id].hp, 60);
        s.step(6.5);
        assert_eq!(s.aliens[&id].hp, 60, "at most once a second");
        s.step(7.0);
        assert_eq!(s.aliens[&id].hp, 70);
    }

    #[test]
    fn summons_repair_their_parent() {
        let mut s = MapState::new(1);
        let parent = EntityId(1);
        let child = EntityId(2);
        let kind = AlienKind {
            hp: 100,
            abilities: json!({"repair_while_summons_alive": {"hp_sec": 5}}),
            ..AlienKind::default()
        };
        s.add_alien(parent, kind, Pos::new(1000.0, 1000.0));
        s.add_alien(child, AlienKind::default(), Pos::new(1100.0, 1000.0));
        s.aliens.get_mut(&parent).unwrap().hp = 50;
        s.aliens.get_mut(&parent).unwrap().children.insert(child);
        s.step(1.0);
        assert_eq!(s.aliens[&parent].hp, 55);
    }

    #[test]
    fn radiation_damages_the_hull_and_kills_with_its_cause() {
        let mut s = MapState::new(1);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 100,
                shield: 50,
                faction: 0,
            },
            tx,
        );
        let (died, hp, shield) = s.radiation_hit(PlayerId(7), 30, 0.0);
        assert!(!died);
        assert_eq!((hp, shield), (70, 50));
        let (died, hp, _) = s.radiation_hit(PlayerId(7), 80, 1.0);
        assert!(died);
        assert_eq!(hp, 0);
        assert!(s.events.iter().any(|e| matches!(
            e,
            GameEvent::Died {
                by: Some(lo_core::KillerKind::Radiation),
                ..
            }
        )));
    }

    #[test]
    fn the_info_request_shows_an_alien_in_view() {
        let mut s = MapState::new(1);
        s.sight = 1000.0;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        s.join(
            ShipSnapshot {
                player: PlayerId(7),
                name: "p".into(),
                map: 1,
                pos: Pos::new(0.0, 0.0),
                speed: 100.0,
                hp: 1,
                shield: 1,
                faction: 0,
            },
            tx,
        );
        let id = EntityId(150_000_001);
        let kind = AlienKind {
            create: json!({"npc": true, "userName": "X"}),
            ..AlienKind::default()
        };
        s.add_alien(id, kind, Pos::new(100.0, 0.0));
        s.show_alien(PlayerId(7), id, 0.0);
        let msg = rx.try_recv().expect("a reply");
        match msg {
            SessionMsg::Packets(p) => {
                assert_eq!(p[0].class, "ShipCreateCommand");
                assert_eq!(p[0].data["userId"], json!(id.0));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn a_poison_effect_damages_an_alien() {
        let mut s = MapState::new(1);
        let kind = AlienKind {
            hp: 100,
            ..AlienKind::default()
        };
        let id = EntityId(1);
        s.add_alien(id, kind, Pos::new(1000.0, 1000.0));
        let extra: serde_json::Map<String, Value> = [
            ("next".to_string(), json!(0.5)),
            ("remaining".to_string(), json!(5)),
        ]
        .into_iter()
        .collect();
        s.aliens
            .get_mut(&id)
            .unwrap()
            .effects
            .add("poison", 100.0, json!(5), None, 0.0, extra);
        s.step(1.0);
        assert_eq!(s.aliens[&id].hp, 95);
    }
}
