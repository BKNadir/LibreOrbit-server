//! Active items and particle weapons in a bot's hands (`bot/active_items.py`, the fight of `bot/particles.py`).

use super::ability::LINE;
use super::{Act, Body, View};
use crate::bot::Bot;
use crate::catalog::Catalog;
use crate::crowd::Crowd;
use crate::extras::{AIM1, AIM2, INSTA_SHIELD, SMART_BOMB};
use crate::number;
use crate::particles::element_index;
use crate::technology::{IMPULSE, LEECH, REPAIR, SHIELDS};
use lo_core::{EntityId, PlayerId};
use lo_world::Pos;
use lo_world::scene::SeenShip;
use serde_json::{Value, json};
use std::collections::HashMap;

const EMP: &str = "ammunition_specialammo_emp-01";
/// The rockets that slow and freeze.
const DCR: &str = "ammunition_specialammo_dcr-250";
const RIC: &str = "ammunition_specialammo_r-ic3";
const XENOMIT: i64 = 3;

// The client's attack types and particle looks.
const IMPULSE_ATTACK: i32 = 5;
pub const CANNON_ATTACK: i32 = 21;
pub const DRIVE_ATTACK: i32 = 22;
const THERMAL_LOOK: i64 = 8;
const ELECTRO_LOOK: i64 = 9;

/// A target's defense halves the damage at this many points; at most this share goes.
const DEFENSE_HALF: f64 = 5000.0;
const LENS_HALF: f64 = 2000.0;
const DEFENSE_CAP: f64 = 0.6;

/// What a player's breakers and lenses keep off, by element.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shell {
    pub points: [f64; 4],
    pub evasion: [f64; 4],
    pub lens: f64,
}

/// A Singularity Drive's field, at work.
#[derive(Clone, Debug)]
struct Field {
    at: Pos,
    area: f64,
    damage: f64,
    target: u64,
    pvp: bool,
    next: f64,
    left: i64,
}

/// The active items of a ship.
#[derive(Clone, Default)]
pub(super) struct Gadgets {
    ready: HashMap<&'static str, f64>,
    leech: f64,
    /// Battle Repair: the next second, those left, and its look's end.
    repair: Option<(f64, i64)>,
    repairing: f64,
    pub(super) hidden: bool,
    fields: Vec<Field>,
    /// Players a Midas cannot hold again yet.
    held: HashMap<u64, f64>,
}

impl Gadgets {
    fn ready(&self, name: &str, now: f64) -> bool {
        now >= self.ready.get(name).copied().unwrap_or(0.0)
    }

    fn wait(&mut self, name: &'static str, until: f64) {
        self.ready.insert(name, until);
    }

    /// The looks that are on.
    pub(super) fn looks(&self, c: &Catalog, uid: u64, now: f64) -> Vec<Value> {
        let on = [(LEECH, self.leech), (REPAIR, self.repairing)];
        let on = on.into_iter().filter(|l| now < l.1);
        on.map(|(tech, _)| look(uid, &c.items["technology"]["items"][tech]["visual"], true))
            .collect()
    }
}

/// What the particle weapons left on a bot or an alien.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Mark {
    /// Nidhogg's corrosion.
    stacks: f64,
    until: f64,
    /// Midas cannot hold it before this.
    free: f64,
}

/// What `points` of defense leave of a hit.
fn reduced(damage: f64, points: f64, half: f64) -> f64 {
    if points <= 0.0 {
        return damage;
    }
    damage * (1.0 - (points / (points + half)).min(DEFENSE_CAP))
}

fn look(uid: u64, modifier: &Value, on: bool) -> Value {
    json!({"userId": uid, "modifier": modifier, "attribute": 0, "additionalAttribute": "", "count": 0, "activated": on})
}

fn missed(kind: i32, target: u64) -> Act {
    let data = json!({"attackType": {"_": "AttackTypeModule", "attackTypeValue": kind}, "targetUserId": target, "skillColorId": 0});
    Act::Show("AttackMissedCommand".into(), data)
}

fn visual(kind: i64, from: u64, to: &[u64]) -> Act {
    let data = json!({"activatorId": from, "targetIds": to, "visualEffect": kind});
    Act::Show("PlayVisualEffectCommand".into(), data)
}

impl Body {
    fn text(&mut self, text: String) {
        self.acts.push(Act::Show(LINE.into(), json!(text)));
    }

    /// A look now, and its end.
    fn lit(&mut self, uid: u64, modifier: &Value, sec: f64) {
        let name = "VisualModifierCommand";
        let on = look(uid, modifier, true);
        self.acts.push(Act::Show(name.into(), on));
        let off = look(uid, modifier, false);
        self.acts.push(Act::Later(sec, name.into(), off));
    }

    fn healed(&mut self, hp: f64, shield: f64) {
        self.hp += hp;
        self.shield += shield;
        self.acts.push(Act::Heal {
            hp: hp as i64,
            shield: shield as i64,
        });
    }

    /// `leech`: a part of its laser's damage repairs the hull.
    pub(super) fn leech(&mut self, c: &Catalog, damage: i64, now: f64) {
        if now < self.gadgets.leech {
            let part = number(&c.items["technology"]["items"][LEECH]["laser_hp"]);
            let hp = (damage as f64 * part).min(self.max_hp - self.hp);
            if hp >= 1.0 {
                self.healed(hp, 0.0);
            }
        }
    }

    /// A shot shows it again.
    pub(super) fn decloak(&mut self, uid: u64) {
        if std::mem::take(&mut self.gadgets.hidden) {
            self.text(format!("0|n|INV|{uid}|0"));
        }
    }
}

impl Bot {
    /// Xenomit from its hold.
    fn spend_xenomit(&mut self, n: i64) -> bool {
        let left = self.cargo(XENOMIT) - n;
        if left < 0 {
            return false;
        }
        if left > 0 {
            self.k["cargo"]["3"] = json!(left);
        } else if let Some(all) = self.k["cargo"].as_object_mut() {
            all.shift_remove("3");
        }
        true
    }

    /// The price of Insta-Shield and Smart Bomb: mines, or Xenomit -> paid?
    fn pay_item(&mut self, c: &Value) -> bool {
        let mine = c["mine"].as_str().unwrap_or_default();
        let n = number(&c["mine_count"]);
        if self.stock(mine) as f64 >= n {
            return self.spend(mine, n) == n;
        }
        self.spend_xenomit(number(&c["xenomit"]) as i64)
    }

    /// An AIM CPU against a hard target: ten Xenomit a shot -> its new chance to hit.
    pub(super) fn aimed(&mut self, chance: f64, hard: bool) -> f64 {
        let cpu = [AIM2, AIM1].into_iter().find(|c| self.has_extra(c));
        let Some(cpu) = cpu.filter(|_| hard && self.may("extras")) else {
            return chance;
        };
        let items = &self.catalog().items;
        let price = number(&items["combat_items"]["aim_cpu"]["xenomit"]) as i64;
        let aim = number(&items["extras"][cpu]["aim"]);
        if !self.spend_xenomit(price) {
            return chance;
        }
        1.0 - (1.0 - chance) * (1.0 - aim)
    }
}

impl Crowd {
    // ------------------------------------------------------------ technologies
    fn backup_shields(&mut self, i: usize, body: &mut Body, now: f64) -> bool {
        let catalog = self.pack.catalog.clone();
        let tech = &catalog.items["technology"]["items"][SHIELDS];
        if !body.gadgets.ready(SHIELDS, now) || !self.bots[i].use_technology(SHIELDS) {
            return false;
        }
        body.gadgets
            .wait(SHIELDS, now + number(&tech["cooldown_sec"]));
        body.healed(0.0, number(&tech["shield"]));
        let name = tech["old"].as_str().unwrap_or_default();
        body.text(format!("0|n|A|S|{name}|{}", self.bots[i].uid()));
        true
    }

    fn battle_repair(&mut self, i: usize, body: &mut Body, now: f64) -> bool {
        let catalog = self.pack.catalog.clone();
        let tech = &catalog.items["technology"]["items"][REPAIR];
        if !body.gadgets.ready(REPAIR, now) || !self.bots[i].use_technology(REPAIR) {
            return false;
        }
        let sec = number(&tech["duration_sec"]);
        body.gadgets
            .wait(REPAIR, now + number(&tech["cooldown_sec"]));
        body.gadgets.repair = Some((now + 1.0, sec as i64));
        body.gadgets.repairing = now + sec;
        body.lit(self.bots[i].uid() as u64, &tech["visual"], sec);
        true
    }

    fn energy_leech(&mut self, i: usize, body: &mut Body, now: f64) {
        let catalog = self.pack.catalog.clone();
        let tech = &catalog.items["technology"]["items"][LEECH];
        let free = now >= body.gadgets.leech && body.gadgets.ready(LEECH, now);
        if !free || !self.bots[i].use_technology(LEECH) {
            return;
        }
        let sec = number(&tech["duration_sec"]);
        body.gadgets.leech = now + sec;
        body.gadgets
            .wait(LEECH, now + sec + number(&tech["cooldown_sec"]));
        body.lit(self.bots[i].uid() as u64, &tech["visual"], sec);
    }

    /// Three aliens or more around: the shields of the nearest ones.
    pub(super) fn chain_impulse(&mut self, i: usize, body: &mut Body, v: &View) {
        const LEAST: usize = 3;
        if !body.gadgets.ready(IMPULSE, v.now) || self.bots[i].stock(IMPULSE) <= 0 {
            return;
        }
        let catalog = self.pack.catalog.clone();
        let tech = &catalog.items["technology"]["items"][IMPULSE];
        let mut near = aliens_near(v, body.at, number(&tech["radius"]), &[]);
        near.truncate(number(&tech["target"]) as usize);
        if near.len() < LEAST || !self.bots[i].use_technology(IMPULSE) {
            return;
        }
        body.gadgets
            .wait(IMPULSE, v.now + number(&tech["cooldown_sec"]));
        let ids: Vec<String> = near.iter().map(u64::to_string).collect();
        let uid = self.bots[i].uid();
        body.text(format!("0|n|ECI|1|{uid}|{}", ids.join("|")));
        for target in near {
            let shield = v.scene.alien(EntityId(target)).map_or(0, |a| a.shield);
            body.acts.push(Act::Beam {
                target,
                damage: shield.min(number(&tech["damage"]) as i64),
                kind: IMPULSE_ATTACK,
                cannon: 0,
                ammo: String::new(),
                shield: true,
            });
        }
    }

    // ------------------------------------------------------------ CPUs
    fn insta_shield(&mut self, i: usize, body: &mut Body, now: f64) -> bool {
        let catalog = self.pack.catalog.clone();
        let c = &catalog.items["combat_items"]["insta_shield"];
        let b = &mut self.bots[i];
        let has = b.has_extra(INSTA_SHIELD) && b.may("extras");
        if !has || !body.gadgets.ready(INSTA_SHIELD, now) || !b.pay_item(c) {
            return false;
        }
        body.gadgets
            .wait(INSTA_SHIELD, now + number(&c["cooldown_sec"]));
        body.acts.push(Act::Afflict {
            target: b.uid() as u64,
            kind: "immune_until",
            sec: number(&c["duration_sec"]),
            value: json!(1.0),
            source: INSTA_SHIELD.into(),
        });
        body.text(format!("0|n|ISH|{}", b.uid()));
        true
    }

    fn smart_bomb(&mut self, i: usize, body: &mut Body, v: &View) {
        let catalog = self.pack.catalog.clone();
        let c = &catalog.items["combat_items"]["smart_bomb"];
        let company = self.bots[i].company();
        let radius = number(&c["radius"]);
        let ships = v.scene.ships.iter();
        let victims: Vec<&SeenShip> = ships
            .filter(|s| s.faction != company && s.at.distance(body.at) <= radius)
            .filter(|s| self.may_attack(i, body, v, s))
            .collect();
        if victims.is_empty() || body.r.random() >= 0.5 {
            return;
        }
        let b = &mut self.bots[i];
        let has = b.has_extra(SMART_BOMB) && b.may("extras");
        if !has || !body.gadgets.ready(SMART_BOMB, v.now) || !b.pay_item(c) {
            return;
        }
        body.gadgets
            .wait(SMART_BOMB, v.now + number(&c["cooldown_sec"]));
        body.text(format!("0|n|SMB|{}", b.uid()));
        b.count("smart_bomb", 1);
        for s in victims {
            let damage = s.hp as f64 * number(&c["hp"]) + s.shield as f64 * number(&c["shield"]);
            body.acts.push(Act::Blast {
                target: s.player.0,
                damage: damage as i64,
                hull: false,
            });
        }
    }

    /// Those who aim at it lose it, and cannot aim at it again for a moment.
    pub(super) fn emp(&mut self, i: usize, body: &mut Body, v: &View) {
        let catalog = self.pack.catalog.clone();
        let c = &catalog.items["combat_items"]["emp"];
        let (uid, company) = (self.bots[i].uid() as u64, self.bots[i].company());
        let bots: Vec<usize> = self
            .bodies(v.map)
            .filter(|o| {
                let o = &self.bots[*o];
                let on_it = o.body.as_ref().is_some_and(|b| b.target == Some(uid));
                on_it && o.company() != company
            })
            .collect();
        // The map does not know whom a player selected: one who hits it has.
        let players = body.attackers(v.now).into_iter();
        let player = players
            .filter(|u| self.pilot_of(*u).is_none())
            .any(|u| v.scene.ship(PlayerId(u)).is_some());
        let safe = v.ground(company).protects(body.at);
        let b = &mut self.bots[i];
        if !(player || !bots.is_empty())
            || safe
            || !body.gadgets.ready(EMP, v.now)
            || b.stock(EMP) <= 0
        {
            return;
        }
        b.spend(EMP, 1.0);
        b.count("emp", 1);
        body.gadgets.wait(EMP, v.now + number(&c["cooldown_sec"]));
        body.text(format!("0|n|EMP|{uid}"));
        body.acts.push(Act::Jam(number(&c["daze_sec"])));
        for o in bots {
            if let Some(o) = &mut self.bots[o].body {
                o.target = None;
            }
        }
    }

    pub(super) fn hide(&mut self, i: usize, body: &mut Body) {
        let b = &mut self.bots[i];
        if body.gadgets.hidden || !b.cloak() {
            return;
        }
        b.count("hidden", 1);
        body.gadgets.hidden = true;
        body.text(format!("0|n|INV|{}|1", b.uid()));
    }

    // ------------------------------------------------------------ the decision
    /// `combat`: its defenses in danger, a bomb among enemies, the leech against pilots.
    pub(super) fn use_items(&mut self, i: usize, body: &mut Body, v: &View, ratio: f64) {
        let now = v.now;
        let attackers = body.attackers(now);
        let is_ship = |u: &u64| v.scene.ship(PlayerId(*u)).is_some();
        let pilots = attackers.iter().filter(|u| is_ship(u)).count();
        if pilots > 0 && ratio < 0.35 {
            self.insta_shield(i, body, now);
        }
        if !attackers.is_empty() && ratio < 0.4 && !self.backup_shields(i, body, now) {
            self.battle_repair(i, body, now);
        }
        if pilots >= 2 {
            self.emp(i, body, v);
        }
        let target = body.target.filter(is_ship);
        if pilots == 0 && target.is_none() {
            return;
        }
        self.energy_leech(i, body, now);
        if self.bots[i].trait_of("aggression") > 0.5 {
            self.smart_bomb(i, body, v);
        }
        let player = target.filter(|t| self.pilot_of(*t).is_none());
        if let Some(s) = player.and_then(|t| v.scene.ship(PlayerId(t))) {
            self.slow_down(i, body, v, s, ratio);
        }
    }

    /// The rocket that slows the player it attacks, or freezes them when it is in danger.
    fn slow_down(&mut self, i: usize, body: &mut Body, v: &View, s: &SeenShip, ratio: f64) {
        let now = v.now;
        let held = ["slow", "frozen"]
            .iter()
            .any(|k| !s.effects.get(k, now).is_empty());
        if held || !self.may("custom_ammunition") || !self.may_attack(i, body, v, s) {
            return;
        }
        let catalog = self.pack.catalog.clone();
        let keen = ratio < 0.6 || self.bots[i].trait_of("aggression") > 0.5;
        for (loot, wanted) in [(RIC, ratio < 0.35), (DCR, keen)] {
            let row = &catalog.items["rockets"][loot];
            let b = &mut self.bots[i];
            let near = s.at.distance(body.at) <= catalog.rocket_range(loot);
            if !wanted || !near || b.stock(loot) <= 0 || !body.gadgets.ready(loot, now) {
                continue;
            }
            let effect = row["effect"].as_object().and_then(|e| e.iter().next());
            let Some((kind, value)) = effect else {
                continue;
            };
            b.spend(loot, 1.0);
            b.count("slow_down", 1);
            body.gadgets.wait(loot, now + number(&row["cooldown_sec"]));
            let (target, sec) = (s.player.0, number(&value[1]));
            body.acts.push(Act::Afflict {
                target,
                kind: if kind == "frozen" { "frozen" } else { "slow" },
                sec,
                value: value[0].clone(),
                source: loot.into(),
            });
            let fx = row["fx"].as_str().unwrap_or_default();
            body.text(format!("0|n|fx|start|{fx}|{target}"));
            let end = json!(format!("0|n|fx|end|{fx}|{target}"));
            body.acts.push(Act::Later(sec, LINE.into(), end));
            return;
        }
    }

    // ------------------------------------------------------------ over time
    pub(super) fn gadgets_step(&mut self, i: usize, body: &mut Body, v: &View) {
        let now = v.now;
        if let Some((next, left)) = body.gadgets.repair.filter(|r| now >= r.0) {
            let tech = &self.pack.catalog.items["technology"]["items"][REPAIR];
            let hp = number(&tech["hp_sec"]).min(body.max_hp - body.hp);
            body.gadgets.repair = (left > 1).then_some((next + 1.0, left - 1));
            if hp >= 1.0 {
                body.healed(hp, 0.0);
            }
        }
        let mut fields = std::mem::take(&mut body.gadgets.fields);
        for f in fields.iter_mut().filter(|f| now >= f.next) {
            f.next += 1.0;
            f.left -= 1;
            self.field_hits(i, body, v, f);
        }
        fields.retain(|f| f.left > 0);
        body.gadgets.fields = fields;
    }

    // ------------------------------------------------------------ particle weapons
    /// The part more a corroded alien takes of a bot's hits.
    pub(super) fn corroded(&self, target: u64, now: f64) -> f64 {
        let on = self.marks.get(&target).filter(|m| now < m.until);
        let part = &self.pack.catalog.particle["cannon_common"]["abrasion"]["ratio"];
        1.0 + on.map_or(0.0, |m| m.stacks * number(part))
    }

    pub(super) fn fire_particles(&mut self, i: usize, body: &mut Body, v: &View, target: u64) {
        if !self.may("particle") {
            return;
        }
        self.marks.retain(|_, m| v.now < m.until.max(m.free));
        self.fire_cannon(i, body, v, target);
        self.fire_drives(i, body, v, target);
    }

    fn fire_cannon(&mut self, i: usize, body: &mut Body, v: &View, target: u64) {
        const CANNON: &str = "cannon";
        let now = v.now;
        let catalog = self.pack.catalog.clone();
        let c = &catalog.particle["cannon_common"];
        let Some(at) = self.place_of(target, v) else {
            return;
        };
        if !body.gadgets.ready(CANNON, now) || at.distance(body.at) > number(&c["range"]) {
            return;
        }
        let b = &mut self.bots[i];
        let Some((loot, slug)) = b.pick_slug() else {
            return;
        };
        if b.spend(&slug, 1.0) == 0.0 {
            return;
        }
        body.gadgets.wait(CANNON, now + number(&c["interval_sec"]));
        b.count("cannon", 1);
        let row = &catalog.particle["cannons"][&loot];
        let (kind, element) = (&row["cannonType"], row["element"].as_str());
        let element = element.unwrap_or_default();
        let hit = body.r.random() < number(&c["hit"]);
        let mut lands = hit;
        let more = number(&catalog.particle["slugs"][&slug]["multiplier"]);
        let share = &c["damage_range"];
        let mut damage =
            number(&row["base"]) * more * body.r.uniform(number(&share[0]), number(&share[1]));
        if body.r.random() < number(&c["crit"]) {
            damage *= 1.0 + number(&c["crit_damage"]);
        }
        let alien = v.scene.alien(EntityId(target)).is_some();
        let bot = self.pilot_of(target).filter(|_| !alien);
        if let Some(o) = bot {
            damage = reduced(damage, self.bots[o].breaker_defense(element), DEFENSE_HALF);
        } else if !alien {
            let shell = self.society.rival(target as i64).map(|r| r.shell);
            let (shell, n) = (shell.unwrap_or_default(), element_index(element));
            damage = reduced(damage, shell.points[n], DEFENSE_HALF);
            lands = hit && body.r.random() >= shell.evasion[n];
        }
        let uid = self.bots[i].uid() as u64;
        body.acts.push(Act::Show(
            "CannonAttackCommand".into(),
            json!({"cannonType": kind, "hit": hit, "attackerId": uid, "attackedId": target}),
        ));
        if !lands {
            body.acts.push(missed(CANNON_ATTACK, target));
            return;
        }
        let beam = |target: u64, damage: f64, ammo: &str| Act::Beam {
            target,
            damage: damage as i64,
            kind: CANNON_ATTACK,
            cannon: kind.as_i64().unwrap_or(0),
            ammo: ammo.to_string(),
            shield: false,
        };
        let worn = self.corroded(target, now);
        body.acts.push(beam(target, damage * worn, &slug));
        self.hold(
            body,
            target,
            &row["immobilize"],
            (alien, bot.is_some()),
            now,
        );
        if !alien {
            return;
        }
        match element {
            "thermal" => {
                let s = &c["splash"];
                let mut near = aliens_near(v, at, number(&s["radius"]), &[target]);
                near.truncate(number(&s["target"]) as usize);
                if near.is_empty() {
                    return;
                }
                body.acts.push(visual(THERMAL_LOOK, target, &near));
                for t in near {
                    let part = damage * number(&s["ratio"]) * self.corroded(t, now);
                    body.acts.push(beam(t, part, ""));
                }
            }
            "electro" => {
                let z = &c["chain"];
                let (mut seen, mut from) = (vec![target], at);
                while seen.len() < number(&z["target"]) as usize {
                    let near = aliens_near(v, from, number(&z["radius"]), &seen);
                    let Some(t) = near.first().copied() else {
                        break;
                    };
                    seen.push(t);
                    from = self.place_of(t, v).unwrap_or(from);
                }
                if seen.len() < 2 {
                    return;
                }
                body.acts.push(visual(ELECTRO_LOOK, target, &seen[1..]));
                for t in &seen[1..] {
                    damage *= 1.0 - number(&z["reduction"]);
                    let part = damage * self.corroded(*t, now);
                    body.acts.push(beam(*t, part, ""));
                }
            }
            "corrosive" => {
                let a = &c["abrasion"];
                let m = self.marks.entry(target).or_default();
                let stacks = if now < m.until { m.stacks } else { 0.0 };
                m.stacks = (stacks + 1.0).min(number(&a["multiplier"]));
                m.until = now + number(&a["sec"]);
            }
            _ => {}
        }
    }

    /// Midas: a chance to hold its target in place, which is then free of it for a while.
    fn hold(
        &mut self,
        body: &mut Body,
        target: u64,
        rule: &Value,
        (alien, bot): (bool, bool),
        now: f64,
    ) {
        let chance = number(&rule["chance"]);
        let player = !alien && !bot;
        let free = if player {
            body.gadgets.held.get(&target).copied()
        } else {
            self.marks.get(&target).map(|m| m.free)
        };
        if chance <= 0.0 || free.is_some_and(|t| now < t) || body.r.random() >= chance {
            return;
        }
        let sec = number(&rule[if alien { "pve_sec" } else { "pvp_sec" }]);
        let until = now + sec + number(&rule["immunity_sec"]);
        if player {
            body.gadgets.held.insert(target, until);
        } else {
            self.marks.entry(target).or_default().free = until;
        }
        body.acts.push(Act::Afflict {
            target,
            kind: "frozen",
            sec,
            value: json!(1.0),
            source: "aurum".into(),
        });
    }

    fn fire_drives(&mut self, i: usize, body: &mut Body, v: &View, target: u64) {
        const DRIVE: &str = "drive";
        let now = v.now;
        let catalog = self.pack.catalog.clone();
        let (p, rules) = (&catalog.particle, &catalog.particle["drive_common"]);
        let b = &mut self.bots[i];
        let drives: Vec<String> = b.fitted_drives().into_iter().map(str::to_string).collect();
        if drives.is_empty() || !body.gadgets.ready(DRIVE, now) {
            return;
        }
        let n = drives.len() as f64;
        let spools = p["gsp"].as_object().into_iter().flatten();
        let spool = spools
            .filter(|(g, _)| b.stock(g) as f64 >= n)
            .max_by(|a, b| number(a.1).total_cmp(&number(b.1)));
        let Some((spool, power)) = spool else {
            return;
        };
        let alien = v.scene.alien(EntityId(target)).map(|a| a.at);
        let ship = v.scene.ship(PlayerId(target)).map(|s| s.at);
        let Some(at) = alien.or(ship) else {
            return;
        };
        if at.distance(body.at) > number(&rules["range"]) || b.spend(spool, n) < n {
            return;
        }
        body.gadgets
            .wait(DRIVE, now + number(&rules["cooldown_sec"]));
        b.count("drive", 1);
        let names: Vec<&str> = drives.iter().map(String::as_str).collect();
        let (damage, area) = catalog.drive_power(&names);
        let best = names.iter().map(|l| number(&p["drives"][*l]["shot"]));
        let best = best.fold(0.0, f64::max) as i64;
        let looks = &rules["effect"][best.to_string()];
        let sec = number(&rules["duration_sec"]);
        let shot = looks[0].as_i64().unwrap_or(0);
        body.acts.push(visual(shot, b.uid() as u64, &[target]));
        body.lit(target, &looks[1], sec - 1.0);
        body.gadgets.fields.push(Field {
            at,
            area,
            damage: damage * number(power),
            target,
            pvp: alien.is_none(),
            next: now,
            left: sec as i64,
        });
    }

    /// A second of a drive's field.
    fn field_hits(&mut self, i: usize, body: &mut Body, v: &View, f: &Field) {
        let chance = number(&self.pack.catalog.particle["drive_common"]["hit"]);
        let mut hits = Vec::new();
        if !f.pvp {
            for t in aliens_near(v, f.at, f.area, &[]) {
                hits.push((t, f.damage * self.corroded(t, v.now)));
            }
        } else if let Some(s) = v.scene.ship(PlayerId(f.target))
            && s.at.distance(f.at) <= f.area
        {
            let bot = self.pilot_of(f.target);
            let lens = match bot {
                Some(o) => self.bots[o].lens_defense(),
                None => {
                    let r = self.society.rival(f.target as i64);
                    r.map_or(0.0, |r| r.shell.lens)
                }
            };
            if s.alive && (bot.is_some() || self.may_attack(i, body, v, s)) {
                hits.push((f.target, reduced(f.damage, lens, LENS_HALF)));
            }
        }
        for (target, damage) in hits {
            if body.r.random() < chance {
                body.acts.push(Act::Beam {
                    target,
                    damage: damage as i64,
                    kind: DRIVE_ATTACK,
                    cannon: 0,
                    ammo: String::new(),
                    shield: false,
                });
            }
        }
    }
}

/// The aliens around a point, the nearest first.
fn aliens_near(v: &View, at: Pos, radius: f64, skip: &[u64]) -> Vec<u64> {
    let all = v.scene.aliens.iter();
    let mut near: Vec<(f64, u64)> = all
        .filter(|a| !a.friendly && !skip.contains(&a.id.0))
        .map(|a| (a.at.distance(at), a.id.0))
        .filter(|a| a.0 <= radius)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.into_iter().map(|a| a.1).collect()
}
