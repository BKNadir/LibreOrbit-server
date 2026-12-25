//! A session of Vortex of Greed (`vortex.VogRun`): the waves of boxes and aliens, the Deadly Battleray, the evacuation zones and the coins the
//! pilot carries. Like Mimesis Mutiny's escort it is a mode with its own loop; what happens is a list of `mode_run::Act`.

use crate::bundles::Msg;
use crate::gate_run::Point;
use crate::mode_run::{Act, After, Coins, Free, Mode, Spawn, Stage};
use crate::shop::Shop;
use crate::vortex::Vortex;
use lo_core::pyrandom::Random;
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The treasure holder's marker (`VisualModifierCommand`).
const SPOT_LIGHT: i64 = 143;
/// The nearest zone's direction is told again after this.
const HINT_SEC: f64 = 30.0;
const DIRECTIONS: [&str; 8] = [
    "east",
    "north-east",
    "north",
    "north-west",
    "west",
    "south-west",
    "south",
    "south-east",
];
/// The mode counts its own aliens; those they call have the run's numbers.
const FIRST_UNIT: u64 = 1 << 32;

fn i(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn far(a: Point, b: Point) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// `12345.0` -> `12,300`: hundreds, with the thousands apart.
fn units(d: f64) -> String {
    let n = ((d / 100.0).round_ties_even() * 100.0) as i64;
    if n < 1000 {
        return n.to_string();
    }
    format!("{},{:03}", n / 1000, n % 1000)
}

pub struct Raid {
    me: Arc<Vortex>,
    pub(crate) start: f64,
    end: f64,
    double: bool,
    size: Point,
    uid: i64,
    name: String,
    home: i64,
    /// The coins carried.
    score: i64,
    /// The living aliens of the waves and their types.
    npcs: BTreeMap<u64, String>,
    /// The boxes of the last wave that are still there.
    boxes: BTreeSet<u64>,
    boss: Option<u64>,
    boss_lives: bool,
    boss_done: bool,
    holder: bool,
    zones: Vec<Point>,
    opened: Vec<i64>,
    inside: Option<f64>,
    counted: Option<i64>,
    next_wave: f64,
    next_hud: f64,
    next_hint: f64,
    dirty: bool,
    next_unit: u64,
    next_box: u64,
    left: bool,
    home_at: Option<f64>,
    /// When the pilot was destroyed, and when their free repair opens.
    fell: f64,
    ready_at: Option<f64>,
}

impl Raid {
    pub(crate) fn new(
        me: Arc<Vortex>,
        p: &mut Profile,
        (start, end, double): (f64, f64, bool),
        size: Point,
        now: f64,
    ) -> Raid {
        let every = f(&me.d["wave_sec"]);
        let pilot = &p.d["pilot"];
        let name = pilot["userName"].as_str().unwrap_or("").to_string();
        let home = crate::extra_portals::home_map(pilot["factionId"].as_i64());
        let done = me.state(p, now)["boss_session"].as_f64() == Some(start);
        Raid {
            start,
            end,
            double,
            size,
            uid: p.user_id().unwrap_or(0),
            name,
            home,
            score: 0,
            npcs: BTreeMap::new(),
            boxes: BTreeSet::new(),
            boss: None,
            boss_lives: false,
            boss_done: done,
            holder: false,
            zones: Vec::new(),
            opened: Vec::new(),
            inside: None,
            counted: None,
            // the wave comes at once, even for who enters late
            next_wave: start + ((now - start) / every).floor() * every,
            next_hud: 0.0,
            next_hint: 0.0,
            dirty: true,
            next_unit: FIRST_UNIT,
            next_box: 0,
            left: false,
            home_at: None,
            fell: 0.0,
            ready_at: None,
            me,
        }
    }

    /// `enter_msgs`.
    pub(crate) fn first(&self, p: &Profile, now: f64) -> Vec<Msg> {
        vec![self.score_cmd(), self.map_info(p, (0.0, 0.0), now)]
    }

    fn score_cmd(&self) -> Msg {
        (
            "StrikeAndExitScoreCommand".into(),
            json!({"score": self.score, "uid": self.uid}),
        )
    }

    fn spot(&self, on: bool) -> Msg {
        (
            "VisualModifierCommand".into(),
            json!({"userId": self.uid, "modifier": SPOT_LIGHT, "attribute": 0, "additionalAttribute": "",
                   "count": i64::from(on), "activated": on}),
        )
    }

    /// The living aliens of each kind.
    fn counts(&self) -> Vec<i64> {
        let of = |tip: &str| self.npcs.values().filter(|t| *t == tip).count() as i64;
        self.me.kinds().iter().map(|(tip, _)| of(tip)).collect()
    }

    fn map_info(&self, p: &Profile, ship: Point, now: f64) -> Msg {
        let d = &self.me.d;
        let ids: Vec<&Value> = self.me.kinds().iter().map(|(_, k)| &k["npc_id"]).collect();
        let (name, at) = if self.holder {
            (self.name.as_str(), ship)
        } else {
            ("", (0.0, 0.0))
        };
        let until = |t: f64| ((t - now) as i64).max(0);
        let boss = if self.boss.is_none() && !self.boss_done {
            until(self.start + f(&d["boss"]["time_sec"]))
        } else {
            0
        };
        (
            "StrikeAndExitMapInfoCommand".into(),
            json!({
                "spotLightUserY": at.1 as i64, "nextSpawnBossSeconds": boss, "spotLightUserName": name, "spotLightUserX": at.0 as i64,
                "npcRemainingQuantity": self.counts(), "npcTypes": ids, "bossAlive": self.boss.is_some() && self.boss_lives,
                "boxRemainingQuantity": self.boxes.len(), "boxType": d["box_type"], "remainingTime": until(self.end),
                "bossType": d["boss"]["npc_id"], "nextSpawnSeconds": if self.next_wave < self.end { until(self.next_wave) } else { 0 },
                "stellarCoinLimit": self.me.limit(p),
            }),
        )
    }

    fn random_spot(&self, rng: &mut Random, away: &[Point], dist: f64) -> Point {
        let on = |rng: &mut Random, max: f64| rng.randint(1200, max as i64 - 1200) as f64;
        for _ in 0..40 {
            let x = on(rng, self.size.0);
            let at = (x, on(rng, self.size.1));
            if away.iter().all(|a| far(at, *a) >= dist) {
                return at;
            }
        }
        let x = on(rng, self.size.0);
        (x, on(rng, self.size.1))
    }

    /// A box of coins; it goes with the session.
    fn coin_box(&mut self, tip: &Value, at: Point, amount: i64, now: f64) -> Act {
        self.next_box += 1;
        Act::Coins(Coins {
            unit: self.next_box,
            tip: tip.as_str().unwrap_or("").into(),
            at: (at.0.trunc(), at.1.trunc()),
            amount,
            life: ((self.end - now) as i64).max(1),
        })
    }

    fn alien(&mut self, tip: &str, at: Point) -> (u64, Act) {
        let unit = self.next_unit;
        self.next_unit += 1;
        let spawn = Spawn {
            unit,
            tip: tip.into(),
            at,
            scale: None,
            lair: None,
        };
        (unit, Act::Wild(spawn))
    }

    fn spawn_wave(&mut self, s: &mut Stage) {
        let now = s.view.now;
        let me = self.me.clone();
        let old: Vec<u64> = std::mem::take(&mut self.boxes).into_iter().collect();
        for _ in 0..i(&me.d["wave_box"]) {
            let at = self.random_spot(s.rng, &[], 0.0);
            let act = self.coin_box(&me.d["box_type"], at, i(&me.d["box_sc"]), now);
            self.boxes.insert(self.next_box);
            s.acts.push(act);
        }
        for ((tip, kind), have) in me.kinds().into_iter().zip(self.counts()) {
            for _ in have..i(&kind["count"]) {
                let at = self.random_spot(s.rng, &[], 0.0);
                let (unit, act) = self.alien(tip, at);
                self.npcs.insert(unit, tip.into());
                s.acts.push(act);
            }
        }
        if !old.is_empty() {
            s.acts.push(Act::CoinsGone(old));
        }
        self.dirty = true;
        s.log(format!(
            "   Vortex: wave ({} boxes, aliens {:?})",
            me.d["wave_box"],
            self.counts()
        ));
    }

    fn spawn_boss(&mut self, s: &mut Stage) {
        let at = self.random_spot(s.rng, &[], 0.0);
        let me = self.me.clone();
        let (unit, act) = self.alien(me.boss(), at);
        (self.boss, self.boss_lives, self.dirty) = (Some(unit), true, true);
        s.acts.push(act);
        s.acts
            .push(Act::Line("strikeandexit_message_boss_spawn".into()));
        s.log(format!(
            "   Vortex: Deadly Battleray spawned ({},{})",
            at.0 as i64, at.1 as i64
        ));
    }

    fn spawn_zones(&mut self, count: i64, s: &mut Stage) {
        let dist = f(&self.me.d["evacuation"]["distance"]);
        let mut new = Vec::new();
        for _ in 0..count {
            let mut away = vec![s.view.ship];
            away.extend(&self.zones);
            let at = self.random_spot(s.rng, &away, dist);
            self.zones.push(at);
            new.push(format!("({}, {})", at.0 as i64, at.1 as i64));
            s.acts.push(Act::Zone(at));
        }
        s.acts
            .push(Act::Line("strikeandexit_message_escape_zone_spawn".into()));
        // where the new zone is: at once
        self.next_hint = 0.0;
        s.log(format!(
            "   Vortex: {count} evacuation zones [{}]",
            new.join(", ")
        ));
    }

    /// The nearest zone, now and then: they are not on the minimap.
    fn zone_hint(&mut self, ship: Point, now: f64) -> Option<Msg> {
        if now < self.next_hint {
            return None;
        }
        self.next_hint = now + HINT_SEC;
        let near = |a: &&Point, b: &&Point| far(**a, ship).total_cmp(&far(**b, ship));
        let z = *self.zones.iter().min_by(near)?;
        // the map's y grows southwards
        let turn = (ship.1 - z.1).atan2(z.0 - ship.0).to_degrees() / 45.0;
        let side = DIRECTIONS[(turn.round_ties_even() as i64).rem_euclid(8) as usize];
        Some(Shop::screen(&format!(
            "Nearest evacuation zone: {} units to the {side}.",
            units(far(z, ship))
        )))
    }

    fn evacuation(&mut self, s: &mut Stage) {
        if s.view.dead || s.view.jumping || self.zones.is_empty() {
            self.inside = None;
            return;
        }
        let (now, ship) = (s.view.now, s.view.ship);
        let zone = &self.me.d["evacuation"];
        let (radius, wait) = (f(&zone["radius"]), f(&zone["cooldown_sec"]));
        if !self.zones.iter().any(|z| far(*z, ship) <= radius) {
            if let Some(hint) = self.zone_hint(ship, now) {
                s.send(vec![hint]);
            }
            if self.inside.take().is_some() {
                s.send(vec![Shop::screen("Evacuation interrupted.")]);
            }
            return;
        }
        let since = *self.inside.get_or_insert_with(|| {
            self.counted = None;
            now
        });
        let left = (since + wait - now).ceil() as i64;
        if left <= 0 {
            self.evacuate(s);
        } else if self.counted != Some(left) {
            self.counted = Some(left);
            s.send(vec![Shop::screen(&format!("Evacuating in {left}…"))]);
        }
    }

    fn evacuate(&mut self, s: &mut Stage) {
        let mut coins = self.score * if self.double { 2 } else { 1 };
        if self.me.vip(s.p) {
            coins = (coins as f64 * f(&self.me.d["vip_earnings"])) as i64;
        }
        let credit = self.me.credit(s.p, coins, self.holder, s.view.now);
        s.acts.extend(credit);
        self.leave_map(s, "Evacuation successful!");
    }

    /// `leave`: the coins carried are gone or credited; home in a moment.
    fn leave_map(&mut self, s: &mut Stage, text: &str) {
        self.score = 0;
        self.left = true;
        let mut msgs = vec![Shop::screen_big(text)];
        if std::mem::take(&mut self.holder) {
            msgs.push(self.spot(false));
        }
        msgs.push(remove_score());
        s.send(msgs);
        s.acts.push(Act::ZonesOff);
        self.home_at = Some(s.view.now + 2.0);
        if s.view.dead {
            // the repair on the spot is gone
            s.acts.push(Act::Repairs);
        }
    }
}

pub(crate) fn remove_score() -> Msg {
    ("StrikeAndExitRemoveScoreCommand".into(), json!({}))
}

impl Mode for Raid {
    fn title(&self) -> &str {
        "Vortex of Greed"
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
        self.left
    }

    fn tick(&mut self, s: &mut Stage) {
        let now = s.view.now;
        self.npcs.retain(|u, _| s.view.alive.contains_key(u));
        self.boss_lives = self.boss.is_some_and(|u| s.view.alive.contains_key(&u));
        if self.ready_at.take_if(|t| now >= *t).is_some() && s.view.dead {
            s.acts.push(Act::Repairs);
        }
        if self.left {
            // for who is destroyed, the repair at the base is the way home
            if self.home_at.take_if(|t| now >= *t).is_some() && !s.view.dead {
                s.acts.push(Act::Home(self.home, 0.0));
            }
            return;
        }
        if now >= self.end {
            let text = "Session over: the Stellar Coins you carried are lost.";
            return self.leave_map(s, text);
        }
        if now >= self.next_wave && self.next_wave < self.end {
            self.spawn_wave(s);
            self.next_wave += f(&self.me.d["wave_sec"]);
        }
        let me = self.me.clone();
        let boss_at = self.start + f(&me.d["boss"]["time_sec"]);
        if self.boss.is_none() && !self.boss_done && now >= boss_at {
            self.spawn_boss(s);
        }
        for z in list(&me.d["evacuation"]["times"]) {
            let t = i(&z[0]);
            if !self.opened.contains(&t) && now >= self.start + t as f64 {
                self.opened.push(t);
                self.spawn_zones(i(&z[1]), s);
            }
        }
        self.evacuation(s);
        if self.dirty || now >= self.next_hud {
            self.dirty = false;
            self.next_hud = now + 5.0;
            let info = self.map_info(s.p, s.view.ship, now);
            s.send(vec![info]);
        }
    }

    fn again(&self, _: Option<Point>) -> Vec<Msg> {
        if self.left {
            return Vec::new();
        }
        let mut msgs = vec![self.score_cmd()];
        if self.holder {
            msgs.push(self.spot(true));
        }
        msgs
    }

    fn kill(
        &mut self,
        tip: &str,
        at: Point,
        p: &mut Profile,
        rng: &mut Random,
        set: &lo_core::settings::Settings,
        now: f64,
    ) -> Vec<Act> {
        let me = self.me.clone();
        if let Some(kind) = me.d["alien_spawns"].get(tip) {
            self.dirty = true;
            return vec![self.coin_box(&kind["box"], at, i(&kind["sc"]), now)];
        }
        if tip != me.boss() || self.boss.take().is_none() {
            return Vec::new();
        }
        self.boss_done = true;
        me.state(p, now)["boss_session"] = json!(self.start);
        p.mark_dirty();
        (self.holder, self.dirty) = (true, true);
        let mut acts = vec![
            Act::Send(vec![self.spot(true)]),
            Act::Line(format!(
                "strikeandexit_message_user_bounty|%USERNAME%|{}",
                self.name
            )),
            Act::Log("   Vortex: the player is the treasure holder".into()),
        ];
        for row in list(&me.d["boss"]["drops"]) {
            if rng.random() < set.chance("drop", f(&row[1]) / 100.0, Some("mod")) {
                let loot = row[0].as_str().unwrap_or("");
                acts.push(Act::Prize(loot.into(), 1));
                acts.push(Act::Log(format!("   Vortex: the Battleray dropped {loot}")));
            }
        }
        acts
    }

    fn collect(&mut self, unit: u64, amount: i64) -> Vec<Msg> {
        self.boxes.remove(&unit);
        self.score += amount;
        self.dirty = true;
        vec![
            self.score_cmd(),
            Shop::screen(&format!("+{amount} Stellar Coins")),
        ]
    }

    /// The coins carried drop there; Vanguard keeps some.
    fn on_death(&mut self, s: &mut Stage) -> i64 {
        let d = &self.me.d;
        let keep = if self.me.vip(s.p) {
            (self.score as f64 * f(&d["vip_kept_on_death"])) as i64
        } else {
            0
        };
        let (drop, tip) = (self.score - keep, d["ship_box"].clone());
        let wait = f(&d["spawn_cooldown_sec"]);
        if drop > 0 {
            let act = self.coin_box(&tip, s.view.ship, drop, s.view.now);
            s.acts.push(act);
        }
        self.score = keep;
        if std::mem::take(&mut self.holder) {
            s.send(vec![self.spot(false)]);
        }
        self.dirty = true;
        s.send(vec![self.score_cmd()]);
        self.fell = s.view.now;
        self.ready_at = Some(self.fell + wait + 0.3);
        0
    }

    fn free_repair(&self, now: f64) -> Option<Free> {
        let wait = f(&self.me.d["spawn_cooldown_sec"]);
        let left = (wait - (now - self.fell)) as i64;
        (!self.left).then_some(Free::Session(left.max(0)))
    }

    /// At a random place, once the wait is over.
    fn revive(&mut self, rng: &mut Random, now: f64) -> Option<Point> {
        let wait = f(&self.me.d["spawn_cooldown_sec"]);
        let ready = !self.left && now - self.fell >= wait;
        ready.then(|| self.random_spot(rng, &[], 0.0))
    }

    /// Out of the map without evacuating.
    fn leave(&mut self, _: &mut Profile, _: f64) -> Vec<Act> {
        let own = std::mem::replace(&mut self.left, true);
        if own {
            return Vec::new();
        }
        vec![Act::Send(vec![remove_score()])]
    }
}
