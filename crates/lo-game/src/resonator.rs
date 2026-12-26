//! Xeno Resonators (`resonator.py`), first part: the configuration table, the inventory batches and the refusals of
//! Intensify (upgrade) and of the effect operations. The successes (random ship bonus, effect rolls) come next.

use crate::bundles::Msg;
use crate::items::ItemData;
use crate::ship_module::ShipModules;
use crate::shop::Shop;
use lo_core::pyrandom::Random;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};

const BATCH: usize = 100;

pub struct Resonator {
    /// `items_o6.json`'s `resonator`.
    pub d: Value,
    /// `client_items.json` `items`: the resonator models and the ships' names.
    pub client_items: Value,
}

/// `effect_value`: an attribute's value at a tier, in percent.
fn effect_value(e: &Value, tier: i64) -> f64 {
    let all = e["values"].as_array().into_iter().flatten();
    let v: Vec<f64> = all.filter_map(Value::as_f64).collect();
    let Some([start, cap, step]) = v.last_chunk::<3>() else {
        return 0.0;
    };
    let steps = (tier - 1) as f64;
    if e["name"] == "adhesion" {
        // it falls with the tier: start, floor, step
        return (v[0] - v[2] * steps).max(v[1]) / 100.0;
    }
    (start + steps * step).min(*cap) / 100.0
}

impl Resonator {
    pub fn load(data: &GameData) -> Result<Resonator, String> {
        let d = data
            .raw("items_o6.json")
            .map_err(|e| format!("items_o6.json: {e}"))?;
        let client_items = data
            .raw("client_items.json")
            .map_err(|e| format!("client_items.json: {e}"))?;
        Ok(Resonator {
            d: d["resonator"].clone(),
            client_items,
        })
    }

    pub fn is_item(&self, loot: &str) -> bool {
        self.d["items"].get(loot).is_some()
    }

    pub(crate) fn kind_of(&self, loot: &str) -> Option<&str> {
        self.d["items"].get(loot)?.get("type")?.as_str()
    }

    fn level_of(&self, loot: &str) -> i64 {
        self.d["items"]
            .get(loot)
            .and_then(|v| v.get("level"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    pub(crate) fn loot_of(&self, kind: &str, level: i64) -> Option<String> {
        self.d["items"]
            .as_object()?
            .iter()
            .find(|(_, v)| v["type"].as_str() == Some(kind) && v["level"].as_i64() == Some(level))
            .map(|(k, _)| k.clone())
    }

    /// `config_result`: `XenoResonatorConfigResult` (the whole table).
    pub fn config(&self) -> Msg {
        let mut gems: Vec<Value> = Vec::new();
        for (kind, tid) in self.d["kinds"].as_object().into_iter().flatten() {
            let mut levels: Vec<(i64, Value)> = self.d["levels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| Some((r["level"].as_i64()?, r.clone())))
                .collect();
            levels.sort_by_key(|(l, _)| *l);
            let level_mods: Vec<Value> = levels
                .iter()
                .map(|(lv, r)| {
                    json!({
                        "_": "XenoResonatorLevelConfigModule",
                        "level": lv,
                        "lootId": self.loot_of(kind, *lv),
                        "damageBasisPoints": r["damage_bp"],
                        "effectChanceBasisPoints": r["effect_chance_bp"],
                        "upgradeSuccessBasisPoints": r["upgrade_success_bp"],
                    })
                })
                .collect();
            let effects: Vec<Value> = self.d["effects"][kind]
                .as_array()
                .into_iter()
                .flatten()
                .map(|e| {
                    json!({
                        "_": "XenoResonatorEffectConfigModule",
                        "effect": e["effect"],
                        "weight": e["weight"],
                        "maxLv": e["max_level"],
                        "values": e["values"],
                        "materialLootId": e["material"],
                    })
                })
                .collect();
            gems.push(json!({
                "_": "XenoResonatorGemConfigModule",
                "type": tid,
                "levels": level_mods,
                "effects": effects,
            }));
        }
        (
            "XenoResonatorConfigResult".to_string(),
            json!({"status": 1, "gems": gems}),
        )
    }

    /// `resonators(p)`: the item ids of the resonators in the inventory, sorted.
    fn resonators(&self, p: &Profile) -> Vec<i64> {
        let mut ids: Vec<i64> = p.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, l)| l.as_str().is_some_and(|l| self.is_item(l)))
            .filter_map(|(i, _)| i.parse().ok())
            .collect();
        ids.sort_unstable();
        ids
    }

    /// `inventory`: `XenoResonatorInventoryResult` batches (at most 100 each).
    #[allow(clippy::too_many_arguments)]
    pub fn inventory(
        &self,
        shop: &Shop,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        rng: &mut Random,
    ) -> Vec<Msg> {
        let hm = p.hangar_map();
        let rows: Vec<Value> = self
            .resonators(p)
            .into_iter()
            .map(|iid| {
                let loot = p.d["items"][iid.to_string()]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                shop.hangar_item(
                    items,
                    modules,
                    p,
                    rng,
                    iid,
                    &loot,
                    1,
                    hm.get(&iid).copied().unwrap_or(0),
                    None,
                )
            })
            .collect();
        let n = rows.len().div_ceil(BATCH).max(1);
        (0..n)
            .map(|k| {
                (
                    "XenoResonatorInventoryResult".to_string(),
                    json!({
                        "status": 1,
                        "batchIndex": k,
                        "batchCount": n,
                        "items": rows[k * BATCH..((k + 1) * BATCH).min(rows.len())].to_vec(),
                    }),
                )
            })
            .collect()
    }

    /// `state`: the resonator's record in the profile.
    fn state<'a>(&self, p: &'a Profile, iid: i64) -> Option<&'a serde_json::Map<String, Value>> {
        p.d.get("resonators")?.get(iid.to_string())?.as_object()
    }

    /// `strike_mods`: what the active Strike Resonator changes in the drive's field, in percent, by name.
    pub fn strike_mods(&self, p: &mut Profile, rng: &mut Random) -> Vec<(String, f64)> {
        let fitted: Vec<i64> = {
            let config = p.config(None, None);
            let ids = config.get("xeno_resonators");
            let ids = ids.and_then(Value::as_array).into_iter().flatten();
            ids.filter_map(Value::as_i64).collect()
        };
        let loot =
            |p: &Profile, iid: i64| p.d["items"][iid.to_string()].as_str().map(str::to_string);
        let strike = fitted.into_iter().filter_map(|i| Some((i, loot(p, i)?)));
        let Some((iid, loot)) = strike
            .filter(|(_, l)| self.kind_of(l) == Some("strike"))
            .last()
        else {
            return Vec::new();
        };
        self.ensure(p, iid, rng);
        let rows = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let level = self.level_of(&loot);
        let row = rows(&self.d["levels"]);
        let row = row.iter().find(|r| r["level"].as_i64() == Some(level));
        let bp = row.and_then(|r| r["damage_bp"].as_f64()).unwrap_or(0.0);
        let mut out = vec![("damage".to_string(), bp / 100.0)];
        let model = self.model(p.ship(None)["lootId"].as_str().unwrap_or(""));
        let Some(st) = self.state(p, iid) else {
            return out;
        };
        let whole = |k: &str| st.get(k).and_then(Value::as_i64).unwrap_or(0);
        if whole("ship") != 0 && whole("ship") == model {
            out.push(("ship".to_string(), whole("ship_bp") as f64 / 100.0));
        }
        let effects = rows(&self.d["effects"]["strike"]);
        let known = effects
            .iter()
            .find(|e| e["effect"].as_i64() == Some(whole("effect")));
        if let Some(e) = known {
            let tier = st.get("tier").and_then(Value::as_i64).unwrap_or(1);
            let name = e["name"].as_str().unwrap_or("").to_string();
            out.push((name, effect_value(e, tier)));
        }
        out
    }

    /// `_model`: the client's model id of a ship item.
    fn model(&self, loot: &str) -> i64 {
        self.client_items["items"]
            .get(loot)
            .and_then(|i| i.get("model"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    /// `roll_ship`: the Singularity Drive bonus of a new Strike resonator -> (model id, basis points).
    fn roll_ship(&self, rng: &mut Random) -> (i64, i64) {
        let b = &self.d["ship_bonus"];
        let ships: Vec<String> = b["ships"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let bp = b
            .get("bp")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let lo = bp.first().and_then(Value::as_i64).unwrap_or(0);
        let hi = bp.get(1).and_then(Value::as_i64).unwrap_or(0);
        let step = b.get("step").and_then(Value::as_i64).unwrap_or(1).max(1);
        let ship = rng.choice(&ships).clone();
        (
            self.model(&ship),
            // Python's `randrange` with a step
            lo + step * rng.randrange(0, (hi - lo) / step + 1),
        )
    }

    /// `ensure`: the record; a resonator without one gets its ship bonus (Strike). Pre-release records are replaced.
    fn ensure(&self, p: &mut Profile, iid: i64, rng: &mut Random) {
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !self.is_item(&loot) {
            return;
        }
        let old =
            p.d.get("resonators")
                .and_then(|r| r.get(iid.to_string()))
                .cloned();
        let stale = old.as_ref().is_none_or(|st| st.get("attribute").is_some());
        if stale {
            let (ship, bp) = if self.kind_of(&loot) == Some("strike") {
                self.roll_ship(rng)
            } else {
                (0, 0)
            };
            if p.d.get("resonators").and_then(Value::as_object).is_none() {
                p.d["resonators"] = json!({});
            }
            if let Some(m) = p.d["resonators"].as_object_mut() {
                m.insert(
                    iid.to_string(),
                    json!({"effect": 0, "tier": 0, "ship": ship, "ship_bp": if ship != 0 { bp } else { 0 }}),
                );
            }
            p.mark_dirty();
        }
    }

    /// `ext_attributes`: the hangar rows of the record.
    fn ext_attributes(&self, p: &mut Profile, iid: i64, rng: &mut Random) -> Vec<Value> {
        self.ensure(p, iid, rng);
        let st = self.state(p, iid).cloned().unwrap_or_default();
        let effect = st.get("effect").and_then(Value::as_i64).unwrap_or(0);
        let tier = if effect != 0 {
            st.get("tier").and_then(Value::as_i64).unwrap_or(0)
        } else {
            0
        };
        let mut rows: Vec<(String, String)> = vec![
            ("xenoEffectId".into(), effect.to_string()),
            ("xenoEffectLevel".into(), tier.to_string()),
            ("xenoLocked".into(), "False".into()),
        ];
        let ship = st.get("ship").and_then(Value::as_i64).unwrap_or(0);
        let bp = st.get("ship_bp").and_then(Value::as_i64).unwrap_or(0);
        if ship != 0 && bp != 0 {
            rows.push(("xenoShipId".into(), ship.to_string()));
            rows.push(("xenoShipDamageBasisPoints".into(), bp.to_string()));
        }
        rows.into_iter()
            .map(|(k, v)| json!({"_": "TupleTwoModule", "param0": k, "param1": v}))
            .collect()
    }

    /// `hangar_fields`: the level and the record's rows in the hangar item.
    pub fn hangar_fields(
        &self,
        p: &mut Profile,
        iid: i64,
        loot: &str,
        rng: &mut Random,
    ) -> Vec<(String, Value)> {
        vec![
            ("level".into(), json!(self.level_of(loot))),
            (
                "extAttributes".into(),
                json!(self.ext_attributes(p, iid, rng)),
            ),
        ]
    }

    /// `modifiers_str`: empty for the resonators (the tooltip uses the ext attributes).
    pub fn modifiers_str(&self) -> String {
        String::new()
    }

    /// `random_effect`: a weighted attribute row of the type.
    fn random_effect(&self, kind: &str, rng: &mut Random) -> Value {
        let rows: Vec<Value> = self.d["effects"][kind]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let weights: Vec<f64> = rows
            .iter()
            .map(|e| {
                let w = e.get("weight").and_then(Value::as_f64).unwrap_or(0.0);
                if w > 0.0 { w } else { 1.0 }
            })
            .collect();
        if rows.is_empty() {
            return Value::Null;
        }
        rng.choices(&rows, &weights, 1)
            .into_iter()
            .next()
            .unwrap_or(Value::Null)
    }

    /// `upgrade`: Intensify; the four materials are consumed, the main goes up on a success.
    #[allow(clippy::too_many_arguments)]
    pub fn upgrade(
        &self,
        shop: &Shop,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let main = f.get("mainItemId").and_then(Value::as_i64).unwrap_or(0);
        let result = |st: i64, old: i64, new: i64, used: Vec<f64>| {
            (
                "XenoResonatorUpgradeResult".to_string(),
                json!({"status": st, "mainItemId": main, "oldLevel": old, "newLevel": new,
                       "consumedItemIds": used}),
            )
        };
        let loot = p.d["items"]
            .get(main.to_string())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let equipped = p.equipped_ids();
        let free = p.d["items"].get(main.to_string()).is_some() && !equipped.contains(&main);
        if !self.is_item(&loot) || !free {
            log(&format!(
                "   Xeno Intensify: main {main} is not a free resonator"
            ));
            return vec![result(3, 0, 0, Vec::new())];
        }
        let kind = self.kind_of(&loot).unwrap_or("").to_string();
        let lv = self.level_of(&loot);
        let mats: Vec<i64> = f
            .get("materialItemIds")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect();
        let mut seen: Vec<i64> = Vec::new();
        for m in mats {
            if !seen.contains(&m) {
                seen.push(m);
            }
        }
        let count = self.d["material_count"].as_i64().unwrap_or(0);
        let ok = |i: i64| {
            i != main
                && p.d["items"].get(i.to_string()).is_some()
                && p.d["items"][i.to_string()].as_str() == Some(loot.as_str())
                && !equipped.contains(&i)
        };
        let target = lv + 1;
        let level_row = self.d["levels"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["level"].as_i64() == Some(target))
            .cloned();
        let Some(level_row) = level_row else {
            log(&format!(
                "   Xeno Intensify: invalid materials {seen:?} for {loot}"
            ));
            return vec![result(3, lv, lv, Vec::new())];
        };
        if seen.len() as i64 != count || !seen.iter().all(|i| ok(*i)) {
            log(&format!(
                "   Xeno Intensify: invalid materials {seen:?} for {loot}"
            ));
            return vec![result(3, lv, lv, Vec::new())];
        }
        let win = rng.random() * 10000.0 < level_row["upgrade_success_bp"].as_f64().unwrap_or(0.0);
        for i in &seen {
            if let Some(m) = p.d["items"].as_object_mut() {
                m.shift_remove(&i.to_string());
            }
            if let Some(m) = p.d.get_mut("resonators").and_then(Value::as_object_mut) {
                m.shift_remove(&i.to_string());
            }
        }
        if win {
            let new_loot = self.loot_of(&kind, target).unwrap_or_default();
            if let Some(m) = p.d["items"].as_object_mut() {
                m.insert(main.to_string(), json!(new_loot));
            }
        }
        p.mark_dirty();
        self.ensure(p, main, rng);
        let mut gained: Option<Value> = None;
        let has_effect = self
            .state(p, main)
            .and_then(|st| st.get("effect"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            != 0;
        if win
            && !has_effect
            && rng.random() * 10000.0 < level_row["effect_chance_bp"].as_f64().unwrap_or(0.0)
        {
            let e = self.random_effect(&kind, rng);
            if e.is_object() {
                let effect = e.get("effect").and_then(Value::as_i64).unwrap_or(0);
                if let Some(st) = p.d["resonators"]
                    .get_mut(main.to_string())
                    .and_then(Value::as_object_mut)
                {
                    st.insert("effect".into(), json!(effect));
                    st.insert("tier".into(), json!(1));
                }
                p.mark_dirty();
                gained = Some(e);
            }
        }
        let new_loot = self.loot_of(&kind, target).unwrap_or_default();
        let shown = if win {
            new_loot
        } else {
            "failed (main kept)".into()
        };
        log(&format!(
            "   Xeno Intensify: {loot} + 4 -> {shown}{}",
            gained
                .as_ref()
                .and_then(|e| e.get("name"))
                .and_then(Value::as_str)
                .map(|n| format!(" + {n}"))
                .unwrap_or_default()
        ));
        let mut msgs = vec![result(
            if win { 1 } else { 2 },
            lv,
            if win { target } else { lv },
            seen.iter().map(|i| *i as f64).collect(),
        )];
        // item_msgs([main], mats): the removed instances, then the main's row if it is fitted
        msgs.extend(seen.iter().map(|i| {
            (
                "InventoryItemRemovedCommand".to_string(),
                json!({"itemId": i}),
            )
        }));
        msgs.extend(shop.item_updates(items, modules, p, rng, &[main]));
        let key = if win {
            "xeno_resonator_upgrade_success"
        } else {
            "xeno_resonator_upgrade_failed"
        };
        let (n, m) = items.stm(key, &[]);
        msgs.push((n, m));
        if gained.is_some() {
            let (n, m) = items.stm("xeno_resonator_activated", &[]);
            msgs.push((n, m));
        }
        msgs
    }

    /// `effect`: Activate / Select / Calibrate on a max-level resonator.
    #[allow(clippy::too_many_arguments)]
    pub fn effect(
        &self,
        shop: &Shop,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let iid = f.get("itemId").and_then(Value::as_i64).unwrap_or(0);
        let op = f.get("operation").and_then(Value::as_i64).unwrap_or(0);
        let material = f
            .get("materialLootId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let result = |st: i64, e: i64, t: i64| {
            (
                "XenoResonatorEffectResult".to_string(),
                json!({"status": st, "operation": op, "itemId": iid, "effect": e, "effectLevel": t}),
            )
        };
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !self.is_item(&loot) {
            return vec![result(2, 0, 0)];
        }
        let max_level = self.d["levels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["level"].as_i64())
            .max()
            .unwrap_or(0);
        if self.level_of(&loot) < max_level {
            return vec![result(3, 0, 0)];
        }
        if p.equipped_ids().contains(&iid) {
            return vec![result(4, 0, 0)];
        }
        let kind = self.kind_of(&loot).unwrap_or("").to_string();
        self.ensure(p, iid, rng);
        let st = self.state(p, iid).cloned().unwrap_or_default();
        let cur_effect = st.get("effect").and_then(Value::as_i64).unwrap_or(0);
        let cur_tier = st.get("tier").and_then(Value::as_i64).unwrap_or(0);
        let find_effect = |effect: i64| -> Option<Value> {
            self.d["effects"][&kind]
                .as_array()
                .into_iter()
                .flatten()
                .find(|e| e["effect"].as_i64() == Some(effect))
                .cloned()
        };
        let cur = if cur_effect != 0 {
            find_effect(cur_effect)
        } else {
            None
        };
        let (need, new, tier, text): (String, Option<Value>, i64, &str) = match op {
            1 => {
                if let Some(c) = &cur {
                    return vec![result(5, c["effect"].as_i64().unwrap_or(0), cur_tier)];
                }
                (
                    self.d["chips"]["activation"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                    Some(self.random_effect(&kind, rng)),
                    1,
                    "xeno_resonator_activated",
                )
            }
            2 => {
                let by = self.d["effects"][&kind]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|e| e["material"].as_str() == Some(material.as_str()))
                    .cloned();
                let Some(e) = by else {
                    return vec![result(7, 0, 0)];
                };
                let t = if cur.is_some() { cur_tier.max(1) } else { 1 };
                let max = e["max_level"].as_i64().unwrap_or(0);
                (
                    material.clone(),
                    Some(e),
                    t.min(max),
                    "xeno_resonator_selected",
                )
            }
            3 => {
                let Some(c) = &cur else {
                    return vec![result(6, 0, 0)];
                };
                let max = c["max_level"].as_i64().unwrap_or(0);
                if cur_tier >= max {
                    return vec![result(8, c["effect"].as_i64().unwrap_or(0), cur_tier)];
                }
                (
                    self.d["chips"]["calibration"]
                        .as_str()
                        .unwrap_or("")
                        .to_string(),
                    Some(c.clone()),
                    cur_tier + 1,
                    "xeno_resonator_calibrated",
                )
            }
            _ => return vec![result(10, 0, 0)],
        };
        let have = p.resource(&need) as i64;
        if have < 1 {
            return vec![result(9, cur_effect, cur_tier)];
        }
        crate::ranks::add_resource(items, p, &need, -1);
        let Some(new) = new else {
            return vec![result(7, 0, 0)];
        };
        let effect_id = new["effect"].as_i64().unwrap_or(0);
        if let Some(st) = p.d["resonators"]
            .get_mut(iid.to_string())
            .and_then(Value::as_object_mut)
        {
            st.insert("effect".into(), json!(effect_id));
            st.insert("tier".into(), json!(tier));
        }
        p.mark_dirty();
        log(&format!(
            "   Xeno effect {}: {loot} -> {} tier {tier} ({need})",
            match op {
                1 => "activate",
                2 => "select",
                _ => "calibrate",
            },
            new["name"].as_str().unwrap_or("")
        ));
        let mut msgs = vec![result(1, effect_id, tier)];
        // item_msgs([iid], [], [need]): the resource's counter, then the resonator's row
        let rid = shop.item_id(p, &need);
        let count = crate::inventory::count(items, p, &need);
        msgs.push(shop.inv_item(p, rid, &need, count, 0, None));
        msgs.push(Shop::pack(vec![
            shop.hangar_item(items, modules, p, rng, rid, &need, count, 0, None),
        ]));
        msgs.extend(shop.item_updates(items, modules, p, rng, &[iid]));
        let (n, m) = items.stm(text, &[]);
        msgs.push((n, m));
        msgs
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &self,
        name: &str,
        f: &Value,
        shop: &Shop,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        rng: &mut Random,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        match name {
            "XenoResonatorConfigRequest" => Some(vec![self.config()]),
            "XenoResonatorInventoryRequest" => Some(self.inventory(shop, items, modules, p, rng)),
            "XenoResonatorUpgradeRequest" => {
                Some(self.upgrade(shop, items, modules, p, rng, f, log))
            }
            "XenoResonatorEffectRequest" => Some(self.effect(shop, items, modules, p, rng, f, log)),
            _ => None,
        }
    }
}
