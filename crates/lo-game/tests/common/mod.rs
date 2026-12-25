//! What the PvE modes' tests share.

use lo_core::pyrandom::Random;
use lo_game::mode_run::Hangar;
use lo_save::Profile;
use serde_json::Value;

/// Equal values; 2 and 2.0 are the same.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

/// Panics at the first value that is not the same.
pub fn differs(a: &Value, b: &Value, at: &str) {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (a, b)) in x.iter().zip(y).enumerate() {
                differs(a, b, &format!("{at}/{i}"));
            }
        }
        (Value::Object(x), Value::Object(y)) if x.len() == y.len() => {
            for (k, v) in x {
                differs(v, &y[k], &format!("{at}/{k}"));
            }
        }
        _ => assert!(same(a, b), "{at}:\n rust   {a}\n python {b}"),
    }
}

/// Another ship: only its number, as the fixtures' generators do.
pub struct Dock;

impl Hangar for Dock {
    fn activate(&self, p: &mut Profile, _: &mut Random, sid: &str, _: f64) -> Vec<String> {
        p.d["active_ship"] = sid.into();
        vec![format!("   ship {sid}")]
    }
}
