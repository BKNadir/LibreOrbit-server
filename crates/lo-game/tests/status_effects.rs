//! The status effects against OpenOrbit's `status_effects.py` (`tests/fixtures/status_effects.json`, written by
//! `tools/status_diff/gen_fixture.py`): the timed effects, the combined values, poison hits, expiry, removal and the
//! profile bonuses.

use lo_game::status_effects::Effects;
use serde_json::{Map, Value, json};
use std::path::Path;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn extra(pairs: &[(&str, Value)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

#[test]
fn same_as_openorbit() {
    let fx: Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("crates/lo-game/tests/fixtures/status_effects.json"))
            .expect("fixture"),
    )
    .expect("json");
    let now = 1000.0;
    let mut e = Effects::new();
    e.add("slow", 10.0, json!(0.3), Some("a"), now, Map::new());
    e.add("infection", 20.0, json!(1.0), Some("b"), now, Map::new());
    e.add("frozen", 5.0, json!(1.0), Some("c"), now, Map::new());
    e.add("hit", 10.0, json!(0.4), Some("h1"), now, Map::new());
    e.add("hit", 10.0, json!(0.7), Some("h2"), now, Map::new());
    e.add(
        "shield_damage_taken",
        10.0,
        json!(1.5),
        Some("x"),
        now,
        Map::new(),
    );
    e.add(
        "shield_damage_taken",
        10.0,
        json!(2.0),
        Some("y"),
        now,
        Map::new(),
    );
    e.add(
        "damage_bonus",
        10.0,
        json!(0.05),
        Some("d1"),
        now,
        Map::new(),
    );
    e.add(
        "damage_bonus",
        10.0,
        json!(0.1),
        Some("d2"),
        now,
        Map::new(),
    );
    e.add(
        "speed_limit",
        10.0,
        json!(120.0),
        Some("l1"),
        now,
        Map::new(),
    );
    e.add(
        "speed_limit",
        10.0,
        json!(200.0),
        Some("l2"),
        now,
        Map::new(),
    );
    e.add(
        "skill",
        10.0,
        json!({"mirror": 1, "mods": {"laser": 0.1, "max_speed": 100}}),
        Some("s1"),
        now,
        Map::new(),
    );
    e.add(
        "skill",
        10.0,
        json!({"mods": {"laser": 0.05, "rocket": 0.02}}),
        Some("s2"),
        now,
        Map::new(),
    );
    e.add("speed_up", 10.0, json!(1800.0), Some("u"), now, Map::new());
    e.add("weakness", 10.0, json!(0.1), Some("w"), now, Map::new());
    e.add(
        "poison",
        20.0,
        json!(5),
        None,
        now,
        extra(&[
            ("increase", json!(2)),
            ("max_count", json!(9)),
            ("next", json!(now)),
            ("remaining", json!(8)),
        ]),
    );
    e.add("immune_until", 10.0, json!(1.0), Some("i"), now, Map::new());
    let at = 1001.0;
    let q = &fx["queries"];
    assert!(close(e.slow(at), q["slow"].as_f64().unwrap()), "slow");
    assert_eq!(e.frozen(at), q["frozen"].as_bool().unwrap(), "frozen");
    assert!(
        close(e.accuracy_loss(at), q["accuracy"].as_f64().unwrap()),
        "accuracy"
    );
    assert!(
        close(e.shield_damage(at), q["shield"].as_f64().unwrap()),
        "shield"
    );
    assert!(
        close(e.damage_bonus(at), q["bonus"].as_f64().unwrap()),
        "bonus"
    );
    assert_eq!(e.invulnerable(at), q["immune"].as_bool().unwrap(), "immune");
    assert_eq!(e.speed_cap(at), q["cap"].as_f64(), "cap");
    assert_eq!(e.ability("mirror", at), Some(q["mirror"].clone()), "mirror");
    assert_eq!(e.ability("nope", at), None, "nope");
    assert!(
        close(e.speed_factor(at), q["factor"].as_f64().unwrap()),
        "factor"
    );
    assert_eq!(
        e.get("skill", at).len() as i64,
        q["skills"].as_i64().unwrap(),
        "skills"
    );
    let mods = e.mods(at);
    let want = q["mods"].as_object().unwrap();
    assert_eq!(mods.len(), want.len(), "mods keys");
    for (k, v) in want {
        assert!(
            close(
                mods.get(k).and_then(Value::as_f64).unwrap_or(f64::NAN),
                v.as_f64().unwrap()
            ),
            "mods {k}"
        );
    }
    let poison: Vec<Vec<f64>> = fx["poison"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hits| {
            hits.as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect()
        })
        .collect();
    let times = [now, now + 0.5, now + 1.0, now + 2.0];
    for (i, t) in times.iter().enumerate() {
        let got = e.poison_due(*t);
        assert_eq!(got.len(), poison[i].len(), "poison len {i}");
        for (a, b) in got.iter().zip(&poison[i]) {
            assert!(close(*a, *b), "poison {i}");
        }
    }
    let expired: Vec<String> = e.expired(now + 6.0).into_iter().collect();
    let want: Vec<String> = fx["expired"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    assert_eq!(expired, want, "expired");
    e.remove(Some("hit"), None);
    assert!(close(
        e.accuracy_loss(at),
        fx["after_kind"]["accuracy"].as_f64().unwrap()
    ));
    e.remove(None, Some("a"));
    assert!(close(
        e.slow(at),
        fx["after_source"]["slow"].as_f64().unwrap()
    ));
    assert!(close(
        e.speed_factor(at),
        fx["after_source"]["factor"].as_f64().unwrap()
    ));
    // Aurum cannon: held in place without being frozen
    let mut held = Effects::new();
    held.add("immobile", 3.0, json!(1.0), Some("aurum"), now, Map::new());
    let want = &fx["held"];
    assert_eq!(json!(held.frozen(at)), want["frozen"]);
    assert_eq!(json!(held.immobile(at)), want["immobile"]);
    assert_eq!(json!(held.speed_factor(at)), want["factor"]);
    assert_eq!(Value::Object(held.mods(at)), want["mods"]);
    assert_eq!(json!(held.speed_factor(now + 4.0)), want["later"]);
}
