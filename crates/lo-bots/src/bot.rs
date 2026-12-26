//! A bot (`bot/state.py`): its record in the pack's save and what it needs while it runs.
//!
//! The record `k` keeps OpenOrbit's fields; the mood, the relationships and the play style are held apart while the bot runs and go back into
//! it in `save`.

use crate::catalog::{Catalog, Currency, home};
use crate::gear::{Values, new_gear};
use crate::goals::{Goal, Plan};
use crate::number;
use crate::personality::{Emotion, Memory, Mood, clamp};
use crate::playstyle::{PlayState, Style};
use crate::rules::Profile;
use crate::shopping::Candidate;
use lo_core::pyjson;
use lo_core::pyrandom::Random;
use lo_core::pytime;
use lo_save::truthy;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub const BOT_UID_BASE: i64 = 1_800_000_000;
/// The events a bot remembers for its next decisions.
const EVENTS: usize = 30;
/// What founding a clan costs, with some change.
const CLAN_SAVINGS: f64 = 300_000.0 * 1.3;

/// The bots' time: the real one, or the simulation's when the pack's past is played at once.
#[derive(Clone, Default)]
pub struct Clock(Option<Arc<AtomicU64>>);

impl Clock {
    pub fn simulated(at: f64) -> Clock {
        Clock(Some(Arc::new(AtomicU64::new(at.to_bits()))))
    }

    /// Only for a simulated clock.
    pub fn set(&self, at: f64) {
        if let Some(t) = &self.0 {
            t.store(at.to_bits(), Ordering::Relaxed);
        }
    }

    pub fn now(&self) -> f64 {
        self.0
            .as_ref()
            .map_or_else(pytime::now, |t| f64::from_bits(t.load(Ordering::Relaxed)))
    }
}

/// What the bots of a pack share.
#[derive(Clone)]
pub struct Pack {
    pub catalog: Arc<Catalog>,
    pub rules: Arc<Profile>,
    /// What the pack lets its bots do; what is not named is allowed.
    pub permission: Arc<Value>,
    pub clock: Clock,
    /// How fast each company's bots progress.
    pub speed: [f64; 3],
    /// The simple mode: its bots stay on their map.
    pub simple: bool,
}

/// Amounts of EP, credits, uridium and honor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gain {
    pub ep: f64,
    pub credits: f64,
    pub uridium: f64,
    pub honor: f64,
}

impl Gain {
    /// `{ep, credits, uridium, honor}`.
    pub fn of(v: &Value) -> Gain {
        let mut out = Gain::default();
        out.add(v, 1.0);
        out
    }

    /// Adds `n` times the reward of the data.
    pub(crate) fn add(&mut self, v: &Value, n: f64) {
        self.ep += number(&v["ep"]) * n;
        self.credits += number(&v["credits"]) * n;
        self.uridium += number(&v["uridium"]) * n;
        self.honor += number(&v["honor"]) * n;
    }

    pub(crate) fn sum(&mut self, g: &Gain) {
        self.ep += g.ep;
        self.credits += g.credits;
        self.uridium += g.uridium;
        self.honor += g.honor;
    }
}

pub struct Bot {
    pub k: Value,
    pub pack: Pack,
    pub mood: Mood,
    pub memory: Memory,
    /// The static play style (`personality.play`) and how the pilot does now (`k.play`).
    pub style: Style,
    pub play: PlayState,
    pub r: Random,
    pub online: bool,
    pub session_end: f64,
    pub next_login: f64,
    pub next_decision: f64,
    /// Destroyed: back at that time.
    pub dead_until: f64,
    /// Its place among the bots of the pack.
    pub slot: usize,
    /// What it does, since when, and how.
    pub goal: Option<Goal>,
    pub goal_start: f64,
    pub plan: Plan,
    /// The maps still to cross, and when it is on the next one.
    pub en_route: VecDeque<i64>,
    pub en_route_time: f64,
    /// Where it came from (none: its station) and when: the place its ship appears at.
    pub arrival: Option<(Option<i64>, f64)>,
    /// The last step of its life without a ship.
    pub last_step: f64,
    /// Logging off with a ship: it flies to its station or a portal first.
    pub exit_request: Option<f64>,
    pub logout_ready: bool,
    /// Repaired where it was destroyed: 10% of the hull and a short protection.
    pub in_place_repair: bool,
    /// The next look at the modes, and the one it chose.
    pub(crate) next_modes: f64,
    pub(crate) mode: Option<usize>,
    /// No quest until then.
    pub(crate) no_quest_until: f64,
    /// A group of bots breaks up then.
    pub party_until: Option<f64>,
    pub(crate) social: crate::society::Social,
    pub(crate) next_team: f64,
    /// Its reputation in Galactic Strife.
    pub strife: Value,
    /// A ship on a map of the server; without one the bot lives in the abstract simulation.
    pub embodied: bool,
    pub(crate) body: Option<Box<crate::ship::Body>>,
    /// Its hull and shield while it has no ship.
    pub(crate) carry: Option<crate::ship::Carry>,
    /// Its abilities' cooldowns and charges, whatever ship it flies.
    pub(crate) kept: crate::ship::ability::Kept,
    /// The ship must take the new equipment.
    pub refit: bool,
    /// It plays in a player's match.
    pub draft: Option<crate::drafts::Draft>,
    /// Its last word to its team.
    pub(crate) said: f64,
    /// What happened to it, at most `EVENTS`: read by its decisions.
    pub events: Vec<Value>,
    /// Credits won since the last clan tax.
    pub clan_income: i64,
    /// The Precision Targeter runs until then.
    pub targeter_until: f64,
    /// The next look at the Assembly, and at the designs.
    pub(crate) next_assembly: f64,
    pub(crate) next_look: f64,
    /// What the shop offers it, until its equipment changes.
    pub(crate) candidates: Option<Vec<Candidate>>,
    /// Parts of a round spent or won, by item.
    pub(crate) spent_parts: HashMap<String, f64>,
    pub(crate) won_parts: HashMap<String, f64>,
    /// Whether it wants Palladium, and since when it knows.
    pub(crate) palladium_wish: Option<(f64, bool)>,
    value: Option<Values>,
    fractions: [f64; 4],
}

fn fallback(k: &mut Value, key: &str, v: impl FnOnce() -> Value) {
    if k.get(key).is_none() {
        k[key] = v();
    }
}

/// `a + n`, whole when both are.
fn plus(a: &Value, n: &Value) -> Value {
    match (a.as_i64().or(a.is_null().then_some(0)), n.as_i64()) {
        (Some(a), Some(n)) => json!(a + n),
        _ => json!(number(a) + number(n)),
    }
}

impl Bot {
    /// `ship_points`: the rank points of a ship type (`ranks.json`), for the records that did not count them.
    pub fn new(mut k: Value, pack: Pack, ship_points: impl Fn(&str) -> i64) -> Bot {
        let now = pack.clock.now();
        let no = k["no"].as_i64().unwrap_or(0);
        fallback(&mut k, "uid", || json!(BOT_UID_BASE + no));
        fallback(&mut k, "level", || json!(1));
        for a in ["ep", "credits", "uridium", "honor"] {
            fallback(&mut k, a, || json!(0));
        }
        fallback(&mut k, "gear", new_gear);
        fallback(&mut k["gear"], "drone", || json!({}));
        pack.catalog.fix_drones(&mut k["gear"]["drone"]);
        let company = k["company"].as_i64().unwrap_or(1);
        fallback(&mut k, "map", || json!(home(company)));
        for a in ["x", "y"] {
            fallback(&mut k, a, || json!(0));
        }
        for a in ["mood", "memory"] {
            fallback(&mut k, a, || json!({}));
        }
        fallback(&mut k, "clan", || Value::Null);
        fallback(&mut k, "friends", || json!([]));
        for a in ["stats", "rank_history"] {
            fallback(&mut k, a, || json!({}));
        }
        if k["stats"].get("npc_points").is_none() {
            let points = ship_points(k["gear"]["ship"].as_str().unwrap_or_default());
            let stats = &mut k["stats"];
            // 3.7: the mean of the ordinary aliens
            stats["npc_points"] = json!((number(&stats["npc"]) * 3.7).round_ties_even() as i64);
            stats["player_points"] = json!(stats["player"].as_i64().unwrap_or(0) * points);
        }
        fallback(&mut k, "quest", || Value::Null);
        fallback(&mut k, "done", || json!([]));
        fallback(&mut k, "cargo", || json!({}));
        fallback(
            &mut k,
            "stock",
            || json!({"ammunition_laser_lcb-10": 1000, "ammunition_rocket_r-310": 20}),
        );
        for a in ["target", "intent"] {
            fallback(&mut k, a, || Value::Null);
        }
        if number(&k["honor"]) < 0.0 && !truthy(&k["_honor_fix"]) {
            k["honor"] = json!(0);
        }
        k["_honor_fix"] = json!(1);
        k["personality"]["_name"] = k["name"].clone();
        let mut memory = match k["memory"].take() {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        memory.shift_remove("");
        let played = match k["stats"].get("duration_sec") {
            Some(v) => v
                .as_i64()
                .map_or_else(|| pyjson::float_repr(number(v)), |whole| whole.to_string()),
            None => "0".to_string(),
        };
        let name = k["name"].as_str().unwrap_or_default();
        let r = Random::from_str_seed(&format!("{name}|{no}|{played}"));
        let mood = Mood::new(&k["mood"], k["mood_time"].as_f64(), now);
        let style = Style::of(&mut k["personality"]);
        let play = PlayState::load(&k, &style, now);
        Bot {
            mood,
            memory: Memory(memory),
            style,
            play,
            r,
            pack,
            online: false,
            session_end: 0.0,
            next_login: 0.0,
            next_decision: 0.0,
            dead_until: 0.0,
            slot: 0,
            goal: None,
            goal_start: 0.0,
            plan: Plan::default(),
            en_route: VecDeque::new(),
            en_route_time: 0.0,
            arrival: None,
            last_step: now,
            exit_request: None,
            logout_ready: false,
            in_place_repair: false,
            next_modes: 0.0,
            mode: None,
            no_quest_until: 0.0,
            party_until: None,
            social: Default::default(),
            next_team: 0.0,
            strife: Value::Null,
            embodied: false,
            body: None,
            carry: None,
            kept: Default::default(),
            refit: false,
            events: Vec::new(),
            clan_income: 0,
            targeter_until: 0.0,
            draft: None,
            said: f64::NEG_INFINITY,
            next_assembly: 0.0,
            next_look: 0.0,
            candidates: None,
            spent_parts: HashMap::new(),
            won_parts: HashMap::new(),
            palladium_wish: None,
            value: None,
            fractions: [0.0; 4],
            k,
        }
    }

    // ------------------------------------------------------------ shortcuts
    pub fn now(&self) -> f64 {
        self.pack.clock.now()
    }

    pub fn speed(&self) -> f64 {
        self.pack.speed[(self.company() - 1).clamp(0, 2) as usize]
    }

    pub fn catalog(&self) -> &Catalog {
        &self.pack.catalog
    }

    pub fn name(&self) -> &str {
        self.k["name"].as_str().unwrap_or_default()
    }

    pub(crate) fn int(&self, key: &str) -> i64 {
        self.k[key].as_i64().unwrap_or(0)
    }

    pub fn uid(&self) -> i64 {
        self.int("uid")
    }

    pub fn company(&self) -> i64 {
        self.int("company")
    }

    pub fn level(&self) -> i64 {
        self.int("level")
    }

    pub fn map(&self) -> i64 {
        self.int("map")
    }

    pub fn credits(&self) -> i64 {
        self.int("credits")
    }

    pub fn uridium(&self) -> i64 {
        self.int("uridium")
    }

    pub fn gear(&self) -> &Value {
        &self.k["gear"]
    }

    /// The credits or the uridium.
    pub fn money(&self, currency: Currency) -> f64 {
        self.int(currency.key()) as f64
    }

    /// Has it joined the server? Pilots of a growing pack come one by one.
    pub fn registered(&self) -> bool {
        self.k.get("registered").is_none_or(truthy)
    }

    pub fn archetype(&self) -> &str {
        self.k["personality"]["archetype"]
            .as_str()
            .unwrap_or_default()
    }

    pub fn trait_of(&self, name: &str) -> f64 {
        number(&self.k["personality"]["traits"][name])
    }

    pub fn may(&self, what: &str) -> bool {
        self.pack.permission.get(what).is_none_or(truthy)
    }

    /// One more in the statistics.
    pub fn count(&mut self, name: &str, n: impl Into<Value>) {
        let all = &mut self.k["stats"];
        all[name] = plus(&all[name], &n.into());
    }

    pub fn stat(&self, name: &str) -> f64 {
        number(&self.k["stats"][name])
    }

    // ------------------------------------------------------------ worth
    /// The share of the generators that are shields: the clan's order first, then the character.
    pub fn shield_share(&self) -> f64 {
        if let Some(order) = self.k["structure"].as_str().filter(|s| !s.is_empty()) {
            return match order {
                "shield" => 0.95,
                "speed" => 0.3,
                _ => 0.6,
            };
        }
        let hunter = f64::from(self.archetype() == "hunter");
        let bold = self.trait_of("risk") * self.trait_of("aggression");
        clamp(0.85 - 0.45 * bold - 0.15 * hunter, 0.3, 0.95)
    }

    /// A leader without a clan keeps what founding one costs.
    pub fn clan_savings(&self) -> f64 {
        let founds = self.archetype() == "leader"
            && self.k["clan"].is_null()
            && self.level() >= 4
            && self.may("clan")
            && self.may("clan_found");
        if founds { CLAN_SAVINGS } else { 0.0 }
    }

    /// The share a running booster adds.
    pub fn booster_share(&self, kind: &str) -> f64 {
        let e = &self.k["booster"][kind];
        if e.is_array() && number(&e[1]) > self.now() {
            number(&e[0]) / 100.0
        } else {
            0.0
        }
    }

    /// The combat values, with the pack's settings of the aliens and the boosters.
    pub fn value(&mut self) -> Values {
        let mut v = self.base_value();
        let [damage, hp, shield] = ["DAMAGE", "HITPOINTS", "SHIELD"].map(|k| self.booster_share(k));
        v.dps *= 1.0 + damage;
        v.hp *= 1.0 + hp;
        v.shield *= 1.0 + shield;
        v.ehp *= 1.0 + 0.5 * hp + 0.5 * shield;
        v
    }

    fn base_value(&mut self) -> Values {
        if let Some(v) = &self.value {
            return v.clone();
        }
        let mut v = self.pack.catalog.values(self.gear(), self.shield_share());
        let alien = |key| self.pack.rules.multiplier(key, Some("map")).max(0.1);
        v.dps /= alien("npc_hp");
        v.ehp /= alien("npc_damage");
        self.value = Some(v.clone());
        v
    }

    pub fn loadout_changed(&mut self) {
        self.value = None;
        self.candidates = None;
        self.refit = self.embodied;
    }

    // ------------------------------------------------------------ progress
    /// Wins or loses -> has it reached a new level? The parts of a unit add up from one time to the next.
    pub fn earn(&mut self, g: Gain) -> bool {
        let mut whole = [0i64; 4];
        for (i, v) in [g.ep, g.credits, g.uridium, g.honor]
            .into_iter()
            .enumerate()
        {
            let v = v + self.fractions[i];
            whole[i] = v as i64;
            self.fractions[i] = v - whole[i] as f64;
        }
        let [ep, credits, uridium, honor] = whole;
        self.k["ep"] = json!(self.int("ep") + ep);
        if ep > 0 {
            self.pet_gain(ep);
        }
        if credits > 0 && ep > 0 && truthy(&self.k["clan"]) {
            self.clan_income += credits;
        }
        self.k["credits"] = json!((self.credits() + credits).max(0));
        self.k["uridium"] = json!((self.uridium() + uridium).max(0));
        self.k["honor"] = json!(self.int("honor") + honor);
        let level = self.catalog().level_for(self.int("ep") as f64);
        let before = self.level();
        if level == before {
            return false;
        }
        self.k["level"] = json!(level);
        if level > before {
            self.mood.push(Emotion::Morale, 0.2);
            self.mood.push(Emotion::Confidence, 0.05);
            self.event("level", json!({"level": level}));
        }
        level > before
    }

    /// A reward of the game (`npc`, `quest`, `box`): with the pack's settings, its speed and the boosters.
    pub fn reward(&mut self, source: Option<&str>, speed: f64, g: Gain) -> bool {
        let of = |v: f64, key: &str, booster: f64| {
            v * speed * self.pack.rules.multiplier(key, source) * booster
        };
        let paid = Gain {
            ep: of(g.ep, "ep", 1.0 + self.booster_share("EXPERIENCE_POINTS")),
            credits: of(g.credits, "credits", 1.0),
            uridium: of(g.uridium, "uridium", 1.0),
            honor: of(g.honor, "honor", 1.0 + self.booster_share("HONOUR_POINTS")),
        };
        self.earn(paid)
    }

    /// The P.E.T.'s share of the EP, and its level.
    fn pet_gain(&mut self, ep: i64) {
        if !truthy(&self.k["gear"]["pet"]) {
            return;
        }
        let catalog = self.pack.catalog.clone();
        let data = &catalog.items["pet"];
        let share = number(&data["ep_share"]) * catalog.settings.multiplier("pet_ep", None);
        let pet = &mut self.k["gear"]["pet"];
        let has = number(&pet["ep"]) + ep as f64 * share;
        pet["ep"] = json!(has);
        let rows = data["levels"].as_array().map_or(&[][..], Vec::as_slice);
        let level = rows
            .iter()
            .rposition(|r| has >= number(&r["ep"]))
            .map_or(1, |i| i + 1);
        let before = pet["level"].as_u64();
        if before == Some(level as u64) {
            return;
        }
        pet["level"] = json!(level);
        self.loadout_changed();
        if level as u64 > before.unwrap_or(1) {
            self.event("pet_level", json!({"level": level}));
        }
    }

    pub fn pay(&mut self, currency: Currency, amount: f64) -> bool {
        let key = currency.key();
        let has = self.int(key);
        if (has as f64) < amount {
            return false;
        }
        self.k[key] = json!(has - amount as i64);
        self.count(&format!("spend_{key}"), amount as i64);
        true
    }

    // ------------------------------------------------------------ events
    /// Something happened: for its decisions, and its motivation.
    pub fn event(&mut self, kind: &str, fields: Value) {
        self.event_at(kind, self.now(), fields);
    }

    pub fn event_at(&mut self, kind: &str, t: f64, fields: Value) {
        let mut e = json!({"type": kind, "t": t});
        for (k, v) in fields.as_object().into_iter().flatten() {
            e[k] = v.clone();
        }
        self.events.push(e);
        if self.events.len() > EVENTS {
            self.events.remove(0);
        }
        self.on_event(kind, &fields);
    }

    /// A goal somebody asked for: it weighs much in the decision, taken at once.
    pub fn force(&mut self, goal: &str, pay: f64, duration: f64, plan: Value, now: f64) {
        self.k["intent"] =
            json!({"target": goal, "pay": pay, "end_time": now + duration, "plan": plan});
        self.next_decision = now;
    }

    /// The record, ready to be written.
    pub fn save(&mut self) -> &Value {
        self.k["mood"] = self.mood.save();
        self.k["mood_time"] = json!(self.mood.time);
        self.k["memory"] = Value::Object(self.memory.0.clone());
        self.k["play"] = self.play.save();
        &self.k
    }
}
