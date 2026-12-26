//! Particle weapons and Singularity Drive against OpenOrbit's `particle.py`
//! (`tests/fixtures/particle.json`, written by `tools/particle_diff/gen_fixture.py`): the rolls, the instances, the
//! sub-attributes, the hangar tooltip, the Restabilize rows and rerolls, recycling and the LockAttribute window.

use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::items::ItemData;
use lo_game::particle::Particle;
use lo_game::ship_module::ShipModules;
use lo_save::Profile;
use serde_json::{Value, json};
use std::path::Path;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn pairs(attrs: &[(String, f64)]) -> Value {
    Value::Array(attrs.iter().map(|(a, v)| json!([a, v])).collect())
}

fn attrs_value(attrs: &[(String, f64)]) -> Value {
    Value::Object(attrs.iter().map(|(a, v)| (a.clone(), json!(v))).collect())
}

#[test]
fn same_as_openorbit() {
    let data = GameData::new(root().join("data"), None);
    let particle = Particle::load(&data).expect("particle");
    let items = ItemData::load(&data).expect("items");
    let modules = ShipModules::load(&data).expect("modules");
    let settings = Settings::unbound();
    let fx: Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("crates/lo-game/tests/fixtures/particle.json"))
            .expect("fixture"),
    )
    .expect("json");
    for c in fx["roll"].as_array().unwrap() {
        let loot = c["loot"].as_str().unwrap();
        let n = c["n"].as_i64().unwrap();
        let mut rng = Random::new(n);
        assert_eq!(
            pairs(&particle.roll(loot, &mut rng, None)),
            c["result"],
            "roll {loot}"
        );
    }
    for c in fx["rerolls"].as_array().unwrap() {
        let loot = c["loot"].as_str().unwrap();
        assert_eq!(
            particle.tier(loot),
            c["tier"].as_i64().unwrap(),
            "tier {loot}"
        );
        assert_eq!(
            particle.rerolls(loot),
            c["rerolls"].as_i64().unwrap(),
            "rerolls {loot}"
        );
    }
    let mut p = Profile::from_value("test.json", fx["start"].clone());
    let cannon = fx["created"]["cannon"].as_i64().unwrap();
    let ul = fx["created"]["ul"].as_i64().unwrap();
    let breaker = 9003;
    for (n, (name, loot, star)) in [
        ("cannon", "equipment_weapon_cannon_c-helios", 3),
        ("ul", "equipment_weapon_cannon_ul-helios-diminisher", 0),
        ("breaker", "equipment_cannon_shield_mr-c03", 0),
    ]
    .into_iter()
    .enumerate()
    {
        let iid = particle.create(&mut p, loot, &mut Random::new(5 + n as i64), star);
        assert_eq!(iid, fx["created"][name].as_i64().unwrap(), "created {name}");
    }
    let drive = 9001;
    let lens = 9002;
    fn check(name: &str, got: Value, want: &Value, label: &str) {
        assert_eq!(&got, want, "{name}: {label}");
    }
    // the steps in the fixture's order (the seeds are the fixture's counters)
    let results = fx["results"].as_array().unwrap();
    let mut at = 0;
    let mut step = |op: &str| {
        let r = &results[at];
        assert_eq!(
            r["op"].as_str().unwrap(),
            op,
            "step order at {label}",
            label = at
        );
        at += 1;
        r.clone()
    };
    particle.ensure(&mut p, drive, &mut Random::new(8));
    check(
        "ensure",
        json!(particle.state(&p, drive)),
        &step("ensure")["state"],
        "drive",
    );
    particle.ensure(&mut p, lens, &mut Random::new(9));
    check(
        "ensure",
        json!(particle.state(&p, lens)),
        &step("ensure")["state"],
        "lens",
    );
    check(
        "modifiers",
        json!(particle.modifiers_str(&mut p, cannon, &mut Random::new(1))),
        &step("modifiers")["value"],
        "cannon",
    );
    check(
        "attrs",
        attrs_value(&particle.attrs(&mut p, cannon, &mut Random::new(1))),
        &step("attrs")["value"],
        "cannon",
    );
    check(
        "base_damage",
        json!(particle.base_damage(&items, &p, cannon, None)),
        &step("base_damage")["value"],
        "cannon",
    );
    check(
        "base_damage",
        json!(particle.base_damage(&items, &p, ul, Some("ship_diminisher"))),
        &step("base_damage")["value"],
        "ul",
    );
    let loot = p.d["items"][cannon.to_string()]
        .as_str()
        .unwrap()
        .to_string();
    check(
        "hangar_fields",
        Value::Object(particle.hangar_fields(&modules, &mut p, cannon, &loot, &mut Random::new(1))),
        &step("hangar_fields")["value"],
        "cannon",
    );
    check(
        "module_msg",
        particle.module_msg(&items, &settings, &mut p, cannon, &mut Random::new(1)),
        &step("module_msg")["value"],
        "cannon",
    );
    check(
        "module_msg",
        particle.module_msg(&items, &settings, &mut p, breaker, &mut Random::new(1)),
        &step("module_msg")["value"],
        "breaker",
    );
    let got = match particle.reroll(&items, &settings, &mut p, breaker, &mut Random::new(10)) {
        Ok((old, new)) => json!([old, new]),
        Err(e) => json!(e),
    };
    check("reroll", got, &step("reroll")["value"], "breaker");
    check(
        "revert",
        json!(particle.revert(&mut p, breaker)),
        &step("revert")["value"],
        "breaker",
    );
    let got = particle
        .recycle(&items, &settings, &mut p, breaker)
        .map(|rows| Value::Object(rows.into_iter().map(|(k, v)| (k, json!(v))).collect()))
        .unwrap_or(Value::Null);
    check("recycle", got, &step("recycle")["value"], "breaker");
    let (n, f) = particle.lock_list_cmd(&mut p, &mut Random::new(1));
    check(
        "lock_list",
        json!([n, f]),
        &step("lock_list")["value"],
        "drives",
    );
    check(
        "lock_reroll",
        json!(particle.lock_reroll(&items, &mut p, drive, &[0], &mut Random::new(11))),
        &step("lock_reroll")["value"],
        "drive",
    );
    check(
        "attrs",
        attrs_value(&particle.attrs(&mut p, drive, &mut Random::new(1))),
        &step("attrs")["value"],
        "drive",
    );
    assert_eq!(at, results.len(), "every step compared");
    assert_eq!(p.d["items"], fx["after"]["items"], "items after");
    assert_eq!(p.d["particle"], fx["after"]["particle"], "particle after");
    assert_eq!(
        p.d["other_items"], fx["after"]["other_items"],
        "resources after"
    );
}

/// The numbers of `particle.Shot.resonate` for a field of 100 a second over 8 s and 600 units.
#[test]
fn a_strike_resonator_changes_the_field() {
    use lo_game::particle::resonate;
    let field = |mods: &[(&str, f64)]| {
        let mods: Vec<_> = mods.iter().map(|m| (m.0.to_string(), m.1)).collect();
        resonate(100.0, 600.0, 8.0, &mods)
    };
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} instead of {b}");
    let plain = field(&[]);
    assert_eq!((plain.sec, plain.damage, plain.area), (8.0, 100.0, 600.0));
    let longer = field(&[("damage", 10.0), ("evernight", 20.0)]);
    near(longer.sec, 12.0);
    near(longer.damage, 100.0 * 1.1 * 1.2 * 8.0 / 12.0);
    let burst = field(&[("damage", 0.0), ("aftershock", 0.0)]);
    near(burst.damage, 75.0);
    assert_eq!(burst.after, Some((200.0, 900.0)));
    let follower = field(&[("damage", 0.0), ("adhesion", 20.0)]);
    assert!(follower.follows);
    near(follower.damage, 80.0);
}
