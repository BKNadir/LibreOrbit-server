//! The calendar's events on a map (`event_maps.MapEvents`): their aliens and boxes, the kills that call the bosses, the summoners,
//! the groups and the roaming motherships. The map owns the state, everyone on it shares it; the sessions say which sections are
//! open, read the drops and write the indicator.

use crate::Pos;
use crate::alien::AlienEntity;
use crate::msg::SessionMsg;
use crate::state::MapState;
use lo_core::{EntityId, PlayerId};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;

/// What a session knows of the events here (`lo_game::event_maps::plan`: the types and counts of this map).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// The open sections: `(event, section)`.
    pub sections: Vec<(String, Value)>,
    pub rovers: Vec<Rover>,
}

/// A roaming alien whose event runs: the map it is on now, and here its way from portal to portal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rover {
    pub key: String,
    pub tip: String,
    pub here: bool,
    /// The name of the map it is on, for the message when it leaves.
    pub at: String,
    pub from: Option<Pos>,
    pub to: Option<Pos>,
    pub until: f64,
}

/// Something of an event worth telling.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// The counters changed.
    Counted,
    Boss(String, Pos),
    BossFled(String),
    Rover(String),
    RoverLeft(String, String),
}

/// An event's `(kills since the last bosses, bosses alive)`.
pub type Counts = BTreeMap<String, (i64, i64)>;

#[derive(Default)]
struct Progress {
    kills: i64,
    boss: Vec<EntityId>,
    boss_end: Option<f64>,
    order: usize,
    group: Vec<EntityId>,
    group_next: f64,
}

#[derive(Default)]
pub(crate) struct Events {
    plan: Plan,
    /// Free places of the map (`random_spot`), drawn by the sessions, which know its walls.
    spots: Vec<Pos>,
    progress: HashMap<String, Progress>,
    /// Summoner -> its next summons.
    calls: HashMap<EntityId, f64>,
    rovers: HashMap<String, EntityId>,
    respawn: (f64, f64),
    next: f64,
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// `event_curcubitor_x5` -> `event_curcubitor`: the type without its map.
pub fn base(tip: &str) -> &str {
    match tip.rsplit_once("_x") {
        Some((head, n)) if !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) => head,
        _ => tip,
    }
}

/// A row for this alien: its version for the map first, then the type's.
pub fn by_tip<'a>(table: &'a Value, tip: &str) -> &'a Value {
    table.get(tip).unwrap_or(&table[base(tip)])
}

impl Plan {
    /// Is it an event's alien that comes back while the event runs?
    fn lives(&self, tip: &str) -> bool {
        let mut rows = self.sections.iter().flat_map(|(_, s)| list(&s["spawns"]));
        rows.any(|r| r[0] == tip)
    }

    fn has_box(&self, tip: &str) -> bool {
        let mut rows = self.sections.iter().flat_map(|(_, s)| list(&s["boxes"]));
        rows.any(|b| b["type"] == tip)
    }
}

impl MapState {
    /// The events as `player`'s session sees them now; the answer is the state of the counters.
    pub fn set_events(
        &mut self,
        player: PlayerId,
        plan: Plan,
        spots: Vec<Pos>,
        respawn: (f64, f64),
    ) {
        self.events_here.respawn = respawn;
        if !spots.is_empty() {
            self.events_here.spots = spots;
        }
        let changed = plan.sections != self.events_here.plan.sections;
        self.events_here.plan = plan;
        if changed {
            self.clear_events();
            self.fill_events();
        }
        let msg = SessionMsg::MapEvent(self.event_counts(), News::Counted);
        if let Some(s) = self.ship(player) {
            s.tell(msg);
        }
    }

    pub fn event_counts(&self) -> Counts {
        let live = |p: &Progress| p.boss.iter().filter(|i| self.lives(**i)).count() as i64;
        let all = self.events_here.progress.iter();
        all.map(|(k, p)| (k.clone(), (p.kills, live(p)))).collect()
    }

    fn lives(&self, id: EntityId) -> bool {
        self.alien(id).is_some_and(|a| a.hp > 0)
    }

    fn event_news(&self, news: News) {
        let counts = self.event_counts();
        for s in self.ships.values() {
            s.tell(SessionMsg::MapEvent(counts.clone(), news.clone()));
        }
    }

    /// Does an alien or a hunt box of an event still belong here when its time to come back has come?
    pub(crate) fn event_over(&self, tip: &str) -> bool {
        tip.starts_with("event_") && !self.events_here.plan.lives(tip)
    }

    pub(crate) fn event_box_over(&self, tip: &str, load: &Value) -> bool {
        load["event"]["renew_sec"].is_array() && !self.events_here.plan.has_box(tip)
    }

    /// What an event that ended leaves behind.
    fn clear_events(&mut self) {
        let gone = |a: &AlienEntity| {
            !a.summoned && a.engaged.is_none() && a.hp > 0 && self.event_over(&a.kind.tip)
        };
        let aliens: Vec<EntityId> = self
            .aliens
            .values()
            .filter(|a| gone(a))
            .map(|a| a.id)
            .collect();
        for id in aliens {
            self.remove_alien(id);
        }
        // the visibility step takes them off the screens
        let plan = std::mem::take(&mut self.events_here.plan);
        self.boxes
            .retain(|_, b| !b.load["event"]["renew_sec"].is_array() || plan.has_box(&b.tip));
        self.events_here.plan = plan;
    }

    /// `setup`: the missing aliens and hunt boxes.
    fn fill_events(&mut self) {
        let sections = self.events_here.plan.sections.clone();
        for (_, s) in &sections {
            for b in list(&s["boxes"]) {
                let tip = text(&b["type"]);
                let same =
                    |x: &&crate::loot::BoxEntity| x.tip == tip && x.load["event"].is_object();
                let have = self.boxes.values().filter(same).count() as i64;
                for _ in have..b["count"].as_i64().unwrap_or(1) {
                    let pos = self.event_spot();
                    let item = crate::loot::Placed::Box {
                        tip: tip.to_string(),
                        life: 0.0,
                        load: serde_json::json!({"event": b}),
                        tag: None,
                        only: None,
                    };
                    self.place(0.0, pos, item);
                }
            }
            for u in list(&s["spawns"]) {
                let tip = text(&u[0]);
                let same = |a: &&AlienEntity| a.hp > 0 && a.kind.tip == tip;
                let have = self.aliens.values().filter(same).count() as i64;
                for _ in have..u[1].as_i64().unwrap_or(0) {
                    let pos = self.event_spot();
                    if let Some(id) = self.event_alien(tip, pos) {
                        let (a, b) = self.events_here.respawn;
                        let wait = self.rng.uniform(a, b);
                        if let Some(a) = self.aliens.get_mut(&id) {
                            (a.summoned, a.visitor) = (false, true);
                            a.kind.respawn = wait;
                        }
                    }
                }
            }
        }
    }

    /// A place away from the zones and the walls; each serves once, the last one stays.
    fn event_spot(&mut self) -> Pos {
        let n = self.events_here.spots.len();
        if n == 0 {
            let (w, h) = self.map_size;
            return Pos::new(w / 2.0, h / 2.0);
        }
        let i = self.rng.range(0, n as i64) as usize;
        if n == 1 {
            return self.events_here.spots[0];
        }
        self.events_here.spots.swap_remove(i)
    }

    /// An alien the events manage themselves, or `None` for an unknown type.
    fn event_alien(&mut self, tip: &str, pos: Pos) -> Option<EntityId> {
        let kind = self.kinds.get(tip)?.clone();
        Some(self.summon(kind, pos))
    }

    // ------------------------------------------------------------ a kill
    /// `on_kill`, the map's part: what comes out of the alien, the kills counted for the bosses.
    pub(crate) fn event_kill(&mut self, dead: &AlienEntity, at: Pos, killer: PlayerId, now: f64) {
        let tip = &dead.kind.tip;
        let sections = self.events_here.plan.sections.clone();
        for (key, s) in &sections {
            for sp in list(by_tip(&s["spawn_on_death"], tip)) {
                if self.rng.float() >= sp["probability"].as_f64().unwrap_or(1.0) {
                    continue;
                }
                let count = &sp["count"];
                let n = match (count[0].as_i64(), count[1].as_i64()) {
                    (Some(a), Some(b)) => self.rng.range(a, b + 1),
                    _ => count.as_i64().unwrap_or(1),
                };
                for j in 0..n {
                    let a = TAU * j as f64 / n as f64;
                    let pos = Pos::new(at.x + a.cos() * 150.0, at.y + a.sin() * 150.0);
                    let id = self.event_alien(text(&sp["type"]), pos);
                    if let Some(a) = id.and_then(|id| self.aliens.get_mut(&id)) {
                        a.engaged = Some(killer);
                        a.next_think = now;
                    }
                }
                self.log(format!(
                    "   {} died: {n} x {} spawned ({key})",
                    dead.kind.name,
                    text(&sp["type"])
                ));
            }
        }
        self.events_here.calls.remove(&dead.id);
        if !tip.starts_with("event_") {
            return;
        }
        for (key, s) in &sections {
            let quota = s["quota"].as_i64().unwrap_or(0);
            let counted = list(&s["spawns"]).any(|r| r[0] == tip.as_str());
            let p = self.events_here.progress.entry(key.clone()).or_default();
            if p.boss.contains(&dead.id) {
                p.boss.retain(|b| *b != dead.id);
                if p.boss.is_empty() {
                    p.boss_end = None;
                    self.log(format!("   event bosses destroyed ({key})"));
                }
                self.event_news(News::Counted);
            } else if counted && quota > 0 && p.boss.is_empty() {
                p.kills += 1;
                if p.kills >= quota {
                    self.event_boss(key, &s["boss"], killer, now);
                }
                self.event_news(News::Counted);
            }
        }
    }

    /// `summon`: the bosses appear around the pilot who filled the quota.
    fn event_boss(&mut self, key: &str, b: &Value, killer: PlayerId, now: f64) {
        let mut tips: Vec<String> = list(&b["kinds"]).map(|t| text(t).to_string()).collect();
        let p = self
            .events_here
            .progress
            .entry(key.to_string())
            .or_default();
        p.kills = 0;
        if tips.is_empty() {
            return;
        }
        if b["in_order"] == true {
            tips = vec![tips.swap_remove(p.order % tips.len())];
            p.order += 1;
        }
        let Some(ship) = self.pos_of(killer, now) else {
            return;
        };
        let (w, h) = self.map_size;
        let mut made = Vec::new();
        for i in 0..b["count"].as_u64().unwrap_or(1) as usize {
            let (a, r) = (self.rng.uniform(0.0, TAU), self.rng.uniform(900.0, 1400.0));
            let pos = Pos::new(
                (ship.x + a.cos() * r).max(600.0).min(w - 600.0),
                (ship.y + a.sin() * r).max(600.0).min(h - 600.0),
            );
            made.extend(self.event_alien(&tips[i % tips.len()], pos));
        }
        self.log(format!(
            "   event boss summoned ({key}): {} x{}",
            tips.join(", "),
            made.len()
        ));
        let first = made.first().and_then(|id| self.alien_pos(*id, now));
        let p = self
            .events_here
            .progress
            .entry(key.to_string())
            .or_default();
        p.boss = made;
        p.boss_end = Some(now + b["duration_sec"].as_f64().unwrap_or(1800.0));
        if let Some(at) = first {
            self.event_news(News::Boss(key.to_string(), at));
        }
    }

    // ------------------------------------------------------------ once a second
    pub(crate) fn events_step(&mut self, now: f64) {
        if now < self.events_here.next || self.ships.is_empty() {
            return;
        }
        self.events_here.next = now + 1.0;
        let sections = self.events_here.plan.sections.clone();
        for (key, s) in &sections {
            if s["group"].is_object() {
                self.event_group(key, &s["group"], now);
            }
            let p = self.events_here.progress.entry(key.clone()).or_default();
            if !p.boss.is_empty() && p.boss_end.is_some_and(|t| now >= t) {
                p.boss_end = None;
                for id in std::mem::take(&mut p.boss) {
                    self.remove_alien(id);
                }
                self.log(format!("   event bosses fled ({key})"));
                self.event_news(News::BossFled(key.clone()));
            }
            self.event_calls(s, now);
        }
        for r in self.events_here.plan.rovers.clone() {
            self.event_rover(&r, now);
        }
    }

    /// A group appears together; the next one after all are destroyed and the interval has passed.
    fn event_group(&mut self, key: &str, g: &Value, now: f64) {
        let p = self
            .events_here
            .progress
            .entry(key.to_string())
            .or_default();
        let (members, next) = (std::mem::take(&mut p.group), p.group_next);
        let mut live: Vec<EntityId> = members.into_iter().filter(|i| self.lives(*i)).collect();
        if live.is_empty() && now >= next {
            let at = self.event_spot();
            let tips: Vec<String> = list(&g["kinds"])
                .flat_map(|k| {
                    let n = k[1].as_u64().unwrap_or(1) as usize;
                    std::iter::repeat_n(text(&k[0]).to_string(), n)
                })
                .collect();
            for (i, tip) in tips.iter().enumerate() {
                let a = TAU * i as f64 / tips.len() as f64;
                let pos = Pos::new(at.x + a.cos() * 250.0, at.y + a.sin() * 250.0);
                live.extend(self.event_alien(tip, pos));
            }
            self.log(format!(
                "   event group spawned ({key}): {} aliens",
                live.len()
            ));
            let next = now + g["interval_sec"].as_f64().unwrap_or(600.0);
            self.events_here
                .progress
                .entry(key.to_string())
                .or_default()
                .group_next = next;
        }
        self.events_here
            .progress
            .entry(key.to_string())
            .or_default()
            .group = live;
    }

    /// The summoners: the section's always, the bosses while they fight.
    fn event_calls(&mut self, s: &Value, now: f64) {
        let boss_call = &s["boss"]["call"];
        let mut due: Vec<(EntityId, Value)> = Vec::new();
        for a in self.aliens.values() {
            if a.hp <= 0 || !a.kind.tip.starts_with("event_") {
                continue;
            }
            let own = base(&a.kind.tip);
            let is_boss = list(&s["boss"]["kinds"]).any(|t| base(text(t)) == own);
            let c = if boss_call.is_object() && is_boss {
                if a.engaged.is_none() {
                    continue;
                }
                boss_call
            } else {
                &s["call"][own]
            };
            if c.is_object() {
                due.push((a.id, c.clone()));
            }
        }
        for (id, c) in due {
            let every = c["interval_sec"].as_f64().unwrap_or(30.0);
            let next = self.events_here.calls.entry(id).or_insert(now + every);
            if now < *next {
                continue;
            }
            *next = now + every;
            let Some(a) = self.alien(id) else {
                continue;
            };
            let (at, engaged) = (a.pos(now), a.engaged);
            let kids = a.children.iter().filter(|c| self.lives(**c)).count() as i64;
            let room = c["max_count"].as_i64().unwrap_or(0) - kids;
            for _ in 0..c["count"].as_i64().unwrap_or(1).min(room).max(0) {
                let a = self.rng.uniform(0.0, TAU);
                let pos = Pos::new(at.x + a.cos() * 150.0, at.y + a.sin() * 150.0);
                let Some(kid) = self.event_alien(text(&c["type"]), pos) else {
                    break;
                };
                if let Some(k) = self.aliens.get_mut(&kid) {
                    k.engaged = engaged;
                    if let Some(sec) = c["lifetime_sec"].as_f64() {
                        k.ab.insert("lifetime".into(), now + sec);
                    }
                }
                if let Some(a) = self.aliens.get_mut(&id) {
                    a.children.insert(kid);
                }
            }
        }
    }

    /// `rover`: the mothership comes in by one portal with its helpers, flies to the next one and is gone.
    fn event_rover(&mut self, r: &Rover, now: f64) {
        let known = self.events_here.rovers.get(&r.key).copied();
        // the one a map kept from an earlier visit counts too
        let same = |a: &&AlienEntity| a.hp > 0 && a.kind.tip == r.tip;
        let id = known
            .filter(|i| self.lives(*i))
            .or_else(|| self.aliens.values().find(same).map(|a| a.id));
        match id {
            None if r.here => {
                let from = r.from.unwrap_or_else(|| self.event_spot());
                let to = r.to.unwrap_or_else(|| self.event_spot());
                let Some(id) = self.event_alien(&r.tip, from) else {
                    return;
                };
                self.events_here.rovers.insert(r.key.clone(), id);
                let Some(a) = self.aliens.get_mut(&id) else {
                    return;
                };
                a.route = Some((to, r.until));
                let name = a.kind.name.clone();
                let v = a.kind.abilities["summon_on_hit"].clone();
                a.next_summon = now + v["cooldown_sec"].as_f64().unwrap_or(0.0);
                for _ in 0..v["count"].as_i64().unwrap_or(0) {
                    self.spawn_summon(id, text(&v["type"]), now);
                }
                self.log(format!("   roamer {name} arrived ({})", r.at));
                self.event_news(News::Rover(name));
            }
            Some(id) if !r.here => {
                let Some(a) = self.alien(id) else {
                    return;
                };
                let (name, kids) = (a.kind.name.clone(), a.children.clone());
                for k in kids {
                    self.remove_alien(k);
                }
                self.remove_alien(id);
                self.events_here.rovers.remove(&r.key);
                self.log(format!("   roamer {name} left -> {}", r.at));
                self.event_news(News::RoverLeft(name, r.at.clone()));
            }
            _ => {}
        }
    }
}
