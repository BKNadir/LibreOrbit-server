//! Hangar and inventory reads of the profile (`Profile.ship`, `config`, `loadout`, `drone_config`, `drone_loadout`, `ammo`,
//! `ore_count`, `resource`). Like OpenOrbit, reading a ship's config creates an empty record for it when it is missing.

use crate::Profile;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

/// The ship slots of a config (`loadout`).
pub const SLOTS: [&str; 5] = ["laser", "generators", "extra", "rocket", "upgrades"];

/// `str(v)` of an id kept in the profile.
pub fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.to_string(),
            None => lo_core::pyjson::float_repr(n.as_f64().unwrap_or(0.0)),
        },
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

/// A number as Python compares it (`None` for other values).
pub fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

impl Profile {
    /// The ship id (text): the given one, or the active ship when it is missing or falsy (`sid or active_ship`).
    pub fn ship_id(&self, sid: Option<&str>) -> String {
        match sid.filter(|s| !s.is_empty()) {
            Some(s) => s.to_string(),
            None => py_str(&self.d["active_ship"]),
        }
    }

    /// The ship record (`ship`).
    pub fn ship(&self, sid: Option<&str>) -> &Value {
        &self.d["ships"][self.ship_id(sid).as_str()]
    }

    fn ship_mut(&mut self, sid: Option<&str>) -> &mut Map<String, Value> {
        let id = self.ship_id(sid);
        self.d["ships"][id.as_str()]
            .as_object_mut()
            .expect("ship record")
    }

    /// The config id (text): the given one or the ship's active config.
    pub fn config_id(&self, cid: Option<&str>, sid: Option<&str>) -> String {
        match cid.filter(|c| !c.is_empty()) {
            Some(c) => c.to_string(),
            None => py_str(&self.ship(sid)["active_config"]),
        }
    }

    fn section(
        &mut self,
        section: &str,
        cid: Option<&str>,
        sid: Option<&str>,
    ) -> Map<String, Value> {
        let c = self.config_id(cid, sid);
        let s = self.ship_mut(sid);
        let sec = s
            .entry(section.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("config section");
        sec.entry(c)
            .or_insert_with(|| json!({}))
            .as_object()
            .cloned()
            .unwrap_or_default()
    }

    /// Mutable access to a ship's config section (the mutating calls: fitting, moving, clearing).
    pub fn section_mut(
        &mut self,
        section: &str,
        cid: Option<&str>,
        sid: Option<&str>,
    ) -> &mut Map<String, Value> {
        let c = self.config_id(cid, sid);
        let s = self.ship_mut(sid);
        s.entry(section.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("config section")
            .entry(c)
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("config")
    }

    /// A ship's config, mutable (`config`, for the systems that fit or remove items).
    pub fn config_mut(&mut self, cid: Option<&str>, sid: Option<&str>) -> &mut Map<String, Value> {
        self.section_mut("configs", cid, sid)
    }

    /// A ship's drone config, mutable.
    pub fn drone_config_mut(
        &mut self,
        cid: Option<&str>,
        sid: Option<&str>,
    ) -> &mut Map<String, Value> {
        self.section_mut("drone_config", cid, sid)
    }

    /// A ship's P.E.T. config, mutable.
    pub fn pet_config_mut(
        &mut self,
        cid: Option<&str>,
        sid: Option<&str>,
    ) -> &mut Map<String, Value> {
        self.section_mut("pet_config", cid, sid)
    }

    /// A ship's P.E.T. config: slot -> fitted item ids (`pet_config`).
    pub fn pet_config(&mut self, cid: Option<&str>, sid: Option<&str>) -> Map<String, Value> {
        self.section("pet_config", cid, sid)
    }

    /// A ship's config: slot -> fitted item ids (`config`).
    pub fn config(&mut self, cid: Option<&str>, sid: Option<&str>) -> Map<String, Value> {
        self.section("configs", cid, sid)
    }

    /// In a ship's config, drone id (text) -> fitted item ids (`drone_config`).
    pub fn drone_config(&mut self, cid: Option<&str>, sid: Option<&str>) -> Map<String, Value> {
        self.section("drone_config", cid, sid)
    }

    fn loots(&self, ids: Option<&Value>) -> Vec<String> {
        let items = &self.d["items"];
        ids.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|i| {
                items
                    .get(py_str(i))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect()
    }

    /// The equipment in a ship's config: slot -> lootIds (`loadout`).
    pub fn loadout(
        &mut self,
        sid: Option<&str>,
        cid: Option<&str>,
    ) -> Vec<(&'static str, Vec<String>)> {
        let cfg = self.config(cid, sid);
        SLOTS
            .iter()
            .map(|s| (*s, self.loots(cfg.get(*s))))
            .collect()
    }

    /// In drone order: (drone record, its fitted lootIds) (`drone_loadout`).
    pub fn drone_loadout(
        &mut self,
        sid: Option<&str>,
        cid: Option<&str>,
    ) -> Vec<(Value, Vec<String>)> {
        let cfg = self.drone_config(cid, sid);
        let drones = self.d["drones"].as_array().cloned().unwrap_or_default();
        drones
            .into_iter()
            .map(|x| {
                let l = self.loots(cfg.get(&py_str(&x["uid"])));
                (x, l)
            })
            .collect()
    }

    /// The items' upgrade levels in the same order as `loadout` (`loadout_levels`).
    pub fn loadout_levels(&mut self, sid: Option<&str>, cid: Option<&str>) -> Map<String, Value> {
        let items: std::collections::HashSet<String> = self.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        let lv = self
            .d
            .get("upgrade_level")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let cfg = self.config(cid, sid);
        let mut out = Map::new();
        for slot in ["laser", "generators", "extra", "rocket"] {
            let levels: Vec<i64> = cfg
                .get(slot)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|i| py_str(i).into())
                .filter(|i: &String| items.contains(i))
                .map(|i| lv.get(&i).and_then(num).unwrap_or(0.0) as i64)
                .collect();
            out.insert(slot.to_string(), json!(levels));
        }
        out
    }

    /// In `drone_loadout` order: drone lootId, the drone's upgrade level, the levels of its items (`drone_levels`).
    pub fn drone_levels(
        &mut self,
        sid: Option<&str>,
        cid: Option<&str>,
    ) -> Vec<(String, i64, Vec<i64>)> {
        let items: std::collections::HashSet<String> = self.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        let lv = self
            .d
            .get("upgrade_level")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let cfg = self.drone_config(cid, sid);
        let drones = self.d["drones"].as_array().cloned().unwrap_or_default();
        drones
            .iter()
            .map(|x| {
                let uid = py_str(&x["uid"]);
                let levels: Vec<i64> = cfg
                    .get(&uid)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(py_str)
                    .filter(|i| items.contains(i))
                    .map(|i| lv.get(&i).and_then(num).unwrap_or(0.0) as i64)
                    .collect();
                (
                    x["lootId"].as_str().unwrap_or("").to_string(),
                    x.get("upgrade").and_then(num).unwrap_or(0.0) as i64,
                    levels,
                )
            })
            .collect()
    }

    /// Ammo count (`ammo`).
    pub fn ammo(&self, loot: &str) -> f64 {
        self.d["ammunition"].get(loot).and_then(num).unwrap_or(0.0)
    }

    /// The count of an ore type (`ore_count`).
    pub fn ore_count(&self, t: i64) -> f64 {
        self.d["ores"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| num(&m["oreType"]["typeValue"]) == Some(t as f64))
            .and_then(|m| num(&m["count"]))
            .unwrap_or(0.0)
    }

    /// A resource in storage (`resource`).
    pub fn resource(&self, loot: &str) -> f64 {
        self.d
            .get("other_items")
            .and_then(|o| o.get(loot))
            .and_then(num)
            .unwrap_or(0.0)
    }

    /// Takes from a resource in storage (`add_resource`): never below zero, the last one leaves no entry. Adding goes through
    /// `lo_game::ranks::add_resource`, which knows the client's stack limits.
    pub fn add_resource(&mut self, loot: &str, n: i64) {
        let d = self.d.as_object_mut().expect("profile");
        let other = d
            .entry("other_items")
            .or_insert_with(|| serde_json::json!({}));
        if !other.is_object() {
            *other = serde_json::json!({});
        }
        if let Some(o) = other.as_object_mut() {
            let cur = o.get(loot).and_then(num).unwrap_or(0.0) as i64;
            let left = (cur + n).max(0);
            if left == 0 {
                o.shift_remove(loot);
            } else {
                o.insert(loot.to_string(), serde_json::json!(left));
            }
        }
        self.mark_dirty();
    }

    /// The lootIds of every owned item instance (`d['items'].values()`).
    pub fn item_loots(&self) -> Vec<&str> {
        self.d["items"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
            .filter_map(Value::as_str)
            .collect()
    }

    /// A ship's fitted item ids (`ship_items`): ship slots, drones, drone designs and P.E.T. (one config when `cid` is given).
    pub fn ship_items(&self, sid: Option<&str>, cid: Option<&str>) -> Vec<i64> {
        let s = self.ship(sid);
        let keep = |c: &str| cid.is_none_or(|wanted| c == wanted);
        let mut out = Vec::new();
        for key in ["configs", "drone_config", "pet_config"] {
            for (c, cfg) in s.get(key).and_then(Value::as_object).into_iter().flatten() {
                if !keep(c) {
                    continue;
                }
                for ids in cfg.as_object().into_iter().flatten().map(|(_, v)| v) {
                    for i in ids.as_array().into_iter().flatten() {
                        if let Some(n) = num(i) {
                            out.push(n as i64);
                        }
                    }
                }
            }
        }
        for (c, cfg) in s
            .get("drone_design")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if !keep(c) {
                continue;
            }
            for per in cfg.as_object().into_iter().flatten().map(|(_, v)| v) {
                for i in per.as_object().into_iter().flatten().map(|(_, v)| v) {
                    if let Some(n) = num(i) {
                        out.push(n as i64);
                    }
                }
            }
        }
        out
    }

    /// itemId -> hangarId of the ship it is fitted on (`hangar_map`).
    pub fn hangar_map(&self) -> HashMap<i64, i64> {
        let mut out = HashMap::new();
        for (sid, s) in self.d["ships"].as_object().into_iter().flatten() {
            let hangar = s.get("hangarId").and_then(num).unwrap_or(0.0) as i64;
            for i in self.ship_items(Some(sid), None) {
                out.insert(i, hangar);
            }
        }
        out
    }

    /// Where each item is fitted (`item_places`): item id -> (ship id, the configs it sits in).
    pub fn item_places(
        &self,
    ) -> std::collections::HashMap<i64, (String, std::collections::BTreeSet<String>)> {
        let mut out: std::collections::HashMap<i64, (String, std::collections::BTreeSet<String>)> =
            std::collections::HashMap::new();
        for (sid, s) in self.d["ships"].as_object().into_iter().flatten() {
            let mut cids: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
            for k in ["configs", "drone_config", "drone_design", "pet_config"] {
                if let Some(m) = s.get(k).and_then(Value::as_object) {
                    cids.extend(m.keys().cloned());
                }
            }
            for cid in cids {
                for i in self.ship_items(Some(sid), Some(&cid)) {
                    out.entry(i)
                        .or_insert_with(|| (sid.clone(), std::collections::BTreeSet::new()))
                        .1
                        .insert(cid.clone());
                }
            }
        }
        out
    }

    /// Item ids fitted in any config of any ship (`equipped_ids`).
    pub fn equipped_ids(&self) -> HashSet<i64> {
        self.hangar_map().keys().copied().collect()
    }

    /// The drone's design or appearance loot in the active config (`drone_design`).
    pub fn drone_design(&self, x: &Value, slot: &str) -> Option<String> {
        self.drone_design_in(x, slot, None, None)
    }

    /// The drone's design item id in a ship's config and slot (`drone_design_id`): the id the client is sent.
    pub fn drone_design_iid(
        &self,
        x: &Value,
        slot: &str,
        cid: Option<&str>,
        sid: Option<&str>,
    ) -> Option<i64> {
        let key = if slot == "visual" { "appearance" } else { slot };
        let s = self.ship(sid);
        let cid = cid.map_or_else(|| py_str(&s["active_config"]), str::to_string);
        s.get("drone_design")?
            .get(&cid)?
            .get(py_str(&x["uid"]))?
            .get(key)
            .and_then(Value::as_i64)
    }

    /// `drone_design`: the lootId of the drone's design in a ship's config and slot.
    pub fn drone_design_in(
        &self,
        x: &Value,
        slot: &str,
        cid: Option<&str>,
        sid: Option<&str>,
    ) -> Option<String> {
        let key = if slot == "visual" { "appearance" } else { slot };
        let s = self.ship(sid);
        let cid = cid.map_or_else(|| py_str(&s["active_config"]), str::to_string);
        let cfg = s.get("drone_design")?.get(&cid)?;
        let iid = cfg.get(py_str(&x["uid"]))?.get(key)?;
        self.d["items"]
            .get(py_str(iid))
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    /// `set_drone_design`: an item into the drone's design/appearance slot of a config (`None` empties it).
    pub fn set_drone_design(
        &mut self,
        x: &Value,
        slot: &str,
        iid: Option<i64>,
        cid: Option<&str>,
        sid: Option<&str>,
    ) {
        let key = if slot == "visual" { "appearance" } else { slot };
        let sid_s = sid.map_or_else(|| self.ship_id(None), str::to_string);
        let cid_s = cid.map_or_else(
            || {
                py_str(
                    &self.d["ships"][&sid_s]
                        .get("active_config")
                        .cloned()
                        .unwrap_or(json!('1')),
                )
            },
            str::to_string,
        );
        let d = self.d.as_object_mut().expect("profile");
        let per = d
            .get_mut("ships")
            .and_then(|s| s.get_mut(&sid_s))
            .and_then(|s| s.get_mut("drone_design"))
            .and_then(|m| m.get_mut(&cid_s))
            .and_then(Value::as_object_mut)
            .expect("drone_design");
        let uid = py_str(&x["uid"]);
        match iid {
            Some(i) => {
                per.entry(uid)
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .expect("drone design")
                    .insert(key.to_string(), json!(i));
            }
            None => {
                if let Some(cur) = per.get_mut(&uid).and_then(Value::as_object_mut) {
                    cur.shift_remove(key);
                    if cur.is_empty() {
                        per.shift_remove(&uid);
                    }
                }
            }
        }
        self.mark_dirty();
    }

    /// `slot_bar_set`: an item dropped on a shortcut bar (swaps when the slot is taken; without a target it leaves the
    /// bar). `bars`: the template's bars. True when something changed.
    pub fn slot_bar_set(&mut self, f: &Value, bars: &Value) -> bool {
        const PREMIUM: [&str; 2] = ["premiumSlotBar", "proActionBar"];
        let item = f
            .get("menuItemId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let src = f
            .get("slotBarIdFrom")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let dst = f
            .get("slotBarIdTo")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !self.d.get("shortcuts").is_some_and(Value::is_object) {
            let mut kb = Map::new();
            for b in bars.as_array().into_iter().flatten() {
                let bid = py_str(b.get("slotBarId").unwrap_or(&Value::Null));
                let mut slots = Map::new();
                for s in b["slots"].as_array().into_iter().flatten() {
                    slots.insert(
                        py_str(s.get("slotId").unwrap_or(&Value::Null)),
                        s.get("menuItemId").cloned().unwrap_or(Value::Null),
                    );
                }
                kb.insert(bid, Value::Object(slots));
            }
            self.d["shortcuts"] = Value::Object(kb);
        }
        let kb = self.d["shortcuts"].as_object_mut().expect("shortcuts");
        for bid in [&src, &dst] {
            if PREMIUM.contains(&bid.as_str()) && !kb.contains_key(bid) {
                kb.insert(bid.clone(), Value::Object(Map::new()));
            }
        }
        if item.is_empty()
            || (!dst.is_empty() && !kb.contains_key(&dst))
            || (!src.is_empty() && !kb.contains_key(&src))
        {
            return false;
        }
        let sfrom = py_str(f.get("slotIdFrom").unwrap_or(&Value::Null));
        let stock = py_str(f.get("slotIdTo").unwrap_or(&Value::Null));
        let moved = !src.is_empty()
            && kb
                .get(&src)
                .and_then(|m| m.get(&sfrom))
                .and_then(Value::as_str)
                == Some(item.as_str());
        if moved && let Some(m) = kb.get_mut(&src).and_then(Value::as_object_mut) {
            m.shift_remove(&sfrom);
        }
        if !dst.is_empty() {
            let old = kb
                .get(&dst)
                .and_then(|m| m.get(&stock))
                .cloned()
                .unwrap_or(Value::Null);
            if let Some(m) = kb.get_mut(&dst).and_then(Value::as_object_mut) {
                m.insert(stock.clone(), json!(item));
            }
            let old_s = old.as_str().unwrap_or("");
            if moved
                && !old_s.is_empty()
                && old_s != item
                && let Some(m) = kb.get_mut(&src).and_then(Value::as_object_mut)
            {
                m.insert(sfrom.clone(), json!(old_s));
            }
        }
        self.mark_dirty();
        true
    }

    /// The ship's look: the design worn, otherwise the ship itself (`ship_look`).
    pub fn ship_look(&self, sid: Option<&str>) -> String {
        let s = self.ship(sid);
        s.get("design")
            .and_then(Value::as_str)
            .filter(|d| !d.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| s["lootId"].as_str().unwrap_or("").to_string())
    }
}

#[cfg(test)]
mod place_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ship_items_and_item_places() {
        let d = json!({"ships": {"1": {
            "lootId": "ship_liberator", "active_config": "1",
            "configs": {"1": {"laser": [10, 11]}, "2": {"laser": [10]}},
            "drone_config": {"1": {"9": [12]}},
            "drone_design": {"2": {"9": {"design": 13}}},
            "pet_config": {"1": {"gears": [14]}}
        }}});
        let p = Profile::from_value("x.json", d);
        assert_eq!(p.ship_items(Some("1"), Some("1")), vec![10, 11, 12, 14]);
        assert_eq!(p.ship_items(Some("1"), Some("2")), vec![10, 13]);
        let places = p.item_places();
        assert_eq!(places[&10].0, "1");
        assert_eq!(
            places[&10].1.iter().cloned().collect::<Vec<_>>(),
            vec!["1", "2"]
        );
        assert_eq!(places[&11].1.iter().cloned().collect::<Vec<_>>(), vec!["1"]);
        assert_eq!(places[&12].1.iter().cloned().collect::<Vec<_>>(), vec!["1"]);
        assert_eq!(places[&13].1.iter().cloned().collect::<Vec<_>>(), vec!["2"]);
        assert_eq!(places[&14].1.iter().cloned().collect::<Vec<_>>(), vec!["1"]);
    }
}
