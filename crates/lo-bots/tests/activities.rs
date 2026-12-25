//! What the bots do besides hunting, against OpenOrbit's (`tests/data/activities.json`, written by `tools/bots_diff/gen_activities.py`):
//! forty-eight drawn pilots play gates and modes, join the events, trade Palladium and advance their quests with the same seeds.

mod common;

use common::{World, check, num};
use lo_bots::bot::Bot;
use lo_bots::quests::{Objective, QuestKind};
use serde_json::{Value, json};

fn int(v: &Value) -> i64 {
    num(v) as i64
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn kind(n: &Value) -> QuestKind {
    match int(n) {
        6 => QuestKind::Aliens,
        28 => QuestKind::Pilots,
        34 => QuestKind::Visit,
        62 => QuestKind::Home,
        _ => QuestKind::Collect,
    }
}

fn step(b: &mut Bot, op: &str, a: &Value, elapse: &dyn Fn(f64)) -> Value {
    let now = b.now();
    let catalog = b.pack.catalog.clone();
    match op {
        "mode" => {
            let best = b.best_mode(now).map(|i| &catalog.modes[i].uid);
            let Some(m) = catalog.modes.iter().find(|m| *a == m.uid) else {
                return json!(best);
            };
            if !b.enter_mode(m, now) {
                return json!(best);
            }
            let run = b.run_mode(m);
            elapse(run.duration);
            b.settle_mode(m, &run);
            return json!([best, run.reached, run.total, run.duration]);
        }
        "spin" => return json!(b.spin_gate(text(&a[0]), int(&a[1]))),
        "generator" => {
            let gate = b.target_gate();
            return json!([gate, b.use_generator()]);
        }
        "gate" => {
            let ready = b.ready_gate();
            let Some(gate) = a.as_str() else {
                return json!([ready]);
            };
            let (won, sec) = b.run_gate(gate);
            b.use_gate(gate);
            b.gate_reward(gate);
            b.gate_time(gate, sec);
            return json!([ready, won, sec]);
        }
        "pass" => b.play_battle_pass(num(a)),
        "season" => b.play_season(num(a)),
        "events" => {
            b.join_events(num(&a[0]), num(&a[1]), int(&a[2]) as usize);
            return json!(b.event_types(b.map()));
        }
        "drop" => b.event_drop(b.map(), text(a)),
        "passive" => {
            b.use_dispatch(now);
            b.use_galaxy_trek(now);
        }
        "palladium" => {
            b.collect_palladium(num(a));
            return json!([
                b.wants_palladium(),
                b.collects_palladium(),
                b.palladium_pull(),
                b.palladium(),
                b.palladium_worth(),
                b.palladium_trade_due()
            ]);
        }
        "trade" => return json!(b.trade_palladium()),
        "blacklight" => {
            let v = b.judge_raid(int(a) as usize);
            let entry = catalog.links.level_required(
                b.black_light_map(),
                Some(b.company()),
                &catalog.settings,
            );
            return json!([
                b.black_light_factor(),
                b.can_raid(),
                v.targets,
                v.deaths_per_hour,
                entry
            ]);
        }
        "quest" => {
            let open = b.open_quests();
            if !a.is_null() {
                b.k["quest"] = json!({"id": a, "conditions": {}});
            }
            let next = |o: Objective| json!([o.condition, o.maps]);
            return json!([open, b.next_objective().map(next)]);
        }
        "advance" => {
            b.next_objective();
            if a.is_null() {
                return Value::Null;
            }
            return json!(b.advance_quest(kind(&a[1]), int(&a[2]), a[3].as_str()));
        }
        "visit" => return json!(b.advance_quest(QuestKind::Visit, 1, None)),
        _ => {}
    }
    Value::Null
}

/// The credits, the uridium, the EP, the stock, the cargo and the last event; the whole record in a `--full` fixture.
fn digest(b: &mut Bot, full: bool) -> Value {
    if full {
        return b.save().clone();
    }
    let total = |v: &Value| {
        v.as_object()
            .map_or(0.0, |o| o.values().map(num).sum::<f64>())
    };
    let last = b.events.last().map_or(json!([]), |e| json!([e]));
    json!([
        b.credits(),
        b.uridium(),
        b.k["ep"],
        total(&b.k["stock"]),
        total(&b.k["cargo"]),
        last
    ])
}

#[test]
fn pilots_play_like_openorbits() {
    // SAFETY: the only test of this binary, before anything reads the time zone.
    unsafe { std::env::set_var("TZ", "Europe/Paris") };
    let file = std::env::var("BOTS_ACTIVITIES")
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok());
    let file = file.unwrap_or_else(|| include_str!("data/activities.json").to_string());
    let expected: Value = serde_json::from_str(&file).unwrap();
    let world = World::load();
    let mut now = num(&expected["start"]);
    for (n, p) in expected["pilots"].as_array().unwrap().iter().enumerate() {
        let (mut b, clock) = world.pilot(p);
        for (i, s) in p["steps"].as_array().unwrap().iter().enumerate() {
            let (op, a) = (text(&s[0]), &s[1]);
            let at = format!("pilot {n}, step {i} ({op} {a})");
            if op == "wait" {
                now = num(&s[2]);
            } else if op == "map" || op == "advance" && !a.is_null() || op == "palladium" {
                // The map comes with the step.
                b.k["map"] = if op == "map" { a.clone() } else { s[5].clone() };
            }
            clock.set(now);
            let said = step(&mut b, op, a, &|sec| clock.set(now + sec));
            check(&said, &s[3], &at);
            now = num(&s[2]);
            clock.set(now);
            let state = digest(&mut b, s[4].is_object());
            check(&state, &s[4], &at);
        }
        check(b.save(), &p["end"], &format!("pilot {n}, record"));
    }
}
