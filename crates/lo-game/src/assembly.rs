//! Assembly (`assembly.py`): the recipes and their states. Ported: the list of visible recipes with their status, the
//! build (materials spent, timer started), skip, select and the window's filter. Collecting a result goes through
//! `shop.reward`, which is not ported yet: the collect requests are left unanswered.
//!
//! The login list is not sent yet — `season.current_end` (six season-timed recipes) and the Upgrade tab
//! (`upgrades.py`) take part in it — so the recorded `AssemblyRecipeContentModule` stays in the login bundle.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::inventory;
use crate::items::ItemData;
use crate::ranks;
use crate::shop::Shop;
use lo_core::settings::{Settings, truthy};
use lo_data::GameData;
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Map, Value, json};

/// The inventory updates a build or a skip needs (the session's `inventory.update_msgs`).
pub type Updates<'a> =
    dyn Fn(&mut Profile, &mut lo_core::pyrandom::Random, &[String], &[i64]) -> Vec<Msg> + 'a;

/// `NO_LIMIT`: the recipe can be built without a usage limit.
pub const NO_LIMIT: &str = "ALWAYS_USABLE";
/// Recipes that give a leveled P.E.T. gear or protocol give level 4 (`PET_LEVEL`).
pub const PET_LEVEL: i64 = 4;
const SKIP_U_PER_MIN: i64 = 1;
const UNLOCK_TRUE: [&str; 1] = ["recipe_blueprint-immunizer-cpu"];
/// The other recipe unlocked by a condition (`UNLOCK`): the Kronos gate has been finished.
const UNLOCK_SPARTAN: &str = "recipe_blueprint-spartan";
const NO_SOURCE: [&str; 1] = ["resource_collectable_flower-token"];
const CHAMPION: &str = "resource_collectable_champion-token";
const TEST: &str = "recipe_recipe-test";
pub const FILTER_TYPES: [i64; 3] = [2, 1, 0];
pub const ALL_FILTERS: [&str; 11] = [
    "ships_and_designs",
    "ammunition",
    "weapons",
    "pet",
    "generators",
    "drones",
    "extras",
    "boosters",
    "hardware",
    "modules",
    "techs",
];

pub struct Assembly {
    /// `recipes.json` (the recipes).
    pub t: Value,
    /// The world's recipes for the client plugin ([`client_overrides`]).
    overrides: Vec<String>,
}

/// `client_overrides`: the world's changed and new recipes for the client plugin (`Recipes.cs`), which keeps its own recipe data.
/// `0|OOR|reset` restores it, then one `0|OOR|set|<recipe>|<seconds>|<ingredients>|<results>` per recipe that differs.
fn client_overrides(base: &Value, t: &Value) -> Vec<String> {
    let mut out = vec!["0|OOR|reset".to_string()];
    for (k, r) in t["recipes"].as_object().into_iter().flatten() {
        let b = base["recipes"].get(k);
        if b.is_none_or(|b| {
            ["duration_sec", "parts", "result"]
                .iter()
                .any(|f| r[*f] != b[*f])
        }) {
            out.push(format!(
                "0|OOR|set|{k}|{}|{}|{}",
                num(&r["duration_sec"]).unwrap_or(0.0) as i64,
                crate::upgrades::pairs(&r["parts"]),
                crate::upgrades::pairs(&r["result"])
            ));
        }
    }
    out
}

impl Assembly {
    pub fn load(data: &GameData) -> Result<Assembly, String> {
        let base = data
            .raw("recipes.json")
            .map_err(|e| format!("recipes.json: {e}"))?;
        // with the world's changes (World Editor > Assembly: changed and new recipes)
        let t = data
            .load("recipes.json")
            .map_err(|e| format!("recipes.json: {e}"))?;
        let overrides = client_overrides(&base, &t);
        Ok(Assembly { t, overrides })
    }

    /// What the client plugin is told at login: the world's recipes, then its upgrade levels and bonuses.
    pub fn client_lines<'a>(&'a self, items: &'a ItemData) -> impl Iterator<Item = &'a str> {
        self.overrides
            .iter()
            .chain(&items.upgrade_overrides)
            .map(String::as_str)
    }

    fn recipes(&self) -> &Map<String, Value> {
        self.t["recipes"].as_object().expect("recipes")
    }

    pub fn recipe(&self, key: &str) -> Option<&Value> {
        self.recipes().get(key)
    }

    fn state<'a>(&self, p: &'a mut Profile) -> &'a mut Map<String, Value> {
        let d = p.d.as_object_mut().expect("profile");
        let a = d
            .entry("assembly")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("assembly");
        for (k, v) in [
            ("production", json!({})),
            ("counter", json!({})),
            ("daily", json!({})),
            ("seen", json!([])),
            ("filters", json!({})),
        ] {
            a.entry(k).or_insert(v);
        }
        a
    }

    /// `UNLOCK`'s condition: the Kronos gate has been built (`gates.gates.kronos.done`).
    fn kronos_done(p: &Profile) -> bool {
        p.d.get("gates")
            .and_then(|g| g.get("gates"))
            .and_then(|g| g.get("kronos"))
            .and_then(|k| k.get("done"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            > 0
    }

    /// `visible`: the recorded recipes in the save's order, then the held draft recipes, the unlocked ones, the event
    /// recipes and those with a production in progress.
    pub fn visible(&self, p: &mut Profile, cal: &EventCalendar, now: f64) -> Vec<String> {
        let mut out: Vec<String> = self
            .recipes()
            .iter()
            .filter(|(k, r)| r.get("recorded").is_some() && !k.starts_with(TEST))
            .map(|(k, _)| k.clone())
            .collect();
        out.sort_by_key(|k| {
            self.recipes()[k]
                .get("recorded")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        });
        let mut extra: Vec<String> = self
            .recipes()
            .iter()
            .filter(|(_, r)| {
                r.get("recorded").is_none()
                    && r.get("visibility").and_then(Value::as_str) == Some("ONLY_WHEN_OWNED")
            })
            .filter(|(k, _)| p.resource(k) > 0.0)
            .map(|(k, _)| k.clone())
            .collect();
        out.append(&mut extra);
        for k in [UNLOCK_SPARTAN, UNLOCK_TRUE[0]] {
            let ok = k == UNLOCK_TRUE[0] || Self::kronos_done(p);
            if ok && !out.iter().any(|x| x == k) {
                out.push(k.to_string());
            }
        }
        let mut seen: std::collections::HashSet<String> = out.iter().cloned().collect();
        for k in self.event_recipes(p, cal, now) {
            if seen.insert(k.clone()) {
                out.push(k);
            }
        }
        let production: Vec<String> = self.state(p)["production"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        let mut tail: Vec<String> = production
            .into_iter()
            .filter(|k| self.recipe(k).is_some() && !seen.contains(k))
            .collect();
        tail.sort();
        out.extend(tail);
        out
    }

    /// `event_recipes`: the recipes not recorded that the player may see now.
    fn event_recipes(&self, p: &mut Profile, cal: &EventCalendar, now: f64) -> Vec<String> {
        let active: std::collections::BTreeSet<String> = cal.active(now);
        // every event currency, and those of the running events or held by the player
        let mut currency: std::collections::HashSet<String> = cal
            .event_keys()
            .iter()
            .flat_map(|k| {
                cal.event(k)
                    .and_then(|e| e.data.get("currency"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
            })
            .filter_map(|l| l.as_str().map(str::to_string))
            .collect();
        currency.insert(CHAMPION.to_string());
        let mut cur: std::collections::HashSet<String> = active
            .iter()
            .flat_map(|k| {
                cal.event(k)
                    .and_then(|e| e.data.get("currency"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
            })
            .filter_map(|l| l.as_str().map(str::to_string))
            .collect();
        cur.extend(currency.iter().filter(|l| p.resource(l) > 0.0).cloned());
        let all_currency = currency;
        let run = self.chromin_recipes(cal, now);
        let chromin: std::collections::HashSet<String> = cal
            .event("chromin")
            .and_then(|e| e.data.get("currency"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let mut out = Vec::new();
        for (k, r) in self.recipes() {
            let parts: std::collections::HashSet<String> = r["parts"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(l, _)| l.clone())
                .collect();
            if r.get("recorded").is_some()
                || UNLOCK_TRUE.contains(&k.as_str())
                || k == UNLOCK_SPARTAN
                || k.starts_with(TEST)
                || parts.iter().any(|l| NO_SOURCE.contains(&l.as_str()))
            {
                continue;
            }
            if let Some(run) = &run
                && parts.intersection(&chromin).next().is_some()
                && !run.contains(k)
            {
                continue;
            }
            let touches_currency = parts.iter().any(|l| all_currency.contains(l));
            if parts.intersection(&cur).next().is_some() || !touches_currency {
                out.push(k.clone());
            }
        }
        out.sort();
        out
    }

    /// `chromin_recipes`: the running Chromin Rush run's recipes, or `None`.
    fn chromin_recipes(
        &self,
        cal: &EventCalendar,
        now: f64,
    ) -> Option<std::collections::HashSet<String>> {
        let span = cal.period("chromin", now)?;
        let runs = cal
            .event("chromin")?
            .data
            .get("run_recipes")?
            .as_object()?
            .clone();
        if runs.is_empty() {
            return None;
        }
        let start = lo_core::pytime::localtime(span.0 as i64)?.at.date();
        for k in 0..40 {
            let d = (start - chrono::Duration::days(364 * k))
                .format("%Y-%m-%d")
                .to_string();
            if let Some(list) = runs.get(&d) {
                return Some(
                    list.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                );
            }
        }
        None
    }

    /// `recipe_event`: the active event the recipe's currency belongs to.
    fn recipe_event(&self, r: &Value, cal: &EventCalendar, now: f64) -> Option<String> {
        let parts: std::collections::HashSet<&str> = r["parts"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(l, _)| l.as_str())
            .collect();
        cal.active(now).into_iter().find(|k| {
            cal.event(k)
                .and_then(|e| e.data.get("currency"))
                .and_then(Value::as_array)
                .is_some_and(|c| {
                    c.iter()
                        .filter_map(Value::as_str)
                        .any(|l| parts.contains(l))
                })
        })
    }

    /// `period_of`: the event's start day for an event recipe, otherwise the calendar day.
    fn period_of(&self, r: &Value, cal: &EventCalendar, now: f64) -> String {
        let ev = self.recipe_event(r, cal, now);
        let start = ev.as_deref().and_then(|e| cal.period(e, now)).map(|s| s.0);
        match start {
            Some(s) => format!("{}:{}", ev.unwrap_or_default(), day(s)),
            None => day(now),
        }
    }

    fn used_today(&self, p: &mut Profile, key: &str, cal: &EventCalendar, now: f64) -> i64 {
        let r = self.recipe(key).cloned().unwrap_or(json!({}));
        let period = self.period_of(&r, cal, now);
        let g = self.state(p)["daily"].get(key).cloned();
        match g.and_then(|v| v.as_array().cloned()) {
            Some(a)
                if a.first()
                    .and_then(Value::as_str)
                    .is_some_and(|s| s == period) =>
            {
                a.get(1).and_then(Value::as_i64).unwrap_or(0)
            }
            _ => 0,
        }
    }

    fn limit_left(&self, p: &mut Profile, key: &str, cal: &EventCalendar, now: f64) -> Option<i64> {
        let r = self.recipe(key).cloned().unwrap_or(json!({}));
        let usage = r.get("usage").and_then(Value::as_str).unwrap_or(NO_LIMIT);
        if usage == NO_LIMIT {
            return None;
        }
        if usage == "USABLE_ONCE" {
            let n = self.state(p)["counter"]
                .get(key)
                .and_then(Value::as_i64)
                .unwrap_or(0);
            return Some((1 - n).max(0));
        }
        let cap = if usage == "USABLE_ONCE_PER_SCHEDULE" || usage == "USABLE_ONCE_PER_DAY" {
            1
        } else {
            r.get("max_count").and_then(Value::as_i64).unwrap_or(1)
        };
        Some((cap - self.used_today(p, key, cal, now)).max(0))
    }

    /// `owns_results`: every unique result of the recipe is already owned.
    fn owns_results(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        key: &str,
    ) -> bool {
        let r = self.recipe(key).cloned().unwrap_or(json!({}));
        let result: Vec<String> = r["result"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(l, _)| l.clone())
            .collect();
        if result
            .iter()
            .any(|l| items.e["drones"].get(l).is_some() && shop.drone_slots(items, p, l) <= 0)
        {
            return true;
        }
        let unique: Vec<&String> = result.iter().filter(|l| unique_loot(items, l)).collect();
        !unique.is_empty()
            && unique
                .iter()
                .all(|l| shop.owned_unique(items, settings, p, l))
    }

    /// `status` (the `AssemblyRecipe*StatusModule` of the recipe).
    #[allow(clippy::too_many_arguments)]
    pub fn status(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        cal: &EventCalendar,
        key: &str,
        now: f64,
    ) -> Value {
        let b = self.state(p)["production"].get(key).cloned();
        if let Some(b) = b {
            let end = b.get("end_time").and_then(Value::as_f64).unwrap_or(0.0);
            if now < end {
                return json!({
                    "_": "AssemblyRecipeBuildStatusModule",
                    "buildAmount": b["count"],
                    "remainingTimeMillis": ((end - now) * 1000.0) as i64,
                    "prevBuildCount": b["previous"],
                });
            }
            return json!({
                "_": "AssemblyRecipeReadyToCollectStatusModule",
                "prevBuildCount": b["previous"],
                "buildAmount": b["count"],
            });
        }
        let left = self.limit_left(p, key, cal, now);
        if left != Some(0) && self.owns_results(shop, items, settings, p, key) {
            return json!({"_": "AssemblyRecipeUnavailableStatusModule", "type": 0});
        }
        if left == Some(0) {
            let usage = self
                .recipe(key)
                .and_then(|r| r["usage"].as_str())
                .unwrap_or(NO_LIMIT);
            let kind = if usage == "USABLE_ONCE"
                || usage == "USABLE_ONCE_PER_SCHEDULE"
                || usage == "USABLE_ONCE_PER_DAY"
            {
                1
            } else {
                2
            };
            return json!({"_": "AssemblyRecipeUnavailableStatusModule", "type": kind});
        }
        // isNew is always false: the client sorts the Available recipes with the new ones first
        // (AssemblyRecipeModel.Sort: status type, then isNew, then the first output item), and
        // AssemblyRecipeSelectRequest clears isNew on click, so every click re-sorted the list and the
        // recipe under the cursor jumped away. The marker is cosmetic; upgrades.rs sends false too.
        json!({
            "_": "AssemblyRecipeAvailableStatusModule",
            "currentBuildCount": self.build_count(p, key, cal, now),
            "isNew": false,
        })
    }

    fn build_count(&self, p: &mut Profile, key: &str, cal: &EventCalendar, now: f64) -> i64 {
        let r = self.recipe(key).cloned().unwrap_or(json!({}));
        let usage = r.get("usage").and_then(Value::as_str).unwrap_or(NO_LIMIT);
        if usage == NO_LIMIT {
            return 0;
        }
        if usage == "USABLE_ONCE" {
            return self.state(p)["counter"]
                .get(key)
                .and_then(Value::as_i64)
                .unwrap_or(0);
        }
        self.used_today(p, key, cal, now)
    }

    /// `cost`: the materials of `amount` productions (CostScalingFactor).
    fn cost(
        &self,
        p: &mut Profile,
        key: &str,
        amount: i64,
        cal: &EventCalendar,
        settings: &Settings,
        now: f64,
    ) -> Vec<(String, i64)> {
        if settings.switch("assembly_free") {
            return Vec::new();
        }
        let r = self.recipe(key).cloned().unwrap_or(json!({}));
        let scale = r.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
        let f = if scale != 1.0 {
            scale.powi(self.used_today(p, key, cal, now) as i32)
        } else {
            1.0
        };
        r["parts"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(l, n)| {
                (
                    l.clone(),
                    (n.as_f64().unwrap_or(0.0) * f * amount as f64 - 1e-9).ceil() as i64,
                )
            })
            .collect()
    }

    /// `update`: `AssemblyRecipeStatusUpdateCommand`.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        cal: &EventCalendar,
        key: &str,
        target: i64,
        now: f64,
    ) -> Msg {
        (
            "AssemblyRecipeStatusUpdateCommand".to_string(),
            json!({
                "targetItemId": target,
                "status": self.status(shop, items, settings, p, cal, key, now),
                "lootId": key,
            }),
        )
    }

    /// `build`: the materials are spent and the timer started.
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        cal: &EventCalendar,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
        rng: &mut lo_core::pyrandom::Random,
        updates: &Updates<'_>,
    ) -> Option<Vec<Msg>> {
        let key = f["recipeLootId"].as_str().unwrap_or("").to_string();
        let mut amount = f["amount"].as_i64().unwrap_or(1).max(1);
        let Some(r) = self.recipe(&key).cloned() else {
            return Some(Vec::new());
        };
        let visible = self.visible(p, cal, now);
        if !visible.iter().any(|k| k == &key) || self.state(p)["production"].get(&key).is_some() {
            log(&format!(
                "   Assembly: cannot produce {key} ({})",
                if self.state(p)["production"].get(&key).is_some() {
                    "in progress"
                } else {
                    "not visible"
                }
            ));
            return Some(vec![
                self.update(shop, items, settings, p, cal, &key, 0, now),
            ]);
        }
        if self.owns_results(shop, items, settings, p, &key) {
            log(&format!("   Assembly: {key} - the result is already owned"));
            return Some(vec![
                self.update(shop, items, settings, p, cal, &key, 0, now),
            ]);
        }
        if let Some(left) = self.limit_left(p, &key, cal, now) {
            amount = amount.min(left);
        }
        if amount <= 0 || (!r["stackable"].as_bool().is_some_and(|b| b) && amount > 1) {
            amount = i64::from(amount > 0);
        }
        if amount <= 0 {
            return Some(vec![
                self.update(shop, items, settings, p, cal, &key, 0, now),
            ]);
        }
        let need = self.cost(p, &key, amount, cal, settings, now);
        let need_map: std::collections::BTreeMap<String, i64> = need.iter().cloned().collect();
        // Python's dict: the missing ones in the recipe's order
        let miss: Vec<(String, i64)> = need
            .iter()
            .filter_map(|(l, n)| {
                let have = inventory::count(items, p, l);
                (have < *n).then(|| (l.clone(), *n - have))
            })
            .collect();
        if !miss.is_empty() {
            log(&format!(
                "   Assembly: not enough materials {key} x{amount} (missing {{{}}})",
                miss.iter()
                    .map(|(l, n)| format!("'{l}': {n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            let in_use: Vec<String> = miss
                .iter()
                .filter(|(l, _)| {
                    l.starts_with("ship_")
                        && inventory::client_count(items, p, l) >= *need_map.get(l).unwrap_or(&0)
                })
                .map(|(l, _)| l.clone())
                .collect();
            let mut msgs = Vec::new();
            if !in_use.is_empty() {
                let (name, line) = items.legacy("0|A|STM|assembly_warning_ship_in_use");
                msgs.push((name.to_string(), line));
            }
            msgs.push(self.update(shop, items, settings, p, cal, &key, 0, now));
            return Some(msgs);
        }
        let removed = inventory::spend(items, p, &need, "buy_SPECIAL", &key)?;
        let end = now
            + settings.duration(r["duration_sec"].as_i64().unwrap_or(0), Some("assembly")) as f64;
        {
            let st = self.state(p);
            st["production"][key.as_str()] = json!({
                "count": amount,
                "end_time": end,
                "previous": st.get("counter").and_then(|c| c.get(&key)).and_then(Value::as_i64).unwrap_or(0),
            });
            let seen = st["seen"].as_array_mut().expect("seen");
            if !seen.iter().any(|x| x.as_str() == Some(key.as_str())) {
                seen.push(json!(key));
            }
            let usage = r["usage"].as_str().unwrap_or(NO_LIMIT);
            let scale = r["scale"].as_f64().unwrap_or(1.0);
            if usage != NO_LIMIT || scale != 1.0 {
                let used = self.used_today(p, &key, cal, now) + amount;
                let period = self.period_of(&r, cal, now);
                let st = self.state(p);
                st["daily"][key.as_str()] = json!([period, used]);
            }
            p.mark_dirty();
        }
        p.ach("assembly_build", json!({"recipe": key, "count": amount}));
        log(&format!(
            "   Assembly: {key} x{amount} started ({} s; {} materials)",
            r["duration_sec"].as_i64().unwrap_or(0),
            need.len()
        ));
        let loots: Vec<String> = need.iter().map(|(l, _)| l.clone()).collect();
        let mut msgs = updates(p, rng, &loots, &removed);
        msgs.push(self.update(
            shop,
            items,
            settings,
            p,
            cal,
            &key,
            f["targetItemId"].as_i64().unwrap_or(0),
            now,
        ));
        Some(msgs)
    }

    /// `skip`: the remaining time paid in uridium.
    #[allow(clippy::too_many_arguments)]
    pub fn skip(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        cal: &EventCalendar,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
        rng: &mut lo_core::pyrandom::Random,
        updates: &Updates<'_>,
    ) -> Option<Vec<Msg>> {
        let key = f["recipeLootId"].as_str().unwrap_or("").to_string();
        let b = self.state(p)["production"].get(&key).cloned();
        let Some(b) = b.filter(|b| now < b["end_time"].as_f64().unwrap_or(0.0)) else {
            return Some(if self.recipe(&key).is_some() {
                vec![self.update(shop, items, settings, p, cal, &key, 0, now)]
            } else {
                Vec::new()
            });
        };
        let price = (((b["end_time"].as_f64().unwrap_or(0.0) - now) / 60.0).ceil() as i64
            * SKIP_U_PER_MIN)
            .max(1);
        let need: Vec<(String, i64)> = vec![("currency_uridium".to_string(), price)];
        let need_map: std::collections::BTreeMap<String, i64> = need.iter().cloned().collect();
        if !inventory::missing(items, p, &need_map).is_empty() {
            log(&format!(
                "   Assembly: not enough uridium to skip ({price})"
            ));
            return Some(vec![
                self.update(shop, items, settings, p, cal, &key, 0, now),
            ]);
        }
        let removed = inventory::spend(items, p, &need, "buy_SPECIAL", &key)?;
        {
            let st = self.state(p);
            if let Some(b) = st["production"].get_mut(&key) {
                b["end_time"] = json!(now);
            }
            p.mark_dirty();
        }
        log(&format!("   Assembly: {key} time skipped ({price} U)"));
        let mut msgs = updates(p, rng, &["currency_uridium".to_string()], &removed);
        msgs.push(self.update(shop, items, settings, p, cal, &key, 0, now));
        Some(msgs)
    }

    /// `collect`: a finished production's result is given (`AssemblyCollectRequest`).
    #[allow(clippy::too_many_arguments)]
    pub fn collect(
        &self,
        shop: &Shop,
        items: &ItemData,
        modules: &crate::ship_module::ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: &EventCalendar,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        menu: &Map<String, Value>,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        let key = f["recipeLootId"].as_str().unwrap_or("").to_string();
        let Some(b) = self.state(p)["production"].get(&key).cloned() else {
            return Some(if self.recipe(&key).is_some() {
                vec![self.update(shop, items, settings, p, cal, &key, 0, now)]
            } else {
                Vec::new()
            });
        };
        if now < b["end_time"].as_f64().unwrap_or(0.0) {
            return Some(vec![
                self.update(shop, items, settings, p, cal, &key, 0, now),
            ]);
        }
        let count = b["count"].as_i64().unwrap_or(1);
        {
            let st = self.state(p);
            if let Some(pr) = st["production"].as_object_mut() {
                pr.shift_remove(&key);
            }
            let cur = st["counter"].get(&key).and_then(Value::as_i64).unwrap_or(0);
            st["counter"][key.as_str()] = json!(cur + count);
            p.mark_dirty();
        }
        let result = self.recipe(&key).cloned().unwrap_or(json!({}))["result"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let mut msgs: Vec<Msg> = Vec::new();
        for (loot, n) in &result {
            let n = n.as_i64().unwrap_or(0) * count;
            msgs.extend(shop.reward(
                items,
                modules,
                skills,
                settings,
                Some(cal),
                p,
                rng,
                menu,
                loot,
                n,
                PET_LEVEL,
                now,
                log,
            )?);
        }
        p.ach("assembly_collect", json!({"recipe": key, "count": count}));
        let first = result.keys().next().cloned().unwrap_or_default();
        ranks::note(
            p,
            if count > 1 {
                "his_assembly_recipe_collected_multi"
            } else {
                "his_assembly_recipe_collected"
            },
            &first,
            count,
            Some(now),
        );
        log(&format!(
            "   Assembly: {key} x{count} collected ({})",
            result.keys().cloned().collect::<Vec<_>>().join(", ")
        ));
        msgs.push(self.update(
            shop,
            items,
            settings,
            p,
            cal,
            &key,
            f["targetItemId"].as_i64().unwrap_or(0),
            now,
        ));
        Some(msgs)
    }

    /// `collect_all`: every finished production the client asks for (`AssemblyCollectAllRequest`).
    #[allow(clippy::too_many_arguments)]
    pub fn collect_all(
        &self,
        shop: &Shop,
        items: &ItemData,
        modules: &crate::ship_module::ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: &EventCalendar,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        menu: &Map<String, Value>,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        let mut msgs: Vec<Msg> = Vec::new();
        for c in f["allRequests"].as_array().into_iter().flatten() {
            let key = c["lootId"]
                .as_str()
                .or_else(|| c["recipeLootId"].as_str())
                .unwrap_or("");
            // the Upgrade tab's recipes are not ported
            if !self.recipe(key).is_some() {
                return None;
            }
            let g = json!({
                "recipeLootId": key,
                "targetItemId": c["targetId"].as_i64().or_else(|| c["targetItemId"].as_i64()).unwrap_or(0),
            });
            msgs.extend(self.collect(
                shop, items, modules, skills, settings, cal, p, rng, menu, &g, now, log,
            )?);
        }
        Some(msgs)
    }

    /// `select`: the recipe is seen (isNew cleared).
    #[allow(clippy::too_many_arguments)]
    pub fn select(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        cal: &EventCalendar,
        f: &Value,
        now: f64,
    ) -> Vec<Msg> {
        let key = f["recipeLootId"].as_str().unwrap_or("").to_string();
        if self.recipe(&key).is_none() {
            return Vec::new();
        }
        let seen = self.state(p)["seen"]
            .as_array()
            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(key.as_str())));
        if seen {
            return Vec::new();
        }
        self.state(p)["seen"]
            .as_array_mut()
            .expect("seen")
            .push(json!(key));
        p.mark_dirty();
        vec![self.update(shop, items, settings, p, cal, &key, 0, now)]
    }

    /// `set_filter`: the window's filter in the profile.
    pub fn set_filter(&self, p: &mut Profile, f: &Value) {
        let ft = f["filterType"].as_i64().unwrap_or(0).to_string();
        let v = f
            .get("assemblyWindowSettingsModule")
            .cloned()
            .unwrap_or(json!({}));
        self.state(p)["filters"][ft] = v;
        p.mark_dirty();
    }

    /// `filter_msgs`: the window's three filters.
    pub fn filter_msgs(&self, p: &mut Profile) -> Vec<Msg> {
        let stored = self.state(p)["filters"].clone();
        FILTER_TYPES
            .iter()
            .map(|t| {
                let m = stored
                    .get(t.to_string())
                    .filter(|v| truthy(v))
                    .cloned()
                    .unwrap_or(json!({
                        "filterType": t,
                        "assemblyItemFilters": ALL_FILTERS,
                    }));
                let mut o = m.as_object().cloned().unwrap_or_default();
                o.shift_remove("_");
                ("AssemblyWindowSettingsModule".to_string(), Value::Object(o))
            })
            .collect()
    }
}

fn day(t: f64) -> String {
    lo_core::pytime::localtime(t.floor() as i64)
        .map_or_else(String::new, |tm| tm.at.format("%Y-%m-%d").to_string())
}

/// `unique_loot`: an item owned once (ship, design, formation, P.E.T., unique drone).
fn unique_loot(items: &ItemData, loot: &str) -> bool {
    loot.starts_with("ship_")
        || items.e["formations"].get(loot).is_some()
        || loot == items.e["pet"]["loot"].as_str().unwrap_or("")
        || items.e["drones"][loot].get("single").is_some_and(truthy)
}

impl Shop {
    /// The shop's `unique_loot` (the Assembly's usage check).
    pub fn unique_loot_of(&self, items: &ItemData, loot: &str) -> bool {
        unique_loot(items, loot)
    }
}

impl Assembly {
    /// `recorded_end`: the recorded end of a timed recipe (`season` from the profile, a number in the save) when it is
    /// still ahead and the recipe is not tied to an event currency.
    fn recorded_end(
        &self,
        r: &Value,
        p: &Profile,
        cal: &EventCalendar,
        settings: &Settings,
        now: f64,
    ) -> Option<f64> {
        let g = r.get("temporary").filter(|v| truthy(v))?;
        let currency: std::collections::HashSet<&str> = cal
            .event_keys()
            .iter()
            .flat_map(|k| {
                cal.event(k)
                    .and_then(|e| e.data.get("currency"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
            })
            .collect();
        if r["parts"]
            .as_object()
            .into_iter()
            .flatten()
            .any(|(l, _)| currency.contains(l.as_str()))
        {
            return None;
        }
        let end = if g.as_str() == Some("season") {
            let start =
                p.d.get("season")
                    .and_then(|s| s.get("start"))
                    .and_then(Value::as_f64)
                    .unwrap_or(now);
            start + settings.get("season_duration").as_f64().unwrap_or(90.0) * 86400.0
        } else {
            g.as_f64().unwrap_or(0.0)
        };
        (end > now).then_some(end)
    }

    /// `recipe`: one row of the list (its type: event, recorded timer or regular).
    #[allow(clippy::too_many_arguments)]
    fn recipe_msg(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        cal: &EventCalendar,
        key: &str,
        now: f64,
    ) -> Value {
        let r = self.recipe(key).cloned().unwrap_or(json!({}));
        let typ = if let Some(ev) = self.recipe_event(&r, cal, now) {
            json!({"_": "AssemblyRecipeTemporaryTypeModule",
                   "remainingTimeMillis": cal.time_left(&ev, now) * 1000})
        } else if let Some(end) = self.recorded_end(&r, p, cal, settings, now) {
            json!({"_": "AssemblyRecipeTemporaryTypeModule",
                   "remainingTimeMillis": ((end - now) * 1000.0) as i64})
        } else {
            json!({"_": "AssemblyRecipeRegularTypeModule"})
        };
        json!({
            "_": "AssemblyRecipeModule",
            "recipeLootId": key,
            "targetItemId": 0,
            "type": typ,
            "status": self.status(shop, items, settings, p, cal, key, now),
        })
    }

    /// `content`: the recipe list at login, then the Upgrade tab's rows.
    #[allow(clippy::too_many_arguments)]
    pub fn content(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        cal: &EventCalendar,
        now: f64,
    ) -> Msg {
        let keys = self.visible(p, cal, now);
        let mut recipes: Vec<Value> = keys
            .iter()
            .map(|k| self.recipe_msg(shop, items, settings, p, cal, k, now))
            .collect();
        recipes.extend(crate::upgrades::recipes(p, items, now));
        (
            "AssemblyRecipeContentModule".to_string(),
            json!({"recipes": recipes}),
        )
    }

    /// `login_msgs`: the list, two empty lists and the window's filters (the official server's order).
    #[allow(clippy::too_many_arguments)]
    pub fn login_msgs(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        cal: &EventCalendar,
        now: f64,
    ) -> Vec<Msg> {
        let mut out: Vec<Msg> = self
            .client_lines(items)
            .map(|line| {
                let (name, f) = items.legacy(line);
                (name.to_string(), f)
            })
            .collect();
        out.push(self.content(shop, items, settings, p, cal, now));
        for _ in 0..2 {
            out.push((
                "AssemblyRecipeContentModule".to_string(),
                json!({"recipes": []}),
            ));
        }
        out.extend(self.filter_msgs(p));
        out
    }
}
