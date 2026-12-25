//! Bots and pilot: server-side players (`bot/`, `pilot/`).

pub mod bot;
pub mod catalog;
pub mod gear;
pub mod languages;
pub mod name_style;
pub mod personality;
pub mod playstyle;
pub mod rules;

use serde_json::Value;

/// A number of a record, 0 when missing.
pub(crate) fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// Python's `round(x, digits)`.
pub(crate) fn round_to(x: f64, digits: usize) -> f64 {
    format!("{x:.digits$}").parse().unwrap_or(x)
}
