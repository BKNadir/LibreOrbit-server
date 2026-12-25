//! The Clan Battle Stations against OpenOrbit's `cbs.py` (`tests/data/cbs_run.json`, written by `tools/cbs_diff/gen_fixture.py`): two days of the
//! asteroids of one pilot, with the rival clans that build, the deflector that runs out and recharges, the repairs and the boosters.

use chrono::NaiveDateTime;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::bank::Bank;
use lo_game::bundles::Templates;
use lo_game::cbs::{Cbs, Cx, View};
use lo_game::cbs_assets::CbsAssets;
use lo_game::clan::Book;
use lo_game::items::ItemData;
use lo_game::map_links::MapLinks;
use lo_game::shop::Shop;
use lo_save::Profile;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

/// Seconds after the start as instants (`sign` 1), or back.
fn shift(v: &Value, start: f64, sign: f64, key: &str) -> Value {
    const TIMES: [&str; 12] = [
        "install_end",
        "founded",
        "last_repair",
        "last_damage",
        "closed_until",
        "last",
        "rival_last",
        "repair_end",
        "attack_at",
        "repair_notice",
        "time",
        "build_end",
    ];
    match v {
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| (k.clone(), shift(v, start, sign, k)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        Value::Array(all) => all.iter().map(|v| shift(v, start, sign, key)).collect(),
        Value::Number(n) if TIMES.contains(&key) => {
            let n = n.as_f64().unwrap();
            // a deflector that was never switched off
            if key == "closed_until" && n == 0.0 {
                json!(0)
            } else {
                json!(n + sign * start)
            }
        }
        _ => v.clone(),
    }
}

fn close(a: &Value, b: &Value, at: &str) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let keys = |m: &serde_json::Map<String, Value>| {
                let mut k: Vec<String> = m.keys().cloned().collect();
                k.sort();
                k
            };
            assert_eq!(keys(x), keys(y), "{at}");
            for (k, v) in x {
                close(v, &y[k], &format!("{at}/{k}"));
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            assert_eq!(x.len(), y.len(), "{at}");
            for (i, (a, b)) in x.iter().zip(y).enumerate() {
                close(a, b, &format!("{at}/{i}"));
            }
        }
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            assert!(
                (x - y).abs() <= 0.002 + y.abs() * 1e-9,
                "{at}: rust {x}, python {y}"
            );
        }
        _ => assert_eq!(a, b, "{at}"),
    }
}

#[test]
fn two_days_of_the_asteroids() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
    let data = GameData::new(&root, None);
    let settings = Arc::new(Settings::unbound());
    let shop = Shop::load(&data).expect("shop");
    let items = ItemData::load(&data).expect("items");
    let links = MapLinks::load(&data).expect("links");
    let assets = CbsAssets::load(&data).expect("assets");
    let read = |f: &str| -> Value {
        let text = std::fs::read_to_string(root.join("defaults").join(f)).expect(f);
        serde_json::from_str(&text).expect(f)
    };
    let templates = Templates::new(json!({}), read("maps.json"), json!({}), &links);
    let bank = Bank::load(&data, settings.clone()).expect("bank");
    let cbs = Cbs::load(&data, &assets, &templates, &links, settings).expect("cbs");
    let all: Value = serde_json::from_str(include_str!("data/cbs_run.json")).unwrap();
    let start = NaiveDateTime::parse_from_str(all["start"].as_str().unwrap(), "%Y-%m-%d %H:%M:%S");
    let start = lo_core::pytime::timestamp(start.unwrap());
    let mut rivals = 0;
    for (n, run) in all["runs"].as_array().unwrap().iter().enumerate() {
        let mut p = Profile::from_value("cbs.json", shift(&run["profile"], start, 1.0, ""));
        let mut view = View::default();
        let mut rng = Random::default();
        let mut book = Book::open(std::env::temp_dir().join("lo_cbs_run_none.json"));
        for (i, step) in run["steps"].as_array().unwrap().iter().enumerate() {
            let at = format!("run {n}, step {i}");
            let mut cx = Cx {
                cbs: &cbs,
                book: &mut book,
                shared: None,
                host: true,
                p: &mut p,
                view: &mut view,
                here: None,
                shop: &shop,
                items: &items,
                links: &links,
                bank: &bank,
                people: &[],
                now: start + step["at"].as_f64().unwrap(),
                attack_interval: 1.0,
                rng: &mut rng,
                log: &|_| {},
                posts: Vec::new(),
            };
            cx.prepare();
            cx.tick();
            let mods: serde_json::Map<String, Value> =
                cx.mods().into_iter().map(|(k, v)| (k, json!(v))).collect();
            close(&mods.into(), &step["mods"], &format!("{at}, boosters"));
            close(&shift(&p.d["cbs"], start, -1.0, ""), &step["cbs"], &at);
        }
        let own = p.d["cbs"]["asteroids"].as_object().unwrap();
        rivals += own.values().filter(|a| a["owner"] == "rival").count();
    }
    assert!(rivals > 0, "no rival clan built a station");
}
