//! The ships' abilities in the bots' hands (`bot/abilities.py`): when a pilot uses one, what it does while it runs, and its end.

use super::{Act, Body, View};
use crate::abilities::{kinds, used};
use crate::bot::Bot;
use crate::catalog::Catalog;
use crate::crowd::Crowd;
use crate::gear::list;
use crate::number;
use crate::playstyle::{Domain, Quirk};
use crate::stock::HARD_SEC;
use lo_core::{EntityId, PlayerId};
use lo_save::truthy;
use lo_world::Pos;
use lo_world::scene::SeenShip;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};

const PROTECTION: &str = "ability_citadel_protection";
/// The part of its allies' damage a Citadel takes.
const PROTECT_SHARE: f64 = 0.25;
/// The reach of the targeted abilities, and of those for a group.
const RANGE: f64 = 700.0;
const GROUP_RANGE: f64 = 1000.0;
/// The look of an ability without a duration.
const LOOK_SEC: f64 = 1.0;
/// Hyperion's Anchor on a player.
const PVP_SLOW: f64 = 0.4;
const ULTIMATE_CLOAK: i64 = 103;
/// Target Marker, Travel and Protection are drawn by the activation; the beams go to the ally.
const ACTIVATION_ONLY: [i64; 3] = [106, 107, 108];
const BEAMS: [i64; 2] = [101, 104];
const BEAM_LOOK_SEC: f64 = 4.0;
/// Particle Beam: 5 s, a little more damage each second.
const PARTICLE_SEC: f64 = 5.0;
const PARTICLE_FIRST: f64 = 8050.0;
const PARTICLE_MORE: f64 = 6000.0;
const PARTICLE_SLOW: f64 = 0.1;
/// Charge Shot Plus: at the ship, the shot, at each target.
const CHARGE_LOOKS: [i64; 3] = [12, 11, 13];

// How the pilots decide.
const DECIDE_SEC: f64 = 0.9;
const SUPPORT_REACH: f64 = 3000.0;
const SUPPORT_MIN: f64 = 0.45;
const HEAL_SELF_AT: f64 = 0.5;
const HEAL_ALLY_AT: f64 = 0.55;
const SHIELD_AT: f64 = 0.35;
const REACT: (f64, f64) = (0.35, 1.9);
const ALLY_REACT: (f64, f64) = (0.2, 0.9);
const FORGET: f64 = 0.12;
const FORGET_SEC: (f64, f64) = (15.0, 60.0);
const WASTE: f64 = 0.05;
const TRAVEL: f64 = 2200.0;
const AREA_ALIENS: usize = 3;
const FIRE_SEC: f64 = 4.0;
/// The help its group hears of, at most this often.
const SAID_SEC: f64 = 20.0;

static PODS: AtomicI64 = AtomicI64::new(985_001);

type Effect = Map<String, Value>;

/// What a pilot keeps from one ship to the next.
#[derive(Clone, Debug, Default)]
pub(crate) struct Kept {
    ready: HashMap<String, f64>,
    /// Last Stand waits for the lethal hit.
    armed: bool,
    charge: HashMap<String, f64>,
}

impl Kept {
    fn ready_at(&self, item: &str) -> f64 {
        self.ready.get(item).copied().unwrap_or(0.0)
    }
}

/// An ability at work.
#[derive(Clone, Debug)]
struct Running {
    item: String,
    start: f64,
    end: f64,
    last: f64,
    target: Option<u64>,
    ally: Option<u64>,
    /// The look sent: unit, attribute, extra.
    shown: Option<(u64, i64, String)>,
    pod: Option<(i64, Pos)>,
    beam: f64,
    /// The charges it began with.
    spent: f64,
}

/// Damage that comes back every second: Venom's poison, Particle Beam.
#[derive(Clone, Debug)]
struct Dot {
    target: u64,
    next: f64,
    end: f64,
    value: f64,
    increase: f64,
    max: f64,
    left: f64,
    hull: bool,
    slow: Option<String>,
}

#[derive(Clone, Default)]
pub(super) struct Abilities {
    running: Vec<Running>,
    dots: Vec<Dot>,
    /// Shield to give back: when, to whom, how much.
    owed: Vec<(f64, u64, i64)>,
    decide: f64,
    forget: HashMap<String, f64>,
    /// When its pilot reacts to a moment it noticed.
    seen: HashMap<String, f64>,
    next: f64,
    said: f64,
    pub(super) cloaked: bool,
    guard: Guard,
}

/// What the abilities and the effects of a ship change in what it takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guard {
    /// `fixed` speed, or a share more.
    pub fixed: Option<f64>,
    pub speed: f64,
    pub laser_taken: f64,
    pub damage_taken: f64,
    pub shield_damage_taken: f64,
    pub evasion: f64,
    pub mirror: f64,
    pub reflect: bool,
    pub absorb_hp: f64,
    pub undying: f64,
    pub last_stand: bool,
    /// The Citadel that takes a part of its damage.
    pub cover: Option<u64>,
}

impl Default for Guard {
    fn default() -> Guard {
        Guard {
            fixed: None,
            speed: 0.0,
            laser_taken: 0.0,
            damage_taken: 0.0,
            shield_damage_taken: 0.0,
            evasion: 0.0,
            mirror: 0.0,
            reflect: false,
            absorb_hp: 0.0,
            undying: 0.0,
            last_stand: false,
            cover: None,
        }
    }
}

impl Guard {
    pub fn paced(&self, speed: f64) -> f64 {
        self.fixed
            .unwrap_or_else(|| (speed * (1.0 + self.speed)).trunc().max(1.0))
    }

    /// What is left of a hit once everything is off.
    fn kept(&self, laser: bool) -> f64 {
        let taken = if laser { self.laser_taken } else { 0.0 };
        (1.0 + self.damage_taken).max(0.0) * (1.0 + taken).max(0.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Foe {
    Player,
    Bot,
    Alien,
}

/// The moment, as its pilot sees it.
struct Moment {
    hp: f64,
    shield: f64,
    ratio: f64,
    hits: usize,
    pilots: usize,
    target: Option<u64>,
    foe: Option<Foe>,
    distance: f64,
    hard: bool,
    target_hp: f64,
    target_shield: f64,
    fleeing: bool,
    trip: f64,
    fight: bool,
}

impl Moment {
    fn on_pilot(&self) -> bool {
        matches!(self.foe, Some(Foe::Player | Foe::Bot))
    }

    fn worth(&self) -> bool {
        self.on_pilot() || self.hard
    }
}

/// An ability used now: at whom, for whom.
#[derive(Clone, Copy)]
struct Wish {
    target: Option<u64>,
    ally: Option<u64>,
}

const SELF: Option<Wish> = Some(Wish {
    target: None,
    ally: None,
});

fn at(target: Option<u64>) -> Option<Wish> {
    target.map(|_| Wish { target, ally: None })
}

impl Catalog {
    /// The row of a ship: its design's own if it has one.
    fn ability_row(&self, gear: &Value) -> &Value {
        let ship = gear["ship"].as_str().unwrap_or_default();
        let design = gear["design"].as_str().unwrap_or_default();
        let own = design
            .strip_prefix(ship)
            .is_some_and(|d| d.starts_with("_design_"));
        let row = Some(&self.abilities[design]).filter(|r| own && truthy(r));
        row.unwrap_or(&self.abilities[ship])
    }

    fn ability(&self, item: &str) -> &Value {
        &self.ability_items[item]
    }

    pub(super) fn abilities_of(&self, gear: &Value) -> Vec<String> {
        list(&self.ability_row(gear)["skills"])
            .iter()
            .filter_map(Value::as_str)
            .filter(|i| used(i) && !kinds(i).is_empty() && truthy(self.ability(i)))
            .map(str::to_string)
            .collect()
    }

    fn ability_effect(&self, gear: &Value, item: &str) -> Effect {
        let own = &self.ability_row(gear)["special"][item]["effect"];
        let mut e = self.ability(item)["effect"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        e.extend(own.as_object().cloned().unwrap_or_default());
        e
    }

    fn ability_factor(&self, gear: &Value, item: &str, key: &str) -> f64 {
        let k = &self.ability_row(gear)["multipliers"][item][key];
        k.as_f64().unwrap_or(1.0)
    }

    fn ability_time(&self, gear: &Value, item: &str, key: &str, factor: &str) -> f64 {
        let own = self.ability_row(gear)["special"][item][key].as_f64();
        own.unwrap_or_else(|| {
            number(&self.ability(item)[key]) * self.ability_factor(gear, item, factor)
        })
    }

    fn ability_sec(&self, gear: &Value, item: &str) -> f64 {
        self.ability_time(gear, item, "duration_sec", "duration")
    }
}

fn flag(e: &Effect, key: &str) -> bool {
    e.get(key).is_some_and(truthy)
}

fn value(e: &Effect, key: &str) -> f64 {
    e.get(key).map_or(0.0, number)
}

fn toggles(row: &Value) -> bool {
    truthy(&row["toggle"])
}

impl Bot {
    fn ability_cooldown(&self, item: &str) -> f64 {
        let c = self.catalog();
        c.ability_time(self.gear(), item, "cooldown_sec", "cooldown")
            * self.pack.rules.multiplier("skill_cooldown", Some("skill"))
    }

    /// The bonuses of what runs (`mods`).
    fn ability_mods(&self, body: &Body, now: f64) -> HashMap<String, f64> {
        let mut out: HashMap<String, f64> = HashMap::new();
        let hull = body.max_hp.max(1.0);
        for s in body.ab.running.iter().filter(|s| now < s.end) {
            let e = self.catalog().ability_effect(self.gear(), &s.item);
            let mut add = |k: &str, v: f64| *out.entry(k.to_string()).or_default() += v;
            let rows = |v: Option<&Value>| {
                let rows = v.and_then(Value::as_object).into_iter().flatten();
                rows.map(|(k, v)| (k.clone(), number(v)))
                    .collect::<Vec<_>>()
            };
            // Berserk: each percent of the hull that is lost is one more of laser damage
            if e.contains_key("rage_hp") {
                add(
                    "laser",
                    (1.0 - body.hp / hull).max(0.0) * value(&e, "rage_hp"),
                );
            }
            for (k, v) in rows(e.get("reverse")) {
                add(&k, v);
            }
            for (k, v) in rows(e.get("cargo").map(|c| &c["mods"])) {
                add(&k, v * s.spent);
            }
            for (k, v) in rows(e.get("mods")) {
                if k == "fixed_speed" {
                    let known = out.get(&k).copied().unwrap_or(v);
                    out.insert(k, known.min(v));
                } else {
                    *out.entry(k).or_default() += v;
                }
            }
        }
        out
    }

    /// One key of the effects that run.
    fn ability_key(&self, body: &Body, key: &str, now: f64) -> Option<Value> {
        let mut on = body.ab.running.iter().filter(|s| now < s.end);
        on.find_map(|s| {
            let e = self.catalog().ability_effect(self.gear(), &s.item);
            e.get(key).filter(|v| truthy(v)).cloned()
        })
    }

    /// `out_factor`: its own shots.
    pub(super) fn ability_shots(&self, body: &Body, weapon: &str, now: f64) -> f64 {
        let foreign = body.effects.mods(now);
        if body.ab.running.is_empty() && foreign.is_empty() {
            return 1.0;
        }
        let m = self.ability_mods(body, now);
        let get = |k: &str| m.get(k).copied().unwrap_or(0.0) + foreign.get(k).map_or(0.0, number);
        let usual = 1.0 + get(if weapon == "laser" { "laser" } else { "rocket" });
        let more = if weapon == "launcher" {
            get("launcher_damage")
        } else {
            0.0
        };
        (usual + more).max(0.0)
    }

    /// Rapid Fire: the seconds between two rockets.
    pub(super) fn rapid_fire(&self, body: &Body, now: f64) -> Option<f64> {
        let ms = self.ability_key(body, "rocket_cooldown_ms", now)?;
        Some(number(&ms) / 1000.0)
    }

    /// The looks a client that meets the ship now must see.
    pub fn ability_looks(&self, now: f64) -> (Vec<Value>, Vec<(String, Value)>) {
        let (mut modifiers, mut msgs) = (Vec::new(), Vec::new());
        let Some(body) = &self.body else {
            return (modifiers, msgs);
        };
        let uid = self.uid() as u64;
        for mut m in body.gadgets.looks(self.catalog(), uid, now) {
            m["_"] = json!("VisualModifierCommand");
            modifiers.push(m);
        }
        for s in body.ab.running.iter().filter(|s| now < s.end) {
            let look = &self.catalog().ability(&s.item)["visual"];
            if let Some((unit, attr, extra)) = &s.shown {
                if *unit == uid {
                    let mut m = modifier(look, *unit, *attr, extra, true);
                    m["_"] = json!("VisualModifierCommand");
                    modifiers.push(m);
                }
            } else if let Some(e) = look["effect"].as_i64().filter(|e| *e != 1) {
                msgs.push(line(skill_line("A", e, 1, uid, s.target)));
            } else if let Some(l @ (107 | 108)) = look["launch"].as_i64() {
                msgs.push(activation(l, uid, uid));
            }
        }
        (modifiers, msgs)
    }
}

/// An old text message, for the server's task to translate.
pub const LINE: &str = "LegacyModule";

fn line(text: String) -> (String, Value) {
    (LINE.to_string(), json!(text))
}

fn skill_line(op: &str, effect: i64, long: i64, uid: u64, target: Option<u64>) -> String {
    let to = target.map_or(String::new(), |t| format!("|{t}"));
    format!("0|n|SD|{op}|{effect}|{long}|{uid}{to}")
}

fn activation(id: i64, uid: u64, whom: u64) -> (String, Value) {
    (
        "AbilityEffectActivationCommand".to_string(),
        json!({"selectedAbilityId": id, "activatorId": uid, "isPersistent": true, "targetIds": [whom]}),
    )
}

fn modifier(look: &Value, unit: u64, attr: i64, extra: &str, on: bool) -> Value {
    json!({"userId": unit, "modifier": look["appearance"], "attribute": attr, "additionalAttribute": extra, "count": 0,
           "activated": on})
}

fn effect_visual(kind: i64, from: u64, to: Vec<u64>) -> (String, Value) {
    (
        "PlayVisualEffectCommand".to_string(),
        json!({"activatorId": from, "targetIds": to, "visualEffect": kind}),
    )
}

impl Body {
    fn show(&mut self, msgs: Vec<(String, Value)>) {
        let acts = msgs.into_iter().map(|(name, data)| Act::Show(name, data));
        self.acts.extend(acts);
    }

    pub(super) fn guard(&self) -> Guard {
        self.ab.guard
    }

    fn runs(&self, item: &str) -> bool {
        self.ab.running.iter().any(|s| s.item == item)
    }

    pub(super) fn owes(&mut self, now: f64) {
        let (due, later) = self.ab.owed.drain(..).partition(|o| o.0 <= now);
        self.ab.owed = later;
        let due: Vec<(f64, u64, i64)> = due;
        let acts = due.into_iter().map(|(_, target, shield)| Act::Mend {
            target,
            hp: 0,
            shield,
        });
        self.acts.extend(acts);
    }
}

impl Crowd {
    /// Is this ship on the bot's side: its group, its clan, whom it escorts or who escorts it?
    fn is_ally(&self, i: usize, body: &Body, s: &SeenShip, now: f64) -> bool {
        let b = &self.bots[i];
        let uid = s.player.0 as i64;
        if uid == b.uid() || !s.alive || s.gone {
            return false;
        }
        if self.battle_of(i).is_some() {
            return s.faction == b.company();
        }
        let led = body.escorts(now) == Some(s.player.0);
        let grouped = || led || self.group_of(i).is_some_and(|g| g.contains(&uid));
        match self.pilot_of(s.player.0) {
            Some(o) => {
                let o = &self.bots[o];
                let clan = b.in_clan() && b.int("clan") == o.int("clan");
                let follows = |x: &Body| x.escorts(now) == Some(b.uid() as u64);
                let follows = o.body.as_deref().is_some_and(follows);
                o.company() == b.company() && (clan || follows || grouped())
            }
            None => b.in_clan() && b.int("clan") == s.clan || grouped(),
        }
    }

    /// The ally most in need within reach: of hull, or of shield.
    #[allow(clippy::too_many_arguments)]
    fn needy<'a>(
        &self,
        i: usize,
        body: &Body,
        v: &View<'a>,
        reach: f64,
        shield: bool,
        below: f64,
        hit: bool,
    ) -> Option<&'a SeenShip> {
        let share = |s: &SeenShip| match shield {
            true => s.shield as f64 / s.max_shield.max(1) as f64,
            false => s.hp as f64 / s.max_hp.max(1) as f64,
        };
        let under_fire = |s: &SeenShip| match self.pilot_of(s.player.0) {
            Some(o) => self.bots[o]
                .body
                .as_ref()
                .is_some_and(|b| b.attackers.iter().any(|a| v.now - a.1 < FIRE_SEC)),
            None => v
                .scene
                .aliens
                .iter()
                .any(|a| a.engaged == Some(s.player) && a.at.distance(s.at) < RANGE),
        };
        let ships = v.scene.ships.iter();
        ships
            .filter(|s| s.at.distance(body.at) <= reach && share(s) < below)
            .filter(|s| self.is_ally(i, body, s, v.now) && (!hit || under_fire(s)))
            .min_by(|a, b| share(a).total_cmp(&share(b)))
    }

    /// Those it may hit around a point.
    fn enemies(&self, i: usize, body: &Body, v: &View, at: Pos, radius: f64) -> Vec<(u64, Foe)> {
        let me = self.bots[i].uid() as u64;
        let mut out = Vec::new();
        for s in &v.scene.ships {
            let uid = s.player.0;
            if uid == me || s.at.distance(at) > radius || !self.may_attack(i, body, v, s) {
                continue;
            }
            if self.pilot_of(uid).is_some() {
                out.push((uid, Foe::Bot));
            } else if s.faction != self.bots[i].company() {
                out.push((uid, Foe::Player));
            }
        }
        let aliens = v.scene.aliens.iter();
        let aliens = aliens.filter(|a| !a.friendly && !a.hidden && a.at.distance(at) <= radius);
        out.extend(aliens.map(|a| (a.id.0, Foe::Alien)));
        out
    }

    fn harm(&self, i: usize, body: &mut Body, v: &View, uid: u64, damage: f64, hull: bool) {
        let alien = v.scene.alien(EntityId(uid));
        let ship = v.scene.ship(PlayerId(uid));
        let may = match (alien, ship) {
            (Some(a), _) => !a.friendly,
            (None, Some(s)) => self.may_attack(i, body, v, s),
            _ => false,
        };
        if may && damage >= 1.0 {
            body.acts.push(Act::Blast {
                target: uid,
                damage: damage as i64,
                hull,
            });
        }
    }

    /// Its ship's protection now; the server's task learns when it changes.
    pub(super) fn guard(&mut self, i: usize, body: &mut Body, v: &View) {
        let now = v.now;
        let b = &self.bots[i];
        let cover = v.scene.ship(PlayerId(b.uid() as u64)).and_then(|own| {
            let mut near = v.scene.ships.iter().filter(|s| {
                s.player != own.player && s.at.distance(own.at) <= GROUP_RANGE && s.alive
            });
            near.find(|s| {
                let o = self.pilot_of(s.player.0);
                o.is_some_and(|o| {
                    let covers = self.bots[o].body.as_ref();
                    covers.is_some_and(|b| b.runs(PROTECTION) && self.is_ally(o, b, own, now))
                })
            })
        });
        let cover = cover.map(|s| s.player.0);
        let foreign = body.effects.mods(now);
        let armed = b.catalog().abilities_of(b.gear()).into_iter().any(|a| {
            b.kept.armed
                && now >= b.kept.ready_at(&a)
                && flag(&b.catalog().ability_effect(b.gear(), &a), "last_stand")
        });
        let mut new = Guard {
            cover,
            last_stand: armed,
            ..Guard::default()
        };
        let m = b.ability_mods(body, now);
        let get = |k: &str| m.get(k).copied().unwrap_or(0.0);
        let taken = |k: &str| get(k) + foreign.get(k).map_or(0.0, number);
        new.fixed = m.get("fixed_speed").copied();
        new.speed = get("speed");
        new.laser_taken = taken("laser_taken");
        new.damage_taken = taken("damage_taken");
        new.shield_damage_taken = taken("shield_damage_taken");
        new.evasion = get("evasion");
        if cover.is_some() {
            new.damage_taken = (1.0 + new.damage_taken).max(0.0) * (1.0 - PROTECT_SHARE) - 1.0;
        }
        let key = |k: &str| b.ability_key(body, k, now);
        new.mirror = key("mirror").map_or(0.0, |v| number(&v));
        new.reflect = key("reflect_laser").is_some();
        new.absorb_hp = key("absorb_hp").map_or(0.0, |v| number(&v));
        new.undying = key("undying").map_or(0.0, |v| number(&v));
        if body.ab.guard != new {
            body.ab.guard = new;
            self.bots[i].refit = true;
        }
    }

    /// A pilot hit it: its protections answer (`player_hit`), a Citadel takes its part.
    pub fn bot_wounded(&mut self, i: usize, by: u64, damage: i64, laser: bool) {
        let Some(g) = self.bots[i].body.as_ref().map(|b| b.ab.guard) else {
            return;
        };
        let raw = damage as f64 / g.kept(laser).max(0.05);
        let mut acts = Vec::new();
        if let Some(citadel) = g.cover {
            acts.push(Act::Suffer {
                target: citadel,
                damage: (raw * PROTECT_SHARE) as i64,
            });
        }
        // Two mirrors do not answer each other.
        let other = self.pilot_of(by).and_then(|o| self.bots[o].body.as_ref());
        let answers = other.is_none_or(|b| b.ab.guard.mirror == 0.0 && !b.ab.guard.reflect);
        let back = if g.mirror > 0.0 {
            raw * g.mirror
        } else if g.reflect && laser {
            raw - damage as f64
        } else {
            0.0
        };
        if back >= 1.0 && answers {
            acts.push(Act::Blast {
                target: by,
                damage: back as i64,
                hull: false,
            });
        }
        if let Some(body) = &mut self.bots[i].body {
            body.acts.extend(acts);
        }
    }

    /// The map kept the ship from its end: Volt Back-up, or Last Stand.
    pub fn bot_saved(&mut self, i: usize, last_stand: bool, now: f64) {
        let b = &mut self.bots[i];
        let Some(mut body) = b.body.take() else {
            return;
        };
        let key = if last_stand { "last_stand" } else { "undying" };
        let items = b.catalog().abilities_of(b.gear());
        let has = |i: &&String| flag(&b.catalog().ability_effect(b.gear(), i), key);
        let item = items.iter().find(has).cloned();
        if let Some(item) = item {
            if last_stand {
                let ready = now + b.ability_cooldown(&item);
                b.kept.armed = false;
                b.kept.ready.insert(item.clone(), ready);
                let look = b.catalog().ability(&item)["visual"].clone();
                let uid = b.uid() as u64;
                let on = |on| modifier(&look, uid, 0, "", on);
                body.show(vec![("VisualModifierCommand".into(), on(true))]);
                body.acts.push(Act::Later(
                    2.0 * LOOK_SEC,
                    "VisualModifierCommand".into(),
                    on(false),
                ));
            } else {
                b.end_ability(&mut body, &item, now, true);
            }
        }
        self.bots[i].body = Some(body);
    }

    /// Hidden by its own ability or its CPU?
    pub fn is_cloaked(&self, i: usize) -> bool {
        let body = self.bots[i].body.as_ref();
        body.is_some_and(|b| b.ab.cloaked || b.gadgets.hidden)
    }

    // ------------------------------------------------------------ over time
    pub(super) fn abilities_step(&mut self, i: usize, body: &mut Body, v: &View) {
        let now = v.now;
        body.owes(now);
        self.dots(i, body, v);
        if body.ab.running.is_empty() || now < body.ab.next {
            return;
        }
        body.ab.next = now + 0.25;
        let items: Vec<String> = body.ab.running.iter().map(|s| s.item.clone()).collect();
        for item in items {
            self.ability_step(i, body, v, &item);
        }
    }

    fn ability_step(&mut self, i: usize, body: &mut Body, v: &View, item: &str) {
        let now = v.now;
        let Some(n) = body.ab.running.iter().position(|s| s.item == item) else {
            return;
        };
        let s = body.ab.running[n].clone();
        let catalog = self.pack.catalog.clone();
        let e = catalog.ability_effect(self.bots[i].gear(), item);
        if now >= s.end {
            return self.finish(i, body, v, item, false);
        }
        if flag(&e, "cloak") && !body.ab.cloaked {
            // it fired
            return self.finish(i, body, v, item, true);
        }
        if now - s.last < 1.0 {
            return;
        }
        body.ab.running[n].last = now;
        let d = self.bots[i].value();
        let sec = catalog.ability_sec(self.bots[i].gear(), item).max(1.0);
        for (key, hull) in [("hp_repair", true), ("shield_repair", false)] {
            if !e.contains_key(key) || (!hull && e.contains_key("hp_repair")) {
                continue;
            }
            let k = catalog.ability_factor(self.bots[i].gear(), item, "effect");
            let own = value(&e, key) * k / sec;
            let own = if hull {
                (0, own.min(d.hp - body.hp).max(0.0) as i64)
            } else {
                (own.min(d.shield - body.shield).max(0.0) as i64, 0)
            };
            body.hp += own.1 as f64;
            body.shield += own.0 as f64;
            body.acts.push(Act::Heal {
                hp: own.1,
                shield: own.0,
            });
            if item.starts_with("ability_aegis") {
                let part = match item {
                    "ability_aegis_hp-repair" => 280_000.0,
                    "ability_aegis_shield-repair" => 125_000.0,
                    _ => value(&e, key),
                } / sec;
                let at = s.pod.map_or(body.at, |p| p.1);
                let near = v.scene.ships.iter().filter(|o| {
                    let chosen = s.pod.is_some() || s.ally == Some(o.player.0);
                    chosen && o.at.distance(at) <= GROUP_RANGE && self.is_ally(i, body, o, now)
                });
                let near: Vec<&SeenShip> = near.collect();
                for o in near {
                    self.mend(i, body, o, part, hull, now);
                }
            }
            let launch = catalog.ability(item)["visual"]["launch"].as_i64();
            if let (Some(l), Some(ally)) = (launch.filter(|l| BEAMS.contains(l)), s.ally)
                && now - s.beam >= BEAM_LOOK_SEC
            {
                body.ab.running[n].beam = now;
                let uid = self.bots[i].uid() as u64;
                body.show(vec![activation(l, uid, ally)]);
            }
        }
        if let Some(z) = e.get("area_damage").filter(|z| truthy(&z["per_second"])) {
            let share = number(&z["laser_share"]);
            let laser = if share > 0.0 {
                let b = &self.bots[i];
                let c = b.catalog();
                c.outfit(b.gear(), b.shield_share())
                    .lasers
                    .iter()
                    .sum::<f64>()
                    * share
            } else {
                0.0
            };
            let damage = number(&z["per_second"]) + laser;
            for (uid, _) in self.enemies(i, body, v, body.at, number(&z["radius"])) {
                self.harm(i, body, v, uid, damage, false);
            }
        }
        if e.contains_key("shield_melt") {
            let lost = (d.shield * value(&e, "shield_melt")).min(body.shield);
            body.shield -= lost;
            body.acts.push(Act::Heal {
                hp: 0,
                shield: -(lost as i64),
            });
            if body.shield <= 0.0 && flag(&e, "close_at_zero") {
                return self.finish(i, body, v, item, true);
            }
        }
        if let Some(r) = e.get("reload") {
            let far = s.target.and_then(|t| self.place_of(t, v));
            let far = far.is_none_or(|p| p.distance(body.at) > RANGE);
            if far || number(&r["per_second"]) * (now - s.start) >= number(&r["maximum"]) {
                self.finish(i, body, v, item, true);
            }
        }
    }

    fn dots(&mut self, i: usize, body: &mut Body, v: &View) {
        let now = v.now;
        for mut d in std::mem::take(&mut body.ab.dots) {
            if now >= d.end || d.left <= 0.0 || self.place_of(d.target, v).is_none() {
                continue;
            }
            if now >= d.next {
                d.next += 1.0;
                let damage = d.value.min(d.left);
                d.left -= damage;
                d.value = (d.value + d.increase).min(d.max);
                self.harm(i, body, v, d.target, damage, d.hull);
                if let Some(item) = &d.slow {
                    let slow = json!(PARTICLE_SLOW);
                    body.afflict(d.target, "slow", 1.5, slow, item);
                }
            }
            body.ab.dots.push(d);
        }
    }

    /// Repairs an ally: what is missing at most.
    fn mend(&mut self, i: usize, body: &mut Body, o: &SeenShip, part: f64, hull: bool, now: f64) {
        let (have, most) = if hull {
            (o.hp, o.max_hp)
        } else {
            (o.shield, o.max_shield)
        };
        let n = (part as i64).min(most - have).max(0);
        if n == 0 {
            return;
        }
        let (hp, shield, kind) = if hull { (n, 0, "HPT") } else { (0, n, "SHD") };
        let target = o.player.0;
        body.acts.push(Act::Mend { target, hp, shield });
        let uid = self.bots[i].uid();
        let text = format!("0|A|HL|{uid}|{target}|{kind}|{}|{n}", have + n);
        body.show(vec![line(text)]);
        let b = &mut self.bots[i];
        b.count("ability_heal", n);
        self.helped(i, body, &o.name, now);
    }

    fn helped(&mut self, i: usize, body: &mut Body, who: &str, now: f64) {
        if now - body.ab.said >= SAID_SEC {
            body.ab.said = now;
            self.bots[i].event_at("team", now, json!({"sub": "healed", "who": who}));
        }
    }

    // ------------------------------------------------------------ activation and end
    fn cast(&mut self, i: usize, body: &mut Body, v: &View, item: &str, wish: Wish) -> bool {
        let now = v.now;
        let catalog = self.pack.catalog.clone();
        let row = catalog.ability(item).clone();
        let e = catalog.ability_effect(self.bots[i].gear(), item);
        let toggle = toggles(&row);
        if now < self.bots[i].kept.ready_at(item) || body.runs(item) && !toggle {
            return false;
        }
        if flag(&e, "last_stand") {
            self.bots[i].kept.armed = true;
            return true;
        }
        let Wish { target, ally } = wish;
        let spot = target.and_then(|t| self.place_of(t, v));
        if truthy(&row["targeted"]) {
            let reach = if flag(&e, "teleport_to_target") {
                number(&catalog.combat()["sight_range"])
            } else {
                RANGE
            };
            if spot.is_none_or(|p| p.distance(body.at) > reach) {
                return false;
            }
        }
        let b = &mut self.bots[i];
        let uid = b.uid() as u64;
        let (sec, cooldown) = (
            catalog.ability_sec(b.gear(), item),
            b.ability_cooldown(item),
        );
        if toggle && body.runs(item) {
            b.kept.ready.insert(item.to_string(), now + cooldown);
            b.end_ability(body, item, now, false);
            return true;
        }
        let end = match (toggle, sec > 0.0) {
            (true, _) => f64::INFINITY,
            (_, true) => now + sec,
            _ => now + LOOK_SEC,
        };
        let ready = now + if toggle { 0.0 } else { sec } + cooldown;
        b.kept.ready.insert(item.to_string(), ready);
        let mut s = Running {
            item: item.to_string(),
            start: now,
            end,
            last: now - 1.0,
            target,
            ally,
            shown: None,
            pod: None,
            beam: now,
            spent: 0.0,
        };
        if e.contains_key("cargo") {
            s.spent = b.kept.charge.remove(item).unwrap_or(0.0);
        }
        let mut healed = Vec::new();
        if e.contains_key("hp_percent") {
            // Nano-Cluster: at once, the ship and its allies
            let k = value(&e, "hp_percent") * catalog.ability_factor(b.gear(), item, "effect");
            let d = b.value();
            let hp = (d.hp * k).min(d.hp - body.hp).max(0.0);
            body.hp += hp;
            body.acts.push(Act::Heal {
                hp: hp as i64,
                shield: 0,
            });
            let near = v.scene.ships.iter();
            let near = near
                .filter(|o| o.at.distance(body.at) <= GROUP_RANGE && self.is_ally(i, body, o, now));
            let near: Vec<&SeenShip> = near.collect();
            for o in near {
                if o.hp < o.max_hp {
                    healed.push(o.player.0);
                }
                self.mend(i, body, o, o.max_hp as f64 * k, true, now);
            }
        }
        if let (Some(t), Some(p)) = (target, spot) {
            self.on_target(i, body, v, item, &e, sec, (t, p));
        }
        if e.contains_key("draw_fire") {
            let radius = value(&e, "draw_fire");
            body.acts.push(Act::Draw(radius));
            for (o, foe) in self.enemies(i, body, v, body.at, radius) {
                let o = self.pilot_of(o).filter(|_| foe == Foe::Bot);
                if let Some(b) = o.and_then(|o| self.bots[o].body.as_mut()) {
                    b.target = Some(uid);
                }
            }
        }
        if flag(&e, "cloak") {
            body.ab.cloaked = true;
            self.bots[i].count("hidden", 1);
        }
        if e.contains_key("rocket_cooldown_ms") {
            body.next_rocket = now;
        }
        if item.starts_with("ability_hecate") {
            let target = target.or(body.target);
            body.ab.dots.extend(target.map(|target| Dot {
                target,
                next: now + 1.0,
                end: now + PARTICLE_SEC,
                value: PARTICLE_FIRST,
                increase: PARTICLE_MORE,
                max: f64::INFINITY,
                left: f64::INFINITY,
                hull: false,
                slow: Some(item.to_string()),
            }));
        }
        let b = &mut self.bots[i];
        let msgs = b.look_on(body, &row, &mut s, &healed);
        body.show(msgs);
        body.ab.running.push(s);
        b.count("ability", 1);
        if let Some(o) = ally.filter(|_| healed.is_empty() && !item.starts_with("ability_aegis"))
            && let Some(o) = v.scene.ship(PlayerId(o))
        {
            self.helped(i, body, &o.name, now);
        }
        true
    }

    /// What an ability does to its target.
    #[allow(clippy::too_many_arguments)]
    fn on_target(
        &mut self,
        i: usize,
        body: &mut Body,
        v: &View,
        item: &str,
        e: &Effect,
        sec: f64,
        (t, at): (u64, Pos),
    ) {
        let now = v.now;
        let alien = v.scene.alien(EntityId(t));
        let skill = |key: &str, v: f64| {
            let mut mods = Map::new();
            mods.insert(key.to_string(), json!(v));
            json!({"mods": mods})
        };
        if e.contains_key("target_shield_damage") {
            let k = value(e, "target_shield_damage");
            match alien {
                Some(_) => body.afflict(t, "shield_damage_taken", sec, json!(k), item),
                None => {
                    let mods = skill("shield_damage_taken", k - 1.0);
                    body.afflict(t, "skill", sec, mods, item);
                }
            }
        }
        if let Some(z) = e.get("poison") {
            body.ab.dots.push(Dot {
                target: t,
                next: now,
                end: now + sec + 1.0,
                value: number(&z["first"]),
                increase: number(&z["increase"]),
                max: number(&z["max_count"]),
                left: number(&z["total"]),
                hull: true,
                slow: None,
            });
        }
        if e.contains_key("target_damage") {
            let k = value(e, "target_damage");
            match alien {
                Some(_) => body.afflict(t, "damage_bonus", sec, json!(k), item),
                None => body.afflict(t, "skill", sec, skill("damage_taken", k), item),
            }
        }
        if e.contains_key("target_shield_off") {
            // Shield Disarray: given back at the end
            let shield = alien.map(|a| a.shield);
            let shield = shield.or_else(|| v.scene.ship(PlayerId(t)).map(|s| s.shield));
            let off = (shield.unwrap_or(0) as f64 * value(e, "target_shield_off")) as i64;
            body.acts.push(Act::Mend {
                target: t,
                hp: 0,
                shield: -off,
            });
            body.ab.owed.push((now + sec.max(LOOK_SEC), t, off));
        }
        if let Some(every) = e.get("target_fire_interval") {
            body.afflict(t, "shot_disrupted", sec, every.clone(), item);
        }
        if flag(e, "teleport_to_target") {
            let to = Pos::new(at.x.trunc(), at.y.trunc());
            (body.at, body.goal) = (to, None);
            body.acts.push(Act::Jump(to));
        }
        if e.contains_key("target_freeze") {
            body.afflict(t, "frozen", value(e, "target_freeze"), json!(1.0), item);
        }
        if e.contains_key("target_slow") {
            body.afflict(t, "slow", sec, e["target_slow"].clone(), item);
        }
        if let Some(z) = e.get("area_slow") {
            for (uid, foe) in self.enemies(i, body, v, at, number(&z["radius"])) {
                let k = match foe {
                    Foe::Player => json!(PVP_SLOW),
                    _ => z["ratio"].clone(),
                };
                body.afflict(uid, "slow", sec, k, item);
            }
        }
        if let Some(z) = e.get("chain_damage") {
            self.chain(i, body, v, item, z, t);
        }
        if let Some(u) = e.get("triangle_blast") {
            // three blasts in a triangle behind the target
            let d = at.distance(body.at);
            let d = if d == 0.0 { 1.0 } else { d };
            let (ux, uy) = ((at.x - body.at.x) / d, (at.y - body.at.y) / d);
            let gap = number(&u["distance"]);
            for (along, side) in [(1.0, 0.0), (2.0, 1.0), (2.0, -1.0)] {
                let x = at.x + (along * ux - side * uy) * gap;
                let y = at.y + (along * uy + side * ux) * gap;
                for (uid, _) in self.enemies(i, body, v, Pos::new(x, y), number(&u["radius"])) {
                    self.harm(i, body, v, uid, number(&u["damage"]), false);
                }
            }
        }
    }

    /// Voltage Link: the target, then the nearest one, a little more each time.
    fn chain(&mut self, i: usize, body: &mut Body, v: &View, item: &str, z: &Value, first: u64) {
        let mut hit: Vec<u64> = Vec::new();
        let mut damage = number(&z["first"]);
        let mut next = Some(first);
        while let Some(t) = next.filter(|_| hit.len() < number(&z["target"]) as usize) {
            hit.push(t);
            body.afflict(t, "frozen", 1.0, json!(1.0), item);
            self.harm(i, body, v, t, damage, false);
            damage *= 1.0 + number(&z["increase"]);
            let Some(at) = self.place_of(t, v) else { break };
            let near = self.enemies(i, body, v, at, number(&z["range"]));
            let near = near.into_iter().filter(|n| !hit.contains(&n.0));
            let near = near.filter_map(|n| Some((n.0, self.place_of(n.0, v)?.distance(at))));
            next = near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|n| n.0);
        }
        let b = &mut self.bots[i];
        for a in b.catalog().abilities_of(b.gear()) {
            let e = b.catalog().ability_effect(b.gear(), &a);
            if let Some(c) = e.get("cargo").filter(|c| c["source"] == "chain") {
                let n = b.kept.charge.entry(a).or_default();
                *n = (*n + hit.len() as f64 - 1.0).min(number(&c["maximum"]));
            }
        }
    }

    /// An ability ends: a Charge Shot strikes, Weaken Shields takes a part of its own shield.
    fn finish(&mut self, i: usize, body: &mut Body, v: &View, item: &str, early: bool) {
        let Some(s) = body.ab.running.iter().find(|s| s.item == item).cloned() else {
            return;
        };
        self.bots[i].end_ability(body, item, v.now, early);
        let e = self.bots[i]
            .catalog()
            .ability_effect(self.bots[i].gear(), item);
        if let (Some(r), Some(t)) = (e.get("reload"), s.target)
            && let Some(at) = self.place_of(t, v)
        {
            let damage = number(&r["maximum"]).min(number(&r["per_second"]) * (v.now - s.start));
            let mut hit = vec![t];
            if truthy(&r["split_radius"]) {
                let near = self.enemies(i, body, v, at, number(&r["split_radius"]));
                hit.extend(near.into_iter().map(|n| n.0).filter(|u| *u != t));
            }
            if self.pack.catalog.ability(item)["visual"]["appearance"] == 147 {
                let uid = self.bots[i].uid() as u64;
                let [out, shot, burst] = CHARGE_LOOKS;
                let mut msgs = vec![
                    effect_visual(out, uid, vec![]),
                    effect_visual(shot, uid, vec![t]),
                ];
                msgs.extend(hit.iter().map(|u| effect_visual(burst, *u, vec![])));
                body.show(msgs);
            }
            let part = damage / hit.len() as f64;
            for u in hit {
                self.harm(i, body, v, u, part, false);
            }
        }
        if e.contains_key("shield_loss") {
            let lost = (body.shield * value(&e, "shield_loss")) as i64;
            body.shield -= lost as f64;
            body.acts.push(Act::Heal {
                hp: 0,
                shield: -lost,
            });
        }
    }

    // ------------------------------------------------------------ decisions
    fn moment(&mut self, i: usize, body: &Body, v: &View) -> Moment {
        let d = self.bots[i].value();
        let hits = body.attackers.iter().filter(|a| v.now - a.1 < FIRE_SEC);
        let hits: Vec<u64> = hits.map(|a| a.0).collect();
        let pilots = hits.iter();
        let pilots = pilots.filter(|u| v.scene.ship(PlayerId(**u)).is_some());
        let trip = body.goal.filter(|_| body.moving);
        let mut m = Moment {
            hp: body.hp / d.hp.max(1.0),
            shield: body.shield / d.shield.max(1.0),
            ratio: (body.hp + body.shield) / (d.hp + d.shield).max(1.0),
            hits: hits.len(),
            pilots: pilots.count(),
            target: body.target,
            foe: None,
            distance: f64::INFINITY,
            hard: false,
            target_hp: 1.0,
            target_shield: 0.0,
            fleeing: body.shelter.is_some(),
            trip: trip.map_or(0.0, |g| g.distance(body.at)),
            fight: false,
        };
        let share = |a: i64, most: i64| a as f64 / most.max(1) as f64;
        if let Some(a) = body.target.and_then(|t| v.scene.alien(EntityId(t))) {
            let ehp = (a.max_hp + a.max_shield) as f64;
            m.foe = Some(Foe::Alien);
            m.distance = a.at.distance(body.at);
            m.hard = a.boss || ehp / d.dps.max(1.0) > HARD_SEC;
            m.target_hp = share(a.hp, a.max_hp);
            m.target_shield = share(a.shield, a.max_shield);
        } else if let Some(s) = body.target.and_then(|t| v.scene.ship(PlayerId(t)))
            && s.alive
        {
            let bot = self.pilot_of(s.player.0).is_some();
            m.foe = Some(if bot { Foe::Bot } else { Foe::Player });
            m.distance = s.at.distance(body.at);
            m.target_hp = share(s.hp, s.max_hp);
            m.target_shield = share(s.shield, s.max_shield);
        }
        m.fight = m.hits > 0 || m.distance <= RANGE * 1.2;
        m
    }

    /// Is it the moment for this ability (`_want`)?
    fn wish(&self, i: usize, body: &Body, v: &View, item: &str, m: &Moment) -> Option<Wish> {
        let b = &self.bots[i];
        let class = kinds(item);
        let is = |k: &str| class.contains(&k);
        let e = b.catalog().ability_effect(b.gear(), item);
        let has = |k: &str| e.contains_key(k);
        let targeted = truthy(&b.catalog().ability(item)["targeted"]);
        let risk = b.trait_of("risk");
        let hoard = 0.5 * b.trait_of("patience") + if b.has(Quirk::Hoarder) { 0.3 } else { 0.0 };
        let in_range = targeted && m.foe.is_some() && m.distance <= RANGE;
        let target = m.target.filter(|_| in_range);
        let jumps = flag(&e, "teleport_to_target");
        if targeted && target.is_none() && !jumps {
            return None;
        }
        if flag(&e, "last_stand") {
            return SELF.filter(|_| !b.kept.armed);
        }
        let need = |reach: f64, shield: bool, below: f64, hit: bool| {
            let o = self.needy(i, body, v, reach, shield, below, hit)?;
            Some(Wish {
                target: None,
                ally: Some(o.player.0),
            })
        };
        if item == PROTECTION {
            return need(GROUP_RANGE * 0.9, false, 0.85, true).filter(|_| m.ratio > 0.45);
        }
        if is("heal_ally") || is("shield_ally") {
            let shield = !is("heal_ally");
            let reach = GROUP_RANGE * if has("hp_percent") { 1.0 } else { 0.9 };
            let below = if shield {
                SHIELD_AT
            } else {
                HEAL_ALLY_AT + 0.1 * b.trait_of("helpfulness")
            };
            if let Some(w) = need(reach, shield, below, shield) {
                return Some(w);
            }
        }
        if is("heal_self") {
            let below = HEAL_SELF_AT + 0.15 * (1.0 - risk) - 0.15 * hoard;
            return SELF.filter(|_| m.hp < below && (m.hits > 0 || m.hp < below * 0.6));
        }
        if is("shield_ally") {
            return SELF.filter(|_| m.shield < SHIELD_AT && m.hits > 0);
        }
        if is("taunt") {
            let reach = value(&e, "draw_fire") * 0.9;
            return need(reach, false, 0.75, true).filter(|_| m.ratio > 0.5);
        }
        let mods = e.get("mods").cloned().unwrap_or_default();
        if is("defense") {
            if has("undying") {
                let low = m.ratio < 0.3 + 0.1 * (1.0 - risk);
                return SELF.filter(|_| m.pilots > 0 && low);
            }
            if has("absorb_hp") {
                let alone = m.hits > 0 && m.pilots == 0;
                return SELF.filter(|_| alone && m.hp < 0.7 && m.hard);
            }
            if !mods["fixed_speed"].is_null() && (m.fleeing || m.trip > 600.0) {
                return None;
            }
            let lasers = !mods["laser_taken"].is_null() || has("mirror");
            let focus = if lasers { m.pilots } else { m.hits };
            let below = 0.7 - 0.2 * hoard + 0.1 * (1.0 - risk);
            if focus >= 1 && m.pilots > 0 && m.ratio < below || focus >= 2 && m.ratio < below + 0.15
            {
                return SELF;
            }
            return is("area")
                .then(|| self.crowded(i, body, v, &e, targeted, m))
                .flatten();
        }
        if is("area") || has("area_slow") {
            return self.crowded(i, body, v, &e, targeted, m);
        }
        if is("control") {
            let reach = if jumps { 2500.0 } else { RANGE };
            let good = m.on_pilot() && (m.target_hp < 0.4 || m.fleeing);
            return at(m.target).filter(|_| good && m.distance <= reach);
        }
        if is("burst") {
            let useless = !m.worth()
                || !m.fight
                || m.fleeing
                || has("rocket_cooldown_ms") && v.now >= body.next_rocket
                || has("rage_hp") && m.hp > 0.75
                || has("cargo") && b.kept.charge.get(item).is_none_or(|c| *c == 0.0)
                || has("shield_melt") && m.shield < 0.5
                || item.starts_with("ability_hecate") && m.foe == Some(Foe::Alien);
            return (!useless).then_some(Wish { target, ally: None });
        }
        if is("debuff") {
            let melts = has("target_shield_damage") || has("target_shield_off");
            let helped = || {
                let mut n = 0;
                for s in v
                    .scene
                    .ships
                    .iter()
                    .filter(|s| self.is_ally(i, body, s, v.now))
                {
                    let o = self.pilot_of(s.player.0);
                    let o = o.and_then(|o| self.bots[o].body.as_ref());
                    n += usize::from(o.is_some_and(|o| o.target == target));
                }
                n >= 2
            };
            let useless = !m.worth()
                || m.fleeing
                || is("speed") && m.foe == Some(Foe::Alien)
                || melts && m.target_shield < 0.5
                || has("shield_loss") && m.shield > 0.35 && !helped();
            return at(target).filter(|_| !useless);
        }
        if is("cloak") {
            let away = m.fleeing && m.pilots > 0;
            let closes = m.on_pilot() && (1200.0..4000.0).contains(&m.distance);
            let bold = m.hits == 0 && b.trait_of("aggression") > 0.55;
            return SELF.filter(|_| away || closes && bold);
        }
        if is("speed") {
            return SELF.filter(|_| m.hurries());
        }
        None
    }

    /// An area ability needs a crowd, or a fight worth it (`_area`).
    fn crowded(
        &self,
        i: usize,
        body: &Body,
        v: &View,
        e: &Effect,
        targeted: bool,
        m: &Moment,
    ) -> Option<Wish> {
        if m.fleeing && !e.contains_key("area_slow") {
            return None;
        }
        let n = |key: &str, field: &str| e.get(key).map_or(0.0, |z| number(&z[field]));
        let (radius, own) = if e.contains_key("area_damage") {
            (n("area_damage", "radius"), true)
        } else if e.contains_key("area_slow") {
            (n("area_slow", "radius"), false)
        } else if e.contains_key("chain_damage") {
            (n("chain_damage", "range"), false)
        } else {
            let z = "triangle_blast";
            (n(z, "radius") * 2.0 + n(z, "distance"), false)
        };
        let center = if own {
            body.at
        } else {
            let t = m.target.filter(|_| m.distance <= RANGE)?;
            self.place_of(t, v)?
        };
        let found = self.enemies(i, body, v, center, radius);
        let aliens = found.iter().filter(|f| f.1 == Foe::Alien).count();
        let ships = found.len() - aliens;
        let good = ships >= 2
            || ships >= 1 && m.on_pilot()
            || aliens >= AREA_ALIENS
            || aliens > 0 && m.hard;
        good.then_some(Wish {
            target: m.target.filter(|_| targeted),
            ally: None,
        })
    }

    /// At its think step: one ability at most, after its pilot's reaction time (`think`).
    pub(super) fn use_abilities(&mut self, i: usize, body: &mut Body, v: &View) {
        let now = v.now;
        if !self.may("abilities") || now < body.ab.decide {
            return;
        }
        body.ab.decide = now + DECIDE_SEC * body.r.uniform(0.7, 1.3);
        let catalog = self.pack.catalog.clone();
        let items = catalog.abilities_of(self.bots[i].gear());
        if items.is_empty() {
            return;
        }
        let m = self.moment(i, body, v);
        for item in items.iter().filter(|a| toggles(catalog.ability(a))) {
            let want = m.hurries();
            if want != body.runs(item)
                && (!want || !m.fight || m.fleeing)
                && self.cast(i, body, v, item, SELF.expect("a wish"))
            {
                return;
            }
        }
        let pvp = m.pilots > 0 || m.on_pilot();
        let b = &self.bots[i];
        let focus = b.skill(Domain::Combat);
        let skill = b.skill(if pvp { Domain::Pvp } else { Domain::Combat });
        let ready =
            |c: &Crowd, body: &Body, a: &str| now >= c.bots[i].kept.ready_at(a) && !body.runs(a);
        for item in items.iter().filter(|a| !toggles(catalog.ability(a))) {
            let known = body.ab.forget.get(item).copied();
            if !ready(self, body, item) || known.is_some_and(|t| now < t) {
                body.ab.seen.remove(item);
                continue;
            }
            // Ready again: its pilot may overlook it for a while.
            if known.is_none_or(|t| t < self.bots[i].kept.ready_at(item)) {
                let forgets = body.r.random() < FORGET * (1.0 - focus);
                let until = match forgets {
                    true => now + body.r.uniform(FORGET_SEC.0, FORGET_SEC.1),
                    false => now,
                };
                body.ab.forget.insert(item.clone(), until);
                if forgets {
                    continue;
                }
            }
            let Some(w) = self.wish(i, body, v, item, &m) else {
                body.ab.seen.remove(item);
                continue;
            };
            let (low, high) = if w.ally.is_some() { ALLY_REACT } else { REACT };
            let press = match body.ab.seen.get(item) {
                Some(t) => *t,
                None => {
                    let t = now + body.r.uniform(low, high) * (1.5 - skill);
                    body.ab.seen.insert(item.clone(), t);
                    t
                }
            };
            if now < press {
                continue;
            }
            body.ab.seen.remove(item);
            if self.cast(i, body, v, item, w) {
                return;
            }
        }
        // Pressed at a poor moment.
        if m.fight && body.r.random() < WASTE * (1.0 - skill) {
            let poor = |a: &&String| {
                let row = catalog.ability(a);
                let e = catalog.ability_effect(self.bots[i].gear(), a);
                let own = kinds(a)
                    .iter()
                    .any(|k| matches!(*k, "defense" | "burst" | "speed"));
                let plain = !truthy(&row["targeted"]) && !toggles(row) && !flag(&e, "last_stand");
                own && plain && ready(self, body, a)
            };
            let own: Vec<String> = items.iter().filter(poor).cloned().collect();
            if !own.is_empty() {
                let item = body.r.choice(&own).clone();
                self.cast(i, body, v, &item, SELF.expect("a wish"));
            }
        }
    }

    /// `request`: the team wants an ability of this kind now, at `target` or at its own.
    pub(super) fn request(
        &mut self,
        i: usize,
        body: &mut Body,
        v: &View,
        kind: &str,
        target: Option<u64>,
    ) -> bool {
        if !self.may("abilities") {
            return false;
        }
        let catalog = self.pack.catalog.clone();
        for item in catalog.abilities_of(self.bots[i].gear()) {
            let ready = v.now >= self.bots[i].kept.ready_at(&item) && !body.runs(&item);
            if !kinds(&item).contains(&kind) || !ready {
                continue;
            }
            let targeted = truthy(&catalog.ability(&item)["targeted"]);
            let wish = match target.or(body.target).filter(|_| targeted) {
                None if targeted => continue,
                target => Wish { target, ally: None },
            };
            if self.cast(i, body, v, &item, wish) {
                return true;
            }
        }
        false
    }

    /// `support_wish`: the ally most in need of what this ship can give soon -> its place, and how near it must be.
    pub(super) fn in_need(&self, i: usize, body: &Body, v: &View) -> Option<(Pos, f64)> {
        let b = &self.bots[i];
        if !self.may("abilities") {
            return None;
        }
        let items = b.catalog().abilities_of(b.gear());
        let soon = |kind: &str| {
            items.iter().any(|a| {
                kinds(a).contains(&kind) && v.now >= b.kept.ready_at(a) - 2.0 && !body.runs(a)
            })
        };
        let below = HEAL_ALLY_AT + 0.1 * b.trait_of("helpfulness");
        let rows = [
            ("heal_ally", false, below, false),
            ("shield_ally", true, SHIELD_AT, true),
            ("taunt", false, 0.8, true),
        ];
        let mut rows = rows.into_iter().filter(|r| soon(r.0));
        let found = rows.find_map(|(_, shield, below, hit)| {
            self.needy(i, body, v, SUPPORT_REACH, shield, below, hit)
        });
        found.map(|o| (o.at, GROUP_RANGE * 0.8))
    }

    /// A healer flies to an ally in need out of its reach (`support`) -> it does.
    pub(super) fn support(&mut self, i: usize, body: &mut Body, v: &View, ratio: f64) -> bool {
        let b = &self.bots[i];
        if !b.en_route.is_empty() || ratio < SUPPORT_MIN {
            return false;
        }
        let Some((at, reach)) = self.in_need(i, body, v) else {
            return false;
        };
        if at.distance(body.at) <= reach {
            return false;
        }
        let a = (body.at.y - at.y).atan2(body.at.x - at.x) + body.r.uniform(-0.4, 0.4);
        let d = reach * 0.5;
        body.fly(v, Pos::new(at.x + a.cos() * d, at.y + a.sin() * d), 150.0);
        true
    }
}

impl Moment {
    /// A long way, a chase, a flight under fire: the moment to be fast.
    fn hurries(&self) -> bool {
        self.trip > TRAVEL && !self.fight
            || self.fleeing && self.hits > 0
            || self.on_pilot() && self.distance > RANGE && self.distance < 2500.0
    }
}

impl Body {
    fn afflict(&mut self, target: u64, kind: &'static str, sec: f64, value: Value, item: &str) {
        self.acts.push(Act::Afflict {
            target,
            kind,
            sec,
            value,
            source: item.to_string(),
        });
    }
}

impl Bot {
    fn look_on(
        &self,
        body: &mut Body,
        row: &Value,
        s: &mut Running,
        healed: &[u64],
    ) -> Vec<(String, Value)> {
        let look = &row["visual"];
        let uid = self.uid() as u64;
        let (target, ally) = (s.target, s.ally);
        if !look["appearance"].is_null() {
            let attr = match look["attr"].as_str() {
                Some("mate") => ally.unwrap_or(uid) as i64,
                Some(_) => target.unwrap_or(0) as i64,
                None => look["attr"].as_i64().unwrap_or(0),
            };
            let unit = target.filter(|_| look["on"] == "target").unwrap_or(uid);
            let extra = match look["extra"] == "target" {
                true => target.unwrap_or(0).to_string(),
                false => String::new(),
            };
            let m = modifier(look, unit, attr, &extra, true);
            s.shown = Some((unit, attr, extra));
            return vec![("VisualModifierCommand".to_string(), m)];
        }
        if !look["entity"].is_null() {
            let id = PODS.fetch_add(1, Ordering::Relaxed);
            s.pod = Some((id, body.at));
            let kind = json!({"_": "AssetTypeModule", "typeValue": look["entity"]});
            return vec![(
                "AssetCreateCommand".to_string(),
                json!({"designId": 0, "clanId": 0, "showBubble": false, "userName": "", "assetId": id, "expansionStage": 0,
                       "modifier": [], "type": kind, "detectedByWarnRadar": false, "invisible": false,
                       "posX": body.at.x as i64, "posY": body.at.y as i64,
                       "clanRelation": {"_": "ClanRelationModule", "type": 0}, "clanTag": "", "factionId": self.company(),
                       "visibleOnWarnRadar": false}),
            )];
        }
        if let Some(e) = look["effect"].as_i64() {
            if e == 1 {
                let more: String = healed.iter().map(|u| format!("|{u}")).collect();
                return vec![line(format!("0|n|SD|A|1|0|{uid}{more}"))];
            }
            let long = i64::from(s.end - s.start > LOOK_SEC || toggles(row));
            return vec![line(skill_line("A", e, long, uid, target))];
        }
        let Some(id) = look["launch"].as_i64() else {
            return Vec::new();
        };
        let mut msgs = vec![(
            "AbilityStartCommand".to_string(),
            json!({"selectedAbilityId": id, "activatorId": uid, "noStopCommand": false}),
        )];
        let beam = BEAMS.contains(&id);
        if ACTIVATION_ONLY.contains(&id) || beam && ally.is_some() {
            let whom = if beam { ally } else { target };
            msgs.push(activation(id, uid, whom.unwrap_or(uid)));
        }
        if id == ULTIMATE_CLOAK {
            msgs.push(line(format!("0|n|INV|{uid}|1")));
        }
        msgs
    }

    /// The effect and its look go; an early end brings the next use forward.
    fn end_ability(&mut self, body: &mut Body, item: &str, now: f64, early: bool) {
        let Some(n) = body.ab.running.iter().position(|s| s.item == item) else {
            return;
        };
        let s = body.ab.running.remove(n);
        if early && now < s.end && s.end.is_finite() {
            *self.kept.ready.entry(item.to_string()).or_default() -= s.end - now;
        }
        let uid = self.uid() as u64;
        let look = &self.catalog().ability(item)["visual"];
        let mut msgs = Vec::new();
        if let Some((unit, attr, extra)) = &s.shown {
            let m = modifier(look, *unit, *attr, extra, false);
            msgs.push(("VisualModifierCommand".to_string(), m));
        } else if let Some((id, _)) = s.pod {
            let kind = json!({"_": "AssetTypeModule", "typeValue": look["entity"]});
            let gone = json!({"assetType": kind, "uid": id});
            msgs.push(("AssetRemoveCommand".to_string(), gone));
        } else if let Some(e) = look["effect"].as_i64() {
            msgs.push(match e {
                1 => (
                    "AbilityEffectDeActivationCommand".to_string(),
                    json!({"selectedAbilityId": 1, "activatorId": uid, "targetIds": [uid]}),
                ),
                _ => line(skill_line("D", e, 0, uid, s.target)),
            });
        } else if let Some(id) = look["launch"].as_i64() {
            let whom = if BEAMS.contains(&id) {
                s.ally
            } else {
                s.target
            };
            msgs.push((
                "AbilityStopCommand".to_string(),
                json!({"selectedAbilityId": id, "activatorId": uid, "targetIds": [whom.unwrap_or(uid)]}),
            ));
            if id == ULTIMATE_CLOAK {
                body.ab.cloaked = false;
                msgs.push(line(format!("0|n|INV|{uid}|0")));
            }
        }
        body.show(msgs);
    }

    /// The ship leaves the map: what runs ends, the next uses come sooner -> the pods it leaves behind.
    pub(crate) fn drop_abilities(&mut self, body: &mut Body, now: f64) {
        for s in std::mem::take(&mut body.ab.running) {
            if now < s.end && s.end.is_finite() {
                *self.kept.ready.entry(s.item).or_default() -= s.end - now;
            }
        }
    }
}
