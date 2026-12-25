//! The bots' catalog against OpenOrbit's (`tests/data/catalog.json`, written by `tools/bots_diff/gen_catalog.py`): the worth of drawn
//! equipments and of every map, the prices, the routes, the ores.

use lo_bots::catalog::{Catalog, Currency};
use lo_core::Layout;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::event_calendar::EventCalendar;
use lo_game::map_links::MapLinks;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, LazyLock};

static EXPECTED: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("data/catalog.json")).unwrap());

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    let layout = Layout::at(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let data = GameData::new(layout.data.clone(), None);
    let links = Arc::new(MapLinks::load(&data).unwrap());
    let settings = Arc::new(Settings::unbound());
    let calendar = Arc::new(EventCalendar::load(&data, settings.clone()).unwrap());
    Catalog::load(&layout, &data, links, settings, calendar).unwrap()
});

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap()
}

fn near(a: f64, b: &Value, at: &str) {
    let b = num(b);
    assert!(
        (a - b).abs() <= 1e-9 * b.abs().max(1.0),
        "{at}: rust {a}, python {b}"
    );
}

fn price(p: Option<(Currency, f64)>) -> Value {
    p.map_or(Value::Null, |(c, n)| {
        json!([if c == Currency::Credits { "C" } else { "U" }, n])
    })
}

/// 2 and 2.0 are the same.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        _ => a == b,
    }
}

#[test]
fn the_worth_of_equipments() {
    let c = &*CATALOG;
    let drones = c.items["drones"].as_object().unwrap();
    let mut names: Vec<&String> = drones.keys().collect();
    names.sort();
    for (i, x) in list(&EXPECTED["gears"]).iter().enumerate() {
        let g = &x[0];
        let v = c.values(g, num(&x[1]));
        let floats = [v.dps, v.hp, v.shield, v.absorb, v.ehp, v.speed, v.power];
        for (k, a) in floats.into_iter().enumerate() {
            near(a, &x[2][k], &format!("gear {i}, value {k}"));
        }
        let counts = [v.lasers, v.laser_slots, v.generators, v.generator_slots];
        for (k, a) in counts.into_iter().enumerate() {
            assert_eq!(a, x[2][7 + k], "gear {i}, count {k}");
        }
        assert_eq!(c.cargo_capacity(g), x[3], "gear {i}");
        let mut fixed = g["drone"].clone();
        c.fix_drones(&mut fixed);
        assert_eq!(fixed.to_string(), x[4].to_string(), "gear {i}");
        let ask = names.iter().flat_map(|l| [(l, 1), (l, 2)]);
        for ((l, n), b) in ask.zip(list(&x[5])) {
            assert_eq!(c.drone_room(&g["drone"], l, n), *b, "gear {i}: {n} {l}");
        }
    }
}

#[test]
fn the_shop() {
    let c = &*CATALOG;
    let all = EXPECTED["prices"].as_object().unwrap();
    assert_eq!(c.sold().count(), all.len());
    for (loot, p) in all {
        assert!(same(&price(c.price(loot, 0)), p), "{loot}");
    }
    for x in list(&EXPECTED["drones"]) {
        let ours = price(c.price(x[0].as_str().unwrap(), int(&x[1])));
        assert!(same(&ours, &x[2]), "{x}: {ours}");
    }
    let ours = [
        c.ships(),
        c.lasers(),
        c.shield_generators(),
        c.speed_generators(),
    ];
    for (a, b) in ours.iter().zip(list(&EXPECTED["sold"])) {
        let a: Vec<&str> = a.iter().map(|x| x.0).collect();
        assert_eq!(json!(a), *b);
    }
}

#[test]
fn the_maps() {
    let c = &*CATALOG;
    // the answers are shared by ships of the same strength: the same questions in the same order
    for x in list(&EXPECTED["maps"]) {
        let q = &x[0];
        let v = c.evaluate_map(int(&q[0]), num(&q[1]), num(&q[2]), num(&q[3]));
        for (a, b) in v.per_hour.iter().zip(list(&x[1])) {
            near(*a, b, &format!("{q}"));
        }
        near(v.deaths_per_hour, &x[2], &format!("{q}, deaths"));
        assert_eq!(json!(v.targets), x[3], "{q}");
        near(v.difficulty, &x[4], &format!("{q}, difficulty"));
        assert_eq!(v.kills.len(), list(&x[5]).len(), "{q}");
        for (a, b) in v.kills.iter().zip(list(&x[5])) {
            assert_eq!(a.0, b[0], "{q}");
            near(a.1, &b[1], &format!("{q}, kills"));
        }
    }
    for x in list(&EXPECTED["links"]) {
        let (m, f) = (int(&x[0]), int(&x[1]));
        assert_eq!(json!(c.neighbors(m, f)), x[2], "{m} for {f}");
        assert_eq!(c.pvp_map(m, f), x[3], "{m} for {f}");
        let enter: Vec<bool> = (1..22).map(|l| c.can_enter(m, f, l)).collect();
        assert_eq!(json!(enter), x[4], "{m} for {f}");
    }
    for x in list(&EXPECTED["routes"]) {
        let ours = c.route(int(&x[0]), int(&x[1]), int(&x[2]), int(&x[3]));
        assert_eq!(json!(ours), x[4], "{x}");
    }
}

#[test]
fn ores_and_levels() {
    let c = &*CATALOG;
    for x in list(&EXPECTED["ores"]) {
        let ours = c.ore_prices(int(&x[0]), num(&x[1]));
        let theirs = x[2].as_object().unwrap();
        assert_eq!(ours.len(), theirs.len());
        for (t, p) in theirs {
            assert_eq!(ours[&t.parse().unwrap()], *p, "ore {t} at {}", x[0]);
        }
    }
    for x in list(&EXPECTED["cargo"]) {
        let ours = c.alien_cargo(x[0].as_str().unwrap(), int(&x[1]), x[2].as_i64());
        assert_eq!(json!(ours), x[3], "{x}");
    }
    for x in list(&EXPECTED["levels"]) {
        assert_eq!(c.level_for(num(&x[0])), x[1], "{x}");
    }
}
