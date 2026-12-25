//! The events, the Battle Pass and the Season Pass (`bot/events.py`).

use crate::bot::{Bot, Gain};
use crate::catalog::{Catalog, Currency};
use crate::galaxy_gates::best_index;
use crate::gear::list;
use crate::number;
use chrono::Datelike;
use lo_core::pytime;
use lo_game::cargo::extra_count;
use lo_game::event_maps;
use lo_game::loot::roll;
use lo_save::truthy;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

const PASS_KEY: &str = "resource_battle-pass-key";
const PASS_PRICE: f64 = 200_000.0;
/// One quest of the pass in 45 minutes played.
const PASS_QUEST_SEC: f64 = 2700.0;
const SEASON_POINTS_PER_HOUR: f64 = 30.0;

/// The events of the moment, looked up once a minute.
#[derive(Default)]
pub(crate) struct OpenEvents {
    at: f64,
    sections: Vec<(String, Value)>,
    active: BTreeSet<String>,
}

/// `event_curcubitor_x5` -> `event_curcubitor`.
fn base(tip: &str) -> &str {
    match tip.rsplit_once('_') {
        Some((head, tail))
            if tail
                .strip_prefix('x')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) =>
        {
            head
        }
        _ => tip,
    }
}

impl Catalog {
    fn open_events(&self, now: f64) -> Arc<OpenEvents> {
        let mut on = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if now - on.at > 60.0 || now < on.at {
            *on = Arc::new(OpenEvents {
                at: now,
                sections: event_maps::specs(&self.calendar, now),
                active: self.calendar.active(now),
            });
        }
        on.clone()
    }

    /// Do the event's aliens and boxes appear on this map?
    fn covers(&self, section: &Value, map: i64) -> bool {
        let (class, name) = (self.links.map_class(map), self.links.name(map));
        let mut maps = list(&section["maps"]).iter();
        maps.any(|m| *m == class.as_str() || *m == name.as_str())
    }

    /// Does an open event bring its own aliens to this map?
    pub fn event_aliens(&self, map: i64, now: f64) -> bool {
        let on = self.open_events(now);
        let mut all = on.sections.iter();
        all.any(|(_, s)| truthy(&s["alien_spawns"]) && self.covers(s, map))
    }
}

impl Bot {
    /// The event aliens of a map it is strong enough for.
    pub fn event_types(&mut self, map: i64) -> Vec<String> {
        let v = self.value();
        let catalog = self.pack.catalog.clone();
        let on = catalog.open_events(self.now());
        let name = catalog.links.name(map);
        let number = name.rsplit('-').next().unwrap_or_default();
        let mut out = BTreeSet::new();
        for (_, s) in on.sections.iter().filter(|s| catalog.covers(&s.1, map)) {
            for u in list(&s["alien_spawns"]) {
                let raw = u["type"].as_str().unwrap_or_default();
                let tip = raw.replace("{x}", &format!("x{number}"));
                let known = catalog.alien(&tip).or_else(|| catalog.alien(raw));
                let Some(a) = known else { continue };
                if v.dps > 0.0 && a.ehp / v.dps < 120.0 && a.dps * a.ehp / v.dps < v.ehp * 0.6 {
                    out.insert(a.tip);
                }
            }
        }
        out.into_iter().collect()
    }

    /// What the open events add to an alien's loot.
    pub fn event_drop(&mut self, map: i64, tip: &str) {
        if !self.may("event") {
            return;
        }
        let catalog = self.pack.catalog.clone();
        let on = catalog.open_events(self.now());
        let of = |table: &Value| {
            let own = [tip, base(tip)].into_iter().map(|t| table[t].clone());
            own.into_iter().find(truthy).unwrap_or(Value::Null)
        };
        for (_, s) in on.sections.iter().filter(|s| catalog.covers(&s.1, map)) {
            for (loot, spec) in of(&s["drop"]).as_object().into_iter().flatten() {
                let n = extra_count(spec, 1.0, &mut self.r);
                if n > 0 {
                    self.give(loot, n);
                    self.count("event_drop", n);
                }
            }
            let chest = of(&s["box_drop"]);
            if chest.is_null() {
                continue;
            }
            // 0.8: it does not pick up all of them.
            let chance = chest["probability"].as_f64().unwrap_or(1.0) * 0.8;
            if self.r.random() < chance {
                for (loot, n) in roll(&chest, &Value::Null, &mut self.r) {
                    self.give(&loot, n);
                }
            }
        }
    }

    pub fn open_event_box(&mut self, spec: &Value) -> Vec<(String, i64)> {
        let got = roll(spec, &Value::Null, &mut self.r);
        for (loot, n) in &got {
            self.give(loot, *n);
        }
        self.count("event_box", 1);
        got
    }

    /// The events of its map while it hunts there without a ship. `pilots`: the bots on the map.
    pub fn join_events(&mut self, dt: f64, dps: f64, pilots: usize) {
        if !self.may("event") {
            return;
        }
        let map = self.map();
        let catalog = self.pack.catalog.clone();
        let on = catalog.open_events(self.now());
        let here: Vec<&Value> = on
            .sections
            .iter()
            .filter(|s| catalog.covers(&s.1, map))
            .map(|s| &s.1)
            .collect();
        if here.is_empty() {
            return;
        }
        let speed = self.speed();
        let crowd = (0.3 * pilots as f64).max(1.0);
        let kinds = self.event_types(map);
        for s in here {
            for u in list(&s["alien_spawns"]) {
                let raw = u["type"].as_str().unwrap_or_default();
                let head = raw.split('{').next().unwrap_or_default();
                let Some(tip) = kinds.iter().find(|t| *t == raw || t.starts_with(head)) else {
                    continue;
                };
                let Some(a) = catalog.alien(tip) else {
                    continue;
                };
                let there = u["count"].as_f64().unwrap_or(1.0) * dt / 60.0 / crowd;
                let ratio = there.min(dt * 0.25 * dps / a.ehp.max(1.0));
                let n = ratio.trunc() as i64 + i64::from(self.r.random() < ratio.fract());
                for _ in 0..n {
                    self.reward(Some("npc"), speed, Gain::of(&a.reward));
                    self.event_drop(map, tip);
                }
                if n > 0 {
                    self.count("event_npc", n);
                    self.aliens_destroyed(tip, n);
                }
            }
            for b in list(&s["boxes"]) {
                let every = &b["renew_sec"];
                let mean = if truthy(every) {
                    list(every).iter().map(number).sum::<f64>() / 2.0
                } else {
                    450.0
                };
                let there = b["count"].as_f64().unwrap_or(1.0);
                if self.r.random() < there * dt / mean / crowd {
                    self.open_event_box(b);
                }
            }
        }
    }

    // ------------------------------------------------------------ the Battle Pass
    /// Time played on the pass of the event: its quests, and what its keys buy.
    pub fn play_battle_pass(&mut self, dt: f64) {
        if !self.may("event") {
            return;
        }
        let catalog = self.pack.catalog.clone();
        let on = catalog.open_events(self.now());
        let passes = &catalog.tickets["battle_pass"]["passes"];
        let mut all = passes.as_object().into_iter().flatten();
        let Some((key, pass)) = all.find(|(k, _)| on.active.contains(*k)) else {
            return;
        };
        if self.k["pass"]["period"] != **key {
            self.k["pass"] = json!({"period": key, "done": 0, "purchased": false, "duration": 0.0, "exchange": {}});
        }
        let done = self.k["pass"]["done"].as_i64().unwrap_or(0);
        if self.k["pass"]["purchased"] != true
            && !truthy(&pass["keyless"])
            && self.level() >= 12
            && self.trait_of("ambition") > 0.6
            && self.uridium() as f64 > PASS_PRICE * (2.0 + self.trait_of("frugality"))
        {
            let price = PASS_PRICE * self.pack.rules.multiplier("shop_price", None);
            if self.pay(Currency::Uridium, price) {
                self.k["pass"]["purchased"] = json!(true);
                self.count("battle_pass", 1);
                self.stock_add(PASS_KEY, done);
            }
        }
        let rewards: Vec<&Value> = pass["rewards"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|r| r.1)
            .collect();
        let mut time = number(&self.k["pass"]["duration"]) + dt;
        let mut done = done as usize;
        while time >= PASS_QUEST_SEC && done < rewards.len() {
            time -= PASS_QUEST_SEC;
            let o = rewards[done];
            done += 1;
            for r in list(&o["reward"]) {
                self.give(r[0].as_str().unwrap_or_default(), number(&r[1]) as i64);
            }
            if self.k["pass"]["purchased"] == true {
                self.stock_add(PASS_KEY, o["key"].as_i64().unwrap_or(0));
            }
            self.count("pass_quest", 1);
        }
        self.k["pass"]["duration"] = json!(time);
        self.k["pass"]["done"] = json!(done);
        let own = &pass["key_exchange"];
        let table = if truthy(own) {
            own
        } else {
            &catalog.tickets["battle_pass"]["key_exchange"]
        };
        self.exchange_keys(table);
    }

    /// The best worth for each key, within the limits.
    fn exchange_keys(&mut self, table: &Value) {
        let catalog = self.pack.catalog.clone();
        let items = |r: &Value| -> Vec<(String, i64)> {
            let all = list(&r["listOfloot"]).iter();
            all.map(|l| {
                let loot = l["lootId"].as_str().unwrap_or_default();
                (loot.to_string(), number(&l["amount"]) as i64)
            })
            .collect()
        };
        loop {
            let keys = self.stock(PASS_KEY);
            if keys <= 0 {
                return;
            }
            let taken = |r: &Value| {
                let name = r["exchangeReward"].as_str().unwrap_or_default();
                self.k["pass"]["exchange"][name].as_i64().unwrap_or(0)
            };
            let open: Vec<&Value> = list(table)
                .iter()
                .filter(|r| {
                    r["cost"].as_i64().unwrap_or(0) <= keys
                        && taken(r) < r["limit"].as_i64().unwrap_or(99)
                })
                .collect();
            let best = best_index(&open, |r| {
                let all = items(r).into_iter();
                let worth: f64 = all.map(|(l, n)| catalog.loot_worth(&l, n as f64, 0)).sum();
                worth / number(&r["cost"]).max(1.0)
            });
            let Some(r) = best.map(|i| open[i]) else {
                return;
            };
            let name = r["exchangeReward"].as_str().unwrap_or_default();
            let n = taken(r) + 1;
            self.stock_add(PASS_KEY, -r["cost"].as_i64().unwrap_or(0));
            self.k["pass"]["exchange"][name] = json!(n);
            for (loot, n) in items(r) {
                self.give(&loot, n);
            }
            self.count("pass_exchange", 1);
        }
    }

    // ------------------------------------------------------------ the Season Pass
    /// Time played on the season's free track.
    pub fn play_season(&mut self, dt: f64) {
        if !self.may("event") {
            return;
        }
        let period = season_period(self.now());
        if self.k["season"]["period"] != period {
            self.k["season"] = json!({"period": period, "points": 0.0, "level": 0});
        }
        let catalog = self.pack.catalog.clone();
        let season = &catalog.tickets["season"];
        let costs = list(&season["point_cost"]);
        let rewards = list(&season["reward"]["free"]);
        let ambition = 0.7 + 0.6 * self.trait_of("ambition");
        let mut points =
            number(&self.k["season"]["points"]) + SEASON_POINTS_PER_HOUR * dt / 3600.0 * ambition;
        let mut level = self.k["season"]["level"].as_u64().unwrap_or(0) as usize;
        while let Some(cost) = costs.get(level + 1).map(number).filter(|c| points >= *c) {
            points -= cost;
            level += 1;
            if let Some(r) = rewards.iter().rfind(|r| r[0] == level) {
                self.give(r[1].as_str().unwrap_or_default(), number(&r[2]) as i64);
            }
            self.count("season_level", 1);
        }
        self.k["season"]["points"] = json!(points);
        self.k["season"]["level"] = json!(level);
    }
}

/// The quarter that starts in February, May, August or November.
fn season_period(now: f64) -> String {
    let Some(t) = pytime::localtime(now as i64) else {
        return String::new();
    };
    let (year, month) = (t.at.year(), t.at.month() as i32);
    if month >= 2 {
        format!("{year}-{:02}", (month - 2) / 3 * 3 + 2)
    } else {
        format!("{}-11", year - 1)
    }
}
