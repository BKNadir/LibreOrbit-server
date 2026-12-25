//! Mimesis Mutiny, the payload escort (`mimesis.py`; data `major_content.json` "mimesis"): the EM Freighter follows its route while the pilot
//! stays near it, aliens wait at each point and at the beacon; keys, scores, rewards by tier and the ranking's prize at the end.
//! What happens is a list of `mode_run::Act`, like the other modes; the escort has its own loop, not the waves of `mode_run::Run`.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::event_portals::PORTAL_BASE;
use crate::gate_run::Point;
use crate::map_links::MapLinks;
use crate::mode_run::{Act, After, Free, Mode, Scale, Spawn, Stage};
use crate::rankings::{Rankings, mimesis_table};
use crate::shop::Shop;
use chrono::Timelike;
use lo_core::pyrandom::Random;
use lo_core::settings::{Settings, truthy};
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::f64::consts::PI;
use std::sync::Arc;

const EXIT_ID: i64 = PORTAL_BASE + 96;
const FREIGHTER: &str = "mm_freighter";
const POI_ZONE: &str = "payloadEscortProtectionZone";
const RANK_TYPE: i64 = 5;
/// `rankings.PAYLOAD_ESCORT_REWARD`.
const REWARD_TYPE: i64 = 6;
const BYTE: &str = "resource_collectable_byte-remnant";
/// The mode counts its own aliens; those they call have the run's numbers.
const FIRST_UNIT: u64 = 1 << 32;
/// `world.CLIENT_TWEEN`: a movement lasts a little longer than it is announced.
const TWEEN: f64 = 1.05;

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

/// `run_state`: the freighter of this hour.
struct Hour {
    key: Option<String>,
    open: bool,
    /// Until the entry closes, until the next one comes.
    close: f64,
    next: f64,
    end: Option<f64>,
}

/// What a session remembers between two seconds.
#[derive(Default)]
pub struct Clock {
    /// The run that was paid for: its end.
    pending: Option<Option<f64>>,
    open: Option<bool>,
    last: Option<Point>,
}

pub struct Mimesis {
    d: Value,
    shot_sec: f64,
    /// `COMBAT`: the lasers' hit chance and interval; `world_boss` "power".
    laser: (f64, f64),
    scale: Value,
}

/// The pilot, as the mode needs it once a second.
pub struct Pilot {
    pub at: Point,
    pub dead: bool,
    pub radiation: bool,
}

impl Clock {
    /// An escort was paid for, its map is not open yet.
    pub fn booked(&self) -> bool {
        self.pending.is_some()
    }
}

impl Mimesis {
    pub fn load(data: &GameData) -> Result<Mimesis, String> {
        let all = data
            .raw("major_content.json")
            .map_err(|e| format!("major_content.json: {e}"))?;
        let npc = data
            .load("npc.json")
            .map_err(|e| format!("npc.json: {e}"))?;
        let of = |k: &str, d: f64| npc["combat"][k].as_f64().unwrap_or(d);
        Ok(Mimesis {
            d: all["mimesis"].clone(),
            shot_sec: of("npc_attack_interval_sec", 1.1),
            laser: (of("laser_hit_chance", 0.8), of("laser_interval_sec", 1.0)),
            scale: all["world_boss"]["power"].clone(),
        })
    }

    /// `_register`: the aliens and the freighter.
    pub fn register(&self, types: &mut Map<String, Value>) {
        for (tip, k) in self.d["kinds"].as_object().into_iter().flatten() {
            let mut t = k.clone();
            if let Some(t) = t.as_object_mut() {
                t.shift_remove("points");
                t.shift_remove("byte");
            }
            if truthy(&k["byte"]) {
                t["extra_reward"] = json!({BYTE: k["byte"]});
            }
            types.insert(tip.clone(), t);
        }
        let g = &self.d["ship"];
        types.insert(
            FREIGHTER.into(),
            json!({"name": g["name"], "model": g["model"], "npc_id": g["npc_id"], "hp": g["min_hp"], "shield": 0, "damage": 0,
                   "speed": g["speed"], "aggressive": false, "friendly": true, "reward": {}, "cargo": {}}),
        );
    }

    /// `world_boss.scale`: the pilot's strength, from some shots of their lasers.
    pub fn power(&self, hits: &[i64]) -> f64 {
        let g = &self.scale;
        let mean = hits.iter().sum::<i64>() as f64 / hits.len().max(1) as f64;
        let power = mean * self.laser.0 / self.laser.1 / f(&g["base_dps"]);
        power.min(f(&g["maximum"])).max(f(&g["min_value"]))
    }

    fn event(&self) -> &str {
        self.d["event"].as_str().unwrap_or("mimesis_mutiny")
    }

    pub fn active(&self, cal: &EventCalendar, now: f64) -> bool {
        cal.is_active(self.event(), now)
    }

    pub fn on_map(&self, map_id: i64) -> bool {
        let maps = self.d["maps"].as_object().into_iter().flatten();
        maps.into_iter().any(|(_, m)| *m == map_id)
    }

    fn key(&self) -> &str {
        self.d["key"]
            .as_str()
            .unwrap_or("resource_key_access-escort")
    }

    fn keys(&self, p: &Profile) -> i64 {
        p.resource(self.key()) as i64
    }

    /// The route on this map: a map twice as large has it twice as long.
    fn route(&self, links: &MapLinks, map_id: i64) -> Vec<Point> {
        let k = links.scale.get(&map_id).copied().unwrap_or(1.0);
        let all = list(&self.d["route"]).iter();
        all.map(|r| (f(&r[0]) * k, f(&r[1]) * k)).collect()
    }

    fn hour(&self, always: bool, now: f64) -> Hour {
        let mut h = Hour {
            key: None,
            open: false,
            close: 0.0,
            next: 0.0,
            end: None,
        };
        if always {
            (h.key, h.open) = (Some(format!("hep-{now:.3}")), true);
            h.close = 300.0 - now.rem_euclid(300.0);
            return h;
        }
        let Some(t) = lo_core::pytime::from_timestamp(now) else {
            return h;
        };
        let due = |t: u32| list(&self.d["hours"]).iter().any(|x| *x == t);
        let base = t.date().and_hms_opt(t.hour(), 0, 0).unwrap_or(t);
        if due(t.hour()) {
            let start = lo_core::pytime::timestamp(base);
            h.key = Some(base.format("%Y-%m-%d-%H").to_string());
            let entry = f(&self.d["entry_sec"]);
            if now < start + entry {
                (h.open, h.close) = (true, start + entry - now);
                h.end = Some(start + f(&self.d["duration_sec"]));
                return h;
            }
            h.key = None;
        }
        let next = (1..48)
            .map(|k| base + chrono::TimeDelta::hours(k))
            .find(|t| due(t.hour()));
        h.next = next.map_or(0.0, |t| lo_core::pytime::timestamp(t) - now);
        h
    }

    fn state<'a>(&self, p: &'a mut Profile, now: f64) -> &'a mut Value {
        let st = &mut p.d["mimesis"];
        if !st.is_object() {
            *st = json!({});
        }
        let today = crate::ranks::today(now);
        if st["day"] != today.as_str() {
            st["day"] = json!(today);
            st["route"] = json!(0);
        }
        if st["trips"].is_null() {
            st["trips"] = json!([]);
        }
        if st["route"].is_null() {
            st["route"] = json!(0);
        }
        st
    }

    /// The best runs together.
    fn total(&self, st: &Value) -> i64 {
        let mut all: Vec<i64> = list(&st["trips"]).iter().map(i).collect();
        all.sort_unstable_by_key(|n| -n);
        let best = self.d["best_trip_count"].as_u64().unwrap_or(10) as usize;
        all.iter().take(best).sum()
    }

    // ------------------------------------------------------------ the window
    pub fn info_cmd(
        &self,
        p: &mut Profile,
        ranks: &Rankings,
        set: &Settings,
        inside: bool,
        now: f64,
    ) -> Msg {
        let h = self.hour(set.switch("session_always_open"), now);
        let left = match h.end {
            Some(end) => (end - now) as i64,
            None if h.open => i(&self.d["duration_sec"]),
            None => 0,
        };
        let time = json!({
            "_": "PayloadEscortTimeInfoCommand",
            "timeToGateClose": if h.open { h.close.ceil() as i64 } else { 0 },
            "timeToNextSpawn": if h.open { 0 } else { h.next as i64 },
            "timeToSessionEnd": left,
        });
        let total = self.total(self.state(p, now));
        (
            "PayloadEscortInfoCommand".into(),
            json!({
                "timeInfoCommand": time, "playerRankRanges": ranks.ranges(RANK_TYPE), "totalScore": total,
                "keyInfoCommand": {"_": "PayloadEscortKeyInfoCommand", "keyCount": self.keys(p)}, "isInSession": inside,
            }),
        )
    }

    fn key_cmd(&self, p: &Profile) -> Msg {
        (
            "PayloadEscortKeyInfoCommand".into(),
            json!({"keyCount": self.keys(p)}),
        )
    }

    // ------------------------------------------------------------ the portal
    /// `portal_window`: what happens at the portal, and where it leads when a key opened it.
    pub fn enter(
        &self,
        p: &mut Profile,
        cal: &EventCalendar,
        links: &MapLinks,
        always: bool,
        clock: &mut Clock,
        now: f64,
    ) -> (Vec<Act>, Option<(i64, Point)>) {
        let h = self.hour(always, now);
        if !self.active(cal, now) {
            return (Vec::new(), None);
        }
        let no = |text: &str| (vec![Act::Line(text.into())], None);
        let Some(run) = h.key.filter(|_| h.open) else {
            return no("msg_mutiny_escort_closed");
        };
        if self.state(p, now)["last"] == run.as_str() {
            return no("msg_mutiny_escort_too_late");
        }
        if self.keys(p) < 1 {
            return no("msg_mutiny_escort_no_key");
        }
        let faction = p.d["pilot"]["factionId"].as_i64().unwrap_or(0).to_string();
        let Some(map) = self.d["maps"][faction].as_i64() else {
            return (Vec::new(), None);
        };
        p.add_resource(self.key(), -1);
        p.ach("spend", json!({"loot": self.key(), "count": 1}));
        self.state(p, now)["last"] = json!(run);
        p.mark_dirty();
        clock.pending = Some(h.end);
        let (x, y) = self.route(links, map)[0];
        let acts = vec![
            Act::Resource(self.key().into(), -1),
            Act::Send(vec![self.key_cmd(p)]),
            Act::Line("resource_key_access-escort_used".into()),
        ];
        (acts, Some((map, (x - 600.0, y + 300.0))))
    }

    // ------------------------------------------------------------ once a second
    /// `running`: an escort that is not over yet; `inside`: on its map.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &self,
        p: &mut Profile,
        cal: &EventCalendar,
        ranks: &Rankings,
        set: &Settings,
        clock: &mut Clock,
        pilot: &Pilot,
        (running, inside): (bool, bool),
        now: f64,
    ) -> Vec<Act> {
        if !self.active(cal, now) {
            // a run that began while the event was on ends under its rules
            return if running {
                Vec::new()
            } else {
                self.event_end(p, ranks, now)
            };
        }
        let mut acts = Vec::new();
        if self.state(p, now)["period"].is_null() {
            let start = cal
                .period(self.event(), now)
                .map_or(now, |(start, _)| start);
            self.state(p, now)["period"] = json!(start);
            p.mark_dirty();
        }
        let always = set.switch("session_always_open");
        let open = self.hour(always, now).open;
        if clock.open != Some(open) {
            if clock.open.is_some() && open && !always {
                acts.push(Act::Line("msg_mutiny_escort_spawn_now".into()));
            }
            clock.open = Some(open);
            acts.push(Act::Send(vec![self.info_cmd(p, ranks, set, inside, now)]));
        }
        acts.extend(self.protection(p, clock, pilot, now));
        acts
    }

    /// "Freighter Protection": a long flight in radiation gives a key, once a day.
    fn protection(&self, p: &mut Profile, clock: &mut Clock, pilot: &Pilot, now: f64) -> Vec<Act> {
        let st = self.state(p, now);
        if pilot.dead || !pilot.radiation || st["key_day"] == st["day"] {
            clock.last = None;
            return Vec::new();
        }
        if let Some(last) = clock.last {
            let d = far(pilot.at, last);
            if d < 2000.0 {
                st["route"] = json!(f(&st["route"]) + d);
                p.mark_dirty();
            }
        }
        clock.last = Some(pilot.at);
        if f(&self.state(p, now)["route"]) < 10_000.0 {
            return Vec::new();
        }
        self.grant_keys(p, 1, true, now)
    }

    fn grant_keys(&self, p: &mut Profile, n: i64, daily: bool, now: f64) -> Vec<Act> {
        let most = self.d["key_max"].as_i64().unwrap_or(100);
        let n = n.min(most - self.keys(p));
        if daily {
            let st = self.state(p, now);
            st["key_day"] = st["day"].clone();
        }
        p.mark_dirty();
        if n <= 0 {
            return Vec::new();
        }
        p.add_resource(self.key(), n);
        let (why, text) = if daily {
            (
                " (Freighter Protection)",
                "Freighter Protection completed: +1 Escort Key".to_string(),
            )
        } else {
            ("", format!("+{n} Escort Key"))
        };
        vec![
            Act::Log(format!("   Mimesis Mutiny: +{n} Escort Key{why}")),
            Act::Resource(self.key().into(), n),
            Act::Send(vec![self.key_cmd(p), Shop::screen(&text)]),
        ]
    }

    /// `finish_run`: the score counts even when the freighter was lost.
    fn finish_run(
        &self,
        p: &mut Profile,
        score: i64,
        success: bool,
        active: bool,
        now: f64,
    ) -> Vec<Act> {
        let mut acts = Vec::new();
        if active || !p.d["mimesis"]["period"].is_null() {
            let st = self.state(p, now);
            let mut all: Vec<i64> = list(&st["trips"]).iter().map(i).collect();
            all.push(score);
            all.sort_unstable_by_key(|n| -n);
            all.truncate(50);
            st["trips"] = json!(all);
        }
        p.mark_dirty();
        let tier = list(&self.d["trip_tiers"])
            .iter()
            .find(|r| score >= i(&r["from_"]) && (r["e"].is_null() || score <= i(&r["e"])));
        if let Some(row) = tier.filter(|_| success) {
            for r in list(&row["rewards"]) {
                acts.push(Act::Prize(r[0].as_str().unwrap_or("").into(), i(&r[1])));
            }
            let text = format!("Escort reward tier: {}+ points", row["from_"]);
            acts.push(Act::Send(vec![Shop::screen_big(&text)]));
        }
        let total = self.total(self.state(p, now));
        acts.push(Act::Send(vec![score_cmd(total, score)]));
        let how = if success { "succeeded" } else { "failed" };
        acts.push(Act::Log(format!(
            "   Mimesis Mutiny run finished: {score} points ({how}), total {total}"
        )));
        acts.push(Act::Money);
        acts
    }

    /// `event_end`: the prize of the ranking (alone on it: the first place).
    fn event_end(&self, p: &mut Profile, ranks: &Rankings, now: f64) -> Vec<Act> {
        let st = p.d["mimesis"].clone();
        if st["period"].is_null() {
            return Vec::new();
        }
        let mut acts = Vec::new();
        let total = self.total(&st);
        if total > 0 {
            let r = mimesis_table(&self.d, f(&st["period"]))["ranges"][0].clone();
            for x in list(&r["items"]) {
                acts.push(Act::Prize(x[0].as_str().unwrap_or("").into(), i(&x[1])));
            }
            if let Some(title) = r["title"].as_str() {
                crate::ranks::grant_title(p, title);
            }
            let won = ranks.confirmation(1, REWARD_TYPE, &r, now);
            acts.push(Act::Send(vec![won]));
            acts.push(Act::Log(format!(
                "   Mimesis Mutiny ended: total {total}, 1st place reward"
            )));
        }
        p.d["mimesis"] = json!({});
        p.mark_dirty();
        acts
    }

    /// `attach`: the run that was paid for begins. `power`: the pilot's strength (`world_boss.scale`).
    #[allow(clippy::too_many_arguments)]
    pub fn arrive(
        self: &Arc<Self>,
        p: &mut Profile,
        rng: &mut Random,
        kinds: &Map<String, Value>,
        (cal, links, ranks, set): (&EventCalendar, &MapLinks, &Rankings, &Settings),
        map_id: i64,
        clock: &mut Clock,
        power: f64,
        now: f64,
    ) -> Option<(Vec<Act>, Escort)> {
        if !self.on_map(map_id) || !self.active(cal, now) {
            return None;
        }
        let end = clock.pending.take()?;
        let k = &self.d["single_player"];
        let (w, h) = links.map_size(map_id);
        let mut run = Escort {
            me: self.clone(),
            route: self.route(links, map_id),
            size: (w as f64, h as f64),
            end: end.unwrap_or(now + f(&self.d["duration_sec"])),
            leg: 0,
            phase: Phase::Route,
            wave: Vec::new(),
            next_unit: FIRST_UNIT,
            score: 0,
            hull: 0,
            next_move: 0.0,
            stops: 0.0,
            next_trickle: now + f(&self.d["waves"]["route_sec"]),
            disrupted: None,
            at: 0.0,
            left: false,
            exit: (0.0, 0.0),
            hp: f(&k["hp"]) * power,
            damage: f(&k["damage"]) * power.clamp(0.5, 1.5),
            home: crate::extra_portals::home_map(p.d["pilot"]["factionId"].as_i64()),
        };
        run.hull = run.freighter_hull(kinds);
        let start = run.route[0];
        let mut acts = vec![
            Act::Ally(FREIGHTER.into(), start, run.hull, 0),
            Act::Log(format!("   Mimesis Mutiny: EM Freighter {} HP", run.hull)),
        ];
        run.spawn(&self.d["waves"]["start"], start, rng, &mut acts);
        acts.push(Act::Send(vec![
            self.info_cmd(p, ranks, set, true, now),
            run.score_msg(p, now),
            run.zone(start),
        ]));
        Some((acts, run))
    }
}

fn score_cmd(total: i64, run: i64) -> Msg {
    (
        "PayloadEscortScoreCommand".into(),
        json!({"totalScore": total, "runScore": run}),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Route,
    /// Stopped at a point until its aliens are gone.
    Point,
    Beacon,
    /// The freighter is at the beacon; both explode soon.
    Arrival,
    Finished,
}

/// `MmRun`: one escort.
pub struct Escort {
    me: Arc<Mimesis>,
    route: Vec<Point>,
    size: Point,
    end: f64,
    leg: usize,
    phase: Phase,
    wave: Vec<u64>,
    next_unit: u64,
    score: i64,
    hull: i64,
    next_move: f64,
    /// When its movement really ends.
    stops: f64,
    next_trickle: f64,
    disrupted: Option<usize>,
    /// When the explosion comes, then when the run ended.
    at: f64,
    /// Sent home.
    left: bool,
    exit: Point,
    hp: f64,
    damage: f64,
    home: i64,
}

impl Escort {
    /// `ship_hp`: it withstands the strongest wave for a while.
    fn freighter_hull(&self, kinds: &Map<String, Value>) -> i64 {
        let d = &self.me.d;
        let mut waves: Vec<&Value> = list(&d["waves"]["waypoints"]).iter().collect();
        waves.push(&d["waves"]["beacon"]);
        let fire = |w: &Value| -> f64 {
            let one = |r: &Value| {
                let kind = r[0].as_str().and_then(|t| kinds.get(t));
                f(&r[1]) * kind.map_or(0.0, |k| f(&k["damage"]))
            };
            list(w).iter().map(one).sum()
        };
        let most = waves.into_iter().map(fire).fold(0.0, f64::max);
        let dps = most * (self.damage * 0.5 * 0.85 / self.me.shot_sec);
        f(&d["ship"]["min_hp"]).max(dps * f(&d["ship"]["endure_sec"])) as i64
    }

    fn radius(&self) -> f64 {
        f(&self.me.d["ship"]["protection_radius"])
    }

    fn score_msg(&self, p: &mut Profile, now: f64) -> Msg {
        score_cmd(self.me.total(self.me.state(p, now)), self.score)
    }

    /// The protected area; the radiation is outside.
    fn zone(&self, at: Point) -> Msg {
        (
            "MapAddPOICommand".into(),
            json!({
                "inverted": true, "poiTypeSpecification": "", "poiType": {"_": "POITypeModule", "typeValue": 8}, "shape": 0,
                "active": true, "design": {"_": "POIDesignModule", "designValue": 10}, "poiId": POI_ZONE,
                "shapeCoordinates": [at.0 as i64, at.1 as i64, self.radius() as i64],
            }),
        )
    }

    fn spawn(&mut self, rows: &Value, near: Point, rng: &mut Random, acts: &mut Vec<Act>) {
        for r in list(rows) {
            for _ in 0..i(&r[1]) {
                let (a, d) = (rng.uniform(0.0, 2.0 * PI), rng.uniform(900.0, 1600.0));
                let on = |v: f64, max: f64| v.trunc().max(500.0).min(max - 500.0);
                let at = (
                    on(near.0 + a.cos() * d, self.size.0),
                    on(near.1 + a.sin() * d, self.size.1),
                );
                let unit = self.next_unit;
                self.next_unit += 1;
                self.wave.push(unit);
                acts.push(Act::Spawn(Spawn {
                    unit,
                    tip: r[0].as_str().unwrap_or("").into(),
                    at,
                    scale: Some(Scale {
                        hp: self.hp,
                        damage: self.damage,
                        reward: 1.0,
                        extra: Value::Null,
                    }),
                    lair: None,
                }));
            }
        }
    }

    fn step(&mut self, s: &mut Stage) {
        let now = s.view.now;
        if self.phase == Phase::Finished {
            if !self.left && now >= self.at + 300.0 && !s.view.dead {
                self.left = true;
                s.acts.push(Act::Line("msg_mutiny_escort_sent_home".into()));
                s.acts.push(Act::Home(self.home, 2.0));
            }
            return;
        }
        if self.phase == Phase::Arrival {
            if now >= self.at {
                if s.view.ally.is_some() {
                    s.acts.push(Act::AllyBoom);
                }
                self.finish(s, true);
            }
            return;
        }
        // its last blow is the map's
        let Some(at) = s.view.ally else {
            return self.fail(s, "msg_mutiny_escort_failed_destroyed");
        };
        if now >= self.end {
            return self.fail(s, "msg_mutiny_escort_failed_time");
        }
        let lives = |u: &&u64| s.view.alive.contains_key(u);
        let alive = self.wave.iter().filter(lives).count();
        if matches!(self.phase, Phase::Point | Phase::Beacon) {
            if alive > 0 {
                if self.disrupted != Some(alive) {
                    self.disrupted = Some(alive);
                    let text = format!("msg_mutiny_escort_disrupted|%AMOUNT%|{alive}");
                    s.acts.push(Act::Line(text));
                }
                return;
            }
            self.disrupted = None;
            if self.phase == Phase::Beacon {
                return self.arrived(s);
            }
            self.score += i(&self.me.d["waypoint_points"]);
            let text = format!("Checkpoint {} cleared!", self.leg);
            let msgs = vec![self.score_msg(s.p, now), Shop::screen(&text)];
            s.send(msgs);
            self.phase = Phase::Route;
        }
        if now >= self.next_trickle {
            let me = self.me.clone();
            self.next_trickle = now + f(&me.d["waves"]["route_sec"]);
            self.spawn(&me.d["waves"]["route"], at, s.rng, &mut s.acts);
        }
        self.advance(s, at);
    }

    /// `move`: on along the route while the pilot is near.
    fn advance(&mut self, s: &mut Stage, at: Point) {
        let now = s.view.now;
        if now < self.next_move {
            return;
        }
        if s.view.dead || far(s.view.ship, at) > self.radius() {
            if now < self.stops {
                self.stops = now;
                s.acts.push(Act::AllyStop(at));
            }
            self.next_move = now + 0.5;
            return;
        }
        let to = *self
            .route
            .get(self.leg + 1)
            .unwrap_or(&self.route[self.route.len() - 1]);
        let d = far(to, at);
        if d < 60.0 {
            return self.reach(s, at);
        }
        let step = d.min(700.0);
        let next = (
            at.0 + (to.0 - at.0) * step / d,
            at.1 + (to.1 - at.1) * step / d,
        );
        let speed = f(&self.me.d["ship"]["speed"]);
        let sec = far(next, at) / speed.max(1.0);
        let ms = (sec * 1000.0).trunc();
        self.next_move = now + ms / 1000.0;
        self.stops = now + sec * TWEEN;
        // where it is halfway
        let k = ((now + ms / 2000.0 - now) / (self.stops - now)).min(1.0);
        let half = (at.0 + (next.0 - at.0) * k, at.1 + (next.1 - at.1) * k);
        s.acts.push(Act::AllyMove(next, speed));
        let zone = self.zone(half);
        s.send(vec![
            ("MapRemovePOICommand".into(), json!({"poiId": POI_ZONE})),
            zone,
        ]);
    }

    fn reach(&mut self, s: &mut Stage, at: Point) {
        self.leg += 1;
        let me = self.me.clone();
        let waves = &me.d["waves"];
        let last = self.leg + 1 >= self.route.len();
        if last {
            self.phase = Phase::Beacon;
            self.spawn(&waves["beacon"], at, s.rng, &mut s.acts);
            s.send(vec![Shop::screen_big("The signalling beacon is guarded!")]);
        } else {
            self.phase = Phase::Point;
            let all = list(&waves["waypoints"]);
            let row = &all[(self.leg - 1).min(all.len() - 1)];
            self.spawn(row, at, s.rng, &mut s.acts);
        }
        let what = if last { " (beacon)" } else { "" };
        s.log(format!("   Mimesis Mutiny: point {}{what}", self.leg));
    }

    fn arrived(&mut self, s: &mut Stage) {
        let whole = s.view.ally_hp as f64 / self.hull.max(1) as f64;
        self.score += (f(&self.me.d["arrival_bonus"]) * whole) as i64;
        self.phase = Phase::Arrival;
        self.at = s.view.now + 5.0;
        s.acts.push(Act::Line("msg_mutiny_escort_succeeded".into()));
        let score = self.score_msg(s.p, s.view.now);
        s.send(vec![score]);
    }

    fn fail(&mut self, s: &mut Stage, text: &str) {
        s.acts.push(Act::Line(text.into()));
        self.finish(s, false);
    }

    fn finish(&mut self, s: &mut Stage, success: bool) {
        self.phase = Phase::Finished;
        self.at = s.view.now;
        let end = self.route[self.route.len() - 1];
        self.exit = (end.0.min(self.size.0 - 1500.0), end.1);
        s.acts.push(Act::AddPortal(json!({
            "gateId": EXIT_ID, "x": self.exit.0, "y": self.exit.1, "target": self.home, "designId": 1, "gate": "mimesis",
            "exit": true, "arrival": "station",
        })));
        s.acts.push(Act::Clear);
        s.send(vec![(
            "MapRemovePOICommand".into(),
            json!({"poiId": POI_ZONE}),
        )]);
        let acts = self
            .me
            .finish_run(s.p, self.score, success, true, s.view.now);
        s.acts.extend(acts);
    }
}

impl Mode for Escort {
    fn title(&self) -> &str {
        "Mimesis Mutiny"
    }

    fn waves(&self) -> &[Value] {
        &[]
    }

    fn started(&mut self, _: &mut Stage, _: usize) {}

    fn done(&mut self, _: &mut Stage, _: usize) -> After {
        After::Halt
    }

    fn tick(&mut self, s: &mut Stage) {
        self.step(s);
    }

    fn on_death(&mut self, _: &mut Stage) -> i64 {
        0
    }

    fn own_loop(&self) -> bool {
        true
    }

    fn over(&self) -> bool {
        self.phase == Phase::Finished
    }

    fn safe(&self, at: Point, ally: Option<Point>) -> Option<bool> {
        Some(match ally {
            _ if self.phase == Phase::Finished => far(at, self.exit) <= 1500.0,
            Some(ship) => far(at, ship) <= self.radius(),
            None => true,
        })
    }

    fn again(&self, ally: Option<Point>) -> Vec<Msg> {
        let at = ally.unwrap_or(self.route[0]);
        let on = self.phase != Phase::Finished;
        on.then(|| self.zone(at)).into_iter().collect()
    }

    /// `on_kill`: the score; an elite may leave a key.
    fn kill(
        &mut self,
        tip: &str,
        _: Point,
        p: &mut Profile,
        rng: &mut Random,
        _: &Settings,
        now: f64,
    ) -> Vec<Act> {
        let me = self.me.clone();
        let kind = &me.d["kinds"][tip];
        if kind.is_null() || self.phase == Phase::Finished {
            return Vec::new();
        }
        let points = i(&kind["points"]);
        self.score += points;
        let mut acts = vec![Act::Send(vec![self.score_msg(p, now)])];
        if points >= 350 && rng.random() < 0.1 {
            acts.extend(me.grant_keys(p, 1, false, now));
        }
        acts
    }

    /// `leave_run`: the score stays; a freighter that already arrived is a success.
    fn leave(&mut self, p: &mut Profile, now: f64) -> Vec<Act> {
        let was = std::mem::replace(&mut self.phase, Phase::Finished);
        if was == Phase::Finished || self.score == 0 {
            return Vec::new();
        }
        let success = was == Phase::Arrival;
        self.me.finish_run(p, self.score, success, true, now)
    }

    fn free_repair(&self, _: f64) -> Option<Free> {
        Some(Free::Spot)
    }
}

/// `mimesis_chest.pick`: the effect of a Mimesis box, three times out of ten.
pub fn chest<'a>(d: &'a Mimesis, rng: &mut Random) -> Option<&'a Value> {
    let c = &d.d["chest"];
    let rows = list(&c["effects"]);
    if rows.is_empty() || rng.random() >= c["probability"].as_f64().unwrap_or(0.3) {
        return None;
    }
    let weights: Vec<f64> = rows.iter().map(|r| f(&r["probability"])).collect();
    let all: Vec<&Value> = rows.iter().collect();
    Some(rng.choices(&all, &weights, 1).remove(0))
}
