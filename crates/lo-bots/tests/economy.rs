//! What the bots do with their money and their loot, against OpenOrbit's (`tests/data/economy.json`, written by
//! `tools/bots_diff/gen_economy.py`): forty-eight drawn pilots shop, refine, open boxes and hunt with the same seeds.

mod common;

use common::{World, check, num};
use lo_bots::bot::{Bot, Gain};
use lo_bots::shopping::Candidate;
use serde_json::{Value, json};

fn int(v: &Value) -> i64 {
    num(v) as i64
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn offer(c: &Candidate) -> Value {
    json!([c.gain, c.currency.code(), c.price, c.loot])
}

fn step(b: &mut Bot, op: &str, a: &Value) -> Value {
    let now = b.now();
    match op {
        "resupply" => b.resupply(),
        "skylab" => b.invest_skylab(now),
        "looks" => {
            b.buy_looks(now);
            return json!([b.look(), b.title(), b.drone_level(), b.drone_ids()]);
        }
        "pet" => return json!([b.buy_pet(), b.pet_design()]),
        "tech" => b.make_technologies(),
        "launcher" => b.resupply_launcher(),
        "slugs" => {
            b.resupply_particles();
            return json!([b.pick_slug(), b.breaker_defense("aurum"), b.lens_defense()]);
        }
        "skills" => b.invest_skills(),
        "upgrades" => b.invest_upgrades(),
        "forge" => return json!(b.forge()),
        "assembly" => return json!(b.use_assembly()),
        "shop" => {
            let c = b.choose_purchase().now;
            let said = json!(c.as_ref().map(offer));
            if let Some(c) = c {
                b.shop(c);
            }
            return said;
        }
        "choose" => {
            let c = b.choose_purchase();
            let held = b.held_uridium();
            let all: Vec<Value> = b.shop_candidates().iter().map(offer).collect();
            return json!([c.now.as_ref().map(offer), c.saving, held, all]);
        }
        "sell" => return json!(b.sell_cargo()),
        "cargo" => {
            let ores: Vec<(i64, i64)> = a[0]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| (int(&o[0]), int(&o[1])))
                .collect();
            let mut taken = b.add_cargo(&ores, a[1] == true);
            taken.sort_unstable();
            return json!([taken, b.cargo_fill()]);
        }
        "box" => {
            return if b.can_open(text(a)) {
                json!(b.open_box(text(a)))
            } else {
                json!(false)
            };
        }
        "extra" => b.extra_loot(text(&a[0]), num(&a[1])),
        "hunt" => {
            let p = b.hunt_plan(num(&a[0]));
            let enough = b.consume(num(&a[0]) * num(&a[1]), &p);
            return json!([
                p.laser,
                p.rocket,
                p.launcher,
                p.dps,
                p.laser_dps,
                p.aim,
                enough
            ]);
        }
        "boxes" => b.bonus_boxes(num(a)),
        "item" => b.give(text(&a[0]), int(&a[1])),
        "role" => {
            let ship = b.best_for(text(a));
            let best = b.best_ship(true);
            let flies = b.fly(ship.as_deref().unwrap_or_default());
            return json!([b.role(), ship, best, flies]);
        }
        "jump" => {
            b.k["map"] = a[0].clone();
            return json!(b.jump_cpu(int(&a[1])));
        }
        "echo" => return json!(b.echo_chest(int(a))),
        "use" => return json!(b.use_extra(text(a))),
        "pvp" => {
            return json!([
                b.technology_pvp_factor(),
                b.extras_pvp_factor(),
                b.mine_cooldown_factor(),
                b.cloak(),
                b.pick_laser(0.0, true),
                b.pick_mine()
            ]);
        }
        "money" => {
            b.k["credits"] = a[0].clone();
            b.k["uridium"] = a[1].clone();
        }
        "level" => {
            b.earn(Gain {
                ep: num(a),
                ..Gain::default()
            });
        }
        "answers" => {
            let worth = b.catalog().loot_worth(text(a), 1.0, 0);
            return json!([
                b.extra_slots(),
                b.repair_level(),
                b.repair_sec(),
                worth,
                b.hourly_ammo(),
                b.rocket_cooldown(),
                b.ship_worth(b.ship(), true)
            ]);
        }
        _ => {}
    }
    Value::Null
}

/// The credits, the uridium, the power, the stock, the cargo and the last event; the whole record in a `--full` fixture.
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
        b.value().power,
        total(&b.k["stock"]),
        total(&b.k["cargo"]),
        last
    ])
}

#[test]
fn pilots_spend_like_openorbits() {
    let file = std::env::var("BOTS_ECONOMY")
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok());
    let file = file.unwrap_or_else(|| include_str!("data/economy.json").to_string());
    let expected: Value = serde_json::from_str(&file).unwrap();
    let world = World::load();
    for (n, p) in expected["pilots"].as_array().unwrap().iter().enumerate() {
        let (mut b, clock) = world.pilot(p);
        for (i, s) in p["steps"].as_array().unwrap().iter().enumerate() {
            let (op, a) = (text(&s[0]), &s[1]);
            let at = format!("pilot {n}, step {i} ({op} {a})");
            clock.set(num(&s[2]));
            let said = step(&mut b, op, a);
            check(&said, &s[3], &at);
            let state = digest(&mut b, s[4].is_object());
            check(&state, &s[4], &at);
        }
        check(b.save(), &p["end"], &format!("pilot {n}, record"));
    }
}
