//! The life of a bot without a ship on a map (`bot/abstract_sim.py`): the way through the portals, hunting, dying, meeting an enemy. The
//! results are drawn around what `Catalog::evaluate_map` expects.

use crate::blacklight::{BL_MAPS, PIRATE_MAPS, TEAM_MAX};
use crate::bot::{Bot, Gain};
use crate::catalog::{JUMP_SEC, home, roamed};
use crate::crowd::{Crowd, Kind};
use crate::gear::list;
use crate::lab::Part;
use crate::number;
use crate::palladium::COLLECT_SHARE;
use crate::personality::{Emotion, activity};
use crate::playstyle::Domain;
use crate::quests::QuestKind;
use lo_core::pyrandom::Random;
use lo_game::galactic_strife::Fighter;
use lo_game::ranks::today;
use serde_json::{Value, json};

/// Uridium an hour in bonus boxes, and in one box.
const BOX_URIDIUM_HOUR: f64 = 220.0;
const BOX_URIDIUM: f64 = 170.0 / 19.0;
/// From its destruction to its return at the base.
const DEATH_WAIT: (f64, f64) = (25.0, 70.0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Repair {
    Station,
    Portal,
    InPlace,
}

impl Repair {
    fn name(self) -> &'static str {
        match self {
            Repair::Station => "station",
            Repair::Portal => "portal",
            Repair::InPlace => "in_place",
        }
    }
}

/// How an encounter of two enemies ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Won { winner: usize, loser: usize },
    Fled,
}

fn poisson(r: &mut Random, mean: f64) -> i64 {
    if mean <= 0.0 {
        return 0;
    }
    if mean > 30.0 {
        return (r.gauss(mean, mean.sqrt()).round_ties_even() as i64).max(0);
    }
    let least = (-mean).exp();
    let (mut n, mut p) = (0, 1.0);
    loop {
        p *= r.random();
        if p <= least {
            return n;
        }
        n += 1;
    }
}

impl Crowd {
    // ------------------------------------------------------------ the way
    /// Sets out for a map -> is there a way? One map is crossed at a time; a jump CPU shortens a long way home.
    pub(crate) fn go(&mut self, i: usize, to: i64, now: f64) -> bool {
        let b = &mut self.bots[i];
        b.en_route.clear();
        if to == b.map() {
            return true;
        }
        let route = b.catalog().route(b.map(), to, b.company(), b.level());
        let Some(route) = route else {
            return false;
        };
        if route.len() > 3
            && !b.embodied
            && let Some(cpu) = b.jump_cpu(to)
            && b.use_extra(cpu)
        {
            self.jump_to(i, to, now);
            self.bots[i].count("jump_cpu", 1);
            return true;
        }
        b.en_route = route[1..].iter().copied().collect();
        b.en_route_time = now + b.jump_sec();
        true
    }

    /// Crosses the next map when it is time -> is it still on its way?
    pub(crate) fn journey(&mut self, i: usize) -> bool {
        let now = self.now;
        let b = &mut self.bots[i];
        if b.en_route.is_empty() {
            return false;
        }
        if b.embodied {
            return true;
        }
        if now >= b.en_route_time
            && let Some(next) = b.en_route.pop_front()
        {
            self.jump_to(i, next, now);
            let b = &mut self.bots[i];
            b.en_route_time = now + b.jump_sec();
        }
        !self.bots[i].en_route.is_empty()
    }

    pub(crate) fn jump_to(&mut self, i: usize, to: i64, now: f64) {
        let old = self.bots[i].map();
        self.bots[i].arrive(to, now);
        self.map_changed(i, old);
    }

    /// The bots that hunt as one with it: on the Black Light its company, on the pirate maps its group.
    pub(crate) fn team(&self, i: usize) -> usize {
        let b = &self.bots[i];
        let map = b.map();
        let here = self.pilots_on(map).iter().map(|o| &self.bots[*o]);
        let n = if BL_MAPS.contains(&map) {
            here.filter(|o| o.online && o.company() == b.company())
                .count()
        } else if PIRATE_MAPS.contains(&map) {
            let Some(group) = self.group_of(i) else {
                return 1;
            };
            here.filter(|o| o.online && group.contains(&o.uid()))
                .count()
        } else {
            1
        };
        n.clamp(1, TEAM_MAX)
    }

    // ------------------------------------------------------------ hunting
    /// `dt` seconds of hunting on its map; `wanted`: the alien its quest asks for.
    pub(crate) fn farm(&mut self, i: usize, dt: f64, wanted: Option<&str>) {
        let team = self.team(i) as f64;
        let pilots = self.pilots_on(self.bots[i].map()).len();
        let now = self.now;
        let simple = self.kind == Kind::Simple;
        let b = &mut self.bots[i];
        let catalog = b.pack.catalog.clone();
        let (speed, map, courage, v) = (b.speed(), b.map(), b.courage(), b.value());
        let boost = if BL_MAPS.contains(&map) {
            b.black_light_factor()
        } else {
            1.0
        };
        let mut hunt = catalog.evaluate_map(map, v.dps * boost * team, v.ehp * team, courage);
        if hunt.targets.is_empty() {
            if !b.has_laser() && b.pick_rocket().is_none() {
                b.collect_boxes(dt, speed);
            }
            return;
        }
        let ehp_of = |tip: &str| catalog.alien(tip).map_or(0.0, |a| a.ehp);
        let ehp = wanted.map_or_else(
            || {
                let total: f64 = hunt.kills.iter().map(|(t, n)| ehp_of(t) * n).sum();
                let n: f64 = hunt.kills.iter().map(|k| k.1).sum();
                total / n.max(1e-9)
            },
            ehp_of,
        );
        let plan = b.hunt_plan(ehp);
        if plan.laser.is_none() && plan.rocket.is_none() {
            b.collect_boxes(dt, speed);
            return;
        }
        let shielded = v.ehp * (1.0 + 0.5 * b.lab_bonus(Part::Shield));
        if (plan.dps - v.dps).abs() > 1e-6 || shielded != v.ehp {
            hunt = catalog.evaluate_map(map, plan.dps * boost * team, shielded * team, courage);
            if hunt.targets.is_empty() {
                return;
            }
        }
        let patience = b.trait_of("patience");
        let spread = 0.12 + 0.2 * (1.0 - patience);
        let tired = 1.0 - 0.35 * b.mood.get(Emotion::Fatigue);
        let usual = activity(&b.k["personality"]).1;
        let mut efficiency = b.r.gauss(usual, spread).max(0.2) * tired;
        efficiency *= 1.0 + 0.04 * b.repair_level() as f64;
        efficiency *= b.combat_efficiency();
        let mut k = dt / 3600.0 * speed * efficiency / team;
        let palladium = !simple && b.collects_palladium();
        if palladium {
            b.collect_palladium(dt / 3600.0 * speed * tired);
            k *= 1.0 - COLLECT_SHARE;
        }
        let mut kills = hunt.kills.clone();
        let mut paid = k;
        if let Some(own) = wanted.and_then(|t| hunt.kills.iter().find(|k| k.0 == t)) {
            kills = vec![(own.0.clone(), own.1 * 1.6)];
            let all: f64 = hunt.kills.iter().map(|k| k.1).sum();
            paid = k * (kills[0].1 / all.max(1e-9)).min(1.0);
        }
        let hit_points = kills.iter().map(|(t, n)| ehp_of(t) * n * k).sum();
        let afforded = b.consume(hit_points, &plan);
        b.lab_spend(Part::Shield, dt);
        let (k, paid) = (k * afforded, paid * afforded);
        let level = b.level() as f64;
        let cut = b.start_map_cut(map);
        let [ep, credits, uridium, honor] = hunt.per_hour;
        let gain = Gain {
            ep: ep * paid * cut,
            credits: credits * paid * cut,
            uridium: uridium * paid * cut,
            honor: honor * paid,
        };
        b.reward(Some("npc"), 1.0, gain);
        let boxes = BOX_URIDIUM_HOUR * (1.0 + level / 6.0) * k * cut * b.box_factor()
            / b.combat_efficiency().max(0.3);
        b.box_reward(boxes);
        let mut total = 0;
        for (tip, hourly) in &kills {
            let n = poisson(&mut b.r, hourly * k);
            if n == 0 {
                continue;
            }
            total += n;
            b.count("npc_points", points_value(catalog.alien_points(tip), n));
            b.extra_loot(tip, n as f64);
            if b.may("cargo") && !palladium {
                let take = (0.55 + 0.4 * patience)
                    * b.pack.rules.multiplier("collecting", Some("cargo"))
                    * (1.0 + b.booster_share("COLLECT_RESOURCES"))
                    * b.cargo_care();
                let ores: Vec<(i64, i64)> = catalog
                    .alien_cargo(tip, b.level(), Some(b.map()))
                    .into_iter()
                    .map(|(ore, v)| (ore, (v as f64 * n as f64 * take) as i64))
                    .collect();
                b.add_cargo(&ores, false);
            }
            b.aliens_destroyed(tip, n);
        }
        if total != 0 {
            b.count("npc", total);
            b.mood.push(Emotion::Morale, 0.002 * total as f64);
        }
        b.find_boxes(dt, pilots);
        b.join_events(dt, plan.dps, pilots);
        let risk = hunt.deaths_per_hour * dt / 3600.0 * (0.6 + 0.8 * (1.0 - patience) * 0.5);
        if b.r.random() < risk * b.death_factor() {
            self.death(i, "npc", None, now);
        }
    }

    // ------------------------------------------------------------ death
    /// As a pilot chooses on the death screen: free at the station, or paid where it is when it is rich, far from home, impatient or angry.
    fn choose_repair(&mut self, i: usize, killed: bool) -> Repair {
        let b = &mut self.bots[i];
        if !roamed(b.map()) || self.kind == Kind::Simple {
            return Repair::Station;
        }
        let base = home(b.company());
        let route = b
            .catalog()
            .route(b.map(), base, b.company(), b.level())
            .map_or(0, |r| r.len() - 1);
        if route < 1 {
            return Repair::Station;
        }
        let catalog = b.pack.catalog.clone();
        let prices = &catalog.items["death_screen"];
        let k = b.pack.rules.multiplier("repair_cost", None);
        let frugality = b.trait_of("frugality");
        let anger = if killed {
            0.3 * b.mood.get(Emotion::Anger)
        } else {
            0.0
        };
        for (kind, price, urge) in [
            (
                Repair::InPlace,
                &prices["in_place_uridium"],
                0.12 * (1.0 - b.trait_of("patience")) + anger,
            ),
            (
                Repair::Portal,
                &prices["portal_uridium"],
                0.1 * route as f64 * (1.2 - frugality),
            ),
        ] {
            let price = number(price) * k;
            if b.uridium() as f64 >= price * (3.0 + 5.0 * frugality)
                && b.r.random() < urge * b.repair_urge()
            {
                b.earn(Gain {
                    uridium: -price.round_ties_even(),
                    ..Gain::default()
                });
                return kind;
            }
        }
        Repair::Station
    }

    /// The bot is destroyed: its mood, the repair it chooses and where it comes back.
    pub(crate) fn death(&mut self, i: usize, reason: &str, killer: Option<&str>, now: f64) {
        let b = &mut self.bots[i];
        b.count("death", 1);
        b.mood
            .push(Emotion::Anger, if killer.is_some() { 0.35 } else { 0.15 });
        b.mood.push(Emotion::Morale, -0.15);
        b.mood.push(Emotion::Confidence, -0.12);
        if let Some(name) = killer {
            b.memory.event(name, "killed_me", now, 1.0);
        }
        let repair = self.choose_repair(i, killer.is_some());
        let b = &mut self.bots[i];
        let map = b.catalog().links.name(b.map());
        b.event_at(
            "death",
            now,
            json!({"reason": reason, "killer": killer, "map": map, "repair": repair.name()}),
        );
        self.society.died(b.uid(), now);
        b.en_route.clear();
        b.dead_until = now + b.r.uniform(DEATH_WAIT.0, DEATH_WAIT.1);
        if self.kind == Kind::Simple {
            b.next_decision = b.dead_until;
            return;
        }
        if repair != Repair::Station {
            b.dead_until = now + b.r.uniform(5.0, 15.0);
            let (x, y) = (number(&b.k["x"]), number(&b.k["y"]));
            if repair == Repair::Portal {
                let gates = b.catalog().links.gates(b.map(), Some(b.company()));
                let at = |g: &lo_game::map_links::Gate, k: &str| g.get(k).map_or(0.0, number);
                let spots = gates.iter().map(|g| (at(g, "x"), at(g, "y")));
                let near = crate::best_by(spots, |g| -(g.0 - x).hypot(g.1 - y));
                let (gx, gy) = near.unwrap_or((x, y));
                let mut around = |v: f64| json!((v + b.r.uniform(-150.0, 150.0)) as i64);
                let at = (around(gx), around(gy));
                (b.k["x"], b.k["y"]) = at;
            } else {
                b.in_place_repair = true;
            }
            b.next_decision = b.dead_until;
            return;
        }
        b.k["x"] = Value::Null;
        b.k["y"] = Value::Null;
        let far = b
            .catalog()
            .links
            .x8_home(b.company(), b.level(), b.map())
            .filter(|_| b.level() >= 12);
        let to = far.unwrap_or_else(|| home(b.company()));
        if to != b.map() {
            self.jump_to(i, to, now);
        }
        let b = &mut self.bots[i];
        b.arrival = Some((None, b.dead_until));
        b.next_decision = b.dead_until;
    }

    // ------------------------------------------------------------ two enemies meet
    /// `a` attacks `b`, which fights or flees.
    pub(crate) fn encounter(&mut self, a: usize, b: usize, now: f64) -> Outcome {
        let [ga, gb] = [a, b].map(|i| self.bots[i].fight_power());
        let ratio = gb / ga;
        let (speed_a, name_a) = (self.bots[a].value().speed, self.bots[a].name().to_string());
        let o = &mut self.bots[b];
        let risk = o.trait_of("risk");
        if ratio < 0.6 && o.r.random() < 1.0 - risk && o.cloak() {
            o.count("hidden", 1);
            return Outcome::Fled;
        }
        let mine = o.pick_mine();
        let wish = (1.0 - risk) * (1.0 - ratio) + 0.2 * (1.0 - o.trait_of("aggression"));
        if ratio < 0.8 && o.r.random() < wish {
            let luck = o.r.random();
            let faster = f64::from(o.value().speed > speed_a);
            let mined = f64::from(mine.is_some_and(|m| o.spend(m, 1.0) != 0.0));
            if luck < 0.4 + 0.3 * o.skill(Domain::Survival) + 0.25 * faster + 0.15 * mined {
                o.memory.event(&name_a, "insult", now, 0.5);
                o.mood.push(Emotion::Anger, 0.1);
                o.mood.push(Emotion::Confidence, -0.05);
                return Outcome::Fled;
            }
        }
        let share = ga.powf(1.5) / (ga.powf(1.5) + gb.powf(1.5));
        let wins = self.bots[a].r.random() < 0.08 + 0.84 * share;
        let (winner, loser) = if wins { (a, b) } else { (b, a) };
        self.kill(winner, loser, now);
        let name = self.bots[winner].name().to_string();
        self.death(loser, "player", Some(&name), now);
        Outcome::Won { winner, loser }
    }

    /// The honor and the EP of a kill, and what both remember of it.
    pub(crate) fn kill(&mut self, winner: usize, loser: usize, now: f64) {
        let o = &self.bots[loser];
        let (uid, name, ship) = (o.uid(), o.name().to_string(), o.ship().to_string());
        let b = &mut self.bots[winner];
        let (ep, honor) = b.kill_reward(uid, &ship, now);
        b.reward(
            None,
            b.speed(),
            Gain {
                ep,
                honor,
                ..Gain::default()
            },
        );
        b.pilot_destroyed(&ship);
        b.mood.push(Emotion::Morale, 0.1);
        b.mood.push(Emotion::Confidence, 0.08);
        b.mood.push(Emotion::Anger, -0.2);
        b.memory.event(&name, "i_killed", now, 1.0);
        b.event_at("i_killed", now, json!({"victim": name}));
        let catalog = b.pack.catalog.clone();
        let rules = &catalog.strife;
        if !rules.active(&catalog.calendar, now) || !rules.on_map(&catalog.links, b.map()) {
            return;
        }
        let mut states = [winner, loser].map(|i| self.bots[i].strife.take());
        let [won, lost] = &mut states;
        let fighter = |i: usize, state| {
            let b = &self.bots[i];
            Fighter {
                name: b.name(),
                level: b.level(),
                clan: b.int("clan"),
                state,
            }
        };
        rules.duel(
            &mut fighter(winner, won),
            &mut fighter(loser, lost),
            &catalog.calendar,
            now,
        );
        let [won, lost] = states;
        self.bots[winner].strife = won;
        self.bots[loser].strife = lost;
        self.bots[winner].strife_milestones(now);
    }
}

/// Rank points of `n` aliens, whole when they are.
fn points_value(each: f64, n: i64) -> Value {
    let v = each * n as f64;
    if v.fract() == 0.0 {
        json!(v as i64)
    } else {
        json!(v)
    }
}

impl Bot {
    pub(crate) fn jump_sec(&mut self) -> f64 {
        JUMP_SEC * self.r.uniform(0.7, 1.3) * 320.0 / self.value().speed.max(200.0)
    }

    /// On another map: where exactly is not known until a ship appears.
    pub(crate) fn arrive(&mut self, map: i64, now: f64) {
        let old = self.map();
        self.k["map"] = json!(map);
        self.k["x"] = json!(0);
        self.k["y"] = json!(0);
        self.arrival = Some((Some(old).filter(|m| roamed(*m)), now));
        self.seen(map);
    }

    /// A high level earns less on its company's first map.
    pub(crate) fn start_map_cut(&self, map: i64) -> f64 {
        let c = self.catalog();
        if c.links.map_class(map) != "X-1"
            || c.links.company(map) != Some(self.company())
            || !c.settings.switch("x1_cargo")
        {
            return 1.0;
        }
        let mut rows = list(&c.combat()["x1_reward"]).iter().rev();
        let row = rows.find(|r| self.level() as f64 >= number(&r[0]));
        row.map_or(1.0, |r| number(&r[1]))
    }

    fn box_reward(&mut self, uridium: f64) {
        self.reward(
            Some("box"),
            1.0,
            Gain {
                uridium,
                ..Gain::default()
            },
        );
        self.bonus_boxes(uridium / BOX_URIDIUM);
    }

    /// Without ammunition it lives on bonus boxes.
    fn collect_boxes(&mut self, dt: f64, speed: f64) {
        let tired = 1.0 - 0.35 * self.mood.get(Emotion::Fatigue);
        let k = dt / 3600.0 * speed * 0.5 * tired;
        let more = 1.0 + self.level() as f64 / 6.0;
        self.box_reward(BOX_URIDIUM_HOUR * more * k * self.start_map_cut(self.map()));
    }

    /// Its strength against a pilot; the technologies it uses are spent.
    pub(crate) fn fight_power(&mut self) -> f64 {
        let power = self.value().power.max(0.5) * self.extras_pvp_factor();
        power * self.technology_pvp_factor() * self.pvp_skill_factor()
    }

    /// EP and honor for a pilot's ship; less and less for the same one from the sixth time of the day.
    pub(crate) fn kill_reward(&mut self, victim: i64, ship: &str, now: f64) -> (f64, f64) {
        let catalog = self.pack.catalog.clone();
        let rule = &catalog.items["player_kill"];
        let day = today(now);
        if self.k["pvp_daily"]["day"] != day.as_str() {
            self.k["pvp_daily"] = json!({"day": day, "victim": {}});
        }
        let n = &mut self.k["pvp_daily"]["victim"][victim.to_string()];
        let times = n.as_i64().unwrap_or(0) + 1;
        *n = json!(times);
        let over = (times as f64 - number(&rule["push_threshold"])).max(0.0);
        let f = (1.0 - number(&rule["push_step"]) * over).max(0.0);
        let points = catalog.ship_points(ship).max(1);
        let rows = rule["destroy_rewards"].as_object().into_iter().flatten();
        let mut rows: Vec<(i64, &Value)> = rows
            .filter_map(|(k, v)| Some((k.parse().ok()?, v)))
            .collect();
        rows.sort_by_key(|r| r.0);
        let row = rows.iter().rev().find(|r| r.0 <= points).or(rows.first());
        let paid = |n: usize| row.map_or(0.0, |r| (number(&r.1[n]) * f).trunc());
        (paid(0), paid(1))
    }

    /// One more pilot in its statistics.
    pub(crate) fn pilot_destroyed(&mut self, ship: &str) {
        let points = self.catalog().ship_points(ship);
        self.count("player", 1);
        self.count("player_points", points);
    }

    /// The milestones its reputation reached pay at once.
    pub(crate) fn strife_milestones(&mut self, now: f64) {
        let catalog = self.pack.catalog.clone();
        if !catalog.strife.active(&catalog.calendar, now) {
            return;
        }
        for rows in catalog
            .strife
            .reached(&mut self.strife, &catalog.calendar, now)
        {
            self.give_rows(rows);
        }
    }

    /// Quests that ask for a pilot destroyed on this map.
    pub(crate) fn pilot_for_quest(&mut self) {
        self.advance_quest(QuestKind::Pilots, 1, None);
    }

    pub fn same_clan(&self, o: &Bot) -> bool {
        lo_save::truthy(&self.k["clan"]) && self.k["clan"] == o.k["clan"]
    }
}
