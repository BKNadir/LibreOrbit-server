//! The item data the equipment systems read: `items.json` (as it is, like OpenOrbit's modules), `items_o6.json`, the
//! event gates' alien CPUs, `ship_abilities.json`, the Galaxy Gate maps (`gates.json` with the world's patches), the
//! Echoes maps and the client's `flashres` keys (for the old text protocol's messages).

use lo_data::GameData;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

/// The loaded item data.
pub struct ItemData {
    /// `items.json`.
    pub e: Value,
    /// `items_o6.json`.
    pub o6: Value,
    /// `combat_items.alien_cpu` with the event gates' CPUs (`ALIEN_CPUS`).
    pub alien_cpus: Map<String, Value>,
    /// `ship_abilities.json`.
    pub abilities: Value,
    /// Galaxy Gate map -> gate key (`galaxy_gates.BY_MAP`).
    pub gate_maps: HashMap<i64, String>,
    /// Echoes in the Depths of Space maps and hall (`echoes.D`).
    pub echoes_maps: HashSet<i64>,
    /// The client's flashres keys (`legacy_protocol.flashres`), `None` without the file.
    pub flashres: Option<HashSet<String>>,
    /// Booster kinds with the Ö6 ones (`booster.B['kinds']`).
    pub booster_kinds: Map<String, Value>,
    /// The client's item stack limits (`client_items.json` `stack`, below 10^12) (`player_profile.stack_cap`).
    pub stacks: HashMap<String, i64>,
    /// `client_items.json` (the whole file: slots, upgrade classes, recipes, the client's items).
    pub client_items: Value,
    /// The world's extra upgrade levels and bonuses, as sent to the client at login (`upgrades.client_overrides`).
    pub upgrade_overrides: Vec<String>,
    /// `new_systems.json` `nova` (the stats' captain perks).
    pub nova: Value,
    /// `pve_modes.json` `ebl` (the stats' boosters of the Eternal Black Light).
    pub ebl: Value,
    /// `extra_events.json` (the winning companies' bonuses).
    pub events: Value,
    /// `items.json` `ores.kinds` reversed: lootId -> ore type (`inventory.ORES`).
    pub ores: HashMap<String, i64>,
}

fn read(data: &GameData, f: &str) -> Result<Value, String> {
    data.raw(f).map_err(|e| format!("{f}: {e}"))
}

impl ItemData {
    pub fn load(data: &GameData) -> Result<ItemData, String> {
        let e = read(data, "items.json")?;
        let o6 = read(data, "items_o6.json")?;
        let mut alien_cpus = e["combat_items"]["alien_cpu"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        if let Ok(eg) = read(data, "event_gates.json")
            && let Some(c) = eg.get("cpu").and_then(Value::as_object)
        {
            alien_cpus.extend(c.clone());
        }
        let gates = data
            .load("gates.json")
            .map_err(|e| format!("gates.json: {e}"))?;
        let mut gate_maps = HashMap::new();
        for (k, v) in gates["gates"].as_object().into_iter().flatten() {
            for m in v["maps"].as_array().into_iter().flatten() {
                if let Some(m) = m.as_i64() {
                    gate_maps.insert(m, k.clone());
                }
            }
        }
        let pve = read(data, "pve_modes.json")?;
        let mut echoes_maps: HashSet<i64> = pve["echoes"]["maps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect();
        echoes_maps.extend(pve["echoes"]["hall"].as_i64());
        let flashres = data.raw("flashres_keys.json").ok().map(|f| {
            f["keys"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        });
        let mut booster_kinds = e["boosters"]["kinds"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (k, v) in o6["boosters"]["kinds"].as_object().into_iter().flatten() {
            booster_kinds.entry(k.clone()).or_insert_with(|| v.clone());
        }
        let mut client_items = data.raw("client_items.json").unwrap_or(Value::Null);
        let world = data.load("upgrades").unwrap_or(Value::Null);
        let upgrade_overrides = crate::upgrades::apply_world(&mut client_items, &world);
        let nova = data
            .raw("new_systems.json")
            .map(|v| v["nova"].clone())
            .unwrap_or(Value::Null);
        let ebl = data
            .raw("pve_modes.json")
            .map(|v| v["ebl"].clone())
            .unwrap_or(Value::Null);
        let events = data.raw("extra_events.json").unwrap_or(Value::Null);
        let stacks = client_items["items"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| {
                let s = v.get("stack").and_then(Value::as_f64).unwrap_or(0.0);
                (s > 0.0 && s < 1e12).then_some((k.clone(), s as i64))
            })
            .collect();
        let ores = e["ores"]["kinds"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(t, loot)| {
                let loot = loot.as_str()?;
                Some((loot.to_string(), t.trim().parse::<i64>().ok()?))
            })
            .collect();
        Ok(ItemData {
            stacks,
            client_items,
            upgrade_overrides,
            nova,
            ebl,
            events,
            ores,
            abilities: read(data, "ship_abilities.json")?,
            e,
            o6,
            alien_cpus,
            gate_maps,
            echoes_maps,
            flashres,
            booster_kinds,
        })
    }

    /// The client's stack limit of an item (`stack_cap`).
    pub fn stack_cap(&self, loot: &str) -> Option<i64> {
        self.stacks.get(loot).copied()
    }

    /// `items.json` `combat_items` (`S` in `combat_items.py`).
    pub fn s(&self) -> &Value {
        &self.e["combat_items"]
    }

    /// `items.json` `extras` (`X` in `extras.py`).
    pub fn extras(&self) -> &Value {
        &self.e["extras"]
    }

    /// An old text protocol message (`legacy`): a parameterless `0|A|STM|key` whose key the client does not know becomes
    /// `0|A|CSTM|key|-1`; a credit or uridium gain over 2^31-1 is capped.
    /// `legacy_protocol.stm(key, *args)`: `0|A|STM|<key>|<name>|<value>...`.
    pub fn stm(&self, key: &str, args: &[(&str, String)]) -> (String, Value) {
        let mut text = format!("0|A|STM|{key}");
        for (name, value) in args {
            text.push('|');
            text.push_str(name);
            text.push('|');
            text.push_str(value);
        }
        let (n, m) = self.legacy(&text);
        (n.to_string(), m)
    }

    pub fn legacy(&self, text: &str) -> (&'static str, Value) {
        let mut text = text.to_string();
        if text.starts_with("0|A|STM|") && text.matches('|').count() == 3 {
            if let Some(keys) = &self.flashres
                && !keys.contains(&text[8..])
            {
                text = format!("0|A|CSTM|{}|-1", &text[8..]);
            }
        } else if text.starts_with("0|LM|ST|CRE|") || text.starts_with("0|LM|ST|URI|") {
            let mut p: Vec<String> = text.split('|').map(str::to_string).collect();
            if p.get(4)
                .and_then(|v| v.parse::<i128>().ok())
                .is_some_and(|v| v > (1 << 31) - 1)
            {
                p[4] = ((1i64 << 31) - 1).to_string();
                text = p.join("|");
            }
        }
        ("LegacyModule", serde_json::json!({"message": text}))
    }
}
