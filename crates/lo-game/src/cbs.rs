//! Clan Battle Stations (`cbs.py`): the asteroids where a clan fits modules and builds its station, the deflector, repairs, boosters, the
//! virtual rival clans, the damage and what a destruction pays, the clan window's page and log. `raid` holds the fights around a station,
//! `window` what the client shows, `bots` what the bots' clans change.
//!
//! The asteroids are in the pilot's save in single player; on a multiplayer server everybody shares those of the server's own player
//! ([`Shared`]), and a fitted module then lies in its slot with its owner.

mod bots;
mod raid;
mod window;

pub use bots::{Yard, stock};
pub use raid::{Foe, RaidAct, Raider, StationShot, Unit, missed};

use crate::bank::Bank;
use crate::bundles::{Msg, Templates};
use crate::cbs_assets::{ASSET_BASE, CbsAssets};
use crate::clan::{Book, book};
use crate::items::ItemData;
use crate::map_links::MapLinks;
use crate::shop::Shop;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_core::{pyjson, pytime};
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// The itemId of the modules.
const ITEM_BASE: i64 = 157_500_000;
/// The ids of the modules in the shared slots.
const SHARED_ITEM: i64 = ITEM_BASE + 1_000_000;
/// + asteroid: the 1 HP Hull left when a leaving member takes theirs.
const HULL_STANDIN: i64 = SHARED_ITEM - 100;
pub const HULL: i64 = 0;
pub const DEFLECTOR: i64 = 1;
pub const SLOTS: i64 = 10;
const I32: i64 = i32::MAX as i64;
/// How long a station of a clan of "All" companies remembers who shot at it.
const AGGRO_SEC: f64 = 60.0;
/// The log keeps this many lines.
const LOG_MAX: usize = 200;

/// `BattleStationErrorCommand.type`.
fn error_code(kind: &str) -> i64 {
    match kind {
        "NO_CLAN" => 1,
        "STATION_ALREADY_BUILDING" => 2,
        "ITEM_HITPOINTS_ZERO" => 3,
        "ITEM_ALREADY_EQUIPPED_IN_ANOTHER_ASTEROID" => 4,
        "CONCURRENT_EQUIP" => 5,
        "REPLACE_RIGHT_MISSING" => 6,
        "ITEM_NOT_OWNED" => 7,
        "OUT_OF_RANGE" => 8,
        "EQUIP_OF_SAME_PLAYER_RUNNING" => 9,
        "SATELLITE_ONLY" => 10,
        "HUB_ONLY" => 11,
        "ITEM_NOT_IN_STATION" => 12,
        "MAX_NUMBER_OF_MODULE_TYPE_EXCEEDED" => 13,
        "DEFLECTOR_NO_RIGHTS" => 14,
        "DEFLECTOR_ALREADY_OFF" => 15,
        "REPAIR_NO_MODULE" => 16,
        "REPAIR_NO_MONEY" => 17,
        "REPAIR_ALREADY_RUNNING" => 18,
        _ => 0,
    }
}

const REQUESTS: [&str; 6] = [
    "EquipModuleRequest",
    "UnequipModuleRequest",
    "BuildStationRequest",
    "DeflectorShieldStatusChangeRequest",
    "EmergencyRepairRequest",
    "HangarShipRepairModuleRequest",
];

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn field(v: &Value, k: &str) -> f64 {
    v.get(k).map_or(0.0, f)
}

fn int(v: &Value, k: &str) -> i64 {
    field(v, k) as i64
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn flag(v: &Value, k: &str) -> bool {
    v.get(k).is_some_and(lo_save::truthy)
}

/// A sum or a difference that stays an integer when both sides are, as in Python.
fn plus(a: &Value, b: f64, whole: bool) -> Value {
    match a.as_i64() {
        Some(n) if whole => json!(n + b as i64),
        _ => json!(f(a) + b),
    }
}

/// `min(top, v)`.
fn at_most(top: i64, v: Value) -> Value {
    if f(&v) >= top as f64 { json!(top) } else { v }
}

/// `level_value`.
fn level_value(row: &Value, level: i64) -> f64 {
    let all = row.as_array().map_or(&[][..], Vec::as_slice);
    let i = level.clamp(0, (all.len() as i64 - 1).max(0));
    all.get(i as usize).map_or(0.0, f)
}

struct Asteroid {
    uid: i64,
    name: String,
    map: i64,
    x: i64,
    y: i64,
}

/// `cbs.json` and the asteroids' places.
pub struct Cbs {
    d: Value,
    asteroids: Vec<Asteroid>,
    settings: Arc<Settings>,
}

/// The asteroids everybody shares, kept in the save of the server's own player.
#[derive(Default)]
pub struct Shared {
    /// `asteroids`, `pending`, `shared_seq`, `unknown_asteroids`, `bot_clans`, `rival_stats_version`.
    d: Value,
    changed: bool,
    /// When the timed work runs next, whichever session does it.
    next: f64,
    /// The bots' clans race for the asteroids (`with_bots`).
    bots: bool,
}

const SHARED_KEYS: [&str; 7] = [
    "asteroids",
    "shared",
    "shared_seq",
    "pending",
    "unknown_asteroids",
    "bot_clans",
    "rival_stats_version",
];

impl Shared {
    /// `embed`: what the server's player built alone becomes everybody's: the modules move into their slots, the stations belong to the clan.
    pub fn take(p: &mut Profile) -> Shared {
        let (me, clan) = (book::pilot_key(p), int(&p.d["pilot"], "clanId"));
        let name = p.d["pilot"]["userName"].clone();
        let Some(own) = p.d.as_object_mut() else {
            return Shared::default();
        };
        let own = own.entry("cbs").or_insert_with(|| json!({}));
        if !flag(own, "shared") {
            let mut mods = own["modules"].as_object().cloned().unwrap_or_default();
            for a in entries_mut(own, "asteroids") {
                if text(a, "owner") == "rival" {
                    continue;
                }
                for y in entries_mut(a, "slots") {
                    let iid = int(y, "iid").to_string();
                    if y.get("module").is_none()
                        && let Some(m) = mods.shift_remove(&iid)
                    {
                        y["module"] = m;
                        y["owner"] = json!(me);
                        y["owner_name"] = name.clone();
                    }
                }
                let used = a["slots"].as_object().is_some_and(|s| !s.is_empty())
                    || matches!(text(a, "state"), "building" | "built");
                if clan != 0 && used && a.get("clan").is_none() {
                    a["clan"] = json!(clan);
                }
            }
            own["modules"] = Value::Object(mods);
            own["shared"] = json!(true);
            p.mark_dirty();
        }
        let own = &p.d["cbs"];
        let kept = SHARED_KEYS
            .iter()
            .filter_map(|k| Some((k.to_string(), own.get(*k)?.clone())));
        let mut d = Value::Object(kept.collect());
        if !d["asteroids"].is_object() {
            d["asteroids"] = json!({});
        }
        Shared {
            d,
            changed: false,
            next: 0.0,
            bots: false,
        }
    }

    /// Whether the save of the server's player is behind.
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// Back into the save of the server's player.
    pub fn put(&mut self, p: &mut Profile) {
        if !std::mem::take(&mut self.changed) {
            return;
        }
        for (k, v) in self.d.as_object().into_iter().flatten() {
            p.d["cbs"][k] = v.clone();
        }
        p.mark_dirty();
    }

    /// The built stations of a clan (`clan.stations`): asteroid ids, in the text order of the save.
    pub fn built_by(&self, clan: i64) -> Vec<String> {
        built(&self.d["asteroids"], |a| int(a, "clan") == clan)
    }
}

/// The built stations that are not a rival's.
pub fn built(asteroids: &Value, own: impl Fn(&Value) -> bool) -> Vec<String> {
    let all = asteroids.as_object().into_iter().flatten();
    let mut out: Vec<_> = all
        .filter(|(_, a)| text(a, "state") == "built" && text(a, "owner") != "rival" && own(a))
        .map(|(id, _)| id.clone())
        .collect();
    out.sort();
    out
}

fn entries_mut<'a>(v: &'a mut Value, k: &str) -> impl Iterator<Item = &'a mut Value> {
    let map = v.get_mut(k).and_then(Value::as_object_mut);
    map.into_iter().flatten().map(|(_, v)| v)
}

/// Where the pilot is.
#[derive(Clone, Copy, Debug, Default)]
pub struct Here {
    pub map: i64,
    pub x: f64,
    pub y: f64,
    pub dead: bool,
    pub target: Option<i64>,
}

/// What this session's client was shown.
#[derive(Default)]
pub struct View {
    /// The asteroid in range.
    pub near: Option<i64>,
    /// The structures on the map: entity, kind.
    shown: Vec<(i64, i64)>,
    next_raid: HashMap<i64, f64>,
    seen: HashMap<i64, (i64, String, i64)>,
    prime: Option<bool>,
    next_shot: HashMap<(i64, i64), f64>,
    /// The login's star map.
    star: Option<Value>,
}

/// What reaches the other pilots.
#[derive(Clone, Debug)]
pub enum Post {
    Say {
        to: String,
        msgs: Vec<Msg>,
    },
    Pay {
        to: String,
        msgs: Vec<Msg>,
        uridium: i64,
        credits: i64,
        reason: &'static str,
    },
    /// The hit on a structure, for whoever has it as a target.
    Hit {
        asset: i64,
        msgs: Vec<Msg>,
    },
}

/// The stations as one pilot deals with them.
pub struct Cx<'a> {
    pub cbs: &'a Cbs,
    pub book: &'a mut Book,
    pub shared: Option<&'a mut Shared>,
    /// This is the server's own player.
    pub host: bool,
    pub p: &'a mut Profile,
    pub view: &'a mut View,
    pub here: Option<Here>,
    pub shop: &'a Shop,
    pub items: &'a ItemData,
    pub links: &'a MapLinks,
    pub bank: &'a Bank,
    /// Everyone on the server (`clan.name`).
    pub people: &'a [String],
    pub now: f64,
    /// Seconds between two shots of an alien (`npc_attack_interval_sec`).
    pub attack_interval: f64,
    pub rng: &'a mut Random,
    pub log: &'a dyn Fn(&str),
    pub posts: Vec<Post>,
}

impl Cbs {
    pub fn load(
        data: &GameData,
        assets: &CbsAssets,
        templates: &Templates,
        links: &MapLinks,
        settings: Arc<Settings>,
    ) -> Result<Cbs, String> {
        let d = data.raw("cbs.json").map_err(|e| format!("cbs.json: {e}"))?;
        let mut asteroids = Vec::new();
        for a in d["asteroids"].as_array().into_iter().flatten() {
            let (uid, map) = (int(a, "uid"), int(a, "map"));
            let (x, y) = assets.place(templates, links, uid).unwrap_or_default();
            asteroids.push(Asteroid {
                uid,
                name: text(a, "name").to_string(),
                map,
                x,
                y,
            });
        }
        Ok(Cbs {
            d,
            asteroids,
            settings,
        })
    }

    pub fn handles(name: &str) -> bool {
        REQUESTS.contains(&name)
    }

    /// Whether the map has asteroids.
    pub fn any_on(&self, map: i64) -> bool {
        self.on(map).next().is_some()
    }

    /// The asteroid of a map structure, for `MapAssetActivationRequest`.
    pub fn asteroid_of(&self, asset: i64) -> Option<i64> {
        let aid = (asset - ASSET_BASE).div_euclid(100);
        self.row(aid).map(|a| a.uid)
    }

    fn row(&self, aid: i64) -> Option<&Asteroid> {
        self.asteroids.iter().find(|a| a.uid == aid)
    }

    fn on(&self, map: i64) -> impl Iterator<Item = &Asteroid> {
        self.asteroids.iter().filter(move |a| a.map == map)
    }

    fn name(&self, aid: i64) -> &str {
        self.row(aid).map_or("", |a| a.name.as_str())
    }

    pub fn module(&self, loot: &str) -> Option<&Value> {
        self.d["modules"].get(loot)
    }

    fn md(&self, loot: &str) -> &Value {
        &self.d["modules"][loot]
    }

    pub fn range(&self) -> f64 {
        f(&self.d["range"])
    }

    /// `position` of an asteroid, `satellite_pos` of a slot around it.
    pub fn place(&self, aid: i64, slot: i64) -> (f64, f64) {
        let Some(a) = self.row(aid) else {
            return (0.0, 0.0);
        };
        let (x, y) = (a.x as f64, a.y as f64);
        if slot <= DEFLECTOR {
            return (x, y);
        }
        let pi = std::f64::consts::PI;
        let turn = (slot - 2) as f64 * pi / 4.0 + pi / 8.0;
        (
            (x + turn.cos() * 447.0).trunc(),
            (y + turn.sin() * 330.0).trunc(),
        )
    }

    /// The structure's asteroid and slot, when it can be a target.
    pub fn asset_slot(&self, uid: i64) -> Option<(i64, i64)> {
        let aid = (uid - ASSET_BASE).div_euclid(100);
        let slot = (uid - ASSET_BASE).rem_euclid(100);
        (self.row(aid).is_some() && slot < SLOTS && slot != DEFLECTOR).then_some((aid, slot))
    }

    fn prime_hours(&self) -> [f64; 2] {
        let hour = |i: usize| {
            let t = self.d["prime_time"][i].as_str().unwrap_or("");
            let h = t.split(':').next().and_then(|h| h.parse().ok());
            h.unwrap_or([18.0, 21.0][i])
        };
        [hour(0), hour(1)]
    }

    pub fn prime_time(&self, now: f64) -> bool {
        use chrono::Timelike;
        let Some(t) = pytime::from_timestamp(now) else {
            return false;
        };
        let [a, b] = self.prime_hours();
        let h = t.hour() as f64 + t.minute() as f64 / 60.0;
        a <= h && h < b
    }

    /// `hp_sync`: the panel's HP multiplier changed, the module's values follow.
    fn sync(&self, m: &mut Value) {
        let k = f(&self.settings.get("cbs_hp"));
        let old = m.get("cbs").map_or(1.0, f);
        if k == old || old == 0.0 {
            return;
        }
        let r = k / old;
        for key in ["maximum", "hp", "shield"] {
            if let Some(v) = m.get(key) {
                m[key] = json!(((f(v) * r) as i64).min(I32));
            }
        }
        m["cbs"] = json!(k);
    }

    /// `mx`: a module's full hull and shield.
    pub fn full(&self, m: &Value) -> (i64, i64) {
        let own = int(m, "maximum");
        let hp = if own != 0 {
            own
        } else {
            let base = level_value(&self.md(text(m, "loot"))["hp"], int(m, "level"));
            ((base * f(&self.settings.get("cbs_hp"))) as i64).min(I32)
        };
        (hp, self.shield_of(hp))
    }

    fn shield_of(&self, hp: i64) -> i64 {
        ((hp as f64 * f(&self.d["shield_ratio"])) as i64).min(I32)
    }

    fn damage(&self, md: &Value, level: i64) -> f64 {
        level_value(&md["damage"], level) * f(&self.settings.get("cbs_damage"))
    }

    /// `repair_cost`: the uridium for a full repair in the hangar.
    pub fn repair_cost(&self, m: &Value) -> i64 {
        let full = self.full(m).0;
        if field(m, "hp") >= full as f64 {
            return 0;
        }
        let c = &self.d["repair_cost"];
        int(c, "min_value").max(((full as f64 - field(m, "hp")) * f(&c["per_hp_U"])) as i64)
    }

    /// The modules nobody fitted: id and record, in the order of their ids (`shop.module_items`).
    pub fn spare(&self, p: &Profile) -> Vec<(i64, Value)> {
        let own = &p.d["cbs"];
        let mut fitted = Vec::new();
        for a in own["asteroids"].as_object().into_iter().flatten() {
            let slots = a.1["slots"].as_object().into_iter().flatten();
            fitted.extend(slots.map(|(_, y)| int(y, "iid")));
        }
        let all = own["modules"].as_object().into_iter().flatten();
        let mut out: Vec<(i64, Value)> = all
            .filter_map(|(i, m)| Some((i.parse().ok()?, m.clone())))
            .filter(|(i, m)| !fitted.contains(i) && self.module(text(m, "loot")).is_some())
            .collect();
        out.sort_by_key(|(i, _)| *i);
        out
    }

    /// `upgrades.set_level` of a module: hull and shield to the new level's maximum.
    pub fn upgrade(&self, m: &mut Value, level: i64) {
        m["level"] = json!(level);
        let (hp, shield) = self.full(m);
        m["hp"] = json!(hp);
        m["shield"] = json!(shield);
    }

    /// `absorb`: the modules that came as a reward become records of their own.
    pub fn absorb(&self, p: &mut Profile) {
        let store = p.d.get("other_items").and_then(Value::as_object);
        let loots: Vec<(String, i64)> = store
            .into_iter()
            .flatten()
            .filter(|(l, _)| self.module(l).is_some())
            .map(|(l, n)| (l.clone(), f(n) as i64))
            .collect();
        const PARTS: [&str; 5] = ["modules", "asteroids", "daily", "stats", "order"];
        let whole = PARTS.iter().all(|k| p.d["cbs"].get(*k).is_some());
        if loots.is_empty() && whole {
            return;
        }
        if !p.d["cbs"].is_object() {
            p.d["cbs"] = json!({});
        }
        let d = &mut p.d["cbs"];
        for (k, v) in [
            ("modules", json!({})),
            ("asteroids", json!({})),
            ("daily", json!([])),
            ("stats", json!({})),
            ("order", json!(0)),
        ] {
            if d.get(k).is_none() {
                d[k] = v;
            }
        }
        for (loot, n) in loots {
            if let Some(o) = p.d["other_items"].as_object_mut() {
                o.shift_remove(&loot);
            }
            let hp = level_value(&self.md(&loot)["hp"], 0) as i64;
            for _ in 0..n {
                let d = &mut p.d["cbs"];
                let order = int(d, "order") + 1;
                d["order"] = json!(order);
                d["modules"][(ITEM_BASE + order).to_string()] =
                    json!({"loot": loot, "level": 0, "hp": hp, "shield": self.shield_of(hp)});
            }
            p.mark_dirty();
        }
    }

    /// `migrate_rival_stats`: a rival station from before the published values keeps its share of damage.
    fn migrate(&self, d: &mut Value) -> bool {
        const VERSION: i64 = 1;
        if int(d, "rival_stats_version") == VERSION {
            return false;
        }
        let ratio = f(&self.d["shield_ratio"]);
        for a in entries_mut(d, "asteroids") {
            if text(a, "owner") != "rival" || text(a, "state") != "built" {
                continue;
            }
            let mut changed = false;
            for row in entries_mut(a, "slots") {
                if row.get("iid").is_some() || row.get("module").is_some() {
                    continue;
                }
                let Some(md) = self.module(text(row, "loot")) else {
                    continue;
                };
                let (old, hp, shield) = (
                    field(row, "maximum"),
                    field(row, "hp"),
                    field(row, "shield"),
                );
                let full = (level_value(&md["hp"], int(row, "level"))
                    * f(&self.d["rival"]["hp_multiplier"])) as i64;
                if old <= 0.0 || full <= 0 {
                    continue;
                }
                let old_shield = (old * ratio).trunc();
                let part = |v: f64, of: f64| (v / of).clamp(0.0, 1.0);
                let new_shield = (full as f64 * ratio).trunc();
                row["maximum"] = json!(full);
                row["hp"] = json!((full as f64 * part(hp, old)) as i64);
                row["shield"] = json!(if hp > 0.0 && old_shield > 0.0 {
                    (new_shield * part(shield, old_shield)) as i64
                } else {
                    0
                });
                if let Some(o) = row.as_object_mut() {
                    o.shift_remove("cbs");
                }
                changed = true;
            }
            if changed {
                a["version"] = json!(int(a, "version") + 1);
            }
        }
        d["rival_stats_version"] = json!(VERSION);
        true
    }
}

impl Cx<'_> {
    /// The records in order before anything reads them (`st`, `asteroids`).
    pub fn prepare(&mut self) {
        let cbs = self.cbs;
        cbs.absorb(self.p);
        let me = self.me();
        if let Some(h) = self.shared.as_deref_mut() {
            let back = h.d.get_mut("pending").and_then(Value::as_object_mut);
            if let Some(Value::Object(back)) = back.and_then(|m| m.shift_remove(&me)) {
                for (iid, m) in back {
                    self.p.d["cbs"]["modules"][iid] = m;
                }
                h.changed = true;
                self.p.mark_dirty();
            }
        }
        if self.shared.is_some() && !self.host {
            self.bring();
        }
        let d = match self.shared.as_deref_mut() {
            Some(h) => &mut h.d,
            None => &mut self.p.d["cbs"],
        };
        let mut changed = cbs.migrate(d);
        // records of asteroids the data does not know stay aside
        let store = d["asteroids"].as_object_mut();
        let bad: Vec<String> = store
            .iter()
            .flat_map(|s| s.keys())
            .filter(|k| !k.parse().is_ok_and(|id| cbs.row(id).is_some()))
            .cloned()
            .collect();
        for k in &bad {
            let gone = d["asteroids"]
                .as_object_mut()
                .and_then(|s| s.shift_remove(k));
            if d.get("unknown_asteroids").is_none() {
                d["unknown_asteroids"] = json!({});
            }
            d["unknown_asteroids"][k] = gone.unwrap_or_default();
            changed = true;
        }
        if !bad.is_empty() {
            (self.log)(&format!(
                "   CBS: asteroid records not in the data put aside: {}",
                bad.join(", ")
            ));
        }
        if changed {
            self.mark();
        }
    }

    /// `bring`: what an extra player built alone moves onto the shared asteroids that are free.
    fn bring(&mut self) {
        let own = self.p.d["cbs"]["asteroids"].as_object();
        let built: Vec<String> = own
            .into_iter()
            .flatten()
            .filter(|(_, a)| {
                let used = a["slots"].as_object().is_some_and(|s| !s.is_empty());
                text(a, "owner") != "rival"
                    && (used || matches!(text(a, "state"), "building" | "built"))
            })
            .map(|(k, _)| k.clone())
            .collect();
        if built.is_empty() {
            return;
        }
        let Some(clan) = self.clan().map(|k| int(k, "id")) else {
            return;
        };
        let (me, name) = (self.me(), self.p.d["pilot"]["userName"].clone());
        let Some(h) = self.shared.as_deref_mut() else {
            return;
        };
        for aid in built {
            let own = &mut self.p.d["cbs"];
            let taken = own["asteroids"]
                .as_object_mut()
                .and_then(|s| s.shift_remove(&aid));
            let mut a = taken.unwrap_or_default();
            let there = h.d["asteroids"].get(&aid).cloned().unwrap_or(json!({}));
            let used = there["slots"].as_object().is_some_and(|s| !s.is_empty());
            if used || !matches!(text(&there, "state"), "" | "vacant") {
                (self.log)(&format!(
                    "   CBS: {aid} taken in the shared record, modules of the {me} station go to the inventory"
                ));
                continue;
            }
            let mut slots = Map::new();
            for (s, y) in a["slots"].as_object().into_iter().flatten() {
                let mods = own["modules"].as_object_mut();
                let Some(m) = mods.and_then(|m| m.shift_remove(&int(y, "iid").to_string())) else {
                    continue;
                };
                let seq = int(&h.d, "shared_seq") + 1;
                h.d["shared_seq"] = json!(seq);
                let mut y = y.clone();
                y["iid"] = json!(SHARED_ITEM + seq);
                y["module"] = m;
                y["owner"] = json!(me);
                y["owner_name"] = name.clone();
                slots.insert(s.clone(), y);
            }
            if let Some(o) = a.as_object_mut() {
                o.shift_remove("rival");
                o.shift_remove("rival_progress");
            }
            a["slots"] = Value::Object(slots);
            a["clan"] = json!(clan);
            a["version"] = json!(int(&there, "version") + 1);
            h.d["asteroids"][&aid] = a;
            (self.log)(&format!(
                "   CBS: {aid} station in the shared record ({me})"
            ));
        }
        h.changed = true;
        self.p.mark_dirty();
    }

    fn me(&self) -> String {
        book::pilot_key(self.p)
    }

    fn mark(&mut self) {
        self.p.mark_dirty();
        if let Some(h) = self.shared.as_deref_mut() {
            h.changed = true;
        }
    }

    /// The asteroid still carries a station.
    pub fn stands(&mut self, aid: i64) -> bool {
        text(self.ast(aid), "state") == "built"
    }

    fn records(&self) -> &Value {
        match &self.shared {
            Some(h) => &h.d["asteroids"],
            None => &self.p.d["cbs"]["asteroids"],
        }
    }

    fn records_mut(&mut self) -> &mut Value {
        match self.shared.as_deref_mut() {
            Some(h) => &mut h.d["asteroids"],
            None => &mut self.p.d["cbs"]["asteroids"],
        }
    }

    fn ids(&self) -> Vec<i64> {
        let all = self.records().as_object().into_iter().flatten();
        all.filter_map(|(k, _)| k.parse().ok()).collect()
    }

    /// `ast`: the asteroid's record, complete.
    fn ast(&mut self, aid: i64) -> &mut Value {
        let (now, cbs) = (self.now, self.cbs);
        let all = self.records_mut();
        let key = aid.to_string();
        if !all[&key].is_object() {
            all[&key] = json!({});
        }
        let a = &mut all[&key];
        for (k, v) in [
            ("state", json!("vacant")),
            ("slots", json!({})),
            (
                "deflector",
                json!({"on": false, "sec": 0.0, "closed_until": 0.0, "last": now}),
            ),
        ] {
            if a.get(k).is_none() {
                a[k] = v;
            }
        }
        for y in entries_mut(a, "slots") {
            let m = if y.get("module").is_some_and(lo_save::truthy) {
                &mut y["module"]
            } else if y.get("loot").is_some() {
                y
            } else {
                continue;
            };
            if cbs.module(text(m, "loot")).is_some() {
                cbs.sync(m);
            }
        }
        a
    }

    fn get(&mut self, aid: i64) -> Value {
        self.ast(aid).clone()
    }

    fn bump(&mut self, aid: i64) {
        let a = self.ast(aid);
        a["version"] = json!(int(a, "version") + 1);
    }

    /// The module of a slot, wherever its record is (`module`; the rival's is the slot itself).
    fn fitted(&self, a: &Value, slot: i64) -> Option<Value> {
        let y = a["slots"].get(slot.to_string())?;
        if text(a, "owner") == "rival" {
            return Some(y.clone());
        }
        let own = &self.p.d["cbs"]["modules"];
        let m = own.get(int(y, "iid").to_string());
        let mut m = m.or_else(|| y.get("module"))?.clone();
        self.cbs.sync(&mut m);
        Some(m)
    }

    fn put_fitted(&mut self, aid: i64, slot: i64, m: Value) {
        let a = self.ast(aid);
        let rival = text(a, "owner") == "rival";
        let Some(y) = a["slots"].get_mut(slot.to_string()) else {
            return;
        };
        if rival {
            *y = m;
            return;
        }
        let iid = int(y, "iid").to_string();
        if y.get("module").is_some() {
            y["module"] = m;
        } else if let Some(own) = self.p.d["cbs"]["modules"].get_mut(&iid) {
            *own = m;
        }
    }

    fn slots(a: &Value) -> Vec<(i64, Value)> {
        let all = a["slots"].as_object().into_iter().flatten();
        all.filter_map(|(s, y)| Some((s.parse().ok()?, y.clone())))
            .collect()
    }

    // ---- clans

    fn clan(&self) -> Option<&Value> {
        if self.shared.is_some() {
            self.book.of(self.p)
        } else {
            self.p.d.get("clan").filter(|k| lo_save::truthy(k))
        }
    }

    fn clan_name(&self) -> String {
        self.clan().map_or("", |k| text(k, "name")).to_string()
    }

    fn company(&self) -> i64 {
        int(&self.p.d["pilot"], "factionId")
    }

    fn faction(&self) -> i64 {
        let k = self.clan().map_or(0, |k| int(k, "company"));
        if k != 0 { k } else { self.company() }
    }

    /// `mine`: the station (or the asteroid being built) is the clan's; in single player all but the rival's are.
    pub(crate) fn mine(&self, a: &Value) -> bool {
        if text(a, "owner") == "rival" {
            return false;
        }
        if self.shared.is_none() {
            return true;
        }
        let owner = a.get("clan").map(f);
        self.clan()
            .is_some_and(|k| owner.is_none_or(|c| c as i64 == int(k, "id")))
    }

    fn st_clan(&self, a: &Value) -> Option<&Value> {
        if self.shared.is_none() {
            return self.clan();
        }
        self.book.get(int(a, "clan"))
    }

    fn st_name(&self, a: &Value) -> String {
        self.st_clan(a).map_or("", |k| text(k, "name")).to_string()
    }

    fn st_faction(&self, a: &Value) -> i64 {
        let k = self.st_clan(a).map_or(0, |k| int(k, "company"));
        match k {
            0 if self.shared.is_none() => self.company(),
            k => k,
        }
    }

    fn relation(&self, a: &Value) -> i64 {
        self.clan().map_or(0, |k| {
            self.book.relation(int(k, "id"), int(a, "clan"), self.now)
        })
    }

    fn at_war(&self, a: &Value) -> bool {
        text(a, "owner") == "rival" || self.relation(a) == 3
    }

    /// `attack_denied`: why the pilot may not shoot at the station.
    fn attack_denied(&self, a: &Value) -> Option<&'static str> {
        if self.mine(a) {
            return Some("msg_station_not_atackable");
        }
        let fac = self.st_faction(a);
        let same = fac != 0 && fac == self.company();
        (same && !self.at_war(a)).then_some("msg_station_not_attackable_company_affiliation")
    }

    /// `shoots_at`: the station takes the pilot for an enemy.
    fn shoots_at(&self, a: &Value) -> bool {
        if self.attack_denied(a).is_some() {
            return false;
        }
        if self.st_faction(a) != 0 || self.at_war(a) {
            return true;
        }
        let me = self.p.user_id().unwrap_or(0).to_string();
        let last = a.get("aggro").map_or(0.0, |g| field(g, &me));
        self.now - last < AGGRO_SEC
    }

    /// The relation shown.
    fn diplomacy(&self, a: &Value) -> i64 {
        if text(a, "owner") == "rival" {
            3
        } else if self.mine(a) {
            0
        } else {
            self.relation(a)
        }
    }

    fn right(&self, right: &str) -> bool {
        self.shared.is_none() || self.book.right(self.p, right)
    }

    /// `give_back`: a shared slot's module goes to its owner, at once or when they next look.
    fn give_back(&mut self, y: &Value) {
        let Some(m) = y.get("module").filter(|m| lo_save::truthy(m)) else {
            return;
        };
        if flag(y, "placeholder") {
            return;
        }
        let (owner, iid) = (text(y, "owner"), int(y, "iid").to_string());
        if owner == self.me() {
            self.p.d["cbs"]["modules"][iid] = m.clone();
            self.p.mark_dirty();
            return;
        }
        if let Some(h) = self.shared.as_deref_mut() {
            for k in ["pending", owner] {
                let at = if k == "pending" {
                    &mut h.d
                } else {
                    &mut h.d["pending"]
                };
                if !at[k].is_object() {
                    at[k] = json!({});
                }
            }
            h.d["pending"][owner][iid] = m.clone();
            h.changed = true;
        }
    }

    /// `tell`: an announcement for the station's clan; alone, for this pilot.
    fn tell(&mut self, a: &Value, msgs: Vec<Msg>) -> Vec<Msg> {
        if self.shared.is_none() || msgs.is_empty() {
            return msgs;
        }
        let Some(k) = self.book.get(int(a, "clan")) else {
            return msgs;
        };
        let to = self.people.iter().filter(|n| book::is_member(k, n));
        let posts = to.map(|n| Post::Say {
            to: n.clone(),
            msgs: msgs.clone(),
        });
        self.posts.extend(posts);
        Vec::new()
    }

    fn stm(&self, key: &str, args: &[(&str, String)]) -> Msg {
        let args: String = args.iter().map(|(k, v)| format!("|%{k}%|{v}")).collect();
        let (n, m) = self.items.legacy(&format!("0|A|STM|{key}{args}"));
        (n.to_string(), m)
    }

    fn map_name(&self, aid: i64) -> String {
        self.links
            .name(self.cbs.row(aid).map_or(0, |a| a.map))
            .to_string()
    }

    fn on_map(&self, aid: i64) -> bool {
        let map = self.cbs.row(aid).map(|a| a.map);
        self.here.is_some_and(|h| Some(h.map) == map)
    }

    fn error(kind: &str) -> Vec<Msg> {
        vec![(
            "BattleStationErrorCommand".into(),
            json!({"type": error_code(kind)}),
        )]
    }

    // ---- the log and the counts

    /// The clan's record holds the shared stations' log and counts, the save the own ones.
    fn ledger(
        &mut self,
        clan: Option<i64>,
        key: &str,
        own: &str,
        empty: Value,
    ) -> Option<&mut Value> {
        if self.shared.is_none() {
            return Some(&mut self.p.d["cbs"][own]);
        }
        let id = clan.or_else(|| self.clan().map(|k| int(k, "id")))?;
        let k = self.book.get_mut(id)?;
        if k.get(key).is_none() {
            k[key] = empty;
        }
        Some(&mut k[key])
    }

    fn note(&mut self, aid: i64, kind: &str, values: Value) {
        let mut values = values.as_object().cloned().unwrap_or_default();
        let mut own = |k: &str, or: Value| values.shift_remove(k).unwrap_or(or);
        let mut e = json!({
            "type": kind, "date": book::stamp(self.now), "stationId": aid, "stationName": self.cbs.name(aid),
            "mapName": self.map_name(aid), "userName": own("userName", json!("")),
            "opponentClanName": own("opponentClanName", json!("")), "buildSeconds": own("buildSeconds", json!(0)),
        });
        let detail = Value::Object(values);
        e["values"] = json!(if lo_save::truthy(&detail) {
            pyjson::dumps(&detail)
        } else {
            "{}".into()
        });
        let a = self.get(aid);
        let clan = (text(&a, "owner") != "rival" && int(&a, "clan") != 0).then(|| int(&a, "clan"));
        if let Some(Value::Array(log)) = self.ledger(clan, "cbs_log", "daily", json!([])) {
            log.insert(0, e);
            log.truncate(LOG_MAX);
        }
        self.mark();
        if self.shared.is_some() {
            self.book.save();
        }
    }

    fn slot_shown(slot: i64) -> i64 {
        if slot > DEFLECTOR { slot } else { -1 }
    }

    // ---- requests

    fn in_range(&self, aid: i64) -> bool {
        let (x, y) = self.cbs.place(aid, HULL);
        self.on_map(aid)
            && self
                .here
                .is_some_and(|h| (x - h.x).hypot(y - h.y) <= self.cbs.range() + 100.0)
    }

    /// A click on the asteroid (`MapAssetActivationRequest`).
    pub fn clicked(&mut self, aid: i64) -> Vec<Msg> {
        if self.in_range(aid) {
            self.ui_msgs(aid)
        } else {
            Vec::new()
        }
    }

    pub fn handle(&mut self, name: &str, m: &Value) -> Vec<Msg> {
        if name == "HangarShipRepairModuleRequest" {
            return self.hangar_repair(int(m, "itemId"));
        }
        let aid = int(m, "battleStationId");
        if self.cbs.row(aid).is_none() {
            return Self::error("UNSPECIFIED");
        }
        if self.clan().is_none() {
            return Self::error("NO_CLAN");
        }
        if !self.in_range(aid) {
            return Self::error("OUT_OF_RANGE");
        }
        let a = self.get(aid);
        if name != "EquipModuleRequest" && !self.mine(&a) {
            return Self::error("CONCURRENT_EQUIP");
        }
        let out = match name {
            "EquipModuleRequest" => {
                self.equip(aid, int(m, "itemId"), int(m, "slotId"), flag(m, "replace"))
            }
            "UnequipModuleRequest" => self.unequip(aid, int(m, "itemId")),
            "BuildStationRequest" => self.build(aid, int(m, "buildTimeInMinutes")),
            "DeflectorShieldStatusChangeRequest" => self.deflector_off(aid, int(m, "minutes")),
            _ => self.emergency(aid, int(m, "slotId")),
        };
        if out
            .first()
            .is_some_and(|m| m.0 != "BattleStationErrorCommand")
        {
            self.bump(aid);
            self.saw(aid);
        }
        out
    }

    /// This client is up to date with the asteroid.
    fn saw(&mut self, aid: i64) {
        let a = self.get(aid);
        let key = self.seen_key(&a);
        self.view.seen.insert(aid, key);
    }

    fn equip(&mut self, aid: i64, iid: i64, slot: i64, replace: bool) -> Vec<Msg> {
        let (now, cbs, me) = (self.now, self.cbs, self.me());
        let a = self.get(aid);
        if text(&a, "owner") == "rival" || !self.mine(&a) {
            return Self::error("CONCURRENT_EQUIP");
        }
        if text(&a, "state") == "building" {
            return Self::error("STATION_ALREADY_BUILDING");
        }
        let Some(m) = self.p.d["cbs"]["modules"].get(iid.to_string()).cloned() else {
            return Self::error("ITEM_NOT_OWNED");
        };
        if self.is_fitted(iid) {
            return Self::error("ITEM_ALREADY_EQUIPPED_IN_ANOTHER_ASTEROID");
        }
        if field(&m, "hp") <= 0.0 {
            return Self::error("ITEM_HITPOINTS_ZERO");
        }
        let all = self.records().as_object().into_iter().flatten();
        let mut slots = all.flat_map(|(_, b)| b["slots"].as_object().into_iter().flatten());
        if slots.any(|(_, y)| {
            field(y, "install_end") > now && y.get("owner").is_none_or(|o| *o == json!(me))
        }) {
            return Self::error("EQUIP_OF_SAME_PLAYER_RUNNING");
        }
        let loot = text(&m, "loot").to_string();
        let md = cbs.md(&loot);
        if !(0..SLOTS).contains(&slot) {
            return Self::error("UNSPECIFIED");
        }
        let center = flag(md, "center");
        if slot <= DEFLECTOR && (!center || (slot == HULL) != (int(md, "type") == 2)) {
            return Self::error(if center { "SATELLITE_ONLY" } else { "HUB_ONLY" });
        }
        if slot > DEFLECTOR && center {
            return Self::error("SATELLITE_ONLY");
        }
        let same = Self::slots(&a)
            .iter()
            .filter(|(s, _)| {
                *s != slot
                    && self
                        .fitted(&a, *s)
                        .is_some_and(|m| text(&m, "loot") == loot)
            })
            .count();
        if same as i64 >= int(md, "max_count") {
            return Self::error("MAX_NUMBER_OF_MODULE_TYPE_EXCEEDED");
        }
        let key = slot.to_string();
        let old = a["slots"].get(&key).cloned();
        if old.is_some() && !replace {
            return Self::error("CONCURRENT_EQUIP");
        }
        if old.is_some() && !self.right("battle_station_replace_module") {
            return Self::error("REPLACE_RIGHT_MISSING");
        }
        let built = text(&a, "state") == "built";
        let secs = if self.cbs.settings.switch("cbs_instant") {
            0
        } else {
            int(&cbs.d, if built { "swap_sec" } else { "install_sec" })
        };
        let old_loot = old.as_ref().and_then(|_| self.fitted(&a, slot));
        let old_loot = old_loot.map_or(String::new(), |m| text(&m, "loot").to_string());
        let mut y = json!({"iid": iid, "install_end": now + secs as f64, "install_sec": secs});
        let clan = self.clan().map(|k| k["id"].clone());
        if let Some(h) = self.shared.as_deref_mut() {
            let seq = int(&h.d, "shared_seq") + 1;
            h.d["shared_seq"] = json!(seq);
            y["iid"] = json!(SHARED_ITEM + seq);
            y["module"] = m.clone();
            y["owner"] = json!(me);
            y["owner_name"] = self.p.d["pilot"]["userName"].clone();
            if let Some(mods) = self.p.d["cbs"]["modules"].as_object_mut() {
                mods.shift_remove(&iid.to_string());
            }
            self.ast(aid)["clan"] = clan.unwrap_or_default();
        }
        if let Some(old) = &old {
            self.give_back(old);
        }
        self.ast(aid)["slots"][&key] = y;
        self.mark();
        if old.is_some() {
            self.note(
                aid,
                "MODULE_REPLACED",
                json!({"oldModuleType": old_loot, "oldModuleLevel": 0, "newModuleType": loot,
                       "newModuleLevel": m["level"], "slot": Self::slot_shown(slot)}),
            );
        }
        (self.log)(&format!(
            "   CBS: {} {loot} slot {slot} ({secs} s)",
            cbs.name(aid)
        ));
        let vacant = text(&a, "state") == "vacant";
        let mut msgs = vec![self.state_msg(aid, vacant), self.available_msg()];
        if !vacant {
            msgs.extend(self.refresh_assets(aid));
        }
        msgs
    }

    /// `where`: the module is in a slot somewhere.
    fn is_fitted(&self, iid: i64) -> bool {
        let has = |all: &Value| {
            let all = all.as_object().into_iter().flatten();
            all.flat_map(|(_, a)| a["slots"].as_object().into_iter().flatten())
                .any(|(_, y)| int(y, "iid") == iid)
        };
        has(self.records()) || (!self.host && has(&self.p.d["cbs"]["asteroids"]))
    }

    fn unequip(&mut self, aid: i64, iid: i64) -> Vec<Msg> {
        let a = self.get(aid);
        if text(&a, "state") == "building" {
            return Self::error("STATION_ALREADY_BUILDING");
        }
        let hit = Self::slots(&a)
            .into_iter()
            .find(|(_, y)| int(y, "iid") == iid);
        let Some((slot, y)) = hit else {
            return Self::error("ITEM_NOT_IN_STATION");
        };
        let foreign = y.get("owner").is_some_and(|o| *o != json!(self.me()));
        if foreign && !self.right("battle_station_replace_module") {
            return Self::error("REPLACE_RIGHT_MISSING");
        }
        let abort = (field(&y, "install_end") > self.now)
            .then(|| self.stm("msg_station_module_install_aborted", &[]));
        let m = self.fitted(&a, slot).unwrap_or_default();
        let r = self.ast(aid);
        if let Some(s) = r["slots"].as_object_mut() {
            s.shift_remove(&slot.to_string());
        }
        let empty = r["slots"].as_object().is_none_or(Map::is_empty);
        if empty
            && text(r, "state") == "vacant"
            && let Some(r) = r.as_object_mut()
        {
            r.shift_remove("clan");
        }
        self.mark();
        self.give_back(&y);
        self.note(
            aid,
            "MODULE_REMOVED",
            json!({"moduleType": text(&m, "loot"), "moduleLevel": int(&m, "level"), "slot": Self::slot_shown(slot)}),
        );
        let mut msgs;
        if text(&a, "state") == "built" && slot == HULL {
            self.destroy(aid, "hull removed");
            msgs = vec![self.building_ui(aid), self.available_msg()];
            msgs.extend(self.refresh_assets(aid));
        } else {
            let vacant = text(&a, "state") == "vacant";
            msgs = vec![self.state_msg(aid, vacant), self.available_msg()];
            if !vacant {
                msgs.extend(self.refresh_assets(aid));
            }
        }
        msgs.extend(abort);
        msgs
    }

    fn build(&mut self, aid: i64, minutes: i64) -> Vec<Msg> {
        let now = self.now;
        let a = self.get(aid);
        if text(&a, "state") != "vacant" || self.own_progress(&a) < 1.0 {
            return Self::error("STATION_ALREADY_BUILDING");
        }
        if !self.right("battle_station_build") {
            return Self::error("UNSPECIFIED");
        }
        let k = &self.cbs.d["build_min"];
        let (low, high) = (f(&k[0]) as i64, f(&k[1]) as i64);
        let minutes = if minutes == 0 { low } else { minutes }.min(high).max(low);
        let instant = self.cbs.settings.switch("cbs_instant");
        let clan = self
            .shared
            .is_some()
            .then(|| self.clan().map(|k| k["id"].clone()));
        let r = self.ast(aid);
        r["state"] = json!("building");
        r["build_end"] = json!(if instant {
            now
        } else {
            now + (minutes * 60) as f64
        });
        r["build_sec"] = json!(minutes * 60);
        r["owner"] = json!("player");
        if let Some(Some(clan)) = clan {
            r["clan"] = clan;
        }
        let mut race = None;
        if let Some(r) = r.as_object_mut() {
            for k in ["rival", "rival_progress"] {
                r.shift_remove(k);
            }
            race = r.shift_remove("race");
        }
        self.mark();
        // the bots' clans that raced for it keep their modules
        for (clan, r) in race.iter().filter_map(Value::as_object).flatten() {
            bots::refund(self.book, clan, &r["modules"]);
        }
        self.note(aid, "BUILD_START", json!({"buildSeconds": minutes * 60}));
        (self.log)(&format!(
            "   CBS: {} being built ({minutes} min)",
            self.cbs.name(aid)
        ));
        vec![
            self.building_state(aid),
            (
                "VisualModifierCommand".into(),
                Self::construction_modifier(aid),
            ),
        ]
    }

    fn finish_build(&mut self, aid: i64) -> Vec<Msg> {
        let now = self.now;
        let charge = f(&self.cbs.d["on_build_deflector_min"]) * 60.0;
        let r = self.ast(aid);
        r["state"] = json!("built");
        r["founded"] = json!(now);
        r["deflector"] = json!({"on": true, "sec": charge, "closed_until": 0.0, "last": now});
        let clan = r.get("clan").cloned();
        let all = self.records().as_object().into_iter().flatten();
        let count = all
            .filter(|(_, b)| {
                text(b, "state") == "built"
                    && text(b, "owner") != "rival"
                    && b.get("clan").cloned() == clan
            })
            .count() as i64;
        let id = clan.as_ref().map_or(0, |c| f(c) as i64);
        if let Some(s) = self.ledger(Some(id), "cbs_stats", "stats", json!({})) {
            s["all"] = json!(int(s, "all") + 1);
            s["max_count"] = json!(int(s, "max_count").max(count));
        }
        self.bump(aid);
        self.mark();
        self.note(aid, "BUILD_FINISHED", json!({}));
        (self.log)(&format!("   CBS: {} built", self.cbs.name(aid)));
        let a = self.get(aid);
        let done = self.stm(
            "msg_station_accomplished",
            &[
                ("STATION", self.cbs.name(aid).to_string()),
                ("CLAN", self.st_name(&a)),
                ("MAP", self.map_name(aid)),
            ],
        );
        let mut msgs = self.tell(&a, vec![done]);
        msgs.extend(self.starmap_msgs());
        if self.on_map(aid) {
            msgs.extend(self.refresh_assets(aid));
            if self.view.near == Some(aid) {
                msgs.push(self.management_ui(aid));
            }
        }
        msgs
    }

    // ---- the deflector

    fn deflector_rate(&self, a: &Value, at: f64) -> f64 {
        let r = &self.cbs.d["deflector_speed"];
        let base = f(&r[if self.cbs.prime_time(at) {
            "prime_time"
        } else {
            "normal"
        }]);
        let m = self.fitted(a, DEFLECTOR);
        let level = m
            .filter(|m| text(m, "loot") == "module_defm-1")
            .map_or(0, |m| int(&m, "level").clamp(0, 15));
        base * (100 + level) as f64 / 100.0
    }

    /// `deflector_charge`: what came back between two moments, prime time by prime time.
    fn deflector_charge(&self, a: &Value, mut start: f64, end: f64) -> f64 {
        let mut total = 0.0;
        while start < end {
            let Some(day) = pytime::from_timestamp(start) else {
                break;
            };
            let day = day.date();
            let mut stop = end;
            let midnight = day.succ_opt().and_then(|d| d.and_hms_opt(0, 0, 0));
            let hours = self
                .cbs
                .prime_hours()
                .map(|h| day.and_hms_opt(h as u32, 0, 0));
            for t in hours.into_iter().chain([midnight]).flatten() {
                let t = pytime::timestamp(t);
                if t > start {
                    stop = stop.min(t);
                }
            }
            total += (stop - start) * self.deflector_rate(a, start) / 60.0;
            start = stop;
        }
        total
    }

    fn deflector_tick(&mut self, aid: i64) -> Vec<Msg> {
        let (now, cbs) = (self.now, self.cbs);
        let a = self.get(aid);
        let df = &a["deflector"];
        let mut on = flag(df, "on");
        let mut sec = field(df, "sec");
        let mut closed = df.get("closed_until").cloned().unwrap_or(json!(0));
        let mut cursor = df.get("last").map_or(now, f).min(now);
        let (mut changed, mut exhausted) = (false, false);
        let mut notes = Vec::new();
        loop {
            if on {
                let elapsed = sec.max(0.0).min(now - cursor);
                sec = (sec - elapsed).max(0.0);
                cursor += elapsed;
                if sec > 0.0 {
                    break;
                }
                on = false;
                closed = json!(cursor + f(&cbs.d["deflector_end_off_min"]) * 60.0);
                (changed, exhausted) = (true, true);
                notes.push("DEFLECTOR_OFF");
            } else {
                let deadline = f(&closed);
                let mut stop = now.min(cursor.max(deadline));
                if stop == cursor && sec <= 0.0 {
                    stop = now;
                }
                let more = self.deflector_charge(&a, cursor, stop);
                sec = f(&cbs.d["deflector_max_sec"]).min(sec + more);
                cursor = stop;
                if cursor < deadline || sec <= 0.0 {
                    break;
                }
                on = true;
                changed = true;
                notes.push("DEFLECTOR_ON");
            }
            if cursor >= now {
                break;
            }
        }
        let df = &mut self.ast(aid)["deflector"];
        df["on"] = json!(on);
        df["sec"] = json!(sec);
        df["closed_until"] = closed;
        df["last"] = json!(now);
        for n in notes {
            self.bump(aid);
            self.note(aid, n, json!({}));
        }
        self.mark();
        let mut msgs = if changed {
            self.near_status(aid)
        } else {
            Vec::new()
        };
        if exhausted && !on {
            let down = Shop::screen(&format!(
                "The deflector shield of your Battle Station at {} is down!",
                cbs.name(aid)
            ));
            msgs.extend(self.tell(&a, vec![down]));
        }
        msgs
    }

    fn near_status(&mut self, aid: i64) -> Vec<Msg> {
        let mut msgs = self.deflector_visuals(aid);
        let a = self.get(aid);
        if self.view.near == Some(aid) && self.mine(&a) {
            msgs.extend([self.state_msg(aid, false), self.management_ui(aid)]);
        }
        msgs
    }

    fn deflector_off(&mut self, aid: i64, minutes: i64) -> Vec<Msg> {
        let now = self.now;
        if text(self.ast(aid), "state") != "built" {
            return Self::error("UNSPECIFIED");
        }
        if !self.right("battle_station_deflector") {
            return Self::error("DEFLECTOR_NO_RIGHTS");
        }
        let mut msgs = self.deflector_tick(aid);
        if !flag(&self.ast(aid)["deflector"], "on") {
            msgs.extend(Self::error("DEFLECTOR_ALREADY_OFF"));
            return msgs;
        }
        let k = &self.cbs.d["deflector_min"];
        let (low, high) = (f(&k[0]) as i64, f(&k[1]) as i64);
        let minutes = if minutes == 0 { low } else { minutes }.min(high).max(low);
        let df = &mut self.ast(aid)["deflector"];
        df["on"] = json!(false);
        df["closed_until"] = json!(now + (minutes * 60) as f64);
        df["last"] = json!(now);
        self.bump(aid);
        self.mark();
        let user = self.p.d["pilot"]["userName"].clone();
        self.note(aid, "DEFLECTOR_OFF", json!({"userName": user}));
        (self.log)(&format!(
            "   CBS: {} deflector off for {minutes} min",
            self.cbs.name(aid)
        ));
        msgs.extend(self.deflector_visuals(aid));
        msgs.extend([self.state_msg(aid, false), self.management_ui(aid)]);
        msgs
    }

    // ---- repairs

    fn emergency(&mut self, aid: i64, slot: i64) -> Vec<Msg> {
        let now = self.now;
        let a = self.get(aid);
        let m = self.fitted(&a, slot).filter(|m| field(m, "hp") > 0.0);
        let Some(m) = m else {
            return Self::error("REPAIR_NO_MODULE");
        };
        let key = slot.to_string();
        if field(&a["slots"][&key], "repair_end") > now {
            return Self::error("REPAIR_ALREADY_RUNNING");
        }
        let e = &self.cbs.d["emergency_repair"];
        let cost = int(e, "charge");
        if int(&self.p.d["pilot"], "uridium") < cost {
            return Self::error("REPAIR_NO_MONEY");
        }
        self.spend(cost, "battlestation_emergency_repair");
        let end = now + f(&e["duration_sec"]);
        let r = self.ast(aid);
        r["slots"][&key]["repair_end"] = json!(end);
        if let Some(s) = r.get_mut("shares").and_then(Value::as_object_mut) {
            s.shift_remove(&key);
        }
        self.mark();
        self.note(
            aid,
            "EMERGENCY_REPAIR",
            json!({"moduleType": m["loot"], "moduleLevel": m["level"], "slot": Self::slot_shown(slot)}),
        );
        let station = self.cbs.name(aid).to_string();
        let mut msgs = vec![
            self.state_msg(aid, false),
            self.stm("msg_emergency_repair_started", &[("STATION", station)]),
        ];
        msgs.extend(self.shop.money_msgs(self.items, self.p));
        msgs
    }

    fn spend(&mut self, uridium: i64, reason: &str) {
        crate::ranks::gain_currency(self.p, "uridium", -uridium, Some(reason), "");
    }

    fn repair_tick(&mut self, aid: i64) -> Vec<Msg> {
        let (now, cbs) = (self.now, self.cbs);
        let a = self.get(aid);
        let mut bay = 0.0;
        for (s, y) in Self::slots(&a) {
            if let Some(m) = self.fitted(&a, s).filter(|m| field(m, "hp") > 0.0) {
                let row = &cbs.md(text(&m, "loot"))["repair_sec"];
                if lo_save::truthy(row) && field(&y, "install_end") <= now {
                    bay = level_value(row, int(&m, "level"));
                }
            }
        }
        let quiet = now - field(&a, "last_damage");
        let slow = &cbs.d["passive_repair"];
        let mut changed = Vec::new();
        for (s, y) in Self::slots(&a) {
            let Some(mut m) = self.fitted(&a, s).filter(|m| field(m, "hp") > 0.0) else {
                continue;
            };
            let (full, shield) = cbs.full(&m);
            let mut heal = 0.0;
            if field(&y, "repair_end") > now {
                heal += f(&cbs.d["emergency_repair"]["hp_sec"]);
            }
            if bay != 0.0 {
                heal += bay;
            } else if quiet > f(&slow["delay_sec"]) {
                heal += f(&slow["hp_sec"]);
            }
            let before = (m["hp"].clone(), m["shield"].clone());
            m["hp"] = at_most(full, plus(&m["hp"], heal, heal.fract() == 0.0));
            if quiet > 10.0 {
                m["shield"] = at_most(shield, plus(&m["shield"], shield as f64 * 0.02, false));
            }
            if f(&before.0) != field(&m, "hp") || f(&before.1) != field(&m, "shield") {
                changed.push(s);
            }
            self.put_fitted(aid, s, m);
        }
        if changed.is_empty() || !self.on_map(aid) || now as i64 % 5 != 0 {
            return Vec::new();
        }
        changed
            .iter()
            .filter_map(|s| self.info_cmd(aid, *s))
            .collect()
    }

    fn hangar_repair(&mut self, iid: i64) -> Vec<Msg> {
        let Some(m) = self.p.d["cbs"]["modules"].get(iid.to_string()).cloned() else {
            return Vec::new();
        };
        let (full, shield) = self.cbs.full(&m);
        let answer = |error: Value, hp: i64, ok: i64| {
            (
                "HangarShipRepairModuleCommand".to_string(),
                json!({"errorMessage": error, "itemId": iid, "currentHitPoints": hp, "maxHitPoints": full, "resultId": ok}),
            )
        };
        let hp = int(&m, "hp");
        if self.is_fitted(iid) {
            let e = self.shop.stack_msg("eqt_error_playerMayNotRepair");
            return vec![answer(e, hp, 0)];
        }
        let cost = self.cbs.repair_cost(&m);
        if hp >= full || int(&self.p.d["pilot"], "uridium") < cost {
            return vec![answer(self.shop.stack_msg("empty"), hp, 0)];
        }
        self.spend(cost, "repair_module");
        let own = &mut self.p.d["cbs"]["modules"][iid.to_string()];
        own["hp"] = json!(full);
        own["shield"] = json!(shield);
        self.p.mark_dirty();
        (self.log)(&format!(
            "   CBS: module repaired {} ({cost} U)",
            text(&m, "loot")
        ));
        let mut msgs = vec![answer(Value::Null, full, 1)];
        msgs.extend(self.shop.money_msgs(self.items, self.p));
        msgs
    }

    // ---- boosters and trade

    /// `booster_pct`: from 1% to the maximum over 20 hours.
    fn booster_pct(&self, a: &Value, kind: &str) -> f64 {
        if text(a, "state") != "built" {
            return 0.0;
        }
        for (s, y) in Self::slots(a) {
            let Some(m) = self.fitted(a, s) else { continue };
            let md = self.cbs.md(text(&m, "loot"));
            let since = field(&y, "install_end");
            if text(md, "booster") != kind || since > self.now || field(&m, "hp") <= 0.0 {
                continue;
            }
            let b = &self.cbs.d["booster"];
            let top = level_value(&md["booster_percent"], int(&m, "level"));
            let t = (self.now - since.max(field(a, "founded"))) / (f(&b["growth_hours"]) * 3600.0);
            let start = f(&b["start"]);
            return top.min(start + (top - start) * t.clamp(0.0, 1.0));
        }
        0.0
    }

    /// `mods`: experience and honor everywhere, damage on the station's map.
    pub fn mods(&mut self) -> Vec<(String, f64)> {
        let Some(id) = self.clan().map(|k| int(k, "id")) else {
            return Vec::new();
        };
        if int(&self.p.d["pilot"], "clanId") == 0 {
            return Vec::new();
        }
        let here = int(&self.p.d["position"], "mapId");
        let cap = f(&self.cbs.d["booster"]["cap"]);
        let (mut honor, mut ep, mut damage) = (0.0f64, 0.0f64, 0.0f64);
        for aid in self.ids() {
            let a = &self.records()[aid.to_string()];
            let owner = a.get("clan").map(|c| f(c) as i64);
            if text(a, "state") != "built" || !self.mine(a) || owner.is_some_and(|c| c != id) {
                continue;
            }
            honor = cap.min(honor + self.booster_pct(a, "honor") / 100.0);
            ep = cap.min(ep + self.booster_pct(a, "ep") / 100.0);
            if self.cbs.row(aid).is_some_and(|r| r.map == here) {
                damage = damage.max(self.booster_pct(a, "damage") / 100.0);
            }
        }
        let all = [
            ("honor", honor),
            ("ep", ep),
            ("laser", damage),
            ("rocket", damage),
        ];
        all.into_iter()
            .filter(|(_, v)| *v != 0.0)
            .map(|(k, v)| (k.to_string(), v))
            .collect()
    }

    /// `trade_mult`: ores sell for more in range of the clan's own station.
    pub fn trade_mult(&mut self) -> Option<f64> {
        let a = self.view.near.map(|aid| self.get(aid))?;
        (text(&a, "state") == "built" && self.mine(&a)).then(|| f(&self.cbs.d["ore_multiplier"]))
    }

    /// `docking_station`: the own or an allied station around this place: x, y, radius.
    pub fn docking(&mut self, map: i64, x: f64, y: f64) -> Option<(f64, f64, f64)> {
        let id = self.clan().map(|k| int(k, "id")).filter(|id| *id != 0)?;
        let cbs = self.cbs;
        for r in cbs.on(map) {
            let a = self.get(r.uid);
            if text(&a, "state") != "built" || text(&a, "owner") == "rival" {
                continue;
            }
            let alone = self.shared.is_none();
            let owner = match int(&a, "clan") {
                0 if alone => id,
                c => c,
            };
            let ally = if alone {
                let list = self.clan().and_then(|k| k["diplomacy"].as_array());
                let row = list.into_iter().flatten().find(|d| int(d, "clan") == owner);
                row.is_some_and(|d| int(d, "type") == 1)
            } else {
                self.book.relation(id, owner, self.now) == 1
            };
            let (sx, sy) = (r.x as f64, r.y as f64);
            if (owner == id || ally) && (x - sx).hypot(y - sy) <= cbs.range() {
                return Some((sx, sy, cbs.range()));
            }
        }
        None
    }

    // ---- damage

    /// `damage_module` -> messages and the shield it took.
    pub(crate) fn damage_module(
        &mut self,
        aid: i64,
        slot: i64,
        dmg: i64,
        by: &str,
        kind: Impact,
        dealer: Option<&str>,
    ) -> (Vec<Msg>, i64) {
        let a = self.get(aid);
        let Some(mut m) = self.fitted(&a, slot).filter(|m| field(m, "hp") > 0.0) else {
            return Default::default();
        };
        let shield = field(&m, "shield");
        let mut dmg = dmg.max(0) as f64;
        if kind == Impact::Shield {
            dmg = dmg.min(shield);
        }
        let absorbed = match kind {
            Impact::Shield => dmg,
            Impact::Hull => 0.0,
            Impact::Both => shield.min((dmg * 0.8).trunc()),
        };
        let before = field(&m, "hp");
        let whole = |v: f64| v.fract() == 0.0;
        m["shield"] = plus(&m["shield"], -absorbed, whole(absorbed));
        let left = plus(&m["hp"], -(dmg - absorbed), whole(dmg - absorbed));
        m["hp"] = if f(&left) <= 0.0 { json!(0) } else { left };
        let dealt = absorbed + before - field(&m, "hp");
        self.put_fitted(aid, slot, m.clone());
        let now = self.now;
        let r = self.ast(aid);
        r["last_damage"] = json!(now);
        if let Some(who) = dealer {
            let key = slot.to_string();
            if !r["shares"].is_object() {
                r["shares"] = json!({});
            }
            if !r["shares"][&key].is_object() {
                r["shares"][&key] = json!({});
            }
            let old = r["shares"][&key].get(who).cloned().unwrap_or(json!(0));
            r["shares"][&key][who] = plus(&old, dealt, whole(dealt));
        }
        self.mark();
        let mut msgs: Vec<Msg> = self.info_cmd(aid, slot).into_iter().collect();
        if field(&m, "hp") <= 0.0 {
            msgs.extend(self.module_destroyed(aid, slot, by));
        }
        (msgs, absorbed as i64)
    }

    fn module_destroyed(&mut self, aid: i64, slot: i64, by: &str) -> Vec<Msg> {
        let cbs = self.cbs;
        let a = self.get(aid);
        let m = self.fitted(&a, slot).unwrap_or_default();
        let level = int(&m, "level");
        let mut msgs = Vec::new();
        self.note(
            aid,
            "MODULE_DESTROYED",
            json!({"moduleType": m["loot"], "moduleLevel": m["level"], "slot": Self::slot_shown(slot),
                   "opponentClanName": by}),
        );
        let md = cbs.md(text(&m, "loot"));
        let code = text(md, "code").to_string();
        let station = cbs.name(aid).to_string();
        let payees = self.payees(&a, slot);
        if !payees.is_empty() {
            let r = &cbs.d["demolish_reward"];
            let base = r["base"]
                .get(text(md, "weapon"))
                .unwrap_or(&r["base"]["other"]);
            let u = f(base) as i64 + int(r, "per_level") * level;
            let u = self
                .cbs
                .settings
                .amount("uridium", u, Some("mod"), self.rng);
            for (who, part) in payees {
                let n = ((u as f64 * part).round_ties_even() as i64).max(1);
                let text = self.stm(
                    "msg_station_satellite_destruction_reward",
                    &[
                        ("AMOUNT", n.to_string()),
                        ("MODULE", code.clone()),
                        ("LEVEL", (level + 1).to_string()),
                        ("STATION", station.clone()),
                    ],
                );
                msgs.extend(self.pay(who, vec![text], "battlestation_destroy_module", n, 0));
            }
        }
        if text(&a, "owner") != "rival" && self.here.is_some() {
            let lost = self.stm(
                "msg_station_module_destroyed",
                &[
                    ("STATION", station),
                    ("MAP", self.map_name(aid)),
                    ("MODULE", code),
                    ("LEVEL", (level + 1).to_string()),
                ],
            );
            msgs.extend(self.tell(&a, vec![lost]));
        }
        self.bump(aid);
        if slot == HULL {
            msgs.extend(self.destroy(aid, by));
            return msgs;
        }
        if let Some(s) = self
            .ast(aid)
            .get_mut("shares")
            .and_then(Value::as_object_mut)
        {
            s.shift_remove(&slot.to_string());
        }
        if self.here.is_some() {
            msgs.extend(self.refresh_assets(aid));
            self.saw(aid);
        }
        msgs
    }

    /// `payees`: who is paid for an enemy's module or hub, by the damage each dealt.
    fn payees(&self, a: &Value, slot: i64) -> Vec<(String, f64)> {
        if self.mine(a) {
            return Vec::new();
        }
        let shares = a.get("shares").and_then(|s| s.get(slot.to_string()));
        let mut dealt: Vec<(String, f64)> = shares
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(n, v)| (n.clone(), f(v)))
            .filter(|(_, v)| *v > 0.0)
            .collect();
        // a bots' station whose shares were reset: whoever shot last
        let last = text(a, "owner") == "bot"
            && self.now - field(a, "last_player") < 30.0
            && text(a, "last_attacker") == text(&self.p.d["pilot"], "userName");
        if dealt.is_empty() && (text(a, "owner") == "rival" || last) {
            dealt.push((self.me(), 1.0));
        }
        let total: f64 = dealt.iter().map(|d| d.1).sum();
        dealt.sort_by(|a, b| a.0.cmp(&b.0));
        dealt.into_iter().map(|(n, v)| (n, v / total)).collect()
    }

    fn pay(
        &mut self,
        to: String,
        msgs: Vec<Msg>,
        reason: &'static str,
        uridium: i64,
        credits: i64,
    ) -> Vec<Msg> {
        if to == self.me() {
            let credits = credits - self.book.tax(self.p, credits, reason);
            for (field, n) in [("credits", credits), ("uridium", uridium)] {
                let have = int(&self.p.d["pilot"], field);
                self.p.d["pilot"][field] = json!(have + n);
                crate::ranks::money(self.p, field, n, reason, "", 0, None);
            }
            if uridium > 0 {
                self.bank.accrue(self.p, uridium, Some(reason));
            }
            let earned = json!({"ep": 0, "honor": 0, "credits": credits, "uridium": uridium});
            self.p.ach("gain", earned);
            self.p.mark_dirty();
            let mut msgs = msgs;
            msgs.extend(self.shop.money_msgs(self.items, self.p));
            return msgs;
        }
        self.posts.push(Post::Pay {
            to,
            msgs,
            uridium,
            credits,
            reason,
        });
        Vec::new()
    }

    /// `destroy`: the station fell, its modules go back destroyed and the asteroid is empty.
    pub fn destroy(&mut self, aid: i64, by: &str) -> Vec<Msg> {
        let (now, cbs) = (self.now, self.cbs);
        let a = self.get(aid);
        let rival = text(&a, "owner") == "rival";
        let (station, map) = (cbs.name(aid).to_string(), self.map_name(aid));
        let mut msgs = Vec::new();
        let payees = if by == "clan disbanded" {
            Vec::new()
        } else {
            self.payees(&a, HULL)
        };
        if !payees.is_empty() {
            let r = &cbs.d["demolish_reward"]["center"];
            let uridium = int(r, "uridium");
            let uridium = self
                .cbs
                .settings
                .amount("uridium", uridium, Some("mod"), self.rng);
            let credits = int(r, "credits");
            let credits = self
                .cbs
                .settings
                .amount("credits", credits, Some("mod"), self.rng);
            let loser = if rival {
                text(&a, "rival").to_string()
            } else {
                self.st_name(&a)
            };
            for (who, part) in payees {
                let share = |n: i64| (n as f64 * part).round_ties_even() as i64;
                let (u, c) = (share(uridium).max(1), share(credits));
                let said = vec![
                    self.stm(
                        "msg_station_hub_destruction_reward",
                        &[("AMOUNT", u.to_string()), ("STATION", station.clone())],
                    ),
                    self.stm(
                        "msg_station_destroyed_by_clan",
                        &[
                            ("DESTROYER", self.clan_name()),
                            ("LOSER", loser.clone()),
                            ("STATION", station.clone()),
                            ("MAP", map.clone()),
                        ],
                    ),
                ];
                msgs.extend(self.pay(who, said, "battlestation_destroy_station", u, c));
            }
        }
        if !rival {
            for (s, mut y) in Self::slots(&a) {
                if let Some(mut m) = self.fitted(&a, s) {
                    m["hp"] = json!(0);
                    m["shield"] = json!(0);
                    if y.get("module").is_some() {
                        y["module"] = m.clone();
                    }
                    self.put_fitted(aid, s, m);
                }
                self.give_back(&y);
            }
            let stood = (now - a.get("founded").map_or(now, f)) as i64;
            if let Some(s) = self.ledger(Some(int(&a, "clan")), "cbs_stats", "stats", json!({})) {
                s["demolished"] = json!(int(s, "demolished") + 1);
                s["longest_sec"] = json!(int(s, "longest_sec").max(stood));
            }
            let gone = self.stm(
                "msg_station_destroyed",
                &[
                    ("LOSER", self.st_name(&a)),
                    ("STATION", station.clone()),
                    ("MAP", map),
                ],
            );
            msgs.extend(self.tell(&a, vec![gone]));
        }
        self.note(aid, "DESTROYED", json!({"opponentClanName": by}));
        let who = if by.is_empty() { "player" } else { by };
        (self.log)(&format!("   CBS: station {station} destroyed ({who})"));
        self.records_mut()[aid.to_string()] = json!({
            "state": "vacant", "slots": {}, "rival_round": int(&a, "rival_round") + i64::from(rival),
            "version": int(&a, "version") + 1,
        });
        self.mark();
        self.ast(aid);
        msgs.extend(self.starmap_msgs());
        if self.here.is_some() {
            msgs.extend(self.refresh_assets(aid));
        }
        self.saw(aid);
        if self.view.near == Some(aid) && !rival {
            msgs.extend([self.building_ui(aid), self.available_msg()]);
        }
        msgs
    }

    // ---- the clan's members

    fn clan_asteroids(&self, clan: i64) -> Vec<i64> {
        let mut ids = self.ids();
        ids.retain(|aid| {
            let a = &self.records()[aid.to_string()];
            let used = a["slots"].as_object().is_some_and(|s| !s.is_empty())
                || matches!(text(a, "state"), "building" | "built");
            text(a, "owner") != "rival" && used && (self.shared.is_none() || int(a, "clan") == clan)
        });
        ids
    }

    /// `member_left`: the modules of who left go back; a station without its Hull stands on with 1 HP.
    pub fn member_left(&mut self, clan: i64, who: &str) {
        let me = self.me();
        for aid in self.clan_asteroids(clan) {
            let a = self.get(aid);
            for (s, y) in Self::slots(&a) {
                if y.get("owner")
                    .map_or(me.as_str(), |o| o.as_str().unwrap_or(""))
                    != who
                {
                    continue;
                }
                let r = self.ast(aid);
                if let Some(slots) = r["slots"].as_object_mut() {
                    slots.shift_remove(&s.to_string());
                }
                if text(&a, "state") == "built" && s == HULL {
                    r["slots"][s.to_string()] = json!({"iid": HULL_STANDIN + aid, "placeholder": true, "owner": null,
                        "module": {"loot": "module_hulm-1", "level": 0, "hp": 1, "shield": 0, "maximum": 1}});
                }
                self.bump(aid);
                self.mark();
                self.give_back(&y);
                self.note(aid, "MODULE_REMOVED", json!({"slot": Self::slot_shown(s)}));
            }
            let r = self.ast(aid);
            if text(r, "state") == "vacant"
                && r["slots"].as_object().is_none_or(Map::is_empty)
                && let Some(r) = r.as_object_mut()
            {
                r.shift_remove("clan");
            }
        }
    }

    /// `clan_disbanded`: before the clan's record goes, its stations are destroyed.
    pub fn clan_disbanded(&mut self, clan: i64) -> Vec<Msg> {
        let mut msgs = Vec::new();
        for aid in self.clan_asteroids(clan) {
            msgs.extend(self.destroy(aid, "clan disbanded"));
        }
        msgs
    }
}

/// What part of a module a hit reaches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Impact {
    Both,
    Shield,
    Hull,
}
