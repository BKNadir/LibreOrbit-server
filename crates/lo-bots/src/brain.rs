//! The decisions of the bots (`bot/brain.py`): at irregular moments each one weighs what it could do, from its character, its mood and what it
//! was doing, and picks with some chance.

use crate::blacklight::PIRATE_MAPS;
use crate::bot::Bot;
use crate::catalog::maps;
use crate::crowd::Crowd;
use crate::gear::Values;
use crate::goals::{Goal, Plan};
use crate::number;
use crate::palladium::{COLLECT_SHARE, FIELDS};
use crate::personality::{Emotion, softmax_pick};
use crate::shopping::Choice;
use lo_game::ctb::CtbData;
use lo_save::truthy;
use serde_json::{Value, json};
use std::sync::Arc;

/// How much more its company's maps weigh when it hunts, and another company's less.
const OWN_MAP_PULL: f64 = 0.3;
/// The share of the best map's worth an event's map gains.
const EVENT_SHARE: f64 = 0.6;
const EVENT_MAPS_SEC: f64 = 60.0;
/// A pirate map with fewer bots draws the ones that can hunt there.
const PIRATE_FEW: f64 = 3.0;

/// What draws pilots to an event's map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draw {
    Pvp,
    Beacon,
    Aliens,
}

/// A map it could hunt on.
#[derive(Clone, Copy, Debug)]
pub struct Ground {
    pub map: i64,
    pub utility: f64,
}

/// What one decision looks at; the heavy parts are made when first needed.
pub struct Context {
    pub now: f64,
    value: Values,
    maps: Option<Vec<Ground>>,
    shopping: Option<Choice>,
}

impl Crowd {
    pub(crate) fn shopping<'a>(&mut self, i: usize, c: &'a mut Context) -> &'a Choice {
        c.shopping
            .get_or_insert_with(|| self.bots[i].choose_purchase())
    }

    pub(crate) fn hunting_maps<'a>(&mut self, i: usize, c: &'a mut Context) -> &'a [Ground] {
        let v = &c.value;
        c.maps.get_or_insert_with(|| self.grounds(i, v))
    }

    /// The other bots on a map.
    fn others(&self, i: usize, map: i64) -> f64 {
        let own = usize::from(map == self.bots[i].map());
        self.pilots_on(map).len().saturating_sub(own) as f64
    }

    /// The maps it can hunt on, the best first: what it wants to earn, the danger, the way, the crowd, its company, clan and events.
    fn grounds(&mut self, i: usize, v: &Values) -> Vec<Ground> {
        let now = self.now;
        let foreign = self.on("foreign_map");
        let palladium = self.bots[i].wants_palladium();
        let b = &self.bots[i];
        let catalog = b.pack.catalog.clone();
        let (level, company, here) = (b.level(), b.company(), b.map());
        let courage = b.courage();
        let [risk, ambition, frugality, aggression, patience] =
            ["risk", "ambition", "frugality", "aggression", "patience"].map(|t| b.trait_of(t));
        let mut out: Vec<Ground> = Vec::new();
        for map in maps().filter(|m| catalog.can_enter(*m, company, level)) {
            let owner = catalog.links.company(map);
            let theirs = owner.is_some_and(|c| c != company);
            if theirs && !foreign {
                continue;
            }
            let hunt = catalog.evaluate_map(map, v.dps, v.ehp, courage);
            if hunt.targets.is_empty() {
                continue;
            }
            let [ep, credits, uridium, honor] = hunt.per_hour;
            let mut earned = (ep * (0.6 + ambition) / 10.0
                + credits * (0.5 + frugality) / 10.0
                + uridium * 25.0
                + honor * 5.0)
                * b.start_map_cut(map);
            if palladium && FIELDS.iter().any(|f| f.0 == map) {
                let saved = b.palladium_per_hour(map) * COLLECT_SHARE * b.palladium_worth();
                earned = earned * (1.0 - COLLECT_SHARE) + saved * 25.0;
            }
            let danger = hunt.deaths_per_hour * (1.6 - risk) * 0.35;
            let Some(route) = catalog.route(here, map, company, level) else {
                continue;
            };
            let jumps = (route.len() - 1) as f64;
            let mut liking = 1.0;
            liking += if catalog.pvp_map(map, company) {
                0.25 * (aggression - 0.5)
            } else {
                0.1
            };
            if map == here {
                liking += 0.15;
            }
            if theirs {
                liking -= 0.35 * (1.0 - risk) + OWN_MAP_PULL;
            } else if owner.is_some() {
                liking += OWN_MAP_PULL;
            }
            let crowd = 1.0 + 0.04 * self.others(i, map);
            let mut utility = (earned / 1000.0) * liking * (1.0 - danger.min(0.9)) / crowd
                - jumps * 0.03 * (1.2 - patience);
            utility *= b.map_bias(map, now);
            out.push(Ground { map, utility });
        }
        if out.is_empty() {
            return out;
        }
        let best = |all: &[Ground]| {
            let top = all.iter().map(|g| g.utility).fold(f64::MIN, f64::max);
            top.max(0.0)
        };
        if palladium {
            let top = best(&out);
            let most = FIELDS.iter().map(|f| f.1).fold(0.0, f64::max);
            for g in &mut out {
                if let Some((_, rate)) = FIELDS.iter().find(|f| f.0 == g.map) {
                    let crowd = 1.0 + 0.04 * self.others(i, g.map);
                    g.utility += b.palladium_pull() * top * rate / most / crowd;
                }
            }
        }
        let top = best(&out);
        for g in out.iter_mut().filter(|g| PIRATE_MAPS.contains(&g.map)) {
            let own = f64::from(g.map == here);
            let few = PIRATE_FEW - self.pilots_on(g.map).len() as f64 + own;
            g.utility += (0.5 + 0.4 * risk) * top * few.max(0.0) / PIRATE_FEW;
        }
        if truthy(&b.k["clan"]) {
            for g in out.iter_mut().filter(|g| g.utility > 0.0) {
                let there = self.pilots_on(g.map).iter();
                let mates = there.filter(|o| **o != i && b.same_clan(&self.bots[**o]));
                let mates = mates.count().min(4) as f64;
                let each = if PIRATE_MAPS.contains(&g.map) {
                    0.16
                } else {
                    0.08
                };
                g.utility *= 1.0 + each * mates;
            }
        }
        let pull: Vec<f64> = out.iter().map(|g| self.event_pull(i, g.map, now)).collect();
        if pull.iter().any(|p| *p > 1.0) {
            let top = best(&out);
            for (g, p) in out.iter_mut().zip(pull) {
                g.utility += EVENT_SHARE * (p - 1.0) * top;
            }
        }
        out.sort_by(|a, b| b.utility.total_cmp(&a.utility));
        out
    }

    // ------------------------------------------------------------ the events' maps
    /// The maps of the open events, by number.
    pub(crate) fn event_maps(&mut self, now: f64) -> Arc<Vec<(i64, Draw)>> {
        if (now - self.events_at).abs() < EVENT_MAPS_SEC {
            return self.event_map.clone();
        }
        let c = &self.pack.catalog;
        let mut out = std::collections::BTreeMap::new();
        for m in maps().filter(|m| c.event_aliens(*m, now)) {
            out.insert(m, Draw::Aliens);
        }
        if c.strife.active(&c.calendar, now) {
            let on = maps().filter(|m| c.strife.on_map(&c.links, *m));
            out.extend(on.map(|m| (m, Draw::Pvp)));
        }
        if c.extra["capture_the_beacon"].is_object()
            && c.calendar.is_active("capture_the_beacon", now)
        {
            let on = (1..=3).filter_map(CtbData::x2);
            out.extend(on.map(|m| (m, Draw::Beacon)));
        }
        if let Some(map) = c.extra["spaceball"]["map"].as_i64()
            && c.calendar.is_active("spaceball", now)
        {
            out.insert(map, Draw::Pvp);
        }
        self.events_at = now;
        self.event_map = Arc::new(out.into_iter().collect());
        self.event_map.clone()
    }

    /// How much an event draws it to a map; 1: not at all.
    pub(crate) fn event_pull(&mut self, i: usize, map: i64, now: f64) -> f64 {
        let on = self.event_maps(now);
        let Some((_, kind)) = on.iter().find(|m| m.0 == map) else {
            return 1.0;
        };
        let b = &mut self.bots[i];
        if *kind == Draw::Aliens {
            return if b.may("event") && !b.event_types(map).is_empty() {
                1.0 + 0.5 * (0.4 + b.trait_of("ambition"))
            } else {
                1.0
            };
        }
        if !b.may("pvp") {
            return 1.0;
        }
        let keen = b.trait_of("aggression") * (0.5 + b.trait_of("rivalry"));
        if *kind == Draw::Beacon {
            let least = &b.catalog().extra["capture_the_beacon"]["min_level"];
            if b.level() < least.as_i64().unwrap_or(13) {
                return 1.0;
            }
            let own = CtbData::x2(b.company()) == Some(map);
            return 1.0 + if own { 0.4 } else { 0.8 } * keen;
        }
        1.0 + keen
    }

    // ------------------------------------------------------------ the choice
    /// The bot looks after its things, then goes on with its goal or takes another one.
    pub(crate) fn decide(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        b.begin(now);
        b.look_after(now);
        b.after_match(now);
        let c = &mut Context {
            now,
            value: b.value(),
            maps: None,
            shopping: None,
        };
        b.mood.update(now);
        if truthy(&b.k["intent"]) && number(&b.k["intent"]["end_time"]) < now {
            b.k["intent"] = Value::Null;
        }
        let asked = truthy(&b.k["intent"]);
        let current = b.goal;
        let duration = now - b.goal_start;
        let run = current.is_some_and(Goal::is_run) && !b.plan.finished;
        let commit = current.map_or(0.0, |g| b.plan.min.unwrap_or(g.min_sec()));
        if self.obey(i, run, c) {
            return;
        }
        if let Some(goal) = current
            && !self.finished(i, goal, c)
            && (run || duration < commit && !asked)
        {
            // A stop at the shop between two aliens.
            if !run
                && goal != Goal::Shopping
                && Goal::Shopping.allowed(self)
                && self.bots[i].r.random() < 0.2
                && let Some(first) = self.shopping(i, c).now.clone()
            {
                self.bots[i].shop(first);
            }
            return;
        }
        let mut all: Vec<(Goal, f64)> = Vec::new();
        for goal in Goal::ALL {
            if !goal.allowed(self) || !self.eligible(i, goal, c) {
                continue;
            }
            let mut p = self.points(i, goal, c);
            if current == Some(goal) && !self.finished(i, goal, c) {
                // Nobody leaves a job halfway, unless bored.
                let bored = self.bots[i].mood.get(Emotion::Boredom);
                p += 0.25 * (1.0 - bored).max(0.0) + if duration < commit { 0.3 } else { 0.0 };
            }
            let b = &mut self.bots[i];
            let wish = &b.k["intent"];
            if wish["target"] == goal.name() {
                p += wish["pay"].as_f64().unwrap_or(0.6);
            }
            p *= b.goal_factor(goal.name());
            p *= 1.0 + b.r.uniform(-0.08, 0.08);
            all.push((goal, p));
        }
        let b = &mut self.bots[i];
        let patience = b.trait_of("patience");
        let Some(goal) = softmax_pick(&all, 0.05 + 0.12 * (1.0 - patience), &mut b.r) else {
            return;
        };
        if current == Some(goal) && !self.finished(i, goal, c) {
            self.bots[i]
                .mood
                .push(Emotion::Boredom, 0.04 * (1.3 - patience));
            return;
        }
        if current.is_some_and(|g| g != goal) {
            self.bots[i].mood.push(Emotion::Boredom, -0.35);
        }
        self.bots[i].take_goal(goal, now);
        self.start(i, goal, c);
        let b = &mut self.bots[i];
        let holds = goal.min_sec() * b.commit_factor();
        b.plan.min.get_or_insert(holds);
    }
}

impl Bot {
    pub(crate) fn take_goal(&mut self, goal: Goal, now: f64) {
        self.goal = Some(goal);
        self.goal_start = now;
        self.plan = Plan::default();
        self.k["target"] = json!(goal.name());
    }

    /// Between two jobs: ammunition, Skylab, looks, P.E.T., Assembly, gate parts … without the uridium it keeps for its next ship.
    fn look_after(&mut self, now: f64) {
        let kept = self.held_uridium();
        self.k["uridium"] = json!(self.uridium() - kept);
        self.resupply();
        self.invest_skylab(now);
        self.buy_looks(now);
        self.buy_pet();
        self.make_technologies();
        self.resupply_launcher();
        self.resupply_particles();
        self.invest_skills();
        self.invest_upgrades();
        self.forge();
        self.use_assembly();
        self.use_generator();
        self.use_dispatch(now);
        self.use_galaxy_trek(now);
        self.k["uridium"] = json!(self.uridium() + kept);
    }

    /// Seconds to the next decision.
    pub(crate) fn decision_gap(&mut self) -> f64 {
        self.r.uniform(8.0, 22.0) * (0.6 + self.trait_of("patience"))
    }
}
