//! The battle in Treacherous Domain (`world_boss.WbRun`): the preparation, the Dreadfyre Fortress and its Guardians in four phases, its
//! attacks, the rewards, the end. A mode with its own loop, like Vortex of Greed's session; what happens is a list of `mode_run::Act`.
//! The map counts the damage: it is read here at each step, before what was due.

use crate::bundles::Msg;
use crate::gate_run::Point;
use crate::mode_run::{Act, After, Coins, Look, Mode, Scale, Spawn, Stage, View};
use crate::shop::Shop;
use crate::world_boss::{FORTRESS, GUARDIAN, HARBINGER, WorldBoss, f, i, list, prizes};
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::f64::consts::PI;
use std::sync::Arc;

const EXIT_ID: i64 = 151_900_094;
const POI_HEAL: &str = "worldBossHealingBeacon";
/// `VisualModifierCommand`: a ring, a rocket's mark, the escape, the laser's three steps.
const ZONE: i64 = 121;
const TELEGRAPH: i64 = 122;
const BOSS_ESCAPE: i64 = 133;
const LASER_PREP: i64 = 134;
const LASER_CHARGE: i64 = 135;
const LASER_SHOT: i64 = 136;
/// How often the save gets the battle's state.
const RESUME_SAVE_SEC: f64 = 5.0;
const FIRST_UNIT: u64 = 1 << 32;

pub(crate) fn far(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd)]
enum Phase {
    Prep,
    /// The Guardians protect the Fortress.
    One,
    Two,
    Three,
    Four,
    Finished,
    Closed,
}

impl Phase {
    fn name(self) -> Value {
        match self {
            Phase::Prep => json!("prep"),
            Phase::Finished => json!("finished"),
            Phase::Closed => json!("closed"),
            p => json!(p as i64),
        }
    }

    fn fight(v: &Value) -> Phase {
        match v.as_i64() {
            Some(2) => Phase::Two,
            Some(3) => Phase::Three,
            Some(4) => Phase::Four,
            _ => Phase::One,
        }
    }

    fn fighting(self) -> bool {
        matches!(self, Phase::Two | Phase::Three | Phase::Four)
    }
}

/// One of the big ones, as the map last showed it.
#[derive(Clone, Debug)]
pub(crate) struct Body {
    unit: u64,
    pub full: (i64, i64),
    pub hp: i64,
    pub shield: i64,
    pub at: Point,
    taken: i64,
    pub alive: bool,
}

impl Body {
    pub fn new(unit: u64, full: (i64, i64), at: Point) -> Body {
        Body {
            unit,
            full,
            hp: full.0,
            shield: full.1,
            at,
            taken: 0,
            alive: true,
        }
    }

    pub fn whole(&self) -> i64 {
        self.full.0 + self.full.1
    }

    /// -> the damage since the last look.
    pub fn look(&mut self, view: &View) -> i64 {
        let Some(foe) = view.alive.get(&self.unit) else {
            self.alive = false;
            return 0;
        };
        (self.hp, self.shield, self.at) = (foe.hp, foe.shield, foe.at);
        let more = foe.taken - self.taken;
        self.taken = foe.taken;
        more
    }
}

#[derive(Clone, Debug)]
struct Guardian {
    body: Body,
    downed: bool,
    /// It called its Harbingers.
    summoned: bool,
    up_since: f64,
}

impl Guardian {
    fn active(&self) -> bool {
        self.body.alive && !self.downed
    }
}

/// `world.later`.
#[derive(Clone, Debug)]
enum Due {
    Harbinger,
    Rocket(i64),
    Burst,
    Seeker(u64, Point),
    Charge,
    /// Where the pilot and the Fortress were.
    Laser(Point, Point),
    Gone,
}

#[derive(Clone, Copy, Debug, Default)]
struct Next {
    save: f64,
    rocket: f64,
    radiation: f64,
    laser: f64,
    revive: f64,
    moving: f64,
    ram: f64,
    field: f64,
    seeker: f64,
    heal: f64,
}

/// What a rule works with.
pub(crate) struct Hand<'a> {
    pub p: &'a mut Profile,
    pub rng: &'a mut Random,
    pub set: &'a Settings,
    pub acts: Vec<Act>,
    pub now: f64,
}

impl Hand<'_> {
    pub fn send(&mut self, msgs: Vec<Msg>) {
        self.acts.push(Act::Send(msgs));
    }

    pub fn log(&mut self, line: &str) {
        self.acts.push(Act::Log(line.into()));
    }

    pub fn hull(&self) -> f64 {
        self.p.d["ship"]["hitMax"].as_f64().unwrap_or(1.0)
    }

    pub fn look(&mut self, unit: u64, modifier: i64, attribute: i64, extra: String, on: bool) {
        self.acts.push(Act::Look(Look {
            unit,
            modifier,
            attribute,
            extra,
            on,
            keep: false,
        }));
    }
}

pub struct Battle {
    me: Arc<WorldBoss>,
    start: f64,
    end: f64,
    boss_at: f64,
    escape_at: f64,
    close_at: f64,
    size: Point,
    center: Point,
    uid: i64,
    name: String,
    home: i64,
    phase: Phase,
    /// The pilot's strength: the aliens' hull and damage follow it.
    s: f64,
    power: f64,
    fortress: Option<Body>,
    guardians: Vec<Guardian>,
    harbingers: BTreeSet<u64>,
    /// The damage dealt to the Fortress in this battle, and the progress it already paid.
    dealt: i64,
    paid: BTreeSet<i64>,
    mines: Vec<f64>,
    next: Next,
    killed: bool,
    angle: f64,
    due: Vec<(f64, Due)>,
    /// Dreadfyre Boxes just taken.
    opened: usize,
    next_unit: u64,
    next_box: u64,
}

impl Battle {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn arrive(
        me: Arc<WorldBoss>,
        p: &mut Profile,
        rng: &mut Random,
        set: &Settings,
        (start, end): (f64, f64),
        size: Point,
        restore: Option<Value>,
        power: f64,
        now: f64,
    ) -> (Vec<Act>, Battle) {
        let mut boss_at = start + f(&me.d["prep_sec"]);
        let mut escape_at = boss_at + f(&me.d["boss_sec"]);
        if let Some(r) = &restore {
            (boss_at, escape_at) = (f(&r["boss_at"]), f(&r["escape_at"]));
        }
        let pilot = &p.d["pilot"];
        let mut b = Battle {
            start,
            end,
            boss_at,
            escape_at,
            close_at: end.min(escape_at + f(&me.d["closing_sec"])),
            size,
            center: ((size.0 / 2.0).floor(), (size.1 / 2.0).floor()),
            uid: p.user_id().unwrap_or(0),
            name: pilot["userName"].as_str().unwrap_or("").to_string(),
            home: crate::extra_portals::home_map(pilot["factionId"].as_i64()),
            phase: Phase::Prep,
            s: 1.0,
            power,
            fortress: None,
            guardians: Vec::new(),
            harbingers: BTreeSet::new(),
            dealt: 0,
            paid: BTreeSet::new(),
            mines: Vec::new(),
            next: Next::default(),
            killed: false,
            angle: rng.uniform(0.0, 2.0 * PI),
            due: Vec::new(),
            opened: 0,
            next_unit: FIRST_UNIT,
            next_box: 0,
            me,
        };
        let mut h = Hand {
            p,
            rng,
            set,
            acts: Vec::new(),
            now,
        };
        let (cx, cy) = b.center;
        h.acts.push(Act::AddPortal(json!({
            "gateId": EXIT_ID, "x": cx - 2600.0, "y": cy + 2200.0, "target": b.home, "designId": 1, "gate": "world_boss",
            "exit": true, "arrival": "station",
        })));
        if let Some(r) = &restore {
            b.dealt = i(&r["dealt"]);
            b.paid = list(&r["paid"]).iter().map(i).collect();
            b.mines = list(&r["mines"]).iter().map(f).collect();
        }
        if now < b.boss_at {
            b.harbingers(i(&b.me.d["harbinger_prep"]), None, &mut h);
        } else {
            b.spawn_boss(restore.as_ref(), &mut h);
        }
        h.send(vec![b.beacon()]);
        if now < b.boss_at && restore.is_none() {
            h.acts
                .push(Act::Line("log_msg_worldboss_event_open".into()));
        }
        (h.acts, b)
    }

    /// The healing beacon in the middle.
    fn beacon(&self) -> Msg {
        let (x, y) = self.center;
        let r = i(&self.me.d["healing_beacon"]["radius"]);
        (
            "MapAddPOICommand".into(),
            json!({"inverted": false, "poiTypeSpecification": "", "poiType": {"_": "POITypeModule", "typeValue": 4}, "shape": 0,
                   "active": true, "design": {"_": "POIDesignModule", "designValue": 6}, "poiId": POI_HEAL,
                   "shapeCoordinates": [x as i64, y as i64, r]}),
        )
    }

    fn state(&self) -> Value {
        let share = |v: i64, max: i64| v as f64 / max.max(1) as f64;
        let fort = self.fortress.as_ref().filter(|b| b.alive);
        let guardians: Vec<Value> = self
            .guardians
            .iter()
            .map(|g| json!([g.body.alive, g.downed, share(g.body.hp, g.body.full.0)]))
            .collect();
        json!({
            "start": self.start, "end": self.end, "boss_at": self.boss_at, "escape_at": self.escape_at, "phase": self.phase.name(),
            "s": self.s, "dealt": self.dealt, "paid": self.paid, "mines": self.sorted_mines(),
            "fortress": fort.map(|b| json!([share(b.hp, b.full.0), share(b.shield, b.full.1)])),
            "guardians": guardians,
        })
    }

    fn sorted_mines(&self) -> Vec<f64> {
        let mut all = self.mines.clone();
        all.sort_by(f64::total_cmp);
        all
    }

    fn left(&self) -> f64 {
        let share = |b: &Body| (b.hp + b.shield) as f64 / b.whole().max(1) as f64;
        self.fortress.as_ref().map_or(0.0, share)
    }

    // ------------------------------------------------------------ the aliens
    /// One alien as strong as the pilot asks for -> its number, its hull and shield.
    fn spawn(&mut self, tip: &str, at: Point, h: &mut Hand) -> Body {
        let unit = self.next_unit;
        self.next_unit += 1;
        let key = match tip {
            FORTRESS => "dreadfyre_fortress",
            GUARDIAN => "dreadfyre_guardian",
            _ => "dreadfyre_harbinger",
        };
        let d = &self.me.d["npcs"][key];
        let full = full_hull(d, h.set, self.s);
        h.acts.push(Act::Wild(Spawn {
            unit,
            tip: tip.into(),
            at,
            scale: Some(Scale {
                hp: self.s,
                damage: self.s.clamp(0.5, 1.5),
                reward: 1.0,
                extra: Value::Null,
            }),
            lair: None,
        }));
        Body::new(unit, full, at)
    }

    fn harbingers(&mut self, count: i64, near: Option<Point>, h: &mut Hand) {
        let (r0, r1) = if near.is_some() {
            (400.0, 900.0)
        } else {
            (2000.0, 5500.0)
        };
        let (x, y) = near.unwrap_or(self.center);
        for _ in 0..count {
            let (a, r) = (h.rng.uniform(0.0, 2.0 * PI), h.rng.uniform(r0, r1));
            let on = |v: f64, max: f64| v.trunc().max(500.0).min(max - 500.0);
            let at = (
                on(x + a.cos() * r, self.size.0),
                on(y + a.sin() * r, self.size.1),
            );
            let unit = self.spawn(HARBINGER, at, h).unit;
            if near.is_some() {
                h.acts.push(Act::Engage(unit, false));
            }
            self.harbingers.insert(unit);
        }
    }

    fn orbit(&self) -> Point {
        let r = self.me.d["npcs"]["dreadfyre_fortress"]["orbit_radius"]
            .as_f64()
            .unwrap_or(2500.0);
        let (cx, cy) = self.center;
        (
            (cx + self.angle.cos() * r).trunc(),
            (cy + self.angle.sin() * r * 0.6).trunc(),
        )
    }

    fn spawn_boss(&mut self, restore: Option<&Value>, h: &mut Hand) {
        let now = h.now;
        let restore = restore.filter(|r| r["fortress"].is_array());
        self.s = restore.map_or(self.power, |r| f(&r["s"]));
        let fort = self.spawn(FORTRESS, self.orbit(), h);
        h.acts.push(Act::Engage(fort.unit, true));
        h.acts.push(Act::Guard(fort.unit, true));
        self.me
            .state(h.p, now)
            .insert("h_ref".into(), fort.whole().into());
        h.p.mark_dirty();
        let r = i(&self.me.d["guardian_distance"]) as f64;
        let (cx, cy) = self.center;
        for (dx, dy) in [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
            let on = |v: f64, max: f64| v.max(800.0).min(max - 800.0);
            let at = (
                on(cx + dx * r, self.size.0),
                on(cy + dy * (r * 0.7).trunc(), self.size.1),
            );
            let body = self.spawn(GUARDIAN, at, h);
            h.acts.push(Act::Engage(body.unit, false));
            h.acts.push(Act::Floor(body.unit, 1));
            self.guardians.push(Guardian {
                body,
                downed: false,
                summoned: false,
                up_since: now,
            });
        }
        self.phase = Phase::One;
        self.next = Next {
            save: self.next.save,
            heal: self.next.heal,
            radiation: now + 20.0,
            laser: now + 10.0,
            revive: now + 30.0,
            ..Next::default()
        };
        self.fortress = Some(fort);
        if let Some(r) = restore {
            return self.resume(r, h);
        }
        h.acts
            .push(Act::Line("log_msg_worldboss_boss_appear".into()));
        let units: Vec<u64> = self.guardians.iter().map(|g| g.body.unit).collect();
        for unit in units {
            self.field(unit, true, h);
        }
        self.shields(h);
        if let Some(b) = &self.fortress {
            h.log(&format!(
                "   World Boss: Dreadfyre Fortress arrived (power {:.2}, HP {} + {})",
                self.s, b.full.0, b.full.1
            ));
        }
    }

    /// A battle taken up again: the hulls, the Guardians that fell or died, the phase.
    fn resume(&mut self, r: &Value, h: &mut Hand) {
        if let Some(b) = &mut self.fortress {
            b.hp = (b.full.0 as f64 * f(&r["fortress"][0])) as i64;
            b.shield = (b.full.1 as f64 * f(&r["fortress"][1])) as i64;
            h.acts.push(Act::Hull(b.unit, b.hp, b.shield));
        }
        self.phase = Phase::fight(&r["phase"]);
        let mut dead = Vec::new();
        for (k, g) in self.guardians.iter_mut().enumerate() {
            let was = &r["guardians"][k];
            if was[0] != true {
                g.body.alive = false;
                dead.push(g.body.unit);
                continue;
            }
            g.downed = was[1] == true;
            g.body.hp = ((g.body.full.0 as f64 * f(&was[2])) as i64).max(1);
            h.acts
                .push(Act::Hull(g.body.unit, g.body.hp, g.body.shield));
            if g.downed {
                h.acts.push(Act::Guard(g.body.unit, true));
            }
            if self.phase == Phase::Four {
                h.acts.push(Act::Floor(g.body.unit, 0));
            }
        }
        if !dead.is_empty() {
            h.acts.push(Act::Withdraw(dead));
        }
        self.guardians.retain(|g| g.body.alive);
        self.expose(h);
        let up: Vec<u64> = self.actives().map(|g| g.body.unit).collect();
        for unit in up {
            self.field(unit, true, h);
        }
        self.shields(h);
        h.log(&format!(
            "   World Boss: battle continues (phase {}, Fortress %{})",
            self.phase as i64,
            (self.left() * 100.0) as i64
        ));
    }

    fn actives(&self) -> impl Iterator<Item = &Guardian> {
        self.guardians.iter().filter(|g| g.active())
    }

    /// A Guardian's magnetic field.
    fn field(&self, unit: u64, on: bool, h: &mut Hand) {
        h.acts.push(Act::Look(Look {
            unit,
            modifier: ZONE,
            attribute: i(&self.me.d["attacks"]["magnetic"]["radius"]),
            extra: String::new(),
            on,
            keep: true,
        }));
    }

    /// Each active Guardian takes a share of the damage off the Fortress.
    fn shields(&self, h: &mut Hand) {
        let share = self.me.d["guardian_shield_ratio"].as_f64().unwrap_or(0.25);
        let off = (share * self.actives().count() as f64).min(1.0);
        if let Some(b) = &self.fortress {
            h.acts.push(Act::Reduce(b.unit, off));
        }
    }

    fn expose(&self, h: &mut Hand) {
        if let Some(b) = self.fortress.as_ref().filter(|_| self.phase != Phase::One) {
            h.acts.push(Act::Guard(b.unit, false));
        }
    }

    // ------------------------------------------------------------ the hits
    /// What the map counted since the last step.
    fn hits(&mut self, view: &View, h: &mut Hand) {
        self.harbingers.retain(|u| view.alive.contains_key(u));
        for k in 0..self.guardians.len() {
            let g = &mut self.guardians[k];
            if !g.body.alive {
                continue;
            }
            let taken = g.body.look(view);
            if taken <= 0 && g.body.alive {
                continue;
            }
            let fell = g.body.alive && !g.downed && g.body.hp <= 1 && self.phase != Phase::Four;
            let (unit, at) = (g.body.unit, g.body.at);
            let calls = !std::mem::replace(&mut g.summoned, true);
            if fell {
                self.fall(unit, h);
            }
            if calls {
                let count = i(&self.me.d["harbinger_summon"]);
                self.harbingers(count, Some(at), h);
            }
            if !view.alive.contains_key(&unit) {
                (self.guardians[k].body.hp, self.guardians[k].body.shield) = (0, 0);
                self.shields(h);
            }
        }
        let dealt = match &mut self.fortress {
            Some(b) if b.alive => b.look(view),
            _ => 0,
        };
        if dealt > 0 {
            self.fortress_hit(dealt, h);
        }
    }

    fn fall(&mut self, unit: u64, h: &mut Hand) {
        for g in self.guardians.iter_mut().filter(|g| g.body.unit == unit) {
            g.downed = true;
        }
        h.acts.push(Act::Guard(unit, true));
        self.field(unit, false, h);
        h.send(vec![Shop::screen("A Dreadfyre Guardian has fallen.")]);
        if self.phase == Phase::One && self.actives().count() == 0 {
            self.phase = Phase::Two;
            self.next.revive = h.now + 30.0;
            self.expose(h);
            h.send(vec![Shop::screen_big("The Fortress is vulnerable!")]);
            h.log("   World Boss: evre 2");
        }
        self.shields(h);
    }

    fn revive_guardians(&mut self, count: usize, h: &mut Hand) {
        let down = |(_, g): &(usize, &Guardian)| g.body.alive && g.downed;
        let all = self.guardians.iter().enumerate().filter(down);
        let mut all: Vec<usize> = all.map(|(k, _)| k).collect();
        h.rng.shuffle(&mut all);
        all.truncate(count);
        for k in &all {
            let g = &mut self.guardians[*k];
            (g.downed, g.summoned, g.up_since) = (false, false, h.now);
            (g.body.hp, g.body.shield) = g.body.full;
            let unit = g.body.unit;
            h.acts.push(Act::Hull(unit, g.body.hp, g.body.shield));
            h.acts.push(Act::Guard(unit, false));
            self.field(unit, true, h);
        }
        if !all.is_empty() {
            h.send(vec![Shop::screen("A Dreadfyre Guardian has returned!")]);
            self.shields(h);
        }
    }

    fn fortress_hit(&mut self, damage: i64, h: &mut Hand) {
        let (me, now) = (self.me.clone(), h.now);
        self.dealt += damage;
        let paid = me.add_damage(h.p, damage, now);
        let (logs, mut then): (Vec<Act>, _) =
            paid.into_iter().partition(|a| matches!(a, Act::Log(_)));
        h.acts.extend(logs);
        let whole = self.fortress.as_ref().map_or(0, Body::whole) as f64;
        for r in list(&me.d["progress"]) {
            let k = i(&r["tier"]);
            if self.paid.contains(&k) || (self.dealt as f64) < whole * f(&r["ratio"]) {
                continue;
            }
            self.paid.insert(k);
            let claimed = &mut me.state(h.p, now)["claimed"][&k.to_string()];
            let n = i(claimed);
            if n >= i(&r["daily"]) {
                continue;
            }
            *claimed = json!(n + 1);
            h.p.mark_dirty();
            then.extend(prizes(&r["rewards"]));
            let text = format!("Progress reward {k} received!");
            then.push(Act::Send(vec![Shop::screen(&text)]));
        }
        let left = self.left();
        if self.phase == Phase::Two && left <= 0.5 {
            self.phase = Phase::Three;
            self.next.laser = now + 5.0;
            then.push(Act::Line(
                "log_msg_worldboss_half_health|%%BOSSNAME%%|Dreadfyre Fortress".into(),
            ));
            h.log("   World Boss: evre 3");
        } else if self.phase == Phase::Three && left <= 0.1 {
            self.phase = Phase::Four;
            let floor = |g: &Guardian| Act::Floor(g.body.unit, 0);
            h.acts.extend(self.guardians.iter().map(floor));
            self.revive_guardians(4, h);
            self.next.radiation = now + 10.0;
            let text = "The Guardians have returned for the last time!";
            then.push(Act::Send(vec![Shop::screen_big(text)]));
            h.log("   World Boss: evre 4");
        }
        for th in list(&me.d["mine_thresholds"]).iter().map(f) {
            if !self.mines.contains(&th) && left <= th && self.phase.fighting() {
                self.mines.push(th);
                self.mine_ring(h);
            }
        }
        h.acts.extend(then);
    }

    fn mine_ring(&self, h: &mut Hand) {
        let Some(b) = &self.fortress else {
            return;
        };
        let m = &self.me.d["attacks"]["mine"];
        let n = m["mine_count"].as_i64().unwrap_or(24);
        let r = &m["ring_radius"];
        for k in 0..n {
            let a = 2.0 * PI * k as f64 / n as f64;
            let r = h.rng.uniform(
                r[0].as_f64().unwrap_or(1000.0),
                r[1].as_f64().unwrap_or(1400.0),
            );
            let at = (b.at.0 + a.cos() * r, b.at.1 + a.sin() * r);
            h.acts
                .push(Act::Mine(b.unit, "ammunition_mine_acm-01".into(), at));
        }
        h.log("   World Boss: ring minefield");
    }

    // ------------------------------------------------------------ the attacks
    fn move_fortress(&mut self, h: &mut Hand) {
        if h.now < self.next.moving {
            return;
        }
        self.angle += 0.35;
        let to = self.orbit();
        let own = self.me.d["npcs"]["dreadfyre_fortress"]["speed"].as_f64();
        let speed = own.unwrap_or(150.0).max(60.0);
        if let Some(b) = &self.fortress {
            let ms = (far(b.at, to) / speed * 1000.0).trunc();
            self.next.moving = h.now + ms / 1000.0;
            h.acts.push(Act::Fly(b.unit, to, speed));
        }
    }

    /// The attacks that come one after the other, while the pilot lives.
    fn attacks(&mut self, view: &View, h: &mut Hand) {
        let (me, now, ship, hull) = (self.me.clone(), h.now, view.ship, h.hull());
        let a = &me.d["attacks"];
        let Some((unit, at)) = self.fortress.as_ref().map(|b| (b.unit, b.at)) else {
            return;
        };
        if now >= self.next.field {
            self.next.field = now + 1.0;
            let hurt = (hull * f(&a["magnetic"]["damage_per_sec_max_hp_ratio"])) as i64;
            for g in self.actives() {
                if far(ship, g.body.at) <= f(&a["magnetic"]["radius"]) {
                    h.acts.push(Act::Strike(g.body.unit, hurt));
                }
            }
        }
        let away = far(ship, at);
        if now >= self.next.ram && away <= f(&a["collision"]["contact_radius"]) {
            self.next.ram = now + f(&a["collision"]["interval_sec"]);
            let hurt = (hull * f(&a["collision"]["damage_max_hp_ratio"])) as i64;
            h.acts.push(Act::Strike(unit, hurt));
        }
        let reach = h.set.multiplier("npc_range", None);
        if self.phase.fighting() {
            if now >= self.next.rocket && away <= f(&a["rocket"]["range"]) * reach {
                self.next.rocket = now + f(&a["rocket"]["interval_sec"]);
                h.acts.push(Act::Rocket(unit));
                let rocket = Due::Rocket(i(&a["rocket"]["damage"]));
                self.due.push((now + 1.0, rocket));
            }
            if now >= self.next.radiation {
                let last = self.phase == Phase::Four;
                self.next.radiation = now + if last { 10.0 } else { 20.0 };
                let r = &a["radiation"];
                h.look(unit, ZONE, i(&r["radius"]), String::new(), true);
                let wait = r["warning_sec"].as_f64().unwrap_or(2.0);
                self.due.push((now + wait, Due::Burst));
            }
            if self.phase != Phase::Four && now >= self.next.revive {
                self.next.revive = now + 30.0;
                let count = if self.phase == Phase::Two { 1 } else { 2 };
                self.revive_guardians(count, h);
            }
            if now >= self.next.seeker {
                self.next.seeker = now + 1.0;
                self.seekers(ship, reach, h);
            }
        }
        if self.phase == Phase::Three && now >= self.next.laser {
            self.next.laser = now + 10.0;
            let wait = a["laser"]["warning_sec"].as_f64().unwrap_or(3.0);
            h.look(unit, LASER_PREP, self.uid, String::new(), true);
            self.due.push((now + wait - 1.0, Due::Charge));
            self.due.push((now + wait, Due::Laser(ship, at)));
        }
    }

    /// A Guardian that stays up fires a homing rocket now and then.
    fn seekers(&mut self, ship: Point, reach: f64, h: &mut Hand) {
        let guided = &self.me.d["attacks"]["guided"];
        for g in self.guardians.iter_mut().filter(|g| g.active()) {
            if h.now - g.up_since < f(&guided["repeat_sec"]) {
                continue;
            }
            g.up_since = h.now;
            if far(ship, g.body.at) > f(&guided["range"]) * reach {
                continue;
            }
            let mark = format!("({},{},0)", ship.0 as i64, ship.1 as i64);
            h.look(g.body.unit, TELEGRAPH, 0, mark, true);
            self.due.push((h.now + 1.2, Due::Seeker(g.body.unit, ship)));
        }
    }

    fn happens(&mut self, due: Due, view: &View, h: &mut Hand) {
        let me = self.me.clone();
        let a = &me.d["attacks"];
        let (ship, hull) = (view.ship, h.hull());
        let Some((unit, at, alive)) = self.fortress.as_ref().map(|b| (b.unit, b.at, b.alive))
        else {
            if self.phase == Phase::Prep {
                self.harbingers(1, None, h);
            }
            return;
        };
        match due {
            Due::Harbinger => {}
            Due::Rocket(damage) => {
                if !view.dead {
                    h.acts.push(Act::Strike(unit, damage));
                }
            }
            Due::Burst if alive => {
                h.look(unit, ZONE, 0, String::new(), false);
                let r = &a["radiation"];
                if !view.dead && far(ship, at) <= f(&r["radius"]) {
                    let hurt = (hull * f(&r["damage_max_hp_ratio"])) as i64;
                    h.acts.push(Act::Strike(unit, hurt));
                }
            }
            Due::Seeker(unit, mark) => {
                h.look(unit, TELEGRAPH, 0, String::new(), false);
                let up = |g: &Guardian| g.body.unit == unit && g.body.alive;
                // one can leave the marked place
                if !view.dead && self.guardians.iter().any(up) && far(ship, mark) <= 400.0 {
                    let hurt = (hull * f(&a["guided"]["damage_max_hp_ratio"])) as i64;
                    h.acts.push(Act::Strike(unit, hurt));
                }
            }
            Due::Charge if alive => h.look(unit, LASER_CHARGE, 0, String::new(), true),
            Due::Laser(mark, from) if alive => {
                let line = format!("{}|{}", mark.0 as i64, mark.1 as i64);
                h.look(unit, LASER_SHOT, 0, line, true);
                let l = &a["laser"];
                let width = l["width"].as_f64().unwrap_or(250.0);
                if !view.dead && near_line(ship, from, mark, true) <= width {
                    let hurt = (hull * f(&l["damage_max_hp_ratio"])) as i64;
                    h.acts.push(Act::Strike(unit, hurt));
                }
            }
            Due::Gone if alive => h.acts.push(Act::Withdraw(vec![unit])),
            _ => {}
        }
    }

    // ------------------------------------------------------------ the pilot
    /// `HitpointInfoCommand`.
    fn hull_msg(p: &Profile) -> Msg {
        let of = |k: &str| p.d["ship"][k].as_f64().unwrap_or(0.0) as i64;
        (
            "HitpointInfoCommand".into(),
            json!({"hitpoints": of("hitPoints"), "hitpointsMax": of("hitMax"), "nanoHull": of("nanoHull"),
                   "nanoHullMax": of("maxNanoHull")}),
        )
    }

    fn heal(&mut self, view: &View, h: &mut Hand) {
        if h.now < self.next.heal || view.dead {
            return;
        }
        self.next.heal = h.now + 1.0;
        let beacon = &self.me.d["healing_beacon"];
        if far(view.ship, self.center) > f(&beacon["radius"]) {
            return;
        }
        let of = |k: &str| i(&h.p.d["ship"][k]);
        let (hp, max) = (of("hitPoints"), of("hitMax"));
        if hp >= max {
            return;
        }
        let new = max.min(hp + i(&beacon["hp_per_sec"]));
        h.p.d["ship"]["hitPoints"] = new.into();
        h.p.mark_dirty();
        let msg = Self::hull_msg(h.p);
        h.send(vec![msg]);
        h.p.ach("wb_heal", json!({"count": new - hp}));
    }

    /// What a Dreadfyre Box gives.
    fn buff(&mut self, h: &mut Hand) {
        let kinds = list(&self.me.d["box"]["buffs"]).to_vec();
        if kinds.is_empty() {
            return;
        }
        let kind = h.rng.choice(&kinds).as_str().unwrap_or("").to_string();
        let of = |k: &str| i(&h.p.d["ship"][k]);
        let more = |now: &str, max: &str, share: f64| {
            let full = of(max);
            full.min(of(now) + (full as f64 * share) as i64)
        };
        let (key, value, text) = match kind.as_str() {
            "speed" => {
                let speed = h.p.d["ship"]["speed"].as_f64().unwrap_or(300.0);
                h.acts.push(Act::Affect {
                    kind: "speed_up",
                    sec: ((self.close_at - h.now) as i64).max(60) as f64,
                    value: ((speed * 1.1) as i64).into(),
                    source: "dreadfyre",
                });
                ("", 0, "Speed boost!")
            }
            "shield" => ("shield", more("shield", "shieldMax", 0.15), "Shield boost!"),
            "hp" => (
                "hitPoints",
                more("hitPoints", "hitMax", 0.15),
                "Hull boost!",
            ),
            _ => ("hitPoints", more("hitPoints", "hitMax", 0.5), "Repaired!"),
        };
        if !key.is_empty() {
            h.p.d["ship"][key] = value.into();
            h.p.mark_dirty();
        }
        let ship = &h.p.d["ship"];
        let shield = (
            "AttributeShieldUpdateCommand".into(),
            json!({"shieldNow": i(&ship["shield"]), "shieldMax": i(&ship["shieldMax"])}),
        );
        let msgs = vec![
            Self::hull_msg(h.p),
            shield,
            Shop::screen(&format!("Dreadfyre Box: {text}")),
        ];
        h.send(msgs);
    }

    // ------------------------------------------------------------ the end
    fn rank_rewards(&self, share: f64, h: &mut Hand) -> Vec<Act> {
        let mut rows = list(&self.me.d["virtual_rank"]).iter();
        let Some(rank) = rows.find(|r| share >= f(&r[0])).map(|r| i(&r[1])) else {
            return Vec::new();
        };
        self.me.tally(h.p, 0, Some(rank), h.now);
        let mut acts = Vec::new();
        let within = |r: &&Value| i(&r["from_"]) <= rank && rank <= i(&r["e"]);
        if let Some(row) = list(&self.me.d["ranking"]).iter().find(within) {
            acts.extend(prizes(&row["rewards"]));
            for key in list(&row["titles"]).iter().filter_map(Value::as_str) {
                // the first place's only if the Fortress fell
                if self.killed || !key.contains("rank_1_") {
                    crate::ranks::grant_title(h.p, key);
                }
            }
        }
        let text = format!("Battle rank: {rank}");
        acts.push(Act::Send(vec![Shop::screen_big(&text)]));
        h.log(&format!("   World Boss rank {rank} (share {share:.2})"));
        acts
    }

    fn escape(&mut self, h: &mut Hand) {
        self.phase = Phase::Finished;
        self.me.mark_done(h.p, self.end, h.now);
        self.close_at = self.end.min(h.now + f(&self.me.d["closing_sec"]));
        let fort = self.fortress.as_ref().filter(|b| b.alive);
        if let Some((unit, whole)) = fort.map(|b| (b.unit, b.whole())) {
            h.acts
                .push(Act::Line("log_msg_worldboss_boss_escape".into()));
            h.look(unit, BOSS_ESCAPE, 0, String::new(), true);
            let ranks = self.rank_rewards(self.dealt as f64 / whole.max(1) as f64, h);
            h.acts.extend(ranks);
            self.due.push((h.now + 3.0, Due::Gone));
        }
        self.clear(h);
        h.log("   World Boss: Fortress escaped");
    }

    /// The Guardians and Harbingers withdraw.
    fn clear(&mut self, h: &mut Hand) {
        let alive = self.guardians.iter().filter(|g| g.body.alive);
        let mut gone: Vec<u64> = alive.map(|g| g.body.unit).collect();
        gone.extend(std::mem::take(&mut self.harbingers));
        self.guardians.iter_mut().for_each(|g| g.body.alive = false);
        if !gone.is_empty() {
            h.acts.push(Act::Withdraw(gone));
        }
        if self.fortress.as_ref().is_some_and(|b| b.alive) {
            self.shields(h);
        }
    }

    fn fortress_killed(&mut self, h: &mut Hand) {
        let left = self.fortress.as_mut().map_or(0, |b| {
            std::mem::take(&mut b.hp) + std::mem::take(&mut b.shield)
        });
        if left > 0 {
            self.fortress_hit(left, h);
        }
        self.fortress.iter_mut().for_each(|b| b.alive = false);
        (self.phase, self.killed) = (Phase::Finished, true);
        let me = self.me.clone();
        me.mark_done(h.p, self.end, h.now);
        self.close_at = self.end.min(h.now + f(&me.d["closing_sec"]));
        let last = &me.d["last_hit"];
        let mut then: Vec<Act> = prizes(&last["rewards"]).collect();
        if let Some(t) = last["title"].as_str() {
            crate::ranks::grant_title(h.p, t);
        }
        then.push(Act::Line(format!(
            "log_msg_worldboss_boss_killed|%USERNAME%|{}",
            self.name
        )));
        let done = Shop::screen_key("log_msg_gg_completed_world_boss", true, &[]);
        then.push(Act::Send(vec![done]));
        then.extend(self.rank_rewards(1.0, h));
        self.clear(h);
        h.log("   World Boss: Fortress yenildi");
        h.acts.extend(then);
    }

    fn step(&mut self, view: &View, h: &mut Hand) {
        let now = h.now;
        self.hits(view, h);
        for _ in 0..std::mem::take(&mut self.opened) {
            self.buff(h);
        }
        let all = std::mem::take(&mut self.due);
        let (due, wait): (Vec<_>, Vec<_>) = all.into_iter().partition(|(t, _)| *t <= now);
        self.due = wait;
        for (_, d) in due {
            self.happens(d, view, h);
        }
        if self.phase == Phase::Closed {
            return;
        }
        if self.phase != Phase::Finished && now >= self.next.save {
            // so a pilot who loses the connection finds the battle again
            self.next.save = now + RESUME_SAVE_SEC;
            let state = self.state();
            self.me.state(h.p, now).insert("resume".into(), state);
            h.p.mark_dirty();
        }
        self.heal(view, h);
        match self.phase {
            Phase::Prep => {
                if now >= self.boss_at {
                    let gone: Vec<u64> = std::mem::take(&mut self.harbingers).into_iter().collect();
                    if !gone.is_empty() {
                        h.acts.push(Act::Withdraw(gone));
                    }
                    self.spawn_boss(None, h);
                }
            }
            Phase::Finished => {
                if now >= self.close_at {
                    self.phase = Phase::Closed;
                    let gone = ("MapRemovePOICommand".into(), json!({"poiId": POI_HEAL}));
                    let text = "Treacherous Domain is closing.";
                    h.send(vec![Shop::screen_big(text), gone]);
                    if !view.dead {
                        h.acts.push(Act::Home(self.home, 3.0));
                    }
                }
            }
            _ if now >= self.escape_at => self.escape(h),
            _ => {
                if self.fortress.as_ref().is_some_and(|b| b.alive) {
                    self.move_fortress(h);
                    if !view.dead {
                        self.attacks(view, h);
                    }
                }
            }
        }
    }
}

/// An alien's hull and shield on the map, for a pilot of this strength.
pub(crate) fn full_hull(d: &Value, set: &Settings, strength: f64) -> (i64, i64) {
    let k = set.multiplier("npc_hp", Some("map"));
    let times = |v: &Value| (f(v) * k) as i64;
    let hp = (times(&d["hp"]).max(1) as f64 * strength) as i64;
    let shield = times(&d["shield"]).min(i64::from(i32::MAX));
    (hp.max(1), (shield as f64 * strength) as i64)
}

/// `seg_dist`: how far a point is from the segment; `ray`: from the line that goes on beyond `b`.
pub(crate) fn near_line(p: Point, a: Point, b: Point, ray: bool) -> f64 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let l2 = vx * vx + vy * vy;
    if l2 == 0.0 {
        return far(p, a);
    }
    let t = (((p.0 - a.0) * vx + (p.1 - a.1) * vy) / l2).max(0.0);
    let t = if ray { t } else { t.min(1.0) };
    far(p, (a.0 + t * vx, a.1 + t * vy))
}

impl Mode for Battle {
    fn title(&self) -> &str {
        "Treacherous Domain"
    }

    fn waves(&self) -> &[Value] {
        &[]
    }

    fn started(&mut self, _: &mut Stage, _: usize) {}

    fn done(&mut self, _: &mut Stage, _: usize) -> After {
        After::Halt
    }

    fn own_loop(&self) -> bool {
        true
    }

    fn over(&self) -> bool {
        self.phase >= Phase::Finished
    }

    fn tick(&mut self, s: &mut Stage) {
        let mut h = Hand {
            p: &mut *s.p,
            rng: &mut *s.rng,
            set: s.ctx.settings,
            acts: Vec::new(),
            now: s.view.now,
        };
        self.step(s.view, &mut h);
        s.acts.extend(h.acts);
    }

    fn again(&self, _: Option<Point>) -> Vec<Msg> {
        if self.phase == Phase::Closed {
            return Vec::new();
        }
        vec![self.beacon()]
    }

    fn kill(
        &mut self,
        tip: &str,
        at: Point,
        p: &mut Profile,
        rng: &mut Random,
        set: &Settings,
        now: f64,
    ) -> Vec<Act> {
        let mut h = Hand {
            p,
            rng,
            set,
            acts: Vec::new(),
            now,
        };
        if tip == HARBINGER && self.phase == Phase::Prep {
            let (chance, kind) = (&self.me.d["box_chance"], &self.me.d["box"]);
            if h.rng.random() < chance.as_f64().unwrap_or(0.3) {
                self.next_box += 1;
                h.acts.push(Act::Coins(Coins {
                    unit: self.next_box,
                    tip: kind["type"].as_str().unwrap_or("").into(),
                    at: (at.0.trunc(), at.1.trunc()),
                    amount: 0,
                    life: i(&kind["lifetime_sec"]),
                }));
            }
            let wait = self.me.d["harbinger_respawn_sec"].as_f64().unwrap_or(20.0);
            self.due.push((now + wait, Due::Harbinger));
        } else if tip == FORTRESS && self.phase < Phase::Finished {
            self.fortress.iter_mut().for_each(|b| b.at = at);
            self.fortress_killed(&mut h);
        }
        h.acts
    }

    /// The box's effect comes at the next step.
    fn collect(&mut self, _: u64, _: i64) -> Vec<Msg> {
        self.opened += 1;
        Vec::new()
    }

    fn on_death(&mut self, _: &mut Stage) -> i64 {
        0
    }

    fn power_due(&self, now: f64) -> bool {
        self.phase == Phase::Prep && now >= self.boss_at
    }

    fn set_power(&mut self, power: f64) {
        self.power = power;
    }

    fn snapshot(&self) -> Option<Value> {
        (!self.over()).then(|| self.state())
    }

    fn progress(&self) -> Option<(i64, Option<i64>)> {
        Some((self.dealt, self.fortress.as_ref().map(Body::whole)))
    }
}
