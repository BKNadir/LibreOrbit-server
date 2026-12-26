//! The game as the bots know it (`bot/catalog.py`): prices, the difficulty and the income of the maps, the routes. All of it comes from the
//! data, so that a new ship or alien of the World Editor counts as well. The value of an equipment is in `gear.rs`.

use crate::events::OpenEvents;
use crate::galaxy_gates::{Difficulty, difficulties};
use crate::modes::{self, Mode};
use crate::quests::QuestBook;
use crate::talk::facts::Facts;
use crate::{number, round_to};
use lo_core::Layout;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::event_calendar::EventCalendar;
use lo_game::galactic_strife::Strife;
use lo_game::loot::Loot;
use lo_game::map_links::MapLinks;
use lo_game::qfc::Qfc;
use lo_game::quest::QuestData;
use lo_game::ship_module::ShipModules;
use lo_game::skill_tree::SkillTree;
use lo_save::truthy;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

/// Searching for the next target.
const SEARCH_SEC: f64 = 9.0;
/// From portal to portal, with the jump.
pub const JUMP_SEC: f64 = 45.0;
/// Share of the hull and shield repaired in a second out of combat.
const REPAIR_RATE: f64 = 0.012;
/// The ores that take room in the cargo.
pub const CARGO_ORES: [i64; 9] = [0, 1, 2, 4, 5, 6, 7, 8, 28];

/// The maps the bots roam: no 5-4 (a key), no gate, no mode.
pub fn maps() -> impl Iterator<Item = i64> {
    (1..30).chain([91, 92, 93, 306, 307, 308])
}

pub fn roamed(map: i64) -> bool {
    maps().any(|m| m == map)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Currency {
    Credits,
    Uridium,
}

impl Currency {
    /// Its field in a bot's record.
    pub fn key(self) -> &'static str {
        match self {
            Currency::Credits => "credits",
            Currency::Uridium => "uridium",
        }
    }

    /// The name in the prices.
    pub fn code(self) -> &'static str {
        match self {
            Currency::Credits => "C",
            Currency::Uridium => "U",
        }
    }
}

/// An alien for a bot.
#[derive(Clone, Debug)]
pub struct Alien {
    pub tip: String,
    pub name: String,
    pub ehp: f64,
    pub dps: f64,
    pub aggressive: bool,
    pub reward: Value,
    pub speed: f64,
    pub npc_id: i64,
}

/// What a ship earns by hunting on a map.
#[derive(Clone, Debug, Default)]
pub struct MapValue {
    /// EP, credits, uridium, honor per hour.
    pub per_hour: [f64; 4],
    pub deaths_per_hour: f64,
    /// The aliens worth hunting.
    pub targets: Vec<String>,
    /// 0 easy, 1 and more deadly.
    pub difficulty: f64,
    pub kills: Vec<(String, f64)>,
}

/// The rewards, in the order of `MapValue::per_hour`.
pub const REWARDS: [&str; 4] = ["ep", "credits", "uridium", "honor"];

type MapKey = (i64, i64, i64, i64);
/// Keyed boxes and their number.
pub(crate) type KeyBoxes = Arc<Vec<(String, i64)>>;

pub struct Catalog {
    /// `items.json`.
    pub items: Value,
    /// `npc.json`, with the world's changes.
    pub npc: Value,
    /// `skills.json` `skills`.
    pub skills: Value,
    /// `particle.json`.
    pub particle: Value,
    pub modules: ShipModules,
    pub qfc: Qfc,
    /// `client_items.json` `items`.
    pub client_items: Value,
    /// `recipes.json` `recipes`.
    pub recipes: Value,
    /// `boxes.json` `boxes`.
    pub boxes: Value,
    pub skylab: Value,
    /// `ship_abilities.json` `ships`.
    pub abilities: Value,
    /// Its `skills`: every ability.
    pub(crate) ability_items: Value,
    /// Credits for one uridium.
    pub exchange_rate: f64,
    /// Key box -> what it is worth (`loot.rs`).
    pub(crate) box_worth: Mutex<HashMap<String, f64>>,
    /// `gates.json`.
    pub gates: Value,
    pub(crate) difficulties: HashMap<String, Difficulty>,
    pub modes: Vec<Mode>,
    pub(crate) quests: QuestBook,
    /// `tickets.json`: the passes.
    pub(crate) tickets: Value,
    pub(crate) dispatch: Value,
    /// `extra_events.json` `galaxy_trek`.
    pub(crate) trek: Value,
    /// `extra_events.json`: the team matches, the ball of 4-4.
    pub(crate) extra: Value,
    pub(crate) strife: Strife,
    /// `ranks.json`: the points of the aliens and of the ships.
    pub(crate) ranks: Value,
    pub(crate) key_boxes: Loot,
    /// Map -> its keyed boxes, looked up once a minute.
    pub(crate) boxes_on: Mutex<HashMap<i64, (f64, KeyBoxes)>>,
    /// What the bots know when they are asked.
    pub facts: Facts,
    pub calendar: Arc<EventCalendar>,
    pub(crate) events: Mutex<Arc<OpenEvents>>,
    pub links: Arc<MapLinks>,
    pub settings: Arc<Settings>,
    /// `levels.json`: level, EP needed.
    pub(crate) alien_names: crate::talk::orders::AlienNames,
    pub(crate) levels: Vec<(i64, f64)>,
    prices: HashMap<String, (Currency, f64)>,
    aliens: HashMap<i64, Vec<(Alien, f64)>>,
    values: Mutex<HashMap<MapKey, Arc<MapValue>>>,
}

fn currency(v: &Value) -> Currency {
    match v.as_str() {
        Some("C" | "credits") => Currency::Credits,
        _ => Currency::Uridium,
    }
}

impl Catalog {
    pub fn load(
        layout: &Layout,
        data: &GameData,
        links: Arc<MapLinks>,
        settings: Arc<Settings>,
        calendar: Arc<EventCalendar>,
    ) -> Result<Catalog, String> {
        let named = |f: &str, r: std::io::Result<Value>| r.map_err(|e| format!("{f}: {e}"));
        let items = named("items.json", data.raw("items.json"))?;
        let npc = named("npc.json", data.load("npc.json"))?;
        let levels = named("levels.json", data.load("levels.json"))?;
        let world_shop = data.load("shop").unwrap_or(Value::Null);
        let rows = levels["levels"].as_array().into_iter().flatten();
        let gates = named("gates.json", data.raw("gates.json"))?;
        let extra = &mut named("extra_events.json", data.raw("extra_events.json"))?;
        let mut out = Catalog {
            facts: Facts::load(data, &items, &npc)?,
            alien_names: crate::talk::orders::AlienNames::load(&npc),
            difficulties: difficulties(&gates, &npc),
            gates,
            modes: modes::load(data, &npc)?,
            quests: QuestBook::load(&QuestData::load(data)?, &links, &npc),
            tickets: named("tickets.json", data.raw("tickets.json"))?,
            dispatch: named("dispatch.json", data.raw("dispatch.json"))?,
            trek: extra["galaxy_trek"].take(),
            extra: extra.take(),
            strife: Strife::load(data)?,
            ranks: named("ranks.json", data.load("ranks.json"))?,
            key_boxes: Loot::load(data)?,
            boxes_on: Mutex::default(),
            calendar,
            events: Mutex::default(),
            prices: prices(layout, &items, &world_shop["products"]),
            levels: rows
                .map(|r| (r[0].as_i64().unwrap_or(1), number(&r[1])))
                .collect(),
            skills: SkillTree::load(data)?.y["skills"].take(),
            particle: named("particle.json", data.raw("particle.json"))?,
            modules: ShipModules::load(data)?,
            qfc: Qfc::load(data)?,
            client_items: named("client_items.json", data.raw("client_items.json"))?["items"]
                .take(),
            recipes: named("recipes.json", data.load("recipes.json"))?["recipes"].take(),
            boxes: named("boxes.json", data.raw("boxes.json"))?["boxes"].take(),
            skylab: named("skylab.json", data.raw("skylab.json"))?,
            ability_items: named("ship_abilities.json", data.raw("ship_abilities.json"))?["skills"]
                .take(),
            abilities: named("ship_abilities.json", data.raw("ship_abilities.json"))?["ships"]
                .take(),
            exchange_rate: named("prices.json", data.raw("prices.json"))?["exchange_rate"]
                .as_f64()
                .unwrap_or(100.0),
            box_worth: Mutex::default(),
            links,
            settings,
            aliens: HashMap::new(),
            values: Mutex::default(),
            items,
            npc,
        };
        out.aliens = out.npc["maps"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, m)| Some((k.parse().ok()?, out.population(m))))
            .collect();
        Ok(out)
    }

    pub(crate) fn combat(&self) -> &Value {
        &self.npc["combat"]
    }

    pub fn level_for(&self, ep: f64) -> i64 {
        let mut rows = self.levels.iter().rev();
        rows.find(|(_, need)| ep >= *need)
            .map_or(1, |(level, _)| *level)
    }

    // ------------------------------------------------------------ prices
    /// The price, or `None` when it is not for sale. A drone's depends on how many the bot has.
    pub fn price(&self, loot: &str, owned: i64) -> Option<(Currency, f64)> {
        if let Some(d) = self.items["drones"].get(loot) {
            if truthy(&d["single"]) && owned != 0 {
                return None;
            }
            let all = d["prices"].as_array()?;
            let row = (owned.max(0) as usize).min(all.len().checked_sub(1)?);
            return Some((currency(&d["currency"]), number(&all[row])));
        }
        self.prices.get(loot).copied()
    }

    /// Everything that has a price.
    pub fn sold(&self) -> impl Iterator<Item = &String> {
        self.prices.keys()
    }

    fn sold_items(&self, table: &str, keep: impl Fn(&Value) -> bool) -> Vec<(&str, &Value)> {
        let all = self.items[table].as_object().into_iter().flatten();
        all.filter(|(k, v)| keep(v) && self.free_price(k))
            .map(|(k, v)| (k.as_str(), v))
            .collect()
    }

    fn free_price(&self, loot: &str) -> bool {
        self.price(loot, 0).is_some()
    }

    /// The ships for sale, without the designs.
    pub fn ships(&self) -> Vec<(&str, &Value)> {
        self.sold_items("ships", |v| v.get("base").is_none())
    }

    pub fn lasers(&self) -> Vec<(&str, &Value)> {
        self.sold_items("lasers", |v| !truthy(&v["pet_only"]))
    }

    pub fn shield_generators(&self) -> Vec<(&str, &Value)> {
        self.sold_items("shield_generators", |v| !truthy(&v["pet_only"]))
    }

    pub fn speed_generators(&self) -> Vec<(&str, &Value)> {
        self.sold_items("speed_generators", |_| true)
    }

    // ------------------------------------------------------------ maps
    pub fn alien(&self, tip: &str) -> Option<Alien> {
        let t = self.npc["types"].get(tip)?;
        let c = self.combat();
        let or = |v: &Value, d: &Value| number(if v.is_null() { d } else { v });
        Some(Alien {
            tip: tip.to_string(),
            name: t["name"].as_str().unwrap_or_default().to_string(),
            ehp: number(&t["hp"]) + number(&t["shield"]),
            dps: number(&t["damage"]) * or(&t["hit"], &c["npc_hit_chance"])
                / or(&t["shot_interval_sec"], &c["npc_attack_interval_sec"]),
            aggressive: truthy(&t["aggressive"]),
            reward: t["reward"].clone(),
            speed: number(&t["speed"]),
            npc_id: t["npc_id"].as_i64().unwrap_or(0),
        })
    }

    fn population(&self, map: &Value) -> Vec<(Alien, f64)> {
        let rows = map["npc"].as_array().into_iter().flatten();
        rows.filter_map(|r| {
            let n = number(&r["count"]);
            if n <= 0.0 {
                return None;
            }
            Some((self.alien(r["tip"].as_str()?)?, n))
        })
        .collect()
    }

    /// The map's usual aliens and their number.
    pub fn map_aliens(&self, map: i64) -> &[(Alien, f64)] {
        self.aliens.get(&map).map_or(&[], Vec::as_slice)
    }

    /// Does this alien live there, always or at its hours?
    pub fn lives_on(&self, tip: &str, map: i64) -> bool {
        let row = &self.npc["maps"][map.to_string()];
        let all = ["npc", "scheduled"]
            .iter()
            .flat_map(|k| crate::gear::list(&row[*k]));
        all.into_iter().any(|a| a["tip"] == tip)
    }

    /// A ship of this strength hunting on the map; `courage`: how dangerous an alien it takes on. As in OpenOrbit, ships of nearly the same
    /// strength share the answer of the first one.
    pub fn evaluate_map(&self, map: i64, dps: f64, ehp: f64, courage: f64) -> Arc<MapValue> {
        let key = (
            map,
            (dps / 5.0).floor() as i64,
            (ehp / 5000.0).floor() as i64,
            (round_to(courage, 1) * 10.0).round() as i64,
        );
        let mut known = self.values.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = known.get(&key) {
            return v.clone();
        }
        let v = Arc::new(self.hunt(map, dps, ehp, courage));
        if known.len() > 20000 {
            known.clear();
        }
        known.insert(key, v.clone());
        v
    }

    fn hunt(&self, map: i64, dps: f64, ehp: f64, courage: f64) -> MapValue {
        let limit = 0.25 + 0.5 * courage;
        let mut out = MapValue::default();
        let (mut duration, mut death, mut heavy) = (0.0, 0.0, 0.0);
        for (v, count) in self.map_aliens(map) {
            if dps <= 0.0 {
                break;
            }
            let t = v.ehp / dps;
            let taken = v.dps * t;
            let ratio = taken / ehp.max(1.0);
            if v.aggressive {
                heavy += count * ratio.min(2.0);
            }
            if ratio > limit {
                continue;
            }
            out.targets.push(v.tip.clone());
            match out.kills.iter_mut().find(|k| k.0 == v.tip) {
                Some(k) => k.1 = *count,
                None => out.kills.push((v.tip.clone(), *count)),
            }
            for (sum, k) in out.per_hour.iter_mut().zip(REWARDS) {
                *sum += number(&v.reward[k]) * count;
            }
            duration += (t + SEARCH_SEC + taken / (ehp * REPAIR_RATE).max(1.0)) * count;
            // sometimes several aliens at once
            death += count * (ratio - 0.15).max(0.0).powi(2) * 0.15;
        }
        out.difficulty = heavy / 40.0;
        if duration <= 0.0 {
            out.deaths_per_hour = 1.0 + out.difficulty;
            out.difficulty += 1.0;
            return out;
        }
        let k = 3600.0 / duration;
        out.deaths_per_hour = death * k / out.targets.len().max(1) as f64 + out.difficulty * 0.4;
        out.per_hour.iter_mut().for_each(|v| *v *= k);
        out.kills.iter_mut().for_each(|v| v.1 *= k);
        out
    }

    pub fn can_enter(&self, map: i64, company: i64, level: i64) -> bool {
        level
            >= self
                .links
                .level_required(map, Some(company), &self.settings)
    }

    /// The maps next to this one, without the paid or keyed portals.
    pub fn neighbors(&self, map: i64, company: i64) -> Vec<i64> {
        let gates = self.links.gates(map, Some(company)).into_iter();
        gates
            .filter(|g| !g.get("fee").is_some_and(truthy))
            .filter(|g| match g.get("only_company") {
                None | Some(Value::Null) => true,
                Some(c) => c.as_i64() == Some(company),
            })
            .filter_map(|g| g.get("target")?.as_i64())
            .filter(|t| roamed(*t))
            .collect()
    }

    /// The shortest way, both ends included, through maps the pilot may enter.
    pub fn route(&self, from: i64, to: i64, company: i64, level: i64) -> Option<Vec<i64>> {
        let mut before: HashMap<i64, i64> = HashMap::new();
        let mut seen = HashSet::from([from]);
        let mut next = VecDeque::from([from]);
        if from == to {
            return Some(vec![from]);
        }
        while let Some(m) = next.pop_front() {
            for n in self.neighbors(m, company) {
                if seen.contains(&n) || !self.can_enter(n, company, level) {
                    continue;
                }
                seen.insert(n);
                before.insert(n, m);
                if n == to {
                    let mut out = vec![n];
                    let mut at = n;
                    while let Some(m) = before.get(&at) {
                        out.push(*m);
                        at = *m;
                    }
                    out.reverse();
                    return Some(out);
                }
                next.push_back(n);
            }
        }
        None
    }

    /// The number of maps from one to another; 99 without a way.
    pub(crate) fn distance(&self, from: i64, to: i64, company: i64, level: i64) -> usize {
        let route = self.route(from, to, company, level);
        route.map_or(99, |r| r.len())
    }

    /// The rank points of a type of alien.
    pub(crate) fn alien_points(&self, tip: &str) -> f64 {
        let id = match &self.npc["types"][tip]["npc_id"] {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        number(&self.ranks["npc_points"][id]["points"])
    }

    /// The rank points of a pilot's ship.
    pub fn ship_points(&self, ship: &str) -> i64 {
        let row = &self.ranks["ship_points"][ship];
        row["points"].as_i64().unwrap_or(0)
    }

    /// Where pilots of another company are met.
    pub fn pvp_map(&self, map: i64, company: i64) -> bool {
        self.links.company(map) != Some(company)
            || !["X-1", "X-2"].contains(&self.links.map_class(map).as_str())
    }

    // ------------------------------------------------------------ ores
    /// The refinery's prices for this honor.
    pub fn ore_prices(&self, honor: i64, multiplier: f64) -> HashMap<i64, i64> {
        let all = self.items["ores"]["prices"]
            .as_object()
            .into_iter()
            .flatten();
        all.filter_map(|(t, row)| {
            let divisor = number(&row[1]);
            let more = if divisor != 0.0 {
                (honor.max(0) as f64 / divisor).floor()
            } else {
                0.0
            };
            let v = (number(&row[0]) + more).min(number(&row[2]));
            Some((t.parse().ok()?, (v * multiplier).round_ties_even() as i64))
        })
        .collect()
    }

    /// The ores of an alien's cargo box; less on X-1 for a high level.
    pub fn alien_cargo(&self, tip: &str, level: i64, map: Option<i64>) -> Vec<(i64, i64)> {
        let cargo = &self.npc["types"][tip]["cargo"];
        let mut out: Vec<(i64, i64)> = cargo
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(t, n)| Some((t.parse().ok()?, number(n) as i64)))
            .filter(|(_, n)| *n > 0)
            .collect();
        let start = map.is_some_and(|m| self.links.map_class(m) == "X-1");
        if start && self.settings.switch("x1_cargo") {
            let rows = self.combat()["x1_cargo"].as_array();
            let mut rows = rows.into_iter().flatten().rev();
            let share = rows.find(|r| level as f64 >= number(&r[0]));
            let share = share.map_or(1.0, |r| number(&r[1]));
            out.iter_mut()
                .for_each(|(_, n)| *n = (*n as f64 * share) as i64);
            out.retain(|(_, n)| *n > 0);
        }
        out
    }
}

/// The company's base.
pub fn home(company: i64) -> i64 {
    match company {
        2 => 5,
        3 => 9,
        _ => 1,
    }
}

/// The company's stations that buy ore: X-1 and X-8.
pub fn sell_maps(company: i64) -> (i64, i64) {
    match company {
        2 => (5, 24),
        3 => (9, 28),
        _ => (1, 20),
    }
}

/// The shop's standard prices with the World Editor's changes.
fn prices(layout: &Layout, items: &Value, world: &Value) -> HashMap<String, (Currency, f64)> {
    let mut out = HashMap::new();
    let catalog = lo_game::shop_catalog::catalog(layout);
    for i in catalog
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(_, c)| c.as_array())
        .flatten()
    {
        let loot = i["lootId"].as_str().unwrap_or_default().to_string();
        out.insert(loot, (currency(&i["currency"]), number(&i["price"])));
    }
    for (loot, w) in world.as_object().into_iter().flatten() {
        if w["on_sale"] == false {
            out.remove(loot);
        } else if let (Some(price), Some(have)) = (w["price"].as_f64(), out.get_mut(loot)) {
            let paid = &w["currency"];
            *have = (if truthy(paid) { currency(paid) } else { have.0 }, price);
        }
    }
    for (loot, d) in items["drones"].as_object().into_iter().flatten() {
        let first = number(&d["prices"][0]);
        out.insert(loot.clone(), (currency(&d["currency"]), first));
    }
    out
}
