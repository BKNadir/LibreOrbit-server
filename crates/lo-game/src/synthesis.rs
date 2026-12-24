//! Synthesis (`synthesis.py`), first part: the recipe list (cannons, drives, the Star Up tab, the Assemblies and the
//! Resonator tab) and the empty inventory command; the item request only refuses an unknown recipe.

use crate::bundles::Msg;
use crate::items::ItemData;
use crate::resonator::Resonator;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};

const INSTANCE: [&str; 3] = ["equipment_", "drone_", "pet_"];
/// `EXTRA_COUNT`: profile key of the Assembly recipes' counters.
const EXTRA_COUNT: &str = "extra_recipe_counter";

/// `TABLE_KEY` / `TABLE_KEYS`: a table's text key; the Midas tab's keys are lowercase (client 1.1.120).
fn table_key(table: &str) -> String {
    match table {
        "table_4" => "synthesis_table_4".to_string(),
        t => format!("Synthesis_{t}"),
    }
}

/// A tab's table: its name and the recipes it lists.
type Table<'a> = (String, Vec<&'a Value>);
/// A tab: its group and its tables.
type Group<'a> = (String, Vec<Table<'a>>);

/// The inventory update closure the session binds (`inventory.update_msgs`).
type Updates<'a> =
    dyn FnMut(&mut Profile, &mut lo_core::pyrandom::Random, &[String], &[i64]) -> Vec<Msg> + 'a;

pub struct Synthesis {
    /// `particle.json`'s `synthesis` (recipes, buttons, ship ids).
    d: Value,
    /// `items_o6.json`'s `extra_recipes` (the Assemblies tab).
    extra: Value,
    /// `SOURCES`: the loot ids that can be selected as inputs.
    sources: std::collections::HashSet<String>,
}

impl Synthesis {
    pub fn load(data: &GameData) -> Result<Synthesis, String> {
        let d = data
            .raw("particle.json")
            .map_err(|e| format!("particle.json: {e}"))?["synthesis"]
            .clone();
        let extra = data
            .raw("items_o6.json")
            .map_err(|e| format!("items_o6.json: {e}"))?["extra_recipes"]
            .clone();
        let mut sources = std::collections::HashSet::new();
        for r in d["recipes"].as_array().into_iter().flatten() {
            if let Some(i) = r["input"].as_str() {
                sources.insert(i.to_string());
            }
        }
        for r in extra["recipes"].as_array().into_iter().flatten() {
            for k in r["inputs"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, _)| k)
            {
                if INSTANCE.iter().any(|p| k.starts_with(p)) {
                    sources.insert(k.clone());
                }
            }
        }
        Ok(Synthesis { d, extra, sources })
    }

    /// `module`: one Synthesis row.
    fn module(&self, r: &Value) -> Value {
        let mut costs: Vec<Value> = Vec::new();
        let star = r["input_star"].as_i64().unwrap_or(0);
        let amount = r["count"].as_i64().unwrap_or(0);
        for _ in 0..amount {
            costs.push(json!({
                "_": "SynthesisCostLootCommand",
                "lootId": r["input"],
                "amount": 1,
                "star": star,
                "certain": true,
            }));
        }
        for (k, v) in r["charge"].as_object().into_iter().flatten() {
            costs.push(json!({
                "_": "SynthesisCostLootCommand",
                "lootId": k,
                "amount": v,
                "star": 0,
                "certain": false,
            }));
        }
        let ship = r["ship"]
            .as_str()
            .and_then(|s| self.d["ship_ids"].get(s))
            .cloned()
            .unwrap_or(json!(0));
        json!({
            "_": "SynthesisModuleCommand",
            "star": r["star"],
            "moduleGroupType": table_key(r["table"].as_str().unwrap_or("")),
            "lootId": r["target"],
            "costs": costs,
            "affectedShip": ship,
        })
    }

    fn extra_module(&self, r: &Value) -> Value {
        let mut costs: Vec<Value> = Vec::new();
        for (loot, n) in r["inputs"].as_object().into_iter().flatten() {
            let n = n.as_i64().unwrap_or(0);
            if INSTANCE.iter().any(|p| loot.starts_with(p)) {
                for _ in 0..n {
                    costs.push(json!({
                        "_": "SynthesisCostLootCommand", "lootId": loot, "amount": 1,
                        "star": 0, "certain": true,
                    }));
                }
            } else {
                costs.push(json!({
                    "_": "SynthesisCostLootCommand", "lootId": loot, "amount": n,
                    "star": 0, "certain": false,
                }));
            }
        }
        json!({
            "_": "SynthesisModuleCommand",
            "star": r["star"],
            "moduleGroupType": self.extra["table"],
            "lootId": r["target"],
            "costs": costs,
            "affectedShip": 0,
        })
    }

    /// `list_cmd`: `SynthesisListCommand` (the tabs, their tables and the rows).
    pub fn list_cmd(&self, resonator: &Resonator) -> Msg {
        let mut groups: Vec<Group<'_>> = Vec::new();
        for r in self.d["recipes"].as_array().into_iter().flatten() {
            let group = r["group"].as_str().unwrap_or("").to_string();
            let table = r["table"].as_str().unwrap_or("").to_string();
            let gi = match groups.iter().position(|(g, _)| *g == group) {
                Some(i) => i,
                None => {
                    groups.push((group.clone(), Vec::new()));
                    groups.len() - 1
                }
            };
            let ti = match groups[gi].1.iter().position(|(t, _)| *t == table) {
                Some(i) => i,
                None => {
                    groups[gi].1.push((table.clone(), Vec::new()));
                    groups[gi].1.len() - 1
                }
            };
            groups[gi].1[ti].1.push(r);
        }
        let mut out: Vec<Value> = Vec::new();
        for (g, mut tables) in groups {
            tables.sort_by(|a, b| a.0.cmp(&b.0));
            let module_list: Vec<Value> = tables
                .into_iter()
                .map(|(t, rows)| {
                    json!({
                        "_": "SynthesisModuleListCommand",
                        "moduleListGroupType": table_key(&t),
                        "modules": rows.iter().map(|r| self.module(r)).collect::<Vec<_>>(),
                    })
                })
                .collect();
            let button = if g == "star" {
                "synthesis_cannon_star_promote"
            } else {
                "Synthesis_button"
            };
            out.push(json!({
                "_": "SynthesisGroupCommand",
                "button": button,
                "group": self.d["buttons"].get(&g),
                "moduleList": module_list,
            }));
        }
        out.push(resonator.synthesis_group());
        let extra_modules: Vec<Value> = self.extra["recipes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| self.extra_module(r))
            .collect();
        out.push(json!({
            "_": "SynthesisGroupCommand",
            "button": "Synthesis_button",
            "group": self.extra["group"],
            "moduleList": [{
                "_": "SynthesisModuleListCommand",
                "moduleListGroupType": self.extra["table"],
                "modules": extra_modules,
            }],
        }));
        ("SynthesisListCommand".to_string(), json!({"groups": out}))
    }

    /// `cost_loots`: the resources the window shows a "held" count for (except money).
    fn cost_loots(&self) -> Vec<String> {
        let mut out: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for r in self.d["recipes"].as_array().into_iter().flatten() {
            out.extend(
                r["charge"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, _)| k.clone()),
            );
        }
        for r in self.extra["recipes"].as_array().into_iter().flatten() {
            out.extend(
                r["inputs"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| !INSTANCE.iter().any(|p| k.starts_with(p)))
                    .map(|(k, _)| k.clone()),
            );
        }
        out.into_iter()
            .filter(|l| !l.starts_with("currency_"))
            .collect()
    }

    /// `free_items`: the selected items' source instances (not fitted, not being upgraded).
    fn free_items(&self, p: &Profile) -> Vec<i64> {
        let eq = p.equipped_ids();
        let mut ids: Vec<(i64, String)> = p.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.parse::<i64>().ok()?, v.as_str()?.to_string())))
            .collect();
        ids.sort_by_key(|(i, _)| *i);
        ids.into_iter()
            .filter(|(i, loot)| {
                self.sources.contains(loot)
                    && !eq.contains(i)
                    && !crate::upgrades::busy(p, *i, false)
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// `inventory_cmds`: the window's list (the source instances and the held cost resources).
    fn inventory_cmds(
        &self,
        shop: &crate::shop::Shop,
        items: &ItemData,
        modules: &crate::ship_module::ShipModules,
        particle: &crate::particle::Particle,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
    ) -> Vec<Msg> {
        let _ = particle;
        let mut list: Vec<Value> = Vec::new();
        for iid in self.free_items(p) {
            let loot = p.d["items"]
                .get(iid.to_string())
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            list.push(shop.hangar_item(items, modules, p, rng, iid, &loot, 1, 0, None));
        }
        for loot in self.cost_loots() {
            let n = crate::inventory::count(items, p, &loot);
            if n > 0 {
                let iid = shop.item_id(p, &loot);
                list.push(shop.hangar_item(items, modules, p, rng, iid, &loot, n, 0, None));
            }
        }
        let cmd = |lst: Vec<Value>| {
            (
                "SynthesisInventoryCommand".to_string(),
                json!({"equipmentInventoryItems": lst, "remove": false}),
            )
        };
        if list.len() == 1 {
            vec![cmd(Vec::new()), cmd(list)]
        } else {
            vec![cmd(list)]
        }
    }

    fn recipe(&self, target: &str, star: i64) -> Option<Value> {
        self.d["recipes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["target"].as_str() == Some(target) && r["star"].as_i64() == Some(star))
            .cloned()
    }

    fn extra_recipe(&self, target: &str, star: i64) -> Option<Value> {
        self.extra["recipes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["target"].as_str() == Some(target) && r["star"].as_i64() == Some(star))
            .cloned()
    }

    /// `fail`: the error text and the window's list again.
    #[allow(clippy::too_many_arguments)]
    fn fail(
        &self,
        shop: &crate::shop::Shop,
        items: &ItemData,
        modules: &crate::ship_module::ShipModules,
        particle: &crate::particle::Particle,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        why: &str,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        log(&format!("   Synthesis failed: {why}"));
        let (n, m) = items.legacy("0|A|STM|Synthesis_error");
        let mut out = vec![(n.to_string(), m)];
        out.extend(self.inventory_cmds(shop, items, modules, particle, p, rng));
        out
    }

    /// `synth`: a Synthesis or Star Up recipe.
    #[allow(clippy::too_many_arguments)]
    fn synth(
        &self,
        f: &Value,
        shop: &crate::shop::Shop,
        items: &ItemData,
        modules: &crate::ship_module::ShipModules,
        particle: &crate::particle::Particle,
        settings: &lo_core::settings::Settings,
        resonator: &Resonator,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        updates: &mut Updates<'_>,
        reward: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let id = f.get("synthesisId").and_then(Value::as_str).unwrap_or("");
        let parts: Vec<&str> = id.split('|').collect();
        let target = parts.first().copied().unwrap_or("");
        let star: i64 = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
        if let Some(r) = self.extra_recipe(target, star) {
            let ids: Vec<i64> = f
                .get("itemIds")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                })
                .collect();
            return self.extra(
                &r, &ids, shop, items, modules, particle, resonator, p, rng, updates, reward, log,
            );
        }
        let Some(r) = self.recipe(target, star) else {
            return self.fail(
                shop,
                items,
                modules,
                particle,
                p,
                rng,
                &format!("no recipe ({id})"),
                log,
            );
        };
        let input = r["input"].as_str().unwrap_or("").to_string();
        let input_star = r["input_star"].as_i64().unwrap_or(0);
        let count = r["count"].as_i64().unwrap_or(0) as usize;
        let free: std::collections::HashSet<i64> = self.free_items(p).into_iter().collect();
        let ok = |particle: &crate::particle::Particle, p: &Profile, i: i64| {
            free.contains(&i)
                && p.d["items"].get(i.to_string()).and_then(Value::as_str) == Some(&input)
                && particle
                    .state(p, i)
                    .and_then(|st| st.get("star"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    == input_star
        };
        let mut seen = std::collections::HashSet::new();
        let mut ids: Vec<i64> = f
            .get("itemIds")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| {
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
            .filter(|i| seen.insert(*i) && ok(particle, p, *i))
            .collect();
        if ids.len() < count {
            // the fork's `sorted(..., key=level)` over its set of free items: ties keep the ascending item id
            let mut rest: Vec<i64> = self
                .free_items(p)
                .into_iter()
                .filter(|i| ok(particle, p, *i) && !ids.contains(i))
                .collect();
            rest.sort_by_key(|i| crate::particle::Particle::level(p, *i));
            ids.extend(rest.into_iter().take(count - ids.len()));
        }
        if ids.len() < count {
            return self.fail(
                shop,
                items,
                modules,
                particle,
                p,
                rng,
                &format!("not enough {input} ({}/{count})", ids.len()),
                log,
            );
        }
        ids.truncate(count);
        let charge: Vec<(String, i64)> = r["charge"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.as_i64().unwrap_or(0)))
            .collect();
        let charge_names: Vec<String> = charge.iter().map(|(k, _)| k.clone()).collect();
        if crate::inventory::spend(items, p, &charge, "buy_SPECIAL", "synthesis").is_none() {
            return self.fail(
                shop,
                items,
                modules,
                particle,
                p,
                rng,
                &format!("cost not covered ({})", py_value(&r["charge"])),
                log,
            );
        }
        let share = self.d["refund"].as_f64().unwrap_or(0.0);
        let mut refund: Vec<(String, i64)> = Vec::new();
        for iid in &ids {
            for (k, v) in particle.upgrade_returns(items, settings, p, *iid, share) {
                match refund.iter_mut().find(|(a, _)| *a == k) {
                    Some(row) => row.1 += v,
                    None => refund.push((k, v)),
                }
            }
        }
        for iid in &ids {
            if let Some(m) = p.d["items"].as_object_mut() {
                m.shift_remove(&iid.to_string());
            }
            if let Some(m) = p.d.get_mut("particle").and_then(Value::as_object_mut) {
                m.shift_remove(&iid.to_string());
            }
            if let Some(m) = p.d.get_mut("upgrade_level").and_then(Value::as_object_mut) {
                m.shift_remove(&iid.to_string());
            }
        }
        p.mark_dirty();
        let new_star = r["star"].as_i64().unwrap_or(0);
        let target_loot = r["target"].as_str().unwrap_or("").to_string();
        let new = particle.create(p, &target_loot, rng, new_star);
        let mut msgs: Vec<Msg> = ids
            .iter()
            .map(|iid| {
                (
                    "InventoryItemRemovedCommand".to_string(),
                    json!({"itemId": iid}),
                )
            })
            .collect();
        msgs.extend(updates(p, rng, &charge_names, &[]));
        msgs.push(shop.inv_item(p, new, &target_loot, 1, 0, None));
        msgs.push(crate::shop::Shop::pack(vec![shop.hangar_item(
            items,
            modules,
            p,
            rng,
            new,
            r["target"].as_str().unwrap_or(""),
            1,
            0,
            None,
        )]));
        for (k, v) in &refund {
            msgs.extend(reward(p, k, *v));
        }
        log(&format!(
            "   Synthesis: {} x {} -> {}{} (cost {}{})",
            ids.len(),
            input,
            r["target"].as_str().unwrap_or(""),
            if new_star != 0 {
                format!(" {new_star} star")
            } else {
                String::new()
            },
            py_value(&r["charge"]),
            if refund.is_empty() {
                String::new()
            } else {
                format!(
                    ", refund {}",
                    py_value(&json!(
                        refund
                            .iter()
                            .cloned()
                            .collect::<std::collections::BTreeMap<_, _>>()
                    ))
                )
            }
        ));
        let (n, m) = items.legacy(&format!(
            "0|LM|ST|LOT|{}|1",
            r["target"].as_str().unwrap_or("")
        ));
        msgs.push((n.to_string(), m));
        msgs.extend(self.inventory_cmds(shop, items, modules, particle, p, rng));
        msgs.push(modules.list_cmd(items, settings, particle, p, rng));
        msgs
    }

    /// `extra`: an Assembly-tab recipe (the selected instances and resources spent, the output via the reward path).
    #[allow(clippy::too_many_arguments)]
    fn extra(
        &self,
        r: &Value,
        ids: &[i64],
        shop: &crate::shop::Shop,
        items: &ItemData,
        modules: &crate::ship_module::ShipModules,
        particle: &crate::particle::Particle,
        resonator: &Resonator,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        updates: &mut Updates<'_>,
        reward: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let recipe = r["recipe"].as_str().unwrap_or("");
        let done =
            p.d.get(EXTRA_COUNT)
                .and_then(|c| c.get(recipe))
                .and_then(Value::as_i64)
                .unwrap_or(0);
        if let Some(max) = r.get("max_count").and_then(Value::as_i64)
            && done >= max
        {
            return self.fail(
                shop,
                items,
                modules,
                particle,
                p,
                rng,
                &format!("{recipe} at most {max} times"),
                log,
            );
        }
        let free: std::collections::HashSet<i64> = self.free_items(p).into_iter().collect();
        let mut chosen: Vec<i64> = Vec::new();
        for (loot, n) in r["inputs"].as_object().into_iter().flatten() {
            if !INSTANCE.iter().any(|p| loot.starts_with(p)) {
                continue;
            }
            let n = n.as_i64().unwrap_or(0) as usize;
            let mut ok: Vec<i64> = Vec::new();
            for i in ids {
                if free.contains(i)
                    && p.d["items"].get(i.to_string()).and_then(Value::as_str)
                        == Some(loot.as_str())
                    && !ok.contains(i)
                {
                    ok.push(*i);
                }
            }
            let mut rest: Vec<i64> = free
                .iter()
                .copied()
                .filter(|i| {
                    p.d["items"].get(i.to_string()).and_then(Value::as_str) == Some(loot.as_str())
                        && !ok.contains(i)
                })
                .collect();
            rest.sort_unstable();
            ok.extend(rest);
            if ok.len() < n {
                return self.fail(
                    shop,
                    items,
                    modules,
                    particle,
                    p,
                    rng,
                    &format!("not enough {loot} ({}/{n})", ok.len()),
                    log,
                );
            }
            chosen.extend(ok.into_iter().take(n));
        }
        let rest: Vec<(String, i64)> = r["inputs"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| !INSTANCE.iter().any(|p| k.starts_with(p)))
            .map(|(k, v)| (k.clone(), v.as_i64().unwrap_or(0)))
            .collect();
        let rest_names: Vec<String> = rest.iter().map(|(k, _)| k.clone()).collect();
        if !rest.is_empty()
            && crate::inventory::spend(items, p, &rest, "buy_SPECIAL", "assembly").is_none()
        {
            return self.fail(
                shop,
                items,
                modules,
                particle,
                p,
                rng,
                &format!("cost not covered ({})", py_value(&r["inputs"])),
                log,
            );
        }
        for i in &chosen {
            if let Some(m) = p.d["items"].as_object_mut() {
                m.shift_remove(&i.to_string());
            }
        }
        if p.d.get(EXTRA_COUNT).and_then(Value::as_object).is_none() {
            p.d[EXTRA_COUNT] = json!({});
        }
        if let Some(c) = p.d[EXTRA_COUNT].as_object_mut() {
            c.insert(recipe.to_string(), json!(done + 1));
        }
        p.mark_dirty();
        let mut msgs: Vec<Msg> = chosen
            .iter()
            .map(|iid| {
                (
                    "InventoryItemRemovedCommand".to_string(),
                    json!({"itemId": iid}),
                )
            })
            .collect();
        msgs.extend(updates(p, rng, &rest_names, &[]));
        msgs.extend(reward(
            p,
            r["target"].as_str().unwrap_or(""),
            r["count"].as_i64().unwrap_or(0),
        ));
        log(&format!(
            "   Synthesis (Assembly): {} -> {} x{}",
            py_value(&r["inputs"]),
            r["target"].as_str().unwrap_or(""),
            r["count"].as_i64().unwrap_or(0)
        ));
        msgs.push(self.list_cmd(resonator));
        msgs.extend(self.inventory_cmds(shop, items, modules, particle, p, rng));
        msgs
    }

    /// `handle`: the list, the inventory and the item request.
    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &self,
        name: &str,
        f: &Value,
        shop: &crate::shop::Shop,
        items: &ItemData,
        modules: &crate::ship_module::ShipModules,
        particle: &crate::particle::Particle,
        settings: &lo_core::settings::Settings,
        resonator: &Resonator,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        updates: &mut Updates<'_>,
        reward: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        if name == "SynthesisInventoryRequest" {
            let mut out = vec![self.list_cmd(resonator)];
            out.extend(self.inventory_cmds(shop, items, modules, particle, p, rng));
            return Some(out);
        }
        if name == "SynthesisItemRequest" {
            return Some(self.synth(
                f, shop, items, modules, particle, settings, resonator, p, rng, updates, reward,
                log,
            ));
        }
        None
    }
}

/// Python's `repr` of a JSON value (the synthesis log lines).
fn py_value(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => (if *b { "True" } else { "False" }).into(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => format!("'{s}'"),
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(py_value).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", py_value(&json!(k)), py_value(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

impl Resonator {
    /// `synthesis_group`: the Resonator tab (Intensify) of the Synthesis window.
    pub fn synthesis_group(&self) -> Value {
        let s = &self.d["synthesis"];
        let mut lists: Vec<Value> = Vec::new();
        for kind in self.d["kinds"].as_object().into_iter().flatten() {
            let table = s["tables"].get(kind.0);
            let mut levels: Vec<i64> = self.d["levels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r["level"].as_i64())
                .filter(|l| *l > 1)
                .collect();
            levels.sort_unstable();
            let modules: Vec<Value> = levels
                .into_iter()
                .map(|lv| {
                    json!({
                        "_": "SynthesisModuleCommand",
                        "lootId": self.loot_of(kind.0, lv),
                        "star": 0,
                        "moduleGroupType": table,
                        "costs": [],
                        "affectedShip": 0,
                    })
                })
                .collect();
            lists.push(json!({
                "_": "SynthesisModuleListCommand",
                "moduleListGroupType": table,
                "modules": modules,
            }));
        }
        json!({
            "_": "SynthesisGroupCommand",
            "button": s["button"],
            "group": s["group"],
            "moduleList": lists,
        })
    }
}
