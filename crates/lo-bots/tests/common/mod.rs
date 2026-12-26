//! What the comparisons of the bots with OpenOrbit's share.

use lo_bots::bot::{Bot, Clock, Pack};
use lo_bots::catalog::Catalog;
use lo_bots::rules::Profile;
use lo_core::Layout;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::event_calendar::EventCalendar;
use lo_game::map_links::MapLinks;
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

pub fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("no number: {v}"))
}

/// OpenOrbit creates some fields when it reads them.
#[allow(dead_code)]
fn nothing(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.values().all(nothing),
        _ => false,
    }
}

/// Equal, numbers within 1e-9; a missing field is an empty one, or one of empty ones.
#[allow(dead_code)]
pub fn check(rust: &Value, python: &Value, at: &str) {
    match (rust, python) {
        (Value::Number(_), Value::Number(_)) => {
            let (a, b) = (num(rust), num(python));
            let close = (a - b).abs() <= 1e-9 * b.abs().max(1.0);
            assert!(close, "{at}: rust {a}, python {b}");
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{at}: rust {rust}, python {python}");
            for (i, (a, b)) in a.iter().zip(b).enumerate() {
                check(a, b, &format!("{at}[{i}]"));
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            for k in a.keys().chain(b.keys()) {
                let missing = &Value::Null;
                let of = |o: &serde_json::Map<String, Value>| o.get(k).unwrap_or(missing).clone();
                check(&of(a), &of(b), &format!("{at}.{k}"));
            }
        }
        _ if nothing(rust) && nothing(python) => {}
        _ => assert_eq!(rust, python, "{at}"),
    }
}

/// The game's data, for pilots of a fixture.
#[allow(dead_code)] // each test takes what it needs
pub struct World {
    pub catalog: Arc<Catalog>,
    settings: Arc<Settings>,
    ranks: Value,
}

#[allow(dead_code)]
impl World {
    pub fn layout() -> Layout {
        Layout::at(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
    }

    pub fn load() -> World {
        let layout = World::layout();
        let data = GameData::new(layout.data.clone(), None);
        let settings = Arc::new(Settings::unbound());
        let links = Arc::new(MapLinks::load(&data).unwrap());
        let calendar = Arc::new(EventCalendar::load(&data, settings.clone()).unwrap());
        World {
            catalog: Arc::new(
                Catalog::load(&layout, &data, links, settings.clone(), calendar).unwrap(),
            ),
            ranks: data.load("ranks.json").unwrap(),
            settings,
        }
    }

    #[allow(dead_code)]
    /// The pilot of a row `{k, pack, permission, begin}`, and its clock.
    pub fn pilot(&self, row: &Value) -> (Bot, Clock) {
        let clock = Clock::simulated(num(&row["begin"]));
        let pack = Pack {
            catalog: self.catalog.clone(),
            rules: Arc::new(Profile::new(&row["pack"], &self.settings)),
            permission: Arc::new(row["permission"].clone()),
            clock: clock.clone(),
            speed: [1.0; 3],
            simple: false,
        };
        let points = |ship: &str| {
            self.ranks["ship_points"][ship]["points"]
                .as_i64()
                .unwrap_or(0)
        };
        (Bot::new(row["k"].clone(), pack, points), clock)
    }
}
