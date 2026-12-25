//! The map world (OpenOrbit's `world.py`), first part: aliens, bonus boxes and ores are placed on the map, shown and
//! removed by view distance, the aliens wander, the player's ship follows `MoveRequest`.
//!
//! Not ported yet: combat, rewards, collecting boxes and ores, portals, the station's objects, the P.E.T., the
//! abilities and the timed systems that run from the world loop. OpenOrbit draws from an unseeded `random`: the places
//! differ from one run to the next on both servers.

use crate::event_calendar::EventCalendar;
use crate::map_links::{self, MapLinks};
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::f64::consts::PI;

type Msg = (String, Value);

fn module(name: &str, mut f: Map<String, Value>) -> Value {
    f.insert("_".into(), json!(name));
    Value::Object(f)
}

/// Linear movement (`Mover`).
#[derive(Clone, Debug)]
pub struct Mover {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub t0: f64,
    pub t1: f64,
}

impl Mover {
    pub fn new(x: f64, y: f64) -> Mover {
        Mover {
            x0: x,
            y0: y,
            x1: x,
            y1: y,
            t0: 0.0,
            t1: 0.0,
        }
    }

    pub fn pos(&self, now: f64) -> (f64, f64) {
        if now >= self.t1 || self.t1 <= self.t0 {
            return (self.x1, self.y1);
        }
        let f = (now - self.t0) / (self.t1 - self.t0);
        (
            self.x0 + (self.x1 - self.x0) * f,
            self.y0 + (self.y1 - self.y0) * f,
        )
    }
}

/// An alien (`NPC`).
#[derive(Clone)]
pub struct Npc {
    pub id: i64,
    pub tip: String,
    pub d: Value,
    pub model: Value,
    pub mover: Mover,
    pub alive: bool,
    ghost: Option<bool>,
}

/// A box or an ore on the map.
#[derive(Clone, Debug)]
pub struct Item {
    pub tip: Value,
    pub x: i64,
    pub y: i64,
    pub end_time: Option<f64>,
    pub ore: bool,
}

/// The world's data (`npc.json`, the ores of `items.json`).
pub struct WorldData {
    pub cfg: Value,
    pub ores: Value,
    pub ghost_visual: Value,
    /// `alien_abilities.json`'s `skills` (npc_id -> behaviour) and `low_hp` (the map aliens' low-HP flight).
    pub abilities: Value,
    pub low_hp: Value,
    /// `alien_abilities.json`'s `capsule_types` (hp, shield, damage).
    pub capsule_types: Vec<String>,
}

impl WorldData {
    /// `passive_follow` for a type: (distance, nearby, spread), `None` for an aggressive or excluded one.
    pub fn follow(&self, tip: &str, aggressive: bool) -> Option<(f64, f64, f64)> {
        let t = &self.cfg["combat"]["passive_follow"];
        let out = t["exclude"].as_array().into_iter().flatten();
        let excluded = out.filter_map(Value::as_str).any(|h| tip.starts_with(h));
        if aggressive || excluded {
            return None;
        }
        let f = |k: &str| t[k].as_f64();
        Some((f("distance")?, f("nearby")?, f("spread")?))
    }

    /// The abilities of a type (`alien_abilities.json` by the client `npc_id`).
    pub fn ability_for(&self, d: &Value) -> Value {
        let of_id = d
            .get("npc_id")
            .and_then(Value::as_i64)
            .and_then(|id| self.abilities.get(id.to_string()))
            .cloned()
            .unwrap_or(Value::Null);
        // the type's own come first; a null turns one off
        let Some(own) = d.get("behavior").and_then(Value::as_object) else {
            return of_id;
        };
        let mut all = of_id.as_object().cloned().unwrap_or_default();
        all.extend(own.clone());
        all.retain(|_, v| !v.is_null());
        Value::Object(all)
    }

    pub fn load(data: &GameData) -> Result<WorldData, String> {
        let mut cfg = data
            .load("npc.json")
            .map_err(|e| format!("npc.json: {e}"))?;
        let gates = data
            .raw("event_gates.json")
            .map_err(|e| format!("event_gates.json: {e}"))?;
        if let Some(types) = cfg["types"].as_object_mut() {
            crate::labyrinth::register(&gates, types);
            crate::gates::Gates::load(data)?.register(types);
            crate::event_portals::EventPortals::load(data)?.register(types);
            crate::experiment::Experiment::load(data)?.register(types);
            crate::arena::Arena::load(data)?.register(types);
            crate::mimesis::Mimesis::load(data)?.register(types);
            crate::vortex::Vortex::load(data)?.register(types);
            crate::world_boss::WorldBoss::load(data)?.register(types);
            crate::apotheosis::Apotheosis::load(data)?.register(types);
        }
        let items = data
            .load("items.json")
            .map_err(|e| format!("items.json: {e}"))?;
        let abilities = data.raw("alien_abilities.json").unwrap_or_default();
        Ok(WorldData {
            cfg,
            ores: items["ores"].clone(),
            ghost_visual: items["combat_items"]["ghost"]["visual"].clone(),
            abilities: abilities.get("skills").cloned().unwrap_or(Value::Null),
            low_hp: abilities.get("low_hp").cloned().unwrap_or(Value::Null),
            capsule_types: abilities
                .get("capsule_types")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        })
    }
}

/// What the world needs from the game.
pub struct Ctx<'a> {
    pub data: &'a WorldData,
    pub links: &'a MapLinks,
    pub cal: &'a EventCalendar,
    pub settings: &'a Settings,
    /// The keyed loot boxes (`loot.py`): which kinds spawn on the map today.
    pub loot: &'a crate::loot::Loot,
    /// `items.json`'s tip of the mine field's mine (`MINE['type']`).
    pub mine_type: i64,
}

/// The `ShipCreateCommand` fields of a dynamically spawned alien (Infiltration's commandos), without its moving
/// `x`/`y`; `cloaked` is the hidden commando's look.
pub fn create_template(c: &Ctx, tip: &str, id: i64, cloaked: bool) -> Option<Value> {
    let d = c.data.cfg["types"].get(tip)?;
    let model = d.get("model").cloned().unwrap_or_else(|| json!(tip));
    Some(json!({
        "userId": id, "typeId": model, "expansionStage": d.get("spread").cloned().unwrap_or(json!(1)),
        "clanTag": "", "userName": d["name"], "x": 0, "y": 0, "factionId": 0, "clanId": 0,
        "dailyRank": 0, "warnBox": false, "clanDiplomacy": {"type": 0, "_": "ClanRelationModule"},
        "galaxyGatesDone": 0, "useSystemFont": false, "npc": true, "cloaked": cloaked,
        "motherShipId": 0, "positionIndex": 0, "designSet": "", "modifier": [],
        "minimapStrategyModule": {"minimapStrategy": 0, "_": "MinimapStrategyModule"}, "specialNpcType": "",
    }))
}

/// `docked`: at the map's station (or, with `portal_hangar`, the first station) or in a safe zone. A pure function:
/// the session can answer it from the profile's position, without owning the world.
pub fn in_station(
    station: Option<&Value>,
    faction: Option<i64>,
    map_id: i64,
    layout: &crate::map_layout::MapLayout,
    settings: &Settings,
    x: f64,
    y: f64,
) -> bool {
    let near = |s: &Value| {
        let dx = x - s["posX"].as_f64().unwrap_or(0.0);
        let dy = y - s["posY"].as_f64().unwrap_or(0.0);
        dx.hypot(dy) <= s["peaceRadius"].as_f64().unwrap_or(0.0)
    };
    let home = station.filter(|s| s["type"].as_i64() == faction);
    if settings.switch("portal_hangar") {
        station.is_some_and(near) || layout.in_safe(map_id, x, y, 0.0)
    } else {
        home.is_some_and(near) || layout.in_safe(map_id, x, y, 0.0)
    }
}

/// `ore_prices`: base + honor / divisor, capped.
pub fn ore_prices(
    items: &crate::items::ItemData,
    settings: &Settings,
    honor: i64,
) -> BTreeMap<i64, i64> {
    let k = settings.multiplier("ore_price", None);
    let rows = items.e["ores"]["prices"].as_object().into_iter().flatten();
    rows.filter_map(|(t, row)| {
        let at = |i: usize| row.get(i).and_then(Value::as_f64).unwrap_or(0.0);
        let (base, div, cap) = (at(0), at(1), at(2));
        let more = if div != 0.0 {
            (honor as f64 / div).floor()
        } else {
            0.0
        };
        let v = (base + more).min(cap);
        let v = if k == 1.0 {
            v
        } else {
            (v * k).round_ties_even().clamp(0.0, f64::from(i32::MAX))
        };
        Some((t.parse().ok()?, v as i64))
    })
    .collect()
}

/// `ore_desc`: a sale in the account history.
pub fn ore_desc(t: i64) -> String {
    const NAMES: [&str; 9] = [
        "PROMETIUM",
        "ENDURIUM",
        "TERBIUM",
        "XENOMIT",
        "PROMETID",
        "DURANIUM",
        "PROMERIUM",
        "SEPROM",
        "PALLADIUM",
    ];
    let name = usize::try_from(t).ok().and_then(|i| NAMES.get(i));
    name.map_or_else(|| format!("sellOre_{t}"), |n| format!("sellOre_{n}"))
}

/// `trade_info`: the trade window (`OreTradeInfoCommand`).
pub fn trade_info(prices: &BTreeMap<i64, i64>, kind: i64, palladium: i64, charges: i64) -> Msg {
    let price = |t: i64| prices.get(&t).copied().unwrap_or(0);
    (
        "OreTradeInfoCommand".to_string(),
        json!({
            "prometiumPrice": price(0), "enduriumPrice": price(1), "terbiumPrice": price(2),
            "prometidPrice": price(4), "duraniumPrice": price(5), "promeriumPrice": price(6),
            "sepromPrice": price(7), "osmiumPrice": price(28),
            "palladiumExchangeRate": palladium, "type": kind, "remainingCharges": charges,
        }),
    )
}

/// The data of one map's departure: the aliens, boxes, ores and mines to place. Built once by the session at
/// `enter_map`; the map task (`lo-world::MapState`) owns the state from then on.
pub struct MapPlan {
    pub map_id: i64,
    pub map_w: i64,
    pub map_h: i64,
    pub npcs: BTreeMap<i64, Npc>,
    pub items: indexmap::IndexMap<String, Item>,
    pub ore_fields: Vec<(i64, i64)>,
    /// The mine fields' mines: `(hash, typeId, x, y)`, sent by the map task when a ship joins.
    pub mines: Vec<(String, i64, i64, i64)>,
    next_uid: i64,
    zones: Vec<(f64, f64, f64)>,
    rng: Random,
    pub log: Vec<String>,
}

impl MapPlan {
    /// The `ShipCreateCommand` fields of one of the map's aliens, without its moving `x`/`y`: the map task sends it
    /// when the alien enters a view.
    pub fn npc_create(&self, c: &Ctx, id: i64, now: f64) -> Option<Value> {
        let mut n = self.npcs.get(&id)?.clone();
        Some(Self::ship_create(c, &mut n, now).1)
    }

    /// `station`: the map's `SpaceStationCommand` (`TEMPLATE.station`); `entry`: the map's world messages (quest givers).
    pub fn new(
        c: &Ctx,
        map_id: i64,
        faction: Option<i64>,
        station: Option<&Value>,
        entry: &[Msg],
        now: f64,
    ) -> MapPlan {
        let rules = &c.data.cfg["maps"][map_id.to_string()];
        let (map_w, map_h) = match rules.get("size").and_then(Value::as_array) {
            Some(s) => (s[0].as_i64().unwrap_or(0), s[1].as_i64().unwrap_or(0)),
            None => c.links.map_size(map_id),
        };
        let name = c.links.name(map_id);
        let mut zones: Vec<(f64, f64, f64)> = Vec::new();
        let f = |v: &Value| v.as_f64().unwrap_or(0.0);
        if let Some(s) = station {
            zones.push((f(&s["posX"]), f(&s["posY"]), f(&s["peaceRadius"])));
        }
        zones.extend(c.links.layout.safe_zones(map_id));
        // quest givers of the pilot's company (giver_zones): not inside the home station's zone
        let home = station.filter(|s| s.get("type").and_then(Value::as_i64) == faction);
        if c.links.giver_dmz(map_id) && c.links.company(map_id).is_none_or(|co| Some(co) == faction)
        {
            for (n, a) in entry {
                if n == "AssetCreateCommand"
                    && a["type"]["typeValue"].as_i64() == Some(map_links::QUEST_GIVER)
                {
                    let (x, y) = (f(&a["posX"]), f(&a["posY"]));
                    if !home.is_some_and(|s| {
                        (x - f(&s["posX"])).hypot(y - f(&s["posY"])) <= f(&s["peaceRadius"])
                    }) {
                        zones.push((x, y, map_links::GIVER_PEACE_RADIUS));
                    }
                }
            }
        }
        // portals with a safe zone (peace_gates); 4-5's lasts only a while after entering: left out of the aliens' rules
        let co = c.links.company(map_id);
        if !map_links::NO_DMZ_MAPS.contains(&name.as_str())
            && co.is_none_or(|co| Some(co) == faction)
            && !map_links::DMZ_AFTER_JUMP_SEC
                .iter()
                .any(|(m, _)| *m == name)
        {
            let r = c
                .links
                .layout
                .gate_peace_radius(map_id, map_links::GATE_PEACE_RADIUS);
            for g in c.links.gates(map_id, faction) {
                if !g.get("gate").is_some_and(lo_core::settings::truthy)
                    && !g.get("hidden").is_some_and(lo_core::settings::truthy)
                {
                    zones.push((f(&g["x"]), f(&g["y"]), r));
                }
            }
        }
        MapPlan {
            map_id,
            map_w,
            map_h,
            npcs: BTreeMap::new(),
            items: indexmap::IndexMap::new(),
            ore_fields: Vec::new(),
            mines: Vec::new(),
            next_uid: 150_300_000, // shared_maps.UID_BASE
            zones,
            rng: Random::new((now * 1e6) as i64),
            log: Vec::new(),
        }
    }

    fn near_zone(&self, x: f64, y: f64, margin: f64) -> bool {
        self.zones
            .iter()
            .any(|&(sx, sy, r)| (x - sx).hypot(y - sy) <= r + margin)
    }

    fn random_spot(&mut self, c: &Ctx) -> (i64, i64) {
        let (w, h) = (self.map_w as f64, self.map_h as f64);
        for _ in 0..50 {
            let x = self.rng.uniform(600.0, w - 600.0);
            let y = self.rng.uniform(600.0, h - 600.0);
            if !self.near_zone(x, y, 700.0) && !c.links.layout.blocked(self.map_id, x, y, 300.0) {
                return (x as i64, y as i64);
            }
        }
        for row in 0..9 {
            for col in 0..9 {
                let x = 600.0 + (w - 1200.0) * f64::from(col) / 8.0;
                let y = 600.0 + (h - 1200.0) * f64::from(row) / 8.0;
                if !self.near_zone(x, y, 700.0) && !c.links.layout.blocked(self.map_id, x, y, 300.0)
                {
                    return (x as i64, y as i64);
                }
            }
        }
        (self.map_w / 2, self.map_h / 2)
    }

    fn rules<'a>(&self, c: &'a Ctx) -> &'a Value {
        &c.data.cfg["maps"][self.map_id.to_string()]
    }

    fn lairs(&self, c: &Ctx, tip: &str) -> Option<Vec<(f64, f64)>> {
        let pts = self.rules(c)["fixed_spots"]
            .get(tip)
            .cloned()
            .or_else(|| c.links.layout.lairs(self.map_id).get(tip).cloned())?;
        let v: Vec<(f64, f64)> = pts
            .as_array()?
            .iter()
            .map(|p| (p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0)))
            .collect();
        (!v.is_empty()).then_some(v)
    }

    fn fixed_spot(&mut self, c: &Ctx, tip: &str) -> Option<(i64, i64)> {
        let pts = self.lairs(c, tip)?;
        let free: Vec<(f64, f64)> = pts
            .iter()
            .filter(|p| {
                !self
                    .npcs
                    .values()
                    .any(|n| n.tip == tip && (n.mover.x1 - p.0).hypot(n.mover.y1 - p.1) < 800.0)
            })
            .copied()
            .collect();
        let p = *self.rng.choice(if free.is_empty() { &pts } else { &free });
        Some((p.0 as i64, p.1 as i64))
    }

    fn zone_spot(&mut self, c: &Ctx, tip: &str) -> Option<(i64, i64)> {
        let z = self.rules(c)["npc"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|g| g["tip"] == tip && g.get("region").is_some_and(|r| !r.is_null()))?["region"]
            .clone();
        let z: Vec<f64> = z
            .as_array()?
            .iter()
            .map(|v| v.as_f64().unwrap_or(0.0))
            .collect();
        for _ in 0..30 {
            let a = self.rng.uniform(0.0, 2.0 * PI);
            let r = z[2] * self.rng.random().sqrt();
            let x = (z[0] + a.cos() * r)
                .max(300.0)
                .min(self.map_w as f64 - 300.0);
            let y = (z[1] + a.sin() * r)
                .max(300.0)
                .min(self.map_h as f64 - 300.0);
            if !c.links.layout.blocked(self.map_id, x, y, 200.0) {
                return Some((x as i64, y as i64));
            }
        }
        Some((z[0] as i64, z[1] as i64))
    }

    fn spawn_npc(&mut self, c: &Ctx, tip: &str) {
        let Some(d) = c.data.cfg["types"].get(tip).cloned() else {
            return;
        };
        if let Some(pts) = self.lairs(c, tip)
            && self
                .npcs
                .values()
                .filter(|o| o.alive && o.tip == tip)
                .count()
                >= pts.len()
        {
            return;
        }
        self.next_uid += 1;
        let (x, y) = match self.fixed_spot(c, tip) {
            Some(p) => p,
            None => match self.zone_spot(c, tip) {
                Some(p) => p,
                None => self.random_spot(c),
            },
        };
        let model = d.get("model").cloned().unwrap_or_else(|| json!(tip));
        let n = Npc {
            id: self.next_uid,
            tip: tip.to_string(),
            d,
            model,
            mover: Mover::new(x as f64, y as f64),
            alive: true,
            ghost: None,
        };
        self.npcs.insert(n.id, n);
    }

    fn ghostly(c: &Ctx, n: &mut Npc, now: f64) -> bool {
        *n.ghost.get_or_insert_with(|| {
            n.d.get("gate") == Some(&json!("vortex"))
                || (n.d["name"].as_str().is_some_and(|s| s.contains("Boss"))
                    && c.cal.active(now).contains("halloween"))
        })
    }

    fn ship_create(c: &Ctx, n: &mut Npc, now: f64) -> Msg {
        let (x, y) = n.mover.pos(now);
        let mut modifier = Vec::new();
        if Self::ghostly(c, n, now) {
            modifier.push(module(
                "VisualModifierCommand",
                Map::from_iter([
                    ("userId".into(), json!(n.id)),
                    ("modifier".into(), c.data.ghost_visual.clone()),
                    ("attribute".into(), json!(0)),
                    ("additionalAttribute".into(), json!("")),
                    ("count".into(), json!(1)),
                    ("activated".into(), json!(true)),
                ]),
            ));
        }
        (
            "ShipCreateCommand".into(),
            json!({
                "userId": n.id, "typeId": n.model, "expansionStage": n.d.get("spread").cloned().unwrap_or(json!(1)),
                "clanTag": "", "userName": n.d["name"], "x": x as i64, "y": y as i64, "factionId": 0, "clanId": 0,
                "dailyRank": 0, "warnBox": false, "clanDiplomacy": {"type": 0, "_": "ClanRelationModule"},
                "galaxyGatesDone": 0, "useSystemFont": false, "npc": true, "cloaked": false, "motherShipId": 0,
                "positionIndex": 0, "designSet": "", "modifier": modifier,
                "minimapStrategyModule": {"minimapStrategy": 0, "_": "MinimapStrategyModule"}, "specialNpcType": "",
            }),
        )
    }

    fn rand_hash(&mut self) -> String {
        const CH: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
        let n = self.rng.randint(4, 6);
        (0..n).map(|_| *self.rng.choice(CH) as char).collect()
    }

    fn new_hash(&mut self) -> String {
        loop {
            let h = self.rand_hash();
            if !self.items.contains_key(&h) {
                return h;
            }
        }
    }

    fn drop_box(&mut self, kind: &str, x: i64, y: i64, life: Option<f64>, now: f64) {
        let h = self.new_hash();
        self.items.insert(
            h.clone(),
            Item {
                tip: json!(kind),
                x,
                y,
                end_time: life.map(|l| now + l),
                ore: false,
            },
        );
    }

    fn spawn_bonus_box(&mut self, c: &Ctx, now: f64) {
        let (x, y) = self.random_spot(c);
        self.drop_box("BONUS_BOX", x, y, None, now);
    }

    fn spawn_ores(&mut self, c: &Ctx) {
        let ores = &c.data.ores;
        let counts = ores["maps"]
            .get(c.links.name(self.map_id))
            .or_else(|| ores["maps"].get(c.links.map_class(self.map_id)))
            .and_then(Value::as_object)
            .cloned();
        let Some(counts) = counts.filter(|m| !m.is_empty()) else {
            return;
        };
        let total: i64 = counts.values().filter_map(Value::as_i64).sum();
        let per = ores["per_cluster"].as_i64().unwrap_or(10).max(1);
        let n = 3.max(total / per);
        self.ore_fields = (0..n).map(|_| self.random_spot(c)).collect();
        for (t, k) in &counts {
            let k = c
                .settings
                .count("ore_abundance", k.as_i64().unwrap_or(0), None);
            for _ in 0..k {
                self.add_ore(c, t.parse().unwrap_or(0));
            }
        }
        let fields: Vec<String> = self
            .ore_fields
            .iter()
            .map(|(x, y)| format!("({x},{y})"))
            .collect();
        self.log
            .push(format!("   ore clusters: {}", fields.join(" ")));
    }

    fn ore_spot(&mut self, c: &Ctx) -> (i64, i64) {
        if let Some(field) = c.links.layout.of(self.map_id).get("palladium") {
            let a: Vec<f64> = field["area"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| v.as_f64().unwrap_or(0.0))
                .collect();
            if a.len() == 4 {
                let spot = c.links.layout.free_spot(
                    self.map_id,
                    (a[0], a[1], a[2], a[3]),
                    crate::map_layout::SHIP_PAD,
                    40,
                    &mut self.rng,
                );
                return spot.unwrap_or_else(|| self.random_spot(c));
            }
        }
        let radius = c.data.ores["cluster_radius"].as_f64().unwrap_or(700.0);
        for _ in 0..30 {
            let (cx, cy) = *self.rng.choice(&self.ore_fields.clone());
            let a = self.rng.uniform(0.0, 2.0 * PI);
            let r = self.rng.uniform(0.0, radius);
            let x = cx as f64 + a.cos() * r;
            let y = cy as f64 + a.sin() * r;
            if 300.0 < x
                && x < self.map_w as f64 - 300.0
                && 300.0 < y
                && y < self.map_h as f64 - 300.0
                && !self.near_zone(x, y, 200.0)
            {
                return (x as i64, y as i64);
            }
        }
        self.random_spot(c)
    }

    fn add_ore(&mut self, c: &Ctx, t: i64) {
        let h = self.new_hash();
        let (x, y) = self.ore_spot(c);
        self.items.insert(
            h,
            Item {
                tip: json!(t),
                x,
                y,
                end_time: None,
                ore: true,
            },
        );
    }

    /// Places the aliens, bonus boxes and ores; the visible ones go to the client (`start`).
    pub fn start(&mut self, c: &Ctx, now: f64) {
        let rules = self.rules(c).clone();
        if rules.is_null() {
            self.log
                .push(format!("   world: no NPC list for map {}", self.map_id));
        }
        for g in rules["npc"].as_array().into_iter().flatten() {
            let tip = g["tip"].as_str().unwrap_or("").to_string();
            let k = c
                .settings
                .count("npc_count", g["count"].as_i64().unwrap_or(0), Some("map"));
            for _ in 0..k {
                self.spawn_npc(c, &tip);
            }
        }
        // The aliens' `ShipCreateCommand`/moves/removes come from the map task (`lo-world`) now; this world keeps
        // their data for the session's questions and for the map's ids.
        let boxes = c.settings.count(
            "box_abundance",
            rules["bonus_boxes"].as_i64().unwrap_or(0),
            Some("bonus"),
        );
        for _ in 0..boxes {
            self.spawn_bonus_box(c, now);
        }
        // The keyed loot boxes of the map (`LOOT.spawns`), if their event is open.
        for (kind, n) in c.loot.spawns(&c.links.name(self.map_id), c.cal, now) {
            let k = c.settings.count("box_abundance", n, Some("booty"));
            for _ in 0..k {
                let (x, y) = self.random_spot(c);
                self.drop_box(&kind, x, y, None, now);
            }
        }
        self.spawn_ores(c);
        // The map's mine fields (`map_layout.mine_spots`, 5-1/5-3): endless, ownerless mines.
        let gates: Vec<(f64, f64)> = c
            .links
            .gates(self.map_id, None)
            .iter()
            .filter_map(|g| {
                Some((
                    g.get("x").and_then(Value::as_f64)?,
                    g.get("y").and_then(Value::as_f64)?,
                ))
            })
            .collect();
        let spots = c.links.layout.mine_spots(
            self.map_id,
            &gates,
            None,
            (self.map_w, self.map_h),
            &mut self.rng,
        );
        self.mines = spots
            .iter()
            .enumerate()
            .map(|(i, (x, y))| (format!("A{}", i + 1), c.mine_type, *x, *y))
            .collect();
        let boxes = self.items.values().filter(|i| !i.ore).count();
        self.log.push(format!(
            "   world: map {}, {} NPCs, {} bonus boxes, {} ores",
            self.map_id,
            self.npcs.len(),
            boxes,
            self.items.len() - boxes
        ));
    }
}
