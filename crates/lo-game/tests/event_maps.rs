//! The map events against OpenOrbit's `event_maps.py` (`tests/data/event_maps.json`, written by
//! `tools/event_maps_diff/gen_fixture.py`): the indicators over a year, what each map class gets, the motherships' routes.

use chrono::NaiveDateTime;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::event_calendar::EventCalendar;
use lo_game::event_maps as rules;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

fn moment(v: &Value) -> f64 {
    let t = NaiveDateTime::parse_from_str(v.as_str().unwrap(), "%Y-%m-%dT%H:%M:%S");
    lo_core::pytime::timestamp(t.unwrap())
}

fn load() -> (EventCalendar, Arc<Settings>, Value) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = GameData::new(here.join("../../data"), None);
    let settings = Arc::new(Settings::unbound());
    let cal = EventCalendar::load(&data, settings.clone()).unwrap();
    let fx = std::fs::read_to_string(here.join("tests/data/event_maps.json")).unwrap();
    (cal, settings, serde_json::from_str(&fx).unwrap())
}

fn names(v: &Value, k: impl Fn(&Value) -> Value) -> Value {
    v.as_array().unwrap().iter().map(k).collect()
}

#[test]
fn the_indicators_of_a_year() {
    let (cal, settings, fx) = load();
    for row in fx["infos"].as_array().unwrap() {
        let (now, class) = (moment(&row[0]), row[1].as_str().unwrap());
        let open = rules::open(&cal, now);
        let mut counts = BTreeMap::new();
        for o in &open {
            counts.insert(o.event.clone(), (7, 0));
        }
        let got = rules::info_msgs(&cal, &settings, &open, class, &counts, now);
        let got: Value = got.into_iter().map(|(n, f)| json!([n, f])).collect();
        assert_eq!(got, row[2], "{} {class}", row[0]);
    }
}

#[test]
fn what_each_map_gets() {
    let (cal, settings, fx) = load();
    for row in fx["places"].as_array().unwrap() {
        let class = row[1].as_str().unwrap();
        let open = rules::open(&cal, moment(&row[0]));
        let got: Value = open
            .iter()
            .filter(|o| o.on(class))
            .map(|o| {
                let p = rules::plan(&o.section, class, &settings);
                let boxes = names(&p["boxes"], |b| b["type"].clone());
                json!([o.event, names(&p["spawns"], |u| u[0].clone()), boxes])
            })
            .collect();
        assert_eq!(got, row[2], "{} {class}", row[0]);
    }
}

#[test]
fn the_motherships_routes_and_the_aliens_without_cargo() {
    let (cal, _, fx) = load();
    for row in fx["legs"].as_array().unwrap() {
        let leg = rules::leg(&row[0], row[1].as_f64().unwrap(), row[2].as_f64().unwrap());
        assert_eq!(json!(leg.at), row[3]);
        assert_eq!(json!([leg.before, leg.after, leg.until]), row[4]);
    }
    let waiting = rules::leg(&fx["legs"][0][0], 5000.0, 4000.0);
    assert_eq!(waiting.at, "");
    for base in fx["no_cargo"].as_array().unwrap() {
        assert!(rules::no_cargo(&cal, base.as_str().unwrap()));
    }
    assert!(!rules::no_cargo(&cal, "event_santa"));
}
