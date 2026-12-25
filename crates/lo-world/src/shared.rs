//! Several players on one map (`shared_maps.py`): what each player's client knows of the others, and the messages everyone near sees.

use crate::Pos;
use crate::alien::AlienKind;
use crate::msg::{OutPacket, SessionMsg};
use crate::state::MapState;
use lo_core::{EntityId, PlayerId};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Mutex;

/// The flashlight (`world.FLASHLIGHT`): an effect on the player's own screen.
const FLASHLIGHT: i64 = 62;
/// The spray's asset type (`combat_items.SPRAY_ASSET`).
const SPRAY: i64 = 69;
/// A player's mines and fireworks (their tags); an alien's mine only concerns the ship it was laid for.
const PLAYER_HASH: [&str; 3] = ["M", "F", "pmm"];
/// After the last player left, the map keeps its aliens, boxes and ores this long (`WORLD_CACHE_SEC`).
const KEEP_SEC: f64 = 600.0;

/// The mirrored messages and the fields that hold their ship ids.
const REFLECTED: [(&str, &[&str]); 18] = [
    ("MoveCommand", &["userId"]),
    ("AttackLaserRunCommand", &["attackerId", "targetId"]),
    ("AttackHitCommand", &["attackerId", "victimId"]),
    ("AttackMissedCommand", &["targetUserId"]),
    ("ShipDestroyedCommand", &["destroyedUserId"]),
    ("VisualModifierCommand", &["userId"]),
    ("AttackAbortLaserCommand", &["uid"]),
    ("EmoteActivationCommand", &["userId"]),
    ("LevelUpCommand", &["uid"]),
    (
        "AbilityEffectActivationCommand",
        &["activatorId", "targetIds"],
    ),
    (
        "AbilityEffectDeActivationCommand",
        &["activatorId", "targetIds"],
    ),
    ("AbilityStartCommand", &["activatorId"]),
    ("AbilityStopCommand", &["activatorId", "targetIds"]),
    ("PlayVisualEffectCommand", &["activatorId", "targetIds"]),
    ("CannonAttackCommand", &["attackerId", "attackedId"]),
    ("HellstormAttackCommand", &["attackerId", "targetId"]),
    // no ship in them: the player's own mines and fireworks
    ("AddMineCommand", &[]),
    ("RemoveMineCommand", &[]),
];

/// The old text protocol's visuals -> the places of the ship ids; the second value: every part from there on is an id.
const LEGACY: [(&str, &[usize], Option<usize>); 14] = [
    ("0|v|", &[2, 3], None),
    ("0|n|SMB|", &[3], None),
    ("0|n|ISH|", &[3], None),
    ("0|n|EMP|", &[3], None),
    ("0|n|SD|", &[6], Some(7)),
    ("0|n|A|S|", &[5], None),
    ("0|n|ECI|", &[4], Some(5)),
    ("0|n|fx|", &[5], None),
    ("0|n|BT|", &[3], None),
    ("0|n|NNK|", &[3], None),
    ("0|A|SLA|", &[4], None),
    ("0|A|HL|", &[3, 4], None),
    ("0|n|INV|", &[3], None),
    ("0|n|PMME|", &[3], None),
];

/// The ship ids of a message everyone near sees (a player gets it only when their client knows them all); `None`: not for the others.
pub fn mirrored_ids(name: &str, f: &Value) -> Option<Vec<i64>> {
    let own_tag = |h: &str| PLAYER_HASH.iter().any(|p| h.starts_with(p));
    if name == "AddFireworkBoxCommand" || name == "AddMineCommand" || name == "RemoveMineCommand" {
        return f["hash"].as_str().is_some_and(own_tag).then(Vec::new);
    }
    if name == "AssetCreateCommand" || name == "AssetRemoveCommand" {
        let kind = [&f["type"], &f["assetType"]]
            .into_iter()
            .find(|k| k.is_object())?;
        return (kind["typeValue"].as_i64() == Some(SPRAY)).then(Vec::new);
    }
    if name == "VisualModifierCommand" && f["modifier"].as_i64() == Some(FLASHLIGHT) {
        return None;
    }
    if let Some((_, keys)) = REFLECTED.iter().find(|(n, _)| *n == name) {
        let mut ids = Vec::new();
        for k in *keys {
            match &f[*k] {
                Value::Array(a) => ids.extend(a.iter().map(|v| v.as_i64().unwrap_or(-1))),
                v => ids.push(v.as_i64().unwrap_or(-1)),
            }
        }
        return Some(ids);
    }
    if name != "LegacyModule" {
        return None;
    }
    let text = f["message"].as_str()?;
    let parts: Vec<&str> = text.split('|').collect();
    if text.starts_with("0|n|MIN|") || text.starts_with("0|n|FWG|") {
        return parts[3..].iter().all(|h| own_tag(h)).then(Vec::new);
    }
    let (_, places, rest) = LEGACY.iter().find(|(k, ..)| text.starts_with(k))?;
    places
        .iter()
        .copied()
        .chain(rest.map_or(0..0, |r| r..parts.len()))
        .map(|i| parts.get(i)?.parse().ok())
        .collect()
}

/// A message of a session as the map's packet. The class names are the protocol's: a small, fixed set kept for the whole run.
pub fn packet(name: &str, data: Value) -> OutPacket {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let class = names.get(name).copied().unwrap_or_else(|| {
        let n: &'static str = Box::leak(name.to_string().into_boxed_str());
        names.insert(n);
        n
    });
    OutPacket { class, data }
}

/// What fills a map the first time a player enters it.
#[derive(Default)]
pub struct Population {
    /// `(id, kind, place)`.
    pub aliens: Vec<(EntityId, AlienKind, Pos)>,
    /// `(hash, type, place, end)`.
    pub boxes: Vec<(String, String, Pos, Option<f64>)>,
    /// `(hash, type, loot, place)`.
    pub ores: Vec<(String, i64, String, Pos)>,
    /// `(hash, type, place)`.
    pub mines: Vec<(String, i64, Pos)>,
}

impl MapState {
    /// Fills the map, unless a player is on it or was a short time ago: they share, or find again, the same aliens and boxes.
    pub fn populate(&mut self, new: Population, now: f64) {
        let kept = self.left_at.is_some_and(|t| now - t <= KEEP_SEC);
        if !self.ships.is_empty() || kept {
            return;
        }
        self.clear_population();
        for (id, kind, pos) in new.aliens {
            self.add_alien(id, kind, pos);
        }
        for (hash, tip, pos, end) in new.boxes {
            self.add_box(hash, tip, pos, end);
        }
        for (hash, type_id, loot, pos) in new.ores {
            self.add_ore(hash, type_id, loot, pos, 1);
        }
        for (hash, type_id, pos) in new.mines {
            self.add_mine(hash, type_id, pos);
        }
    }

    /// How a player's ship looks to the others (`Session.appearance`) and whether it is cloaked. A new look rebuilds the ship.
    pub fn set_look(&mut self, player: PlayerId, look: Vec<OutPacket>, hidden: bool, now: f64) {
        let new = (look, hidden);
        if self.looks.get(&player) == Some(&new) {
            return;
        }
        self.looks.insert(player, new);
        let Some(id) = self.ship_id_of(player) else {
            return;
        };
        let gone = OutPacket {
            class: "ShipRemoveCommand",
            data: serde_json::json!({"userId": id.0}),
        };
        for s in self.seen_by(id) {
            self.send_only(s, vec![gone.clone()]);
        }
        self.visible.retain(|(_, b)| *b != id);
        self.refresh_visibility(now);
    }

    pub fn set_next_look(&mut self, player: PlayerId, look: Vec<OutPacket>) {
        if let Some(l) = self.looks.get_mut(&player) {
            l.0 = look;
        }
    }

    /// The players whose client has this ship.
    fn seen_by(&self, id: EntityId) -> Vec<PlayerId> {
        self.visible
            .iter()
            .filter(|(_, b)| *b == id)
            .filter_map(|(a, _)| self.ships.get(a).map(|s| s.player))
            .collect()
    }

    /// Whether a player's client knows this ship: itself, a player or an alien in view, a P.E.T. of one of them; 0: no ship (`World.knows`).
    fn knows(&self, player: PlayerId, uid: i64) -> bool {
        let Some(own) = self.ship_id_of(player) else {
            return false;
        };
        let id = EntityId(uid.max(0) as u64);
        let ship = |s: EntityId| s == own || self.visible.contains(&(own, s));
        uid == 0
            || ship(id)
            || self.alien_visible.contains(&(player, id))
            || self.pets.values().any(|p| p.id == uid && ship(p.owner))
    }

    /// Gives the messages everyone sees to the other players near (`Map.mirror`).
    pub fn mirror(&self, from: &[PlayerId], packets: &[OutPacket]) {
        if self.ships.len() <= from.len() {
            return;
        }
        let shown: Vec<(&OutPacket, Vec<i64>)> = packets
            .iter()
            .filter_map(|p| mirrored_ids(p.class, &p.data).map(|ids| (p, ids)))
            .collect();
        if shown.is_empty() {
            return;
        }
        for s in self.ships.values().filter(|s| !from.contains(&s.player)) {
            let mine: Vec<OutPacket> = shown
                .iter()
                .filter(|(_, ids)| ids.iter().all(|i| self.knows(s.player, *i)))
                .map(|(p, _)| (*p).clone())
                .collect();
            self.send_only(s.player, mine);
        }
    }

    pub fn show_others(&self, player: PlayerId, packets: &[OutPacket]) {
        for s in self.ships.values().filter(|s| s.player != player) {
            self.send_only(s.player, packets.to_vec());
        }
    }

    /// Packets for one player's client alone.
    pub(crate) fn send_only(&self, player: PlayerId, packets: Vec<OutPacket>) {
        if packets.is_empty() {
            return;
        }
        if let Some(ship) = self.ship(player) {
            ship.send(SessionMsg::Packets(packets));
        }
    }
}
