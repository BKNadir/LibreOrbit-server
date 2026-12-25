//! The fight against Emperor Kristallon (`apotheosis.ApoRun`): the wait, three phases with their attacks, the rewards, the end. A mode with
//! its own loop, like the World Boss' battle.

use crate::apotheosis::{Apotheosis, BOSS};
use crate::bundles::Msg;
use crate::gate_run::Point;
use crate::mode_run::{Act, After, Mode, Scale, Spawn, Stage, View};
use crate::shop::Shop;
use crate::world_boss::{f, i, list};
use crate::world_boss_run::{Body, Hand, far, full_hull, near_line};
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_save::Profile;
use serde_json::{Value, json};
use std::f64::consts::PI;
use std::sync::Arc;

const EXIT_ID: i64 = 151_900_098;
/// `VisualModifierCommand`: the ice, the rift, the arrow to the safe place.
const ICE: i64 = 158;
const RIFT: i64 = 159;
const GUIDE: i64 = 160;
/// How often the save gets the fight's state.
const RESUME_SAVE_SEC: f64 = 5.0;
const UNIT: u64 = 1 << 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd)]
enum Phase {
    Cooldown,
    Combat,
    Finished,
    Closed,
}

#[derive(Clone, Copy, Debug)]
enum Due {
    /// From the boss, through where the pilot was.
    Rift(Point, Point),
    Ice,
    Radiation(Point),
}

pub struct Fight {
    me: Arc<Apotheosis>,
    boss_at: f64,
    end: f64,
    close_at: f64,
    size: Point,
    center: Point,
    uid: i64,
    name: String,
    home: i64,
    phase: Phase,
    level: usize,
    power: f64,
    s: f64,
    stage: usize,
    dealt: i64,
    boss: Option<Body>,
    restore: Option<Value>,
    guide: Option<Point>,
    due: Vec<(f64, Due)>,
    save: f64,
    rift: f64,
    ice: f64,
    radiation: f64,
}

impl Fight {
    pub(crate) fn arrive(
        me: Arc<Apotheosis>,
        p: &mut Profile,
        set: &Settings,
        size: Point,
        restore: Option<Value>,
        power: f64,
        now: f64,
    ) -> (Vec<Act>, Fight) {
        let from = p.d["apotheosis"]["boss_start"].as_f64().unwrap_or(now);
        let mut boss_at = from + f(&me.d["cooldown_sec"]);
        if set.switch("session_always_open") {
            boss_at = boss_at.min(now + 30.0);
        }
        let mut end = boss_at + f(&me.d["combat_sec"]);
        if let Some(r) = &restore {
            (boss_at, end) = (now, f(&r["end_time"]));
        }
        let pilot = &p.d["pilot"];
        let mut b = Fight {
            boss_at,
            end,
            close_at: 0.0,
            size,
            center: ((size.0 / 2.0).floor(), (size.1 / 2.0).floor()),
            uid: p.user_id().unwrap_or(0),
            name: pilot["userName"].as_str().unwrap_or("").to_string(),
            home: crate::extra_portals::home_map(pilot["factionId"].as_i64()),
            phase: Phase::Cooldown,
            level: me.level(p),
            power,
            s: 1.0,
            stage: 1,
            dealt: restore.as_ref().map_or(0, |r| i(&r["damage"])),
            boss: None,
            restore,
            guide: None,
            due: Vec::new(),
            save: 0.0,
            rift: 0.0,
            ice: 0.0,
            radiation: 0.0,
            me,
        };
        let mut acts = vec![Act::AddPortal(json!({
            "gateId": EXIT_ID, "x": b.center.0 - 3000.0, "y": b.center.1 + 2400.0, "target": b.home, "designId": 1,
            "gate": "kristallon_apotheosis", "exit": true, "arrival": "station",
        }))];
        if now >= b.boss_at {
            b.spawn(set, &mut acts, now);
        } else {
            let sec = ((b.boss_at - now) as i64).max(1);
            let line = format!("Emperor Kristallon arrives in {sec} s.");
            acts.push(Act::Send(vec![Shop::screen_big(&line)]));
        }
        (acts, b)
    }

    fn left(&self) -> f64 {
        self.boss
            .as_ref()
            .map_or(1.0, |b| (b.hp + b.shield) as f64 / b.whole().max(1) as f64)
    }

    fn alive(&self) -> bool {
        self.boss.as_ref().is_some_and(|b| b.alive)
    }

    fn state(&self) -> Option<Value> {
        let b = self.boss.as_ref().filter(|b| b.alive)?;
        let share = |v: i64, max: i64| v as f64 / max.max(1) as f64;
        Some(json!({
            "ratio": self.left(), "hp": share(b.hp, b.full.0), "shield": share(b.shield, b.full.1), "damage": self.dealt, "s": self.s,
            "end_time": self.end,
        }))
    }

    fn spawn(&mut self, set: &Settings, acts: &mut Vec<Act>, now: f64) {
        let more = self.me.d["level_multiplier"].as_f64().unwrap_or(0.15);
        self.s = match &self.restore {
            Some(r) => f(&r["s"]),
            None => self.power * (1.0 + more * (self.level as f64 - 1.0)),
        };
        let at = (self.center.0, self.center.1 - 800.0);
        let full = full_hull(&self.me.d["boss"], set, self.s);
        acts.push(Act::Wild(Spawn {
            unit: UNIT,
            tip: BOSS.into(),
            at,
            scale: Some(Scale {
                hp: self.s,
                damage: self.s.clamp(0.5, 1.5),
                reward: 1.0,
                extra: Value::Null,
            }),
            lair: None,
        }));
        acts.push(Act::Engage(UNIT, false));
        let mut b = Body::new(UNIT, full, at);
        if let Some(r) = &self.restore {
            b.hp = ((full.0 as f64 * f(&r["hp"])) as i64).max(1);
            b.shield = (full.1 as f64 * f(&r["shield"])) as i64;
            acts.push(Act::Hull(UNIT, b.hp, b.shield));
        }
        let hull = (b.hp, b.shield);
        self.boss = Some(b);
        self.phase = Phase::Combat;
        (self.rift, self.ice, self.radiation) = (now + 8.0, now + 12.0, now + 15.0);
        let left = self.left();
        let phases = list(&self.me.d["phases"]);
        self.stage = phases.iter().rposition(|th| left <= f(th)).unwrap_or(0) + 1;
        let line = "Emperor Kristallon has appeared!";
        acts.push(Act::Send(vec![Shop::screen_big(line)]));
        acts.push(Act::Log(format!(
            "   Kristallon Apotheosis: Emperor Kristallon arrived (level {}, power {:.2}, HP {} + {})",
            self.level, self.s, hull.0, hull.1
        )));
    }

    fn hit(&mut self, damage: i64, h: &mut Hand) {
        self.dealt += damage;
        let st = self.me.st(h.p);
        let total = st.get("damage").map_or(0, i) + damage;
        st.insert("damage".into(), total.into());
        let left = self.left();
        let me = self.me.clone();
        for (k, th) in list(&me.d["phases"]).iter().enumerate().skip(1) {
            if self.stage <= k && left <= f(th) {
                self.stage = k + 1;
                let line = format!("Emperor Kristallon: phase {}!", self.stage);
                h.send(vec![Shop::screen_big(&line)]);
                h.log(&format!("   Kristallon Apotheosis: phase {}", self.stage));
            }
        }
    }

    // ------------------------------------------------------------ the attacks
    /// The effect on the pilot's own ship.
    fn arrow(&self, to: Option<Point>) -> Msg {
        let place = to.map_or(String::new(), |t| format!("{}|{}", t.0 as i64, t.1 as i64));
        (
            "VisualModifierCommand".into(),
            json!({"userId": self.uid, "modifier": GUIDE, "attribute": 0, "additionalAttribute": place,
                   "count": i64::from(to.is_some()), "activated": to.is_some()}),
        )
    }

    fn attacks(&mut self, view: &View, h: &mut Hand) {
        let (me, now, ship) = (self.me.clone(), h.now, view.ship);
        let a = &me.d["attacks"];
        let Some(at) = self.boss.as_ref().map(|b| b.at) else {
            return;
        };
        let wait = |k: &str| now + f(&a[k]["warning_sec"]);
        if now >= self.rift {
            self.rift = now + f(&a["rift"]["interval_sec"]);
            let (dx, dy) = (ship.0 - at.0, ship.1 - at.1);
            let d = Some(dx.hypot(dy)).filter(|d| *d != 0.0).unwrap_or(1.0);
            let long = f(&a["rift"]["length"]);
            let to = (at.0 + dx / d * long, at.1 + dy / d * long);
            let line = [at.0, at.1, to.0, to.1].map(|v| (v as i64).to_string());
            h.look(UNIT, RIFT, 0, line.join("|"), true);
            self.due.push((wait("rift"), Due::Rift(at, to)));
        }
        if self.stage >= 2 && now >= self.ice {
            self.ice = now + f(&a["ice"]["interval_sec"]);
            if far(ship, at) <= f(&a["ice"]["radius"]) {
                h.look(UNIT, ICE, self.uid, String::new(), true);
                self.due.push((wait("ice"), Due::Ice));
            }
        }
        if self.stage >= 3 && now >= self.radiation && self.guide.is_none() {
            self.radiation = now + f(&a["radiation"]["interval_sec"]);
            let angle = h.rng.uniform(0.0, 2.0 * PI);
            let on = |v: f64, max: f64| v.trunc().max(800.0).min(max - 800.0);
            let safe = (
                on(self.center.0 + angle.cos() * 3000.0, self.size.0),
                on(self.center.1 + angle.sin() * 2000.0, self.size.1),
            );
            self.guide = Some(safe);
            let line = "Radiation surge! Reach the safe zone.";
            h.send(vec![self.arrow(Some(safe)), Shop::screen_big(line)]);
            self.due.push((wait("radiation"), Due::Radiation(safe)));
        }
    }

    fn happens(&mut self, due: Due, view: &View, h: &mut Hand) {
        let me = self.me.clone();
        let a = &me.d["attacks"];
        let there = self.alive() && !view.dead;
        let (kind, hurts) = match due {
            Due::Rift(from, to) => {
                h.look(UNIT, RIFT, 0, String::new(), false);
                let near = near_line(view.ship, from, to, false) <= f(&a["rift"]["width"]);
                ("rift", near)
            }
            Due::Ice => {
                h.look(UNIT, ICE, 0, String::new(), false);
                ("ice", true)
            }
            Due::Radiation(safe) => {
                self.guide = None;
                h.send(vec![self.arrow(None)]);
                let away = far(view.ship, safe) > f(&a["radiation"]["safe_radius"]);
                ("radiation", away)
            }
        };
        if !there || !hurts {
            return;
        }
        let share = f(&a[kind]["damage_max_hp_ratio"]);
        h.acts.push(Act::Strike(UNIT, (h.hull() * share) as i64));
        if kind == "ice" {
            let slow = &a["ice"]["slow"];
            h.acts.push(Act::Affect {
                kind: "slow",
                sec: f(&slow[1]),
                value: slow[0].clone(),
                source: "apotheosis",
            });
        }
    }

    // ------------------------------------------------------------ the end
    fn finish(&mut self, h: &mut Hand) {
        self.phase = Phase::Finished;
        self.close_at = h.now + f(&self.me.d["closing_sec"]);
        let st = self.me.st(h.p);
        st.insert("state".into(), "finished".into());
        st.shift_remove("resume");
    }

    fn escape(&mut self, h: &mut Hand) {
        let mut then = vec![Act::Send(vec![Shop::screen_big(
            "Emperor Kristallon has escaped.",
        )])];
        let least = self.me.d["participation_threshold"]
            .as_f64()
            .unwrap_or(0.01);
        let whole = self.boss.as_ref().map(|b| b.whole() as f64);
        if whole.is_some_and(|w| self.dealt as f64 >= w * least) {
            then.extend(self.me.took_part(h.p, self.level));
        }
        if self.alive() {
            h.acts.push(Act::Withdraw(vec![UNIT]));
        }
        self.boss.iter_mut().for_each(|b| b.alive = false);
        self.finish(h);
        h.acts.extend(then);
        h.log("   Kristallon Apotheosis: boss escaped");
    }

    fn defeated(&mut self, at: Point, h: &mut Hand) {
        let left = self.boss.as_mut().map_or(0, |b| {
            std::mem::take(&mut b.hp) + std::mem::take(&mut b.shield)
        });
        if left > 0 {
            self.hit(left, h);
        }
        self.boss.iter_mut().for_each(|b| b.alive = false);
        let me = self.me.clone();
        let mut then = me.took_part(h.p, self.level);
        then.extend(me.defeated(h.p, h.set, h.rng));
        let (logs, then): (Vec<Act>, Vec<Act>) =
            then.into_iter().partition(|a| matches!(a, Act::Log(_)));
        h.acts.extend(logs);
        let k = &me.d["box"];
        let n = i(&k["count"]);
        for j in 0..n {
            let a = 2.0 * PI * j as f64 / n as f64;
            let r = (250 + 120 * (j % 3)) as f64;
            let spot = (at.0 + a.cos() * r, at.1 + a.sin() * r);
            let tip = k["type"].as_str().unwrap_or("").to_string();
            let life = Some(f(&k["lifetime_sec"]));
            h.acts.push(Act::KeyedBox(tip, spot, life));
        }
        h.acts.extend(then);
        let done = "kristallon_apotheosis_completed";
        h.acts.push(Act::Line(format!(
            "kristallon_apotheosis_finisher|%PLAYER%|{}",
            self.name
        )));
        h.acts.push(Act::Line(done.into()));
        h.send(vec![Shop::screen_key(done, true, &[])]);
        self.finish(h);
        h.log("   Kristallon Apotheosis: Emperor Kristallon defeated");
    }

    fn step(&mut self, view: &View, h: &mut Hand) {
        let now = h.now;
        let dealt = match &mut self.boss {
            Some(b) if b.alive => b.look(view),
            _ => 0,
        };
        if dealt > 0 {
            self.hit(dealt, h);
        }
        let all = std::mem::take(&mut self.due);
        let (due, wait): (Vec<_>, Vec<_>) = all.into_iter().partition(|(t, _)| *t <= now);
        self.due = wait;
        for (_, d) in due {
            self.happens(d, view, h);
        }
        match self.phase {
            Phase::Closed => {}
            Phase::Cooldown => {
                if now >= self.boss_at {
                    self.spawn(h.set, &mut h.acts, now);
                }
            }
            Phase::Finished => {
                if now >= self.close_at {
                    self.phase = Phase::Closed;
                    let line = "Kristallon Apotheosis is closing.";
                    h.send(vec![Shop::screen_big(line)]);
                    if !view.dead {
                        h.acts.push(Act::Home(self.home, 3.0));
                    }
                }
            }
            Phase::Combat if now >= self.end => self.escape(h),
            Phase::Combat => {
                if let Some(state) = self.state().filter(|_| now >= self.save) {
                    self.save = now + RESUME_SAVE_SEC;
                    self.me.st(h.p).insert("resume".into(), state);
                }
                if self.alive() && !view.dead {
                    self.attacks(view, h);
                }
            }
        }
    }
}

impl Mode for Fight {
    fn title(&self) -> &str {
        "Kristallon Apotheosis"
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

    /// The arrow to the safe place.
    fn again(&self, _: Option<Point>) -> Vec<Msg> {
        self.guide
            .map(|g| self.arrow(Some(g)))
            .into_iter()
            .collect()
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
        if tip == BOSS && self.phase == Phase::Combat {
            self.defeated(at, &mut h);
        }
        h.acts
    }

    fn on_death(&mut self, _: &mut Stage) -> i64 {
        0
    }

    fn power_due(&self, now: f64) -> bool {
        self.phase == Phase::Cooldown && now >= self.boss_at
    }

    fn set_power(&mut self, power: f64) {
        self.power = power;
    }

    fn snapshot(&self) -> Option<Value> {
        self.state()
    }

    fn progress(&self) -> Option<(i64, Option<i64>)> {
        None
    }
}
