//! The bots' game settings (`bot/game_settings.py`): the pack's own profile, apart from the player's settings.

use lo_core::settings::{Settings, py_float, schema};
use serde_json::{Map, Value};
use std::sync::Arc;

/// The settings the panel edits in the special profile.
pub const FIELDS: [&str; 8] = [
    "ep",
    "credits",
    "uridium",
    "honor",
    "npc_hp",
    "npc_damage",
    "shop_price",
    "repair_cost",
];
pub const PROFILES: [&str; 6] = ["standard", "player", "casual", "fast", "hard", "special"];

#[derive(Clone, Default)]
pub struct Profile {
    pub name: String,
    values: Map<String, Value>,
    /// The player's settings, for the profile `player`.
    player: Option<Arc<Settings>>,
}

impl Profile {
    /// `{"profile": name, "values": {…}}`: the values are for the special profile.
    pub fn new(setting: &Value, player: &Arc<Settings>) -> Profile {
        let asked = setting["profile"].as_str().unwrap_or_default();
        let name = if PROFILES.contains(&asked) {
            asked
        } else {
            "standard"
        };
        let values = match name {
            "special" => {
                let all = setting["values"].as_object().into_iter().flatten();
                all.filter(|(k, _)| schema().get(k).is_some())
                    .filter_map(|(k, v)| Some((k.clone(), py_float(v)?.into())))
                    .collect()
            }
            _ => schema().raw["presets"][name]["values"]
                .as_object()
                .cloned()
                .unwrap_or_default(),
        };
        Profile {
            name: name.to_string(),
            values,
            player: (name == "player").then(|| player.clone()),
        }
    }

    fn get(&self, key: &str) -> Value {
        let Some(known) = schema().get(key) else {
            return 1.0.into();
        };
        if let Some(p) = &self.player {
            return p.get(key);
        }
        self.values.get(key).unwrap_or(&known.default).clone()
    }

    pub fn switch(&self, key: &str) -> bool {
        lo_core::settings::truthy(&self.get(key))
    }

    /// A multiplier, times the one of its source.
    pub fn multiplier(&self, key: &str, source: Option<&str>) -> f64 {
        let own = py_float(&self.get(key));
        let sub = source.and_then(|s| schema().sub(key, s));
        let part = sub.map_or(Some(1.0), |s| py_float(&self.get(s)));
        own.zip(part).map_or(1.0, |(a, b)| a * b)
    }
}
