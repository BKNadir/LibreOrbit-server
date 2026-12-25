//! The waves of a gate map (`galaxy_gates.Run`), without a map: `tick` takes what the map shows (time, ship, the wave's living
//! aliens) and answers with what must happen there. The aliens bear the run's own numbers; the session ties them to the map's.
//! The draws come in the same order as in OpenOrbit, so both can be compared with one seed.

use crate::bundles::Msg;
use crate::gates::Gates;
use crate::items::ItemData;
use crate::shop::Shop;
use lo_core::pyrandom::Random;
use lo_core::settings::{Settings, truthy};
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

/// Spawn distance of an alien that does not move: in sight, it never comes.
const STATIONARY_DISTANCE: (f64, f64) = (600.0, 1000.0);
/// A cleared map of a gate with several maps: home after five minutes.
const NEUTRAL_SEC: f64 = 300.0;
/// The wave aliens keep this one distance, so that they form a circle.
pub const RING: f64 = 200.0;

pub type Point = (f64, f64);

/// What the run reads.
pub struct Ctx<'a> {
    pub gates: &'a Gates,
    pub items: &'a ItemData,
    pub settings: &'a Settings,
}

/// The map as the run sees it.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub now: f64,
    pub ship: Point,
    pub dead: bool,
    pub jumping: bool,
    /// The wave's living aliens: their hull and place.
    pub alive: BTreeMap<u64, (i64, Point)>,
}

/// An alien to put on the map.
#[derive(Clone, Debug, PartialEq)]
pub struct Spawn {
    pub unit: u64,
    pub tip: String,
    pub at: Point,
    /// It stands still until then.
    pub hold: Option<f64>,
    /// It wears the pilot's own ship (Kronos).
    pub own_look: bool,
    /// The Devourer and the like do not flee.
    pub permanent: bool,
}

/// What must happen on the map, in this order.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Send(Vec<Msg>),
    Log(String),
    Spawn(Spawn),
    /// It takes no damage, or does again.
    Guard(u64, bool),
    /// The Insta-Shield's look.
    Shield(u64, bool),
    /// Its hull does not go below this.
    Floor(u64, i64),
    AddPortal(Value),
    RemovePortal(i64),
    AutoJump(Value, f64),
    /// The first wave begins: the gate's time runs.
    Started,
    /// The last wave is over: the rewards.
    Complete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// No gate, or another map's wave: only portals.
    Void,
    /// The countdown.
    Intro,
    Fight,
    /// The portals are open.
    Move,
    Done,
    Dead,
}

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Phase::Void => "void",
            Phase::Intro => "intro",
            Phase::Fight => "fight",
            Phase::Move => "move",
            Phase::Done => "done",
            Phase::Dead => "dead",
        }
    }
}

#[derive(Debug)]
pub struct Run {
    pub key: String,
    pub map: i64,
    size: Point,
    home: i64,
    pub phase: Phase,
    before_death: Option<Phase>,
    /// Its last alien died after the pilot.
    cleared_dead: bool,
    t: f64,
    counted: Option<i64>,
    next_unit: u64,
    /// This wave's aliens, and among them those that stand by the whole wave.
    npcs: BTreeSet<u64>,
    keep: BTreeSet<u64>,
    /// Those that do not move.
    still: BTreeSet<u64>,
    groups: Vec<BTreeSet<u64>>,
    /// To come: `(alien, group)`.
    queue: Vec<(usize, usize)>,
    due: f64,
    sub: usize,
    cleared: i64,
    left: Option<usize>,
    exposed: bool,
    boss: String,
    /// The lone permanent alien is untouchable now.
    locked: bool,
    guarding: bool,
    next_group: f64,
    floor: i64,
    /// Delta: a protected alien and its group.
    protected: BTreeMap<u64, usize>,
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn pair(v: &Value) -> (f64, f64) {
    (f(&v[0]), f(&v[1]))
}

/// The alien's type name (`npc_type`).
pub fn npc_type(key: &str, wave: i64, i: usize) -> String {
    format!("gg_{key}_{wave}_{i}")
}

/// `far_spot`: away from the ship, in a direction that is not cut short by the map's edge.
fn far_spot(rng: &mut Random, ship: Point, size: Point, distance: (f64, f64)) -> Point {
    let mut best: Option<(f64, Point)> = None;
    for _ in 0..12 {
        let a = rng.uniform(0.0, 2.0 * PI);
        let r = rng.uniform(distance.0, distance.1);
        let x = (ship.0 + a.cos() * r).max(300.0).min(size.0 - 300.0);
        let y = (ship.1 + a.sin() * r).max(300.0).min(size.1 - 300.0);
        let d = (x - ship.0).hypot(y - ship.1);
        if d >= distance.0 {
            return (x, y);
        }
        if best.is_none_or(|b| d > b.0) {
            best = Some((d, (x, y)));
        }
    }
    best.map_or(ship, |b| b.1)
}

/// `ring`: `count` of each kind evenly around a point, on more circles when one is full.
fn ring(
    rng: &mut Random,
    at: Point,
    groups: &[(usize, i64)],
    size: Point,
    radius: (f64, f64),
    spacing: f64,
) -> Vec<(usize, Point)> {
    let mut order: Vec<(f64, usize)> = groups
        .iter()
        .flat_map(|(key, n)| (0..*n).map(move |j| ((j as f64 + 0.5) / *n as f64, *key)))
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut rings = Vec::new();
    let mut r = rng.uniform(radius.0, radius.1);
    let mut left = order.len();
    while left > 0 {
        let n = left.min(((2.0 * PI * r / spacing) as usize).max(1));
        rings.push((r, n));
        left -= n;
        r += 2.0 * spacing;
    }
    let edge = rings.last().map_or(0.0, |r| 300.0 + r.0);
    let middle = |v: f64, size: f64| {
        if size > 2.0 * edge {
            v.max(edge).min(size - edge)
        } else {
            size / 2.0
        }
    };
    let (cx, cy) = (middle(at.0, size.0), middle(at.1, size.1));
    let base = rng.uniform(0.0, 2.0 * PI);
    let mut out = Vec::new();
    for (r, n) in rings {
        for j in 0..n {
            let a = base + 2.0 * PI * (j as f64 + rng.uniform(-0.2, 0.2)) / n as f64;
            let x = (cx + a.cos() * r).max(300.0).min(size.0 - 300.0);
            let y = (cy + a.sin() * r).max(300.0).min(size.1 - 300.0);
            out.push((order[out.len()].1, (x, y)));
        }
    }
    out
}

impl Run {
    /// The pilot enters a gate map.
    pub fn new(
        ctx: &Ctx,
        p: &Profile,
        key: &str,
        map: i64,
        size: Point,
        now: f64,
    ) -> (Run, Vec<Act>) {
        let mut run = Run {
            key: key.to_string(),
            map,
            size,
            home: crate::extra_portals::home_map(p.d["pilot"]["factionId"].as_i64()),
            phase: Phase::Void,
            before_death: None,
            cleared_dead: false,
            t: now,
            counted: None,
            next_unit: 1,
            npcs: BTreeSet::new(),
            keep: BTreeSet::new(),
            still: BTreeSet::new(),
            groups: Vec::new(),
            queue: Vec::new(),
            due: 0.0,
            sub: 0,
            cleared: 0,
            left: None,
            exposed: false,
            boss: String::new(),
            locked: false,
            guarding: false,
            next_group: 0.0,
            floor: 0,
            protected: BTreeMap::new(),
        };
        let (g, rec) = (run.gate(ctx), run.record(p));
        let wave = rec["wave"].as_i64().unwrap_or(0);
        let hp = rec["hp"].as_i64().unwrap_or(0);
        let mut acts = Vec::new();
        let there = ctx.gates.wave_map(key, wave);
        if !truthy(&rec["ready"]) || hp <= 0 {
            acts.push(Act::AddPortal(run.exit(ctx, false)));
        } else if there != map {
            acts.push(Act::AddPortal(ctx.gates.next_portal(key, map, there)));
            acts.push(Act::AddPortal(run.exit(ctx, true)));
            run.neutralised(ctx, &mut acts);
        } else {
            run.phase = Phase::Intro;
            run.t = now + pace(ctx, "intro_wait_sec");
            let event = if wave > 0 { "ongoing" } else { "entry" };
            acts.push(Act::Send(run.say(ctx, p, event, &[], &[])));
            if wave == 0 {
                acts.push(Act::Started);
            }
        }
        acts.push(Act::Log(format!(
            "   {} gate: wave {}/{}, lives {hp} ({})",
            text(&g["name"]),
            wave + 1,
            list(&g["waves"]).len(),
            run.phase.name()
        )));
        (run, acts)
    }

    fn gate<'a>(&self, ctx: &Ctx<'a>) -> &'a Value {
        &ctx.gates.d["gates"][&self.key]
    }

    fn record<'a>(&self, p: &'a Profile) -> &'a Value {
        &p.d["gates"]["gates"][&self.key]
    }

    fn wave_no(&self, p: &Profile) -> i64 {
        self.record(p)["wave"].as_i64().unwrap_or(0)
    }

    fn wave<'a>(&self, ctx: &Ctx<'a>, p: &Profile) -> &'a Value {
        let waves = list(&self.gate(ctx)["waves"]);
        let n = (self.wave_no(p).max(0) as usize).min(waves.len().saturating_sub(1));
        waves.get(n).unwrap_or(&Value::Null)
    }

    fn exit(&self, ctx: &Ctx, side: bool) -> Value {
        ctx.gates.exit_portal(&self.key, self.map, self.home, side)
    }

    /// `say`: the event's on-screen messages, big and short. `extra`: the text's `{…}`; `wild`: the client text's `%…%`.
    pub fn say(
        &self,
        ctx: &Ctx,
        p: &Profile,
        event: &str,
        extra: &[(&str, String)],
        wild: &[(&str, String)],
    ) -> Vec<Msg> {
        let (g, rec) = (self.gate(ctx), self.record(p));
        let waves = list(&g["waves"]);
        let n = self.wave_no(p).min(waves.len() as i64 - 1).max(0);
        let name = text(&g["name"]);
        let mut vals: BTreeMap<&str, String> = BTreeMap::from([
            ("gate", name.replace(" Gate", "")),
            ("wave", (n + 1).to_string()),
            ("total", waves.len().to_string()),
            ("hp", rec["hp"].as_i64().unwrap_or(0).to_string()),
            ("key", self.key.clone()),
            (
                "groups",
                list(&waves[n as usize]["groups"]).len().to_string(),
            ),
        ]);
        vals.extend(extra.iter().cloned());
        let m = &ctx.gates.d["messages"][event];
        let mut out = Vec::new();
        for (kind, big) in [("caps", true), ("short", false)] {
            let Some(t) = m[kind].as_str() else {
                continue;
            };
            let mut t = t.to_string();
            for (k, v) in &vals {
                t = t.replace(&format!("{{{k}}}"), v);
            }
            out.push(match t.strip_prefix("key:") {
                Some(key) => {
                    let of = format!("{}/{}", vals["wave"], vals["total"]);
                    let mut w = vec![("NAME", name), ("WAVE", &of)];
                    w.extend(wild.iter().map(|(k, v)| (*k, v.as_str())));
                    Shop::screen_key(key, big, &w)
                }
                None if big => Shop::screen_big(&t),
                None => Shop::screen(&t),
            });
        }
        out
    }

    /// The window's wave counter, in sub-waves.
    fn wave_msg(&self, ctx: &Ctx, p: &Profile) -> Msg {
        let n = ctx.gates.sub_waves(&self.key, self.wave_no(p)) + self.cleared;
        (
            "GalaxyGateBuilderGateWaveUpdateCommand".to_string(),
            json!({"gateId": self.gate(ctx)["uid"], "currWave": n}),
        )
    }

    fn weights(&self, ctx: &Ctx, p: &Profile) -> Vec<i64> {
        let w = self.wave(ctx, p);
        match w["group_counter"].as_array() {
            Some(a) if !a.is_empty() => a.iter().filter_map(Value::as_i64).collect(),
            _ => vec![1; list(&w["groups"]).len()],
        }
    }

    fn pending(&self, group: usize) -> bool {
        self.queue.iter().any(|q| q.1 == group)
    }

    fn cleared_groups(&self, ctx: &Ctx, p: &Profile, v: &View) -> i64 {
        let all = self.groups.iter().enumerate().zip(self.weights(ctx, p));
        all.filter(|((i, g), _)| !self.pending(*i) && !g.iter().any(|u| v.alive.contains_key(u)))
            .map(|(_, n)| n)
            .sum()
    }

    fn others<'a>(&'a self, v: &'a View) -> impl Iterator<Item = u64> + 'a {
        let all = self.npcs.difference(&self.keep).copied();
        all.filter(|u| v.alive.contains_key(u))
    }

    /// The shielded boss (Zeta Devourer), alive.
    fn boss_unit(&self, v: &View) -> Option<u64> {
        self.keep.iter().copied().find(|u| v.alive.contains_key(u))
    }

    fn boss_wave(&self, ctx: &Ctx, p: &Profile) -> bool {
        self.gate(ctx).get("shield_gap_sec").is_some()
            && list(&self.wave(ctx, p)["alien_spawns"])
                .iter()
                .any(|a| truthy(&a["permanent"]))
    }

    /// The boss keeps the share of its hull of the groups still to come.
    fn boss_floor(&self, ctx: &Ctx, p: &Profile, hp: i64) -> i64 {
        let total = list(&self.wave(ctx, p)["groups"]).len() as i64;
        let left = total - 1 - self.sub as i64;
        if left > 0 {
            (hp as f64 * left as f64 / total as f64) as i64
        } else {
            0
        }
    }

    /// An alien of the wave called this one: the wave does not end before it.
    pub fn adopt(&mut self) -> u64 {
        let unit = self.next_unit;
        self.next_unit += 1;
        self.npcs.insert(unit);
        unit
    }

    // ------------------------------------------------------------ the loop
    pub fn tick(&mut self, ctx: &Ctx, p: &mut Profile, rng: &mut Random, v: &View) -> Vec<Act> {
        let mut acts = Vec::new();
        if self.phase == Phase::Dead
            && self.before_death == Some(Phase::Fight)
            && self.fight_over(ctx, p, v)
        {
            // its last alien died after the pilot: the wave counts, it is not played again
            if !self.cleared_dead {
                self.cleared_dead = true;
                let wave = self.wave_no(p);
                p.d["gates"]["gates"][&self.key]["cleared"] = json!(wave);
                p.mark_dirty();
            }
        }
        if v.dead || v.jumping || !matches!(self.phase, Phase::Intro | Phase::Fight) {
            return acts;
        }
        if self.phase == Phase::Fight {
            if self.boss_wave(ctx, p) {
                self.boss_tick(ctx, p, rng, v, &mut acts);
            } else {
                self.fight(ctx, p, rng, v, &mut acts);
            }
            return acts;
        }
        if v.now < self.t {
            let left = (self.t - v.now).ceil() as i64;
            let shown = list(&ctx.gates.d["countdown"]).iter().any(|c| *c == left);
            if shown && self.counted != Some(left) {
                self.counted = Some(left);
                let sec = [("sec", left.to_string())];
                acts.push(Act::Send(self.say(ctx, p, "countdown", &sec, &[])));
            }
            return acts;
        }
        self.start(ctx, p, rng, v, &mut acts);
        acts
    }

    /// The end of the countdown: the wave comes. (OpenOrbit means to show the last wave's boss with the camera, but tests the
    /// phase before it changes: it never does.)
    fn start(
        &mut self,
        ctx: &Ctx,
        p: &mut Profile,
        rng: &mut Random,
        v: &View,
        acts: &mut Vec<Act>,
    ) {
        let wave = self.wave_no(p);
        let rec = p.d["gates"]["gates"][&self.key].as_object_mut();
        let done = rec.and_then(|r| r.shift_remove("cleared"));
        if done.is_some_and(|d| d.as_i64() == Some(wave)) {
            // cleared while the pilot was dead: its portals, or the reward
            self.phase = Phase::Fight;
            self.wave_done(ctx, p, acts);
            return;
        }
        (self.sub, self.counted, self.exposed, self.cleared) = (0, None, false, 0);
        (self.guarding, self.next_group, self.due, self.locked) = (false, 0.0, 0.0, false);
        self.groups.clear();
        self.protected.clear();
        self.queue.clear();
        self.npcs.clear();
        self.keep.clear();
        self.still.clear();
        let id = self.exit(ctx, false)["gateId"].as_i64();
        acts.push(Act::RemovePortal(id.unwrap_or(0)));
        let line = |t: String| {
            let (n, m) = ctx.items.legacy(&t);
            (n.to_string(), m)
        };
        let hp = self.record(p)["hp"].as_i64().unwrap_or(0);
        let mut msgs = vec![
            self.wave_msg(ctx, p),
            line(format!("0|A|STM|atk_wave_started|%COUNT%|{}", wave + 1)),
        ];
        msgs.extend(self.say(ctx, p, "countdown", &[("sec", "0".to_string())], &[]));
        msgs.push(line(format!("0|A|STM|lifes_left|%!|{hp}")));
        msgs.extend(self.say(ctx, p, "wave_started", &[], &[]));
        let last = wave == list(&self.gate(ctx)["waves"]).len() as i64 - 1;
        if last {
            msgs.extend(self.say(ctx, p, "last_wave", &[], &[]));
        }
        acts.push(Act::Send(msgs));
        acts.push(Act::Log(format!(
            "   {} gate: wave {} started",
            text(&self.gate(ctx)["name"]),
            text(&self.wave(ctx, p)["name"])
        )));
        self.phase = Phase::Fight;
        self.left = None;
        if self.boss_wave(ctx, p) {
            self.boss_spawn(ctx, p, rng, v, acts);
        } else {
            self.fill(ctx, p);
            self.trickle(ctx, p, rng, v, acts);
        }
    }

    /// `counts`: how many of each alien the group has.
    fn counts(&self, ctx: &Ctx, p: &Profile, group: &Value) -> Vec<(usize, i64)> {
        let spawns = list(&self.wave(ctx, p)["alien_spawns"]);
        let rows = list(group).iter().map(|row| {
            let i = row[0].as_u64().unwrap_or(0) as usize;
            let mut n = row[1].as_i64().unwrap_or(0);
            if spawns[i]["name"] == "Evil Iris" {
                let iris = list(&p.d["drones"])
                    .iter()
                    .filter(|d| d["lootId"] == "drone_iris");
                let iris = iris.count() as i64;
                n = if iris > 0 { iris.min(n) } else { n };
            }
            if !truthy(&spawns[i]["permanent"]) {
                n = ctx.settings.count("wave_aliens", n, None);
            }
            (i, n)
        });
        rows.collect()
    }

    /// `spawn`: every group is queued, the permanent alien first, a group's protected one before its escort.
    fn fill(&mut self, ctx: &Ctx, p: &Profile) {
        let wave = self.wave(ctx, p);
        let spawns = list(&wave["alien_spawns"]);
        let (mut first, mut rest) = (Vec::new(), Vec::new());
        for (g, group) in list(&wave["groups"]).iter().enumerate() {
            self.groups.push(BTreeSet::new());
            let mut order: Vec<(bool, f64, usize)> = Vec::new();
            for (i, n) in self.counts(ctx, p, group) {
                let free = !truthy(&spawns[i]["protected"]);
                order.extend((0..n).map(|j| (free, (j as f64 + 0.5) / n as f64, i)));
            }
            order.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
            for (_, _, i) in order {
                if truthy(&spawns[i]["permanent"]) {
                    first.push((i, g));
                } else {
                    rest.push((i, g));
                }
            }
        }
        first.extend(rest);
        self.queue = first;
        self.due = 0.0;
    }

    /// The next alien of the queue, away from the ship.
    fn trickle(&mut self, ctx: &Ctx, p: &Profile, rng: &mut Random, v: &View, acts: &mut Vec<Act>) {
        if self.queue.is_empty() || v.now < self.due {
            return;
        }
        let (i, group) = self.queue.remove(0);
        let d = &ctx.gates.d;
        let (a, b) = pair(&d["spawn_interval_sec"]);
        self.due = v.now + rng.uniform(a, b) * ctx.settings.multiplier("wave_wait", None);
        let spec = &self.wave(ctx, p)["alien_spawns"][i];
        let still = spec["speed"].as_f64().unwrap_or(1.0) == 0.0;
        let far = if still {
            STATIONARY_DISTANCE
        } else {
            pair(&d["spawn_distance"])
        };
        let at = far_spot(rng, v.ship, self.size, far);
        let unit = self.put(p, i, spec, group, at, None, acts);
        let name = [("name", text(&spec["name"]).to_string())];
        if truthy(&spec["permanent"]) {
            self.boss = text(&spec["name"]).to_string();
            self.lock(
                unit,
                !self.queue.is_empty() || self.others(v).next().is_some(),
                acts,
            );
            acts.push(Act::Send(self.say(ctx, p, "protection", &name, &[])));
        } else if truthy(&spec["protected"]) && self.escorted(unit, group, v) {
            self.protected.insert(unit, group);
            acts.push(Act::Guard(unit, true));
            acts.push(Act::Shield(unit, true));
            acts.push(Act::Send(self.say(ctx, p, "protection", &name, &[])));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn put(
        &mut self,
        p: &Profile,
        i: usize,
        spec: &Value,
        group: usize,
        at: Point,
        hold: Option<f64>,
        acts: &mut Vec<Act>,
    ) -> u64 {
        let unit = self.next_unit;
        self.next_unit += 1;
        self.npcs.insert(unit);
        self.groups[group].insert(unit);
        let permanent = truthy(&spec["permanent"]);
        if permanent {
            self.keep.insert(unit);
        }
        if spec["speed"].as_f64().unwrap_or(1.0) == 0.0 {
            self.still.insert(unit);
        }
        acts.push(Act::Spawn(Spawn {
            unit,
            tip: npc_type(&self.key, self.wave_no(p), i),
            at: (at.0.trunc(), at.1.trunc()),
            hold,
            own_look: spec["type"] == "player",
            permanent,
        }));
        unit
    }

    fn lock(&mut self, unit: u64, on: bool, acts: &mut Vec<Act>) {
        if on != self.locked {
            self.locked = on;
            acts.push(Act::Guard(unit, on));
        }
    }

    /// Has the protected alien's group others, alive or to come?
    fn escorted(&self, unit: u64, group: usize, v: &View) -> bool {
        self.pending(group)
            || self.groups[group]
                .iter()
                .any(|u| *u != unit && v.alive.contains_key(u))
    }

    fn fight_over(&self, ctx: &Ctx, p: &Profile, v: &View) -> bool {
        if self.boss_wave(ctx, p) {
            return self.boss_unit(v).is_none();
        }
        self.queue.is_empty() && !self.npcs.iter().any(|u| v.alive.contains_key(u))
    }

    fn fight(
        &mut self,
        ctx: &Ctx,
        p: &mut Profile,
        rng: &mut Random,
        v: &View,
        acts: &mut Vec<Act>,
    ) {
        for (unit, group) in self.protected.clone() {
            if !self.escorted(unit, group, v) {
                self.protected.remove(&unit);
                if v.alive.contains_key(&unit) {
                    acts.push(Act::Guard(unit, false));
                    acts.push(Act::Shield(unit, false));
                }
            }
        }
        let made = self.npcs.len();
        self.trickle(ctx, p, rng, v, acts);
        // the one that just came lives too
        let mut now_alive = v.clone();
        if self.npcs.len() > made
            && let Some(u) = self.npcs.last()
        {
            now_alive.alive.insert(*u, (1, v.ship));
        }
        let v = &now_alive;
        let others: Vec<u64> = self.others(v).collect();
        let alive = others.len();
        if let Some(u) = self.boss_unit(v) {
            self.lock(u, !self.queue.is_empty() || alive > 0, acts);
        }
        let cleared = self.cleared_groups(ctx, p, v);
        if cleared != self.cleared {
            self.cleared = cleared;
            acts.push(Act::Send(vec![self.wave_msg(ctx, p)]));
        }
        if !self.queue.is_empty() || alive > 0 {
            let few = alive <= 3 || others.iter().all(|u| self.still.contains(u));
            if self.queue.is_empty() && self.left != Some(alive) && few {
                self.left = Some(alive);
                let n = [("remaining", alive.to_string())];
                acts.push(Act::Send(self.say(ctx, p, "wave_remaining", &n, &[])));
            }
            return;
        }
        if self.boss_unit(v).is_some() {
            if !self.exposed {
                self.exposed = true;
                let name = [("name", self.boss.clone())];
                acts.push(Act::Send(self.say(ctx, p, "protection_ended", &name, &[])));
            }
            return;
        }
        self.wave_done(ctx, p, acts);
    }

    // ------------------------------------------------------------ the shielded boss
    /// `boss_spawn`: the boss near the ship at the start, each escort group around it.
    fn boss_spawn(
        &mut self,
        ctx: &Ctx,
        p: &Profile,
        rng: &mut Random,
        v: &View,
        acts: &mut Vec<Act>,
    ) {
        let d = &ctx.gates.d;
        let wave = self.wave(ctx, p);
        let spawns = list(&wave["alien_spawns"]);
        let counts = self.counts(ctx, p, &wave["groups"][self.sub]);
        let hold = v.now + pace(ctx, "ring_wait_sec");
        let group = self.groups.len();
        self.groups.push(BTreeSet::new());
        let (bosses, escort): (Vec<_>, Vec<_>) = counts
            .into_iter()
            .partition(|(i, _)| truthy(&spawns[*i]["permanent"]));
        let spacing = f(&d["group_spacing"]);
        let mut boss = self
            .boss_unit(v)
            .and_then(|u| Some((u, v.alive.get(&u)?.1)));
        if !bosses.is_empty() {
            let far = pair(&d["spawn_distance"]);
            for (i, at) in ring(rng, v.ship, &bosses, self.size, far, spacing) {
                let u = self.put(p, i, &spawns[i], group, at, Some(hold), acts);
                self.floor = self.boss_floor(ctx, p, boss_hull(ctx, &spawns[i]));
                acts.push(Act::Floor(u, self.floor));
                self.boss = text(&spawns[i]["name"]).to_string();
                boss = boss.or(Some((u, (at.0.trunc(), at.1.trunc()))));
            }
        }
        let center = boss.map_or(v.ship, |b| b.1);
        let near = pair(&d["shield_spawn"]);
        for (i, at) in ring(rng, center, &escort, self.size, near, spacing) {
            self.put(p, i, &spawns[i], group, at, Some(hold), acts);
        }
        if let Some((u, _)) = boss.filter(|_| !escort.is_empty()) {
            self.guarding = true;
            acts.push(Act::Guard(u, true));
            acts.push(Act::Shield(u, true));
            let name = [("name", self.boss.clone())];
            acts.push(Act::Send(self.say(ctx, p, "protection", &name, &[])));
        }
    }

    fn boss_tick(
        &mut self,
        ctx: &Ctx,
        p: &mut Profile,
        rng: &mut Random,
        v: &View,
        acts: &mut Vec<Act>,
    ) {
        let groups = list(&self.wave(ctx, p)["groups"]).len();
        let Some(boss) = self.boss_unit(v) else {
            self.guarding = false;
            acts.push(Act::Log(format!(
                "   {} gate: {} destroyed (group {}/{groups})",
                text(&self.gate(ctx)["name"]),
                self.boss,
                self.sub + 1
            )));
            self.wave_done(ctx, p, acts);
            return;
        };
        let alive = self.others(v).count();
        if self.guarding {
            if alive > 0 {
                if alive <= 3 && self.left != Some(alive) {
                    self.left = Some(alive);
                    let n = [("remaining", alive.to_string())];
                    acts.push(Act::Send(self.say(ctx, p, "remaining", &n, &[])));
                }
                return;
            }
            self.guarding = false;
            self.cleared = self.weights(ctx, p).iter().take(self.sub + 1).sum();
            let more = self.sub + 1 < groups;
            let k = ctx.settings.multiplier("wave_wait", None);
            let sec = (f(&self.gate(ctx)["shield_gap_sec"]) * k).round_ties_even();
            self.next_group = if more { v.now + sec } else { 0.0 };
            acts.push(Act::Guard(boss, false));
            acts.push(Act::Send(vec![self.wave_msg(ctx, p)]));
            acts.push(Act::Shield(boss, false));
            let vals = [
                ("name", self.boss.clone()),
                ("sec", (sec as i64).to_string()),
            ];
            let event = if more {
                "shield_gap"
            } else {
                "protection_ended"
            };
            acts.push(Act::Send(self.say(ctx, p, event, &vals, &[])));
            return;
        }
        // at the next group's share the group comes at once
        let low = self.floor > 0 && v.alive[&boss].0 <= self.floor;
        if self.next_group > 0.0 && (low || v.now >= self.next_group) {
            self.sub += 1;
            self.next_group = 0.0;
            self.left = None;
            let spawns = list(&self.wave(ctx, p)["alien_spawns"]);
            let hp = spawns.iter().find(|a| truthy(&a["permanent"]));
            let hp = hp.map_or(0, |a| boss_hull(ctx, a));
            self.floor = self.boss_floor(ctx, p, hp);
            acts.push(Act::Floor(boss, self.floor));
            self.boss_spawn(ctx, p, rng, v, acts);
        }
    }

    // ------------------------------------------------------------ the end of a wave
    fn wave_done(&mut self, ctx: &Ctx, p: &mut Profile, acts: &mut Vec<Act>) {
        let label = text(&self.wave(ctx, p)["name"]).to_string();
        let wave = self.wave_no(p) + 1;
        p.d["gates"]["gates"][&self.key]["wave"] = json!(wave);
        p.mark_dirty();
        self.cleared = 0;
        self.npcs.clear();
        self.keep.clear();
        if wave >= list(&self.gate(ctx)["waves"]).len() as i64 {
            self.phase = Phase::Done;
            acts.push(Act::Complete);
            return;
        }
        let next = ctx.gates.wave_map(&self.key, wave);
        acts.push(Act::AddPortal(
            ctx.gates.next_portal(&self.key, self.map, next),
        ));
        acts.push(Act::AddPortal(self.exit(ctx, true)));
        let event = if next == self.map {
            "next_wave"
        } else {
            "next_map"
        };
        let mut msgs = vec![self.wave_msg(ctx, p)];
        msgs.extend(self.say(ctx, p, event, &[("wave", wave.to_string())], &[]));
        acts.push(Act::Send(msgs));
        if next != self.map {
            self.neutralised(ctx, acts);
        }
        self.phase = Phase::Move;
        acts.push(Act::Log(format!(
            "   {} gate: wave {label} over; portals open (next {next})",
            text(&self.gate(ctx)["name"])
        )));
    }

    fn neutralised(&self, ctx: &Ctx, acts: &mut Vec<Act>) {
        let (n, m) = ctx.items.legacy("0|A|STM|msg_gg_move_next_gate");
        acts.push(Act::Send(vec![(n.to_string(), m)]));
        acts.push(Act::AutoJump(self.exit(ctx, true), NEUTRAL_SEC));
    }

    /// `on_death`: a life is lost -> the lives left; without any the gate is gone. `None`: it does not count here.
    pub fn on_death(&mut self, ctx: &Ctx, p: &mut Profile) -> (Option<i64>, Vec<Act>) {
        if matches!(self.phase, Phase::Void | Phase::Done) {
            return (None, Vec::new());
        }
        let mut left = self.record(p)["hp"].as_i64().unwrap_or(0);
        if !ctx.settings.switch("infinite_lives") {
            left = (left - 1).max(0);
            p.d["gates"]["gates"][&self.key]["hp"] = json!(left);
        }
        if left <= 0 {
            let new = ctx.gates.fresh(&self.key, Some(self.record(p)));
            p.d["gates"]["gates"][&self.key] = new;
        }
        p.mark_dirty();
        let g = self.gate(ctx);
        let acts = vec![
            Act::Send(vec![(
                "GalaxyGateBuilderGateLifeLostCommand".to_string(),
                json!({"gateId": g["uid"], "livesLeft": left}),
            )]),
            Act::Log(format!(
                "   {} gate life lost: {left} left{}",
                text(&g["name"]),
                if left <= 0 { " (gate lost)" } else { "" }
            )),
        ];
        self.before_death = Some(self.phase);
        self.phase = if left <= 0 { Phase::Void } else { Phase::Dead };
        (Some(left), acts)
    }

    /// Hades: the pilot is back on the gate map and the wave goes on.
    pub fn revive(&mut self, ctx: &Ctx) -> Vec<Act> {
        if self.phase != Phase::Dead {
            return Vec::new();
        }
        self.phase = self.before_death.take().unwrap_or(Phase::Fight);
        self.cleared_dead = false;
        vec![Act::Log(format!(
            "   {} gate respawned: {}",
            text(&self.gate(ctx)["name"]),
            self.phase.name()
        ))]
    }
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// The boss's full hull, with the panel's multiplier.
fn boss_hull(ctx: &Ctx, alien: &Value) -> i64 {
    let hp = alien["hp"].as_i64().unwrap_or(0);
    let k = ctx.settings.multiplier("npc_hp", Some("wave"));
    ((hp as f64 * k) as i64).max(1)
}

/// `pace`: a waiting time, with the panel's multiplier.
fn pace(ctx: &Ctx, name: &str) -> f64 {
    (f(&ctx.gates.d[name]) * ctx.settings.multiplier("wave_wait", None)).round_ties_even()
}
