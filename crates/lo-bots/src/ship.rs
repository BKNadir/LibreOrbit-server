//! A bot with a ship on a map where players are (`bot/ship.py`): what its pilot sees, and what it does of it at human intervals.
//!
//! The bot is on the map like a player: it sends the same orders, and the map's rules (vision, aliens, shots, boxes) are the same for both.
//! This module only decides; the server's task carries out the `Act`s.
//!
//! Not ported yet: calls for help, escorts.

pub mod ability;
pub mod active;
mod escort;
pub mod fight;
mod mates;
pub mod tactics;
mod voice;
mod work;

use crate::bot::Bot;
use crate::catalog::roamed;
use crate::crowd::{Crowd, Kind};
use crate::goals::Goal;
use crate::number;
use lo_core::pyrandom::Random;
use lo_core::{EntityId, PlayerId};
use lo_save::truthy;
use lo_world::Pos;
use lo_world::scene::{Scene, SeenShip};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::f64::consts::TAU;

/// Out of a fight this long, it recovers.
const COMBAT_SEC: f64 = 8.0;
/// The share of its hull and shield that comes back in a second.
const REGEN_RATE: f64 = 0.02;
/// It keeps those who hit it in mind for this long.
const ATTACKER_SEC: f64 = 6.0;
const JUMP_SEC: f64 = lo_game::map_links::JUMP_DELAY_SEC;
/// The usual wait after its arrival, and the way after which it can be anywhere.
const TAKEOFF_SEC: f64 = 4.0;
const WANDER: f64 = 3000.0;
/// It leaves its shelter with this share of its hull and shield; hit this recently inside, it jumps.
const SHELTER_RESUME: f64 = 0.9;
const SHELTER_HIT_SEC: f64 = 3.0;

/// A portal it may use: the map behind it, and whether it costs something.
#[derive(Clone, Copy, Debug)]
pub struct Exit {
    pub at: Pos,
    pub to: i64,
    pub fee: bool,
}

/// A map as a pilot of one company knows it.
#[derive(Clone, Debug, Default)]
pub struct Ground {
    /// Its company's station, with the radius of its zone.
    pub home: Option<(f64, f64, f64)>,
    /// Any station of the map.
    pub station: Option<Pos>,
    /// The zones that protect it: the station's, the portals', the safe ones.
    pub zones: Vec<(f64, f64, f64)>,
    pub exits: Vec<Exit>,
}

impl Ground {
    fn protects(&self, at: Pos) -> bool {
        let inside = |z: &(f64, f64, f64)| (at.x - z.0).hypot(at.y - z.1) <= z.2;
        self.zones.iter().any(inside)
    }

    fn exit(&self, to: i64) -> Option<Exit> {
        self.exits.iter().find(|e| e.to == to).copied()
    }
}

/// What the pilots of a map see at one moment.
pub struct View<'a> {
    pub map: i64,
    pub now: f64,
    pub scene: &'a Scene,
    /// For the pilots of each company.
    pub grounds: &'a [Ground; 3],
    /// Where the aliens of a kind come back.
    pub lairs: &'a HashMap<String, Vec<Pos>>,
    /// On a player's own map: the match played there, by the player's uid.
    pub battle: Option<i64>,
}

impl View<'_> {
    fn ground(&self, company: i64) -> &Ground {
        &self.grounds[(company - 1).clamp(0, 2) as usize]
    }

    /// A point of the map, away from its edge.
    fn inside(&self, at: Pos, edge: f64) -> Pos {
        let (w, h) = self.scene.size;
        let keep = |v: f64, most: f64| v.min(most - edge).max(edge);
        Pos::new(keep(at.x, w), keep(at.y, h))
    }
}

/// What a bot does; the server's task sends it to the map.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Fly(Pos),
    /// The ship leaves the map.
    Leave,
    Laser {
        target: u64,
        color: i64,
        damage: i64,
        ammo: String,
        /// Lost shots are shown too.
        hit: bool,
    },
    /// Its laser stops.
    Cease,
    /// A rocket, in `delay` seconds.
    Rocket {
        target: u64,
        kind: i64,
        damage: i64,
        ammo: String,
        hit: bool,
        delay: f64,
    },
    Mine(String),
    /// A message everyone near sees; `ability::LINE`: an old text message.
    Show(String, Value),
    /// The same, in so many seconds.
    Later(f64, String, Value),
    /// An ability's own damage; `hull`: past the shield.
    Blast {
        target: u64,
        damage: i64,
        hull: bool,
    },
    /// A particle weapon's or Chain Impulse's hit; `shield`: the shield alone.
    Beam {
        target: u64,
        damage: i64,
        kind: i32,
        cannon: i64,
        ammo: String,
        shield: bool,
    },
    /// Nobody can aim at it for so many seconds; those who did lose it.
    Jam(f64),
    /// The part of an ally's damage a Citadel takes.
    Suffer {
        target: u64,
        damage: i64,
    },
    /// Another ship's hull and shield, or an alien's shield: given, or taken off.
    Mend {
        target: u64,
        hp: i64,
        shield: i64,
    },
    Afflict {
        target: u64,
        kind: &'static str,
        sec: f64,
        value: Value,
        source: String,
    },
    /// It helps this player (`None`: nobody any more): what it does to their target counts for them.
    Help(Option<u64>),
    /// The aliens around turn on it.
    Draw(f64),
    /// At once somewhere else.
    Jump(Pos),
    /// Hull and shield that came back.
    Heal {
        hp: i64,
        shield: i64,
    },
    /// Takes a box; `left` stays in it.
    Take {
        hash: String,
        seen: Value,
        left: Option<Value>,
        haul: Haul,
    },
    /// Mines an ore.
    Harvest(String),
}

/// What it gets once the map gave it the box.
#[derive(Clone, Debug, PartialEq)]
pub enum Haul {
    /// Already in its hold.
    Cargo,
    Event(Value),
    Keyed(String),
    Bonus,
    Palladium,
}

/// What stays of its last ship until the next one.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Carry {
    at: f64,
    hp: f64,
    shield: f64,
    last_damage: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Shelter {
    Zone(f64, f64, f64),
    Portal,
}

/// The ship of a bot.
#[derive(Clone)]
pub struct Body {
    pub at: Pos,
    pub hp: f64,
    pub shield: f64,
    max_hp: f64,
    moving: bool,
    pace: f64,
    frozen: bool,
    r: Random,
    /// What it fires at.
    pub target: Option<u64>,
    firing: bool,
    attackers: Vec<(u64, f64)>,
    last_damage: f64,
    /// Its attack that began before its target was safe goes on.
    chase: Option<(u64, f64)>,
    since: f64,
    takeoff: f64,
    next_think: f64,
    next_shot: f64,
    next_rocket: f64,
    next_salvo: f64,
    next_mine: f64,
    /// The ammunition chosen for a target.
    loaded: Option<(u64, &'static str)>,
    /// The last look for an enemy pilot.
    looked: f64,
    /// Where it flies, and the bends of a long way.
    goal: Option<Pos>,
    route: Option<(Pos, Vec<Pos>)>,
    /// Its own spot at each portal, 0 for the one it leaves by.
    docks: HashMap<i64, Pos>,
    portal_at: Option<f64>,
    /// When it may follow the hunted one to another map.
    trail_at: f64,
    shelter: Option<Shelter>,
    recovering: bool,
    camp: Option<Pos>,
    patrol: Option<Pos>,
    park: Option<(Pos, f64)>,
    orbit: Option<f64>,
    /// Boxes it made up its mind about, and until when.
    boxes: HashMap<String, (bool, f64)>,
    opening: Option<(String, f64)>,
    quest_look: f64,
    escort: Option<escort::Escort>,
    /// The player its hits on their target count for.
    helps: Option<u64>,
    /// When it may look for someone to accompany.
    escort_look: f64,
    ab: ability::Abilities,
    gadgets: active::Gadgets,
    mind: tactics::Mind,
    /// What others put on the ship.
    effects: lo_core::status_effects::Effects,
    acts: Vec<Act>,
}

impl Body {
    fn new(b: &mut Bot, at: Pos, since: f64, now: f64) -> Body {
        let mut r = Random::from_str_seed(&format!("ship|{}|{now}", b.uid()));
        let v = b.value();
        // Not all at once: most leave after a few seconds.
        let (low, high, mode) = (1.5, 18.0, TAKEOFF_SEC);
        let (u, c) = (r.random(), (mode - low) / (high - low));
        let takeoff = if u < c {
            low + (u * (high - low) * (mode - low)).sqrt()
        } else {
            high - ((1.0 - u) * (high - low) * (high - mode)).sqrt()
        };
        Body {
            at,
            hp: v.hp,
            shield: v.shield,
            max_hp: v.hp,
            moving: false,
            pace: 1.0,
            frozen: false,
            target: None,
            firing: false,
            attackers: Vec::new(),
            last_damage: 0.0,
            chase: None,
            since,
            takeoff,
            next_think: now + r.uniform(0.3, 1.5),
            next_shot: 0.0,
            next_rocket: 0.0,
            next_salvo: 0.0,
            next_mine: 0.0,
            loaded: None,
            looked: 0.0,
            goal: None,
            route: None,
            docks: HashMap::new(),
            portal_at: None,
            trail_at: 0.0,
            shelter: None,
            recovering: false,
            camp: None,
            patrol: None,
            park: None,
            orbit: None,
            boxes: HashMap::new(),
            opening: None,
            quest_look: 0.0,
            escort: None,
            helps: None,
            escort_look: 0.0,
            ab: Default::default(),
            gadgets: Default::default(),
            mind: Default::default(),
            effects: Default::default(),
            acts: Vec::new(),
            r,
        }
    }

    /// Those who hit it a moment ago, the last one at the end.
    fn attackers(&self, now: f64) -> Vec<u64> {
        let recent = self.attackers.iter().filter(|a| now - a.1 < ATTACKER_SEC);
        recent.map(|a| a.0).collect()
    }

    fn fly(&mut self, v: &View, to: Pos, threshold: f64) {
        let to = v.inside(to, 200.0);
        let same = self.goal.is_some_and(|g| g.distance(to) < threshold);
        if same && self.moving || self.pace <= 0.0 && !self.moving {
            return;
        }
        self.goal = Some(to);
        self.acts.push(Act::Fly(to));
    }

    fn stop(&mut self, v: &View) {
        if self.moving {
            self.fly(v, self.at, 0.0);
        }
    }

    /// A point around another one, between two distances.
    fn around(&mut self, at: Pos, near: f64, far: f64) -> Pos {
        let (a, d) = (self.r.uniform(0.0, TAU), self.r.uniform(near, far));
        Pos::new(at.x + a.cos() * d, at.y + a.sin() * d)
    }

    /// The bends of a long way, on a slight arc: each bot has its own.
    fn bends(&mut self, v: &View, to: Pos) -> Vec<Pos> {
        let d = self.at.distance(to);
        let n = match d {
            d if d < 1500.0 => return Vec::new(),
            d if d < 3500.0 => 1,
            d if d < 7000.0 => 2,
            _ => 3,
        };
        let r = &mut self.r;
        let (ux, uy) = ((to.x - self.at.x) / d, (to.y - self.at.y) / d);
        let side = *r.choice(&[-1.0, 1.0]);
        let width = side * d * r.uniform(0.05, 0.17);
        (1..=n)
            .map(|i| {
                let t = f64::from(i) / f64::from(n + 1) + r.uniform(-0.04, 0.04);
                let s = width * (std::f64::consts::PI * t).sin() + d * r.uniform(-0.025, 0.025);
                let (x, y) = (ux * d * t - uy * s, uy * d * t + ux * s);
                v.inside(Pos::new(self.at.x + x, self.at.y + y), 250.0)
            })
            .collect()
    }

    /// A long way: it turns to the next bend before it reaches the last one.
    fn travel(&mut self, v: &View, to: Pos, speed: f64, threshold: f64) {
        let known = self.route.take();
        let known = known.filter(|r| r.0.distance(to) <= threshold);
        let (to, mut bends) = known.unwrap_or_else(|| (to, self.bends(v, to)));
        let early = (speed * 1.6).max(250.0);
        let left = self.at.distance(to);
        while let Some(b) = bends.first() {
            if b.distance(self.at) >= early && b.distance(to) <= left {
                break;
            }
            bends.remove(0);
        }
        let next = bends.first().copied().unwrap_or(to);
        self.route = Some((to, bends));
        self.fly(v, next, 60.0);
    }
}

/// A pilot who plays, as the bots weigh them.
#[derive(Clone, Debug)]
pub struct Watcher {
    pub uid: i64,
    pub name: String,
    pub at: Pos,
}

/// A bot's ship as the map takes it.
#[derive(Clone, Debug)]
pub struct Entrance {
    pub bot: usize,
    pub uid: i64,
    pub name: String,
    pub company: i64,
    pub clan: i64,
    pub at: Pos,
    pub speed: f64,
    pub hp: i64,
    pub shield: i64,
    pub max_hp: i64,
    pub max_shield: i64,
    pub absorb: f64,
    pub evasion: f64,
    pub ship: String,
    pub guard: ability::Guard,
    /// Repaired on the spot: nobody can hurt it for a moment.
    pub protection: f64,
}

impl Crowd {
    /// The bot behind a ship.
    pub fn pilot_of(&self, uid: u64) -> Option<usize> {
        self.uids.get(&(uid as i64)).copied()
    }

    /// The bots whose ships are on a map.
    pub fn bodies(&self, map: i64) -> impl Iterator<Item = usize> {
        let here = self.pilots_on(map).iter().copied();
        here.filter(|i| self.bots[*i].body.is_some())
    }

    /// Once a second, on a map with players: the ships that come and those that leave.
    pub fn sync(
        &mut self,
        map: i64,
        ground: &[Ground; 3],
        size: (f64, f64),
        players: &[Watcher],
        now: f64,
    ) -> Vec<Entrance> {
        if !roamed(map) {
            return Vec::new();
        }
        let ready = |b: &Bot| b.online && b.dead_until <= now;
        let here = self.pilots_on(map).to_vec();
        let mut waiting: Vec<usize> = here
            .iter()
            .copied()
            .filter(|i| ready(&self.bots[*i]) && self.bots[*i].body.is_none())
            .collect();
        let most = match self.whole("max_concrete") {
            0 => 9999,
            n => n as usize,
        };
        let room = most.saturating_sub(self.bodies(map).count());
        if waiting.len() > room {
            // Those of a player's group first, then those who know one, then the nearest.
            let rank = |i: usize| {
                let b = &self.bots[i];
                let group = self.group_of(i).unwrap_or_default();
                let at = Pos::new(number(&b.k["x"]), number(&b.k["y"]));
                let near = players.iter().map(|p| p.at.distance(at));
                let knows = |p: &Watcher| b.memory.0.contains_key(&p.name.to_lowercase());
                (
                    !players.iter().any(|p| group.contains(&p.uid)),
                    !players.iter().any(knows),
                    near.fold(f64::MAX, f64::min),
                )
            };
            let mut ranked: Vec<_> = waiting.iter().map(|i| (rank(*i), *i)).collect();
            ranked.sort_by(|(a, _), (b, _)| {
                let keys = (a.0, a.1).cmp(&(b.0, b.1));
                keys.then(a.2.total_cmp(&b.2))
            });
            waiting = ranked.into_iter().take(room).map(|r| r.1).collect();
        }
        waiting
            .into_iter()
            .map(|i| self.embody(i, ground, size, now))
            .collect()
    }

    /// A drafted bot's ship, whole, where its match puts it.
    pub fn embark(
        &mut self,
        i: usize,
        at: (f64, f64),
        ground: &[Ground; 3],
        size: (f64, f64),
        now: f64,
    ) -> Entrance {
        let b = &mut self.bots[i];
        (b.k["x"], b.k["y"]) = (json!(at.0 as i64), json!(at.1 as i64));
        b.carry = None;
        b.in_place_repair = false;
        self.embody(i, ground, size, now)
    }

    fn embody(&mut self, i: usize, ground: &[Ground; 3], size: (f64, f64), now: f64) -> Entrance {
        let catalog = self.pack.catalog.clone();
        let b = &mut self.bots[i];
        let own = &ground[(b.company() - 1).clamp(0, 2) as usize];
        let (at, since) = b.appears(own, size, now);
        let mut body = Body::new(b, at, since, now);
        let v = b.value();
        if let Some(c) = b.carry.take() {
            // It recovered while it was away.
            let idle = (now - c.at.max(c.last_damage + COMBAT_SEC)).max(0.0);
            let repair = b.repair_sec().map_or(0.0, |s| 1.0 / s);
            body.last_damage = c.last_damage;
            body.hp = v.hp.min(c.hp + v.hp * REGEN_RATE.max(repair) * idle);
            body.shield = v.shield.min(c.shield + v.shield * REGEN_RATE * 2.0 * idle);
        }
        let mut protection = 0.0;
        if std::mem::take(&mut b.in_place_repair) {
            let rule = &catalog.items["death_screen"];
            body.hp = (body.hp * number(&rule["in_place_hp_ratio"]))
                .max(1.0)
                .trunc();
            body.shield = 0.0;
            protection = number(&rule["in_place_protection_sec"]);
        }
        (b.k["x"], b.k["y"]) = (json!(at.x as i64), json!(at.y as i64));
        let (hp, shield) = (body.hp as i64, body.shield as i64);
        b.body = Some(Box::new(body));
        b.embodied = true;
        b.refit = false;
        Entrance {
            at,
            hp,
            shield,
            protection,
            ..self.outfitted(i)
        }
    }

    /// Its ship with its present equipment, whole.
    pub fn outfitted(&mut self, i: usize) -> Entrance {
        let catalog = self.pack.catalog.clone();
        let b = &mut self.bots[i];
        b.refit = false;
        let v = b.value();
        let modules = catalog.module_effects(b.gear());
        let guard = b.body.as_ref().map(|s| s.guard()).unwrap_or_default();
        let evasion = catalog.skill_value(b.gear(), "evasion") + effect(&modules, "evasion");
        Entrance {
            bot: i,
            uid: b.uid(),
            name: b.name().to_string(),
            company: b.company(),
            clan: b.int("clan"),
            at: b.body.as_ref().map_or(Pos::new(0.0, 0.0), |s| s.at),
            speed: guard.paced(v.speed),
            guard,
            hp: v.hp as i64,
            shield: v.shield as i64,
            max_hp: v.hp as i64,
            max_shield: v.shield as i64,
            absorb: v.absorb,
            evasion: evasion.min(0.5) + guard.evasion,
            ship: b.ship().to_string(),
            protection: 0.0,
        }
    }

    /// The ship is no longer on the map; the bot goes on without it.
    pub fn disembody(&mut self, i: usize, map: i64, ground: &[Ground; 3], now: f64) {
        let b = &mut self.bots[i];
        let Some(mut body) = b.body.take() else {
            return;
        };
        b.drop_abilities(&mut body, now);
        b.embodied = false;
        b.last_step = now;
        if b.map() != map {
            // It was sent elsewhere: its new place is not this one.
            return;
        }
        (b.k["x"], b.k["y"]) = (json!(body.at.x as i64), json!(body.at.y as i64));
        b.carry = Some(Carry {
            at: now,
            hp: body.hp,
            shield: body.shield,
            last_damage: body.last_damage,
        });
        // The jump waits for the rest of the way to the portal.
        let own = &ground[(b.company() - 1).clamp(0, 2) as usize];
        if let Some(e) = b.en_route.front().and_then(|to| own.exit(*to)) {
            b.en_route_time = now + e.at.distance(body.at) / b.value().speed.max(1.0);
        }
    }

    /// Someone hit it (`was_hit`).
    pub fn bot_hit(&mut self, i: usize, by: u64, now: f64) {
        let player = self.pilot_of(by).is_none() && self.society.rival(by as i64).is_some();
        let b = &mut self.bots[i];
        let quick = number(&b.k["personality"]["reaction_sec"]).min(0.6);
        if let Some(body) = &mut b.body {
            body.attackers.retain(|a| a.0 != by);
            body.attackers.push((by, now));
            body.last_damage = now;
            // A player's hit wakes its pilot up; a hit never makes it wait longer.
            if player {
                body.next_think = body.next_think.min(now + quick);
            }
        }
    }

    /// The hull and shield the map counts.
    pub fn bot_hull(&mut self, i: usize, hp: i64, shield: i64, now: f64) {
        if let Some(body) = &mut self.bots[i].body {
            (body.hp, body.shield) = (hp as f64, shield as f64);
            body.last_damage = now;
        }
    }

    /// Is it fighting (`fighting`)? A safe zone does not protect it then.
    pub fn in_fight(&self, i: usize, now: f64) -> bool {
        let body = self.bots[i].body.as_ref();
        body.is_some_and(|b| b.target.is_some() && b.chase.is_some_and(|c| now < c.1))
    }

    /// Does its ship belong on this map?
    pub fn belongs(&self, i: usize, map: i64, now: f64) -> bool {
        let b = &self.bots[i];
        b.online && b.dead_until <= now && b.map() == map && b.body.is_some()
    }

    /// One look of every pilot of a map -> what each one does.
    pub fn look(&mut self, v: &View) -> Vec<(usize, Vec<Act>)> {
        self.set_time(v.now);
        self.taken.clear();
        let here: Vec<usize> = match v.battle {
            Some(hero) => {
                self.plan_battle(hero, v);
                let pilots = self.battles.get(&hero).map(|b| b.pilots.clone());
                let mut pilots = pilots.unwrap_or_default();
                pilots.retain(|i| self.bots[*i].body.is_some());
                pilots
            }
            None => {
                self.notice(v);
                self.bodies(v.map).collect()
            }
        };
        let mut out = Vec::new();
        for i in here {
            let b = &mut self.bots[i];
            let seen = v.scene.ship(PlayerId(b.uid() as u64));
            let Some(seen) = seen.filter(|s| s.alive) else {
                continue;
            };
            let Some(mut body) = b.body.take() else {
                continue;
            };
            body.at = seen.at;
            body.max_hp = seen.max_hp as f64;
            (body.hp, body.shield) = (seen.hp as f64, seen.shield as f64);
            (body.moving, body.pace, body.frozen) = (seen.moving, seen.pace, seen.frozen);
            body.effects = seen.effects.clone();
            self.fire(i, &mut body, v);
            self.abilities_step(i, &mut body, v);
            self.gadgets_step(i, &mut body, v);
            if v.now >= body.next_think {
                self.think(i, &mut body, v);
            }
            self.guard(i, &mut body, v);
            let acts = std::mem::take(&mut body.acts);
            self.bots[i].body = Some(body);
            if !acts.is_empty() {
                out.push((i, acts));
            }
        }
        out
    }

    // ------------------------------------------------------------ the pilot's mind
    fn think(&mut self, i: usize, body: &mut Body, v: &View) {
        let now = v.now;
        let b = &mut self.bots[i];
        let reaction = number(&b.k["personality"]["reaction_sec"]);
        body.next_think = now + reaction * body.r.uniform(0.6, 1.4);
        let d = b.value();
        if now - body.last_damage > COMBAT_SEC && (body.hp < d.hp || body.shield < d.shield) {
            let k = REGEN_RATE * reaction;
            let repair = b.repair_sec().map_or(0.0, |s| reaction / s);
            let shield = (d.shield * k * 2.0).min(d.shield - body.shield).max(0.0);
            let hp = (d.hp * k.max(repair)).min(d.hp - body.hp).max(0.0);
            body.hp += hp;
            body.shield += shield;
            body.acts.push(Act::Heal {
                hp: hp.ceil() as i64,
                shield: shield.ceil() as i64,
            });
        }
        (b.k["x"], b.k["y"]) = (json!(body.at.x as i64), json!(body.at.y as i64));
        let mut attackers = body.attackers(now);
        // An alien that is gone hits nobody any more.
        attackers.retain(|u| {
            v.scene.alien(EntityId(*u)).is_some() || v.scene.ship(PlayerId(*u)).is_some()
        });
        if b.exit_request.is_some() && now < b.session_end {
            b.exit_request = None;
            b.logout_ready = false;
        }
        if b.exit_request.is_some() && attackers.is_empty() {
            return self.go_logout(i, body, v);
        }
        self.help(i, body, v);
        self.use_abilities(i, body, v);
        let most = (d.hp.trunc() + d.shield.trunc()).max(1.0);
        let mut ratio = (body.hp + body.shield) / most;
        if body.shelter.is_some() {
            if !attackers.is_empty() {
                self.use_items(i, body, v, ratio);
                ratio = (body.hp + body.shield) / most;
            }
            if ratio >= SHELTER_RESUME && attackers.is_empty() {
                body.shelter = None;
            } else if self.flee(i, body, v) {
                return;
            }
        }
        let goal = self.bots[i].goal;
        let calm = body.target.is_none() && attackers.is_empty();
        if calm
            && self.bots[i].en_route.is_empty()
            && goal != Some(Goal::Gate)
            && self.collect_box(i, body, v)
        {
            return;
        }
        if self.pursue(i, body, v, attackers.is_empty()) {
            return;
        }
        if self.support(i, body, v, ratio) {
            return;
        }
        self.use_items(i, body, v, ratio);
        let ratio = (body.hp + body.shield) / most;
        self.ask_for_help(i, body, v, ratio);
        // 1) In danger it flees, and stays away until it has recovered.
        let b = &self.bots[i];
        let risk = b.trait_of("risk");
        if !attackers.is_empty()
            && ratio < 0.18 + 0.32 * (1.0 - risk) + b.flee_shift()
            && self.flee(i, body, v)
        {
            return;
        }
        // 2) On its way.
        if !self.bots[i].en_route.is_empty() && attackers.is_empty() {
            return self.leave_by_portal(i, body, v, false);
        }
        if attackers.is_empty() && self.recover(i, body, v, ratio) {
            return;
        }
        // 3) It answers, or flees a pilot it cannot beat.
        if let Some(by) = attackers.last().copied()
            && body.target.is_none_or(|t| !attackers.contains(&t))
        {
            if v.scene.alien(EntityId(by)).is_none() {
                let theirs = self.power_of(by);
                let b = &self.bots[i];
                let anger = b.mood.get(crate::personality::Emotion::Anger);
                let dares = 1.3 + risk + 0.5 * anger;
                if theirs / d.power.max(0.5) > dares && ratio < 0.9 && self.flee(i, body, v) {
                    return;
                }
                if let Some(s) = v.scene.ship(PlayerId(by)) {
                    self.bots[i].memory.event(&s.name, "insult", now, 0.3);
                }
            }
            body.target = Some(by);
        }
        // 4) An enemy pilot in sight.
        let on_alien = |t: u64| v.scene.alien(EntityId(t)).is_some();
        if body.target.is_none_or(on_alien)
            && let Some(t) = self.pick_pilot(i, body, v)
        {
            body.target = Some(t);
        }
        if self.escort(i, body, v) {
            return;
        }
        // 5) To its target.
        if let Some(t) = body.target {
            match self.place_of(t, v) {
                Some(at) => return self.approach(i, body, v, at),
                None => body.target = None,
            }
        }
        if goal == Some(Goal::Resting) {
            self.rest(i, body, v);
        } else {
            self.hunt(i, body, v);
        }
    }

    fn place_of(&self, uid: u64, v: &View) -> Option<Pos> {
        let alien = v.scene.alien(EntityId(uid)).map(|a| a.at);
        let ship = || v.scene.ship(PlayerId(uid)).filter(|s| s.alive);
        alien.or_else(|| ship().map(|s| s.at))
    }

    /// What its goal asks for on this map -> did it take care of the ship?
    fn pursue(&mut self, i: usize, body: &mut Body, v: &View, calm: bool) -> bool {
        const NEAR_STATION: f64 = 600.0;
        let now = v.now;
        if let Some(hero) = self.battle_of(i) {
            self.deathmatch(i, body, v, hero);
            return true;
        }
        if let Some(hero) = self.raid_of(i, v.map) {
            return self.steal(i, body, v, hero);
        }
        let b = &mut self.bots[i];
        let speed = b.value().speed;
        let on_way = !b.en_route.is_empty();
        let trades = match b.goal {
            Some(Goal::Selling) => b.plan.map == Some(v.map),
            Some(Goal::Palladium) => v.map == crate::palladium::MARKET,
            _ => false,
        };
        if trades {
            if on_way || !calm || body.target.is_some() {
                return false;
            }
            let market = v.ground(b.company()).station;
            if let Some(at) = market.filter(|s| s.distance(body.at) > NEAR_STATION) {
                body.travel(v, at, speed, 300.0);
                return true;
            }
            if b.goal == Some(Goal::Selling) {
                b.sell_cargo();
            } else {
                b.trade_palladium();
            }
            b.plan.finished = true;
            return true;
        }
        match b.goal {
            Some(Goal::Raid) => {
                self.raid_step(i, now);
                false
            }
            Some(Goal::Quest) if !on_way && now >= body.quest_look => {
                body.quest_look = now + 4.0;
                let Some(o) = b.next_objective() else {
                    b.plan.finished = true;
                    return false;
                };
                if b.plan.condition.as_ref() == Some(&o.condition) && o.maps.contains(&v.map) {
                    return false;
                }
                self.quest_go(i, now);
                !self.bots[i].en_route.is_empty()
            }
            Some(Goal::Group) if !on_way => self.beside_leader(i, body, v),
            Some(Goal::Duel) if !on_way && body.target.is_none() => self.beside_rival(i, body, v),
            Some(Goal::Station) if !on_way && b.plan.map == Some(v.map) => {
                if !calm || body.target.is_some() {
                    return false;
                }
                let spot = b.plan.crew;
                body.target = self.pick_pilot(i, body, v);
                if body.target.is_some() {
                    return false;
                }
                // it holds its place in the row
                if let Some((x, y)) = spot.and_then(|c| self.crew_spot(c)) {
                    let to = Pos { x, y };
                    if to.distance(body.at) > 120.0 {
                        body.fly(v, to, 80.0);
                    }
                }
                true
            }
            Some(Goal::Assist | Goal::Pvp) if !on_way && calm && body.target.is_none() => {
                if b.goal == Some(Goal::Pvp) && self.trail(i, body, v) {
                    return true;
                }
                let b = &self.bots[i];
                let Some(name) = b.plan.name.as_ref().map(|n| n.to_lowercase()) else {
                    return false;
                };
                let theirs = |s: &&SeenShip| s.alive && s.name.to_lowercase() == name;
                let Some(s) = v.scene.ships.iter().find(theirs) else {
                    return false;
                };
                if s.at.distance(body.at) <= 600.0 {
                    return false;
                }
                let to = body.around(s.at, 0.0, 250.0);
                body.fly(v, to, 400.0);
                true
            }
            _ => false,
        }
    }

    // ------------------------------------------------------------ the ways out
    /// The portals it can escape by: free, to a map it may enter.
    fn escapes(&self, i: usize, v: &View) -> Vec<Exit> {
        let b = &self.bots[i];
        let mut out = v.ground(b.company()).exits.clone();
        out.retain(|e| {
            !e.fee && roamed(e.to) && b.catalog().can_enter(e.to, b.company(), b.level())
        });
        out
    }

    /// To the nearest zone that protects it, where it recovers; through a portal when no zone does -> is it fleeing?
    fn flee(&mut self, i: usize, body: &mut Body, v: &View) -> bool {
        let now = v.now;
        body.target = None;
        let is_pilot = |u: &u64| v.scene.ship(PlayerId(*u)).is_some();
        if body.attackers(now).iter().any(is_pilot) {
            self.emp(i, body, v);
            if self.bots[i].trait_of("risk") < 0.6 {
                self.hide(i, body);
            }
            self.drop_mine(i, body, v);
        }
        let jumps = self.kind != Kind::Simple;
        let b = &mut self.bots[i];
        let company = b.company();
        let shelter = body.shelter.unwrap_or_else(|| {
            let zones = v.ground(company).zones.iter();
            let away = |z: &(f64, f64, f64)| (z.0 - body.at.x).hypot(z.1 - body.at.y) - z.2;
            let near = zones.min_by(|a, b| away(a).total_cmp(&away(b)));
            let map = b.catalog().links.name(v.map);
            b.event_at("fled", now, json!({"map": map}));
            near.map_or(Shelter::Portal, |z| Shelter::Zone(z.0, z.1, z.2))
        });
        body.shelter = Some(shelter);
        let exits = self.escapes(i, v);
        if let Shelter::Zone(x, y, r) = shelter {
            let middle = Pos::new(x, y);
            let d = body.at.distance(middle);
            if d > r * 0.8 {
                let k = r * 0.5 / d.max(1.0);
                let to = Pos::new(x + (body.at.x - x) * k, y + (body.at.y - y) * k);
                body.fly(v, to, 80.0);
                return true;
            }
            let gate = exits.iter().find(|e| e.at == middle);
            let hit = now - body.last_damage < SHELTER_HIT_SEC;
            let Some(gate) = gate.filter(|_| jumps && hit) else {
                return true;
            };
            body.shelter = Some(Shelter::Portal);
            self.bots[i].en_route = [gate.to].into();
        }
        let near = exits
            .into_iter()
            .min_by(|a, b| a.at.distance(body.at).total_cmp(&b.at.distance(body.at)));
        let Some(near) = near else {
            body.shelter = None;
            return false;
        };
        if !jumps {
            let to = body.around(near.at, 0.0, 200.0);
            body.fly(v, to, 400.0);
            return true;
        }
        let b = &mut self.bots[i];
        if b.en_route.front() != Some(&near.to) {
            b.en_route = [near.to].into();
        }
        self.leave_by_portal(i, body, v, true);
        true
    }

    /// To the portal of the next map; it jumps a few seconds after it got there.
    fn leave_by_portal(&mut self, i: usize, body: &mut Body, v: &View, urgent: bool) {
        let now = v.now;
        let b = &mut self.bots[i];
        let Some(to) = b.en_route.front().copied() else {
            return;
        };
        let last = b.en_route.back().copied().unwrap_or(to);
        if b.en_route.len() > 2
            && !urgent
            && let Some(cpu) = b.jump_cpu(last)
            && b.use_extra(cpu)
        {
            b.en_route = [last].into();
            b.count("jump_cpu", 1);
            body.acts.push(Act::Leave);
            return;
        }
        let Some(gate) = v.ground(b.company()).exit(to) else {
            b.en_route.clear();
            return;
        };
        if !urgent && now < body.since + body.takeoff {
            // Just arrived: it looks around first.
            if body.goal.is_none() {
                let near = body.around(body.at, 100.0, 350.0);
                body.fly(v, near, 80.0);
            }
            return;
        }
        let dock = match body.docks.get(&to) {
            Some(p) => *p,
            None => {
                let p = body.around(gate.at, 30.0, 140.0);
                body.docks.insert(to, p);
                p
            }
        };
        if gate.at.distance(body.at) > 180.0 {
            body.portal_at = None;
            if urgent {
                body.fly(v, dock, 80.0);
            } else {
                body.travel(v, dock, b.value().speed, 150.0);
            }
            return;
        }
        match body.portal_at {
            None => {
                let wait = if urgent {
                    0.8
                } else {
                    body.r.uniform(1.0, 2.5)
                };
                body.portal_at = Some(now + JUMP_SEC * wait);
                body.target = None;
            }
            Some(t) if now >= t => body.acts.push(Act::Leave),
            Some(_) => {}
        }
    }

    /// After `Act::Leave`: the bot is on the next map of its way.
    pub fn left(&mut self, i: usize, ground: &[Ground; 3], now: f64) {
        let map = self.bots[i].map();
        self.disembody(i, map, ground, now);
        if let Some(to) = self.bots[i].en_route.pop_front() {
            self.jump_to(i, to, now);
            let b = &mut self.bots[i];
            b.en_route_time = now + b.jump_sec();
        }
    }

    /// Its session is over: it leaves from its station or a portal.
    fn go_logout(&mut self, i: usize, body: &mut Body, v: &View) {
        body.target = None;
        let b = &mut self.bots[i];
        let own = v.ground(b.company());
        let near = |e: &&Exit| e.at.distance(body.at);
        let to = own.home.map(|h| Pos::new(h.0, h.1)).or_else(|| {
            let exits = own.exits.iter();
            exits
                .min_by(|a, b| near(a).total_cmp(&near(b)))
                .map(|e| e.at)
        });
        let Some(to) = to.filter(|p| p.distance(body.at) > 250.0) else {
            b.logout_ready = true;
            return;
        };
        let spot = body.docks.get(&0).copied();
        let spot = spot.filter(|p| p.distance(to) <= 200.0);
        let spot = spot.unwrap_or_else(|| body.around(to, 20.0, 140.0));
        body.docks.insert(0, spot);
        body.travel(v, spot, b.value().speed, 150.0);
    }
}

pub(crate) fn effect(all: &crate::gear::Effects, key: &str) -> f64 {
    all.get(key).map_or(0.0, number)
}

impl Bot {
    /// Where its ship appears, and since when it is there: where it was, or where the time since its arrival took it.
    fn appears(&mut self, own: &Ground, (w, h): (f64, f64), now: f64) -> (Pos, f64) {
        let arrival = self.arrival.take();
        let (x, y) = (number(&self.k["x"]), number(&self.k["y"]));
        if x > 300.0 && x < w - 300.0 && y > 300.0 && y < h - 300.0 {
            return (Pos::new(x, y), now);
        }
        let speed = self.value().speed;
        let r = &mut self.r;
        let anywhere = |r: &mut Random| {
            let x = r.uniform(600.0, (w - 600.0).max(600.0));
            Pos::new(x, r.uniform(600.0, (h - 600.0).max(600.0)))
        };
        let (from, since) = arrival.unwrap_or((None, now));
        let map = self.k["map"].as_i64().unwrap_or(1);
        let company = self.k["company"].as_i64().unwrap_or(1);
        let (mut at, near, far) = match (from, own.home) {
            (Some(from), _) => {
                let (x, y) = self.pack.catalog.links.arrival(from, map, Some(company));
                (Pos::new(number(&x), number(&y)), 80.0, 280.0)
            }
            (None, Some(home)) if arrival.is_some() => (Pos::new(home.0, home.1), 250.0, 1300.0),
            _ => return (anywhere(r), since),
        };
        let flown = (now - since - TAKEOFF_SEC).max(0.0) * speed * 0.8;
        let (a, mut d) = (r.uniform(0.0, TAU), r.uniform(near, far));
        if let Some(e) = self.en_route.front().and_then(|to| own.exit(*to)) {
            let f = (flown / e.at.distance(at).max(1.0)).min(0.85);
            at = Pos::new(at.x + (e.at.x - at.x) * f, at.y + (e.at.y - at.y) * f);
        } else if flown > WANDER {
            return (anywhere(r), since);
        } else {
            d += flown;
        }
        let keep = |v: f64, most: f64| v.min(most - 400.0).max(400.0).trunc();
        let at = Pos::new(keep(at.x + a.cos() * d, w), keep(at.y + a.sin() * d, h));
        (at, since)
    }

    pub(crate) fn in_clan(&self) -> bool {
        truthy(&self.k["clan"])
    }
}
