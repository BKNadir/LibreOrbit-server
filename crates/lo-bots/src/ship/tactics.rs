//! How drafted bots play as a team (`bot/tactics.py`): Team Deathmatch here, Sector Control in `sector`, Capture the
//! Beacon and Spaceball in `beacon`.
//!
//! Once a second each side makes a plan from one look at the pilots: where the team is, where the enemy comes from, whom to shoot, whom to
//! cover, when to pull back. Each pilot then flies its part of it, with its own reactions and mistakes.

pub mod beacon;
mod sector;

use super::{Body, View};
use crate::abilities::kinds;
use crate::bot::Bot;
use crate::crowd::Crowd;
use crate::number;
use crate::playstyle::Domain;
use lo_core::PlayerId;
use lo_core::pyrandom::Random;
use lo_game::team_match::Front;
use lo_world::Pos;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;
use std::sync::Arc;

const PLAN_SEC: f64 = 1.0;
const SAY_SEC: f64 = 20.0;
/// Ships this close are in the same fight.
const NEAR: f64 = 1500.0;
/// Waiting ships keep this far apart.
const STACK: f64 = 160.0;
/// The last seconds of a countdown, when some turn towards the way out.
const LEAN_SEC: f64 = 6.0;
/// Those who leave the spawn together after a respawn.
const REGROUP_MIN: usize = 2;
const HEALER_REACH: f64 = 2500.0;
const FOCUS_REACH: f64 = 2500.0;
/// A pilot pulls out below this share of hull and shield, a careful one earlier; the least chance to notice it.
const LOW_HP: f64 = 0.10;
const NOTICE: f64 = 0.15;
/// How long a hit counts.
const HIT_SEC: f64 = 4.0;
const FINISH: f64 = 600.0;

/// A player's match, as its bots know it.
#[derive(Clone, Debug, Default)]
pub struct Battle {
    pub map: i64,
    pub hero: i64,
    /// The companies, the player's first, and where they come from.
    pub sides: Vec<i64>,
    pub spawns: Vec<(f64, f64)>,
    pub radius: f64,
    pub attack_at: f64,
    pub over: bool,
    pub pilots: Vec<usize>,
    /// Those that were destroyed at least once.
    pub fell: HashSet<usize>,
    pub plans: Plans,
    /// The control points, in Sector Control.
    pub front: Option<Front>,
}

/// The present plan, and when it is made again.
#[derive(Clone, Debug, Default)]
pub struct Plans {
    plan: Option<Arc<Plan>>,
    next: f64,
}

impl Battle {
    fn side(&self, company: i64) -> usize {
        let at = self.sides.iter().position(|c| *c == company);
        at.unwrap_or(1)
    }

    fn spawn(&self, side: usize) -> Pos {
        Pos::new(self.spawns[side].0, self.spawns[side].1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Healer,
    Tank,
    Flanker,
    Line,
}

/// A pilot of the match at the moment of the plan.
#[derive(Clone, Debug)]
struct Unit {
    uid: u64,
    /// `None`: the player.
    bot: Option<usize>,
    side: usize,
    at: Pos,
    /// Where it flies.
    to: Pos,
    /// The share of its hull and shield left.
    ratio: f64,
    hidden: bool,
    /// How many hit it a moment ago.
    hits: usize,
    power: f64,
    speed: f64,
    hp: f64,
}

/// What a side wants.
#[derive(Clone, Debug)]
struct Aim {
    anchor: Pos,
    dir: (f64, f64),
    focus: Option<u64>,
    retreat: bool,
    /// An ally in trouble, and those who shoot at it.
    peel: Vec<(u64, Pos, Vec<u64>)>,
    seen: bool,
    rally: Pos,
}

#[derive(Clone, Debug)]
struct Plan {
    units: Vec<Unit>,
    roles: HashMap<u64, Role>,
    /// Each side's, in Team Deathmatch.
    aims: Vec<Aim>,
    /// In Sector Control.
    sector: sector::Orders,
}

impl Plan {
    fn unit(&self, uid: u64) -> Option<&Unit> {
        self.units.iter().find(|u| u.uid == uid)
    }

    /// The nearest ally who heals, for this ship.
    fn healer(&self, uid: u64, side: usize, me: Pos) -> Option<&Unit> {
        let healers = self.units.iter().filter(|u| {
            let heals = self.roles.get(&u.uid) == Some(&Role::Healer);
            heals && u.side == side && u.uid != uid && u.at.distance(me) <= HEALER_REACH
        });
        healers.min_by(|a, b| a.at.distance(me).total_cmp(&b.at.distance(me)))
    }
}

/// What a pilot has in mind during a match.
#[derive(Clone, Debug, Default)]
pub(super) struct Mind {
    /// It gathers with others at its spawn until then.
    regroup: Option<f64>,
    back: bool,
    wait: Option<Wait>,
    /// It waits for its repair at the start area.
    repair: bool,
    task: Option<sector::Task>,
    /// A changed order, followed at that time.
    next: Option<(Option<sector::Task>, f64)>,
    /// Does it play for the Spaceball, and until when it stays so.
    ball: Option<(bool, f64)>,
}

#[derive(Clone, Debug)]
struct Wait {
    key: (i64, i64),
    next: f64,
    lean: Option<f64>,
}

fn mean(all: &[&Unit]) -> Option<Pos> {
    let n = all.len() as f64;
    let sum = |f: fn(&Unit) -> f64| all.iter().map(|u| f(u)).sum::<f64>() / n;
    (!all.is_empty()).then(|| Pos::new(sum(|u| u.at.x), sum(|u| u.at.y)))
}

/// The upper median, as `sorted(v)[len(v) // 2]`.
fn middle(v: impl Iterator<Item = f64>) -> f64 {
    let mut v: Vec<f64> = v.collect();
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2)
        .copied()
        .filter(|m| *m != 0.0)
        .unwrap_or(1.0)
}

impl Bot {
    /// The bot's own spot in a circle, always the same for one purpose.
    fn spot(&self, key: &str, at: Pos, r: f64) -> Pos {
        let mut q = Random::from_str_seed(&format!("{}|{key}", self.name()));
        let (a, d) = (q.uniform(0.0, TAU), r * q.uniform(0.05, 1.0).sqrt());
        Pos::new(at.x + a.cos() * d, at.y + a.sin() * d)
    }

    /// Below this share of hull and shield it pulls out; its chance to notice it.
    fn limits(&self) -> (f64, f64) {
        let low = LOW_HP + 0.2 * (1.0 - self.trait_of("risk"));
        let aware = NOTICE + (1.0 - NOTICE) * self.skill(Domain::Survival);
        (low, aware)
    }

    fn reaction(&self) -> f64 {
        number(&self.k["personality"]["reaction_sec"])
    }

    /// A word to its team, now and then (`say`).
    fn tell_team(&mut self, what: &str, now: f64) {
        self.tell_about(what, json!({}), now);
    }

    fn tell_about(&mut self, what: &str, mut more: Value, now: f64) {
        if now - self.said >= SAY_SEC {
            self.said = now;
            more["sub"] = json!(what);
            self.event_at("team", now, more);
        }
    }
}

/// Into a circle.
fn clamp(p: Pos, at: Pos, r: f64) -> Pos {
    let d = p.distance(at);
    if d <= r || d == 0.0 {
        return p;
    }
    Pos::new(at.x + (p.x - at.x) * r / d, at.y + (p.y - at.y) * r / d)
}

impl Crowd {
    /// The match its ship is in on this map.
    pub(super) fn battle_of(&self, i: usize) -> Option<i64> {
        let hero = self.bots[i].draft.as_ref()?.hero;
        self.battles.contains_key(&hero).then_some(hero)
    }

    // ------------------------------------------------------------ the plan
    fn units(&mut self, b: &Battle, v: &View) -> Vec<Unit> {
        let mut out: Vec<Unit> = Vec::new();
        for i in b.pilots.iter().copied() {
            let bot = &mut self.bots[i];
            let uid = bot.uid() as u64;
            let side = b.side(bot.company());
            let d = bot.value();
            let Some(s) = v.scene.ship(PlayerId(uid)).filter(|s| s.alive) else {
                continue;
            };
            let Some(body) = &self.bots[i].body else {
                continue;
            };
            let recent = body.attackers.iter().filter(|a| v.now - a.1 < HIT_SEC);
            out.push(Unit {
                uid,
                bot: Some(i),
                side,
                at: s.at,
                to: body.goal.filter(|_| s.moving).unwrap_or(s.at),
                ratio: (s.hp + s.shield) as f64 / (d.hp + d.shield).max(1.0),
                hidden: s.cloaked,
                hits: recent.count(),
                power: d.power,
                speed: d.speed * s.pace,
                hp: d.hp,
            });
        }
        let hero = v.scene.ship(PlayerId(b.hero as u64));
        if let Some(s) = hero.filter(|s| s.alive) {
            let n = out.len() as f64;
            let power = out.iter().map(|u| u.power).sum::<f64>() / n.max(1.0);
            let hero = Unit {
                uid: b.hero as u64,
                bot: None,
                side: 0,
                at: s.at,
                to: s.at,
                ratio: (s.hp + s.shield) as f64 / (s.max_hp + s.max_shield).max(1) as f64,
                hidden: s.cloaked,
                hits: 0,
                power: if out.is_empty() { 1.0 } else { power },
                speed: 0.0,
                hp: 0.0,
            };
            out.insert(0, hero);
        }
        out
    }

    /// What each pilot is good for: its abilities, then its ship and its temper.
    fn roles(&self, units: &[Unit]) -> HashMap<u64, Role> {
        let mut out = HashMap::new();
        for side in 0..=units.iter().map(|u| u.side).max().unwrap_or(0) {
            let mine = || units.iter().filter(|u| u.side == side && u.bot.is_some());
            let (speed, hp) = (
                middle(mine().map(|u| u.speed)),
                middle(mine().map(|u| u.hp)),
            );
            for u in mine() {
                let Some(b) = u.bot.map(|i| &self.bots[i]) else {
                    continue;
                };
                let items = self.ability_kinds(b);
                let has = |k: &[&str]| items.iter().any(|i| k.contains(i));
                let bold = b.trait_of("aggression");
                let role = if has(&["heal_ally", "shield_ally"]) {
                    Role::Healer
                } else if has(&["taunt"]) || has(&["defense"]) && u.hp >= hp {
                    Role::Tank
                } else if has(&["cloak", "speed"]) || u.speed >= speed * 1.15 && bold > 0.4 {
                    Role::Flanker
                } else if u.hp >= hp * 1.25 && bold > 0.5 {
                    Role::Tank
                } else {
                    Role::Line
                };
                out.insert(u.uid, role);
            }
        }
        out
    }

    fn ability_kinds(&self, b: &Bot) -> Vec<&'static str> {
        let items = self.pack.catalog.abilities_of(b.gear());
        items
            .iter()
            .flat_map(|a| kinds(a).iter().copied())
            .collect()
    }

    /// `tdm_plan`: each side's intentions, once a second.
    pub(super) fn plan_battle(&mut self, hero: i64, v: &View) {
        let Some(mut b) = self.battles.remove(&hero) else {
            return;
        };
        if v.now >= b.plans.next && !b.over {
            b.plans.next = v.now + PLAN_SEC;
            let units = self.units(&b, v);
            let roles = self.roles(&units);
            let old = b.plans.plan.take();
            let mut aims = Vec::new();
            let mut sector = sector::Orders::default();
            if let Some(front) = &b.front {
                let was = old.as_ref().map(|p| &p.sector);
                sector = self.assign(&b, front, &units, &roles, was, v.now);
            } else {
                for side in 0..2 {
                    let was = old.as_ref().and_then(|p| p.aims.get(side));
                    aims.push(self.aim(&b, &units, &roles, side, was, v.now));
                }
            }
            let plan = Plan {
                units,
                roles,
                aims,
                sector,
            };
            b.plans.plan = Some(Arc::new(plan));
        }
        self.battles.insert(hero, b);
    }

    fn aim(
        &mut self,
        b: &Battle,
        units: &[Unit],
        roles: &HashMap<u64, Role>,
        side: usize,
        was: Option<&Aim>,
        now: f64,
    ) -> Aim {
        let (home, away) = (b.spawn(side), b.spawn(1 - side));
        let mine: Vec<&Unit> = units.iter().filter(|u| u.side == side).collect();
        let foes = units.iter().filter(|u| u.side != side && !u.hidden);
        let foes: Vec<&Unit> = foes.collect();
        let out = mine.iter().filter(|u| u.at.distance(home) > b.radius);
        let out: Vec<&Unit> = out.copied().collect();
        let anchor = mean(&out).or_else(|| mean(&mine)).unwrap_or(home);
        let seen = foes.iter();
        let seen: Vec<&Unit> = seen
            .filter(|u| u.at.distance(anchor) <= FOCUS_REACH * 1.6)
            .copied()
            .collect();
        let enemy = mean(&seen).unwrap_or(away);
        let d = Some(enemy.distance(anchor)).filter(|d| *d != 0.0);
        let d = d.unwrap_or(1.0);
        let dir = ((enemy.x - anchor.x) / d, (enemy.y - anchor.y) / d);
        let strength = |all: &[&Unit], r: f64| -> f64 {
            let near = all.iter().filter(|u| u.at.distance(anchor) <= r);
            near.map(|u| u.ratio * u.power).sum()
        };
        let (ours, theirs) = (strength(&mine, NEAR), strength(&foes, NEAR + 500.0));
        let pulled = was.is_some_and(|w| w.retreat);
        let retreat = theirs > 0.0 && ours / theirs < if pulled { 0.85 } else { 0.55 };
        // The weakest, a healer, one alone; the same as before unless another is clearly better.
        let usual = foes.iter().map(|u| u.power).sum::<f64>() / foes.len().max(1) as f64;
        let (mut best, mut keep): (Option<(f64, u64)>, _) = (None, None);
        let last = was.and_then(|w| w.focus);
        for u in &foes {
            let d = u.at.distance(anchor);
            if d > FOCUS_REACH {
                continue;
            }
            let near = |o: &&Unit| o.uid != u.uid && o.at.distance(u.at) < 800.0;
            let alone = !foes.iter().any(near);
            let healer = roles.get(&u.uid) == Some(&Role::Healer);
            let s = u.ratio * u.power / usual
                - if healer { 0.35 } else { 0.0 }
                - if alone { 0.25 } else { 0.0 }
                + d / 4000.0;
            if last == Some(u.uid) {
                keep = Some(s);
            }
            if best.is_none_or(|b| s < b.0) {
                best = Some((s, u.uid));
            }
        }
        let held = keep.zip(best).is_some_and(|(k, b)| k <= b.0 + 0.25);
        let focus = if held { last } else { best.map(|b| b.1) };
        let mut peel = Vec::new();
        for u in mine.iter().filter(|u| u.hits >= 2 && u.ratio < 0.6) {
            let Some(body) = u.bot.and_then(|i| self.bots[i].body.as_ref()) else {
                continue;
            };
            let hits = body.attackers.iter().filter(|a| now - a.1 < HIT_SEC);
            let foe = |uid: &u64| units.iter().any(|o| o.uid == *uid && o.side != side);
            let hits: Vec<u64> = hits.map(|a| a.0).filter(foe).collect();
            if !hits.is_empty() {
                peel.push((u.uid, u.at, hits));
            }
        }
        if retreat && !pulled {
            let near = |u: &&&Unit| u.at.distance(anchor);
            let bots = mine.iter().filter(|u| u.bot.is_some());
            let lead = bots.min_by(|a, b| near(a).total_cmp(&near(b)));
            if let Some(i) = lead.and_then(|u| u.bot) {
                self.bots[i].tell_team("retreat", now);
            }
        }
        Aim {
            anchor,
            dir,
            focus,
            retreat,
            peel,
            seen: !seen.is_empty(),
            rally: Pos::new(anchor.x - dir.0 * 1200.0, anchor.y - dir.1 * 1200.0),
        }
    }

    // ------------------------------------------------------------ a pilot's part
    fn can_hit(&self, i: usize, body: &Body, v: &View, uid: u64) -> bool {
        let ship = v.scene.ship(PlayerId(uid)).filter(|s| s.alive);
        ship.is_some_and(|s| self.may_attack(i, body, v, s))
    }

    /// `_shoot`: the common target in reach, or the nearest enemy.
    #[allow(clippy::too_many_arguments)]
    fn mark(
        &self,
        i: usize,
        body: &Body,
        v: &View,
        p: &Plan,
        reach: Option<f64>,
        focus: Option<u64>,
        around: Option<(Pos, f64)>,
    ) -> Option<u64> {
        let range = number(&self.pack.catalog.combat()["laser_range"]);
        let reach = reach.unwrap_or(range);
        if let Some(u) = focus.and_then(|f| p.unit(f))
            && u.at.distance(body.at) <= reach + 300.0
            && self.can_hit(i, body, v, u.uid)
        {
            return Some(u.uid);
        }
        let side = p.unit(self.bots[i].uid() as u64)?.side;
        let alive = |u: &Unit| v.scene.ship(PlayerId(u.uid)).is_some_and(|s| s.alive);
        let away = |u: &Unit| u.at.distance(body.at);
        let foes = p.units.iter().filter(|u| u.side != side && !u.hidden);
        // a wreck is followed a little further out
        let inside = |u: &Unit| {
            let more = if u.ratio < 0.3 { FINISH } else { 0.0 };
            around.is_none_or(|(at, r)| u.at.distance(at) <= r + more)
        };
        let near = foes
            .filter(|u| alive(u) && away(u) <= reach && inside(u))
            .min_by(|a, b| away(a).total_cmp(&away(b)))?;
        self.can_hit(i, body, v, near.uid).then_some(near.uid)
    }

    /// Alive while it waits in a circle: it drifts, stands, keeps off the others, some lean towards the way out at the end.
    #[allow(clippy::too_many_arguments)]
    fn linger(
        &mut self,
        i: usize,
        body: &mut Body,
        v: &View,
        p: &Plan,
        at: Pos,
        r: f64,
        out: Option<(Pos, f64)>,
    ) {
        let now = v.now;
        let b = &self.bots[i];
        let key = (at.x as i64, at.y as i64);
        let mut wait = match body.mind.wait.take().filter(|w| w.key == key) {
            Some(w) => w,
            None => {
                let next = now + body.r.uniform(0.3, 2.5) * b.reaction();
                let lean = out.and_then(|(_, end)| {
                    let when = end - LEAN_SEC * body.r.uniform(0.3, 1.0);
                    (body.r.random() < 0.2 + 0.6 * b.trait_of("aggression")).then_some(when)
                });
                Wait { key, next, lean }
            }
        };
        let me = body.at;
        let uid = b.uid() as u64;
        let side = p.unit(uid).map(|u| u.side);
        let mut mates = Vec::new();
        for u in p
            .units
            .iter()
            .filter(|u| Some(u.side) == side && u.uid != uid)
        {
            mates.push(u.at);
            if u.to != u.at {
                mates.push(u.to);
            }
        }
        if me.distance(at) > r {
            // Outside: back in first.
            let spot = b.spot(&format!("({}, {})", key.0, key.1), at, r * 0.7);
            body.fly(v, clamp(spot, at, r * 0.8), 80.0);
            wait.next = now + 2.0;
        } else if let Some((way, end)) = out.filter(|_| wait.lean.is_some_and(|l| now >= l)) {
            wait.lean = None;
            let a = (way.y - at.y).atan2(way.x - at.x) + body.r.uniform(-0.6, 0.6);
            let d = r * body.r.uniform(0.55, 0.85);
            body.fly(v, Pos::new(at.x + a.cos() * d, at.y + a.sin() * d), 80.0);
            wait.next = end + 1.0;
        } else if now >= wait.next {
            let patience = b.trait_of("patience");
            let crowded = mates.iter().any(|m| m.distance(me) < STACK * 0.6);
            if !crowded && body.r.random() < 0.05 + 0.45 * patience {
                body.stop(v);
                wait.next = now + body.r.uniform(2.0, 6.0) * (0.6 + patience);
            } else {
                let drawn = !mates.is_empty() && body.r.random() < b.trait_of("sociability");
                let n = mates.len() as f64;
                let sum = |f: fn(&Pos) -> f64| mates.iter().map(f).sum::<f64>() / n;
                let friends = drawn.then(|| Pos::new(sum(|m| m.x), sum(|m| m.y)));
                let mut best: Option<(f64, Pos)> = None;
                for _ in 0..4 {
                    let a = match friends {
                        None => body.r.uniform(0.0, TAU),
                        Some(f) => (f.y - me.y).atan2(f.x - me.x) + body.r.uniform(-1.0, 1.0),
                    };
                    let d = body.r.uniform(250.0, (r * 0.9).max(350.0));
                    let to = Pos::new(me.x + a.cos() * d, me.y + a.sin() * d);
                    let to = clamp(to, at, r * 0.85);
                    let gap = mates.iter().map(|m| m.distance(to));
                    let gap = gap.fold(1e9, f64::min);
                    if best.is_none_or(|b| gap > b.0) {
                        best = Some((gap, to));
                    }
                    if gap >= STACK * 2.0 {
                        break;
                    }
                }
                let to = best.map_or(me, |b| b.1);
                body.fly(v, to, 80.0);
                let speed = self.bots[i].value().speed * body.pace;
                wait.next = now
                    + to.distance(me) / speed.max(100.0)
                    + body.r.uniform(0.3, 3.0) * (0.6 + patience);
            }
        }
        body.mind.wait = Some(wait);
    }

    /// `tdm_think`: the match steers the ship; its lasers follow `target` by themselves.
    pub(super) fn deathmatch(&mut self, i: usize, body: &mut Body, v: &View, hero: i64) {
        let now = v.now;
        let Some(b) = self.battles.get(&hero) else {
            return;
        };
        let Some(p) = b.plans.plan.clone().filter(|_| !b.over) else {
            return;
        };
        if b.front.is_some() {
            return self.sector_control(i, body, v, hero, &p);
        }
        let side = b.side(self.bots[i].company());
        let (home, away) = (b.spawn(side), b.spawn(1 - side));
        let (radius, attack_at, fell) = (b.radius, b.attack_at, b.fell.contains(&i));
        let uid = self.bots[i].uid() as u64;
        if now < attack_at {
            body.target = None;
            let out = Some((away, attack_at));
            return self.linger(i, body, v, &p, home, radius * 0.8, out);
        }
        let t = &p.aims[side];
        let (dx, dy) = t.dir;
        let ahead_of = |at: Pos, d: f64| Pos::new(at.x + dx * d, at.y + dy * d);
        let me = body.at;
        let d = self.bots[i].value();
        let ratio = (body.hp + body.shield) / (d.hp + d.shield).max(1.0);
        // After a respawn it waits for the others, unless the team fights nearby.
        let regroup = match body.mind.regroup {
            Some(until) => until,
            None if fell => {
                let patience = self.bots[i].trait_of("patience");
                now + body.r.uniform(4.0, 12.0) * (0.6 + patience)
            }
            None => 0.0,
        };
        body.mind.regroup = Some(regroup);
        if now < regroup && me.distance(home) <= radius {
            let others = p.units.iter().filter(|u| u.side == side && u.uid != uid);
            let ready = others.filter(|u| u.bot.is_some() && u.at.distance(home) <= radius);
            if ready.count() < REGROUP_MIN - 1 && t.anchor.distance(home) > 2500.0 {
                body.target = self.mark(i, body, v, &p, None, None, None);
                return self.linger(i, body, v, &p, home, radius * 0.7, None);
            }
            body.mind.regroup = Some(0.0);
            self.bots[i].tell_team("regroup", now);
        }
        let role = p.roles.get(&uid).copied().unwrap_or(Role::Line);
        // Badly hurt: to a healer, or behind the team.
        let (low, aware) = self.bots[i].limits();
        if ratio < low && body.r.random() < aware || body.mind.back && ratio < low + 0.25 && t.seen
        {
            body.mind.back = true;
            body.target = self.mark(i, body, v, &p, None, None, None);
            let to = match p.healer(uid, side, me) {
                Some(h) => {
                    self.bots[i].tell_team("need_heal", now);
                    ahead_of(h.at, -200.0)
                }
                None => ahead_of(t.anchor, -700.0),
            };
            return body.fly(v, to, 150.0);
        }
        body.mind.back = false;
        // Its target: who shoots at an ally in trouble, the team's, the nearest.
        let mut target = None;
        if role == Role::Healer {
            target = self.mark(i, body, v, &p, None, None, None);
        } else {
            for (ally, at, hits) in &t.peel {
                if *ally != uid && at.distance(me) <= NEAR && self.can_hit(i, body, v, hits[0]) {
                    target = Some(hits[0]);
                    if role == Role::Tank {
                        self.request(i, body, v, "taunt", None);
                    }
                    break;
                }
            }
            if target.is_none() {
                let reach = if role == Role::Flanker {
                    2200.0
                } else {
                    1800.0
                };
                target = self.mark(i, body, v, &p, Some(reach), t.focus, None);
            }
        }
        if target.is_some() && target != body.target && target == t.focus {
            self.request(i, body, v, "burst", target);
        }
        body.target = target;
        let hits = body.attackers.iter().filter(|a| now - a.1 < HIT_SEC);
        if hits.count() >= 2 {
            self.request(i, body, v, "defense", None);
        }
        if t.retreat {
            let to = self.bots[i].spot("rally", t.rally, 400.0);
            return body.fly(v, to, 200.0);
        }
        if matches!(role, Role::Healer | Role::Tank) {
            let wish = self.in_need(i, body, v);
            let far = wish.filter(|w| w.0.distance(me) > w.1 * 0.8);
            if let Some((to, _)) = far {
                return body.fly(v, to, 150.0);
            }
            if role == Role::Healer {
                if wish.is_none() {
                    let to = self.bots[i].spot("back", ahead_of(t.anchor, -450.0), 300.0);
                    body.fly(v, to, 200.0);
                }
                return;
            }
        }
        if let Some(uid) = target {
            let Some(at) = v.scene.ship(PlayerId(uid)).map(|s| s.at) else {
                return;
            };
            if role == Role::Flanker {
                let mut q = Random::from_str_seed(&format!("{}|side", self.bots[i].name()));
                let way = *q.choice(&[-1.0, 1.0]);
                let to = Pos::new(at.x - dy * way * 450.0, at.y + dx * way * 450.0);
                let range = number(&self.pack.catalog.combat()["laser_range"]);
                if to.distance(me) > 250.0 && at.distance(me) > range * 0.8 {
                    return body.fly(v, to, 150.0);
                }
            }
            return self.approach(i, body, v, at);
        }
        // Nobody in reach: the team moves as one, those ahead wait.
        let a = t.anchor;
        if (me.x - a.x) * dx + (me.y - a.y) * dy > 700.0 {
            return body.stop(v);
        }
        let step = match role {
            Role::Tank => 300.0,
            Role::Line => -150.0,
            _ => 0.0,
        };
        let mut goal = ahead_of(a, 900.0 + step);
        if !t.seen {
            let (w, h) = v.scene.size;
            let half = Pos::new(a.x + (w / 2.0 - a.x) * 0.5, a.y + (h / 2.0 - a.y) * 0.5);
            goal = ahead_of(half, 600.0);
        }
        if a.distance(me) > 1200.0 {
            goal = a;
        }
        let to = self.bots[i].spot("form", goal, 450.0);
        body.fly(v, to, 200.0);
    }
}
