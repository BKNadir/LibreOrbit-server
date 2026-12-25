//! What the panel's game menus show while the game runs (OpenOrbit's `panel_channel.py`: Shop, Hangar, Skylab, Auction).

use crate::auction::Auction;
use crate::event_calendar::EventCalendar;
use crate::items::ItemData;
use crate::ship_module::ShipModules;
use crate::shop::{self, Shop};
use crate::skylab::Skylab;
use crate::{combat_items, extras, pet, stats};
use lo_core::settings::{Settings, truthy};
use lo_save::Profile;
use lo_save::hangar::{num, py_str};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// `pet.ALL_SLOTS`.
const PET_SLOTS: [&str; 6] = [
    "lasers",
    "generators",
    "gears",
    "protocols",
    "visual",
    "heat",
];

/// The data the views read, with the player's save.
pub struct View<'a> {
    pub shop: &'a Shop,
    pub items: &'a ItemData,
    pub modules: &'a ShipModules,
    pub settings: &'a Settings,
    pub p: &'a mut Profile,
    /// `in_station`: the equipment can change now.
    pub in_station: bool,
    pub now: f64,
}

/// `dict(wallet(s), **more)`.
fn with(mut wallet: Value, more: Value) -> Value {
    if let (Some(w), Value::Object(m)) = (wallet.as_object_mut(), more) {
        w.extend(m);
    }
    wallet
}

fn ids(v: Option<&Value>) -> impl Iterator<Item = &Value> {
    v.and_then(Value::as_array).into_iter().flatten()
}

/// `item`: an id with its lootId, or nothing.
fn item(p: &Profile, id: &Value) -> Option<Value> {
    let loot = p.d["items"].get(py_str(id)).filter(|_| truthy(id))?;
    Some(json!({"id": id, "lootId": loot}))
}

impl View<'_> {
    /// `wallet`: the money, the company (the ships' icons) and whether the ship is docked.
    pub fn wallet(&self) -> Value {
        let pilot = &self.p.d["pilot"];
        let money = |k: &str| pilot.get(k).cloned().unwrap_or(json!(0));
        let company = match pilot["factionId"].as_i64() {
            Some(1) => "mmo",
            Some(3) => "vru",
            _ => "eic",
        };
        json!({"credits": money("credits"), "uridium": money("uridium"), "in_station": self.in_station, "company": company})
    }

    /// `GET /shop`: the categories and their products, as the client sees them.
    pub fn shop(&mut self, cal: Option<&EventCalendar>) -> Value {
        let mut found = Map::new();
        for c in self.shop.lists.keys() {
            let list = self
                .shop
                .shop_list(self.items, self.settings, self.p, c, self.now, cal);
            if let Some((_, mut m)) = list
                && truthy(&m["itemList"])
            {
                found.insert(c.clone(), m["itemList"].take());
            }
        }
        let first = self.shop.lists.values().next();
        let mut order: Vec<&str> = ids(first.and_then(|l| l.get("promptList")))
            .filter_map(|p| p["category"].as_str())
            .filter(|c| found.contains_key(*c))
            .collect();
        let rest = found.keys().filter(|c| !order.contains(&c.as_str()));
        let rest: Vec<&str> = rest.map(String::as_str).collect();
        order.extend(rest);
        with(
            self.wallet(),
            json!({"categories": order, "items": found.clone()}),
        )
    }

    /// `cpus`: the on/off CPUs and the auto-buy CPUs of the active config, with the ammo they can buy.
    fn cpus(&mut self) -> Vec<Value> {
        let fitted = extras::equipped(self.p, None);
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for l in fitted.iter().filter(|l| seen.insert(l.as_str())) {
            if self.items.s()["on_off"].get(l).is_some() {
                let on = combat_items::toggled(self.items, self.p, l);
                out.push(json!({"lootId": l, "type": "ackapa", "on": on}));
            }
            let extra = self.items.extras().get(l);
            let Some(cfg) = extra.and_then(|e| e.get("auto_pickup")) else {
                continue;
            };
            let kinds: &[&str] = match cfg["type"].as_str() {
                Some("laser") => &["ammunition_laser_"],
                Some("rocket") => &["ammunition_rocket_", "ammunition_rocketlauncher_"],
                _ => continue,
            };
            let held = self.p.d["items"].as_object();
            let id = held
                .into_iter()
                .flatten()
                .filter(|(_, x)| *x == l)
                .filter_map(|(i, _)| i.parse::<i64>().ok())
                .next_back();
            let Some(id) = id else { continue };
            let mut options: Vec<&String> = self
                .shop
                .catalog
                .keys()
                .filter(|c| kinds.iter().any(|k| c.starts_with(k)))
                .filter(|c| self.shop.price(self.items, self.p, c, 1).is_some())
                .collect();
            options.sort();
            let selected = self.p.d.get("auto_buy_ammo").and_then(|a| a.get(l));
            out.push(json!({"lootId": l, "id": id, "type": "ammunition", "threshold": cfg["threshold"], "count": cfg["count"],
                            "selected": selected, "options": options}));
        }
        out
    }

    /// `GET /hangar`: the ships, both configs of the chosen one, the drones, the P.E.T., the CPUs and what can still be fitted.
    pub fn hangar(&mut self, ship: &str) -> Value {
        let sid = if self.p.d["ships"].get(ship).is_some() {
            ship.to_string()
        } else {
            py_str(&self.p.d["active_ship"])
        };
        let sid = sid.as_str();
        let record = self.p.ship(Some(sid)).clone();
        let mut cids: Vec<String> = record["configs"]
            .as_object()
            .map(|c| c.keys().cloned().collect())
            .unwrap_or_default();
        cids.sort();
        let capacity = |p: &mut Profile, slot: &str, cid: Option<&str>| {
            stats::capacity(self.items, self.modules, p, slot, Some(sid), cid, None)
        };
        let slots: Vec<&str> = shop::SLOT_PREFIXES
            .iter()
            .map(|(_, y)| *y)
            .filter(|y| capacity(self.p, y, None) > 0)
            .collect();
        let owned = pet::owned(self.p);
        let (mut configs, mut drones, mut pets) = (Map::new(), Map::new(), Map::new());
        for cid in &cids {
            let c = Some(cid.as_str());
            let cfg = self.p.config(c, Some(sid));
            let mut rows = Map::new();
            for y in &slots {
                let n = capacity(self.p, y, c);
                let fitted: Vec<Value> = ids(cfg.get(*y)).filter_map(|i| item(self.p, i)).collect();
                rows.insert(y.to_string(), json!({"capacity": n, "items": fitted}));
            }
            configs.insert(cid.clone(), Value::Object(rows));
            let cfg = self.p.drone_config(c, Some(sid));
            let list: Vec<Value> = ids(Some(&self.p.d["drones"]))
                .map(|x| {
                    let loot = x["lootId"].as_str().unwrap_or("");
                    let slot = self.items.e["drones"].get(loot).and_then(|d| d.get("slot"));
                    let worn = |slot: &str| {
                        self.p
                            .drone_design_iid(x, slot, c, Some(sid))
                            .and_then(|i| item(self.p, &json!(i)))
                    };
                    let fitted: Vec<Value> = ids(cfg.get(&py_str(&x["uid"])))
                        .filter_map(|i| item(self.p, i))
                        .collect();
                    json!({"id": x["uid"], "lootId": loot, "capacity": slot.cloned().unwrap_or(json!(1)), "items": fitted,
                           "design": worn("design"), "appearance": worn("visual")})
                })
                .collect();
            drones.insert(cid.clone(), Value::Array(list));
            if owned {
                let cfg = self.p.pet_config(c, Some(sid));
                let mut rows = Map::new();
                for y in PET_SLOTS {
                    let n = pet::open_slots(self.items, self.p, y);
                    let price = pet::slot_price(self.items, self.settings, self.p, y);
                    let fitted: Vec<Value> =
                        ids(cfg.get(y)).filter_map(|i| item(self.p, i)).collect();
                    rows.insert(
                        y.to_string(),
                        json!({"capacity": n, "items": fitted, "price": price}),
                    );
                }
                pets.insert(cid.clone(), Value::Object(rows));
            }
        }
        let ships: Vec<Value> = self.p.d["ships"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, g)| {
                let has = |f: &str| g.get(f).is_some_and(truthy);
                json!({"id": k, "lootId": g["lootId"], "design": g.get("design"), "active": *k == py_str(&self.p.d["active_ship"]),
                       "favorite": has("favorite"), "registered": has("saved_config")})
            })
            .collect();
        let pet_info = owned.then(|| {
            let need = self.items.e["pet"]["heat"]["slot_level"]
                .as_i64()
                .unwrap_or(4);
            let unlocked = pet::heat_lv(self.items, self.p, self.now) >= need;
            let d = &self.p.d["pet"];
            json!({"name": d.get("name"), "level": d.get("level"), "rename_price": pet::rename_price(self.items, self.settings),
                   "heat_unlocked": unlocked})
        });
        let inventory = self.inventory(sid, &slots, owned);
        let cpus = self.cpus();
        with(
            self.wallet(),
            json!({
                "ship": sid, "active_config": py_str(&record["active_config"]), "ships": ships, "slots": slots, "configs": configs,
                "drones": drones, "pet": if pets.is_empty() { Value::Null } else { Value::Object(pets) }, "pet_slots": PET_SLOTS,
                "pet_info": pet_info, "designs": self.shop.designs(self.p, Some(sid)), "appearance": self.p.ship_look(Some(sid)),
                "inventory": inventory, "cpus": cpus, "portal_hangar": truthy(&self.settings.get("portal_hangar")),
            }),
        )
    }

    /// The items that fit on this ship, or can be sold. Those of another ship are hidden; those of one config stay for the other.
    fn inventory(&self, sid: &str, slots: &[&str], owned: bool) -> Vec<Value> {
        let p = &*self.p;
        let places = p.item_places();
        let mut out = Vec::new();
        for (i, l) in p.d["items"].as_object().into_iter().flatten() {
            let (Ok(id), Some(l)) = (i.parse::<i64>(), l.as_str()) else {
                continue;
            };
            let place = places.get(&id);
            if place.is_some_and(|(s, _)| s != sid)
                || l.starts_with("drone_")
                || l.starts_with("ship_")
            {
                continue;
            }
            let design = self.items.e["drone_designs"].get(l).is_some();
            let mut targets = Vec::new();
            if shop::slot_of(l).is_some_and(|s| slots.contains(&s)) {
                targets.push("ship");
            }
            if design || shop::drone_ok(self.items, l) {
                targets.push("drone");
            }
            if owned && shop::pet_slot_for(l).is_some() {
                targets.push("pet");
            }
            let sale = if l.starts_with("equipment_core_") {
                None
            } else {
                self.shop.sale_value(self.items, self.settings, p, l, 1)
            };
            let sale = sale.filter(|_| place.is_none());
            if targets.is_empty() && sale.is_none() {
                continue;
            }
            let other = if design { "design" } else { "other" };
            let level = p.d.get("upgrade_level").and_then(|m| m.get(i));
            out.push(json!({
                "id": id, "lootId": l, "targets": targets, "level": level.and_then(num).unwrap_or(0.0) as i64,
                "slot": shop::slot_of(l).or_else(|| shop::pet_slot_for(l)).unwrap_or(other),
                "selling": sale, "configs": place.map(|(_, c)| c.clone()).unwrap_or_default(),
            }));
        }
        out
    }

    /// `GET /skylab`: the modules, the storage, the energy and the transport under way.
    pub fn skylab(&mut self, sky: &Skylab) -> Value {
        let more = sky.panel(self.settings, self.p, self.now);
        with(self.wallet(), more)
    }

    /// `GET /auction`: the lots, the periods, the history and the events.
    pub fn auction(&mut self, auction: &Auction) -> Value {
        let more = auction.panel(self.shop, self.items, self.settings, self.p, self.now);
        with(self.wallet(), more)
    }
}
