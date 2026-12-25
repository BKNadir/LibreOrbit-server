//! The Frozen Labyrinth (`labyrinth.py`; data `event_gates.json` "labyrinth"): 16 maps (430-445) of four walled regions
//! each. A region's corner portals lead to a region of another map for one Labyrinth Key, the one in its middle leads home.
//! The Synk is one for the whole labyrinth and lives in the save: `labyrinth {key, hunts, last_hunt, synk}`.

use crate::event_calendar::EventCalendar;
use crate::map_links::MapLinks;
use chrono::Timelike;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

type Msg = (String, Value);

/// The regions, in the order of the client's zone numbers.
pub const ZONES: [&str; 4] = ["TL", "TR", "BL", "BR"];
/// The key's id in the quests; the count itself is `labyrinth.key` in the save.
pub const KEY: &str = "resource_key_access-flb";
pub const SKOLL: &str = "lab_skoll";
pub const SYNK: &str = "lab_synk";
pub const ICETERION: &str = "lab_iceterion";
/// The entry portal in X-1 (`event_gate.LAB_ENTRY`).
const ENTRY: i64 = 151_900_099;
/// + map * 100 + region * 10 + corner (the middle: 4).
const PORTAL_BASE: i64 = 152_900_000;
/// From a region's edge to its corner portals.
const INSET: f64 = 1800.0;

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn pair(v: &Value) -> (f64, f64) {
    (f(&v[0]), f(&v[1]))
}

/// A pilot's place among the Synk hunters.
#[derive(Clone, Debug)]
pub struct Hunter {
    pub uid: i64,
    pub name: String,
    pub kills: i64,
    pub last: String,
}

impl Hunter {
    pub fn of(p: &Profile) -> Hunter {
        let text = |v: &Value| v.as_str().unwrap_or("").to_string();
        let lab = &p.d["labyrinth"];
        Hunter {
            uid: p.user_id().unwrap_or(0),
            name: text(&p.d["pilot"]["userName"]),
            kills: lab["hunts"].as_i64().unwrap_or(0),
            last: text(&lab["last_hunt"]),
        }
    }

    fn row(&self, rank: usize) -> Value {
        json!({"_": "FrozenLabyrinthRankModule", "kills": self.kills, "name": self.name, "rank": rank.max(1),
               "lastKillTime": self.last})
    }
}

/// The top ten and the pilot's own row (`ranking_rows`).
fn ranking(all: &[Hunter], me: &Hunter) -> (Vec<Value>, Value) {
    let mut all: Vec<&Hunter> = all.iter().filter(|h| h.kills != 0).collect();
    all.sort_by_key(|h| (-h.kills, h.name.to_lowercase()));
    let place = all.iter().position(|h| h.uid == me.uid);
    let mine = match place {
        Some(i) => me.row(i + 1),
        None => Hunter {
            kills: 0,
            ..me.clone()
        }
        .row(0),
    };
    let mut top: Vec<Value> = all
        .iter()
        .take(10)
        .enumerate()
        .map(|(i, h)| h.row(i + 1))
        .collect();
    if top.is_empty() {
        top.push(mine.clone());
    }
    (top, mine)
}

/// `FrozenLabyrinthTopRankerInfoCommand`: another pilot hunted the Synk.
pub fn top_rankers(all: &[Hunter], me: &Hunter) -> Msg {
    let top = ranking(all, me).0;
    (
        "FrozenLabyrinthTopRankerInfoCommand".into(),
        json!({"topRankers": top}),
    )
}

/// What Iceterion drops: how often, how many at once, how near the pilot must be, and how far from them.
pub struct IceMine {
    pub loot: String,
    pub every: f64,
    pub max_count: usize,
    pub range: f64,
    pub radius: (f64, f64),
}

pub struct Labyrinth {
    pub d: Value,
    maps: BTreeMap<i64, Value>,
}

impl Labyrinth {
    pub fn load(data: &GameData) -> Result<Labyrinth, String> {
        let all = data
            .raw("event_gates.json")
            .map_err(|e| format!("event_gates.json: {e}"))?;
        let d = all["labyrinth"].clone();
        let maps = d["maps"]
            .as_object()
            .ok_or("event_gates.json: no labyrinth maps")?;
        let maps = maps
            .iter()
            .filter_map(|(k, v)| Some((k.parse().ok()?, v.clone())))
            .collect();
        Ok(Labyrinth { d, maps })
    }

    /// Its event runs, at any hour.
    pub fn open(&self, cal: &EventCalendar, now: f64) -> bool {
        cal.is_active(self.event(), now)
    }

    fn event(&self) -> &str {
        self.d["event"].as_str().unwrap_or("labyrinth")
    }

    pub fn has(&self, map_id: i64) -> bool {
        self.maps.contains_key(&map_id)
    }

    pub fn name(&self, map_id: i64) -> &str {
        self.maps
            .get(&map_id)
            .and_then(|m| m["name"].as_str())
            .unwrap_or("")
    }

    // ------------------------------------------------------------ the regions
    /// A region's rectangle: `(x0, y0, x1, y1)`.
    pub fn zone_rect(&self, links: &MapLinks, map_id: i64, zone: usize) -> (f64, f64, f64, f64) {
        let (w, h) = links.map_size(map_id);
        let (w, h) = (w as f64 / 2.0, h as f64 / 2.0);
        let (x, y) = ((zone % 2) as f64 * w, (zone / 2) as f64 * h);
        (x, y, x + w, y + h)
    }

    pub fn zone_of(&self, links: &MapLinks, map_id: i64, x: f64, y: f64) -> usize {
        let (w, h) = links.map_size(map_id);
        usize::from(x >= w as f64 / 2.0) + 2 * usize::from(y >= h as f64 / 2.0)
    }

    fn corner(&self, links: &MapLinks, map_id: i64, zone: usize, corner: usize) -> (f64, f64) {
        let (x0, y0, x1, y1) = self.zone_rect(links, map_id, zone);
        let x = if corner % 2 == 0 {
            x0 + INSET
        } else {
            x1 - INSET
        };
        let y = if corner < 2 { y0 + INSET } else { y1 - INSET };
        (x.trunc(), y.trunc())
    }

    fn center(&self, links: &MapLinks, map_id: i64, zone: usize) -> (f64, f64) {
        let (x0, y0, x1, y1) = self.zone_rect(links, map_id, zone);
        (((x0 + x1) / 2.0).trunc(), ((y0 + y1) / 2.0).trunc())
    }

    // ------------------------------------------------------------ the portals
    /// The way in, in X-1: to one of the first maps, next to the middle of one of its regions. Placed by the caller.
    pub fn entry(
        &self,
        links: &MapLinks,
        cal: &EventCalendar,
        now: f64,
        rng: &mut Random,
    ) -> Option<Value> {
        if !cal.is_active(self.event(), now) {
            return None;
        }
        let dest = rng.choice(self.d["start"].as_array()?).as_i64()?;
        let (x, y) = self.center(links, dest, rng.randint(0, 3) as usize);
        Some(
            json!({"gateId": ENTRY, "x": 0, "y": 0, "target": dest, "designId": self.d["portal"], "gate": "labyrinth",
                    "arrival": [x as i64 + 500, y as i64]}),
        )
    }

    /// The map's portals: four corners per region, for a key, and the way home in the middle.
    pub fn portals(&self, links: &MapLinks, map_id: i64, home: i64) -> Vec<Value> {
        let Some(m) = self.maps.get(&map_id) else {
            return Vec::new();
        };
        let index = |v: &Value| {
            ZONES
                .iter()
                .position(|z| v.as_str() == Some(*z))
                .unwrap_or(0)
        };
        let mut out = Vec::new();
        for (zi, z) in ZONES.iter().enumerate() {
            let base = PORTAL_BASE + map_id * 100 + zi as i64 * 10;
            for (ci, c) in ZONES.iter().enumerate() {
                let to = &m["zones"][z]["gates"][c];
                let dest = to[0].as_i64().unwrap_or(0);
                let (x, y) = self.corner(links, map_id, zi, ci);
                // arrival: beside the portal it leads to, on the side of the region's middle
                let (ax, ay) = self.corner(links, dest, index(&to[1]), index(&to[2]));
                let (cx, cy) = self.center(links, dest, index(&to[1]));
                let k = 600.0 / (cx - ax).hypot(cy - ay).max(1.0);
                let arrival = [(ax + (cx - ax) * k) as i64, (ay + (cy - ay) * k) as i64];
                out.push(json!({"gateId": base + ci as i64, "x": x as i64, "y": y as i64, "target": dest,
                                "designId": self.d["portal"], "gate": "labyrinth", "paid": true, "arrival": arrival}));
            }
            let (x, y) = self.center(links, map_id, zi);
            out.push(json!({"gateId": base + 4, "x": x as i64, "y": y as i64, "target": home, "designId": 1,
                            "gate": "labyrinth", "arrival": "station"}));
        }
        out
    }

    /// The portals are open at certain hours only, unless the event is forced or the panel keeps the sessions open.
    pub fn open_hours(&self, cal: &EventCalendar, settings: &Settings, now: f64) -> bool {
        if settings.switch("session_always_open")
            || self.d["hours"].as_array().is_none_or(Vec::is_empty)
            || cal.forced(self.event())
        {
            return true;
        }
        let Some(t) = lo_core::pytime::from_timestamp(now) else {
            return false;
        };
        let h = f64::from(t.hour()) + f64::from(t.minute()) / 60.0;
        let weekend = lo_core::pytime::weekday(t.date()) >= 5;
        let slots = &self.d[if weekend { "hours_weekend" } else { "hours" }];
        let mut slots = slots.as_array().into_iter().flatten().map(pair);
        slots.any(|(a, b)| a <= h && h < b)
    }

    /// `pay`: a corner portal costs a key. `Err`: why it stays closed, as a client text key.
    pub fn pay(
        &self,
        p: &mut Profile,
        cal: &EventCalendar,
        settings: &Settings,
        now: f64,
    ) -> Result<(i64, Msg), &'static str> {
        if !cal.is_active(self.event(), now) || !self.open_hours(cal, settings, now) {
            return Err("log_msg_flb_not_running");
        }
        let need = self.d["key_cost"].as_i64().unwrap_or(1);
        if keys(p) < need {
            return Err("log_msg_flb_no_accesskey");
        }
        set(p, "key", json!(keys(p) - need));
        p.ach("spend", json!({"loot": KEY, "count": need}));
        Ok((need, key_cmd(p)))
    }

    // ------------------------------------------------------------ the keys
    /// The keys left when the event is over are lost.
    pub fn expire_keys(&self, p: &mut Profile, cal: &EventCalendar, now: f64) -> bool {
        let over = keys(p) != 0 && !cal.is_active(self.event(), now);
        if over {
            set(p, "key", json!(0));
        }
        over
    }

    /// A destroyed alien's key and items, by chance.
    pub fn loot(&self, d: &Value, rng: &mut Random) -> (i64, Vec<(String, i64)>) {
        let key = &d["key"];
        let n = if key.is_array() && rng.random() < f(&key[0]) {
            key[1].as_i64().unwrap_or(0)
        } else {
            0
        };
        let mut items = Vec::new();
        for row in d["drop"].as_array().into_iter().flatten() {
            if rng.random() < f(&row[2]) {
                let loot = row[0].as_str().unwrap_or("").to_string();
                items.push((loot, crate::loot::amount(&row[1], rng)));
            }
        }
        (n, items)
    }

    // ------------------------------------------------------------ the aliens
    /// What lives in a region: `(type, how many)`.
    pub fn population(&self, map_id: i64, zone: usize) -> Vec<(String, i64)> {
        let rows = self
            .maps
            .get(&map_id)
            .map(|m| &m["zones"][ZONES[zone]]["population"]);
        let rows = rows.and_then(Value::as_array).into_iter().flatten();
        let tip = |v: &Value| {
            let name = v.as_str().unwrap_or("");
            format!("lab_{}", name.to_lowercase().replace(' ', "_"))
        };
        rows.map(|r| (tip(&r[0]), r[1].as_i64().unwrap_or(0)))
            .collect()
    }

    /// A place in a region, away from the portals when it can be.
    pub fn spot(
        &self,
        links: &MapLinks,
        map_id: i64,
        zone: usize,
        gates: &[(f64, f64)],
        rng: &mut Random,
    ) -> (f64, f64) {
        let (x0, y0, x1, y1) = self.zone_rect(links, map_id, zone);
        let away = crate::map_links::GATE_PEACE_RADIUS + 400.0;
        let mut at = (0.0, 0.0);
        for _ in 0..20 {
            at = (
                rng.uniform(x0 + 1200.0, x1 - 1200.0),
                rng.uniform(y0 + 1200.0, y1 - 1200.0),
            );
            if gates.iter().all(|g| (g.0 - at.0).hypot(g.1 - at.1) > away) {
                break;
            }
        }
        at
    }

    /// Iceterion's mine.
    pub fn ice_mine(&self) -> Option<IceMine> {
        let m = &self.d["alien_spawns"][ICETERION]["mine"];
        Some(IceMine {
            loot: m["type"].as_str()?.to_string(),
            every: f(&m["interval_sec"]),
            max_count: m["max_count"].as_u64().unwrap_or(2) as usize,
            range: f(&m["range"]),
            radius: pair(&m["radius"]),
        })
    }

    // ------------------------------------------------------------ the Synk
    /// Where the Synk is, or will be: `(map, region, since when)`.
    pub fn synk(&self, p: &mut Profile, now: f64, rng: &mut Random) -> (i64, usize, f64) {
        if !p.d["labyrinth"]["synk"].is_object() {
            self.new_synk(p, now, rng);
        }
        let s = &p.d["labyrinth"]["synk"];
        let zone = ZONES.iter().position(|z| s["region"].as_str() == Some(*z));
        (
            s["map"].as_i64().unwrap_or(0),
            zone.unwrap_or(0),
            f(&s["spawn"]),
        )
    }

    fn new_synk(&self, p: &mut Profile, when: f64, rng: &mut Random) {
        let maps: Vec<i64> = self.maps.keys().copied().collect();
        let (map, region) = (*rng.choice(&maps), *rng.choice(&ZONES));
        set(
            p,
            "synk",
            json!({"map": map, "region": region, "spawn": when}),
        );
    }

    pub fn synk_cmd(&self, p: &mut Profile, now: f64, rng: &mut Random) -> Msg {
        let (map, zone, spawn) = self.synk(p, now, rng);
        (
            "FrozenLabyrinthSynkInfoCommand".into(),
            json!({"zone": zone + 1, "mapName": self.name(map), "isGateActive": now >= spawn,
                   "respawnInSeconds": (spawn - now).max(0.0) as i64}),
        )
    }

    /// The hunt counts, and the next Synk hides somewhere else.
    pub fn synk_killed(&self, p: &mut Profile, now: f64, rng: &mut Random) -> i64 {
        let hunts = p.d["labyrinth"]["hunts"].as_i64().unwrap_or(0) + 1;
        set(p, "hunts", json!(hunts));
        let when =
            lo_core::pytime::from_timestamp(now).map(|t| t.format("%Y-%m-%d %H:%M").to_string());
        set(p, "last_hunt", json!(when));
        let (a, b) = pair(&self.d["synk"]["renew_sec"]);
        self.new_synk(p, now + rng.uniform(a, b), rng);
        p.ach("synk", json!({}));
        hunts
    }

    /// The labyrinth's window: the ranking, the keys and the time left.
    pub fn info(&self, p: &Profile, all: &[Hunter], cal: &EventCalendar, now: f64) -> Msg {
        let (top, mine) = ranking(all, &Hunter::of(p));
        let left = cal.time_left(self.event(), now).max(0);
        (
            "FrozenLabyrinthInfoCommand".into(),
            json!({"rankInfo": {"_": "FrozenLabyrinthRankInfoCommand", "myRank": mine, "topRankers": top},
                   "labyrinthKeys": keys(p),
                   "timeInfo": {"_": "FrozenLabyrinthTimeInfoCommand", "timeToEndLabyrinth": left, "timeToNextLabyrinth": 0}}),
        )
    }

    /// A big line on the screen that names a map and a region.
    pub fn notice(&self, key: &str, map_id: i64, zone: usize) -> Msg {
        crate::shop::Shop::screen_key(
            key,
            true,
            &[
                ("MAP", self.name(map_id)),
                ("ZONE", &(zone + 1).to_string()),
            ],
        )
    }
}

fn set(p: &mut Profile, k: &str, v: Value) {
    if !p.d["labyrinth"].is_object() {
        p.d["labyrinth"] = json!({"key": 0, "hunts": 0});
    }
    p.d["labyrinth"][k] = v;
    p.mark_dirty();
}

pub fn keys(p: &Profile) -> i64 {
    p.d["labyrinth"]["key"].as_i64().unwrap_or(0)
}

pub fn key_cmd(p: &Profile) -> Msg {
    (
        "FrozenLabyrinthKeyInfoCommand".into(),
        json!({"labyrinthKeys": keys(p)}),
    )
}

/// Keys dropped by an alien, or found in an Ice Box.
pub fn add_keys(p: &mut Profile, n: i64) -> Vec<Msg> {
    set(p, "key", json!(keys(p) + n));
    p.ach("loot", json!({"loot": KEY, "amount": n}));
    let text = format!("+{n} Labyrinth Key ({})", keys(p));
    vec![key_cmd(p), crate::shop::Shop::screen(&text)]
}

/// The labyrinth's aliens as types of the world (`event_gate.register_npcs`).
pub fn register(gates: &Value, types: &mut Map<String, Value>) {
    const KEPT: [&str; 14] = [
        "box",
        "behavior",
        "key",
        "drop",
        "renew_sec",
        "points",
        "extra_reward",
        "cpu_increase",
        "radioactive",
        "range",
        "hit",
        "shield_absorb",
        "fugitive",
        "empower",
    ];
    for (k, a) in gates["labyrinth"]["alien_spawns"]
        .as_object()
        .into_iter()
        .flatten()
    {
        let calm = k.contains("meteoroid") || k.contains("synk");
        let model = a["type"]
            .as_str()
            .map_or_else(|| a["type"].to_string(), str::to_string);
        let mut d = json!({
            "name": a["display_name"], "model": model, "hp": a["hp"], "shield": a["shield"], "damage": a["damage"],
            "speed": a["speed"], "aggressive": a["aggressive"].as_bool().unwrap_or(!calm), "reward": a["reward"],
            "cargo": a.get("cargo").cloned().unwrap_or(json!({})), "npc_id": a["npc_id"],
        });
        for key in KEPT {
            if a.get(key).is_some_and(lo_core::settings::truthy) {
                d[key] = a[key].clone();
            }
        }
        if k == ICETERION {
            d["invulnerable"] = json!(true);
        }
        types.insert(k.clone(), d);
    }
}
