//! The bots' records and play styles against OpenOrbit's (`tests/data/state.json`, written by `tools/bots_diff/gen_state.py`): forty-five pilots
//! taken through drawn sessions, practice, rewards, events and deaths, with everything they answer after each step.

mod common;

use common::{World, check, num};
use lo_bots::bot::{Bot, Gain};
use lo_bots::catalog::Currency;
use serde_json::{Value, json};

fn answers(b: &mut Bot, asked: &Value) -> Value {
    let now = b.now();
    let v = b.value();
    let map = asked["map"].as_i64().unwrap();
    let goal = asked["goal"].as_str().unwrap();
    let item = asked["item"].as_str().unwrap();
    let mut out = json!({"value": [v.dps, v.hp, v.shield, v.ehp, v.power], "map": map, "bias": b.map_bias(map, now), "fill": asked["fill"],
                         "goal": goal, "item": item});
    out["sells"] = json!(b.wants_to_sell(num(&asked["fill"])));
    out["online"] = json!(b.online_factor(now));
    out["trip"] = json!(b.trip_items(15));
    out["cap"] = json!(b.cap_session(now, now + 9000.0));
    out["quiet"] = json!(b.quiet());
    out["avoided"] = json!(b.avoids(map, now));
    let (hours, share) = b.shop_horizon();
    let (credits, uridium) = b.reserve();
    out["many"] = json!([
        b.combat_efficiency(),
        b.cargo_care(),
        b.box_factor(),
        b.death_factor(),
        b.pvp_skill_factor(),
        b.flee_shift(),
        b.thrift(),
        b.impulse_chance(),
        hours,
        share,
        b.sell_shift(),
        b.goal_factor(goal),
        b.session_factor(),
        b.commit_factor(),
        credits,
        uridium,
        b.misjudge(item),
        b.interest("auction"),
        b.interest("skylab"),
        b.interest("other"),
        b.gadget_level(),
        b.sell_gap(),
        b.rest_minutes(),
        b.daily_left(now),
        b.repair_urge(),
        b.combat_distance(600.0),
        b.shield_share(),
        b.clan_savings(),
    ]);
    out
}

fn step(b: &mut Bot, op: &str, a: &Value) {
    let now = b.now();
    match op {
        "login" => {
            b.on_login(now);
            b.online = true;
            b.session_end = now + 7200.0;
        }
        "logout" => {
            b.on_logout(now);
            b.online = false;
        }
        "earn" => {
            let g = Gain {
                ep: num(&a[0]),
                credits: num(&a[1]),
                uridium: num(&a[2]),
                honor: num(&a[3]),
            };
            assert_eq!(json!(b.earn(g)), a[4], "earn");
        }
        "reward" => {
            let g = Gain {
                ep: num(&a[2]),
                credits: num(&a[3]),
                uridium: num(&a[4]),
                honor: num(&a[5]),
            };
            assert_eq!(
                json!(b.reward(a[0].as_str(), num(&a[1]), g)),
                a[6],
                "reward"
            );
        }
        "event" => b.event(a[0].as_str().unwrap(), a[1].clone()),
        "pay" => {
            let c = if a[0] == "C" {
                Currency::Credits
            } else {
                Currency::Uridium
            };
            assert_eq!(json!(b.pay(c, num(&a[1]))), a[2], "pay");
        }
        "topup" => b.topup(now, a.as_f64()),
        "booster" => {
            b.k["booster"] = a.clone();
            b.loadout_changed();
        }
        "map" => b.k["map"] = a.clone(),
        _ => {}
    }
}

#[test]
fn pilots_live_like_openorbits() {
    // SAFETY: this binary has one test and nothing has read the time zone yet.
    unsafe { std::env::set_var("TZ", "Europe/Paris") };
    let expected: Value = serde_json::from_str(include_str!("data/state.json")).unwrap();
    let world = World::load();
    for (n, p) in expected["pilots"].as_array().unwrap().iter().enumerate() {
        let (mut b, clock) = world.pilot(p);
        for (i, s) in p["steps"].as_array().unwrap().iter().enumerate() {
            let (op, a) = (s[0].as_str().unwrap(), &s[1]);
            let at = format!("pilot {n}, step {i} ({op} {a})");
            if op == "practice" {
                // The time passes after the practice.
                b.practice(a[0].as_str().unwrap(), num(&a[1]));
                b.count("duration_sec", num(&a[1]));
            }
            clock.set(num(&s[2]));
            step(&mut b, op, a);
            let said = answers(&mut b, &s[3]);
            check(&said, &s[3], &at);
            let last = b.events.last().map_or(json!([]), |e| json!([e]));
            let state = json!([
                b.session_end,
                b.next_decision,
                b.k["intent"],
                b.clan_income,
                b.events.len(),
                last
            ]);
            check(&state, &s[4], &at);
        }
        check(b.save(), &p["end"], &format!("pilot {n}, record"));
    }
}
