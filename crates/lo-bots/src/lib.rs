//! Bots and pilot: server-side players (`bot/`, `pilot/`).

pub mod abilities;
pub mod appearance;
pub mod blacklight;
pub mod bot;
pub mod brain;
pub mod builds;
pub mod catalog;
pub mod crowd;
pub mod drafts;
pub mod events;
pub mod extras;
pub mod fights;
pub mod galaxy_gates;
pub mod gear;
pub mod goals;
pub mod hold;
pub mod lab;
pub mod languages;
pub mod loot;
pub mod matches;
pub mod modes;
pub mod modules;
pub mod name_style;
pub mod off_map;
pub mod palladium;
pub mod particles;
pub mod personality;
pub mod pet;
pub mod playstyle;
pub mod progression;
pub mod quests;
pub mod rank;
pub mod rules;
pub mod ship;
pub mod shopping;
pub mod simple;
pub mod skylab;
pub mod society;
pub mod speech;
pub mod stock;
pub mod talk;
pub mod technology;

use serde_json::Value;

/// A number of a record, 0 when missing.
pub(crate) fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// Python's `round(x, digits)`.
pub(crate) fn round_to(x: f64, digits: usize) -> f64 {
    format!("{x:.digits$}").parse().unwrap_or(x)
}

/// Python's `a // b` for numbers with a decimal point.
pub(crate) fn floor_div(a: f64, b: f64) -> f64 {
    let mut rest = a % b;
    let mut div = (a - rest) / b;
    if rest != 0.0 && (b < 0.0) != (rest < 0.0) {
        rest += b;
        div -= 1.0;
    }
    let _ = rest;
    let whole = div.floor();
    if div - whole > 0.5 {
        whole + 1.0
    } else {
        whole
    }
}

/// The first of the best, like Python's `max(…, key=…)`.
pub(crate) fn best_by<T>(all: impl IntoIterator<Item = T>, worth: impl Fn(&T) -> f64) -> Option<T> {
    let mut best: Option<(f64, T)> = None;
    for x in all {
        let w = worth(&x);
        if best.as_ref().is_none_or(|b| w > b.0) {
            best = Some((w, x));
        }
    }
    best.map(|b| b.1)
}
