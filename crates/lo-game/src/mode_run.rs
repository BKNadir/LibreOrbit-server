//! The waves of the PvE modes (`pve_common.Run`): Voyagers' Ascent, Trinity Trials and the endless modes. Like `gate_run`, without a map:
//! `tick` takes what the map shows and answers with what must happen there. The mode itself is a `Mode`: its waves, its strengthening of
//! the aliens, what a finished wave gives. The draws come in the same order as in OpenOrbit.

use crate::bundles::Msg;
use crate::gate_run::Point;
use crate::gates::Gates;
use crate::map_links::MapLinks;
use crate::mode_passes::ModePasses;
use crate::shop::Shop;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_save::Profile;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

/// What the run and its mode read.
pub struct Ctx<'a> {
    pub gates: &'a Gates,
    pub settings: &'a Settings,
    pub links: &'a MapLinks,
    pub passes: &'a ModePasses,
    /// The alien types (`npc.json`'s, with those of the modes).
    pub kinds: &'a Map<String, Value>,
    pub hangar: &'a dyn Hangar,
}

/// `shop.activate`: the pilot changes ship where they are.
pub trait Hangar: Sync {
    /// -> what it logged.
    fn activate(&self, p: &mut Profile, rng: &mut Random, sid: &str, now: f64) -> Vec<String>;
}

/// One of the run's living aliens.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Foe {
    pub hp: i64,
    pub shield: i64,
    /// The damage it took so far.
    pub taken: i64,
    pub at: Point,
    pub last_hit: f64,
    pub engaged: bool,
}

/// The map as the run sees it.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub now: f64,
    pub ship: Point,
    pub dead: bool,
    pub jumping: bool,
    pub alive: BTreeMap<u64, Foe>,
    /// The friendly ship of a mode, while it lives.
    pub ally: Option<Point>,
    pub ally_hp: i64,
}

/// `scale_npc`: one alien stronger than its type.
#[derive(Clone, Debug, PartialEq)]
pub struct Scale {
    pub hp: f64,
    pub damage: f64,
    pub reward: f64,
    /// Other values of its type replaced.
    pub extra: Value,
}

impl Scale {
    /// The type's values for this alien.
    pub fn apply(&self, d: &mut Value) {
        let times = |v: &Value, k: f64| (v.as_f64().unwrap_or(0.0) * k) as i64;
        d["hp"] = times(&d["hp"], self.hp).max(1).into();
        d["shield"] = times(&d["shield"], self.hp).into();
        d["damage"] = times(&d["damage"], self.damage).into();
        for part in ["reward", "cargo"] {
            if let Some(m) = d[part].as_object_mut() {
                m.values_mut()
                    .for_each(|v| *v = times(v, self.reward).into());
                m.retain(|_, v| part == "reward" || v.as_i64() > Some(0));
            }
        }
        for (k, v) in self.extra.as_object().into_iter().flatten() {
            d[k] = v.clone();
        }
    }
}

/// A group that waits at its place until one of them is attacked: the point and its radius.
pub type Lair = (f64, f64, f64);

#[derive(Clone, Debug, PartialEq)]
pub struct Spawn {
    pub unit: u64,
    pub tip: String,
    pub at: Point,
    pub scale: Option<Scale>,
    /// Its group's ambush: the radius and the group's number.
    pub lair: Option<(f64, u64)>,
}

/// A box of Stellar Coins (Vortex of Greed): its number in the run, its type, what it holds, the seconds it stays.
#[derive(Clone, Debug, PartialEq)]
pub struct Coins {
    pub unit: u64,
    pub tip: String,
    pub at: Point,
    pub amount: i64,
    pub life: i64,
}

/// An effect the client draws on one of the run's aliens (`VisualModifierCommand`).
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub unit: u64,
    pub modifier: i64,
    pub attribute: i64,
    pub extra: String,
    pub on: bool,
    /// Again whenever the alien comes into view.
    pub keep: bool,
}

/// The death screen's free repair on a mode's map, besides the one at the base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Free {
    Spot,
    /// Vortex of Greed's, at a random place in so many seconds.
    Session(i64),
}

/// What must happen, in this order.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Send(Vec<Msg>),
    Log(String),
    /// A text of the client, by its key (`0|A|STM|`).
    Line(String),
    Spawn(Spawn),
    /// It takes no damage, or does again.
    Guard(u64, bool),
    AddPortal(Value),
    /// A reward of the mode (`Arena.grant`).
    Grant(String, i64),
    /// A reward the panel scales (`shop.prize`).
    Prize(String, i64),
    /// The ship's values again (`shop.apply_stats`).
    Stats,
    /// A window of Astral Ascension, with the profile's values when it is sent.
    Astral(crate::astral::Window),
    /// The friendly ship: its type, its place, its hull and shield.
    Ally(String, Point, i64, i64),
    AllyMove(Point, f64),
    AllyGone,
    /// It stops where it is.
    AllyStop(Point),
    /// It explodes.
    AllyBoom,
    /// The run's aliens leave.
    Clear,
    /// A box that opens with a key.
    KeyedBox(String, Point, Option<f64>),
    /// This alien's missile hits the pilot.
    Missile(u64, i64),
    /// A resource was gained or spent: its new count.
    Resource(String, i64),
    /// The counts of credits and uridium.
    Money,
    /// To this map's station, after a delay.
    Home(i64, f64),
    /// An alien that lives there like a map's own, instead of coming for the pilot.
    Wild(Spawn),
    Coins(Coins),
    /// These boxes are gone.
    CoinsGone(Vec<u64>),
    /// An evacuation zone of Vortex of Greed, and the end of them all.
    Zone(Point),
    ZonesOff,
    /// The death screen's options changed.
    Repairs,
    Look(Look),
    /// This alien is after the pilot; `true`: it stays where the run puts it.
    Engage(u64, bool),
    /// The hull it keeps whatever hits it.
    Floor(u64, i64),
    /// This share of the damage is off.
    Reduce(u64, f64),
    /// Its hull and shield now.
    Hull(u64, i64, i64),
    /// To this place, at this speed.
    Fly(u64, Point, f64),
    /// These aliens leave.
    Withdraw(Vec<u64>),
    /// Its attack hurts the pilot.
    Strike(u64, i64),
    /// Its rocket flies to the pilot.
    Rocket(u64),
    /// It lays a mine of this type.
    Mine(u64, String, Point),
    /// An effect on the pilot's ship.
    Affect {
        kind: &'static str,
        sec: f64,
        value: Value,
        source: &'static str,
    },
}

/// What comes after a finished wave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    Pause,
    Next,
    /// The mode goes on by itself.
    Halt,
}

/// What a mode's rules have at hand.
pub struct Stage<'a> {
    pub ctx: &'a Ctx<'a>,
    pub p: &'a mut Profile,
    pub rng: &'a mut Random,
    pub view: &'a View,
    pub size: Point,
    /// The type of every alien of the run.
    pub tips: &'a BTreeMap<u64, String>,
    pub acts: Vec<Act>,
    /// Set by the mode: no more waves.
    pub over: bool,
}

impl Stage<'_> {
    pub fn send(&mut self, msgs: Vec<Msg>) {
        self.acts.push(Act::Send(msgs));
    }

    pub fn log(&mut self, line: String) {
        self.acts.push(Act::Log(line));
    }
}

pub trait Mode: Send + Sync {
    /// For the log.
    fn title(&self) -> &str;
    /// The waves: each has `groups` of `[type, count, stands by?]`.
    fn waves(&self) -> &[Value];
    /// Each alien of wave `i` stronger than its type, as it comes.
    fn scale(&mut self, _s: &mut Stage, _i: usize, _tip: &str) -> Option<Scale> {
        None
    }
    fn lair(&self, _ctx: &Ctx, _row: usize) -> Option<Lair> {
        None
    }
    fn started(&mut self, s: &mut Stage, i: usize);
    fn done(&mut self, s: &mut Stage, i: usize) -> After;
    /// The mode's own rules, several times a second.
    fn tick(&mut self, _s: &mut Stage) {}
    /// -> the lives left.
    fn on_death(&mut self, s: &mut Stage) -> i64;
    /// The mode does not use the waves of `Run`: only `tick` runs, even while the pilot is destroyed.
    fn own_loop(&self) -> bool {
        false
    }
    /// Its own loop has ended.
    fn over(&self) -> bool {
        false
    }
    /// Whether radiation spares this point, for a mode with its own protected area; `ally`: where the friendly ship is.
    fn safe(&self, _at: Point, _ally: Option<Point>) -> Option<bool> {
        None
    }
    /// What the client needs again once it has cleared the map.
    fn again(&self, _ally: Option<Point>) -> Vec<Msg> {
        Vec::new()
    }
    /// The pilot destroyed an alien of this type.
    fn kill(
        &mut self,
        _tip: &str,
        _at: Point,
        _p: &mut Profile,
        _rng: &mut Random,
        _set: &Settings,
        _now: f64,
    ) -> Vec<Act> {
        Vec::new()
    }
    /// The pilot took one of the run's boxes of coins.
    fn collect(&mut self, _unit: u64, _amount: i64) -> Vec<Msg> {
        Vec::new()
    }
    /// The pilot leaves the map or the game.
    fn leave(&mut self, _p: &mut Profile, _now: f64) -> Vec<Act> {
        Vec::new()
    }
    /// The death screen's own free repair.
    fn free_repair(&self, _now: f64) -> Option<Free> {
        None
    }
    /// The mode wants to know the pilot's strength before its next step (`world_boss.scale`).
    fn power_due(&self, _now: f64) -> bool {
        false
    }
    fn set_power(&mut self, _power: f64) {}
    /// What to go on from when the pilot comes back to the map.
    fn snapshot(&self) -> Option<Value> {
        None
    }
    /// The damage dealt to the boss, and its whole hull once it is there.
    fn progress(&self) -> Option<(i64, Option<i64>)> {
        None
    }
    /// Where that repair brings the pilot back, `None` when it must wait.
    fn revive(&mut self, _rng: &mut Random, _now: f64) -> Option<Point> {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Intro,
    Fight,
    /// Between two parts of a wave.
    Next,
    Break,
    /// The mode is holding.
    Hold,
    Done,
    Dead,
}

#[derive(Debug)]
pub struct Run {
    pub phase: Phase,
    size: Point,
    i: usize,
    sub: usize,
    t: f64,
    break_sec: f64,
    sub_sec: f64,
    counted: Option<i64>,
    left: Option<usize>,
    exposed: bool,
    next_unit: u64,
    npcs: BTreeSet<u64>,
    keep: BTreeSet<u64>,
    /// The aliens that take no damage now.
    guarded: BTreeSet<u64>,
    tips: BTreeMap<u64, String>,
    lairs: u64,
    before_death: Phase,
}

fn screen(text: &str) -> Msg {
    Shop::screen(text)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

impl Run {
    /// `wait`: before the first wave and between two, before the panel's multiplier (`intro_sec`, `break_sec`).
    pub fn new(ctx: &Ctx, size: Point, start: usize, wait: (f64, f64), now: f64) -> Run {
        let k = ctx.settings.multiplier("wave_wait", None);
        Run {
            phase: Phase::Intro,
            size,
            i: start,
            sub: 0,
            t: now + wait.0 * k,
            break_sec: wait.1 * k,
            sub_sec: 3.0 * k,
            counted: None,
            left: None,
            exposed: false,
            next_unit: 1,
            npcs: BTreeSet::new(),
            keep: BTreeSet::new(),
            guarded: BTreeSet::new(),
            tips: BTreeMap::new(),
            lairs: 0,
            before_death: Phase::Fight,
        }
    }

    /// `begin`: on to wave `i`.
    pub fn begin(&mut self, i: usize, delay: Option<f64>, now: f64) {
        (self.i, self.sub, self.counted, self.exposed) = (i, 0, None, false);
        self.npcs.clear();
        self.keep.clear();
        (self.phase, self.t) = match delay.filter(|d| *d != 0.0) {
            Some(d) => (Phase::Break, now + d),
            None => (Phase::Intro, now),
        };
    }

    /// An alien one of the wave's called: the wave lasts until it is gone too.
    pub fn adopt(&mut self) -> u64 {
        let unit = self.next_unit;
        self.next_unit += 1;
        self.npcs.insert(unit);
        unit
    }

    pub fn on_death(&mut self, mode: &mut dyn Mode, s: &mut Stage) -> Option<i64> {
        if self.phase == Phase::Done {
            return None;
        }
        let left = mode.on_death(s);
        if mode.own_loop() {
            return None;
        }
        self.before_death = self.phase;
        self.phase = Phase::Dead;
        Some(left)
    }

    pub fn revive(&mut self) {
        if self.phase == Phase::Dead {
            self.phase = self.before_death;
        }
    }

    pub fn tick(
        &mut self,
        mode: &mut dyn Mode,
        ctx: &Ctx,
        p: &mut Profile,
        rng: &mut Random,
        view: &View,
    ) -> Vec<Act> {
        let tips = std::mem::take(&mut self.tips);
        let mut s = Stage {
            ctx,
            p,
            rng,
            view,
            size: self.size,
            tips: &tips,
            acts: Vec::new(),
            over: false,
        };
        let mut new = Vec::new();
        self.step(mode, &mut s, &mut new);
        let mut acts = s.acts;
        self.tips = tips;
        self.tips.extend(new);
        self.guards(view, &mut acts);
        acts
    }

    /// Those that stand by take no damage while the others live.
    fn guards(&mut self, view: &View, acts: &mut Vec<Act>) {
        let fresh = |u: &u64| {
            view.alive.contains_key(u)
                || acts
                    .iter()
                    .any(|a| matches!(a, Act::Spawn(s) if s.unit == *u))
        };
        let on = self.npcs.difference(&self.keep).any(fresh);
        let now: BTreeSet<u64> = self.keep.iter().copied().filter(|_| on).collect();
        for u in now.symmetric_difference(&self.guarded) {
            acts.push(Act::Guard(*u, now.contains(u)));
        }
        self.guarded = now;
    }

    fn step(&mut self, mode: &mut dyn Mode, s: &mut Stage, new: &mut Vec<(u64, String)>) {
        let now = s.view.now;
        if mode.own_loop() {
            mode.tick(s);
            return;
        }
        let playing = matches!(
            self.phase,
            Phase::Fight | Phase::Next | Phase::Break | Phase::Hold
        );
        if playing && !s.view.dead {
            mode.tick(s);
            if s.over {
                self.phase = Phase::Done;
            }
        }
        let over = matches!(self.phase, Phase::Done | Phase::Dead | Phase::Hold);
        if s.view.dead || s.view.jumping || over {
            return;
        }
        if self.phase == Phase::Fight {
            self.fight(mode, s, now);
            return;
        }
        if now < self.t {
            if self.phase == Phase::Break {
                self.countdown(s, now);
            }
            return;
        }
        if matches!(self.phase, Phase::Intro | Phase::Break) {
            mode.started(s, self.i);
        }
        self.spawn(mode, s, new);
        self.left = None;
        self.phase = Phase::Fight;
    }

    fn fight(&mut self, mode: &mut dyn Mode, s: &mut Stage, now: f64) {
        let lives = |u: &&u64| s.view.alive.contains_key(u);
        let alive = self.npcs.difference(&self.keep).filter(lives).count();
        if alive > 0 {
            if alive <= 3 && self.left != Some(alive) {
                self.left = Some(alive);
                s.send(vec![screen(&format!("Aliens left: {alive}"))]);
            }
            return;
        }
        if self.sub + 1 < list(&mode.waves()[self.i]["groups"]).len() {
            self.sub += 1;
            (self.phase, self.t) = (Phase::Next, now + self.sub_sec);
            return;
        }
        if self.keep.iter().any(|u| s.view.alive.contains_key(u)) {
            if !self.exposed {
                self.exposed = true;
                s.send(vec![Shop::screen_big("The guardian is vulnerable now!")]);
            }
            return;
        }
        self.npcs.clear();
        self.keep.clear();
        let after = mode.done(s, self.i);
        if s.over {
            self.phase = Phase::Done;
        } else if after == After::Halt {
            self.phase = Phase::Hold;
        } else if self.i + 1 >= mode.waves().len() {
            self.phase = Phase::Done;
        } else {
            let wait = if after == After::Pause {
                self.break_sec
            } else {
                0.5
            };
            self.begin(self.i + 1, Some(wait), now);
        }
    }

    fn countdown(&mut self, s: &mut Stage, now: f64) {
        let left = (self.t - now).ceil() as i64;
        if matches!(left, 10 | 5 | 3 | 2 | 1) && self.counted != Some(left) {
            self.counted = Some(left);
            s.send(vec![screen(&format!(
                "Wave {} begins in {left} seconds",
                self.i + 1
            ))]);
        }
    }

    fn spawn(&mut self, mode: &mut dyn Mode, s: &mut Stage, new: &mut Vec<(u64, String)>) {
        let (w, h) = self.size;
        let rows = list(&mode.waves()[self.i]["groups"][self.sub]).to_vec();
        for (j, row) in rows.iter().enumerate() {
            let tip = row[0].as_str().unwrap_or("");
            let mut count = row[1].as_i64().unwrap_or(0);
            let keep = lo_core::settings::truthy(&row[2]);
            if !s.ctx.kinds.contains_key(tip) {
                s.log(format!("   {}: unknown type {tip}", mode.title()));
                continue;
            }
            let a = s.rng.uniform(0.0, 2.0 * PI);
            let d = s.rng.uniform(1100.0, 1500.0);
            let mut x = (s.view.ship.0 + a.cos() * d).max(500.0).min(w - 500.0);
            let mut y = (s.view.ship.1 + a.sin() * d).max(500.0).min(h - 500.0);
            let lair = mode.lair(s.ctx, j).map(|(lx, ly, r)| {
                (x, y) = (lx, ly);
                self.lairs += 1;
                (r, self.lairs)
            });
            if !keep {
                count = s.ctx.settings.count("wave_aliens", count, None);
            }
            for at in s.ctx.gates.spread(s.rng, (x, y), count, self.size) {
                let unit = self.adopt();
                if keep {
                    self.keep.insert(unit);
                }
                new.push((unit, tip.to_string()));
                let scale = mode.scale(s, self.i, tip);
                s.acts.push(Act::Spawn(Spawn {
                    unit,
                    tip: tip.to_string(),
                    at,
                    scale,
                    lair,
                }));
            }
        }
    }
}
