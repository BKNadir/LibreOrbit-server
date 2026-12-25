//! Whole packs of bots against OpenOrbit's manager (`tests/data/crowd.json`, written by `tools/bots_diff/gen_crowd.py`): sessions, decisions,
//! goals, hunting without a ship, encounters, team matches, raids, the jumpstart and the catch-up, with the same seeds.

mod common;

use common::{World, check, num};
use lo_bots::crowd::{Crowd, Society};
use lo_core::pyrandom::Random;
use serde_json::{Value, json};

/// Groups and clans as small as the generator's.
#[derive(Default)]
struct Friends {
    groups: Vec<Vec<i64>>,
}

impl Society for Friends {
    fn group(&self, uid: i64) -> Option<Vec<i64>> {
        self.groups.iter().find(|g| g.contains(&uid)).cloned()
    }

    fn gather(&mut self, _leader: i64, members: &[i64]) {
        members.iter().for_each(|m| self.leave_group(*m));
        self.groups.push(members.to_vec());
    }

    fn leave_group(&mut self, uid: i64) {
        self.groups.iter_mut().for_each(|g| g.retain(|m| *m != uid));
    }

    fn relation(&self, clan: i64, other: i64) -> i64 {
        match (clan.min(other), clan.max(other)) {
            (1, 2) => 3,
            (1, 3) => 1,
            (2, 3) => 2,
            _ => 0,
        }
    }
}

fn digest(crowd: &mut Crowd, i: usize, full: bool) -> Value {
    let now = crowd.now;
    let b = &mut crowd.bots[i];
    if full {
        let mut out = b.save().clone();
        // What tells where a difference comes from.
        out["_events"] = json!(b.events[b.events.len().saturating_sub(6)..]);
        out["_random"] = json!(b.r.clone().random());
        out["_goal"] = json!(b.goal.map(|g| g.name()));
        return out;
    }
    let stock = b.k["stock"].as_object().unwrap();
    let stock: f64 = stock.values().map(num).sum();
    json!([
        i64::from(b.online),
        b.map(),
        b.level(),
        b.k["ep"],
        b.credits(),
        b.uridium(),
        b.k["honor"],
        b.goal.map(|g| g.name()),
        b.en_route.len(),
        (b.dead_until - now).max(0.0).round_ties_even(),
        stock,
    ])
}

fn compare(crowd: &mut Crowd, row: &Value, at: &str) {
    for (i, expected) in row[1].as_array().unwrap().iter().enumerate() {
        let own = digest(crowd, i, expected.is_object());
        if expected.is_object() && own["_random"] != expected["_random"] {
            for (who, e) in [("rust", &own), ("python", expected)] {
                eprintln!("{who}: {} {}", e["_goal"], e["_events"]);
            }
        }
        check(&own, expected, &format!("{at}, bot {i}"));
    }
}

#[test]
fn packs_live_like_openorbits() {
    // SAFETY: the only test of this binary, before anything reads the time zone.
    unsafe { std::env::set_var("TZ", "Europe/Paris") };
    let file = std::env::var("BOTS_CROWD")
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok());
    let file = file.unwrap_or_else(|| include_str!("data/crowd.json").to_string());
    let expected: Value = serde_json::from_str(&file).unwrap();
    for pack in expected.as_array().unwrap() {
        // Another catalog each time: it remembers the maps it judged.
        let world = World::load();
        let name = pack["name"].as_str().unwrap();
        let mut now = num(&pack["start"]);
        let mut crowd = Crowd::load(
            world.catalog.clone(),
            &pack["package"],
            &pack["saved"],
            Box::new(Friends::default()),
            Random::from_str_seed("crowd"),
            now,
        );
        let mut rows = pack["rows"].as_array().unwrap().iter().peekable();
        compare(&mut crowd, rows.next().unwrap(), &format!("{name}, start"));
        for (n, dt) in pack["steps"].as_array().unwrap().iter().enumerate() {
            now += num(dt);
            crowd.tick(now);
            if rows.peek().is_some_and(|r| num(&r[0]) <= now) {
                let row = rows.next().unwrap();
                compare(&mut crowd, row, &format!("{name}, tick {n}"));
            }
        }
        for (i, end) in pack["end"].as_array().unwrap().iter().enumerate() {
            check(crowd.bots[i].save(), end, &format!("{name}, record {i}"));
        }
    }
}
