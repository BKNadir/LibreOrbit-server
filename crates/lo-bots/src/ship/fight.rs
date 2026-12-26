//! Its shots, whom it attacks and what a fight between ships leaves (`bot/ship.py`).

use super::{Act, Body, COMBAT_SEC, View, effect};
use crate::bot::{Bot, Gain};
use crate::crowd::Crowd;
use crate::gear::counts;
use crate::goals::Goal;
use crate::lab::Part;
use crate::number;
use crate::personality::Emotion;
use crate::playstyle::Domain;
use crate::stock::HARD_SEC;
use lo_core::{EntityId, PlayerId};
use lo_world::Pos;
use lo_world::scene::SeenShip;
use serde_json::{Value, json};
use std::f64::consts::TAU;

/// How far it holds its fire open at someone who reached a safe zone.
const ATTACK_SEC: f64 = 5.0;
const PILOT_LOOK_SEC: f64 = 4.0;
/// Those called against an invader, and the time to the next call.
const DEFENSE_MAX: usize = 2;
const DEFENSE_SEC: f64 = 60.0;
const WAR: i64 = 3;

/// A player as an opponent.
#[derive(Clone, Copy, Debug)]
pub struct Rival {
    pub power: f64,
    pub company: i64,
    /// An administrator: nobody attacks them.
    pub untouchable: bool,
    /// What their breakers and lenses keep off.
    pub shell: super::active::Shell,
}

impl Crowd {
    /// The strength of a ship: a bot's own, or what the server says of a player.
    pub(super) fn power_of(&mut self, uid: u64) -> f64 {
        match self.pilot_of(uid) {
            Some(o) => self.bots[o].value().power,
            None => self.society.rival(uid as i64).map_or(50.0, |r| r.power),
        }
    }

    /// `can_attack_player`, `can_attack_bot`: may it fire at this ship?
    pub(super) fn may_attack(&self, i: usize, body: &Body, v: &View, s: &SeenShip) -> bool {
        let b = &self.bots[i];
        let uid = s.player.0;
        if b.is_warned("pvp", v.now) {
            return false;
        }
        if !s.alive || s.gone || s.immune || s.cloaked && body.target != Some(uid) {
            return false;
        }
        let tie = self.society.relation(b.int("clan"), s.clan);
        if b.in_clan() && b.int("clan") == s.clan || matches!(tie, 1 | 2) {
            return false;
        }
        let chasing = body.target == Some(uid)
            && body
                .chase
                .is_some_and(|(t, until)| t == uid && v.now < until);
        if s.jammed && body.target != Some(uid) {
            return false;
        }
        if s.protected && !chasing {
            return false;
        }
        if self.battle_of(i).is_some() && s.faction == b.company() {
            return false;
        }
        if self.pilot_of(uid).is_some() {
            return s.faction != b.company() || tie == WAR;
        }
        if self
            .society
            .rival(uid as i64)
            .is_some_and(|r| r.untouchable)
        {
            return false;
        }
        let links = &b.catalog().links;
        let name = links.name(v.map);
        let start = matches!(name.rsplit('-').next(), Some("1" | "2"));
        s.faction != b.company() || !(start && links.company(v.map) == Some(b.company()))
    }

    // ------------------------------------------------------------ the shots
    pub(super) fn fire(&mut self, i: usize, body: &mut Body, v: &View) {
        let now = v.now;
        let Some(target) = body.target else {
            if std::mem::take(&mut body.firing) {
                body.acts.push(Act::Cease);
            }
            return;
        };
        if now < body.next_shot || body.frozen {
            return;
        }
        let Some(at) = self.place_of(target, v) else {
            body.target = None;
            return;
        };
        let catalog = self.pack.catalog.clone();
        let combat = catalog.combat();
        let distance = at.distance(body.at);
        if distance > number(&combat["laser_range"]) {
            return;
        }
        let alien = v.scene.alien(EntityId(target));
        let ship = v.scene.ship(PlayerId(target)).filter(|_| alien.is_none());
        if let Some(s) = ship
            && !self.may_attack(i, body, v, s)
        {
            body.target = None;
            return;
        }
        // Disruptor's DDoL: a shot every few seconds.
        let held = body.effects.get("shot_disrupted", now);
        let held = held.first().map(|e| e["value"].clone());
        body.next_shot = now
            + match held.filter(|h| h[1].is_number()) {
                Some(h) => body.r.uniform(number(&h[0]), number(&h[1])),
                None => number(&combat["laser_interval_sec"]),
            };
        // Seen as soon as it fires.
        body.ab.cloaked = false;
        let pvp = ship.is_some();
        let b = &mut self.bots[i];
        let ehp = alien.map_or(0.0, |a| (a.max_hp + a.max_shield) as f64);
        let known = body.loaded.filter(|l| l.0 == target && b.stock(l.1) > 0);
        let ammo = known.map(|l| l.1).or_else(|| b.pick_laser(ehp, pvp));
        let lasers = b.outfit_lasers().max(1) as f64;
        let ammo = ammo.filter(|a| b.spend(a, lasers) != 0.0);
        let Some(ammo) = ammo else {
            // Out of ammunition until its next purchase.
            body.loaded = None;
            if std::mem::take(&mut body.firing) {
                body.acts.push(Act::Cease);
            }
            return;
        };
        body.loaded = Some((target, ammo));
        let lab = b.lab_bonus(Part::Laser);
        b.lab_spend(Part::Laser, lasers);
        body.firing = true;
        body.chase = Some((target, now + ATTACK_SEC));
        let hard = pvp || ehp / b.value().dps.max(1.0) > HARD_SEC;
        self.fire_rocket(i, body, v, target, pvp, distance);
        if hard {
            self.fire_salvo(i, body, target, pvp, distance, now);
        }
        self.fire_particles(i, body, v, target);
        body.decloak(self.bots[i].uid() as u64);
        if alien.is_some() {
            self.chain_impulse(i, body, v);
        }
        let worn = if alien.is_some() {
            self.corroded(target, now)
        } else {
            1.0
        };
        let b = &mut self.bots[i];
        let gear = b.gear();
        let modules = catalog.module_effects(gear);
        let mut chance = number(&combat["laser_hit_chance"])
            + catalog.skill_value(gear, "laser_hit_chance")
            + effect(&modules, "laser_hit_chance");
        chance = b.aimed(chance, hard);
        // Only another bot's own evasion counts, as in OpenOrbit.
        if let Some(s) = ship.filter(|_| self.uids.contains_key(&(target as i64))) {
            chance *= 1.0 - s.evasion;
        }
        let hit = body.r.random() < chance;
        // Sector Control: a company behind hits harder
        let behind = self.underdog(i);
        let b = &self.bots[i];
        let bot = ship.filter(|_| self.uids.contains_key(&(target as i64)));
        let taken = bot.map_or(1.0, |s| (1.0 + s.laser_taken).max(0.0));
        let damage = if hit {
            let k = b.ability_shots(body, "laser", now) * taken * (1.0 + behind);
            let dealt = b.salvo_damage(ammo, pvp, lab, body.r.uniform(0.0, 1.0)) as f64 * k;
            body.leech(&catalog, (dealt / taken.max(0.05)) as i64, now);
            (dealt * worn) as i64
        } else {
            0
        };
        body.acts.push(Act::Laser {
            target,
            color: b.laser_color(ammo),
            damage,
            ammo: ammo.to_string(),
            hit,
        });
    }

    fn fire_rocket(
        &mut self,
        i: usize,
        body: &mut Body,
        v: &View,
        target: u64,
        pvp: bool,
        distance: f64,
    ) {
        let catalog = self.pack.catalog.clone();
        let combat = catalog.combat();
        let b = &mut self.bots[i];
        if v.now < body.next_rocket {
            return;
        }
        let Some(rocket) = b.pick_rocket() else {
            return;
        };
        if distance > catalog.rocket_range(rocket) || b.spend(rocket, 1.0) == 0.0 {
            return;
        }
        let rapid = b.rapid_fire(body, v.now);
        body.next_rocket = v.now + rapid.unwrap_or_else(|| b.rocket_cooldown());
        let row = &catalog.items["rockets"][rocket];
        let modules = catalog.module_effects(b.gear());
        let usual = row["hit"].as_f64();
        let chance = usual.unwrap_or_else(|| number(&combat["rocket_hit_chance"]))
            + catalog.skill_value(b.gear(), "rocket_hit_chance")
            + effect(&modules, "rocket_hit_chance");
        let hit = body.r.random() < chance;
        let more = b.lab_bonus(Part::Rocket)
            + catalog.skill_value(b.gear(), "rocket")
            + effect(&modules, "rocket");
        let damage = weapon_damage(row, pvp)
            * body.r.uniform(0.85, 1.0)
            * (1.0 + more)
            * b.ability_shots(body, "rocket", v.now);
        if hit {
            b.lab_spend(Part::Rocket, 1.0);
        }
        body.acts.push(Act::Rocket {
            target,
            kind: row["uid"].as_i64().unwrap_or(1),
            damage: damage as i64,
            ammo: rocket.to_string(),
            hit,
            delay: 0.0,
        });
    }

    /// The launcher against a pilot or a tough alien: its rockets leave half a second apart.
    fn fire_salvo(
        &mut self,
        i: usize,
        body: &mut Body,
        target: u64,
        pvp: bool,
        distance: f64,
        now: f64,
    ) {
        let catalog = self.pack.catalog.clone();
        let rules = &catalog.items["combat_items"];
        let b = &mut self.bots[i];
        if now < body.next_salvo || distance > number(&rules["launcher"]["range"]) {
            return;
        }
        let Some(rocket) = b.pick_launcher_rocket() else {
            return;
        };
        let (capacity, gap) = b.salvo();
        let n = b.spend(rocket, capacity) as i64;
        if n == 0 {
            return;
        }
        body.next_salvo = now + gap;
        let row = &rules["launcher_ammo"][rocket];
        let power = b.ability_shots(body, "launcher", now);
        for k in 0..n {
            body.acts.push(Act::Rocket {
                target,
                kind: row["uid"].as_i64().unwrap_or(9),
                damage: (weapon_damage(row, pvp) * power) as i64,
                ammo: rocket.to_string(),
                hit: true,
                delay: k as f64 * 0.5,
            });
        }
        b.count("salvo", 1);
    }

    /// Behind it while a pilot chases it, not in a safe zone or on a first map.
    pub(super) fn drop_mine(&mut self, i: usize, body: &mut Body, v: &View) {
        const COOLDOWN: f64 = 20.0;
        let b = &mut self.bots[i];
        let name = b.catalog().links.name(v.map);
        let start = matches!(name.rsplit('-').next(), Some("1" | "2"));
        if v.now < body.next_mine || start || v.ground(b.company()).protects(body.at) {
            return;
        }
        let Some(mine) = b.pick_mine() else { return };
        if b.spend(mine, 1.0) == 0.0 {
            return;
        }
        body.next_mine = v.now + COOLDOWN * b.mine_cooldown_factor();
        b.count("mine", 1);
        body.acts.push(Act::Mine(mine.to_string()));
    }

    // ------------------------------------------------------------ its targets
    /// To the distance it likes; in range it circles its target.
    pub(super) fn approach(&mut self, i: usize, body: &mut Body, v: &View, at: Pos) {
        let b = &self.bots[i];
        let range = number(&b.catalog().combat()["laser_range"]);
        let wanted = b.combat_distance(range);
        let pvp = body
            .target
            .is_some_and(|t| v.scene.alien(EntityId(t)).is_none());
        let skill = b.skill(if pvp { Domain::Pvp } else { Domain::Combat });
        let distance = at.distance(body.at);
        let angle = (body.at.y - at.y).atan2(body.at.x - at.x);
        let to = |a: f64| Pos::new(at.x + a.cos() * wanted, at.y + a.sin() * wanted);
        if distance > (wanted + 120.0).min(range) || distance < 120.0 {
            let a = angle + body.r.uniform(-0.5, 0.5);
            body.fly(v, to(a), 80.0);
        } else if !body.moving
            && body.r.random() < (0.12 + 0.6 * b.style.orbit) * (0.55 + 0.9 * skill)
        {
            let side = *body
                .orbit
                .get_or_insert_with(|| *body.r.choice(&[-1.0, 1.0]));
            let a = angle + side * body.r.uniform(0.25, 0.6);
            body.fly(v, to(a), 40.0);
        }
    }

    /// The enemy pilot in sight worth attacking, if it feels like it.
    pub(super) fn pick_pilot(&mut self, i: usize, body: &mut Body, v: &View) -> Option<u64> {
        let now = v.now;
        if now - body.looked < PILOT_LOOK_SEC || !self.may("pvp") {
            return None;
        }
        body.looked = now;
        let catalog = self.pack.catalog.clone();
        let sight = number(&catalog.combat()["sight_range"]);
        let own = self.bots[i].value().power.max(0.5);
        let b = &self.bots[i];
        let at_home = catalog.links.company(v.map) == Some(b.company());
        let hunts = matches!(
            b.goal,
            Some(Goal::Pvp | Goal::Assist | Goal::Duel | Goal::Station)
        );
        let [aggression, rivalry, risk] = ["aggression", "rivalry", "risk"].map(|t| b.trait_of(t));
        let (confidence, clan) = (b.mood.get(Emotion::Confidence), b.int("clan"));
        let (company, me) = (b.company(), b.uid() as u64);
        let rival = b.plan.name.as_ref().filter(|_| b.goal == Some(Goal::Duel));
        let rival = rival.map(|n| n.to_lowercase());
        let near = |s: &&SeenShip| s.player.0 != me && s.at.distance(body.at) <= sight;
        let mut best: Option<(u64, f64)> = None;
        for s in v.scene.ships.iter().filter(near) {
            let uid = s.player.0;
            let bot = self.pilot_of(uid).is_some();
            if !bot && (s.faction == company || !self.may("attack_player")) {
                continue;
            }
            if !self.may_attack(i, body, v, s) {
                continue;
            }
            if rival.as_ref() == Some(&s.name.to_lowercase()) {
                return Some(uid);
            }
            let ratio = self.power_of(uid) / own;
            let memory = &self.bots[i].memory;
            let mut grudge = -memory.relation(&s.name, now).min(0.0);
            if self.society.relation(clan, s.clan) == WAR {
                grudge += 0.6;
            }
            grudge += self.bots[i].order_grudge(&s.name, s.clan, now);
            let defends = at_home && !bot;
            let mut p = (0.04 + 0.5 * aggression * rivalry) * if hunts { 2.2 } else { 1.0 };
            if defends {
                p = p.max(0.06) * (2.0 + aggression);
            }
            let most = if defends { 2.4 } else { 1.6 };
            p *= (most - ratio).max(0.0) * (0.5 + confidence) + grudge * 0.8;
            if ratio > 1.2 + risk + grudge + if defends { 0.5 } else { 0.0 } {
                p *= 0.1;
            }
            if p > best.map_or(0.0, |b| b.1) {
                best = Some((uid, p));
            }
        }
        let (uid, p) = best?;
        if body.r.random() >= (p * 0.5).min(0.9) {
            return None;
        }
        if at_home && self.pilot_of(uid).is_none() {
            self.call_defense(i, body.at, v, uid);
        }
        Some(uid)
    }

    /// At most two idle bots of its company join it against an invader.
    fn call_defense(&mut self, i: usize, at: Pos, v: &View, uid: u64) {
        let now = v.now;
        let next = self.defenses.entry(v.map).or_insert(0.0);
        if now < *next {
            return;
        }
        *next = now + DEFENSE_SEC;
        let Some(s) = v.scene.ship(PlayerId(uid)) else {
            return;
        };
        let company = self.bots[i].company();
        let mut free = Vec::new();
        for o in self.bodies(v.map).collect::<Vec<_>>() {
            let b = &self.bots[o];
            let busy = b
                .goal
                .is_some_and(|g| g.is_run() || matches!(g, Goal::Duel | Goal::Group));
            let Some(theirs) = b
                .body
                .as_ref()
                .filter(|_| o != i && b.company() == company && !busy && b.en_route.is_empty())
            else {
                continue;
            };
            let idle = theirs.target.is_none() && now - theirs.last_damage >= COMBAT_SEC;
            let distance = theirs.at.distance(at);
            if !idle || distance >= 6000.0 || !self.may_attack(o, theirs, v, s) {
                continue;
            }
            let keen = 0.3 + 0.6 * b.trait_of("aggression");
            if self.bots[o].r.random() < keen {
                free.push((distance, o));
            }
        }
        free.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, o) in free.into_iter().take(DEFENSE_MAX) {
            if let Some(body) = &mut self.bots[o].body {
                body.target = Some(uid);
                body.looked = now;
            }
        }
    }

    /// The nearest enemy of the map it dares to fight: a hunter does not have to meet one by chance.
    pub(super) fn seek_enemy(&mut self, i: usize, body: &Body, v: &View) -> Option<Pos> {
        if !self.may("pvp") {
            return None;
        }
        let own = self.bots[i].value().power.max(0.5);
        let b = &self.bots[i];
        let most = 1.6 + b.trait_of("risk") + b.mood.get(Emotion::Anger);
        let (me, company) = (b.uid() as u64, b.company());
        let mut best: Option<(f64, Pos)> = None;
        for s in v.scene.ships.iter().filter(|s| s.player.0 != me) {
            let bot = self.pilot_of(s.player.0).is_some();
            if !bot && (s.faction == company || !self.may("attack_player")) {
                continue;
            }
            if !self.may_attack(i, body, v, s) || self.power_of(s.player.0) / own > most {
                continue;
            }
            let d = s.at.distance(body.at);
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, s.at));
            }
        }
        best.map(|b| b.1)
    }

    // ------------------------------------------------------------ what a fight leaves
    /// Its ship was destroyed.
    pub fn bot_destroyed(&mut self, i: usize, by: Option<u64>, name: &str, alien: bool, now: f64) {
        self.set_time(now);
        let b = &mut self.bots[i];
        if let Some(body) = b.body.take() {
            (b.k["x"], b.k["y"]) = (json!(body.at.x as i64), json!(body.at.y as i64));
        }
        b.embodied = false;
        b.carry = None;
        b.last_step = now;
        match by.filter(|_| !alien) {
            Some(uid) => {
                let killer = self.pilot_of(uid).map(|o| self.bots[o].name().to_string());
                let killer = killer.unwrap_or_else(|| name.to_string());
                self.death(i, "player", Some(&killer), now);
            }
            None => self.death(i, "npc", None, now),
        }
    }

    /// It destroyed a pilot, a player or another bot.
    pub fn pilot_killed(&mut self, i: usize, uid: u64, name: &str, ship: &str, now: f64) {
        self.set_time(now);
        if let Some(loser) = self.pilot_of(uid) {
            self.kill(i, loser, now);
        } else {
            let b = &mut self.bots[i];
            let (ep, honor) = b.kill_reward(uid as i64, ship, now);
            let gain = Gain {
                ep,
                honor,
                ..Gain::default()
            };
            b.reward(None, b.speed(), gain);
            b.pilot_destroyed(ship);
            b.memory.event(name, "i_killed", now, 1.0);
            b.mood.push(Emotion::Morale, 0.12);
            b.mood.push(Emotion::Confidence, 0.1);
            b.mood.push(Emotion::Anger, -0.3);
            b.event_at("i_killed_player", now, json!({"name": name}));
        }
        let b = &mut self.bots[i];
        b.pilot_for_quest();
        if let Some(body) = &mut b.body {
            body.target = None;
        }
    }

    /// Its part of an alien's reward (`npc_reward`); `share`: among how many it is divided.
    pub fn alien_killed(
        &mut self,
        i: usize,
        tip: &str,
        reward: &Value,
        share: f64,
        own: bool,
        now: f64,
    ) {
        self.set_time(now);
        let catalog = self.pack.catalog.clone();
        let b = &mut self.bots[i];
        b.extra_loot(tip, 1.0);
        b.event_drop(b.map(), tip);
        let k = b.start_map_cut(b.map()) / share.max(1e-9);
        let of = |key: &str| number(&reward[key]) * k;
        let gain = Gain {
            ep: of("ep"),
            credits: of("credits"),
            uridium: of("uridium"),
            honor: of("honor"),
        };
        b.reward(Some("npc"), b.speed(), gain);
        b.count("npc", 1);
        let points = catalog.alien_points(tip);
        b.count(
            "npc_points",
            if points.fract() == 0.0 {
                json!(points as i64)
            } else {
                json!(points)
            },
        );
        b.aliens_destroyed(tip, 1);
        let pause = number(&b.k["personality"]["reaction_sec"]);
        if own && let Some(body) = &mut b.body {
            // It looks at what is left of it.
            body.target = None;
            body.next_think = now + body.r.uniform(0.8, 2.5) * pause;
        }
    }

    /// The ores an alien leaves for it.
    pub fn cargo_of(&self, i: usize, tip: &str) -> Vec<(i64, i64)> {
        let b = &self.bots[i];
        if !b.may("cargo") {
            return Vec::new();
        }
        b.catalog().alien_cargo(tip, b.level(), Some(b.map()))
    }
}

impl crate::catalog::Catalog {
    pub(super) fn rocket_range(&self, rocket: &str) -> f64 {
        let combat = self.combat();
        let range = combat["rocket_ranges"][rocket].as_f64();
        let range = range.unwrap_or_else(|| number(&combat["rocket_range"]));
        (range * self.settings.multiplier("weapon_range", None)).trunc()
    }
}

fn weapon_damage(row: &Value, pvp: bool) -> f64 {
    let own = row["pvp_damage"].as_f64().filter(|_| pvp);
    own.unwrap_or_else(|| number(&row["damage"]))
}

impl Bot {
    pub fn outfit_lasers(&self) -> usize {
        self.catalog()
            .outfit(self.gear(), self.shield_share())
            .lasers
            .len()
    }

    /// The damage of all its lasers; `luck` between 0 and 1.
    fn salvo_damage(&self, ammo: &str, pvp: bool, lab: f64, luck: f64) -> i64 {
        let c = self.catalog();
        let gear = self.gear();
        let lasers: f64 = c.outfit(gear, self.shield_share()).lasers.iter().sum();
        let modules = c.module_effects(gear);
        let hunting = if pvp { "pvp" } else { "npc" };
        let modules = 1.0 + effect(&modules, "laser") + effect(&modules, hunting);
        let roll = crate::gear::list(&c.items["damage_random"]);
        let (low, high) = (number(&roll[0]), number(&roll[1]));
        let damage = lasers
            * self.laser_multiplier(ammo)
            * (1.0 + lab)
            * c.laser_factor(gear, pvp)
            * modules
            * (low + (high - low) * luck);
        damage as i64
    }

    fn laser_color(&self, ammo: &str) -> i64 {
        let colors = &self.catalog().items["laser_colors"];
        let full = &colors["full_set"];
        let special = crate::gear::list(&full["lasers"]);
        let mut fitted = counts(self.gear(), "laser").filter(|l| l.1 != 0).peekable();
        let all = fitted.peek().is_some() && fitted.all(|l| special.iter().any(|s| s == l.0));
        let own = full["ammunition"][ammo].as_i64().filter(|_| all);
        own.or(colors["ammunition"][ammo].as_i64()).unwrap_or(0)
    }
}

/// A direction at random.
pub(super) fn any_way(body: &mut Body) -> f64 {
    body.r.uniform(0.0, TAU)
}
