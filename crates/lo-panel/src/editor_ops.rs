//! The character editor's operations (`save_editor.py`, `op_*`): each one changes the draft profile through the game's own
//! hangar and reward rules. The station operations (`cbs_*`) are in `stations_api`, the view in `editor_view`.

use crate::item_info::py_str;
use crate::stations_api::{int, truthy};
use crate::{editor_api, saves_api, settings_api};
use lo_core::Layout;
use lo_core::pyrandom::Random;
use lo_core::settings::{Settings, py_float, py_int};
use lo_data::GameData;
use lo_game::bundles::Msg;
use lo_game::editor::{rng_kind, rng_pool};
use lo_game::event_calendar::EventCalendar;
use lo_game::gates::Gates;
use lo_game::inventory::ITEM_RECORDS;
use lo_game::items::ItemData;
use lo_game::map_links::MapLinks;
use lo_game::pet;
use lo_game::ranks::{Ranks, counters};
use lo_game::ship_module::ShipModules;
use lo_game::shop::{Shop, drone_ok, has_levels, pet_slot_for, slot_of};
use lo_game::skill_tree::SkillTree;
use lo_game::upgrades::max_level;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

type Res = Result<(), String>;

const BILLION: i64 = 1_000_000_000;
const TRILLION: i64 = 1_000_000_000_000;

/// `REJECTS`: the game's refusals in the panel's words.
const REJECTS: [(&str, &str); 13] = [
    (
        "error_can_not_equip_to_slot",
        "This item can't go in this slot: the game's rules don't allow it (ship compatibility, slot type or config limit).",
    ),
    (
        "special_generic_hint",
        "This config already has this extra.",
    ),
    (
        "drone_slotCPUinUse",
        "The slot CPU is in use: empty your extra slots first.",
    ),
    (
        "pet_gear_requirement",
        "The P.E.T.'s level is too low for this item.",
    ),
    ("dse_ship_not_exist", "Ship not found."),
    ("pet_already", "This item is already equipped on the P.E.T."),
    ("pet_full", "The P.E.T. has no free slot for this item."),
    (
        "other_ship",
        "This item is equipped on another ship: unequip it there first.",
    ),
    ("same_cannon", "The ship already has a cannon of this type."),
    (
        "qfc_ship",
        "This Quantum Fluid Core is bound to another ship.",
    ),
    (
        "same_qfc",
        "The ship already has a Quantum Fluid Core of this type.",
    ),
    (
        "single_slot_cpu",
        "Only one Slot CPU can be equipped per config.",
    ),
    (
        "same_module",
        "Only one module of each type (damage, HP, shield, special) can be equipped on a ship.",
    ),
];

/// Where an item is fitted (`_places`).
#[derive(Clone, PartialEq)]
struct Place {
    ship: String,
    config: i64,
    target: &'static str,
    drone: i64,
    heat: bool,
}

impl Place {
    /// `equip` ({ship, config, target, drone, set}) of an operation.
    fn of(o: &Value) -> Place {
        let target = match o["target"].as_str() {
            Some("drone") => "drone",
            Some("pet") => "pet",
            _ => "ship",
        };
        let or = |k: &str, d: i64| py_int(&o[k]).filter(|v| *v != 0).unwrap_or(d);
        Place {
            ship: py_str(&o["ship"]),
            config: or("config", 1),
            target,
            drone: or("drone", 0),
            heat: o["set"] == "heat",
        }
    }

    fn at(ship: &str, config: i64, target: &'static str, drone: i64, heat: bool) -> Place {
        Place {
            ship: ship.to_string(),
            config,
            target,
            drone,
            heat,
        }
    }
}

fn whole(v: &Value) -> i64 {
    v.as_i64()
        .unwrap_or_else(|| v.as_f64().unwrap_or(0.0) as i64)
}

fn ids_of(v: &Value) -> Vec<i64> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect()
}

fn rows(v: &Value) -> impl Iterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flatten()
}

/// `p.d.setdefault(key, {})`.
fn dict<'a>(d: &'a mut Value, key: &str) -> &'a mut Map<String, Value> {
    if !d[key].is_object() {
        d[key] = json!({});
    }
    d[key].as_object_mut().expect("section")
}

fn unknown(loot: &str) -> String {
    format!("Unknown item: {loot}")
}

/// `names.problem`: whether a pilot name is refused.
fn bad_name(name: &str) -> bool {
    lo_game::name_problem(name).is_some()
}

/// The save opened with the game's rules (`open_save`), and what the operations noted.
pub struct Editor {
    data: GameData,
    items: ItemData,
    modules: ShipModules,
    shop: Shop,
    skills: SkillTree,
    ranks: Ranks,
    gates: Gates,
    links: MapLinks,
    cal: EventCalendar,
    settings: Arc<Settings>,
    levels: Vec<Value>,
    known: HashSet<String>,
    seed: Value,
    layout: Layout,
    slot: String,
    now: f64,
    rng: Random,
    pub p: Profile,
    pub notes: Vec<Value>,
}

impl Editor {
    pub fn new(
        layout: &Layout,
        slot: &str,
        data: GameData,
        settings: Arc<Settings>,
        seed: Value,
        p: Profile,
    ) -> Result<Editor, String> {
        let levels = data.load("levels.json").map_err(|e| e.to_string())?["levels"]
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![json!([1, 0])]);
        Ok(Editor {
            items: ItemData::load(&data)?,
            modules: ShipModules::load(&data)?,
            shop: Shop::load(&data)?,
            skills: SkillTree::load(&data)?,
            ranks: Ranks::load(&data)?,
            gates: Gates::load(&data)?,
            links: MapLinks::load(&data)?,
            cal: EventCalendar::load(&data, settings.clone())?,
            known: editor_api::known_loots(layout).into_keys().collect(),
            data,
            settings,
            levels,
            seed,
            layout: layout.clone(),
            slot: slot.to_string(),
            now: lo_core::pytime::now(),
            rng: Random::default(),
            p,
            notes: Vec::new(),
        })
    }

    /// One operation (`OPS`).
    pub fn run(&mut self, op: &str, o: &Value) -> Res {
        match op {
            "pilot" => self.pilot(o),
            "give" => self.give(o),
            "carry" => self.carry(o),
            "delete" => self.delete(o),
            "active_ship" => self.active_ship(o),
            "config" => self.config(o),
            "design" => self.design(o),
            "favorite" => self.favorite(o),
            "clean_up" => self.clear(o),
            "import_action" => self.import(o),
            "delete_ship" => self.delete_ship(o),
            "drone" => self.drone(o),
            "drone_delete" => self.delete_drone(o),
            "item_level" => self.item_level(o),
            "ammunition" => self.ammunition(o),
            "ore" => self.ore(o),
            "source" => self.resource(o),
            "booster" => self.booster(o),
            "pet" => self.pet(o),
            "repair" => self.repair(),
            "home_base" => self.home_base(),
            "keybinds" => self.keybinds(),
            "reset" => self.reset(o),
            "rng" => self.random_attributes(o),
            "cpu_charges" => self.cpu_charges(o),
            "duplicate" => self.duplicate(o),
            "match" => self.match_others(o),
            "copy_config" => self.copy_config(o),
            "equip_many" => self.equip_many(o),
            "unequip_many" => self.unequip_many(o),
            "remove" => self.remove(o),
            "replace" => self.replace(o),
            "level_many" => self.level_many(o),
            "duplicate_many" => self.duplicate_many(o),
            "trim" => self.trim(o),
            "design_all" => self.design_all(o),
            "stats" => self.stats(o),
            "convert_points" => self.convert_points(o),
            "unstable_all_ships" => self.unstable_all_ships(),
            other => Err(format!("Unknown operation: {other}")),
        }?;
        self.p.mark_dirty();
        Ok(())
    }

    // ------------------------------------------------------------------ the game's rules
    fn apply_stats(&mut self) {
        lo_game::stats::apply_stats(
            &self.items,
            &self.modules,
            &self.skills,
            &self.settings,
            &mut self.p,
            &mut self.rng,
            self.now,
            Some(&self.cal),
        );
    }

    fn refit(&mut self) {
        self.p.sync_equipment();
        self.apply_stats();
    }

    /// `_result`: the game's answer, or why it refused.
    fn result(&self, msgs: &[Msg], name: &str) -> Res {
        let none = Value::Null;
        let cmd = msgs
            .iter()
            .find(|(n, _)| n == name)
            .map_or(&none, |(_, f)| f);
        let ok = cmd.get("resultId").or_else(|| cmd.get("result"));
        if ok.and_then(Value::as_i64) == Some(1) {
            return Ok(());
        }
        let e = cmd
            .get("errorMessage")
            .filter(|v| truthy(v))
            .or_else(|| cmd.get("description"))
            .unwrap_or(&none);
        let key = self.shop.refusal_key(e);
        Err(REJECTS
            .iter()
            .find(|(k, _)| Some(*k) == key.as_deref())
            .map_or_else(
                || {
                    format!(
                        "The game didn't allow this: {}",
                        key.as_deref().unwrap_or("?")
                    )
                },
                |(_, text)| text.to_string(),
            ))
    }

    /// `m.reward`: the game's reward path. An item whose path is not ported yet is refused.
    fn reward(&mut self, loot: &str, n: i64) -> Res {
        self.shop
            .reward(
                &self.items,
                &self.modules,
                &self.skills,
                &self.settings,
                Some(&self.cal),
                &mut self.p,
                &mut self.rng,
                &Map::new(),
                loot,
                n,
                1,
                self.now,
                &|_| (),
            )
            .map(|_| ())
            .ok_or_else(|| format!("This item can't be given yet: {loot}"))
    }

    /// `op_move`: fits (or takes off) items through the hangar's rules.
    fn move_to(&mut self, at: &Place, equip: bool, items: &[i64]) -> Res {
        if self.p.d["ships"].get(&at.ship).is_none() {
            return Err("Ship not found.".into());
        }
        let f = json!({
            "items": items,
            "source": if equip { "inventory" } else { at.target },
            "destination": if equip { at.target } else { "inventory" },
            "configId": at.config,
            "hangarId": self.p.d["ships"][&at.ship]["hangarId"],
            "droneId": at.drone,
            "slotSet": if at.target == "drone" { "default" } else if at.heat { "heat" } else { "" },
        });
        let msgs = self.shop.move_items(
            &self.items,
            &self.modules,
            &self.skills,
            &self.settings,
            Some(&self.cal),
            &mut self.p,
            &mut self.rng,
            &f,
            self.now,
            &|_| (),
        );
        self.result(&msgs, "HangarShipMoveItemsCommand")
    }

    // ------------------------------------------------------------------ helpers
    fn loot(&self, iid: i64) -> Option<String> {
        self.p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .map(str::to_string)
    }

    /// The operation's `item`.
    fn one(&self, o: &Value) -> Result<(i64, String), String> {
        let i = py_int(&o["item"]).unwrap_or(0);
        self.loot(i)
            .map(|l| (i, l))
            .ok_or_else(|| "Item not found.".to_string())
    }

    /// `_ids`: the operation's items that still exist, without repeats.
    fn many(&self, o: &Value) -> Result<Vec<i64>, String> {
        let mut out: Vec<i64> = Vec::new();
        for i in o["items"].as_array().into_iter().flatten() {
            if let Some(i) = py_int(i).filter(|i| self.loot(*i).is_some() && !out.contains(i)) {
                out.push(i);
            }
        }
        if out.is_empty() {
            return Err("No item selected.".into());
        }
        Ok(out)
    }

    fn sid(&self, o: &Value) -> Result<String, String> {
        let sid = Some(&o["ship"])
            .filter(|v| truthy(v))
            .map_or_else(|| py_str(&self.p.d["active_ship"]), py_str);
        self.p.d["ships"]
            .get(&sid)
            .map(|_| sid.clone())
            .ok_or_else(|| "Ship not found.".into())
    }

    /// The operation's config, otherwise the ship's active one.
    fn cid(&self, o: &Value, sid: &str) -> Result<i64, String> {
        let v = Some(&o["config"])
            .filter(|v| truthy(v))
            .unwrap_or(&self.p.d["ships"][sid]["active_config"]);
        int(Some(v), 1, 2)
    }

    fn upgrade_of(&self, i: i64) -> i64 {
        whole(&self.p.d["upgrade_level"][i.to_string()])
    }

    /// `_design_slot`: a drone design's slot, `None` for another item.
    fn design_slot(&self, loot: &str) -> Option<String> {
        self.items.e["drone_designs"]
            .get(loot)
            .map(|d| d["slot"].as_str().unwrap_or("design").to_string())
    }

    /// `_design_taken`: that design slot of the drone already holds something (the game would swap it).
    fn design_taken(&self, sid: &str, cid: i64, uid: i64, slot: &str) -> bool {
        self.p.drone(uid).is_some_and(|x| {
            self.p
                .drone_design_iid(x, slot, Some(&cid.to_string()), Some(sid))
                .is_some()
        })
    }

    fn drone_uids(&self) -> Vec<i64> {
        self.p.d["drones"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|x| whole(&x["uid"]))
            .collect()
    }

    fn slot_cpu(&self, loot: &str) -> bool {
        lo_game::extras::slot_bonus_of(&self.items, &[loot.to_string()]) != 0.0
    }

    /// `_slot_cpu_last`: taken off first, a slot CPU would leave the extras it opens without a slot.
    fn slot_cpu_last(&self, mut ids: Vec<i64>) -> Vec<i64> {
        ids.sort_by_key(|i| self.loot(*i).is_some_and(|l| self.slot_cpu(&l)));
        ids
    }

    fn places(&self, i: i64) -> Vec<Place> {
        let mut out = Vec::new();
        for (sid, s) in rows(&self.p.d["ships"]) {
            let cids: BTreeSet<&String> = ["configs", "drone_config", "drone_design", "pet_config"]
                .iter()
                .flat_map(|k| rows(&s[*k]).map(|(c, _)| c))
                .collect();
            for c in cids {
                let n: i64 = c.parse().unwrap_or(1);
                if rows(&s["configs"][c]).any(|(_, ids)| ids_of(ids).contains(&i)) {
                    out.push(Place::at(sid, n, "ship", 0, false));
                }
                for (uid, ids) in rows(&s["drone_config"][c]) {
                    if ids_of(ids).contains(&i) {
                        let uid = uid.parse().unwrap_or(0);
                        out.push(Place::at(sid, n, "drone", uid, false));
                    }
                }
                for (uid, kinds) in rows(&s["drone_design"][c]) {
                    if rows(kinds).any(|(_, v)| v.as_i64() == Some(i)) {
                        let uid = uid.parse().unwrap_or(0);
                        out.push(Place::at(sid, n, "drone", uid, false));
                    }
                }
                for (slot, ids) in rows(&s["pet_config"][c]) {
                    if ids_of(ids).contains(&i) {
                        out.push(Place::at(sid, n, "pet", 0, slot == "heat"));
                    }
                }
            }
        }
        out
    }

    /// `_unequip`: takes the item off everywhere -> the places it was in.
    fn unequip(&mut self, i: i64) -> Result<Vec<Place>, String> {
        let places = self.places(i);
        for at in &places {
            self.move_to(at, false, &[i])?;
        }
        Ok(places)
    }

    /// `_equip_anywhere`: ship slots, otherwise the drones, otherwise the P.E.T.
    fn equip_anywhere(&mut self, i: i64, sid: &str, cid: i64) -> bool {
        let loot = self.loot(i).unwrap_or_default();
        let mut tries = Vec::new();
        if slot_of(&loot).is_some() {
            tries.push(Place::at(sid, cid, "ship", 0, false));
        }
        let design = self.design_slot(&loot);
        if design.is_some() || drone_ok(&self.items, &loot) {
            for uid in self.drone_uids() {
                if !design
                    .as_ref()
                    .is_some_and(|d| self.design_taken(sid, cid, uid, d))
                {
                    tries.push(Place::at(sid, cid, "drone", uid, false));
                }
            }
        }
        if let Some(slot) = pet_slot_for(&loot) {
            tries.push(Place::at(sid, cid, "pet", 0, false));
            if matches!(slot, "lasers" | "generators") {
                tries.push(Place::at(sid, cid, "pet", 0, true));
            }
        }
        tries.iter().any(|at| self.move_to(at, true, &[i]).is_ok())
    }

    /// The items the reward path adds.
    fn rewarded(&mut self, loot: &str, n: i64) -> Result<Vec<i64>, String> {
        let before: HashSet<String> = rows(&self.p.d["items"]).map(|(i, _)| i.clone()).collect();
        self.reward(loot, n)?;
        Ok(rows(&self.p.d["items"])
            .filter(|(i, l)| !before.contains(*i) && l.as_str() == Some(loot))
            .filter_map(|(i, _)| i.parse().ok())
            .collect())
    }

    /// `_grant`: a new item, left in the inventory.
    fn grant(&mut self, loot: &str) -> Result<i64, String> {
        let i = *self
            .rewarded(loot, 1)?
            .first()
            .ok_or_else(|| unknown(loot))?;
        if self.p.equipped_ids().contains(&i) {
            self.unequip(i)?;
        }
        Ok(i)
    }

    /// The random attributes' record, drawn first if not drawn yet -> its profile section.
    fn drawn(&mut self, i: i64, loot: &str) -> Option<&'static str> {
        match rng_kind(&self.data, loot)? {
            "module" => {
                self.modules
                    .state(&mut self.p, &i.to_string(), &mut self.rng);
                Some("unstable")
            }
            "pc" => {
                self.shop.particle.ensure(&mut self.p, i, &mut self.rng);
                Some("particle")
            }
            _ => Some("qfc"),
        }
    }

    /// `_clone`: an identical new item (level, upgrade, random attributes).
    fn clone_item(&mut self, i: i64) -> i64 {
        let loot = self.loot(i).unwrap_or_default();
        self.drawn(i, &loot);
        let new = self.p.new_item(&loot, 1);
        for k in ITEM_RECORDS {
            if let Some(rec) = self.p.d[k].get(i.to_string()).cloned() {
                dict(&mut self.p.d, k).insert(new.to_string(), rec);
            }
        }
        new
    }

    fn forget(&mut self, i: i64) {
        for k in ["items"].into_iter().chain(ITEM_RECORDS) {
            if let Some(m) = self.p.d.get_mut(k).and_then(Value::as_object_mut) {
                m.shift_remove(&i.to_string());
            }
        }
    }

    // ------------------------------------------------------------------ pilot
    fn pilot(&mut self, o: &Value) -> Res {
        let levels = &self.levels;
        let pl = self.p.d["pilot"]
            .as_object_mut()
            .ok_or("The profile is corrupt.")?;
        if let Some(name) = o.get("name") {
            let name = py_str(name).trim().to_string();
            if bad_name(&name) {
                return Err(format!(
                    "The pilot name must be 3-20 characters, without {}.",
                    lo_game::NAME_SHOWN
                ));
            }
            pl.insert("userName".into(), json!(name));
        }
        for (key, field, lo) in [
            ("credits", "credits", 0),
            ("uridium", "uridium", 0),
            ("honor", "honourPoints", -TRILLION),
        ] {
            if let Some(v) = o.get(key) {
                pl.insert(field.into(), json!(int(Some(v), lo, TRILLION)?));
            }
        }
        let row = |r: Option<&Value>| r.map_or((1, 0), |r| (whole(&r[0]), whole(&r[1])));
        if let Some(lv) = o.get("level") {
            let lv = int(Some(lv), 1, 1000)?.clamp(row(levels.first()).0, row(levels.last()).0);
            let need = levels.iter().map(|r| row(Some(r))).find(|r| r.0 == lv);
            pl.insert("level".into(), json!(lv));
            pl.insert("ep".into(), json!(need.map_or(0, |r| r.1)));
        }
        if let Some(ep) = o.get("ep") {
            let ep = int(Some(ep), 0, 1 << 62)?;
            let mut lv = levels.iter().rev().map(|r| row(Some(r)));
            let lv = lv.find(|r| ep >= r.1);
            pl.insert("ep".into(), json!(ep));
            pl.insert("level".into(), json!(lv.map_or(1, |r| r.0)));
        }
        if let Some(v) = o.get("premium") {
            pl.insert("premium".into(), json!(truthy(v)));
        }
        if let Some(c) = o.get("company") {
            let c = int(Some(c), i64::MIN, i64::MAX)?;
            if pl.get("factionId").and_then(Value::as_i64) != Some(c) {
                if ![1, 2, 3].contains(&c) {
                    return Err("Choose a company (MMO, EIC or VRU).".into());
                }
                pl.insert("factionId".into(), json!(c));
                self.home_base()?;
            }
        }
        Ok(())
    }

    fn home_base(&mut self) -> Res {
        let company = whole(&self.p.d["pilot"]["factionId"]);
        let map = saves_api::home_map(company);
        let (x, y) = saves_api::station_pos(&self.layout, map, company)
            .ok_or("The home station's position was not found.")?;
        self.p.d["position"] = json!({"mapId": map, "x": x, "y": y});
        for s in self.p.d["ships"]
            .as_object_mut()
            .into_iter()
            .flat_map(|m| m.values_mut())
        {
            // on activation a ship would go back to where it waits
            if let Some(s) = s.as_object_mut() {
                s.shift_remove("position");
            }
        }
        Ok(())
    }

    fn convert_points(&mut self, o: &Value) -> Res {
        let own = settings_api::values(&self.layout.settings_path(Some(&self.slot)));
        let cap = own.get("skill_points_max").map(whole);
        let n = int(Some(o.get("count").unwrap_or(&json!(1))), 1, 1000)?;
        let mut done = 0;
        loop {
            let v = self.skills.pilot_points(&mut self.p, cap);
            let (need, disks) = (whole(&v["required"]), whole(&v["log_disks"]));
            if done == n || need <= 0 || need > disks {
                if done > 0 {
                    break;
                }
                return Err(if need <= 0 {
                    "The pilot point limit is reached.".into()
                } else {
                    format!("Not enough log disks: {need} needed.")
                });
            }
            self.p.d["gates"]["log_disk"] = json!(disks - need);
            for k in ["points", "converted"] {
                self.p.d["skills"][k] = json!(whole(&self.p.d["skills"][k]) + 1);
            }
            done += 1;
        }
        self.notes
            .push(json!({"kind": "convert_points", "done": done}));
        Ok(())
    }

    fn stats(&mut self, o: &Value) -> Res {
        let c = counters(&mut self.p);
        for k in [
            "death_by_enemy",
            "death_by_radiation",
            "death_other",
            "quest",
            "friendly",
            "phoenix",
        ] {
            if let Some(v) = o.get(k) {
                c.insert(k.into(), json!(int(Some(v), 0, BILLION)?));
            }
        }
        for (key, table) in [("npc", "npc_points"), ("player", "ship_points")] {
            for (k, n) in rows(&o[key]) {
                if self.ranks.r[table].get(k).is_none() {
                    return Err(format!("Unknown kind: {k}"));
                }
                let n = int(Some(n), 0, BILLION)?;
                if let Some(book) = c.get_mut(key).and_then(Value::as_object_mut) {
                    if n != 0 {
                        book.insert(k.clone(), json!(n));
                    } else {
                        book.shift_remove(k);
                    }
                }
            }
        }
        let g = &o["gate"];
        let d = &mut self.p.d;
        if truthy(g) {
            let k = py_str(&g["key"]);
            if self.gates.d["gates"].get(&k).is_none() {
                return Err(format!("Unknown gate: {k}"));
            }
            if let Some(v) = g.get("done") {
                let n = int(Some(v), 0, 1_000_000)?;
                dict(d, "gates");
                let row = dict(&mut d["gates"], "gates")
                    .entry(k.clone())
                    .or_insert_with(|| self.gates.fresh(&k, None));
                row["done"] = json!(n);
            }
            for f in ["best", "last"] {
                if let Some(v) = g.get(f) {
                    let n = int(Some(v), 0, 10_000_000)?;
                    let t = dict(d, "gate_times")
                        .entry(k.clone())
                        .or_insert_with(|| json!({"best": 0, "last": 0, "number": 0}));
                    t[f] = json!(n);
                }
            }
        }
        if let Some(v) = o.get("ebl") {
            let n = int(Some(v), 0, 1_000_000)?;
            dict(d, "pve");
            dict(&mut d["pve"], "ebl").insert("best".into(), json!(n));
        }
        if let Some(v) = o.get("labyrinth") {
            let n = int(Some(v), 0, 1_000_000)?;
            let l = dict(d, "labyrinth");
            if l.is_empty() {
                l.insert("key".into(), json!(0));
            }
            l.insert("hunts".into(), json!(n));
        }
        if let Some(v) = o.get("mimesis") {
            // the best run: the runs above it are lowered to it, a higher one is added
            let n = int(Some(v), 0, BILLION)?;
            let st = dict(d, "mimesis");
            let mut trips: Vec<i64> = st
                .get("trips")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|t| whole(t).min(n))
                .collect();
            if !trips.contains(&n) {
                trips.push(n);
            }
            trips.retain(|t| *t != 0);
            trips.sort_by_key(|t| -t);
            trips.truncate(50);
            st.insert("trips".into(), json!(trips));
        }
        if let Some(v) = o.get("play_sec") {
            d["play_sec"] = json!(int(Some(v), 0, 10 * BILLION)?);
        }
        if let Some(v) = o.get("days") {
            let days = chrono::Duration::seconds(int(Some(v), 0, 36500)? * 86400);
            let t = chrono::Local::now() - days;
            d["created"] = json!(t.format("%Y-%m-%d %H:%M:%S").to_string());
        }
        Ok(())
    }

    // ------------------------------------------------------------------ items
    fn give(&mut self, o: &Value) -> Res {
        const FAMILIES: [&str; 5] = ["ammunition_", "resource_", "ship_", "drone_", "booster_"];
        let equip = Some(&o["equip"]).filter(|v| truthy(v)).map(Place::of);
        for row in o["items"].as_array().into_iter().flatten() {
            let loot = py_str(&row[0]);
            if !self.known.contains(&loot) && !FAMILIES.iter().any(|f| loot.starts_with(f)) {
                return Err(unknown(&loot));
            }
            if !loot.contains("_design_")
                && rows(&self.p.d["ships"]).any(|(_, s)| s["lootId"] == loot.as_str())
            {
                return Err(format!("This ship is already in the hangar: {loot}"));
            }
            let new = self.rewarded(&loot, int(Some(&row[1]), 1, BILLION)?)?;
            let Some(at) = &equip else {
                continue;
            };
            // the reward path may have fitted them to the active ship: they come off from there first
            let busy = self.p.equipped_ids();
            let ship = py_str(&self.p.d["active_ship"]);
            let config = whole(&self.p.d["ships"][&ship]["active_config"]);
            for (k, i) in new.into_iter().enumerate() {
                if busy.contains(&i) {
                    let _ = self.move_to(&Place::at(&ship, config, "ship", 0, false), false, &[i]);
                }
                if let Err(e) = self.move_to(at, true, &[i]) {
                    if k == 0 {
                        return Err(e);
                    }
                    break;
                }
            }
        }
        Ok(())
    }

    fn carry(&mut self, o: &Value) -> Res {
        let ids = match o.get("items").filter(|v| truthy(v)) {
            Some(v) => v.as_array().into_iter().flatten().map(py_int).collect(),
            None => Some(py_int(&o["item"]).into_iter().collect()),
        };
        let ids: Vec<i64> = ids.ok_or("Item not found.")?;
        self.move_to(&Place::of(o), o["direction"] == "equip", &ids)
    }

    fn delete(&mut self, o: &Value) -> Res {
        let busy = self.p.equipped_ids();
        for i in o["items"].as_array().into_iter().flatten() {
            let i = py_int(i).ok_or("Item not found.")?;
            if busy.contains(&i) {
                return Err("An equipped item can't be deleted: unequip it first.".into());
            }
            self.forget(i);
        }
        Ok(())
    }

    fn duplicate(&mut self, o: &Value) -> Res {
        let (i, loot) = self.one(o)?;
        let equip = Some(&o["equip"]).filter(|v| truthy(v)).map(Place::of);
        let fill = truthy(&o["fill"]) && equip.is_some();
        let count = Some(&o["count"]).filter(|v| truthy(v)).cloned();
        let n = int(
            Some(&count.unwrap_or(json!(if fill { 500 } else { 1 }))),
            1,
            500,
        )?;
        let mut drones: Vec<i64> = Vec::new();
        if let Some(at) = equip.as_ref().filter(|at| at.target == "drone") {
            drones.push(at.drone);
            drones.extend(self.drone_uids().into_iter().filter(|u| *u != at.drone));
        }
        // drone designs: only empty design slots count as free
        let design = self.design_slot(&loot).filter(|_| !drones.is_empty());
        let (mut made, mut fitted) = (0, 0);
        let mut fitting = equip.is_some();
        for _ in 0..n {
            let new = self.clone_item(i);
            made += 1;
            let Some(at) = equip.as_ref().filter(|_| fitting) else {
                continue;
            };
            let ok = loop {
                let mut at = at.clone();
                if let Some(uid) = drones.first() {
                    at.drone = *uid;
                }
                let taken = design
                    .as_ref()
                    .is_some_and(|d| self.design_taken(&at.ship, at.config, at.drone, d));
                if !taken && self.move_to(&at, true, &[new]).is_ok() {
                    break true;
                }
                if drones.len() < 2 {
                    break false;
                }
                drones.remove(0);
            };
            if ok {
                fitted += 1;
                continue;
            }
            fitting = false; // no free slot left: the rest stay in the inventory
            if fill {
                self.forget(new);
                made -= 1;
                break;
            }
        }
        self.notes
            .push(json!({"kind": "duplicate", "made": made, "fitted": fitted}));
        self.refit();
        Ok(())
    }

    /// `op_match`: every other item of the kind becomes identical to this one, where it can be fitted aside.
    fn match_others(&mut self, o: &Value) -> Res {
        let (i, loot) = self.one(o)?;
        let key = self.drawn(i, &loot);
        let id = i.to_string();
        let src = key.and_then(|k| self.p.d[k].get(&id).cloned());
        let others: Vec<String> = rows(&self.p.d["items"])
            .filter(|(j, l)| l.as_str() == Some(&loot) && **j != id)
            .map(|(j, _)| j.clone())
            .collect();
        for j in &others {
            for k in ["item_level", "upgrade_level"] {
                match self.p.d[k].get(&id).cloned() {
                    Some(v) => {
                        dict(&mut self.p.d, k).insert(j.clone(), v);
                    }
                    None => {
                        if let Some(m) = self.p.d.get_mut(k).and_then(Value::as_object_mut) {
                            m.shift_remove(j);
                        }
                    }
                }
            }
            if let (Some(k), Some(src)) = (key, &src) {
                let mut rec = src.clone();
                for f in ["ship", "ships"] {
                    if let Some(v) = self.p.d[k][j].get(f) {
                        rec[f] = v.clone();
                    }
                }
                dict(&mut self.p.d, k).insert(j.clone(), rec);
            }
        }
        self.notes
            .push(json!({"kind": "match", "count": others.len()}));
        self.refit();
        Ok(())
    }

    fn equip_many(&mut self, o: &Value) -> Res {
        let sid = self.sid(o)?;
        let cid = self.cid(o, &sid)?;
        let (mut done, mut skipped) = (0, 0);
        for i in self.slot_cpu_last(self.many(o)?).into_iter().rev() {
            let used = self
                .places(i)
                .iter()
                .any(|at| at.ship != sid || at.config == cid);
            if !used && self.equip_anywhere(i, &sid, cid) {
                done += 1;
            } else {
                skipped += 1;
            }
        }
        self.notes
            .push(json!({"kind": "equip_many", "done": done, "skipped": skipped}));
        self.refit();
        Ok(())
    }

    fn unequip_many(&mut self, o: &Value) -> Res {
        let sid = o.get("ship").filter(|v| !v.is_null()).map(py_str);
        let cid = o
            .get("config")
            .filter(|v| !v.is_null())
            .map(|v| int(Some(v), 1, 2))
            .transpose()?;
        let mut done = 0;
        for i in self.slot_cpu_last(self.many(o)?) {
            for at in self.places(i) {
                if sid
                    .as_ref()
                    .is_some_and(|s| at.ship != *s || cid.is_some_and(|c| c != at.config))
                {
                    continue;
                }
                self.move_to(&at, false, &[i])?;
                done += 1;
            }
        }
        self.notes
            .push(json!({"kind": "unequip_many", "done": done}));
        self.refit();
        Ok(())
    }

    fn remove(&mut self, o: &Value) -> Res {
        let ids = self.slot_cpu_last(self.many(o)?);
        for i in &ids {
            self.unequip(*i)?;
        }
        for i in &ids {
            self.forget(*i);
        }
        self.notes
            .push(json!({"kind": "remove", "count": ids.len()}));
        self.refit();
        Ok(())
    }

    fn replace(&mut self, o: &Value) -> Res {
        let loot = o["lootId"].as_str().unwrap_or("").to_string();
        if !self.known.contains(&loot)
            || ["ammunition_", "resource_", "ship_", "booster_"]
                .iter()
                .any(|f| loot.starts_with(f))
        {
            return Err(unknown(&loot));
        }
        let keep = o.get("keep_level").is_none_or(truthy);
        let mut plan = Vec::new();
        for i in self.slot_cpu_last(self.many(o)?) {
            plan.push((i, self.places(i), self.upgrade_of(i)));
        }
        for (i, _, _) in &plan {
            self.unequip(*i)?;
        }
        let (count, mut refused) = (plan.len(), 0);
        for (i, places, up) in plan.into_iter().rev() {
            self.forget(i);
            let new = self.grant(&loot)?;
            let up = up.min(max_level(&self.items, &loot) as i64);
            if keep && up > 0 {
                dict(&mut self.p.d, "upgrade_level").insert(new.to_string(), json!(up));
            }
            let mut ok = true;
            for at in &places {
                ok &= self.move_to(at, true, &[new]).is_ok();
            }
            refused += i64::from(!ok);
        }
        self.notes
            .push(json!({"kind": "replace", "count": count, "refused": refused}));
        self.refit();
        Ok(())
    }

    fn set_level(&mut self, key: &str, i: i64, n: i64, none: i64) {
        let m = dict(&mut self.p.d, key);
        if n > none {
            m.insert(i.to_string(), json!(n));
        } else {
            m.shift_remove(&i.to_string());
        }
    }

    fn item_level(&mut self, o: &Value) -> Res {
        let (i, loot) = self.one(o)?;
        if let Some(v) = o.get("upgrade") {
            let n = int(Some(v), 0, max_level(&self.items, &loot) as i64)?;
            self.set_level("upgrade_level", i, n, 0);
        }
        if let Some(v) = o.get("level").filter(|_| has_levels(&self.items, &loot)) {
            let n = int(Some(v), 1, 4)?;
            self.set_level("item_level", i, n, 1);
        }
        self.refit();
        Ok(())
    }

    fn level_many(&mut self, o: &Value) -> Res {
        let mut count = 0;
        for i in self.many(o)? {
            let loot = self.loot(i).unwrap_or_default();
            let mut x = json!({"item": i});
            let top = max_level(&self.items, &loot) as i64;
            if let Some(v) = o.get("upgrade").filter(|_| top > 0) {
                x["upgrade"] = json!(int(Some(v), 0, 1000)?.min(top));
            }
            if let Some(v) = o.get("level").filter(|_| has_levels(&self.items, &loot)) {
                x["level"] = v.clone();
            }
            if x.as_object().is_some_and(|x| x.len() > 1) {
                self.item_level(&x)?;
                count += 1;
            }
        }
        self.notes
            .push(json!({"kind": "level_many", "count": count}));
        Ok(())
    }

    fn duplicate_many(&mut self, o: &Value) -> Res {
        let count = Some(&o["count"]).filter(|v| truthy(v));
        let n = int(Some(count.unwrap_or(&json!(1))), 1, 500)?;
        let ids = self.many(o)?;
        let made = ids.len() as i64 * n;
        if made > 5000 {
            return Err("Too many copies at once (at most 5000).".into());
        }
        for i in ids {
            for _ in 0..n {
                self.clone_item(i);
            }
        }
        self.notes
            .push(json!({"kind": "duplicate", "made": made, "fitted": 0}));
        Ok(())
    }

    fn trim(&mut self, o: &Value) -> Res {
        let keep = Some(&o["keep"]).filter(|v| truthy(v));
        let keep = int(Some(keep.unwrap_or(&json!(0))), 0, 1_000_000)? as usize;
        let only: HashSet<&str> = o["lootIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let busy = self.p.equipped_ids();
        let mut kinds: BTreeMap<String, Vec<i64>> = BTreeMap::new();
        for (i, l) in rows(&self.p.d["items"]) {
            let (Ok(i), Some(l)) = (i.parse::<i64>(), l.as_str()) else {
                continue;
            };
            if busy.contains(&i)
                || l.starts_with("ship_")
                || (l.starts_with("drone_") && self.design_slot(l).is_none())
                || (!only.is_empty() && !only.contains(l))
            {
                continue;
            }
            kinds.entry(l.to_string()).or_default().push(i);
        }
        let mut gone = 0;
        for mut ids in kinds.into_values() {
            // the lowest upgrades go first
            ids.sort_by_key(|i| {
                let level = self.p.d["item_level"].get(i.to_string()).map_or(1, whole);
                (-self.upgrade_of(*i), -level, *i)
            });
            for i in ids.into_iter().skip(keep) {
                self.forget(i);
                gone += 1;
            }
        }
        self.notes.push(json!({"kind": "remove", "count": gone}));
        Ok(())
    }

    /// `op_rng`: the record of an item with random attributes.
    fn random_attributes(&mut self, o: &Value) -> Res {
        const NONE: &str = "This item has no random attributes to edit.";
        let (i, loot) = self.one(o).map_err(|_| NONE)?;
        let pool = rng_pool(&self.data, &loot).ok_or(NONE)?;
        let key = self.drawn(i, &loot).ok_or(NONE)?;
        let id = i.to_string();
        if key == "qfc" && self.p.d["qfc"].get(&id).is_none() {
            let ship = self.p.ship(None)["lootId"].clone();
            dict(&mut self.p.d, "qfc").insert(
                id.clone(),
                json!({"ship": ship, "level": 1, "attributes": []}),
            );
        }
        let mut rec = self.p.d[key][&id].clone();
        if let Some(v) = o.get("attribute") {
            let list: Vec<&Value> = v.as_array().into_iter().flatten().collect();
            let names: Vec<String> = list.iter().map(|x| py_str(&x[0])).collect();
            let top = whole(&pool["max_attributes"]);
            let allowed = pool["attribute"].as_array().cloned().unwrap_or_default();
            if names.is_empty()
                || names.len() as i64 > top
                || names.iter().collect::<HashSet<_>>().len() != names.len()
                || names.iter().any(|a| !allowed.contains(&json!(a)))
            {
                return Err(format!(
                    "Invalid attributes: they must come from the pool, without repeats, and at most {top}."
                ));
            }
            let limit = if pool["unit"] == "fraction" {
                1.0
            } else {
                1000.0
            };
            let mut out = Vec::new();
            let shown = || {
                let all: Vec<String> = list
                    .iter()
                    .map(|x| match x[1].as_str() {
                        Some(s) => lo_game::py_repr(s),
                        None => py_str(&x[1]),
                    })
                    .collect();
                format!("A number was expected: [{}]", all.join(", "))
            };
            for (name, x) in names.iter().zip(&list) {
                let v = py_float(&x[1]).ok_or_else(shown)?;
                let v: f64 = format!("{:.4}", v.clamp(0.0, limit)).parse().unwrap_or(v);
                out.push(json!([name, v]));
            }
            let field = if key == "qfc" {
                "attributes"
            } else {
                "attribute"
            };
            rec[field] = Value::Array(out);
        }
        if let Some(v) = o.get("ships").filter(|_| key == "unstable") {
            let ships: BTreeSet<String> = v.as_array().into_iter().flatten().map(py_str).collect();
            if ships.is_empty() || ships.iter().any(|s| self.items.e["ships"].get(s).is_none()) {
                return Err("Choose a ship.".into());
            }
            rec["ships"] = json!(ships);
        }
        if key == "qfc" {
            if let Some(v) = o.get("ship") {
                let ship = py_str(v);
                if !self.modules.all_ships().contains(&ship) {
                    return Err("Choose a ship.".into());
                }
                rec["ship"] = json!(ship);
            }
            if let Some(v) = o.get("level") {
                rec["level"] = json!(int(Some(v), 1, whole(&pool["max_level"]))?);
            }
        } else if let Some(v) = o.get("right") {
            rec["right"] = json!(int(Some(v), 0, whole(&pool["right"]))?);
        }
        if let Some(v) = o.get("star").filter(|_| truthy(&pool["star"])) {
            rec["star"] = json!(int(Some(v), 0, whole(&pool["star"]))?);
        }
        dict(&mut self.p.d, key).insert(id, rec);
        self.refit();
        Ok(())
    }

    fn unstable_all_ships(&mut self) -> Res {
        let ships: BTreeSet<&String> = rows(&self.items.e["ships"]).map(|(k, _)| k).collect();
        let ships = json!(ships);
        let ids: Vec<String> = rows(&self.p.d["items"])
            .filter(|(_, l)| l.as_str().is_some_and(|l| self.modules.unstable(l)))
            .map(|(i, _)| i.clone())
            .collect();
        let mut done = 0;
        for i in &ids {
            let rec = self.modules.state(&mut self.p, i, &mut self.rng);
            if rec.is_some_and(|r| r["ships"] != ships) {
                self.p.d["unstable"][i]["ships"] = ships.clone();
                done += 1;
            }
        }
        if ids.is_empty() {
            return Err("This save has no unstable module.".into());
        }
        if done == 0 {
            return Err("Every unstable module already fits every ship.".into());
        }
        self.notes
            .push(json!({"kind": "unstable_all_ships", "done": done}));
        Ok(())
    }

    // ------------------------------------------------------------------ ships and configs
    fn active_ship(&mut self, o: &Value) -> Res {
        let (msgs, _) = self.shop.activate(
            &self.items,
            &self.modules,
            &self.skills,
            &self.settings,
            Some(&self.cal),
            &self.links,
            &mut self.p,
            &mut self.rng,
            &py_str(&o["ship"]),
            true,
            true,
            self.now,
            &|_| (),
        );
        self.result(&msgs, "HangarShipActivateShipCommand")
    }

    fn config(&mut self, o: &Value) -> Res {
        let sid = self.sid(o)?;
        let n = int(o.get("config"), 1, 2)?;
        if self.p.d["ships"][&sid]["configs"]
            .get(n.to_string())
            .is_some()
        {
            self.p.d["ships"][&sid]["active_config"] = json!(n);
            self.refit();
        }
        Ok(())
    }

    fn design(&mut self, o: &Value) -> Res {
        let f = json!({"shipId": py_str(&o["ship"]), "lootId": o["lootId"].as_str().unwrap_or("")});
        let (msgs, _) = self.shop.change_model(
            &self.items,
            &self.modules,
            &self.skills,
            &self.settings,
            Some(&self.cal),
            &mut self.p,
            &mut self.rng,
            &f,
            self.now,
            &|_| (),
        );
        self.result(&msgs, "HangarShipChangeShipModelCommand")
    }

    fn favorite(&mut self, o: &Value) -> Res {
        let f = json!({"shipId": py_str(&o["ship"]), "favourite": truthy(&o["favorite"])});
        let msgs = self.shop.favourite(
            &self.items,
            &self.modules,
            &self.settings,
            &mut self.p,
            &mut self.rng,
            &f,
            self.now,
        );
        self.result(&msgs, "HangarShipFavouriteCommand")
    }

    fn clear(&mut self, o: &Value) -> Res {
        let config = py_int(&o["config"]).filter(|c| *c != 0).unwrap_or(1);
        let f = json!({"wipe": 0, "configId": config, "shipId": py_int(&o["ship"])});
        let msgs = self.shop.clear_config(
            &self.items,
            &self.modules,
            &self.skills,
            &self.settings,
            Some(&self.cal),
            &mut self.p,
            &mut self.rng,
            &f,
            self.now,
            &|_| (),
        );
        self.result(&msgs, "HangarShipClearConfigCommand")
    }

    fn import(&mut self, o: &Value) -> Res {
        let f = json!({"originShipId": py_str(&o["ship"]), "targetShipId": py_str(&o["target"])});
        let msgs = self.shop.import_config(
            &self.items,
            &self.modules,
            &self.skills,
            &self.settings,
            Some(&self.cal),
            &mut self.p,
            &mut self.rng,
            &f,
            self.now,
            &|_| (),
        );
        self.result(&msgs, "HangarShipImportConfigCommand")
    }

    fn delete_ship(&mut self, o: &Value) -> Res {
        let sid = py_str(&o["ship"]);
        if self.p.d["ships"].get(&sid).is_none() {
            return Err("Ship not found.".into());
        }
        if sid == py_str(&self.p.d["active_ship"]) {
            return Err("The active ship can't be removed: make another ship active first.".into());
        }
        dict(&mut self.p.d, "ships").shift_remove(&sid);
        Ok(())
    }

    /// The copy of an item for the target ship: a core is bound to it, an unstable module also works on it.
    fn copy_for(&mut self, i: i64, ship: &str, copies: &mut HashMap<i64, i64>) -> i64 {
        if let Some(new) = copies.get(&i) {
            return *new;
        }
        let new = self.clone_item(i);
        copies.insert(i, new);
        let id = new.to_string();
        let loot = self.loot(new).unwrap_or_default();
        if rng_kind(&self.data, &loot) == Some("qfc") {
            if self.p.d["qfc"].get(&id).is_some() {
                self.p.d["qfc"][&id]["ship"] = json!(ship);
            }
        } else if self.modules.unstable(&loot)
            && !self
                .modules
                .equip_allowed(&mut self.p, &id, ship, &mut self.rng)
        {
            self.modules.state(&mut self.p, &id, &mut self.rng);
            let rec = &mut self.p.d["unstable"][&id];
            let mut ships: BTreeSet<String> = rec["ships"]
                .as_array()
                .into_iter()
                .flatten()
                .map(py_str)
                .collect();
            ships.insert(ship.to_string());
            rec["ships"] = json!(ships);
        }
        new
    }

    /// `op_copy_config`: the target gets copies of the source's items; what it has no slot for is left out.
    fn copy_config(&mut self, o: &Value) -> Res {
        let (src, dst) = (py_str(&o["ship"]), py_str(&o["target"]));
        let ships = &self.p.d["ships"];
        if src == dst || ships.get(&src).is_none() || ships.get(&dst).is_none() {
            return Err("Choose a ship.".into());
        }
        let a = ships[&src].clone();
        let target = ships[&dst]["lootId"].as_str().unwrap_or("").to_string();
        let adapt = o.get("adapt").is_none_or(truthy);
        let with_drones = o.get("drones").is_none_or(truthy);
        let live = |me: &Editor, v: &Value| -> Vec<i64> {
            ids_of(v)
                .into_iter()
                .filter(|i| me.loot(*i).is_some())
                .collect()
        };
        let mut wanted: HashSet<i64> = HashSet::new();
        let mut plan: Vec<(String, String, Vec<i64>)> = Vec::new();
        for (c, cfg) in rows(&a["configs"]) {
            let mut extras = live(self, &cfg["extra"]);
            // the slot CPU first: it opens extra slots
            extras.sort_by_key(|i| !self.loot(*i).is_some_and(|l| self.slot_cpu(&l)));
            let extra_loots: Vec<String> = extras.iter().filter_map(|i| self.loot(*i)).collect();
            for (slot, ids) in rows(cfg) {
                let ids = if slot == "extra" {
                    extras.clone()
                } else {
                    live(self, ids)
                };
                wanted.extend(&ids);
                let mut keep = Vec::new();
                for i in ids {
                    let ok = match slot.as_str() {
                        "upgrades" => {
                            self.modules.equip_allowed(
                                &mut self.p,
                                &i.to_string(),
                                &target,
                                &mut self.rng,
                            ) || (adapt
                                && self.loot(i).is_some_and(|l| self.modules.unstable(&l))
                                && self.modules.all_ships().contains(&target))
                        }
                        "QuantumFluidCore" => self
                            .shop
                            .qfc
                            .state(&self.p, i)
                            .is_some_and(|r| adapt || r["ship"] == target.as_str()),
                        _ => true,
                    };
                    if ok {
                        keep.push(i);
                    }
                }
                let cap = lo_game::stats::capacity(
                    &self.items,
                    &self.modules,
                    &mut self.p,
                    slot,
                    Some(&dst),
                    None,
                    (slot == "extra").then_some(&extra_loots),
                );
                keep.truncate(cap.max(0) as usize);
                plan.push((c.clone(), slot.clone(), keep));
            }
        }
        let mut copies: HashMap<i64, i64> = HashMap::new();
        let mut configs = Map::new();
        for (c, _) in rows(&a["configs"]) {
            configs.insert(c.clone(), json!({}));
        }
        for (c, slot, ids) in plan {
            let new: Vec<i64> = ids
                .into_iter()
                .map(|i| self.copy_for(i, &target, &mut copies))
                .collect();
            configs[&c][&slot] = json!(new);
        }
        let mut side = Map::new();
        if with_drones {
            for key in ["drone_config", "drone_design", "pet_config"] {
                let mut out = json!({});
                for (c, per) in rows(&a[key]) {
                    out[c] = json!({});
                    for (k, v) in rows(per) {
                        out[c][k] = if key == "drone_design" {
                            let mut kinds = json!({});
                            for (kind, i) in rows(v) {
                                let i = i.as_i64().filter(|i| self.loot(*i).is_some());
                                kinds[kind] =
                                    json!(i.map(|i| self.copy_for(i, &target, &mut copies)));
                            }
                            kinds
                        } else {
                            let ids = live(self, v);
                            json!(
                                ids.into_iter()
                                    .map(|i| self.copy_for(i, &target, &mut copies))
                                    .collect::<Vec<_>>()
                            )
                        };
                    }
                }
                side.insert(key.into(), out);
            }
        }
        let b = &mut self.p.d["ships"][&dst];
        dict(b, "configs").extend(configs);
        let cids: Vec<String> = rows(&b["configs"]).map(|(c, _)| c.clone()).collect();
        b.as_object_mut().expect("ship").extend(side);
        let drones = dict(b, "drone_config");
        for c in cids {
            drones.entry(c).or_insert_with(|| json!({}));
        }
        let skipped = wanted.iter().filter(|i| !copies.contains_key(i)).count();
        self.notes
            .push(json!({"kind": "copy_config", "copied": copies.len(), "skipped": skipped}));
        self.refit();
        Ok(())
    }

    // ------------------------------------------------------------------ drones
    fn drone_index(&self, o: &Value) -> Result<usize, String> {
        let uid = py_int(&o["drone"]).unwrap_or(0);
        self.drone_uids()
            .iter()
            .position(|u| *u == uid)
            .ok_or_else(|| "Drone not found.".into())
    }

    fn drone(&mut self, o: &Value) -> Res {
        let k = self.drone_index(o)?;
        let levels = self.items.e["drone_levels"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let x = &mut self.p.d["drones"][k];
        if let Some(v) = o.get("level") {
            let lv = int(Some(v), 1, levels.len() as i64)?;
            let points = |i: i64| levels.get(i as usize).map(|r| whole(&r["points"]));
            let top = points(lv).map_or(BILLION, |n| n - 1);
            x["level"] = json!(lv);
            x["points"] = json!(
                whole(&x["points"])
                    .min(top)
                    .max(points(lv - 1).unwrap_or(0))
            );
        }
        if let Some(v) = o.get("upgrade") {
            let top = max_level(&self.items, x["lootId"].as_str().unwrap_or("")) as i64;
            x["upgrade"] = json!(int(Some(v), 0, if top > 0 { top } else { 16 })?);
        }
        self.p.sync_equipment();
        Ok(())
    }

    fn delete_drone(&mut self, o: &Value) -> Res {
        let k = self.drone_index(o)?;
        let uid = self.drone_uids()[k].to_string();
        for s in dict(&mut self.p.d, "ships").values_mut() {
            for key in ["drone_config", "drone_design"] {
                for c in s
                    .get_mut(key)
                    .and_then(Value::as_object_mut)
                    .into_iter()
                    .flat_map(|m| m.values_mut())
                    .filter_map(Value::as_object_mut)
                {
                    c.shift_remove(&uid);
                }
            }
        }
        if let Some(a) = self.p.d["drones"].as_array_mut() {
            a.remove(k);
        }
        self.p.sync_equipment();
        Ok(())
    }

    /// `op_design_all`: the same design on every drone of a config, free copies first.
    fn design_all(&mut self, o: &Value) -> Res {
        let loot = o["lootId"].as_str().unwrap_or("").to_string();
        let slot = self.design_slot(&loot).ok_or_else(|| unknown(&loot))?;
        let sid = self.sid(o)?;
        let cid = self.cid(o, &sid)?;
        let (mut made, mut done) = (0, 0);
        let uids = self.drone_uids();
        for uid in &uids {
            let at = Place::at(&sid, cid, "drone", *uid, false);
            let cur = self.p.drone(*uid).and_then(|x| {
                self.p
                    .drone_design_iid(x, &slot, Some(&cid.to_string()), Some(&sid))
            });
            if let Some(cur) = cur {
                if self.loot(cur).as_deref() == Some(&loot) {
                    continue;
                }
                self.move_to(&at, false, &[cur])?;
            }
            // free copies: fitted nowhere, or only in this ship's other config
            let free = rows(&self.p.d["items"])
                .filter(|(_, l)| l.as_str() == Some(&loot))
                .filter_map(|(i, _)| i.parse::<i64>().ok())
                .find(|i| {
                    self.places(*i)
                        .iter()
                        .all(|p| p.ship == sid && p.config != cid)
                });
            let i = match free {
                Some(i) => i,
                None => {
                    made += 1;
                    self.grant(&loot)?
                }
            };
            done += i64::from(self.move_to(&at, true, &[i]).is_ok());
        }
        self.notes
            .push(json!({"kind": "design_all", "done": done, "made": made, "drones": uids.len()}));
        self.refit();
        Ok(())
    }

    // ------------------------------------------------------------------ counters
    fn ammunition(&mut self, o: &Value) -> Res {
        for (loot, n) in rows(&o["counts"]) {
            if !loot.starts_with("ammunition_") {
                return Err(unknown(loot));
            }
            let n = int(Some(n), 0, TRILLION)?;
            dict(&mut self.p.d, "ammunition").insert(loot.clone(), json!(n));
        }
        Ok(())
    }

    fn ore(&mut self, o: &Value) -> Res {
        let mut cur: BTreeMap<i64, i64> = self.p.d["ores"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| (whole(&m["oreType"]["typeValue"]), whole(&m["count"])))
            .collect();
        for (t, n) in rows(&o["counts"]) {
            let t = t
                .trim()
                .parse()
                .map_err(|_| format!("A number was expected: {t}"))?;
            cur.insert(t, int(Some(n), 0, BILLION)?);
        }
        self.p.d["ores"] = cur
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(t, n)| {
                json!({"_": "OreCountModule", "oreType": {"_": "OreTypeModule", "typeValue": t},
                       "count": n})
            })
            .collect();
        self.p.sync_cargo(&self.settings);
        Ok(())
    }

    fn resource(&mut self, o: &Value) -> Res {
        for (loot, n) in rows(&o["counts"]) {
            if !loot.starts_with("resource_") {
                return Err(unknown(loot));
            }
            let n = int(Some(n), 0, TRILLION)?;
            let d = dict(&mut self.p.d, "other_items");
            if n != 0 {
                d.insert(loot.clone(), json!(n));
            } else {
                d.shift_remove(loot);
            }
        }
        Ok(())
    }

    /// `op_booster`: stored like a booster dropped by an alien; an alias as the boosters it stands for.
    fn booster(&mut self, o: &Value) -> Res {
        for (loot, sec) in rows(&o["durations"]) {
            if !lo_game::booster::is_booster(&self.items, loot) {
                return Err(unknown(loot));
            }
            let sec = int(Some(sec), 0, 100_000_000)?;
            let alias = self.items.o6["boosters"]["alias"].get(loot);
            let kinds: Vec<String> = match alias.and_then(Value::as_array) {
                Some(a) => a.iter().map(|x| py_str(&x[0])).collect(),
                None => vec![loot.clone()],
            };
            let b = dict(&mut self.p.d, "boosters");
            b.shift_remove(loot);
            for k in kinds {
                if sec > 0 {
                    b.insert(k, json!({"end_time": 0, "remaining": sec as f64}));
                } else {
                    b.shift_remove(&k);
                }
            }
        }
        self.apply_stats();
        Ok(())
    }

    fn cpu_charges(&mut self, o: &Value) -> Res {
        let loot = o["lootId"].as_str().unwrap_or("");
        if self.items.e["extras"][loot].get("right").is_none() {
            return Err(unknown(loot));
        }
        let n = int(o.get("right"), 0, 1_000_000)?;
        dict(&mut self.p.d, "extra_uses").insert(loot.into(), json!(n));
        Ok(())
    }

    // ------------------------------------------------------------------ P.E.T., state, resets
    fn pet(&mut self, o: &Value) -> Res {
        if truthy(&o["give"]) {
            let name = o["name"].as_str().unwrap_or("");
            pet::grant(&self.items, &mut self.p, name);
        }
        if !pet::owned(&self.p) {
            return Err("This save has no P.E.T.".into());
        }
        let data = &self.items.e["pet"];
        let d = &mut self.p.d["pet"];
        if let Some(name) = o.get("name").map(py_str) {
            let name: String = name.trim().chars().take(24).collect();
            if !name.is_empty() {
                d["name"] = json!(name);
            }
        }
        if let Some(v) = o.get("level") {
            let levels = data["levels"].as_array().map_or(0, Vec::len) as i64;
            let lv = int(Some(v), 0, levels - 1)?;
            d["level"] = json!(lv);
            d["ep"] = data["levels"][lv as usize]["ep"].clone();
        }
        if let Some(v) = o.get("fuel") {
            d["fuel"] = json!(int(Some(v), 0, whole(&data["max_fuel"]))?);
        }
        for (slot, n) in rows(&o["slot"]) {
            if let Some(top) = data["max_slots"].get(slot) {
                let n = int(Some(n), 0, whole(top))?;
                dict(d, "slot").insert(slot.clone(), json!(n));
            }
        }
        if truthy(&o["all_slots"]) {
            let all = data["max_slots"].as_object().cloned().unwrap_or_default();
            dict(d, "slot").extend(all);
        }
        if truthy(&o["repair"]) {
            d["destroyed"] = json!(false);
            let hp = pet::hp_max_now(&self.items, &mut self.p, self.now);
            self.p.d["pet"]["hp"] = json!(hp);
        }
        Ok(())
    }

    fn repair(&mut self) -> Res {
        let g = &mut self.p.d["ship"];
        for (key, max, none) in [("hitPoints", "hitMax", 1), ("shield", "shieldMax", 0)] {
            let v = g.get(max).or_else(|| g.get(key)).cloned();
            g[key] = v.unwrap_or(json!(none));
        }
        g["nanoHull"] = json!(0);
        Ok(())
    }

    fn keybinds(&mut self) -> Res {
        self.p.d["key_bindings"] = self.seed["UserKeyBindingsUpdate"]
            .get("changedKeyBindings")
            .cloned()
            .unwrap_or_else(|| json!([]));
        Ok(())
    }

    fn reset(&mut self, o: &Value) -> Res {
        let seed = |key: &str, none: Value| {
            Some(&self.seed[key])
                .filter(|v| truthy(v))
                .cloned()
                .unwrap_or(none)
        };
        let d = &mut self.p.d;
        for part in o["sections"].as_array().into_iter().flatten() {
            match part.as_str().unwrap_or("") {
                "" => {}
                "hints" => {
                    for k in ["tips_shown", "hints_closed", "event_notification"] {
                        d.as_object_mut().expect("profile").shift_remove(k);
                    }
                }
                "ui" => d["ui"] = seed("UILayoutCommand", json!({"featureBars": []})),
                "game_settings" => d["settings"] = seed("UserSettingsCommand", json!({})),
                "active_quests" => {
                    dict(d, "quests").insert("active".into(), json!({}));
                }
                "history" => {
                    d["logbook"] = json!([]);
                    d["account_history"] = json!([]);
                }
                other => return Err(format!("Unknown section: {other}")),
            }
        }
        Ok(())
    }
}
