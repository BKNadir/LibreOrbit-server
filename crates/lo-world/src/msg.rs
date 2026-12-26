//! What a session and a map exchange: commands into the map, messages out of it.

use crate::Pos;
use lo_core::{EntityId, MapId, PlayerId};
use serde_json::Value;

/// A packet ready for the client: the class and its fields (the session encodes it).
#[derive(Clone, Debug, PartialEq)]
pub struct OutPacket {
    pub class: &'static str,
    pub data: Value,
}

/// A change to the player's profile computed by a map; the session applies it (a map never writes a profile).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RewardDelta {
    pub credits: i64,
    pub uridium: i64,
    pub experience: i64,
    pub honor: i64,
    pub items: Vec<(String, i64)>,
    /// The destroyed alien's name and data: the session adds the bonuses and what else a kill gives.
    pub alien: Option<(String, Value)>,
    /// Where it died.
    pub at: Option<Pos>,
    pub part: Part,
}

/// A pilot's part of an alien's reward.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// Among how many it is divided.
    pub share: i64,
    /// The kill counts as theirs; otherwise only for the quests, as a group's.
    pub own: bool,
    /// By the damage dealt.
    pub ratio: f64,
    /// The cargo box is theirs.
    pub cargo: bool,
}

impl Default for Part {
    fn default() -> Part {
        Part {
            share: 1,
            own: true,
            ratio: 1.0,
            cargo: true,
        }
    }
}

impl Part {
    pub fn whole(&self) -> bool {
        self.share == 1 && self.ratio >= 1.0
    }
}

/// A message from a map to one of its sessions.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionMsg {
    Packets(Vec<OutPacket>),
    /// The game events of this tick for the player; the session feeds its progression systems.
    Events(Vec<lo_core::GameEvent>),
    Reward(RewardDelta),
    ChangeMap {
        to: MapId,
        at: Pos,
    },
    Died {
        killer: Option<EntityId>,
        /// The killer's name (`ShipDestroyedCommand`'s `killerName` in the death screen).
        killer_name: String,
        /// `DestructionTypeModule.cause`: 0 a player, 1 an alien, 2 radiation, 4 anything else.
        cause: i32,
        /// Where the ship died (the in-place repair and the nearest portal).
        pos: Pos,
        /// The map's portals (the repair-at-the-portal option and its respawn point).
        portals: Vec<Pos>,
    },
    /// The ship's values after an alien's hit; the session writes them to the profile.
    Damaged {
        hp: i64,
        shield: i64,
    },
    /// The P.E.T. reached a box or an ore (its hash).
    PetItem(String),
    /// The nano hull left after a hit.
    Nano(i64),
    /// An alien died; the Infiltration system counts its commandos (`infiltration.on_kill`).
    AlienKilled {
        id: EntityId,
    },
    /// The ship's status effects changed or one ended.
    Effects(lo_core::status_effects::Effects),
    /// An infection mine: the session's Serum CPU may cure it at once, else it sends the effect back.
    Infected {
        sec: f64,
        source: String,
    },
    /// An ability kept the ship from its end: Last Stand, or Volt Back-up.
    Saved {
        last_stand: bool,
    },
    /// An EMP mine ends the cloaking.
    Uncloak,
    /// An event of this map: where its counters stand, and what happened.
    MapEvent(crate::events::Counts, crate::events::News),
    /// Another pilot shot at this one, hit or not (`last_pvp`).
    Pvp,
    /// A player destroyed another player (`player_combat.on_kill`): the session pays the PvP reward or the
    /// friendly-fire penalty.
    PlayerKilled {
        victim_uid: u64,
        victim_name: String,
        victim_loot: String,
        victim_faction: i64,
        victim_clan: i64,
    },
    /// The P.E.T. took damage (HP Link): the session writes its HP/shield to the profile.
    PetDamaged {
        hp: i64,
        shield: i64,
    },
    /// The P.E.T. was destroyed by HP Link: the session marks it and sends the repair button.
    PetDestroyed {
        id: i64,
    },
    /// The alien's EMP pulse (`alien.emp`): the target is lost, the minimap jams (the session sends the text
    /// protocol's `EMP`/`EMAL` and the deselection).
    Emp {
        name: String,
    },
    /// The alien left the player's sight (Emperor Lordakium vanishing, `alien.vanish`): the session drops its
    /// selection if it was that alien.
    Deselect {
        id: EntityId,
    },
    /// The alien's values changed: a `ShipSelectionCommand` with `packet`, which the session forwards only when
    /// this alien is its client's current target (`world.selection`).
    Selection {
        id: i64,
        packet: OutPacket,
    },
    /// A line for `gs.log` (`world.log`); the sessions on the map write it.
    Log(String),
}

/// The state of a ship as a session hands it to a map (entering or after an equipment change).
#[derive(Clone, Debug, PartialEq)]
pub struct ShipSnapshot {
    pub player: PlayerId,
    pub name: String,
    pub map: MapId,
    pub pos: Pos,
    pub speed: f64,
    pub hp: i64,
    pub shield: i64,
    pub faction: i32,
}

/// A protected zone; `station`: the pilot's own station, which an alien answering back may enter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PeaceZone {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    pub station: bool,
}

impl PeaceZone {
    pub fn holds(&self, x: f64, y: f64, margin: f64) -> bool {
        (x - self.x).hypot(y - self.y) <= self.r + margin
    }
}

/// A pilot's group and clan, and what the clan has with others: 1 alliance, 2 non-aggression, 3 war.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ties {
    pub clan: i64,
    pub relations: Vec<(i64, i64)>,
    /// Their group, 0 without one.
    pub group: i64,
}

impl Ties {
    pub fn with(&self, other: &Ties) -> i64 {
        let found = self.relations.iter().find(|(c, _)| *c == other.clan);
        found.map_or(0, |(_, t)| *t)
    }

    /// The relation drawn on the other's ship: a member of the own clan shows as an ally (`shown_relation`).
    pub fn shown(&self, other: &Ties) -> i64 {
        if self.clan != 0 && self.clan == other.clan {
            1
        } else {
            self.with(other)
        }
    }
}

/// Whether aliens may go after a ship; its session sends it when something changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stance {
    /// The protected zone the ship is in.
    pub peace: Option<PeaceZone>,
    /// The pilot fights (`hero_fighting`): the zone does not protect him from the aliens chasing him.
    pub fighting: bool,
    /// Hidden: no new alien notices it, one already chasing goes on.
    pub cloaked: bool,
    /// Jumping: nobody chases it.
    pub gone: bool,
    /// The pilot's clan (0: none): its members may not attack each other.
    pub clan: i64,
    /// The zones aliens stay out of (`zone_circles`).
    pub zones: std::sync::Arc<Vec<PeaceZone>>,
}

impl Stance {
    /// `hero_safe`: the aliens let go of the chase.
    pub fn safe(&self) -> bool {
        self.gone || (self.peace.is_some() && !self.fighting)
    }
}

/// What a bot's breakers keep off of the cannons of each element (`ELEMENTS`), and its lenses of the drives.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shell {
    pub points: [f64; 4],
    pub lens: f64,
}

impl Shell {
    pub const ELEMENTS: [&str; 4] = ["aurum", "corrosive", "thermal", "electro"];

    fn left(damage: f64, points: f64, half: f64) -> f64 {
        const CAP: f64 = 0.6;
        if points <= 0.0 {
            return damage;
        }
        damage * (1.0 - (points / (points + half)).min(CAP))
    }

    pub fn after_cannon(&self, damage: f64, element: &str) -> f64 {
        const HALF: f64 = 5000.0;
        let n = Shell::ELEMENTS.iter().position(|e| *e == element);
        Shell::left(damage, n.map_or(0.0, |n| self.points[n]), HALF)
    }

    pub fn after_drive(&self, damage: f64) -> f64 {
        const HALF: f64 = 2000.0;
        Shell::left(damage, self.lens, HALF)
    }
}

/// What protects a ship: its session computes it from the profile and refreshes it every second.
#[derive(Clone, Debug, PartialEq)]
pub struct Defense {
    pub max_hp: i64,
    pub max_shield: i64,
    /// The profile's values, used only when a maximum changed (equipment, formation).
    pub hp: i64,
    pub shield: i64,
    pub nano: i64,
    /// The share of a hit the shield takes (`shield_absorb`).
    pub absorb: f64,
    /// The chance to escape a shot, and the part of it that comes from the skill (its misses have their own color).
    pub evasion: f64,
    pub skill_evasion: f64,
    /// `laser_taken`, `damage_taken`, `shield_damage_taken`: ratios added to 1.
    pub laser_taken: f64,
    pub damage_taken: f64,
    pub shield_damage_taken: f64,
    /// Shield Mechanics at its last level: the white shield.
    pub white_shield: bool,
    /// The panel's multipliers: the aliens' damage and hit chance.
    pub npc_damage: f64,
    /// The same for the aliens of a gate or a mode.
    pub wave_damage: f64,
    pub npc_hit: f64,
    /// Anti-AI Emergency Reserves: aliens cannot bring the hull below this.
    pub hp_floor: i64,
    /// The hull a direct-damage mine counts from: the ship's own and Pilot Bio.
    pub base_hp: i64,
    /// Anti-Mine Transmitter.
    pub mine_proof: bool,
    /// Revenge: this share of the damage goes back to the alien; Assimilate: this share turns into hull.
    pub mirror: f64,
    pub absorb_hp: f64,
    /// Prismatic Reflecting: what Spectrum keeps off goes back to the alien.
    pub reflect: bool,
    /// The panel's multiplier for the damage that goes back.
    pub player_damage: f64,
    /// Volt Back-up: a lethal hit leaves 1 HP and this many seconds without damage.
    pub undying: f64,
    /// Last Stand is set.
    pub last_stand: bool,
    /// A bot's breakers and lenses; `None` for a player.
    pub shell: Option<Shell>,
}

impl Default for Defense {
    fn default() -> Defense {
        Defense {
            max_hp: 0,
            max_shield: 0,
            hp: 0,
            shield: 0,
            nano: 0,
            absorb: 1.0,
            evasion: 0.0,
            skill_evasion: 0.0,
            laser_taken: 0.0,
            damage_taken: 0.0,
            shield_damage_taken: 0.0,
            white_shield: false,
            npc_damage: 1.0,
            wave_damage: 1.0,
            npc_hit: 1.0,
            hp_floor: 0,
            base_hp: 0,
            mine_proof: false,
            mirror: 0.0,
            absorb_hp: 0.0,
            reflect: false,
            player_damage: 1.0,
            undying: 0.0,
            last_stand: false,
            shell: None,
        }
    }
}

/// The fields a session reads from an alien (selection, hostility, autopilot).
#[derive(Clone, Debug, PartialEq)]
pub struct NpcSnapshot {
    pub alive: bool,
    pub friendly: bool,
    pub name: String,
    pub model: Value,
    /// The alien type's data (`npc.json`'s `types[tip]`).
    pub data: Value,
    /// Its current HP and shield (`world.selection` reads the live values).
    pub hp: i64,
    pub shield: i64,
}

/// A living alien, for a gate's run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Living {
    pub id: EntityId,
    pub hp: i64,
    pub shield: i64,
    /// The damage it took so far.
    pub taken: i64,
    pub last_hit: f64,
    /// After a pilot.
    pub engaged: bool,
    pub at: Pos,
    /// Where it is flying.
    pub goal: Pos,
    /// Another alien called it.
    pub helper: bool,
}

/// What a gate's run changes on one of its aliens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tune {
    Guard(bool),
    Shield(bool),
    Floor(i64),
    /// This share of the damage is off (`damage_reduction`).
    Reduce(f64),
    /// Its hull and shield now.
    Hull(i64, i64),
    /// No move of its own for so many seconds.
    Hold(f64),
}

/// A command from a session to a map.
pub enum MapCmd {
    Join {
        ship: ShipSnapshot,
        out: tokio::sync::mpsc::UnboundedSender<SessionMsg>,
    },
    /// The player leaves the map; `left` gets what their client has to remove when it stays connected.
    Leave {
        player: PlayerId,
        left: Option<tokio::sync::oneshot::Sender<Vec<OutPacket>>>,
    },
    Move {
        player: PlayerId,
        to: Pos,
        /// The position the client says it starts from (`MoveRequest.positionX/Y`).
        from: Option<Pos>,
    },
    Attack {
        player: PlayerId,
        target: EntityId,
        weapon: crate::combat::Weapon,
    },
    Collect {
        player: PlayerId,
        target: EntityId,
    },
    /// The alien kinds the map may spawn on its own (summons, kamikaze helpers) and the low-HP settings.
    Kinds {
        kinds: std::collections::HashMap<String, crate::alien::AlienKind>,
        low_hp: Value,
        map_size: (f64, f64),
        /// `alien_abilities.json`'s `capsule_types` (Emperor Sibelon's capsules).
        capsule_types: Vec<String>,
    },
    /// `items.json`'s `rockets` (Hexor's special rockets: uid, damage, effect) and the launcher salvo's rockets.
    Rockets {
        rockets: Value,
        /// `combat_items.launcher_ammo`'s ECO-10 type (`alien.rocket`'s launcher salvo).
        launcher_type: i64,
    },
    /// The view distances and the harvest reach from the game data, sent before `Join`.
    Configure {
        sight: f64,
        harvest: f64,
        /// `box_sight` / `box_drop` (`npc.json` combat): when a box or an ore appears and disappears.
        box_sight: f64,
        box_drop: f64,
    },
    /// The aliens, boxes, ores and mines of a map nobody is on (`MapState::populate`).
    Populate(Box<crate::shared::Population>),
    /// How the player's ship looks to the others, and whether it is cloaked.
    Look {
        player: PlayerId,
        look: Vec<OutPacket>,
        hidden: bool,
        ties: Ties,
        share: crate::share::ShareRules,
    },
    /// The same for those who meet it from now on: the ships near keep what they see.
    NextLook {
        player: PlayerId,
        look: Vec<OutPacket>,
    },
    /// Messages the player's client got from its session: what everyone sees also goes to the others near.
    Mirror {
        player: PlayerId,
        packets: Vec<OutPacket>,
    },
    SpawnAlien {
        kind: crate::alien::AlienKind,
        pos: Pos,
    },
    /// An alien with an id chosen by the caller (the world's own ids, so the client's targets match).
    AddAlien {
        id: EntityId,
        kind: crate::alien::AlienKind,
        pos: Pos,
    },
    /// A box with the client's hash and type (`AddBoxCommand.boxType`).
    AddBox {
        hash: String,
        tip: String,
        pos: Pos,
        /// When it disappears (`box_life_sec`), if it does.
        end_time: Option<f64>,
    },
    /// An ore field with the client's hash and `oreType.typeValue`.
    AddOre {
        hash: String,
        type_id: i64,
        /// `items.json` `ores.kinds`'s loot id (`resource_ore_prometium` …): what quests count.
        loot: String,
        pos: Pos,
        amount: u32,
    },
    /// Removes an alien from the map (Infiltration's escape).
    RemoveAlien {
        id: EntityId,
    },
    /// These boxes disappear: who sees them learns it.
    DropBoxes(Vec<String>),
    /// Effects sent again each time the alien comes into view (`n.images`).
    Images {
        id: EntityId,
        images: Vec<OutPacket>,
    },
    /// The same, with its explosion.
    BlowUp {
        id: EntityId,
    },
    /// A mine field's mine (a client object, no simulation).
    AddMine {
        hash: String,
        type_id: i64,
        pos: Pos,
    },
    /// The box or ore of that hash.
    FindItem {
        player: PlayerId,
        hash: String,
        reply: tokio::sync::oneshot::Sender<Option<crate::loot::Found>>,
    },
    /// Takes it if it still holds `seen`; `left` stays in the box.
    TakeItem {
        player: PlayerId,
        hash: String,
        seen: Value,
        left: Option<Value>,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    /// A box or an ore, in `delay` seconds.
    Place {
        delay: f64,
        pos: Pos,
        item: crate::loot::Placed,
    },
    /// Mines an ore within the reach -> its type and its `RemoveCollectableCommand`.
    HarvestOre {
        player: PlayerId,
        hash: String,
        reply: tokio::sync::oneshot::Sender<Option<i64>>,
    },
    /// An alien's fields (hostility, selection); `select` also marks it as the client's target.
    NpcInfo {
        id: i64,
        select: bool,
        reply: tokio::sync::oneshot::Sender<Option<NpcSnapshot>>,
    },
    /// The names of the aliens alive on the map (the autopilot's list).
    NpcNames {
        reply: tokio::sync::oneshot::Sender<Vec<String>>,
    },
    /// What the player has selected.
    Selects {
        player: PlayerId,
        target: Option<EntityId>,
        firing: bool,
    },
    /// A bot helps this player, or nobody any more.
    Help {
        player: PlayerId,
        whom: Option<PlayerId>,
    },
    /// A ship's position (`close_session` saves it).
    PositionOf {
        player: PlayerId,
        reply: tokio::sync::oneshot::Sender<Option<Pos>>,
    },
    UsePortal {
        player: PlayerId,
        portal: EntityId,
    },
    Damage {
        player: PlayerId,
        amount: i64,
    },
    Repair {
        player: PlayerId,
    },
    /// The state of a ship on this map (a player target: `player_combat.attack_error` reads its faction).
    ShipInfo {
        id: EntityId,
        reply: tokio::sync::oneshot::Sender<Option<(bool, i32, String)>>,
    },
    /// The ship's loot id (its class, for the PvP destroy rewards): sent by the session after `Join`/`ReloadShip`.
    ShipLoot {
        player: PlayerId,
        loot: String,
    },
    /// Another player's ship for the selection (`world.player_selection`): its live HP and shield and their maxima.
    ShipSelection {
        id: EntityId,
        reply: tokio::sync::oneshot::Sender<Option<(i64, i64, i64, i64)>>,
    },
    /// A P.E.T. in space (`pet.py`): it follows its owner's ship from `(x, y)`.
    PetActivate {
        player: PlayerId,
        id: i64,
        speed: f64,
        follow: f64,
        /// The P.E.T.'s laser range (`npc.json` combat).
        laser_range: f64,
        hp: i64,
        max_hp: i64,
        shield: i64,
        max_shield: i64,
        /// The spot the P.E.T. appears at (next to the ship), answered to the session.
        reply: tokio::sync::oneshot::Sender<(f64, f64)>,
    },
    PetDeactivate {
        player: PlayerId,
    },
    /// The locator gears' target lists (`pet.targets`): enemy NPC client ids and ore types on the map.
    LocatorTargets {
        reply: tokio::sync::oneshot::Sender<(Vec<i64>, Vec<i64>)>,
    },
    /// The player's own P.E.T. for its selection (`pet.selection_msg`): HP/shield and their maxima.
    PetSelection {
        player: PlayerId,
        id: i64,
        reply: tokio::sync::oneshot::Sender<Option<(i64, i64, i64, i64)>>,
    },
    /// The nearest spot of a locator's target, within the gear's range (`pet.locate_target`).
    LocatorSpot {
        player: PlayerId,
        enemy: Option<i64>,
        ore: Option<i64>,
        range: f64,
        reply: tokio::sync::oneshot::Sender<Option<(f64, f64)>>,
    },
    /// Mega Mine (G-MM1): a mine at the P.E.T.'s spot, armed after `arm_sec`, `pulses` blasts `gap` apart
    /// hitting enemy players within `range`.
    PetMine {
        player: PlayerId,
        arm: f64,
        pulses: i64,
        gap: f64,
        range: f64,
        damage: i64,
    },
    /// Kamikaze (G-KK1): every alien within `range` of the P.E.T. takes `damage`, then the P.E.T. is destroyed.
    PetKamikaze {
        player: PlayerId,
        range: f64,
        damage: i64,
    },
    /// Kamikaze's charge (`pet.recharge`): the P.E.T. flies at the alien target and explodes there (or where it
    /// is when the target is gone).
    PetCharge {
        player: PlayerId,
        target: EntityId,
        range: f64,
        damage: i64,
    },
    /// Heat Release's blast (`pet.release_step`): every alien within `range` of the P.E.T. takes `damage`.
    PetBlast {
        player: PlayerId,
        range: f64,
        damage: i64,
    },
    /// HP Link on/off (`pet.link_end`): while linked, hull damage to the ship goes to the P.E.T.
    PetLink {
        player: PlayerId,
        linked: bool,
    },
    /// The P.E.T.'s repair beam heals the ship (`pet.each_second`, G-CSR2): the map's ship HP follows.
    HealShip {
        player: PlayerId,
        amount: i64,
    },
    /// Another pilot's ability gives hull and shield to the ship, or takes some: its session learns it.
    Mend {
        player: PlayerId,
        hp: i64,
        shield: i64,
    },
    /// An alien hurts the ship without shooting: its field (attack type 0, `source_asset`: no panel multiplier, no Anti-AI) or its missile (2).
    AlienHit {
        player: PlayerId,
        alien: EntityId,
        amount: i64,
        attack: i64,
        /// The map's own (`source_asset`): the panel's multipliers and the protections do not count.
        asset: bool,
    },
    /// A Clan Battle Station's weapon hits the pilot's ship, or the P.E.T. with this shield absorption.
    StationHit {
        player: PlayerId,
        station: EntityId,
        name: String,
        amount: i64,
        attack: i64,
        pet: Option<f64>,
    },
    /// A Clan Battle Station's weapon hits an alien of a raid.
    StationShot {
        player: PlayerId,
        alien: EntityId,
        station: EntityId,
        damage: i64,
        attack: i64,
    },
    PetAt {
        player: PlayerId,
        reply: tokio::sync::oneshot::Sender<Option<(i64, Pos)>>,
    },
    /// The P.E.T.'s selected gear and its collector range (`pet.select`): `GUARD`/`COMBO_GUARD` fire,
    /// `AUTO_LOOT` (4) collects boxes.
    PetGear {
        player: PlayerId,
        gear: i64,
        range: f64,
        /// The ore collector's beam time (`items.json` `ores.harvest_sec`).
        ore_delay: f64,
    },
    /// A P.E.T. shot at an alien (`pet.fight`): the session computed the damage and its timing.
    PetAttack {
        player: PlayerId,
        target: EntityId,
        damage: i64,
    },
    /// The death screen's repair: put the ship back alive at `pos` with these values (the session wrote the
    /// profile); `protection_sec` is the in-place repair's attack protection.
    Respawn {
        player: PlayerId,
        pos: Pos,
        hp: i64,
        shield: i64,
        protection_sec: f64,
    },
    ReloadShip {
        ship: ShipSnapshot,
    },
    /// The client loaded its map (`ReadyRequest`): announce what this player should see again (`world.resend`).
    Resync {
        player: PlayerId,
    },
    /// Radiation outside the map boundary: hull damage (the shield does not absorb it).
    Radiation {
        player: PlayerId,
        amount: i64,
    },
    /// The old text protocol's `i|<id>`: the client asks about an entity it does not know (`world.info_request`).
    ShowAlien {
        player: PlayerId,
        id: EntityId,
    },
    /// A timed status effect on a player's ship or an alien (`status_effects.Effects.add`).
    /// Smart Bomb: a share of the shield and of the hull of every alien around the ship (`combat_items.blast`).
    Bomb {
        player: PlayerId,
        radius: f64,
        shield: f64,
        hp: f64,
    },
    /// The aliens after this ship lose it for `sec` -> how many (`combat_items.emp`).
    Emp {
        player: PlayerId,
        sec: f64,
        reply: tokio::sync::oneshot::Sender<usize>,
    },
    /// Did a bot's EMP hide this ship from those who aim?
    Jammed {
        id: EntityId,
        reply: tokio::sync::oneshot::Sender<bool>,
    },
    /// A bot's EMP: whoever aims at its ship loses it for a moment.
    Jam {
        player: PlayerId,
        sec: f64,
    },
    /// The ship's speed after an effect: the ongoing flight goes on at the new one (`respeed_flight`).
    Speed {
        player: PlayerId,
        speed: f64,
    },
    /// Lays a mine at the ship's place -> where, or the client's text key when it cannot be.
    LayMine {
        order: Box<crate::mines::MineOrder>,
        reply: tokio::sync::oneshot::Sender<Result<Pos, &'static str>>,
    },
    /// An alien CPU: this alien appears near the ship and goes after it -> why not, as the client's text key.
    CallAlien {
        player: PlayerId,
        kind: Box<crate::alien::AlienKind>,
        angle: f64,
        /// No more than this many aliens on the map.
        limit: usize,
        size: (f64, f64),
        reply: tokio::sync::oneshot::Sender<Result<(), &'static str>>,
    },
    /// An alien of a mode or an event: it does not come back by itself and does not flee.
    Summon {
        kind: Box<crate::alien::AlienKind>,
        pos: Pos,
        reply: tokio::sync::oneshot::Sender<EntityId>,
    },
    /// The pilot enters a gate's or a mode's map; `wide`: they see every alien of it.
    OpenGate {
        wide: bool,
    },
    /// A gate's wave alien.
    WaveAlien {
        kind: Box<crate::alien::AlienKind>,
        pos: Pos,
        hold: f64,
        /// It waits there until a ship comes this near, or one of its group (the number) is attacked.
        ambush: Option<(f64, u64)>,
        reply: tokio::sync::oneshot::Sender<EntityId>,
    },
    /// A mode's friendly ship: the aliens fire at it too.
    Ally(Option<EntityId>),
    Tune {
        alien: EntityId,
        tune: Tune,
    },
    /// The aliens still alive.
    Living {
        reply: tokio::sync::oneshot::Sender<Vec<Living>>,
    },
    /// The calendar's events here, as this player's session sees them; `spots`: free places for their aliens and boxes.
    Events {
        player: PlayerId,
        plan: Box<crate::events::Plan>,
        spots: Vec<Pos>,
        respawn: (f64, f64),
    },
    /// A mine an alien drops: `order.player` holds the alien's id; no more than `limit` of its mines at once.
    AlienMine {
        order: Box<crate::mines::MineOrder>,
        at: Pos,
        limit: usize,
    },
    /// An effect with fields of its own on an alien: `player` is who it comes from (poison kills for him).
    Afflict {
        player: PlayerId,
        alien: EntityId,
        kind: String,
        sec: f64,
        value: Value,
        source: String,
        extra: serde_json::Map<String, Value>,
    },
    /// The effects of that source on an alien end.
    Cure {
        alien: EntityId,
        source: String,
    },
    /// Shield Disarray: a share of the alien's shield is off -> how much; `ShieldBack` returns it.
    ShieldOff {
        alien: EntityId,
        share: f64,
        reply: tokio::sync::oneshot::Sender<i64>,
    },
    ShieldBack {
        alien: EntityId,
        amount: i64,
    },
    /// The ship is at once at another place of the map.
    Teleport {
        player: PlayerId,
        to: Pos,
    },
    /// Draw Fire: the armed aliens within the radius go after the pilot.
    DrawFire {
        player: PlayerId,
        radius: f64,
    },
    /// Recon: the pilot sees this many times further.
    Vision {
        player: PlayerId,
        factor: f64,
    },
    /// The ship's place, every living alien's and the other pilots'.
    Around {
        player: PlayerId,
        reply: tokio::sync::oneshot::Sender<crate::combat::Around>,
    },
    /// The whole map, for the server's own pilots.
    Scene {
        reply: tokio::sync::oneshot::Sender<crate::scene::Scene>,
    },
    /// Packets for every other ship of the map.
    Others {
        player: PlayerId,
        packets: Vec<OutPacket>,
    },
    /// The pilot leaves by a jump CPU: the aliens let go (`jump_tick`).
    LetGo {
        player: PlayerId,
    },
    /// An alien hit by an effect turns on the pilot.
    Provoke {
        player: PlayerId,
        alien: EntityId,
    },
    /// A pilot is shot at: his session hears of it.
    Pvp {
        target: EntityId,
    },
    /// The target of a shot (`MapState::aim`).
    Aim {
        player: PlayerId,
        target: EntityId,
        reply: tokio::sync::oneshot::Sender<Option<crate::combat::Aim>>,
    },
    /// A shot that hits (`MapState::strike`): the damage dealt and the shield taken.
    Strike {
        player: PlayerId,
        target: EntityId,
        blow: crate::combat::Blow,
        reply: tokio::sync::oneshot::Sender<(i64, i64)>,
    },
    Stance {
        player: PlayerId,
        stance: Stance,
    },
    Defense {
        player: PlayerId,
        defense: Box<Defense>,
    },
    /// What the session gave back or took: leeches, repair robot, shield refill and formation drain.
    Refill {
        player: PlayerId,
        hp: i64,
        shield: i64,
    },
    Effect {
        player: Option<PlayerId>,
        alien: Option<EntityId>,
        kind: String,
        sec: f64,
        value: Value,
        source: Option<String>,
    },
    /// An alien's position (the Spaceball).
    AlienPos {
        id: EntityId,
        reply: tokio::sync::oneshot::Sender<Option<Pos>>,
    },
    /// Moves an alien (the Spaceball towards a goal) and sends its `MoveCommand` to the observers.
    MoveAlien {
        id: EntityId,
        to: Pos,
        speed: f64,
    },
    /// Stops an alien where it is (`world.stop_npc_motion`).
    StopAlien {
        id: EntityId,
    },
    /// Puts an alien at a position at once (a goal sends the ball back to the middle).
    TeleportAlien {
        id: EntityId,
        pos: Pos,
    },
    /// A box's position (an event box the session grants itself).
    BoxPos {
        hash: String,
        reply: tokio::sync::oneshot::Sender<Option<Pos>>,
    },
    /// Removes one of the player's boxes (an event box handled by the session).
    RemoveBox {
        player: PlayerId,
        hash: String,
    },
}
