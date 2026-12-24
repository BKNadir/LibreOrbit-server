//! Quantum Fluid Cores and the Hyperforge (`qfc.py`): the core items bound to a ship, their attributes and levels,
//! forging with Luminaflux and recycling. The hangar's fitting and the cores' effect on the ship come with the
//! equipment slots.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::items::ItemData;
use crate::shop::Shop;
use crate::skill_tree::SkillTree;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};

/// `PREFIX`: the QFC items' loot prefix.
pub const PREFIX: &str = "equipment_core_";
/// `SLOT`: the ship's config slot.
pub const SLOT: &str = "QuantumFluidCore";
/// `FORGE` / `RECYCLE`: `QuantumFluidCoreRequest.type`.
pub const FORGE: i64 = 1;
pub const RECYCLE: i64 = 2;

/// `KEYS`: the attribute names -> the ship fields they feed (`ATTR_KEYS`, factions to PvP).
fn attr_keys(attr: &str) -> &'static [&'static str] {
    match attr {
        "damage" => &["laser", "rocket"],
        "dmg_laser" => &["laser"],
        "dmg_rockets" => &["rocket"],
        "dmg_npc" => &["npc"],
        "dmg_pvp" | "damage_factions" => &["pvp"],
        "hitpoints" => &["hp"],
        "shield" => &["shield"],
        "speed" => &["speed"],
        "evasion" => &["evasion"],
        "hitchance_laser" => &["laser_hit_chance"],
        "hitchance_rocket" => &["rocket_hit_chance"],
        "experience" => &["ep"],
        "honour" => &["honor"],
        "shield_penetration" => &["shield_penetration"],
        _ => &[],
    }
}

/// The inventory update closure the session binds (`inventory.update_msgs`).
type Updates<'a> = dyn FnMut(&mut Profile, &mut Random, &[String], &[i64]) -> Vec<Msg> + 'a;

pub struct Qfc {
    /// `new_systems.json` `qfc`.
    d: Value,
    /// `client_items.json` `items` (the ships' slot counts).
    client_items: Value,
}

fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

impl Qfc {
    pub fn load(data: &GameData) -> Result<Qfc, String> {
        let d = data
            .raw("new_systems.json")
            .map_err(|e| format!("new_systems.json: {e}"))?["qfc"]
            .clone();
        let client_items = data
            .raw("client_items.json")
            .map_err(|e| format!("client_items.json: {e}"))?;
        Ok(Qfc { d, client_items })
    }

    /// `kind`: `"ax"` or `"df"`.
    fn kind(loot: &str) -> String {
        loot.chars().skip(PREFIX.len()).take(2).collect()
    }

    /// `slots`: the ship's Quantum Fluid Core slots (two by default).
    pub fn slots(&self, ship_loot: &str) -> i64 {
        self.client_items["items"]
            .get(ship_loot)
            .and_then(|i| i.get("slots"))
            .and_then(|s| s.get(SLOT))
            .and_then(Value::as_i64)
            .unwrap_or(2)
    }

    fn max_level(&self) -> i64 {
        self.d["max_level"].as_i64().unwrap_or(12)
    }

    fn lumi(&self) -> String {
        self.d["luminaflux"].as_str().unwrap_or("").to_string()
    }

    /// `state`: the QFC's record in the profile.
    pub fn state<'a>(
        &self,
        p: &'a Profile,
        iid: i64,
    ) -> Option<&'a serde_json::Map<String, Value>> {
        p.d.get("qfc")?.get(iid.to_string())?.as_object()
    }

    /// `ranges`: (first range, per-level increase, maximum) in percent.
    fn ranges(&self, loot: &str, primary: bool) -> ((f64, f64), (f64, f64), f64) {
        let interval = self.d["kinds"][loot]["interval"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let lo = num(interval.first());
        let hi = num(interval.get(1));
        let f = if primary {
            1.0
        } else {
            self.d["extra_multiplier"].as_f64().unwrap_or(1.0)
        };
        let (a, b) = (
            num(self.d["increase_multiplier"].get(0)),
            num(self.d["increase_multiplier"].get(1)),
        );
        (
            (lo * f, hi * f),
            (hi * a, hi * b),
            hi * self.d["max_multiplier"].as_f64().unwrap_or(1.0),
        )
    }

    /// `cost`: Luminaflux from `lv` to `lv + 1` (`None` at the top level).
    fn cost(&self, loot: &str, lv: i64) -> Option<i64> {
        if !(1..self.max_level()).contains(&lv) {
            return None;
        }
        let q = self.d["kinds"][loot]["quality"].as_i64().unwrap_or(1);
        self.d["upgrade_cost"][q.to_string()]
            .as_array()?
            .get((lv - 1) as usize)?
            .as_i64()
    }

    /// `echo_box`: the Echo chest dropped by a Deep Space Echoes boss level.
    pub fn echo_box(&self, level: i64) -> Option<String> {
        self.d["echo_level"]
            .get(level.to_string())
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    /// `data`: one `QuantumFluidCoreData`.
    fn data(&self, p: &Profile, iid: i64) -> Value {
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let rec = self.state(p, iid).cloned().unwrap_or_default();
        let attrs: Vec<Value> = rec
            .get("attributes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
            .filter_map(|(i, pair)| {
                let a = pair.get(0)?.as_str()?;
                let v = pair.get(1)?.as_f64()?;
                let (_, (ulo, uhi), top) = self.ranges(&loot, i == 0);
                Some(json!({
                    "_": "EquipAttributeModule",
                    "AttributeValue": (v * 100.0).round_ties_even() as i64,
                    "maxAttributeValue": (top * 100.0).round_ties_even() as i64,
                    "upMin": (ulo * 100.0).round_ties_even() as i64,
                    "upMax": (uhi * 100.0).round_ties_even() as i64,
                    "AttributeID": a,
                }))
            })
            .collect();
        let level = rec.get("level").and_then(Value::as_i64).unwrap_or(1);
        let nxt = self.cost(&loot, level);
        let max_attrs = self.d["max_attributes"].as_i64().unwrap_or(3) as usize;
        json!({
            "_": "QuantumFluidCoreData",
            "equipAttributes": attrs,
            "quality": self.d["kinds"][&loot]["quality"],
            "sellPrice": self.d["kinds"][&loot]["recycle"],
            "itemId": iid,
            "useLootId": self.lumi(),
            "shipIds": [rec.get("ship").cloned().unwrap_or(json!(""))],
            "unlock": if rec.get("attributes").and_then(Value::as_array).map_or(0, Vec::len) < max_attrs { 1 } else { 0 },
            "lv": level,
            "spendPrice": nxt.unwrap_or(0),
            "maxLv": self.max_level(),
            "lootId": loot,
        })
    }

    /// `list_cmd`: `QuantumFluidCoreDataListCommand`.
    pub fn list_cmd(&self, p: &Profile) -> Msg {
        let mut ids: Vec<i64> = p.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, l)| l.as_str().is_some_and(|l| l.starts_with(PREFIX)))
            .filter_map(|(k, _)| {
                let i = k.parse::<i64>().ok()?;
                self.state(p, i).is_some().then_some(i)
            })
            .collect();
        ids.sort_unstable();
        (
            "QuantumFluidCoreDataListCommand".to_string(),
            json!({"allModules": ids.into_iter().map(|i| self.data(p, i)).collect::<Vec<_>>()}),
        )
    }

    /// `roll_attr`: a new attribute from the pool.
    fn roll_attr(&self, loot: &str, have: &[Value], rng: &mut Random) -> Value {
        let kind = Self::kind(loot);
        let key = if have.is_empty() {
            "initial_attributes"
        } else {
            "extra_attribute"
        };
        let pool: Vec<String> = self.d[key][&kind]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .filter(|a| {
                !have
                    .iter()
                    .any(|pair| pair.get(0).and_then(Value::as_str) == Some(a.as_str()))
            })
            .collect();
        if pool.is_empty() {
            return json!(["", 0.0]);
        }
        let (lo, hi) = self.ranges(loot, have.is_empty()).0;
        let a = rng.choice(&pool).clone();
        json!([a, crate::particle::round2(rng.uniform(lo, hi))])
    }

    /// `record`: the QFC's record (bound ship, first attribute).
    fn record(
        &self,
        p: &mut Profile,
        loot: &str,
        iid: i64,
        ship: Option<&str>,
        rng: &mut Random,
        log: &dyn Fn(&str),
    ) -> i64 {
        let mut ships: Vec<String> = p.d["ships"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, s)| s.get("lootId").and_then(Value::as_str).map(str::to_string))
            .collect();
        ships.sort();
        ships.dedup();
        if ships.is_empty() {
            ships.push(
                p.d["ship"]
                    .get("lootId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            );
        }
        let ship = ship
            .map(str::to_string)
            .unwrap_or_else(|| rng.choice(&ships).clone());
        let attr = self.roll_attr(loot, &[], rng);
        if p.d.get("qfc").and_then(Value::as_object).is_none() {
            p.d["qfc"] = json!({});
        }
        if let Some(m) = p.d["qfc"].as_object_mut() {
            m.insert(
                iid.to_string(),
                json!({"ship": ship, "level": 1, "attributes": [attr]}),
            );
        }
        p.mark_dirty();
        let (a, v) = match self
            .state(p, iid)
            .and_then(|r| r["attributes"].as_array()?.first().cloned())
        {
            Some(pair) => (
                pair.get(0)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                pair.get(1).and_then(Value::as_f64).unwrap_or(0.0),
            ),
            None => (String::new(), 0.0),
        };
        log(&format!(
            "   QFC: {loot} ({}) {a} {v:.2}%",
            self.state(p, iid)
                .and_then(|r| r.get("ship"))
                .and_then(Value::as_str)
                .unwrap_or("")
        ));
        iid
    }

    /// `create`: a new QFC in the inventory.
    pub fn create(
        &self,
        p: &mut Profile,
        loot: &str,
        ship: Option<&str>,
        rng: &mut Random,
        log: &dyn Fn(&str),
    ) -> i64 {
        let iid = p.new_item(loot, 1);
        self.record(p, loot, iid, ship, rng, log)
    }

    /// `heal`: records for QFCs that have none -> the item ids.
    pub fn heal(&self, p: &mut Profile, rng: &mut Random, log: &dyn Fn(&str)) -> Vec<i64> {
        if p.d.get("qfc").and_then(Value::as_object).is_none() {
            p.d["qfc"] = json!({});
        }
        let mut done: Vec<(i64, String)> = p.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| {
                let i = k.parse::<i64>().ok()?;
                let loot = v.as_str()?.to_string();
                (loot.starts_with(PREFIX)
                    && self.d["kinds"].get(&loot).is_some()
                    && self.state(p, i).is_none())
                .then_some((i, loot))
            })
            .collect();
        done.sort_by_key(|(i, _)| *i);
        let ids: Vec<i64> = done.iter().map(|(i, _)| *i).collect();
        for (iid, loot) in done {
            self.record(p, &loot, iid, None, rng, log);
        }
        ids
    }

    /// `grant`: a QFC reward -> the item and its hangar row, the log line and the list.
    #[allow(clippy::too_many_arguments)]
    pub fn grant(
        &self,
        shop: &Shop,
        items: &ItemData,
        modules: &crate::ship_module::ShipModules,
        p: &mut Profile,
        rng: &mut Random,
        loot: &str,
        n: i64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        self.d["kinds"].get(loot)?;
        let mut msgs = Vec::new();
        for _ in 0..n {
            let iid = self.create(p, loot, None, rng, log);
            let hangar = p.hangar_map().get(&iid).copied().unwrap_or(0);
            msgs.push(shop.inv_item(p, iid, loot, 1, hangar, None));
            msgs.push(Shop::pack(vec![
                shop.hangar_item(items, modules, p, rng, iid, loot, 1, hangar, None),
            ]));
        }
        let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|{n}"));
        msgs.push((name.to_string(), line));
        msgs.push(self.list_cmd(p));
        Some(msgs)
    }

    /// `mods`: the fitted QFCs' bonuses (only on the ship they are bound to).
    pub fn mods(&self, p: &Profile, ship_loot: &str, iids: &[i64]) -> Vec<(String, f64)> {
        let mut out: Vec<(String, f64)> = Vec::new();
        for iid in iids {
            let loot = p.d["items"]
                .get(iid.to_string())
                .and_then(Value::as_str)
                .unwrap_or("");
            let Some(rec) = self.state(p, *iid) else {
                continue;
            };
            if !loot.starts_with(PREFIX)
                || rec.get("ship").and_then(Value::as_str) != Some(ship_loot)
            {
                continue;
            }
            for pair in rec
                .get("attributes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(a) = pair.get(0).and_then(Value::as_str) else {
                    continue;
                };
                let v = pair.get(1).and_then(Value::as_f64).unwrap_or(0.0);
                for k in attr_keys(a) {
                    match out.iter_mut().find(|(x, _)| x == k) {
                        Some(row) => row.1 += v / 100.0,
                        None => out.push((k.to_string(), v / 100.0)),
                    }
                }
            }
        }
        out
    }

    /// `modifiers_str`: the hangar tooltip's rows.
    pub fn modifiers_str(&self, p: &Profile, iid: i64) -> String {
        self.state(p, iid)
            .and_then(|r| r.get("attributes"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|pair| {
                let a = pair.get(0)?.as_str()?;
                let v = pair.get(1)?.as_f64()?;
                (v > 0.0).then(|| {
                    let s = format!("{v:.2}");
                    let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
                    format!("{},{}", a.to_uppercase(), s)
                })
            })
            .collect::<Vec<_>>()
            .join(";")
    }

    /// `equip_allowed`: bound ship, one QFC of each type on the ship.
    pub fn equip_allowed(
        &self,
        p: &Profile,
        iid: i64,
        ship_loot: &str,
        current: &[i64],
    ) -> Option<String> {
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("");
        let Some(rec) = self.state(p, iid) else {
            return Some("no QFC record".into());
        };
        if rec.get("ship").and_then(Value::as_str) != Some(ship_loot) {
            return Some(format!(
                "this QFC is bound to the {} ship",
                rec.get("ship").and_then(Value::as_str).unwrap_or("")
            ));
        }
        let kind = Self::kind(loot);
        for i in current.iter().filter(|i| **i != iid) {
            let other = p.d["items"]
                .get(i.to_string())
                .and_then(Value::as_str)
                .unwrap_or("");
            if other.starts_with(PREFIX) && Self::kind(other) == kind {
                return Some(format!(
                    "the ship already has a {} QFC",
                    kind.to_uppercase()
                ));
            }
        }
        None
    }

    /// `handle`: `QuantumFluidCoreRequest`.
    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &self,
        f: &Value,
        shop: &Shop,
        items: &ItemData,
        modules: &crate::ship_module::ShipModules,
        skills: &SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        updates: &mut Updates<'_>,
        reward: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let iid = f
            .get("ItemId")
            .or_else(|| f.get("itemId"))
            .map_or(0, |v| match v {
                Value::String(s) => s.parse().unwrap_or(0),
                other => other.as_i64().unwrap_or(0),
            });
        let t = match f.get("type") {
            Some(Value::Object(o)) => o.get("typeValue").and_then(Value::as_i64).unwrap_or(0),
            Some(v) => v.as_i64().unwrap_or(0),
            None => 0,
        };
        if p.d["items"].get(iid.to_string()).is_none() || self.state(p, iid).is_none() {
            log(&format!("   Hyperforge: no such QFC ({iid})"));
            return vec![self.list_cmd(p)];
        }
        if t == FORGE {
            return self.forge(
                shop, items, modules, skills, settings, cal, p, rng, updates, iid, now, log,
            );
        }
        if t == RECYCLE {
            return self.recycle(shop, items, p, rng, reward, iid, log);
        }
        vec![self.list_cmd(p)]
    }

    /// `forge`: one level with Luminaflux.
    #[allow(clippy::too_many_arguments)]
    fn forge(
        &self,
        shop: &Shop,
        items: &ItemData,
        modules: &crate::ship_module::ShipModules,
        skills: &SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        updates: &mut Updates<'_>,
        iid: i64,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let _ = (shop, modules, skills, settings, cal);
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let level = self
            .state(p, iid)
            .and_then(|r| r.get("level"))
            .and_then(Value::as_i64)
            .unwrap_or(1);
        let Some(price) = self.cost(&loot, level) else {
            let (n, m) = items.stm("msg_reroll_error_item", &[]);
            return vec![(n, m), self.list_cmd(p)];
        };
        let have = crate::inventory::count(items, p, &self.lumi());
        let need = [(self.lumi(), price)];
        if crate::inventory::spend(items, p, &need, "buy_SPECIAL", "hyperforge").is_none() {
            log(&format!(
                "   Hyperforge: not enough Luminaflux ({have} < {price})"
            ));
            let (n, m) = items.stm("ttip_not_enough_resources", &[]);
            return vec![(n, m), self.list_cmd(p)];
        }
        let unlocked = self.d["unlocked_levels"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|l| l.as_i64() == Some(level + 1));
        let max_attrs = self.d["max_attributes"].as_i64().unwrap_or(3) as usize;
        let lumi = self.lumi();
        {
            let mut have_attrs: Vec<Value> = Vec::new();
            if let Some(rec) = p.d["qfc"]
                .get_mut(iid.to_string())
                .and_then(Value::as_object_mut)
            {
                rec.insert("level".into(), json!(level + 1));
                let attrs = rec
                    .entry("attributes")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .expect("attributes");
                for (i, pair) in attrs.iter_mut().enumerate() {
                    let (_, (ulo, uhi), top) = self.ranges(&loot, i == 0);
                    if let Some(a) = pair.as_array_mut()
                        && let Some(v) = a.get(1).and_then(Value::as_f64)
                    {
                        let nv = (v + rng.uniform(ulo, uhi)).min(top);
                        a[1] = json!(crate::particle::round2(nv));
                    }
                }
                have_attrs = attrs.clone();
            }
            if unlocked && have_attrs.len() < max_attrs {
                let attr = self.roll_attr(&loot, &have_attrs, rng);
                if let Some(rec) = p.d["qfc"]
                    .get_mut(iid.to_string())
                    .and_then(Value::as_object_mut)
                {
                    rec["attributes"]
                        .as_array_mut()
                        .expect("attributes")
                        .push(attr);
                }
            }
        }
        p.mark_dirty();
        let attrs: Vec<String> = self
            .state(p, iid)
            .and_then(|r| r.get("attributes"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|pair| {
                Some(format!(
                    "{} {:.2}%",
                    pair.get(0)?.as_str()?,
                    pair.get(1)?.as_f64()?
                ))
            })
            .collect();
        log(&format!(
            "   Hyperforge: {loot} level {} ({})",
            level + 1,
            attrs.join(", ")
        ));
        let name = loot
            .replace(PREFIX, "QFC-")
            .replace('-', "")
            .to_uppercase()
            .replace("QFC", "QFC-");
        let mut msgs = updates(p, rng, &[lumi], &[]);
        let (n, m) = items.stm(
            "log_message_core_forge_finished",
            &[("%NAME%", name), ("%LEVEL%", (level + 1).to_string())],
        );
        msgs.push((n, m));
        msgs.push(self.list_cmd(p));
        // `after`: the active ship's values if the QFC is fitted (the fitting itself is not ported yet)
        let _ = (shop, modules, skills, settings, cal, now);
        msgs
    }

    /// `recycle`: the QFC goes, Luminaflux comes.
    #[allow(clippy::too_many_arguments)]
    fn recycle(
        &self,
        shop: &Shop,
        items: &ItemData,
        p: &mut Profile,
        rng: &mut Random,
        reward: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        iid: i64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if p.equipped_ids().contains(&iid) {
            log(&format!(
                "   Hyperforge: a fitted QFC cannot be recycled ({iid})"
            ));
            let (n, m) = items.stm("msg_reroll_error_item", &[]);
            return vec![(n, m), self.list_cmd(p)];
        }
        let n = self.d["kinds"][&loot]["recycle"].as_i64().unwrap_or(0);
        if let Some(m) = p.d["items"].as_object_mut() {
            m.shift_remove(&iid.to_string());
        }
        if let Some(m) = p.d.get_mut("qfc").and_then(Value::as_object_mut) {
            m.shift_remove(&iid.to_string());
        }
        p.mark_dirty();
        let mut msgs: Vec<Msg> = vec![(
            "InventoryItemRemovedCommand".to_string(),
            json!({"itemId": iid}),
        )];
        let lumi = self.lumi();
        msgs.extend(reward(p, &lumi, n));
        let name = loot
            .replace(PREFIX, "QFC-")
            .replace('-', "")
            .to_uppercase()
            .replace("QFC", "QFC-");
        log(&format!("   Hyperforge: {loot} recycled (+{n} Luminaflux)"));
        let (a, b) = items.stm(
            "log_message_core_recycle_finished",
            &[("%NAME%", name), ("%COUNT%", n.to_string())],
        );
        msgs.push((a, b));
        msgs.push(self.list_cmd(p));
        let _ = (shop, rng);
        msgs
    }
}
