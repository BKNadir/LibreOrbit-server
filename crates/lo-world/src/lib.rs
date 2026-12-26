//! The map simulation: one task per map owns its `MapState` and advances it by fixed ticks; sessions talk to it
//! only through [`MapCmd`] and receive [`SessionMsg`]s.
//!
//! Skeleton (migration step 4): joining, leaving, movement and visibility. Combat, aliens, loot and portals come
//! next (step 5 and 6); the game rules (shop, quests…) never live here.

pub mod abilities;
pub mod alien;
pub mod combat;
pub mod events;
pub mod loot;
pub mod mines;
pub mod mover;
pub mod msg;
pub mod scene;
pub mod share;
pub mod shared;
pub mod state;

pub use alien::{AlienEntity, AlienKind};
pub use combat::{Aim, AimedShip, Around, AttackResult, Blow, Near, NearShip, Weapon};
pub use loot::{BoxEntity, MineEntity, OreEntity};
pub use loot::{Found, Placed};
pub use msg::{
    Defense, Living, MapCmd, NpcSnapshot, OutPacket, Part, PeaceZone, RewardDelta, SessionMsg,
    ShipSnapshot, Stance, Ties, Tune,
};
pub use scene::Scene;
pub use state::{MapState, Portal, ShipEntity};

use lo_core::{Clock, EntityId, MapId, PlayerId};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// The tick cadence of `world.py`: one step every 0.1 s (10 Hz).
pub const TICK_SECONDS: f64 = 0.1;

/// A position on a map.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct Pos {
    pub x: f64,
    pub y: f64,
}

impl Pos {
    pub fn new(x: f64, y: f64) -> Pos {
        Pos { x, y }
    }

    /// The distance to another position.
    pub fn distance(self, other: Pos) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

/// The sending half of a map's command channel.
#[derive(Clone, Debug)]
pub struct MapHandle {
    tx: mpsc::Sender<MapCmd>,
}

impl MapHandle {
    /// Sends a command; `false` when the map's task has stopped.
    pub async fn send(&self, cmd: MapCmd) -> bool {
        self.tx.send(cmd).await.is_ok()
    }

    /// Sends a command without waiting; `false` when the map's queue is full or closed.
    pub fn try_send(&self, cmd: MapCmd) -> bool {
        self.tx.try_send(cmd).is_ok()
    }

    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }
}

/// `MapId` → the map's channel; the only way a session or the panel reaches a map.
#[derive(Default)]
pub struct MapRegistry {
    maps: Mutex<HashMap<MapId, MapHandle>>,
    /// The maps each pilot has to themselves (gates, modes, the labyrinth), and since when nobody is there.
    own: Mutex<HashMap<(MapId, PlayerId), OwnMap>>,
}

type OwnMap = (MapHandle, Option<Instant>);

/// An own map nobody is on is dropped after this time (its population was kept as long: `shared::KEEP_SEC`).
const OWN_KEEP: Duration = Duration::from_secs(600);

impl MapRegistry {
    pub fn new() -> MapRegistry {
        MapRegistry::default()
    }

    /// The map's handle, starting its task the first time it is asked for.
    pub fn handle(&self, map_id: MapId, clock: Clock) -> MapHandle {
        let mut maps = self.maps.lock().expect("map registry");
        if let Some(h) = maps.get(&map_id) {
            if !h.is_closed() {
                return h.clone();
            }
        }
        let (tx, rx) = mpsc::channel(1024);
        let handle = MapHandle { tx };
        tokio::spawn(run_map(map_id, clock, rx));
        maps.insert(map_id, handle.clone());
        handle
    }

    /// The pilot's own copy of a map (`game.SHARED`: the maps that are not the company, battle and Blacklight ones).
    pub fn own_handle(&self, map_id: MapId, player: PlayerId, clock: Clock) -> MapHandle {
        let now = Instant::now();
        let mut own = self.own.lock().expect("own maps");
        own.retain(|key, (h, idle)| {
            // only this table holds it: no session is on the map
            let empty = h.tx.strong_count() == 1;
            let since = *idle.get_or_insert(now);
            if !empty {
                *idle = None;
            }
            *key == (map_id, player) || !empty || now.duration_since(since) < OWN_KEEP
        });
        if let Some((h, _)) = own.get(&(map_id, player)).filter(|(h, _)| !h.is_closed()) {
            return h.clone();
        }
        let (tx, rx) = mpsc::channel(1024);
        let handle = MapHandle { tx };
        tokio::spawn(run_map(map_id, clock, rx));
        own.insert((map_id, player), (handle.clone(), None));
        handle
    }

    /// The map's handle if its task is running.
    pub fn get(&self, map_id: MapId) -> Option<MapHandle> {
        let mut maps = self.maps.lock().expect("map registry");
        match maps.get(&map_id) {
            Some(h) if !h.is_closed() => Some(h.clone()),
            Some(_) => {
                maps.remove(&map_id);
                None
            }
            None => None,
        }
    }

    /// The map as this player sees it: their own copy, or the shared one.
    pub fn find(&self, map_id: MapId, player: PlayerId) -> Option<MapHandle> {
        let own = self.own.lock().expect("own maps");
        let mine = own.get(&(map_id, player)).filter(|(h, _)| !h.is_closed());
        let mine = mine.map(|(h, _)| h.clone());
        drop(own);
        mine.or_else(|| self.get(map_id))
    }

    /// Moves a ship from one map to another: leave the old map, join the new one.
    pub async fn transfer(
        &self,
        clock: Clock,
        ship: ShipSnapshot,
        from: MapId,
        to: MapId,
        out: mpsc::UnboundedSender<SessionMsg>,
    ) -> MapHandle {
        if let Some(old) = self.get(from) {
            let _ = old
                .send(MapCmd::Leave {
                    player: ship.player,
                    left: None,
                })
                .await;
        }
        let handle = self.handle(to, clock);
        let _ = handle.send(MapCmd::Join { ship, out }).await;
        handle
    }

    /// Stops a map's task (its handle is dropped, so the task ends).
    pub fn remove(&self, map_id: MapId) {
        self.maps.lock().expect("map registry").remove(&map_id);
    }

    /// How many maps are registered.
    pub fn len(&self) -> usize {
        self.maps.lock().expect("map registry").len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The task of one map: applies the commands, ticks at [`TICK_SECONDS`], publishes the events.
pub async fn run_map(map_id: MapId, clock: Clock, mut rx: mpsc::Receiver<MapCmd>) {
    let mut state = MapState::new(map_id);
    let mut ticker = tokio::time::interval(Duration::from_secs_f64(TICK_SECONDS));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            maybe = rx.recv() => match maybe {
                Some(MapCmd::Kinds {
                    kinds,
                    low_hp,
                    map_size,
                    capsule_types,
                }) => state.set_kinds(kinds, low_hp, map_size, capsule_types),
                Some(MapCmd::Rockets {
                    rockets,
                    launcher_type,
                }) => state.set_rockets(rockets, launcher_type),
                Some(MapCmd::Configure {
                    sight,
                    harvest,
                    box_sight,
                    box_drop,
                }) => state.configure(sight, harvest, box_sight, box_drop),
                Some(MapCmd::ShipInfo { id, reply }) => {
                    let _ = reply.send(state.ship_info(id));
                }
                Some(MapCmd::ShipLoot { player, loot }) => state.set_ship_loot(player, &loot),
                Some(MapCmd::HealShip { player, amount }) => state.heal_ship(player, amount),
                Some(MapCmd::AlienHit { player, alien, amount, attack, asset }) => {
                    state.alien_hit(player, alien, amount, (attack, asset), clock.now());
                }
                Some(MapCmd::StationHit { player, station, name, amount, attack, pet }) => match pet {
                    Some(absorb) => state.station_hits_pet(player, station, (amount, absorb), attack),
                    None => state.station_hits_ship(player, (station, name), amount, attack, clock.now()),
                },
                Some(MapCmd::StationShot { player, alien, station, damage, attack }) => {
                    state.station_hits_alien(player, alien, damage, (station.0 as i64, attack), clock.now());
                }
                Some(MapCmd::PetAt { player, reply }) => {
                    let _ = reply.send(state.pet_at(player, clock.now()));
                }
                Some(MapCmd::PetSelection { player, id, reply }) => {
                    let _ = reply.send(state.pet_selection(player, id));
                }
                Some(MapCmd::LocatorTargets { reply }) => {
                    let _ = reply.send(state.locator_targets());
                }
                Some(MapCmd::LocatorSpot {
                    player,
                    enemy,
                    ore,
                    range,
                    reply,
                }) => {
                    let _ = reply.send(
                        state
                            .locator_spot(player, enemy, ore, range, clock.now())
                            .map(|p| (p.x, p.y)),
                    );
                }
                Some(MapCmd::ShipSelection { id, reply }) => {
                    let _ = reply.send(state.ship_selection(id, clock.now()));
                }
                Some(MapCmd::PetActivate {
                    player,
                    id,
                    speed,
                    follow,
                    laser_range,
                    hp,
                    max_hp,
                    shield,
                    max_shield,
                    reply,
                }) => {
                    if let Some(pos) = state.pet_activate(
                        player,
                        id,
                        speed,
                        follow,
                        laser_range,
                        hp,
                        max_hp,
                        shield,
                        max_shield,
                        clock.now(),
                    ) {
                        let _ = reply.send(pos);
                    }
                }
                Some(MapCmd::PetLink { player, linked }) => state.pet_link(player, linked),
                Some(MapCmd::PetMine {
                    player,
                    arm,
                    pulses,
                    gap,
                    range,
                    damage,
                }) => state.pet_mine(player, arm, pulses, gap, range, damage, clock.now()),
                Some(MapCmd::PetCharge {
                    player,
                    target,
                    range,
                    damage,
                }) => state.pet_charge(player, target, range, damage),
                Some(MapCmd::PetKamikaze {
                    player,
                    range,
                    damage,
                }) => state.pet_kamikaze(player, range, damage, clock.now()),
                Some(MapCmd::PetBlast {
                    player,
                    range,
                    damage,
                }) => state.pet_blast(player, range, damage, clock.now()),
                Some(MapCmd::PetDeactivate { player }) => state.pet_deactivate(player),
                Some(MapCmd::PetGear {
                    player,
                    gear,
                    range,
                    ore_delay,
                }) => state.pet_gear(player, gear, range, ore_delay),
                Some(MapCmd::PetAttack {
                    player,
                    target,
                    damage,
                }) => state.pet_attack(player, target, damage, clock.now()),
                Some(MapCmd::Respawn {
                    player,
                    pos,
                    hp,
                    shield,
                    protection_sec,
                }) => state.respawn_player(player, pos, hp, shield, protection_sec, clock.now()),
                Some(MapCmd::Join { ship, out }) => {
                    state.join_at(ship, out, clock.now());
                }
                Some(MapCmd::Leave { player, left }) => {
                    if let Some(left) = left {
                        let _ = left.send(state.left_behind(player));
                    }
                    state.leave(player);
                    state.looks.remove(&player);
                    state.ties.remove(&player);
                    if state.is_empty() {
                        state.left_at = Some(clock.now());
                    }
                }
                Some(MapCmd::Populate(new)) => state.populate(*new, clock.now()),
                Some(MapCmd::Look {
                    player,
                    look,
                    hidden,
                    ties,
                    share,
                }) => {
                    state.share = share;
                    state.ties.insert(player, ties);
                    state.set_look(player, look, hidden, clock.now());
                }
                Some(MapCmd::Mend { player, hp, shield }) => state.mend(player, hp, shield),
                Some(MapCmd::NextLook { player, look }) => state.set_next_look(player, look),
                Some(MapCmd::Mirror { player, packets }) => state.mirror(&[player], &packets),
                Some(MapCmd::Move { player, to, from }) => {
                    let now = clock.now();
                    state.move_ship(player, to, from, now);
                    if std::env::var_os("LO_DEBUG_NPCS").is_some() {
                        eprintln!(
                            "map {map_id}: move {player:?} from {from:?} to {to:?} -> {:?}",
                            state.pos_of(player, now)
                        );
                    }
                }
                Some(MapCmd::Attack { player, target, weapon }) => {
                    let r = state.attack(player, target, &weapon, clock.now());
                    if std::env::var_os("LO_DEBUG_NPCS").is_some() {
                        eprintln!("map {map_id}: attack {player:?} -> {target:?}: {r:?}");
                    }
                }
                Some(MapCmd::Pvp { target }) => state.shot_at(target),
                Some(MapCmd::Bomb { player, radius, shield, hp }) => {
                    state.bomb(player, radius, shield, hp, clock.now());
                }
                Some(MapCmd::Emp { player, sec, reply }) => {
                    let _ = reply.send(state.emp(player, sec, clock.now()));
                }
                Some(MapCmd::Jammed { id, reply }) => {
                    let _ = reply.send(state.jammed(id, clock.now()));
                }
                Some(MapCmd::Jam { player, sec }) => state.jam(player, sec, clock.now()),
                Some(MapCmd::Speed { player, speed }) => state.set_speed(player, speed, clock.now()),
                Some(MapCmd::LayMine { order, reply }) => {
                    let _ = reply.send(state.lay_mine(*order, clock.now()));
                }
                Some(MapCmd::CallAlien { player, kind, angle, limit, size, reply }) => {
                    let _ = reply.send(state.call_alien(player, *kind, angle, limit, size, clock.now()));
                }
                Some(MapCmd::Summon { kind, pos, reply }) => {
                    let _ = reply.send(state.summon(*kind, pos));
                }
                Some(MapCmd::OpenGate { wide }) => state.open_gate(wide),
                Some(MapCmd::Ally(id)) => state.set_ally(id),
                Some(MapCmd::WaveAlien { kind, pos, hold, ambush, reply }) => {
                    let _ = reply.send(state.wave_alien(*kind, pos, hold, ambush));
                }
                Some(MapCmd::Tune { alien, tune }) => state.tune_alien(alien, tune, clock.now()),
                Some(MapCmd::Living { reply }) => {
                    let _ = reply.send(state.living(clock.now()));
                }
                Some(MapCmd::Events { player, plan, spots, respawn }) => state.set_events(player, *plan, spots, respawn),
                Some(MapCmd::AlienMine { order, at, limit }) => {
                    state.lay_alien_mine(*order, at, limit, clock.now());
                }
                Some(MapCmd::LetGo { player }) => state.let_go(player),
                Some(MapCmd::Afflict { player, alien, kind, sec, value, source, extra }) => {
                    state.afflict(player, alien, &kind, sec, value, &source, extra, clock.now());
                }
                Some(MapCmd::Selects {
                    player,
                    target,
                    firing,
                }) => {
                    match target {
                        Some(t) => state.aims.insert(player, (t, firing)),
                        None => state.aims.remove(&player),
                    };
                }
                Some(MapCmd::Help { player, whom }) => {
                    match whom {
                        Some(w) => state.helps.insert(player, w),
                        None => state.helps.remove(&player),
                    };
                }
                Some(MapCmd::Cure { alien, source }) => state.cure(alien, &source),
                Some(MapCmd::ShieldOff { alien, share, reply }) => {
                    let _ = reply.send(state.shield_off(alien, share));
                }
                Some(MapCmd::ShieldBack { alien, amount }) => state.shield_back(alien, amount),
                Some(MapCmd::Teleport { player, to }) => state.teleport(player, to),
                Some(MapCmd::DrawFire { player, radius }) => state.draw_fire(player, radius, clock.now()),
                Some(MapCmd::Vision { player, factor }) => state.set_vision(player, factor),
                Some(MapCmd::Around { player, reply }) => {
                    let _ = reply.send(state.around(player, clock.now()));
                }
                Some(MapCmd::Scene { reply }) => {
                    let _ = reply.send(state.scene(clock.now()));
                }
                Some(MapCmd::Others { player, packets }) => state.show_others(player, &packets),
                Some(MapCmd::Provoke { player, alien }) => state.provoke(player, alien),
                Some(MapCmd::Aim { player, target, reply }) => {
                    let _ = reply.send(state.aim(player, target, clock.now()));
                }
                Some(MapCmd::Strike { player, target, blow, reply }) => {
                    let _ = reply.send(state.strike(player, target, &blow, clock.now()));
                }
                Some(MapCmd::Stance { player, stance }) => state.set_stance(player, stance),
                Some(MapCmd::Defense { player, defense }) => state.set_defense(player, *defense),
                Some(MapCmd::Refill { player, hp, shield }) => state.refill(player, hp, shield),
                Some(MapCmd::Collect { player, target }) => {
                    let now = clock.now();
                    if state.collect_box(player, target, now).is_none() {
                        state.collect_ore(player, target, now);
                    }
                }
                Some(MapCmd::SpawnAlien { kind, pos }) => {
                    state.spawn_alien(kind, pos);
                }
                Some(MapCmd::AddAlien { id, kind, pos }) => state.add_alien(id, kind, pos),
                Some(MapCmd::RemoveAlien { id }) => state.remove_alien(id),
                Some(MapCmd::BlowUp { id }) => state.blow_up(id),
                Some(MapCmd::DropBoxes(hashes)) => state.drop_boxes(&hashes),
                Some(MapCmd::Images { id, images }) => state.set_images(id, images),
                Some(MapCmd::Radiation { player, amount }) => {
                    let _ = state.radiation_hit(player, amount, clock.now());
                }
                Some(MapCmd::ShowAlien { player, id }) => {
                    state.show_alien(player, id, clock.now())
                }
                Some(MapCmd::Effect {
                    player,
                    alien,
                    kind,
                    sec,
                    value,
                    source,
                }) => state.apply_effect(
                    player,
                    alien,
                    &kind,
                    sec,
                    value,
                    source.as_deref(),
                    clock.now(),
                ),
                Some(MapCmd::AddBox {
                    hash,
                    tip,
                    pos,
                    end_time,
                }) => {
                    state.add_box(hash, tip, pos, end_time);
                }
                Some(MapCmd::AddOre {
                    hash,
                    type_id,
                    loot,
                    pos,
                    amount,
                }) => {
                    state.add_ore(hash, type_id, loot, pos, amount);
                }
                Some(MapCmd::AddMine {
                    hash,
                    type_id,
                    pos,
                }) => state.add_mine(hash, type_id, pos),
                Some(MapCmd::FindItem {
                    player,
                    hash,
                    reply,
                }) => {
                    let _ = reply.send(state.find_item(player, &hash, clock.now()));
                }
                Some(MapCmd::TakeItem {
                    player,
                    hash,
                    seen,
                    left,
                    reply,
                }) => {
                    let _ = reply.send(state.take_item(player, &hash, &seen, left));
                }
                Some(MapCmd::Place { delay, pos, item }) => {
                    state.place(clock.now() + delay, pos, item);
                }
                Some(MapCmd::HarvestOre {
                    player,
                    hash,
                    reply,
                }) => {
                    let kind = state.harvest_ore(player, &hash, clock.now());
                    let _ = reply.send(kind);
                }
                Some(MapCmd::NpcInfo {
                    id,
                    select: _,
                    reply,
                }) => {
                    let _ = reply.send(state.npc_snapshot(EntityId(id as u64)));
                }
                Some(MapCmd::NpcNames { reply }) => {
                    let _ = reply.send(state.npc_names());
                }
                Some(MapCmd::PositionOf { player, reply }) => {
                    let _ = reply.send(state.pos_of(player, clock.now()));
                }
                Some(MapCmd::UsePortal { player, portal }) => {
                    state.use_portal(player, portal, clock.now());
                }
                Some(MapCmd::Damage { player, amount }) => {
                    state.damage(player, amount);
                }
                Some(MapCmd::Repair { player }) => state.repair(player),
                Some(MapCmd::ReloadShip { ship }) => state.reload(ship),
                Some(MapCmd::Resync { player }) => state.resync(player, clock.now()),
                Some(MapCmd::AlienPos { id, reply }) => {
                    let _ = reply.send(state.alien_pos(id, clock.now()));
                }
                Some(MapCmd::MoveAlien { id, to, speed }) => {
                    state.move_alien(id, to, speed, clock.now());
                }
                Some(MapCmd::StopAlien { id }) => state.stop_alien(id, clock.now()),
                Some(MapCmd::TeleportAlien { id, pos }) => {
                    state.teleport_alien(id, pos);
                }
                Some(MapCmd::BoxPos { hash, reply }) => {
                    let _ = reply.send(state.box_pos(&hash));
                }
                Some(MapCmd::RemoveBox { player, hash }) => state.remove_box(player, &hash),
                None => break,
            },
            _ = ticker.tick() => {
                state.step(clock.now());
                state.flush_events();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tick_is_ten_hertz() {
        assert_eq!(TICK_SECONDS, 0.1);
    }

    #[test]
    fn distance_is_euclidean() {
        assert!((Pos::new(0.0, 0.0).distance(Pos::new(300.0, 400.0)) - 500.0).abs() < 1e-9);
    }

    #[tokio::test]
    async fn each_pilot_has_their_own_copy_of_a_private_map() {
        let maps = MapRegistry::new();
        let (a, b) = (PlayerId(1), PlayerId(2));
        let mine = maps.own_handle(430, a, Clock::system());
        let other = maps.own_handle(430, b, Clock::system());
        assert!(!mine.tx.same_channel(&other.tx));
        let again = maps.own_handle(430, a, Clock::system());
        assert!(mine.tx.same_channel(&again.tx));
        assert!(maps.find(430, a).unwrap().tx.same_channel(&mine.tx));
        assert!(maps.find(430, PlayerId(3)).is_none());
        let shared = maps.handle(1, Clock::system());
        assert!(maps.find(1, a).unwrap().tx.same_channel(&shared.tx));
    }
}
