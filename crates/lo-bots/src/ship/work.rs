//! What it does between two fights (`bot/ship.py`): the boxes, the hunt for aliens, the patrol, the rest.

use super::fight::any_way;
use super::{Act, Body, Haul, View};
use crate::bot::{Bot, Gain};
use crate::crowd::Crowd;
use crate::gear::Values;
use crate::goals::Goal;
use crate::number;
use crate::palladium::{COLLECT_PHASE_SEC, PALLADIUM, field};
use crate::personality::Emotion;
use crate::playstyle::{Domain, Quirk};
use lo_core::{PlayerId, pytime};
use lo_game::{cargo, loot::OPEN_SEC};
use lo_world::Pos;
use lo_world::scene::{SeenAlien, SeenBox};
use serde_json::{Value, json};

/// It takes a box this close, and turns to an alien this close.
const REACH: f64 = 60.0;
const ALIEN_REACH: f64 = 3500.0;
/// A box it cannot open is looked at again after this long.
const KEY_AGAIN_SEC: f64 = 60.0;
const PARK_GAP: f64 = 300.0;

impl Crowd {
    // ------------------------------------------------------------ boxes
    /// To a box nearby, and takes it -> is it busy with this?
    pub(super) fn collect_box(&mut self, i: usize, body: &mut Body, v: &View) -> bool {
        let now = v.now;
        let me = PlayerId(self.bots[i].uid() as u64);
        let digging = field(v.map).is_some() && self.bots[i].collects_palladium();
        let full = self.bots[i].cargo_fill() >= 1.0;
        let owned = self.pack.catalog.settings.switch("cargo_ownership");
        // A box hunter sees them from far away.
        let mut nearest = 900.0 * self.bots[i].box_factor().powf(0.7);
        let mut best: Option<&SeenBox> = None;
        for x in &v.scene.boxes {
            if x.only.is_some() || self.taken.contains(&x.hash) {
                continue;
            }
            let cargo = cargo::is_cargo(&x.tip);
            if x.load["event"].is_object() {
                if !self.may("event") {
                    continue;
                }
            } else if self.pack.catalog.boxes[&x.tip].is_object() {
                let known = body.boxes.get(&x.hash);
                let known = known.filter(|(open, until)| *open || now <= *until);
                let open = known.map(|k| k.0).unwrap_or_else(|| {
                    let open = self.bots[i].can_open(&x.tip);
                    let until = now + KEY_AGAIN_SEC;
                    body.boxes.insert(x.hash.clone(), (open, until));
                    open
                });
                if !open {
                    continue;
                }
            } else if cargo {
                if !self.may("cargo") || full || digging {
                    continue;
                }
                if let Some(owner) = x.tag.filter(|o| *o != me && owned) {
                    let takes = match body.boxes.get(&x.hash) {
                        Some(k) => k.0,
                        None => {
                            let takes = self.steals(i, body, owner);
                            body.boxes.insert(x.hash.clone(), (takes, 0.0));
                            takes
                        }
                    };
                    if !takes {
                        continue;
                    }
                }
            } else if x.tip != "BONUS_BOX" {
                continue;
            }
            let d = x.at.distance(body.at);
            if d < nearest {
                (nearest, best) = (d, Some(x));
            }
        }
        let Some(x) = best else { return false };
        if nearest > REACH {
            body.fly(v, x.at, 40.0);
            return true;
        }
        let mut left = None;
        let haul = if x.load["event"].is_object() {
            Haul::Event(x.load["event"].clone())
        } else if self.pack.catalog.boxes[&x.tip].is_object() {
            match &body.opening {
                Some((hash, until)) if *hash == x.hash => {
                    if now < *until {
                        return true;
                    }
                }
                _ => {
                    body.opening = Some((x.hash.clone(), now + OPEN_SEC as f64));
                    return true;
                }
            }
            body.opening = None;
            Haul::Keyed(x.tip.clone())
        } else if cargo::is_cargo(&x.tip) {
            left = self.load_cargo(i, x, me, owned);
            Haul::Cargo
        } else {
            Haul::Bonus
        };
        self.taken.insert(x.hash.clone());
        body.boxes.remove(&x.hash);
        body.next_think = now + body.r.uniform(0.3, 1.0);
        body.acts.push(Act::Take {
            hash: x.hash.clone(),
            seen: x.load.clone(),
            left,
            haul,
        });
        true
    }

    /// The ores of a box go to its hold -> what stays in the box.
    fn load_cargo(&mut self, i: usize, x: &SeenBox, me: PlayerId, owned: bool) -> Option<Value> {
        let content: Vec<(i64, i64)> = cargo::ores(&x.load["cargo"]).into_iter().collect();
        let got = self.bots[i].add_cargo(&content, true);
        self.bots[i].count("cargo_box", 1);
        let mut stolen = x.load["stolen"] == true;
        if let Some(owner) = x.tag.filter(|o| *o != me && owned && !stolen) {
            stolen = true;
            self.theft(i, owner);
        }
        let mut left = serde_json::Map::new();
        for (ore, n) in content {
            let taken = got.iter().find(|g| g.0 == ore).map_or(0, |g| g.1);
            if n > taken {
                left.insert(ore.to_string(), json!(n - taken));
            }
        }
        (!left.is_empty()).then(|| {
            let mut rest = x.load.clone();
            rest["cargo"] = Value::Object(left);
            rest["stolen"] = json!(stolen);
            rest
        })
    }

    fn owner_company(&self, uid: PlayerId) -> Option<i64> {
        match self.pilot_of(uid.0) {
            Some(o) => Some(self.bots[o].company()),
            None => self.society.rival(uid.0 as i64).map(|r| r.company),
        }
    }

    /// Does it take someone else's cargo? From its own company at most once a day: that costs honor.
    fn steals(&mut self, i: usize, body: &mut Body, owner: PlayerId) -> bool {
        if !self.may("box_stealing") || self.bots[i].is_warned("box", self.now) {
            return false;
        }
        let own = self.owner_company(owner) == Some(self.bots[i].company());
        let b = &mut self.bots[i];
        let mut p = 0.35 * b.trait_of("aggression") * (1.0 - b.trait_of("helpfulness"));
        if own {
            if b.stolen_today() >= 1 {
                return false;
            }
            p *= 0.15;
        }
        body.r.random() < p
    }

    fn theft(&mut self, i: usize, owner: PlayerId) {
        let own = self.owner_company(owner) == Some(self.bots[i].company());
        let b = &mut self.bots[i];
        b.count("box_stolen", 1);
        if !own {
            return;
        }
        let n = b.stolen_today();
        b.earn(Gain {
            honor: -10.0 * 2f64.powi(n.min(16) as i32),
            ..Gain::default()
        });
        b.k["cargo_theft"]["n"] = json!(n + 1);
        let (name, now) = (b.name().to_string(), b.now());
        if let Some(o) = self.pilot_of(owner.0) {
            self.bots[o].memory.event(&name, "insult", now, 0.5);
        }
    }

    /// The map gave it the box, or the ore.
    pub fn box_taken(&mut self, i: usize, haul: &Haul) {
        let b = &mut self.bots[i];
        match haul {
            Haul::Cargo => {}
            Haul::Event(spec) => {
                b.open_event_box(spec);
            }
            Haul::Keyed(kind) => {
                b.open_box(kind);
            }
            Haul::Bonus => {
                let gain = Gain {
                    ep: b.r.randint(0, 100) as f64,
                    credits: *b.r.choice(&[0.0, 0.0, 100.0, 500.0, 1000.0]),
                    uridium: *b.r.choice(&[0.0, 0.0, 10.0, 20.0, 50.0, 100.0]),
                    honor: 0.0,
                };
                b.reward(Some("box"), b.speed(), gain);
                b.count("box", 1);
            }
            Haul::Palladium => {
                let n = b.pack.rules.multiplier("collecting", Some("ore"));
                let n = (n.round_ties_even() as i64).max(1);
                let got = b.add_cargo(&[(PALLADIUM, n)], false);
                let got: i64 = got.iter().map(|g| g.1).sum();
                if got > 0 {
                    b.count("palladium", got);
                    b.palladium_collected(got);
                }
            }
        }
    }

    /// The Palladium of 5-1 and 5-3, in turns with the hunt -> is it busy with this?
    fn dig(&mut self, i: usize, body: &mut Body, v: &View) -> bool {
        let b = &mut self.bots[i];
        if field(v.map).is_none() || b.cargo_fill() >= 1.0 || !b.collects_palladium() {
            return false;
        }
        let hunts = (v.now / COLLECT_PHASE_SEC).floor() as i64 % 2 != 0;
        if hunts && !b.quest_wants_palladium() {
            return false;
        }
        let ores = v.scene.ores.iter();
        let ores = ores.filter(|o| o.kind == PALLADIUM && !self.taken.contains(&o.hash));
        let near = ores.min_by(|a, b| {
            let away = |p: Pos| p.distance(body.at);
            away(a.at).total_cmp(&away(b.at))
        });
        let Some(o) = near else { return false };
        if o.at.distance(body.at) > REACH {
            body.fly(v, o.at, 40.0);
            return true;
        }
        self.taken.insert(o.hash.clone());
        let pause = number(&self.pack.catalog.items["ores"]["harvest_sec"]);
        body.next_think = v.now + pause + body.r.uniform(0.2, 0.6);
        body.acts.push(Act::Harvest(o.hash.clone()));
        true
    }

    // ------------------------------------------------------------ the hunt
    pub(super) fn hunt(&mut self, i: usize, body: &mut Body, v: &View) {
        if self.collect_box(i, body, v) || self.dig(i, body, v) {
            return;
        }
        let speed = self.bots[i].value().speed;
        let b = &self.bots[i];
        let goal = b.goal;
        let pilots = goal == Some(Goal::Pvp) || goal == Some(Goal::Quest) && b.plan.seek_pilots;
        if pilots && let Some(at) = self.seek_enemy(i, body, v) {
            body.patrol = None;
            return body.travel(v, at, speed, 250.0);
        }
        let quest = goal == Some(Goal::Quest);
        if let Some((id, at)) = self.pick_alien(i, body, v, quest) {
            body.patrol = None;
            if at.distance(body.at) > ALIEN_REACH {
                return body.travel(v, at, speed, 350.0);
            }
            body.target = Some(id);
            return self.approach(i, body, v, at);
        }
        // None alive: it waits where the wanted alien comes back.
        let b = &self.bots[i];
        let tip = b.plan.tip.as_ref().filter(|_| quest);
        let lairs = tip.and_then(|t| v.lairs.get(t)).into_iter().flatten();
        let near = lairs.min_by(|a, b| a.distance(body.at).total_cmp(&b.distance(body.at)));
        if let Some(at) = near.copied() {
            body.patrol = None;
            return body.travel(v, at, speed, 300.0);
        }
        if self.start_escort(i, body, v) {
            return;
        }
        self.patrol(i, body, v, speed);
    }

    /// The alien it goes for: its quest's wherever it is, or the best one within reach.
    fn pick_alien(
        &mut self,
        i: usize,
        body: &mut Body,
        v: &View,
        quest: bool,
    ) -> Option<(u64, Pos)> {
        let me = PlayerId(self.bots[i].uid() as u64);
        let known = self.bots[i].prey(v.map);
        let worth = self.bots[i].value();
        let b = &self.bots[i];
        let rudeness = 0.15 * b.trait_of("aggression") * (1.0 - b.trait_of("helpfulness"));
        let rude = body.r.random() < rudeness;
        let level = b.level() as f64;
        let mut best: Option<(f64, &SeenAlien)> = None;
        let mut asked: Option<(f64, &SeenAlien)> = None;
        for a in &v.scene.aliens {
            if a.friendly || a.hidden || !known.contains(&a.tip) && !b.can_kill(a, &worth) {
                continue;
            }
            let other_bot = |p: PlayerId| p != me && self.pilot_of(p.0).is_some();
            let player = |p: PlayerId| p != me && !other_bot(p);
            if a.engaged.is_some_and(other_bot)
                || a.engaged.is_some_and(player) && !rude
                || a.tag.is_some_and(|t| t != me)
            {
                continue;
            }
            let mut d = a.at.distance(body.at);
            let wanted = b.plan.tip.as_ref() == Some(&a.tip);
            if quest && wanted && asked.is_none_or(|x| d < x.0) {
                asked = Some((d, a));
            }
            if wanted {
                d *= 0.5;
            }
            if d < ALIEN_REACH {
                match b.style.target.as_str() {
                    "nearest" => {}
                    "weakest" => {
                        d *= 0.4
                            + (a.hp + a.shield) as f64
                                / ((a.max_hp + a.max_shield) as f64).max(1.0);
                    }
                    _ => d /= 0.5 + (a.ep as f64 / (400.0 * level).max(1.0)).min(3.0),
                }
            }
            if best.is_none_or(|x| d < x.0) {
                best = Some((d, a));
            }
        }
        let best = best.filter(|x| x.0 < ALIEN_REACH);
        asked.or(best).map(|x| (x.1.id.0, x.1.at))
    }

    /// From one far point to the next, with a look around at each.
    fn patrol(&mut self, i: usize, body: &mut Body, v: &View, speed: f64) {
        let b = &self.bots[i];
        let there = body.patrol.is_some_and(|p| p.distance(body.at) < 300.0);
        if there || body.patrol.is_none() {
            let (focus, afk) = (b.skill(Domain::Focus), b.has(Quirk::Afk));
            let idles = 0.25 + 0.4 * (1.0 - focus) + if afk { 0.3 } else { 0.0 };
            if there && body.r.random() < idles {
                let long = if afk { 3.0 } else { 1.0 };
                body.next_think = v.now + body.r.uniform(2.0, 6.0) * (1.6 - focus) * long;
                body.patrol = None;
                return;
            }
            let (low, high) = match b.style.roam.as_str() {
                "wide" => (4000.0, 9000.0),
                "local" => (1800.0, 4500.0),
                _ => (500.0, 1600.0),
            };
            let r = body.r.uniform(low, high);
            let mut a = any_way(body);
            if !matches!(b.style.roam.as_str(), "wide" | "local") {
                let camp = *body.camp.get_or_insert(body.at);
                if camp.distance(body.at) > high {
                    a = (camp.y - body.at.y).atan2(camp.x - body.at.x) + body.r.uniform(-1.2, 1.2);
                }
            }
            let to = Pos::new(body.at.x + a.cos() * r, body.at.y + a.sin() * r);
            body.patrol = Some(v.inside(to, 600.0));
        }
        if let Some(to) = body.patrol {
            body.travel(v, to, speed, 400.0);
        }
    }

    // ------------------------------------------------------------ rest
    /// Damaged and left alone, it waits until it is whole again -> is it waiting?
    pub(super) fn recover(&mut self, i: usize, body: &mut Body, v: &View, ratio: f64) -> bool {
        let b = &self.bots[i];
        let enough = if body.recovering {
            0.9
        } else {
            0.3 + 0.3 * (1.0 - b.trait_of("risk"))
        };
        body.recovering = ratio < enough;
        if !body.recovering {
            return false;
        }
        body.target = None;
        let home = v.ground(b.company()).home;
        if home.is_some_and(|h| Pos::new(h.0, h.1).distance(body.at) < 4000.0) {
            self.rest(i, body, v);
            return true;
        }
        body.stop(v);
        body.next_think = v.now + body.r.uniform(2.0, 4.0);
        true
    }

    /// Parks around its station and stays there; elsewhere now and then.
    pub(super) fn rest(&mut self, i: usize, body: &mut Body, v: &View) {
        let park = match body.park {
            Some((at, until)) if v.now <= until => at,
            _ => {
                let at = self.park_spot(i, body, v);
                body.park = Some((at, v.now + body.r.uniform(90.0, 400.0)));
                at
            }
        };
        if park.distance(body.at) > REACH {
            body.fly(v, park, 100.0);
        } else {
            body.next_think = v.now + body.r.uniform(3.0, 8.0);
        }
    }

    /// Around its station, near a portal or where it is; not on another bot's spot.
    fn park_spot(&self, i: usize, body: &mut Body, v: &View) -> Pos {
        let own = v.ground(self.bots[i].company());
        let others = self.bodies(v.map).filter(|o| *o != i);
        let parked = others.filter_map(|o| self.bots[o].body.as_ref()?.park);
        let parked: Vec<Pos> = parked.map(|p| p.0).collect();
        let portals = own.exits.iter();
        let portals = portals.filter(|e| !e.fee && e.at.distance(body.at) < 6000.0);
        let portals: Vec<Pos> = portals.map(|e| e.at).collect();
        let mut at = body.at;
        for _ in 0..12 {
            let k = body.r.random();
            let to = if let Some(h) = own.home.filter(|_| k < 0.5) {
                body.around(Pos::new(h.0, h.1), 350.0, 1700.0)
            } else if !portals.is_empty() && k < 0.75 {
                let gate = *body.r.choice(&portals);
                body.around(gate, 150.0, 650.0)
            } else {
                let (x, y) = (body.r.uniform(-200.0, 200.0), body.r.uniform(-200.0, 200.0));
                Pos::new(body.at.x + x, body.at.y + y)
            };
            at = v.inside(to, 400.0);
            if parked.iter().all(|p| p.distance(at) > PARK_GAP) {
                break;
            }
        }
        at
    }
}

impl Bot {
    /// The cargo boxes it took from others today.
    fn stolen_today(&mut self) -> i64 {
        let day = pytime::date_from_timestamp(self.now()).map_or(String::new(), |d| d.to_string());
        if self.k["cargo_theft"]["day"] != json!(day) {
            self.k["cargo_theft"] = json!({"day": day, "n": 0});
        }
        self.k["cargo_theft"]["n"].as_i64().unwrap_or(0)
    }

    /// The kinds of aliens of a map it dares to hunt.
    fn prey(&mut self, map: i64) -> Vec<String> {
        let v = self.value();
        let courage =
            0.3 + 0.6 * self.trait_of("risk") + 0.2 * self.mood.get(Emotion::Confidence) - 0.3;
        let courage = courage.clamp(0.0, 1.0);
        let here = self.catalog().evaluate_map(map, v.dps, v.ehp, courage);
        let mut out = here.targets.clone();
        if self.may("event") {
            out.extend(self.event_types(map));
        }
        out
    }

    /// An alien that does not belong to the map: is it strong enough?
    pub(super) fn can_kill(&self, a: &SeenAlien, v: &Values) -> bool {
        let combat = self.catalog().combat();
        let hits = a.damage as f64 * number(&combat["npc_hit_chance"])
            / number(&combat["npc_attack_interval_sec"]).max(0.1);
        let sec = (a.max_hp + a.max_shield) as f64 / v.dps.max(1.0);
        sec < 180.0 && sec * hits < v.ehp * (0.4 + 0.5 * self.trait_of("risk"))
    }
}
