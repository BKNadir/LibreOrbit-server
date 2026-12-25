//! The shop's login counters and item builders (OpenOrbit's `shop.py`: `item_id`, `inv_item`, `drone_item`,
//! `drone_msgs`, `count_msgs`). The catalogue, the purchases, the hangar and the lab come next; the particle cannons
//! (`particle.py`) are not ported, so their `star` is 0.

use crate::booster;
use crate::bundles::Msg;
use crate::combat_items;
use crate::event_calendar::EventCalendar;
use crate::inventory;
use crate::items::ItemData;
use crate::ranks;
use crate::ship_module::ShipModules;
use crate::skill_tree::SkillTree;
use crate::upgrades;
use lo_core::pyrandom::Random;
use lo_core::settings::{Settings, fmt_g, truthy};
use lo_data::GameData;
use lo_save::Profile;
use lo_save::hangar::{num, py_str};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// The shop data the login counters and the prices read.
pub struct Shop {
    /// The Assembly recipes' materials (`ASM.INGREDIENTS`).
    pub assembly_ingredients: HashSet<String>,
    /// The shop's categories (`lists`): category -> ShopItemListCommand.
    pub(crate) lists: Map<String, Value>,
    /// The Clan Battle Stations' modules in the hangar and in Assembly.
    pub cbs: Option<std::sync::Arc<crate::cbs::Cbs>>,
    /// lootId -> the extra shop row (`extra_entry`).
    extra_entry: Map<String, Value>,
    /// lootId -> the shop item (`catalog`).
    pub(crate) catalog: Map<String, Value>,
    /// lootId -> uridium price of a "Payment" item (`payment`).
    payment: Map<String, Value>,
    /// lootId -> credit price of a market-balance item (`credit`).
    credit: Map<String, Value>,
    /// The World Editor's products (`WORLD_SHOP`).
    world_shop: Map<String, Value>,
    /// The recorded hangar inventory item (`item_tpl`).
    item_tpl: Option<Value>,
    /// lootId -> the itemId in the recording (`tpl_ids`).
    tpl_ids: HashMap<String, i64>,
    /// The recorded hangar list message (`ships_tpl`).
    ships_tpl: Option<Value>,
    /// The recorded hangar equipment message (`equip_tpl`).
    equip_tpl: Option<Value>,
    /// The recorded ship detail message (`detail_tpl`).
    detail_tpl: Option<Value>,
    /// The client's message keys (`BASEKEY`, `message_keys.json`).
    basekeys: Map<String, Value>,
    /// The event appearance loots (`event_appearances.ITEMS`).
    appearance_looks: HashSet<String>,
    /// The panel setting that keeps them in the shop (`event_appearances.D['setting']`).
    appearance_setting: Option<String>,
    /// The keyed boxes' keys (`loot.KEYS`), sold in the shop, and their counter on the screen.
    loot_keys: HashMap<String, Option<String>>,
    /// The formations' sale rules (`FORM_RULES`: minimum drones, weekly sale calendar).
    formation_rules: Map<String, Value>,
    /// The recorded shop's weekly offers (`SALE_RULES`: level-up and subscription sales).
    sale_rules: Map<String, Value>,
    /// The Stellar Pathfinder packages (`stores.SP['packages']`) and their level window.
    sp_pkg: HashSet<String>,
    sp_level: (i64, Option<i64>),
    /// The EP table (`levels.json`): (level, EP needed).
    levels: Vec<(i64, i64)>,
    /// The event stores (Mileage Market, VIP Merchant, Returnee Login ...).
    pub stores: crate::stores::Stores,
    /// The endless modes' passes: a VIP badge bought opens their VIP track.
    passes: crate::mode_passes::ModePasses,
    /// The Uridium Bank's ceiling (`bank.B['maximum']`), credited by the uridium rewards.
    bank_max: i64,
    /// The client's language (the chat's `ChatAuthenticateUserRequest`; the raw refusal texts are English until then).
    pub lang: String,
    /// The particle cannons and breakers (`particle.py`), for the Restabilize list of a chip reward.
    pub particle: crate::particle::Particle,
    /// Chromin Rush (`chromin.py`): the currency's cap and conversions.
    pub chromin: crate::chromin::Chromin,
    /// The Quantum Fluid Cores and the Hyperforge (`qfc.py`).
    pub qfc: crate::qfc::Qfc,
    /// The Xeno Resonators' hangar rows (`resonator.py`).
    pub resonator: crate::resonator::Resonator,
    /// The N.O.V.A. captains (`nova.py`).
    pub nova: crate::nova::Nova,
}

/// What the client's inventory already has in this session (`inst_sent`, `disc_sent`).
#[derive(Default)]
pub struct SentItems {
    items: Option<u64>,
    discounts: Option<(f64, f64)>,
}

impl Shop {
    pub fn load(data: &GameData) -> Result<Shop, String> {
        let responses = data.raw("defaults/responses.json").unwrap_or(Value::Null);
        let items = data
            .raw("items.json")
            .map_err(|e| format!("items.json: {e}"))?;
        let prices = data.raw("prices.json").unwrap_or(Value::Null);
        let world = data.load("shop").unwrap_or(Value::Null);
        let mut item_tpl = None;
        let mut tpl_ids: HashMap<String, i64> = HashMap::new();
        let mut ships_tpl = None;
        let mut equip_tpl = None;
        let mut detail_tpl = None;
        for e in responses["HangarListRequest"]
            .as_array()
            .into_iter()
            .flatten()
        {
            for m in e["response"].as_array().into_iter().flatten() {
                if m["_m"] != "HangarShipsCommand" {
                    continue;
                }
                if ships_tpl.is_none() {
                    ships_tpl = Some(m.clone());
                }
                for pack in m["items"].as_array().into_iter().flatten() {
                    for it in pack["items"].as_array().into_iter().flatten() {
                        if item_tpl.is_none() {
                            item_tpl = Some(it.clone());
                        }
                        if let (Some(loot), Some(id)) = (
                            it.get("lootId").and_then(Value::as_str),
                            it.get("itemid").and_then(Value::as_i64),
                        ) {
                            tpl_ids.entry(loot.to_string()).or_insert(id);
                        }
                    }
                }
            }
        }
        for e in responses["HangarShipEquipmentRequest"]
            .as_array()
            .into_iter()
            .flatten()
        {
            for m in e["response"].as_array().into_iter().flatten() {
                if m["_m"] == "HangarShipEquipmentCommand" && equip_tpl.is_none() {
                    equip_tpl = Some(m.clone());
                }
            }
        }
        for e in responses["HangarShipDetailRequest"]
            .as_array()
            .into_iter()
            .flatten()
        {
            for m in e["response"].as_array().into_iter().flatten() {
                if m["_m"] == "HangarShipDetailCommand" && detail_tpl.is_none() {
                    detail_tpl = Some(m.clone());
                }
            }
        }
        let recipes = data
            .raw("recipes.json")
            .map_err(|e| format!("recipes.json: {e}"))?;
        let mut assembly_ingredients = HashSet::new();
        for r in recipes["recipes"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, r)| r)
        {
            for (loot, _) in r["parts"].as_object().into_iter().flatten() {
                assembly_ingredients.insert(loot.clone());
            }
        }
        let (lists, catalog, payment, extra_entry, credit) =
            build_catalog(&responses, &items, &prices);
        let world_shop = world["products"].as_object().cloned().unwrap_or_default();
        let basekeys = data
            .raw("message_keys.json")
            .ok()
            .and_then(|m| m["keys"].as_object().cloned())
            .unwrap_or_default();
        let appearances = data.raw("event_appearances.json").unwrap_or(Value::Null);
        let appearance_looks = appearances["looks"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        let appearance_setting = appearances["setting"].as_str().map(str::to_string);
        let mut loot_keys = HashMap::new();
        let boxes = data.raw("boxes.json").ok();
        let boxes = boxes.as_ref().and_then(|v| v["boxes"].as_object());
        for b in boxes.into_iter().flat_map(Map::values) {
            // the first box type that uses it has the counter
            if let Some(key) = b["key"].as_str() {
                let code = b["code"].as_str().map(str::to_string);
                loot_keys.entry(key.to_string()).or_insert(code);
            }
        }
        // `stores.py`: the Stellar packages' level window
        let stores = data.raw("stores.json").unwrap_or(Value::Null);
        let sp_pkg = stores["stellar"]["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["lootId"].as_str().map(str::to_string))
            .collect();
        let level = stores["stellar"]["level"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let sp_level = (
            level.first().and_then(Value::as_i64).unwrap_or(1),
            level.get(1).and_then(Value::as_i64),
        );
        let bank_max = data
            .raw("bank.json")
            .ok()
            .and_then(|b| b["maximum"].as_i64())
            .unwrap_or(0);
        // `SALE_RULES`: the recorded shop's weekly offers (event_calendar levelup_sale / subscription_sale)
        let mut sale_rules = Map::new();
        for suffix in ["s", "m", "l", "xl"] {
            sale_rules.insert(
                format!("package_event-deal-levelup-{suffix}"),
                json!({"calendar": "levelup_sale"}),
            );
        }
        sale_rules.insert(
            "deal_best-subscription".into(),
            json!({"calendar": "subscription_sale"}),
        );
        let formation_rules = items["formation_rules"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        Ok(Shop {
            particle: crate::particle::Particle::load(data)?,
            chromin: crate::chromin::Chromin::load(data)?,
            qfc: crate::qfc::Qfc::load(data)?,
            resonator: crate::resonator::Resonator::load(data)?,
            nova: crate::nova::Nova::load(data)?,
            assembly_ingredients,
            cbs: None,
            lists,
            extra_entry,
            catalog,
            payment,
            credit,
            world_shop,
            item_tpl,
            tpl_ids,
            ships_tpl,
            equip_tpl,
            detail_tpl,
            basekeys,
            appearance_looks,
            appearance_setting,
            loot_keys,
            formation_rules,
            sale_rules,
            sp_pkg,
            sp_level,
            stores: crate::stores::Stores::load(data)?,
            passes: crate::mode_passes::ModePasses::load(data)?,
            levels: data
                .load("levels.json")
                .map_err(|e| format!("levels.json: {e}"))?["levels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| Some((num(&r[0])? as i64, num(&r[1])? as i64)))
                .collect(),
            bank_max,
            lang: "en".into(),
        })
    }

    /// `item_id`: the recorded id, otherwise the one derived from the lootId (`p.item_id`).
    pub fn item_id(&self, p: &Profile, loot: &str) -> i64 {
        if let Some(id) = p.d.get("item_id").and_then(|m| m.get(loot)).and_then(num) {
            return id as i64;
        }
        if let Some(id) = self.tpl_ids.get(loot) {
            return *id;
        }
        900_000_000 + (crc32fast::hash(loot.as_bytes()) as i64 % 90_000_000)
    }

    /// `hangar_id`: the active ship's hangar.
    pub fn hangar_id(&self, p: &Profile) -> i64 {
        p.ship(None).get("hangarId").and_then(num).unwrap_or(0.0) as i64
    }

    /// `discount()`: the uridium discount (Premium 5% for everyone, plus Shop Discount while it runs), rounded to 4 places.
    pub fn discount(&self, items: &ItemData, p: &Profile, now: f64) -> f64 {
        let m = &items.e["shop_discount"];
        let premium = m["premium_rate"].as_f64().unwrap_or(0.0);
        let running = p.d.get("shop_discount").and_then(num).unwrap_or(0.0) > now;
        let ratio = if running {
            m["ratio"].as_f64().unwrap_or(0.0)
        } else {
            0.0
        };
        format!("{:.4}", premium + ratio)
            .parse::<f64>()
            .unwrap_or(premium + ratio)
    }

    /// `price`: (currency field, unit price) or None for an item not in the save.
    pub fn price(
        &self,
        items: &ItemData,
        p: &Profile,
        loot: &str,
        level: i64,
    ) -> Option<(String, Value)> {
        if let Some(wp) = self.world_price(items, loot) {
            return Some(wp);
        }
        if items.e["drones"].get(loot).is_some() {
            return self.drone_price(items, p, loot);
        }
        if loot == items.e["pet"]["hp_upgrade"]["loot"].as_str().unwrap_or("") {
            return self
                .hull_price(items, p)
                .map(|v| ("uridium".to_string(), v));
        }
        if let Some(prices) = level_prices(items, loot)
            && self.catalog.contains_key(loot)
        {
            let idx = level.clamp(1, prices.len() as i64) as usize - 1;
            return Some(("uridium".to_string(), prices[idx].clone()));
        }
        if let Some(v) = self.payment.get(loot) {
            return Some(("uridium".to_string(), v.clone()));
        }
        if let Some(v) = self.credit.get(loot) {
            return Some(("credits".to_string(), v.clone()));
        }
        let it = self.catalog.get(loot)?;
        if it["cost"].as_str() == Some("Payment") {
            return None;
        }
        let currency = match it["currency"].as_str() {
            Some("virtual") => "credits",
            Some("real") => "uridium",
            _ => return None,
        };
        let first = it["price"].as_array()?.first()?.clone();
        if first.as_f64().unwrap_or(0.0) < 0.0 {
            return None;
        }
        Some((currency.to_string(), first))
    }

    /// `world_price`: the World Editor's price, excluding the items priced by their own rule.
    fn world_price(&self, items: &ItemData, loot: &str) -> Option<(String, Value)> {
        let w = self.world_shop.get(loot)?;
        let price = w.get("price").filter(|v| !v.is_null())?.clone();
        if !self.catalog.contains_key(loot) {
            return None;
        }
        if items.e["drones"].get(loot).is_some() {
            return None;
        }
        if loot == items.e["pet"]["hp_upgrade"]["loot"].as_str().unwrap_or("") {
            return None;
        }
        if level_prices(items, loot).is_some() {
            return None;
        }
        let currency = if w["currency"].as_str() == Some("C") {
            "credits"
        } else {
            "uridium"
        };
        Some((currency.to_string(), price))
    }

    /// `drone_price`: by which drone of the same type it is.
    pub(crate) fn drone_price(
        &self,
        items: &ItemData,
        p: &Profile,
        loot: &str,
    ) -> Option<(String, Value)> {
        let info = items.e["drones"].get(loot)?;
        let n = p.d["drones"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|x| x["lootId"].as_str() == Some(loot))
            .count();
        let prices = info["prices"].as_array()?;
        let idx = n.min(prices.len().saturating_sub(1));
        Some((
            info["currency"].as_str().unwrap_or("").to_string(),
            prices[idx].clone(),
        ))
    }

    /// `hull_price`: the next P.E.T. HP upgrade's uridium price, if one is left.
    fn hull_price(&self, items: &ItemData, p: &Profile) -> Option<Value> {
        if !p.d.get("pet").is_some_and(truthy) {
            return None;
        }
        let d = p.d.get("pet")?;
        let n = d.get("hp_upgrade").and_then(num).unwrap_or(0.0) as usize;
        let level = d.get("level").and_then(num).unwrap_or(0.0) as usize;
        let prices = items.e["pet"]["hp_upgrade"]["prices"].as_array()?;
        (n < level.min(prices.len())).then(|| prices[n].clone())
    }

    /// `buy_price`: `price` times the panel's shop price multiplier (and Shop Discount for uridium).
    pub fn buy_price(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &Profile,
        loot: &str,
        level: i64,
        now: f64,
    ) -> Option<(String, Value)> {
        let pr = self.price(items, p, loot, level)?;
        let uri = pr.0 == "uridium";
        let k = settings.multiplier("shop_price", Some(if uri { "uridium" } else { "credits" }))
            * if uri {
                1.0 - self.discount(items, p, now)
            } else {
                1.0
            };
        if k == 1.0 {
            Some(pr)
        } else {
            Some((pr.0, json!(pr.1.as_f64().unwrap_or(0.0) * k)))
        }
    }

    /// `extension_stage`: the appearance tied to the number of lasers (1-3).
    pub fn extension_stage(&self, items: &ItemData, p: &Profile) -> i64 {
        let n =
            p.d.get("equipment")
                .and_then(|e| e.get("laser"))
                .and_then(Value::as_array)
                .map_or(0.0, |a| a.len() as f64);
        let cap = self.capacity_laser(items, p).max(1) as f64;
        (3.0 * n / cap).ceil().clamp(1.0, 3.0) as i64
    }

    /// `capacity('laser')`: the ship's laser slots, with the worn design's own and the client's cap.
    fn capacity_laser(&self, items: &ItemData, p: &Profile) -> i64 {
        let s = p.ship(None);
        let loot = s["lootId"].as_str().unwrap_or("");
        let design = s.get("design").and_then(Value::as_str).unwrap_or("");
        let row = &items.e["ships"][loot];
        let over = items.e["designs"].get(design).filter(|v| truthy(v));
        let n = over
            .and_then(|o| o.get("laser"))
            .or_else(|| row.get("laser"))
            .and_then(num)
            .unwrap_or(15.0);
        let look = if design.is_empty() { loot } else { design };
        if let Some(client) = items.client_items["items"]
            .get(look)
            .or_else(|| items.client_items["items"].get(loot))
            && let Some(lasers) = client
                .get("slots")
                .and_then(|s| s.get("lasers"))
                .and_then(num)
        {
            return n.min(lasers) as i64;
        }
        n as i64
    }

    /// `quick_buy_status`: a quick-buy shortcut's state (`activatable` follows the money).
    pub fn quick_buy_status(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &Profile,
        menu: &Map<String, Value>,
        menu_id: &str,
        now: f64,
    ) -> Option<Value> {
        let base = menu.get(menu_id)?.clone();
        let pr = self.buy_price(items, settings, p, &menu_id[4..], 1, now)?;
        let mut st = base;
        let counter = st.get("counterValue").and_then(num).unwrap_or(1.0).max(1.0);
        let need = (pr.1.as_f64().unwrap_or(0.0) * counter - 1e-9).ceil() as i64;
        let have = p.d["pilot"].get(&pr.0).and_then(num).unwrap_or(0.0) as i64;
        let ok = have >= need;
        if let Some(o) = st.as_object_mut() {
            o.insert("activatable".into(), json!(ok));
        }
        for tip in ["toolTipSlotBar", "toolTipItemBar"] {
            if let Some(lines) = st
                .get_mut(tip)
                .and_then(|t| t.get_mut("commandList"))
                .and_then(Value::as_array_mut)
            {
                lines.retain(|l| {
                    l.get("baseKey").and_then(Value::as_str) != Some("ttip_currency_missing")
                });
                if !ok {
                    lines.push(currency_missing_line(&pr.0));
                }
            }
        }
        Some(st)
    }

    /// `quick_buy_msgs`: the quick-buy shortcuts' states (optionally only one currency's).
    pub fn quick_buy_msgs(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &Profile,
        menu: &Map<String, Value>,
        currency: Option<&str>,
        now: f64,
    ) -> Vec<Msg> {
        let mut keys: Vec<&String> = menu.keys().filter(|k| k.starts_with("buy_")).collect();
        keys.sort();
        let mut out = Vec::new();
        for mid in keys {
            if let Some(pr) = self.price(items, p, &mid[4..], 1)
                && currency.is_none_or(|c| pr.0 == c)
                && let Some(st) = self.quick_buy_status(items, settings, p, menu, mid, now)
            {
                out.push(("MenuItemStatusCommand".to_string(), st));
            }
        }
        out
    }

    /// `login_msgs`: the messages OpenOrbit adds to the ready bundle (appearance, shield, counters, discount, quick-buy).
    // The systems it reads are the session's own (data, settings, calendar, skills, menu): grouped by the caller.
    #[allow(clippy::too_many_arguments)]
    pub fn login_msgs(
        &self,
        items: &ItemData,
        settings: &Settings,
        cal: &crate::event_calendar::EventCalendar,
        skill: &SkillTree,
        menu: &Map<String, Value>,
        p: &mut Profile,
        sent: &mut SentItems,
        now: f64,
    ) -> Vec<Msg> {
        let stage = p.d.get("expansion_stage").and_then(num).unwrap_or(1.0) as i64;
        let mut msgs = Vec::new();
        if stage != 1 {
            msgs.push((
                "ShipExtensionsCommand".to_string(),
                json!({"userId": p.user_id().unwrap_or(0), "extensionStage": stage}),
            ));
        }
        let shield = skill.shield_cmd(p);
        if shield.1["shieldSkillId"].as_i64().unwrap_or(0) != 0 {
            msgs.push(shield);
        }
        let (mut counts, single) = self.count_parts(items, settings, p);
        let hour = upgrades::bonus_hour(cal, items, now);
        let shop = self.discount(items, p, now);
        let modules: Vec<Value> = counts
            .iter()
            .chain(&single)
            .filter_map(|(_, f)| f.get("item").cloned())
            .collect();
        msgs.extend(self.drone_msgs(items, p));
        // the items themselves only when they changed (`new_counts`): a large inventory slows the client down
        let mut key = std::hash::DefaultHasher::new();
        single
            .iter()
            .for_each(|(_, f)| f.to_string().hash(&mut key));
        let known = sent.items.replace(key.finish()) == Some(key.finish());
        if !known {
            counts.extend(single);
        }
        msgs.extend(counts);
        let discounts = (hour, shop);
        if discounts != (0.0, 0.0)
            && (sent.discounts.replace(discounts) != Some(discounts) || !known)
        {
            msgs.push((
                "UserInventoryModule".to_string(),
                json!({
                    "activePremiumDiscount": (shop * 100.0).round_ties_even() as i64,
                    "activeRebateSubDiscount": 0,
                    "inventoryItemModules": modules,
                    "activeHappyUpgradeDiscount": (hour * 100.0).round_ties_even() as i64,
                }),
            ));
        }
        msgs.extend(self.quick_buy_msgs(items, settings, p, menu, None, now));
        msgs
    }

    /// `ship_count_msgs`: the Assembly counter when a ship is gained or spent.
    pub fn ship_count_msgs(&self, items: &ItemData, p: &Profile, loots: &[String]) -> Vec<Msg> {
        let set: BTreeSet<&String> = loots
            .iter()
            .filter(|l| self.assembly_ingredients.contains(*l))
            .collect();
        set.into_iter()
            .map(|loot| {
                self.inv_item(
                    p,
                    self.item_id(p, loot),
                    loot,
                    inventory::client_count(items, p, loot),
                    0,
                    None,
                )
            })
            .collect()
    }

    /// `ore_pack`: the ore items in the hangar inventory (`InventoryItemPack`).
    pub fn ore_pack(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        rng: &mut Random,
        types: &[i64],
    ) -> Msg {
        let mut out = Vec::new();
        for t in types {
            let Some(loot) = items.e["ores"]["kinds"]
                .get(t.to_string())
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                continue;
            };
            let iid = self.item_id(p, &loot);
            let count = p.ore_count(*t) as i64;
            out.push(self.hangar_item(items, modules, p, rng, iid, &loot, count, 0, None));
        }
        Shop::pack(out)
    }

    /// `stack_msg(key)` without placeholders: `BaseStackCommand` with the client's key.
    pub fn stack_msg(&self, key: &str) -> Value {
        self.stack_msg_args(key, &[])
    }

    /// `stack_msg(key, **args)`: the same text with `ArgStackCommand` placeholders (`_notesLimit_`, `XXX`, …).
    pub fn stack_msg_args(&self, key: &str, args: &[(&str, &str)]) -> Value {
        const ARG_KEYS: [(&str, i64); 16] = [
            ("_COOLDOWN_", 0),
            ("_BOOSTERNAME_", 1),
            ("_module_", 2),
            ("_level_", 3),
            ("_date_", 4),
            ("_userlevel_", 5),
            ("_maxMessages_", 6),
            ("_notesLimit_", 7),
            ("_MINIMUM_BID_", 8),
            ("_NAME_", 9),
            ("_AMOUNT_", 10),
            ("_CURRENCY_", 11),
            ("XXX", 12),
            ("YYY", 13),
            ("DATETIME", 14),
            ("_MAX_BID_", 15),
        ];
        let list: Vec<Value> = args
            .iter()
            .map(|(k, v)| {
                let key = ARG_KEYS
                    .iter()
                    .find(|(a, _)| a == k)
                    .map_or(0, |(_, i)| *i);
                json!({"_": "ArgStackCommand", "type": 0, "value2": Value::Null, "key": key, "value": v})
            })
            .collect();
        if let Some((_, alias)) = RES_REPLACEMENT.iter().find(|(k, _)| *k == key) {
            // a text the client does not load under its key: raw text "XXX", XXX is another key, translated by the client
            let arg = |k: i64, key: &str| {
                json!({"_": "ArgStackCommand", "type": 0, "value2": Value::Null, "key": k,
                       "value": format!(":res:{key}")})
            };
            let mut all = Vec::new();
            if key == "clan_errmsg_desc_to_long" {
                all.push(arg(9, "label_description"));
            }
            all.extend(list);
            all.push(arg(12, alias));
            return json!({"type": 1, "enumBaseKey": 0, "stringBasekey": "XXX", "argsList": all,
                          "_": "BaseStackCommand"});
        }
        json!({
            "type": 0,
            "enumBaseKey": self.basekeys.get(key).cloned().unwrap_or(json!(0)),
            "stringBasekey": "",
            "argsList": list,
            "_": "BaseStackCommand",
        })
    }

    /// A text whose key may not be one of the client's `BaseKey`s: raw text, translated by the client (`clan.text`).
    pub fn stack_res(&self, key: &str, args: &[(&str, &str)]) -> Value {
        let mut out = self.stack_msg_args(key, args);
        if !self.basekeys.contains_key(key) {
            out["type"] = json!(1);
            out["stringBasekey"] = json!("XXX");
            if let Some(list) = out["argsList"].as_array_mut() {
                list.push(json!({"_": "ArgStackCommand", "type": 0, "value2": null, "key": 12, "value": format!(":res:{key}")}));
            }
        }
        out
    }

    /// The client's text followed by numbers in every language (`stack_extra`).
    pub fn stack_extra(&self, key: &str, extra: &str) -> Value {
        json!({"_": "BaseStackCommand", "type": 1, "enumBaseKey": 0, "stringBasekey": format!("XXX{extra}"),
               "argsList": [{"_": "ArgStackCommand", "type": 0, "value2": null, "key": 12, "value": format!(":res:{key}")}]})
    }

    /// `change_formation`: a formation from the shortcut bar (`MenuActionRequest drone_formation_*`). The wait between
    /// two changes reads the profile's cooldown group; starting it needs the world's item timers, which are not ported,
    /// so a change does not start a timer yet.
    #[allow(clippy::too_many_arguments)]
    pub fn change_formation(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        menu: &Map<String, Value>,
        loot: &str,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        let owned = loot == "drone_formation_default"
            || p.d["formations"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(loot)));
        if !owned {
            log(&format!("   no formation: {loot}"));
            return Some(Vec::new());
        }
        let info = items.e["formations"].get(loot)?;
        let new = info["id"].as_i64().unwrap_or(0);
        let old = p.d.get("formation").and_then(Value::as_i64).unwrap_or(0);
        if old == new {
            return Some(Vec::new());
        }
        let need = items.e["formation_rules"]
            .get(loot)
            .and_then(|r| r.get("min_drones"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let drones = p.d["drones"].as_array().map_or(0, Vec::len) as i64;
        if drones < need {
            log(&format!(
                "   no formation: {loot} (at least {need} drones needed)"
            ));
            return Some(Vec::new());
        }
        let group = items.e["combat_items"]["formation"]["cooldown_group"]
            .as_i64()
            .unwrap_or(47)
            .to_string();
        let ready =
            p.d.get("cooldown_groups")
                .and_then(|c| c.get(&group))
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
        if now < ready {
            log(&format!(
                "   formation change refused: still cooling down ({loot})"
            ));
            return Some(Vec::new());
        }
        p.d["formation"] = json!(new);
        p.mark_dirty();
        let drones = p.d["drones"].as_array().map_or(0, Vec::len);
        p.ach("formation", json!({"drone": drones}));
        // `formation_wait` with a world: the item's shared cooldown group, its timer message
        let fdata = &items.e["combat_items"]["formation"];
        let secs = fdata["cooldown_sec"].as_f64().unwrap_or(0.0)
            * settings.multiplier("skill_cooldown", Some("item"));
        let ms = (secs * 1000.0) as i64;
        if p.d
            .get("cooldown_groups")
            .and_then(Value::as_object)
            .is_none()
        {
            p.d["cooldown_groups"] = json!({});
        }
        p.d["cooldown_groups"][&group] = json!([now + secs, ms]);
        p.mark_dirty();
        let mut msgs: Vec<Msg> = vec![
            (
                "DroneFormationChangeCommand".to_string(),
                json!({"uid": p.user_id().unwrap_or(0), "selectedFormationId": new}),
            ),
            (
                "MenuItemCooldownGroupTimerCommand".to_string(),
                json!({
                    "timerState": {"_": "TimerStateModule", "timerStateValue": 2},
                    "cooldownType": {"_": "CooldownTypeModule", "typeValue": group},
                    "maxTime": ms,
                    "time": ms,
                }),
            ),
        ];
        for (k, v) in items.e["formations"].as_object().into_iter().flatten() {
            if v["id"].as_i64() == Some(old) || v["id"].as_i64() == Some(new) {
                if let Some(st) = formation_menu_status(items, p, menu, k) {
                    msgs.push(("MenuItemStatusCommand".to_string(), Value::Object(st)));
                }
            }
        }
        msgs.extend(self.drone_msgs(items, p));
        msgs.extend(crate::stats::apply_stats(
            items, modules, skills, settings, p, rng, now, cal,
        ));
        log(&format!("   formation: {loot} ({new})"));
        Some(msgs)
    }

    /// `favourite`: a star in the hangar (`HangarShipFavouriteRequest`); the hangar list follows a success.
    #[allow(clippy::too_many_arguments)]
    pub fn favourite(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        now: f64,
    ) -> Vec<Msg> {
        let sid = py_str(f.get("shipId").unwrap_or(&Value::Null));
        if p.d["ships"].get(&sid).is_none() {
            return vec![(
                "HangarShipFavouriteCommand".to_string(),
                json!({"resultId": 0, "errorMessage": self.stack_msg("eqt_error_generic")}),
            )];
        }
        let limit = items.e["favorite_ship_limit"].as_i64().unwrap_or(10);
        let favs = p.d["ships"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, s)| **k != sid && s.get("favorite").is_some_and(truthy))
            .count() as i64;
        let wanted = f.get("favourite").is_some_and(truthy);
        if wanted && favs >= limit {
            return vec![(
                "HangarShipFavouriteCommand".to_string(),
                json!({
                    "resultId": 0,
                    "errorMessage": self.stack_msg("items_hangarSlot_max_favs"),
                }),
            )];
        }
        if let Some(s) = p.d["ships"].get_mut(&sid).and_then(Value::as_object_mut) {
            s.insert("favorite".into(), json!(wanted));
        }
        p.mark_dirty();
        vec![
            (
                "HangarShipFavouriteCommand".to_string(),
                json!({"resultId": 1, "errorMessage": null}),
            ),
            self.ships_cmd(items, modules, settings, p, rng, now),
        ]
    }

    /// `event_appearances.in_shop`: an event appearance is sold only with the panel's setting on.
    fn in_shop(&self, settings: &Settings, loot: &str) -> bool {
        if !self.appearance_looks.contains(loot) {
            return true;
        }
        self.appearance_setting
            .as_deref()
            .is_some_and(|s| settings.switch(s))
    }

    /// `gate_ok`: whether the product is on sale in the shop now (the World Editor can hide it).
    pub fn gate_ok(&self, settings: &Settings, loot: &str) -> bool {
        if self.world_shop.get(loot).and_then(|w| w.get("on_sale")) == Some(&Value::Bool(false)) {
            return false;
        }
        self.in_shop(settings, loot)
    }

    /// `gate_ok` with the stores' hooks (`stores.shop_gate`, bound to the shop in `stores.py`): the row's
    /// event calendar, the Stellar packages' level window, the once-only rows already bought.
    fn gate_ok_at(
        &self,
        settings: &Settings,
        cal: &EventCalendar,
        p: &Profile,
        loot: &str,
        now: f64,
    ) -> bool {
        if !self.gate_ok(settings, loot) {
            return false;
        }
        let entry = self
            .extra_entry
            .get(loot)
            .or_else(|| self.formation_rules.get(loot))
            .or_else(|| self.sale_rules.get(loot));
        self.shop_gate(cal, p, entry, loot, now)
    }

    /// `stores.shop_gate`: whether an extra shop row is sold now (calendar / campaign, once, level).
    fn shop_gate(
        &self,
        cal: &EventCalendar,
        p: &Profile,
        entry: Option<&Value>,
        loot: &str,
        now: f64,
    ) -> bool {
        let ev = entry
            .and_then(|e| e.get("calendar"))
            .and_then(Value::as_str);
        if ev == Some("returnee") {
            if !self.stores.returnee_active(p, now) {
                return false;
            }
        } else if let Some(e) = ev
            && !cal.is_active(e, now)
        {
            return false;
        }
        if self.sp_pkg.contains(loot) {
            // stores.py: the Stellar packages from level 5, no upper limit in single player
            let lv = p.d["pilot"]
                .get("level")
                .and_then(Value::as_i64)
                .unwrap_or(1);
            let (lo, hi) = self.sp_level;
            if lv < lo || hi.is_some_and(|h| lv > h) {
                return false;
            }
        }
        if entry.and_then(|e| e.get("once")).is_some_and(truthy) || self.sp_pkg.contains(loot) {
            return !self.bought_set(cal, p, ev, now).contains(loot);
        }
        true
    }

    /// `stores.bought_set`: the rows already bought in this event's period (or the account's once-only list).
    fn bought_set(
        &self,
        cal: &EventCalendar,
        p: &Profile,
        ev: Option<&str>,
        now: f64,
    ) -> HashSet<String> {
        let entries = |v: Option<&Value>| -> HashSet<String> {
            v.and_then(|e| e.get("entries"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        };
        let stores = p.d.get("stores");
        match ev {
            Some(e) if e != "returnee" => {
                // `stores.part`: the entries of another period are not this event's
                let tag = match cal.period(e, now) {
                    Some((start, _)) => format!("{}", start as i64),
                    None if cal.is_active(e, now) => "on".to_string(),
                    None => String::new(),
                };
                let part = stores.and_then(|s| s.get(format!("alinan_{e}")));
                if part.and_then(|q| q.get("period")).and_then(Value::as_str) != Some(tag.as_str())
                {
                    return HashSet::new();
                }
                entries(part)
            }
            _ => stores
                .and_then(|s| s.get("one_time"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        }
    }

    /// `fuel_room`: free space in the P.E.T.'s fuel tank.
    fn fuel_room(&self, items: &ItemData, p: &Profile) -> i64 {
        if !p.d.get("pet").is_some_and(truthy) {
            return 0;
        }
        let max = items.e["pet"]["max_fuel"].as_i64().unwrap_or(0);
        (max - p.d["pet"].get("fuel").and_then(num).unwrap_or(0.0) as i64).max(0)
    }

    /// `shop_list`: a shop category's list (`ShopItemListCommand`), filtered and priced.
    #[allow(clippy::too_many_lines)]
    pub fn shop_list(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &Profile,
        category: &str,
        now: f64,
        cal: Option<&EventCalendar>,
    ) -> Option<Msg> {
        let tpl = self.lists.get(category)?;
        let mut t = tpl.as_object().cloned().unwrap_or_default();
        let mut list: Vec<Value> = t
            .get("itemList")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let pet_owned = p.d.get("pet").is_some_and(truthy);
        let current_ship = p.ship(None)["lootId"].as_str().unwrap_or("").to_string();
        t.insert("currentShipLootId".into(), json!(current_ship));
        fn loot_of(it: &Value) -> String {
            it["lootId"].as_str().unwrap_or("").to_string()
        }
        if !pet_owned {
            list.retain(|it| loot_of(it) != PET_FUEL);
        }
        list.retain(|it| {
            let l = loot_of(it);
            !self.owned_unique(items, settings, p, &l)
                && !cal.is_some_and(|c| self.pass_package_owned(items, p, c, &l, now))
        });
        list.retain(|it| {
            let l = loot_of(it);
            self.contents(items, p, &l, 1).is_some()
                && match cal {
                    // the session: stores.shop_gate (event calendar, once, level)
                    Some(c) => self.gate_ok_at(settings, c, p, &l, now),
                    None => self.gate_ok(settings, &l),
                }
        });
        let owned: HashSet<String> = p.d["ships"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, s)| s["lootId"].as_str().map(str::to_string))
            .collect();
        // the ship-bound particle energies only for the ships in the hangar, as the designs
        list.retain(|it| ship_energy(items, &loot_of(it)).is_none_or(|s| owned.contains(&s)));
        if category == "shipdesign" {
            let extra = |it: &Value| self.extra_entry.contains_key(loot_of(it).as_str());
            list.retain(|it| {
                if !extra(it) {
                    return true;
                }
                design_base(&loot_of(it)).is_some_and(|b| owned.contains(&b))
            });
            list.sort_by_key(|it| {
                extra(it) && design_base(&loot_of(it)).as_deref() != Some(current_ship.as_str())
            });
        }
        for it in list.iter_mut() {
            let l = loot_of(it);
            if let Some(entry) = self.extra_entry.get(&l) {
                if entry.get("once").is_some_and(truthy) {
                    it["maxAmount"] = json!(1);
                } else if entry.get("max_count").is_some() {
                    it["maxAmount"] = entry["max_count"].clone();
                }
            }
        }
        let hull = items.e["pet"]["hp_upgrade"]["loot"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let hull_price = self.hull_price(items, p);
        if hull_price.is_none() {
            list.retain(|it| loot_of(it) != hull);
        }
        if let Some(u) = hull_price {
            let uv = num(&u).unwrap_or(0.0);
            for it in list.iter_mut().filter(|it| loot_of(it) == hull) {
                it["price"] = json!([uv]);
                it["cost"] = json!(format!("{} U.", thousands(uv as i64)));
            }
        }
        for it in list.iter_mut() {
            let l = loot_of(it);
            if let Some(u) = self.payment.get(&l) {
                let uv = num(u).unwrap_or(0.0);
                it["price"] = json!([uv]);
                it["currency"] = json!("real");
                it["cost"] = json!(format!("{} U.", thousands(uv as i64)));
                it["isPaymentItem"] = json!(0);
                it["elite"] = json!(1);
            } else if let Some(c) = self.credit.get(&l) {
                let cv = num(c).unwrap_or(0.0);
                it["price"] = json!([cv]);
                it["currency"] = json!("virtual");
                it["cost"] = json!(format!("{} C.", thousands(cv as i64)));
                it["isPaymentItem"] = json!(0);
                it["elite"] = json!(1);
            }
        }
        for it in list.iter_mut() {
            let l = loot_of(it);
            if let Some((cur, price)) = self.world_price(items, &l) {
                let is_credit = cur == "credits";
                let pv = num(&price).unwrap_or(0.0);
                it["price"] = json!([pv]);
                it["currency"] = json!(if is_credit { "virtual" } else { "real" });
                it["cost"] = json!(format!(
                    "{} {}",
                    thousands(pv as i64),
                    if is_credit { "C." } else { "U." }
                ));
                it["isPaymentItem"] = json!(0);
            }
        }
        for it in list.iter_mut() {
            let l = loot_of(it);
            if items.e["drones"].get(&l).is_some()
                && let Some((cur, u)) = self.drone_price(items, p, &l)
            {
                let uv = num(&u).unwrap_or(0.0);
                it["price"] = json!([uv]);
                it["cost"] = json!(format!(
                    "{} {}",
                    thousands(uv as i64),
                    if cur == "uridium" { "U." } else { "C." }
                ));
            }
            if let Some(prices) = level_prices(items, &l) {
                let arr: Vec<Value> = prices
                    .iter()
                    .map(|u| json!(num(u).unwrap_or(0.0)))
                    .collect();
                it["price"] = Value::Array(arr);
            }
        }
        let credit_mult = settings.multiplier("shop_price", Some("credits"));
        let uridium_mult = settings.multiplier("shop_price", Some("uridium"));
        let disc = self.discount(items, p, now);
        if credit_mult != 1.0 || uridium_mult != 1.0 || disc != 0.0 {
            for it in list.iter_mut() {
                let first = it["price"]
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(num)
                    .unwrap_or(0.0);
                if first > 0.0 && it["cost"].as_str() != Some("Payment") {
                    let real = it["currency"].as_str() == Some("real");
                    let mult = if real {
                        uridium_mult * (1.0 - disc)
                    } else {
                        credit_mult
                    };
                    if it["lootId"].as_str() == Some(PET_FUEL) {
                        let arr: Vec<Value> = it["price"]
                            .as_array()
                            .cloned()
                            .unwrap_or_default()
                            .iter()
                            .map(|u| json!(round4(num(u).unwrap_or(0.0) * mult)))
                            .collect();
                        it["price"] = Value::Array(arr);
                        let f = it["price"]
                            .as_array()
                            .and_then(|a| a.first())
                            .and_then(num)
                            .unwrap_or(0.0);
                        it["cost"] = json!(format!("{} U.", fmt_g(round2(f))));
                        continue;
                    }
                    let arr: Vec<Value> = it["price"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .map(|u| json!(ceil_i(num(u).unwrap_or(0.0) * mult) as f64))
                        .collect();
                    it["price"] = Value::Array(arr);
                    let f = it["price"]
                        .as_array()
                        .and_then(|a| a.first())
                        .and_then(num)
                        .unwrap_or(0.0);
                    it["cost"] = json!(format!(
                        "{} {}",
                        thousands(f as i64),
                        if real { "U." } else { "C." }
                    ));
                }
            }
        }
        let pet_level = if pet_owned {
            p.d["pet"].get("level").and_then(num).unwrap_or(0.0) as i64
        } else {
            0
        };
        for it in list.iter_mut() {
            let l = loot_of(it);
            let prices = level_prices(items, &l).cloned();
            if let Some(prices) = &prices {
                let mut grades: Vec<String> = (1..=3.min(prices.len() as i64))
                    .map(|n| n.to_string())
                    .collect();
                if prices.len() > 3
                    && num(&prices[3]).unwrap_or(0.0) != 0.0
                    && items.e["pet"]["gears"].get(&l).is_some()
                {
                    grades.push("3X".into());
                }
                let mut top: i64 = 0;
                for n in 1..=prices.len() as i64 {
                    if pet_level >= level_need(items, n) {
                        top = n;
                    }
                }
                let top = top.min(grades.len() as i64);
                it["maxAmount"] = json!(top);
                it["maxlevel"] = json!(top);
                it["levelGrades"] = json!(format!("[{}]", grades.join(",")));
                if it.get("LevelDataList").is_some() {
                    let price_arr = it["price"].as_array().cloned().unwrap_or_default();
                    if let Some(rows) = it["LevelDataList"].as_array_mut() {
                        for (i, r) in rows.iter_mut().enumerate() {
                            let u0 = prices.get(i).and_then(num).unwrap_or(0.0);
                            if u0 != 0.0 {
                                let u = price_arr.get(i).and_then(num).unwrap_or(0.0);
                                r["price"] = json!(u as i64);
                                r["cost"] = json!(format!("{} U.", thousands(u as i64)));
                            }
                        }
                    }
                }
            }
            if l == hull && it.get("LevelDataList").is_some() {
                let price = it["price"]
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(num)
                    .unwrap_or(0.0) as i64;
                let cost = it["cost"].clone();
                if let Some(rows) = it["LevelDataList"].as_array_mut() {
                    for r in rows.iter_mut() {
                        r["price"] = json!(price);
                        r["cost"] = cost.clone();
                    }
                }
            }
        }
        for it in list.iter_mut().filter(|it| loot_of(it) == PET_FUEL) {
            if let Some((cur, price)) = self.buy_price(items, settings, p, PET_FUEL, 1, now) {
                let pv = num(&price).unwrap_or(0.0);
                let room = self.fuel_room(items, p);
                let money = p.d["pilot"].get(&cur).and_then(num).unwrap_or(0.0);
                let n = if pv > 0.0 {
                    room.min((money / pv) as i64)
                } else {
                    room.min(FREE_COUNT)
                };
                it["maxAmount"] = json!(if n >= 1 { n } else { -1 });
            }
        }
        if category == "ammunition" {
            for it in list.iter_mut() {
                let l = loot_of(it);
                if let Some((cur, price)) = self.buy_price(items, settings, p, &l, 1, now) {
                    let pv = num(&price).unwrap_or(0.0);
                    if pv > 0.0 {
                        let money = p.d["pilot"].get(&cur).and_then(num).unwrap_or(0.0);
                        let n = (money / pv) as i64;
                        it["maxAmount"] = json!(if n >= 1 { n.min(i32::MAX as i64) } else { -1 });
                    } else {
                        it["maxAmount"] = json!(FREE_COUNT);
                    }
                }
            }
        }
        for it in list.iter_mut() {
            if it.get("amountsSelectable").is_some_and(truthy)
                && it["price"]
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(num)
                    .is_some_and(|p| p == 0.0)
                && let Some(arr) = it["price"].as_array_mut()
            {
                arr[0] = json!(FREE_PRICE);
            }
        }
        // `featured` (the payment button) is not ported yet: no product is moved to the top
        if list.len() > SHOP_MAX {
            let evt = |it: &Value| {
                self.extra_entry
                    .get(&loot_of(it))
                    .and_then(|e| e.get("calendar"))
                    .is_some_and(truthy)
                    // nor the energies of the ships in the hangar: the Synthesis of their particle cannons needs them
                    || ship_energy(items, &loot_of(it)).is_some()
            };
            let events = list.iter().filter(|it| evt(it)).count();
            let allowed = SHOP_MAX.saturating_sub(events);
            let mut kept = 0usize;
            list.retain(|it| {
                if evt(it) {
                    true
                } else if kept < allowed {
                    kept += 1;
                    true
                } else {
                    false
                }
            });
            list.truncate(SHOP_MAX);
        }
        t.insert("itemList".into(), Value::Array(list));
        Some(("ShopItemListCommand".to_string(), Value::Object(t)))
    }

    /// `contents`: what is given on purchase, or `None` when the server cannot give it yet.
    pub fn contents(
        &self,
        items: &ItemData,
        _p: &Profile,
        loot: &str,
        amount: i64,
    ) -> Option<Vec<(String, i64)>> {
        if NO_EFFECT.contains(&loot) {
            return None;
        }
        if let Some(pk) = items.e["payment_packages"]
            .get(loot)
            .and_then(Value::as_array)
        {
            for pair in pk {
                let l = pair.get(0).and_then(Value::as_str).unwrap_or("");
                if l.starts_with("ship_")
                    && design_base(l).is_none()
                    && items.e["ships"].get(l).is_none()
                {
                    return None;
                }
            }
            let mut out = Vec::new();
            for pair in pk {
                let Some(l) = pair.get(0).and_then(Value::as_str) else {
                    continue;
                };
                let n = pair.get(1).and_then(Value::as_i64).unwrap_or(0);
                out.push((
                    l.to_string(),
                    if l.starts_with("ship_") {
                        1
                    } else {
                        n * amount
                    },
                ));
            }
            return Some(out);
        }
        let hull = items.e["pet"]["hp_upgrade"]["loot"].as_str().unwrap_or("");
        let pet_loot = items.e["pet"]["loot"].as_str().unwrap_or("");
        if loot.starts_with("ship_")
            && (items.e["ships"].get(loot).is_some() || design_base(loot).is_some())
        {
            return Some(vec![(loot.to_string(), 1)]);
        }
        if items.e["drones"].get(loot).is_some()
            || items.e["formations"].get(loot).is_some()
            || loot == pet_loot
            || loot == hull
        {
            return Some(vec![(loot.to_string(), 1)]);
        }
        if items.e["pet"]["designs"].get(loot).is_some() {
            return Some(vec![(loot.to_string(), amount)]);
        }
        if is_booster(items, loot)
            || loot == "resource_logfile"
            || loot == "resource_key_access-dse"
            || loot == PET_FUEL
            || PASS_ITEMS.contains(&loot)
            || EVENT_ITEMS.contains(&loot)
            || NEW_RESOURCES.contains(&loot)
            || loot.starts_with("captain_")
            || loot.starts_with("resource_collectable_energy-")
            || (self.assembly_ingredients.contains(loot) && loot.starts_with("resource_"))
            || rs_sources(items).contains(loot)
            || self.loot_keys.contains_key(loot)
            || loot.starts_with("ammunition_")
            || slot_of(loot).is_some()
            || items.e["drone_designs"].get(loot).is_some()
            || matches!(pet_slot_for(loot), Some("gears") | Some("protocols"))
            || items.e["technology"]["items"].get(loot).is_some()
        {
            return Some(vec![(loot.to_string(), amount)]);
        }
        None
    }

    /// `drone_slots`: how many more drones of this type can be bought.
    pub fn drone_slots(&self, items: &ItemData, p: &Profile, loot: &str) -> i64 {
        let drones = p.d["drones"].as_array().cloned().unwrap_or_default();
        let single = items.e["drones"][loot].get("single").is_some_and(truthy);
        if single {
            return i64::from(!drones.iter().any(|x| x["lootId"].as_str() == Some(loot)));
        }
        let max = items.e["max_drones"].as_i64().unwrap_or(8);
        let used = drones
            .iter()
            .filter(|x| {
                !items.e["drones"][x["lootId"].as_str().unwrap_or("")]
                    .get("single")
                    .is_some_and(truthy)
            })
            .count() as i64;
        (max - used).max(0)
    }

    /// `owned_unique`: a unique item the player already has.
    pub fn owned_unique(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &Profile,
        loot: &str,
    ) -> bool {
        let pet_loot = items.e["pet"]["loot"].as_str().unwrap_or("");
        if loot == pet_loot {
            return p.d.get("pet").is_some_and(truthy);
        }
        if loot.starts_with("ship_") {
            if design_base(loot).is_some() {
                return p.d["ships"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .any(|(_, s)| {
                        s.get("designs")
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.iter().any(|d| d.as_str() == Some(loot)))
                    });
            }
            return p.d["ships"]
                .as_object()
                .into_iter()
                .flatten()
                .any(|(_, s)| s.get("lootId").and_then(Value::as_str) == Some(loot));
        }
        if items.e["formations"].get(loot).is_some() {
            return loot == "drone_formation_default"
                || p.d
                    .get("formations")
                    .and_then(Value::as_array)
                    .is_some_and(|a| a.iter().any(|f| f.as_str() == Some(loot)));
        }
        if items.e["drones"].get(loot).is_some()
            && items.e["drones"][loot].get("single").is_some_and(truthy)
        {
            return self.drone_slots(items, p, loot) == 0;
        }
        if loot.starts_with("package_") || loot.starts_with("deal_") {
            return self.package_done(items, settings, p, loot);
        }
        false
    }

    /// `package_done`: a unique package bought once (or all its unique contents owned).
    pub fn package_done(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &Profile,
        loot: &str,
    ) -> bool {
        if !settings.switch("pack_limit") {
            return false;
        }
        let unique: Vec<String> = self
            .contents(items, p, loot, 1)
            .unwrap_or_default()
            .into_iter()
            .map(|(g, _)| g)
            .filter(|g| unique_loot(items, g))
            .collect();
        if unique.is_empty() {
            return false;
        }
        let listed =
            p.d.get("unique_packages")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(loot)));
        listed
            || unique
                .iter()
                .all(|g| self.owned_unique(items, settings, p, g))
    }

    /// `ships_cmd`: the hangar list (`HangarShipsCommand`) with the ships, designs, inventory, drones and P.E.T. panel.
    #[allow(clippy::too_many_arguments)]
    pub fn ships_cmd(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut Random,
        now: f64,
    ) -> Msg {
        let mut t = self
            .ships_tpl
            .clone()
            .unwrap_or_else(|| json!({"_m": "HangarShipsCommand"}));
        if let Some(o) = t.as_object_mut() {
            o.shift_remove("_m");
        }
        let active = py_str(&p.d["active_ship"]);
        let mut sids: Vec<(i64, String)> = p.d["ships"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(sid, _)| sid.parse::<i64>().ok().map(|n| (n, sid.clone())))
            .collect();
        sids.sort();
        let sids: Vec<String> = sids
            .into_iter()
            .filter(|(_, sid)| {
                *sid == active || {
                    let loot = p.ship(Some(sid))["lootId"].as_str().unwrap_or("");
                    crate::admin_mode::ship_allowed(settings, loot)
                }
            })
            .map(|(_, sid)| sid)
            .collect();
        let ships: Vec<Value> = sids
            .iter()
            .map(|sid| {
                let s = p.ship(Some(sid));
                json!({
                    "isActive": *sid == active,
                    "lootId": p.ship_look(Some(sid)),
                    "shipId": sid.parse::<i64>().unwrap_or(0),
                    "isFavorite": s.get("favorite").is_some_and(truthy),
                    "_": "HangarShipBriefCommand",
                })
            })
            .collect();
        let designs: Vec<Value> = sids
            .iter()
            .map(|sid| {
                json!({
                    "designList": self.designs(p, Some(sid)),
                    "_": "ShipDesignPack",
                })
            })
            .collect();
        let inventory = self.inventory_items(items, modules, p, rng);
        let mut packs: Vec<Value> = inventory
            .chunks(255)
            .map(|chunk| json!({"items": chunk, "_": "InventoryItemPack"}))
            .collect();
        if packs.is_empty() {
            packs.push(json!({"items": [], "_": "InventoryItemPack"}));
        }
        let drones = self.drone_views(items, p);
        let pet_view = crate::pet::view(items, settings, p, now);
        if let Some(o) = t.as_object_mut() {
            o.insert("ships".into(), Value::Array(ships));
            o.insert("allDesignPack".into(), Value::Array(designs));
            o.insert("items".into(), Value::Array(packs));
            o.insert("drones".into(), Value::Array(drones));
            o.insert("petView".into(), pet_view);
        }
        ("HangarShipsCommand".to_string(), t)
    }

    /// `designs`: the hangar's design drop-down (the ship's own appearance, then the purchased designs).
    pub fn designs(&self, p: &Profile, sid: Option<&str>) -> Vec<Value> {
        let s = p.ship(sid);
        let mut out = vec![s["lootId"].clone()];
        out.extend(
            s.get("designs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .cloned(),
        );
        out
    }

    /// `drone_views`: the drones in the hangar list (order, level, points, next level).
    pub fn drone_views(&self, items: &ItemData, p: &Profile) -> Vec<Value> {
        let levels = items.e["drone_levels"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        p.d["drones"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, x)| {
                let lv = x["level"].as_i64().unwrap_or(0);
                let idx = (lv as usize).min(levels.len().saturating_sub(1));
                let next = levels
                    .get(idx)
                    .and_then(|l| l.get("points"))
                    .cloned()
                    .unwrap_or(json!(0));
                json!({
                    "position": i,
                    "damage": 0.0,
                    "droneId": x["uid"],
                    "points": x["points"],
                    "level": x["level"],
                    "lootId": x["lootId"],
                    "nextLevel": next,
                    "droneTypeId": items.e["drones"][x["lootId"].as_str().unwrap_or("")]["type"],
                    "_": "HangarShipDroneView",
                })
            })
            .collect()
    }

    /// `inventory_items`: every hangar inventory item (instances, ammo, ores, resources).
    pub fn inventory_items(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        rng: &mut Random,
    ) -> Vec<Value> {
        let hangar = p.hangar_map();
        let mut out = Vec::new();
        let instances: Vec<(String, String)> = p.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(i, l)| Some((i.clone(), l.as_str()?.to_string())))
            .collect();
        for (i, loot) in instances {
            let iid = i.parse::<i64>().unwrap_or(0);
            out.push(self.hangar_item(
                items,
                modules,
                p,
                rng,
                iid,
                &loot,
                1,
                hangar.get(&iid).copied().unwrap_or(0),
                None,
            ));
        }
        let ammo: Vec<(String, i64)> = p.d["ammunition"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(l, v)| {
                let n = v.as_f64().unwrap_or(0.0) as i64;
                (n > 0).then(|| (l.clone(), n))
            })
            .collect();
        for (loot, n) in ammo {
            let iid = self.item_id(p, &loot);
            out.push(self.hangar_item(items, modules, p, rng, iid, &loot, n, 0, None));
        }
        let ores: Vec<(i64, i64)> = p.d["ores"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| Some((m["oreType"]["typeValue"].as_i64()?, m["count"].as_i64()?)))
            .collect();
        for (t, n) in ores {
            if n <= 0 {
                continue;
            }
            if let Some(loot) = items.e["ores"]["kinds"]
                .get(t.to_string())
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                let iid = self.item_id(p, &loot);
                out.push(self.hangar_item(items, modules, p, rng, iid, &loot, n, 0, None));
            }
        }
        let no_traits = upgrades::no_traits(items);
        let mut resources: Vec<(String, i64)> =
            p.d.get("other_items")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(l, v)| {
                    let n = v.as_f64().unwrap_or(0.0) as i64;
                    (l.starts_with("resource_") && n > 0 && !no_traits.contains(l))
                        .then(|| (l.clone(), n))
                })
                .collect();
        resources.sort();
        for (loot, n) in resources {
            let iid = self.item_id(p, &loot);
            out.push(self.hangar_item(items, modules, p, rng, iid, &loot, n, 0, None));
        }
        out.extend(self.hangar_modules(items, modules, p, rng));
        out
    }

    /// `hangar_modules`: the Clan Battle Station modules nobody fitted.
    fn hangar_modules(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        rng: &mut Random,
    ) -> Vec<Value> {
        let Some(cbs) = &self.cbs else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (iid, m) in cbs.spare(p) {
            let loot = m["loot"].as_str().unwrap_or("");
            let level = m["level"].as_f64().unwrap_or(0.0) as i64;
            let mut it = self.hangar_item(items, modules, p, rng, iid, loot, 1, 0, None);
            it["level"] = json!(level);
            it["currentHitPoints"] = json!(m["hp"].as_f64().unwrap_or(0.0) as i64);
            it["maxHitPoints"] = json!(cbs.full(&m).0);
            it["asteroidId"] = json!(-1);
            it["moduleRepairCosts"] = json!(cbs.repair_cost(&m));
            if level > 0 {
                let weapon = cbs.module(loot).is_some_and(|d| d.get("damage").is_some());
                let key = if weapon { "damage" } else { "shield" };
                it["UpgradeLevel"] = json!([format!("{key}UpgradeLevel,{}", level + 1)]);
            }
            out.push(it);
        }
        out
    }

    /// `own_ship`: the owned ship of this type (shipId) or `None` (Astral's rented ship does not count).
    fn own_ship(p: &Profile, base: &str) -> Option<String> {
        let loan =
            p.d.get("pve")
                .and_then(|v| v.get("astral"))
                .and_then(|v| v.get("run"))
                .and_then(|v| v.get("sid"))
                .and_then(Value::as_str)
                .map(str::to_string);
        p.d["ships"].as_object().and_then(|ships| {
            ships.iter().find_map(|(k, s)| {
                (s.get("lootId").and_then(Value::as_str) == Some(base)
                    && loan.as_deref() != Some(k.as_str()))
                .then(|| k.clone())
            })
        })
    }

    /// `grant_design`: a ship design goes to the ship of its type -> `true`; otherwise it waits in the store.
    fn grant_design(&self, p: &mut Profile, loot: &str, log: &dyn Fn(&str)) -> bool {
        let Some(base) = design_base(loot) else {
            return false;
        };
        let Some(sid) = Self::own_ship(p, &base) else {
            return false;
        };
        let ship =
            p.d.get_mut("ships")
                .and_then(|s| s.get_mut(&sid))
                .and_then(Value::as_object_mut);
        if let Some(ship) = ship {
            let ds = ship
                .entry("designs")
                .or_insert_with(|| json!([]))
                .as_array_mut();
            if let Some(ds) = ds
                && !ds.iter().any(|d| d.as_str() == Some(loot))
            {
                ds.push(json!(loot));
            }
        }
        p.mark_dirty();
        log(&format!("   design reward: {loot}"));
        true
    }

    /// `pending_designs`: a ship obtained gives the designs that waited in the store.
    fn pending_designs(
        &self,
        items: &ItemData,
        p: &mut Profile,
        ship_loot: &str,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let waiting: Vec<String> =
            p.d.get("other_items")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter(|(l, _)| design_base(l).as_deref() == Some(ship_loot))
                .map(|(l, _)| l.clone())
                .collect();
        let mut msgs = Vec::new();
        for loot in waiting {
            if self.grant_design(p, &loot, log) {
                let n = p.resource(&loot);
                ranks::add_resource(items, p, &loot, -(n as i64));
                msgs.push((
                    "ShipDesignAddedCommand".to_string(),
                    json!({"lootId": loot}),
                ));
            }
        }
        msgs
    }

    /// `drone_room`: can one more drone of this type be bought.
    fn drone_room(&self, items: &ItemData, p: &Profile, loot: &str) -> bool {
        self.drone_slots(items, p, loot) > 0
    }

    /// `formation_status_msgs`: the buttons of the owned formations that need a minimum number of drones.
    fn formation_status_msgs(
        &self,
        items: &ItemData,
        p: &mut Profile,
        menu: &Map<String, Value>,
    ) -> Vec<Msg> {
        let mut out = Vec::new();
        let cur = items.e["formations"]
            .as_object()
            .into_iter()
            .flatten()
            .find(|(_, v)| v.get("id") == p.d.get("formation"))
            .map(|(k, _)| k.clone());
        let need = cur
            .as_deref()
            .and_then(|c| items.e["formation_rules"].get(c))
            .and_then(|r| r.get("min_drones"))
            .and_then(num)
            .unwrap_or(0.0);
        let count = p.d["drones"].as_array().map_or(0, Vec::len) as f64;
        if need > count {
            p.d["formation"] = json!(0);
            p.mark_dirty();
            out.push((
                "DroneFormationChangeCommand".to_string(),
                json!({"uid": p.user_id().unwrap_or(0), "selectedFormationId": 0}),
            ));
            if let Some(st) = formation_menu_status(items, p, menu, "drone_formation_default") {
                out.push(("MenuItemStatusCommand".to_string(), Value::Object(st)));
            }
        }
        let owned: Vec<String> = p.d["formations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        for k in owned {
            let has_rule = items.e["formation_rules"]
                .get(&k)
                .and_then(|r| r.get("min_drones"))
                .is_some_and(truthy);
            if has_rule && let Some(st) = formation_menu_status(items, p, menu, &k) {
                out.push(("MenuItemStatusCommand".to_string(), Value::Object(st)));
            }
        }
        out
    }

    /// `equipment_cmd`: the hangar's ship configs (`HangarShipEquipmentCommand`), with the slots' items, the
    /// resonator slots, the drones' equipment and the P.E.T.'s configs.
    pub fn equipment_cmd(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        sid: Option<&str>,
    ) -> Option<Msg> {
        let mut t = self.equip_tpl.clone()?;
        if let Some(o) = t.as_object_mut() {
            o.shift_remove("_m");
        }
        let sid_s = sid.map_or_else(|| py_str(&p.d["active_ship"]), str::to_string);
        let cur = p.ship(Some(&sid_s))["active_config"].clone();
        let configs = t["shipConfigs"].as_array().cloned().unwrap_or_default();
        let mut out = Vec::new();
        for c in configs {
            let mut c = c.as_object().cloned().unwrap_or_default();
            let set_id = c.get("setId").and_then(num).unwrap_or(0.0) as i64;
            let cid = set_id.to_string();
            let pc = p
                .ship(Some(&sid_s))
                .get("configs")
                .and_then(|v| v.get(&cid))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            for slot in Shop::EQUIP_SLOTS {
                c.insert(slot.to_string(), pc.get(slot).cloned().unwrap_or(json!([])));
            }
            c.insert(
                "xenoResonators".into(),
                Value::Array(Shop::resonator_slots_msg(items, p, Some(&sid_s), &cid)),
            );
            // Python compares the int `setId` to the profile's value as it is (an int in real saves)
            c.insert("active".into(), json!(cur.as_i64() == Some(set_id)));
            out.push(Value::Object(c));
        }
        t["shipConfigs"] = Value::Array(out);
        let look = p.ship_look(Some(&sid_s));
        let hangar = p.ship(Some(&sid_s))["hangarId"].clone();
        let extras1 =
            crate::stats::capacity(items, modules, p, "extra", Some(&sid_s), Some("1"), None);
        let extras2 =
            crate::stats::capacity(items, modules, p, "extra", Some(&sid_s), Some("2"), None);
        let drone_configs: Vec<Value> = (1..=2)
            .map(|cid| {
                Shop::drone_config_msg(
                    items,
                    p,
                    Some(&sid_s),
                    &cid.to_string(),
                    cur.as_i64() == Some(cid),
                )
            })
            .collect();
        let pet_configs = Shop::pet_config_msgs(p, &cur, Some(&sid_s));
        if let Some(o) = t.as_object_mut() {
            o.insert("currentConfigId".into(), cur);
            o.insert("lootId".into(), json!(look));
            o.insert("hangarId".into(), hangar);
            o.insert(
                "shipId".into(),
                json!(sid_s.parse::<i64>().unwrap_or_default()),
            );
            o.insert("extrasSlotsSize1".into(), json!(extras1));
            o.insert("extrasSlotsSize2".into(), json!(extras2));
            o.insert("droneConfigs".into(), Value::Array(drone_configs));
            o.insert("petConfigs".into(), Value::Array(pet_configs));
        }
        Some(("HangarShipEquipmentCommand".to_string(), t))
    }

    /// The ship config's slot names of `HangarShipEquipmentMsg` (`EQUIP_SLOTS`).
    pub const EQUIP_SLOTS: [&str; 10] = [
        "laser",
        "generators",
        "extra",
        "rocket",
        "upgrades",
        "QuantumFluidCore",
        "cannon",
        "cannonShield",
        "drive",
        "lens",
    ];

    /// `resonator.slots_msg`: one ATK and one DEF slot, open, with the resonators fitted in that config.
    fn resonator_slots_msg(
        items: &ItemData,
        p: &mut Profile,
        sid: Option<&str>,
        cid: &str,
    ) -> Vec<Value> {
        let d = &items.o6["resonator"];
        let kinds = d["kinds"].as_object().cloned().unwrap_or_default();
        let slots = d["slots"].as_object().cloned().unwrap_or_default();
        let fitted: Vec<String> = p
            .config(Some(cid), sid)
            .get("xeno_resonators")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(py_str)
            .collect();
        let mut have: HashMap<String, i64> = HashMap::new();
        for iid in fitted {
            let Some(loot) = p.d["items"].get(&iid).and_then(Value::as_str) else {
                continue;
            };
            if let Some(kind) = d["items"][loot]["type"].as_str() {
                have.insert(kind.to_string(), iid.parse().unwrap_or(0));
            }
        }
        kinds
            .iter()
            .map(|(k, t)| {
                // Python's mod() adds "_" after the fields
                let mut m = json!({
                    "slotId": slots.get(k).cloned().unwrap_or(json!(0)),
                    "type": t,
                    "itemId": have.get(k).copied().unwrap_or(0),
                    "enabled": true,
                });
                m.as_object_mut()
                    .expect("slot")
                    .insert("_".into(), json!("XenoResonatorSlotModule"));
                m
            })
            .collect()
    }

    /// `pet.config_msgs`: the P.E.T.'s equipped item ids in each config (empty without a P.E.T.).
    fn pet_config_msgs(p: &mut Profile, cur: &Value, sid: Option<&str>) -> Vec<Value> {
        if !p.d.get("pet").is_some_and(truthy) {
            return Vec::new();
        }
        let cur_i = cur
            .as_i64()
            .or_else(|| cur.as_str().and_then(|s| s.parse().ok()))
            .unwrap_or(-1);
        let mut out = Vec::new();
        for cid in ["1", "2"] {
            let c = p.pet_config(Some(cid), sid);
            let l = |k: &str| c.get(k).cloned().unwrap_or(json!([]));
            let mut m = json!({
                "setId": cid.parse::<i64>().unwrap_or(1),
                "active": cid.parse::<i64>().unwrap_or(-1) == cur_i,
                "laser": l("lasers"),
                "generator": l("generators"),
                "gear": l("gears"),
                "protocol": l("protocols"),
                "heat": l("heat"),
                "visual": l("visual"),
            });
            m.as_object_mut()
                .expect("pet config")
                .insert("_".into(), json!("HangarPetEquipmentMsg"));
            out.push(m);
        }
        out
    }

    /// `drone_config_msg`: the drones and their fitted items in one config of a ship (`HangarDroneEquipmentMsg`).
    fn drone_config_msg(
        items: &ItemData,
        p: &mut Profile,
        sid: Option<&str>,
        cid: &str,
        active: bool,
    ) -> Value {
        let dc = p.drone_config(Some(cid), sid);
        let drones = p.d["drones"].as_array().cloned().unwrap_or_default();
        let designs = &items.e["drone_designs"];
        let levels = items.e["drone_levels"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let team = crate::stats::design_mods_in(items, p, Some(cid), sid)
            .get("drone_laser")
            .and_then(num)
            .unwrap_or(0.0);
        let mut out = Vec::new();
        for (i, x) in drones.iter().enumerate() {
            let lv = levels
                .get((x["level"].as_i64().unwrap_or(1).max(1) - 1) as usize)
                .cloned()
                .unwrap_or(json!({}));
            let shd = num(&designs[p
                .drone_design_in(x, "design", Some(cid), sid)
                .as_deref()
                .unwrap_or("")]["drone_shield"])
            .unwrap_or(0.0);
            // the client gets the design's item id, not its lootId (`drone_design_id`)
            let look = p.drone_design_iid(x, "visual", Some(cid), sid);
            let design = p.drone_design_iid(x, "design", Some(cid), sid);
            let up = crate::upgrades::drone_level(x);
            let loot = x["lootId"].as_str().unwrap_or("");
            let weapon = ((1.0 + num(&lv["laser"]).unwrap_or(0.0) + team)
                * crate::upgrades::factor(items, loot, up, crate::upgrades::DRONE_DAMAGE)
                - 1.0)
                * 100.0;
            let shield = ((1.0 + num(&lv["shield"]).unwrap_or(0.0) + shd)
                * crate::upgrades::factor(items, loot, up, crate::upgrades::DRONE_SHIELD)
                - 1.0)
                * 100.0;
            let defaults = dc.get(&py_str(&x["uid"])).cloned().unwrap_or(json!([]));
            let mut m = json!({
                "level": x["level"],
                "visual": look.map_or(json!([]), |l| json!([l])),
                "shieldBouns": crate::ship_module::py_round2(shield - num(&lv["shield"]).unwrap_or(0.0) * 100.0),
                "repairValue": "eqt_error_generic",
                "defaults": defaults,
                "weaponBouns": crate::ship_module::py_round2(weapon - num(&lv["laser"]).unwrap_or(0.0) * 100.0),
                "damageUpgradeLevel": up + 1,
                "shieldUpgradeLevel": up + 1,
                "design": design.map_or(json!([]), |l| json!([l])),
                "shieldEffect": crate::ship_module::py_round2(shield),
                "position": i,
                "droneId": x["uid"],
                "damage": 0.0,
                "repairType": "0",
                "weaponEffect": crate::ship_module::py_round2(weapon),
            });
            m.as_object_mut()
                .expect("drone")
                .insert("_".into(), json!("SingleDroneEquipmentMsg"));
            out.push(m);
        }
        let mut m = json!({
            "setId": cid.parse::<i64>().unwrap_or(1),
            "active": active,
            "position": 0,
            "setDroneEquipment": out,
        });
        m.as_object_mut()
            .expect("drone config")
            .insert("_".into(), json!("HangarDroneEquipmentMsg"));
        m
    }

    /// `detail_cmd`: the hangar's ship detail (`HangarShipDetailCommand`): hull, fittings, design list, speed.
    #[allow(clippy::too_many_arguments)]
    pub fn detail_cmd(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut Random,
        sid: Option<&str>,
        now: f64,
        cal: Option<&EventCalendar>,
    ) -> Option<Msg> {
        let mut t = self.detail_tpl.clone()?;
        if let Some(o) = t.as_object_mut() {
            o.shift_remove("_m");
        }
        let sid = sid.map_or_else(|| py_str(&p.d["active_ship"]), str::to_string);
        let active = sid == py_str(&p.d["active_ship"]);
        let s = crate::stats::stats(
            items,
            modules,
            skills,
            settings,
            p,
            rng,
            Some(&sid),
            now,
            cal,
        );
        let ship = p.ship(Some(&sid)).clone();
        let gun = p.d.get("ammunition").cloned().unwrap_or(json!({}));
        let (hp, max_hp, shield, nano, max_nano) = if active {
            let g = &p.d["ship"];
            (
                g["hitPoints"].as_i64().unwrap_or(0),
                g["hitMax"].as_i64().unwrap_or(0),
                g["shield"].as_i64().unwrap_or(0),
                g["nanoHull"].as_i64().unwrap_or(0),
                g["maxNanoHull"].as_i64().unwrap_or(0),
            )
        } else {
            let hp = crate::stats::ship_row(items, p, Some(&sid))["hp"]
                .as_i64()
                .unwrap_or(0);
            let hull = ship.get("hull").cloned().unwrap_or(json!({}));
            (
                hull.get("hitPoints").and_then(Value::as_i64).unwrap_or(hp),
                hp,
                0,
                hull.get("nanoHull").and_then(Value::as_i64).unwrap_or(0),
                hp,
            )
        };
        let upgrades = p
            .loadout(Some(&sid), None)
            .iter()
            .find(|(s, _)| *s == "upgrades")
            .map_or(0, |(_, v)| v.len() as i64);
        let laser_ammo: i64 = gun
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| k.starts_with("ammunition_laser_"))
            .filter_map(|(_, v)| num(v))
            .map(|v| v as i64)
            .sum();
        let rockets: i64 = gun
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| k.starts_with("ammunition_rocket_"))
            .filter_map(|(_, v)| num(v))
            .map(|v| v as i64)
            .sum();
        let design_list = self.designs(p, Some(&sid));
        let vouchers =
            p.d.get("gates")
                .and_then(|g| g.get("voucher"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
        if let Some(o) = t.as_object_mut() {
            o.insert("hp".into(), json!(hp));
            o.insert("maxHp".into(), json!(max_hp));
            o.insert("shield".into(), json!(shield));
            o.insert("nano".into(), json!(nano));
            o.insert("maxNano".into(), json!(max_nano));
            o.insert(
                "hull".into(),
                json!((100.0 * hp as f64 / (max_hp.max(1)) as f64).round() as i64),
            );
            o.insert("upgradeModuleCount".into(), json!(upgrades));
            o.insert("laserAmmo".into(), json!(laser_ammo));
            o.insert("rockets".into(), json!(rockets));
            o.insert("laserCount".into(), json!(s.lasers));
            o.insert("speedGenerators".into(), json!(s.speed_gens));
            o.insert("shieldGenerators".into(), json!(s.shield_gens));
            o.insert(
                "shipId".into(),
                json!(sid.parse::<i64>().unwrap_or_default()),
            );
            o.insert("isActive".into(), json!(active));
            o.insert(
                "isFavorite".into(),
                json!(ship.get("favorite").is_some_and(truthy)),
            );
            o.insert("lootId".into(), json!(""));
            o.insert("curDesignLootId".into(), json!(p.ship_look(Some(&sid))));
            o.insert("designList".into(), Value::Array(design_list));
            o.insert("repairVouchers".into(), json!(vouchers));
            o.insert("maxSpeed".into(), json!(s.display.unwrap_or(0)));
        }
        Some(("HangarShipDetailCommand".to_string(), t))
    }

    /// `buy_cmd`: the purchase's answer (`ShopItemBuyCommand`), on success and on every refusal.
    #[allow(clippy::too_many_arguments)]
    pub fn buy_cmd(
        &self,
        items: &ItemData,
        p: &mut Profile,
        loot: &str,
        category: &str,
        buy_category: &str,
        result: i64,
        amount: i64,
        error: Option<Value>,
        equip: &[i64],
        free: i64,
        now: f64,
    ) -> Msg {
        let sub = p.d.get("booster_subscription").and_then(|s| s.get(loot));
        let running = sub.is_some();
        let paused = sub.and_then(|s| s.get("state")).and_then(Value::as_str) == Some("paused");
        let active_config = p
            .ship(None)
            .get("active_config")
            .cloned()
            .unwrap_or(json!(0));
        let left = if running {
            booster::left(p, loot, now).round() as i64
        } else {
            0
        };
        (
            "ShopItemBuyCommand".to_string(),
            json!({
                "canEquipItemId": equip.iter().map(|&i| json!(i as f64)).collect::<Vec<_>>(),
                "slotSet": "",
                "hintEquipTo": if equip.is_empty() { "" } else { "hint_equip_to_ship" },
                "canBeSubscribedTo": booster::is_booster(items, loot),
                "userHasBoosterPackage": false,
                "buyCategory": buy_category,
                "resultId": result,
                "configId": if equip.is_empty() { json!(0) } else { active_config },
                "errorMessage": error,
                "lootId": loot,
                "category": category,
                "hangarId": if equip.is_empty() { 0 } else { self.hangar_id(p) },
                "realBuyAmount": amount,
                "isSubscriptionRunning": running,
                "allowAutoEquip": i64::from(!equip.is_empty()),
                "sucessMessage": Value::Null,
                "emptySlotCount": free,
                "droneId": 0,
                "isSubscriptionPaused": paused,
                "secondsLeft": left,
                "action": if running { "toggleSubscription" } else { "" },
            }),
        )
    }

    /// A refusal: the `ShopItemBuyCommand` with resultId 0 and the error key (`[]` for a quick buy).
    #[allow(clippy::too_many_arguments)]
    fn refuse(
        &self,
        items: &ItemData,
        p: &mut Profile,
        loot: &str,
        category: &str,
        buy_category: &str,
        key: &str,
        quick: bool,
        now: f64,
    ) -> Vec<Msg> {
        if quick {
            return Vec::new();
        }
        vec![self.buy_cmd(
            items,
            p,
            loot,
            category,
            buy_category,
            0,
            0,
            Some(if key == "fuel_full" {
                self.reason(key)
            } else {
                self.stack_msg(key)
            }),
            &[],
            0,
            now,
        )]
    }

    /// `free_slots`: the free slots of a type in a ship config.
    fn free_slots(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        slot: &str,
        sid: Option<&str>,
        cid: Option<&str>,
    ) -> i64 {
        let cap = crate::stats::capacity(items, modules, p, slot, sid, cid, None);
        let used = p
            .config(cid, sid)
            .get(slot)
            .and_then(Value::as_array)
            .map_or(0, Vec::len) as i64;
        (cap - used).max(0)
    }

    /// `fits`: can a newly arrived item be fitted by itself (or suggested). The modules of the active ship, the
    /// slot CPU and the repair robot follow `shop.py`'s rules; QFC and particle slots are never auto-fitted.
    #[allow(clippy::too_many_arguments)]
    fn fits(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        rng: &mut Random,
        slot: &str,
        iid: i64,
        loot: &str,
        pending: &[i64],
    ) -> bool {
        let cur: Vec<i64> = p
            .config(None, None)
            .get(slot)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .chain(pending.iter().copied().filter(|i| {
                p.d["items"]
                    .get(i.to_string())
                    .and_then(Value::as_str)
                    .and_then(slot_of)
                    == Some(slot)
            }))
            .collect();
        let loots: Vec<String> = cur
            .iter()
            .filter_map(|i| p.d["items"].get(i.to_string()).and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        if slot == "upgrades" {
            let ship = p.ship(None)["lootId"].as_str().unwrap_or("").to_string();
            return modules.equip_allowed(p, &iid.to_string(), &ship, rng)
                && !modules.type_taken(p, iid, &cur);
        }
        if matches!(
            slot,
            "QuantumFluidCore" | "cannon" | "cannonShield" | "drive" | "lens"
        ) {
            return false;
        }
        if slot == "extra" {
            let on_drones: Vec<String> = p
                .drone_config(None, None)
                .values()
                .filter_map(Value::as_array)
                .flatten()
                .filter_map(|i| p.d["items"].get(py_str(i)).and_then(Value::as_str))
                .map(str::to_string)
                .collect();
            const REPBOT: &str = "equipment_extra_repbot_";
            let bonus_loot = crate::extras::slot_bonus_of(items, &[loot.to_string()]) > 0.0;
            let bonus_cur = crate::extras::slot_bonus_of(items, &loots) > 0.0;
            return !(bonus_loot && bonus_cur)
                && !on_drones.iter().any(|l| l == loot)
                && !(loot.starts_with(REPBOT)
                    && loots
                        .iter()
                        .chain(on_drones.iter())
                        .any(|l| l.starts_with(REPBOT)));
        }
        true
    }

    /// `PANELS`: the ship slot a destination takes (`Some(None)`: any slot of the ship), `None` for another destination.
    fn panel_of(dst: &str) -> Option<Option<&'static str>> {
        Some(match dst {
            "ship" => None,
            "laser" | "lasers" => Some("laser"),
            "generator" | "generators" => Some("generators"),
            "extra" | "extras" => Some("extra"),
            "rocket" | "rockets" | "rocketlauncher" => Some("rocket"),
            "upgrades" | "upgrade" | "ship_upgrades" | "shipupgrade" => Some("upgrades"),
            _ => return None,
        })
    }

    /// A slot list as item ids (a missing or foreign value gives nothing).
    fn group_of(v: Option<&Value>) -> Vec<i64> {
        v.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect()
    }

    /// `pet_only`: a laser or shield generator that only the P.E.T. can wear.
    fn pet_only(items: &ItemData, loot: &str) -> bool {
        items.e["lasers"]
            .get(loot)
            .or_else(|| items.e["shield_generators"].get(loot))
            .and_then(|x| x.get("pet_only"))
            .is_some_and(truthy)
    }

    /// `detach`: removes an item from the ship's slots, the drones' items, the P.E.T.'s slots or a drone design slot.
    fn detach(p: &mut Profile, iid: &i64, cid: &str, sid: &str) -> bool {
        let slots: Vec<String> = p.config(Some(cid), Some(sid)).keys().cloned().collect();
        for slot in slots {
            if let Some(a) = p
                .config_mut(Some(cid), Some(sid))
                .get_mut(&slot)
                .and_then(Value::as_array_mut)
                && let Some(pos) = a.iter().position(|x| x.as_i64() == Some(*iid))
            {
                a.remove(pos);
                p.mark_dirty();
                return true;
            }
        }
        let keys: Vec<String> = p
            .drone_config(Some(cid), Some(sid))
            .keys()
            .cloned()
            .collect();
        for k in keys {
            if let Some(a) = p
                .drone_config_mut(Some(cid), Some(sid))
                .get_mut(&k)
                .and_then(Value::as_array_mut)
                && let Some(pos) = a.iter().position(|x| x.as_i64() == Some(*iid))
            {
                a.remove(pos);
                p.mark_dirty();
                return true;
            }
        }
        let pkeys: Vec<String> = if crate::pet::owned(p) {
            p.pet_config(Some(cid), Some(sid)).keys().cloned().collect()
        } else {
            Vec::new()
        };
        for k in pkeys {
            if let Some(a) = p
                .pet_config_mut(Some(cid), Some(sid))
                .get_mut(&k)
                .and_then(Value::as_array_mut)
                && let Some(pos) = a.iter().position(|x| x.as_i64() == Some(*iid))
            {
                a.remove(pos);
                p.mark_dirty();
                return true;
            }
        }
        let dkeys: Vec<String> =
            p.d.get("ships")
                .and_then(|s| s.get(sid))
                .and_then(|s| s.get("drone_design"))
                .and_then(|d| d.get(cid))
                .and_then(Value::as_object)
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default();
        for d in dkeys {
            let per =
                p.d.get_mut("ships")
                    .and_then(|s| s.get_mut(sid))
                    .and_then(|s| s.get_mut("drone_design"))
                    .and_then(|dd| dd.get_mut(cid))
                    .and_then(|dd| dd.get_mut(&d))
                    .and_then(Value::as_object_mut);
            if let Some(per) = per {
                let k = per
                    .iter()
                    .find(|(_, v)| v.as_i64() == Some(*iid))
                    .map(|(k, _)| k.clone());
                if let Some(k) = k {
                    per.shift_remove(&k);
                    p.mark_dirty();
                    return true;
                }
            }
        }
        false
    }

    /// `move`: fitting and removing items (`HangarShipMoveItemsRequest`): the ship's slots, the drones (their items and
    /// designs), the P.E.T.'s slots, the resonators and the inventory. The caller refreshes the P.E.T. in space.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn move_items(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        const REPBOT: &str = "equipment_extra_repbot_";
        const RESONATORS: &str = "xeno_resonators";
        const REFUSED: &str = "error_can_not_equip_to_slot";
        let ids = Shop::group_of(f.get("items"));
        let src = f["source"].as_str().unwrap_or("").to_lowercase();
        let dst = f["destination"].as_str().unwrap_or("").to_lowercase();
        let to_inv = dst == "inventory" || dst.is_empty();
        let slot_set = f["slotSet"].as_str().unwrap_or("").to_string();
        let sid = f["hangarId"]
            .as_i64()
            .and_then(|h| p.ship_by_hangar(h))
            .unwrap_or_else(|| p.ship_id(None));
        let ship = p.ship(Some(&sid)).clone();
        let ship_loot = ship["lootId"].as_str().unwrap_or("").to_string();
        let hangar = ship["hangarId"].as_i64().unwrap_or(0);
        let cid = Some(py_str(&f["configId"]))
            .filter(|c| ship["configs"].get(c).is_some())
            .unwrap_or_else(|| py_str(&ship["active_config"]));
        let (c, s) = (Some(cid.as_str()), Some(sid.as_str()));
        let active = sid == p.ship_id(None) && cid == py_str(&ship["active_config"]);
        let drone_id = f["droneId"].as_i64().unwrap_or(0);
        let drone = (dst == "drone")
            .then(|| p.drone(drone_id).cloned())
            .flatten();
        let pet_owned = p.d.get("pet").is_some_and(truthy);
        if pet_owned {
            // `pet.config`: every slot of the P.E.T. exists
            let cfg = p.pet_config_mut(c, s);
            for (_, slot) in PET_SLOT_PREFIXES {
                cfg.entry(slot).or_insert_with(|| json!([]));
            }
            cfg.entry("heat").or_insert_with(|| json!([]));
        }
        let busy = p.hangar_map();
        let elsewhere = |iid: &i64| busy.get(iid).is_some_and(|h| *h != hangar);
        let loot_of = |p: &Profile, iid: i64| {
            p.d["items"]
                .get(iid.to_string())
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let mut moved: Vec<(i64, String)> = Vec::new();
        let mut err: Option<&'static str> = None;
        let mut cause: Option<&'static str> = None;
        let mut need_level: Option<i64> = None;
        for iid in &ids {
            let loot = loot_of(p, *iid);
            let slot = slot_of(&loot);
            // the first refusal gives the text; `why` is the log line
            let mut fail = |why: String, reason: Option<&'static str>| {
                err = err.or(Some(REFUSED));
                cause = cause.or(reason);
                log(&format!("   hangar: {why}"));
            };
            let listed = |p: &mut Profile, slot: &str| Shop::group_of(p.config(c, s).get(slot));
            let extras_on_drones = |p: &mut Profile| -> Vec<String> {
                let on: Vec<i64> = p
                    .drone_config(c, s)
                    .values()
                    .flat_map(|v| Shop::group_of(Some(v)))
                    .filter(|i| i != iid)
                    .collect();
                on.into_iter()
                    .map(|i| loot_of(p, i))
                    .filter(|l| l.starts_with("equipment_extra_"))
                    .collect()
            };
            if loot.is_empty() {
                fail(format!("bilinmeyen eşya {iid}"), None);
            } else if to_inv {
                let extra = listed(p, "extra");
                let rest: Vec<String> = extra
                    .iter()
                    .filter(|i| !ids.contains(i))
                    .map(|i| loot_of(p, *i))
                    .collect();
                if extra.contains(iid)
                    && rest.len() as i64
                        > crate::stats::capacity(items, modules, p, "extra", s, c, Some(&rest))
                {
                    fail(format!("{loot} çıkmaz: ekstra yuvaları dolu"), None);
                    err = Some("drone_slotCPUinUse");
                } else if Shop::detach(p, iid, &cid, &sid) {
                    moved.push((*iid, loot));
                }
            } else if self.resonator.is_item(&loot) {
                // one Xeno Resonator per type: the old one returns to the inventory
                let on = listed(p, RESONATORS);
                if Shop::panel_of(&dst).is_none()
                    || !(slot_set.is_empty() || slot_set == RESONATORS)
                {
                    fail(
                        format!(
                            "{loot} only fits the resonator slots of the ship ('{dst}' '{slot_set}')"
                        ),
                        None,
                    );
                } else if elsewhere(iid) {
                    fail(
                        format!("{loot} is fitted on another ship"),
                        Some("other_ship"),
                    );
                } else if !on.contains(iid) {
                    let kind = self.resonator.kind_of(&loot);
                    let (old, mut keep): (Vec<i64>, Vec<i64>) = on
                        .into_iter()
                        .partition(|i| self.resonator.kind_of(&loot_of(p, *i)) == kind);
                    keep.push(*iid);
                    p.config_mut(c, s).insert(RESONATORS.into(), json!(keep));
                    p.mark_dirty();
                    moved.extend(old.into_iter().map(|o| (o, loot_of(p, o))));
                    moved.push((*iid, loot));
                }
            } else if Shop::pet_only(items, &loot) && dst != "pet" {
                fail(format!("{loot} yalnız P.E.T.'e takılır"), None);
            } else if let Some(design) = items.e["drone_designs"].get(&loot) {
                // a drone design: the drone's design or appearance slot, only in this config of this ship
                let Some(drone) = &drone else {
                    fail(format!("{loot} yalnız drona takılır ('{dst}')"), None);
                    continue;
                };
                let slot_key = design["slot"].as_str().unwrap_or("design");
                let old = p.drone_design_iid(drone, slot_key, c, s);
                if old == Some(*iid) {
                    continue;
                }
                if elsewhere(iid) {
                    fail(format!("{loot} başka gemide takılı"), Some("other_ship"));
                    continue;
                }
                Shop::detach(p, iid, &cid, &sid);
                p.section_mut("drone_design", c, s);
                p.set_drone_design(drone, slot_key, Some(*iid), c, s);
                moved.push((*iid, loot));
                if let Some(old) = old {
                    moved.push((old, loot_of(p, old)));
                }
            } else if dst == "pet" {
                let mut pslot = pet_slot_for(&loot);
                if slot_set.eq_ignore_ascii_case("heat")
                    && matches!(pslot, Some("lasers" | "generators"))
                {
                    pslot = Some("heat");
                }
                let Some(pslot) = pslot.filter(|_| pet_owned) else {
                    fail(format!("{loot} P.E.T.'e takılamaz"), None);
                    continue;
                };
                let mut on = Shop::group_of(p.pet_config(c, s).get(pslot));
                if on.contains(iid) {
                    continue;
                }
                if pslot == "visual"
                    && let Some(old) = on.pop()
                {
                    p.pet_config_mut(c, s).insert(pslot.into(), json!(on));
                    p.mark_dirty();
                    moved.push((old, loot_of(p, old)));
                }
                let open = crate::pet::open_slots(items, p, pslot);
                let level = profile_item_level(p, *iid).max(1);
                let need = level_need(items, level);
                if elsewhere(iid) {
                    fail(format!("{loot} başka gemide takılı"), Some("other_ship"));
                } else if on.len() as i64 >= open {
                    fail(
                        format!("P.E.T. {pslot} yuvaları dolu ({open})"),
                        Some("pet_full"),
                    );
                } else if pslot == "gears" && on.iter().any(|i| loot_of(p, *i) == loot) {
                    fail(format!("{loot} zaten takılı"), Some("pet_already"));
                } else if p.d["pet"]["level"].as_i64().unwrap_or(0) < need {
                    fail(
                        format!("{loot} seviye {level}: P.E.T. seviyesi {need} gerekir"),
                        None,
                    );
                    err = Some("pet_gear_requirement");
                    need_level = Some(need);
                } else {
                    Shop::detach(p, iid, &cid, &sid);
                    Shop::push_id(p.pet_config_mut(c, s), pslot, *iid);
                    p.mark_dirty();
                    moved.push((*iid, loot));
                }
            } else if slot.is_none() {
                fail(format!("{loot} buraya takılamaz ('{dst}')"), None);
            } else if dst == "drone" {
                let uid = drone.as_ref().map(|d| py_str(&d["uid"]));
                let on = uid
                    .as_ref()
                    .map(|u| Shop::group_of(p.drone_config(c, s).get(u)))
                    .unwrap_or_default();
                if on.contains(iid) {
                    continue;
                }
                let held: Vec<String> = if drone_extra(items, &loot) {
                    let mut held: Vec<String> = listed(p, "extra")
                        .into_iter()
                        .filter(|i| i != iid)
                        .map(|i| loot_of(p, i))
                        .collect();
                    held.extend(extras_on_drones(p));
                    held
                } else {
                    Vec::new()
                };
                let room = drone.as_ref().map_or(0, |d| {
                    items.e["drones"][d["lootId"].as_str().unwrap_or("")]["slot"]
                        .as_i64()
                        .unwrap_or(0)
                });
                match uid.filter(|_| drone_ok(items, &loot)) {
                    None => fail(format!("{loot} drona takılamaz (dron {drone_id})"), None),
                    Some(_) if elsewhere(iid) || on.len() as i64 >= room => fail(
                        format!("dron {drone_id} dolu ya da eşya başka gemide"),
                        None,
                    ),
                    Some(_)
                        if held.contains(&loot)
                            || (loot.starts_with(REPBOT)
                                && held.iter().any(|l| l.starts_with(REPBOT))) =>
                    {
                        // one of each extra per config, ship and drones together
                        fail(
                            format!("{loot}: already in the config (ship or drone)"),
                            None,
                        );
                        err = Some("special_generic_hint");
                    }
                    Some(uid) => {
                        Shop::detach(p, iid, &cid, &sid);
                        Shop::push_id(p.drone_config_mut(c, s), &uid, *iid);
                        p.mark_dirty();
                        moved.push((*iid, loot));
                    }
                }
            } else if let Some(slot) =
                slot.filter(|sl| Shop::panel_of(&dst).is_some_and(|x| x.is_none_or(|x| x == *sl)))
            {
                p.config_mut(c, s).entry(slot).or_insert_with(|| json!([]));
                let on = listed(p, slot);
                if on.contains(iid) {
                    continue;
                }
                let on_loots: Vec<String> = on.iter().map(|i| loot_of(p, *i)).collect();
                let extras: Vec<String> = listed(p, "extra")
                    .into_iter()
                    .map(|i| loot_of(p, i))
                    .collect();
                let mut extra_rule = false;
                if slot == "extra" {
                    let drones = extras_on_drones(p);
                    extra_rule = drones.contains(&loot)
                        || on_loots.contains(&loot)
                        || (loot.starts_with(REPBOT)
                            && on_loots
                                .iter()
                                .chain(&drones)
                                .any(|l| l.starts_with(REPBOT)));
                }
                let key = iid.to_string();
                let core = (slot == "QuantumFluidCore")
                    .then(|| self.qfc.equip_allowed(p, *iid, &ship_loot, &on))
                    .flatten();
                let heavy = matches!(slot, "cannon" | "cannonShield" | "drive" | "lens")
                    .then(|| self.particle.equip_allowed(p, *iid, slot, &on))
                    .flatten();
                if elsewhere(iid) {
                    fail(format!("{loot} başka gemide takılı"), Some("other_ship"));
                } else if slot == "upgrades"
                    && !modules.equip_allowed(p, &key, &ship_loot, rng)
                    && !modules.adapt(items, p, &key, &ship_loot, rng)
                {
                    fail(format!("{loot} bu gemiye takılmaz ({ship_loot})"), None);
                } else if slot == "upgrades" && modules.type_taken(p, *iid, &on) {
                    fail(
                        format!(
                            "{loot}: gemide {} türünden modül var",
                            modules.kind(&loot).unwrap_or("None")
                        ),
                        Some("same_module"),
                    );
                } else if let Some(why) = core {
                    let bound = p.d["qfc"][&key]["ship"].as_str() == Some(&ship_loot);
                    fail(
                        format!("{loot}: {why}"),
                        Some(if bound { "same_qfc" } else { "qfc_ship" }),
                    );
                } else if let Some(why) = heavy {
                    fail(format!("{loot}: {why}"), Some("same_cannon"));
                } else if slot == "extra"
                    && crate::extras::slot_bonus_of(items, std::slice::from_ref(&loot)) != 0.0
                    && crate::extras::slot_bonus_of(items, &on_loots) != 0.0
                {
                    fail(
                        format!("{loot}: the config already has a slot CPU"),
                        Some("single_slot_cpu"),
                    );
                } else if extra_rule {
                    fail(
                        format!("{loot}: config'te onarım robotu ya da dronda aynı ekstra var"),
                        None,
                    );
                    err = Some("special_generic_hint");
                } else if on.len() as i64
                    >= crate::stats::capacity(items, modules, p, slot, s, c, Some(&extras))
                {
                    fail(format!("{slot} yuvaları dolu"), None);
                } else {
                    // on a drone or the P.E.T. it is taken from there
                    Shop::detach(p, iid, &cid, &sid);
                    Shop::push_id(p.config_mut(c, s), slot, *iid);
                    p.mark_dirty();
                    moved.push((*iid, loot));
                }
            } else {
                fail(format!("unknown panel '{src}' -> '{dst}'"), None);
            }
        }
        if !moved.is_empty() {
            p.sync_equipment();
        }
        let ship = p.ship(Some(&sid)).clone();
        let where_ = if src == "drone" || dst == "drone" {
            let set = if slot_set.is_empty() {
                String::new()
            } else {
                format!(" {slot_set}")
            };
            format!(" (dron {}{set})", py_str(&f["droneId"]))
        } else {
            String::new()
        };
        let names = if moved.is_empty() {
            "-".to_string()
        } else {
            moved
                .iter()
                .map(|(_, l)| l.rsplit('_').next().unwrap_or("").to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        log(&format!(
            "   hangar {} config {cid}: {names} {src} -> {dst}{where_}{}",
            ship["lootId"].as_str().unwrap_or(""),
            err.map_or(String::new(), |e| format!(" (error: {e})"))
        ));
        let ok = !moved.is_empty() || err.is_none();
        let mut msgs = vec![(
            "HangarShipMoveItemsCommand".to_string(),
            json!({
                "result": i64::from(ok),
                "errorMessage": if ok {
                    Value::Null
                } else {
                    match (cause, err.unwrap_or(REFUSED)) {
                        (Some(cause), REFUSED) => self.reason(cause),
                        (_, key) => match need_level {
                            Some(n) => self.stack_msg_args(key, &[("_level_", &n.to_string())]),
                            None => self.stack_msg(key),
                        },
                    }
                },
            }),
        )];
        if !moved.is_empty() {
            let hm = p.hangar_map();
            for (i, l) in &moved {
                let hangar = hm.get(i).copied().unwrap_or(0);
                msgs.push(self.inv_item(p, *i, l, 1, hangar, None));
            }
            if let Some(eq) = self.equipment_cmd(items, modules, p, Some(&sid)) {
                msgs.push(eq);
            }
            // the inventory grid: the moved items and the items of their slots in every config
            let slots: std::collections::HashSet<&str> =
                moved.iter().filter_map(|(_, l)| slot_of(l)).collect();
            let mut group: Vec<i64> = Vec::new();
            for c in ship["configs"]
                .as_object()
                .into_iter()
                .flatten()
                .flat_map(|(_, c)| c.as_object().into_iter().flatten())
            {
                for s in &slots {
                    for i in Shop::group_of(c.1.get(*s)) {
                        group.push(i);
                    }
                }
            }
            for key in ["drone_config", "pet_config"] {
                for c in ship
                    .get(key)
                    .and_then(Value::as_object)
                    .into_iter()
                    .flat_map(|m| m.values())
                    .flat_map(|c| c.as_object().into_iter().flatten())
                {
                    for i in Shop::group_of(Some(c.1)) {
                        group.push(i);
                    }
                }
            }
            for c in ship
                .get("drone_design")
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|m| m.values())
                .flat_map(|c| c.as_object().into_iter().flatten())
            {
                for i in Shop::group_of(Some(c.1)) {
                    group.push(i);
                }
            }
            let mut all: Vec<i64> = moved.iter().map(|(i, _)| *i).collect();
            all.extend(group);
            let mut seen = std::collections::HashSet::new();
            let items_pack: Vec<Value> = all
                .into_iter()
                .filter(|i| seen.insert(*i))
                .filter_map(|i| {
                    let loot = p.d["items"]
                        .get(i.to_string())
                        .and_then(Value::as_str)?
                        .to_string();
                    Some(self.hangar_item(
                        items,
                        modules,
                        p,
                        rng,
                        i,
                        &loot,
                        1,
                        hm.get(&i).copied().unwrap_or(0),
                        None,
                    ))
                })
                .collect();
            msgs.push(Shop::pack(items_pack));
            if moved.iter().any(|(_, l)| modules.unstable(l)) {
                // an unstable module may have taken this ship (`adapt`): its tooltip's ships
                msgs.push(modules.list_cmd(items, settings, &self.particle, p, rng));
            }
            if active {
                msgs.extend(crate::stats::apply_stats(
                    items, modules, skills, settings, p, rng, now, cal,
                ));
            }
            if active
                && moved
                    .iter()
                    .any(|(_, l)| items.e["drone_designs"].get(l).is_some())
            {
                msgs.extend(self.drone_msgs(items, p));
            }
        }
        msgs
    }

    /// Adds an item to a slot's list.
    fn push_id(cfg: &mut Map<String, Value>, slot: &str, iid: i64) {
        if let Some(a) = cfg.entry(slot).or_insert_with(|| json!([])).as_array_mut() {
            a.push(json!(iid));
        }
    }

    /// The raw text of a refusal, in the client's language.
    pub fn reason_text(&self, key: &str) -> &'static str {
        let row = REASONS.iter().find(|(k, _)| *k == key);
        let (en, tr) = row.map_or(("", ""), |(_, v)| *v);
        if self.lang == "tr" { tr } else { en }
    }

    /// `reason`: the raw text of a refusal that has no client key (`REASONS`), in the client's language.
    pub fn reason(&self, key: &str) -> Value {
        let (en, tr) = REASONS
            .iter()
            .find(|(k, _)| *k == key)
            .map_or(("", ""), |(_, v)| *v);
        let text = if self.lang == "tr" { tr } else { en };
        json!({
            "_": "BaseStackCommand",
            "type": 1,
            "enumBaseKey": 0,
            "stringBasekey": text,
            "argsList": [],
        })
    }

    /// A refused sale (`HangarShipSellItemCommand` with resultId 0).
    fn refuse_sale(&self, cause: Option<&str>) -> Vec<Msg> {
        vec![(
            "HangarShipSellItemCommand".to_string(),
            json!({
                "errorMessage": match cause {
                    Some(c) => self.reason(c),
                    None => self.stack_msg("eqt_error_generic"),
                },
                "resultId": 0,
            }),
        )]
    }

    /// `sale_value`: what an item sells for -> (currency, amount). The client's own value (credits), the fixed
    /// ship values, otherwise the shop price or the reference value times the sale ratio.
    #[allow(clippy::too_many_arguments)]
    pub fn sale_value(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &Profile,
        loot: &str,
        n: i64,
    ) -> Option<(String, i64)> {
        let selling = items.client_items["items"][loot]["selling"]
            .as_f64()
            .filter(|v| *v > 0.0);
        if let Some(mut v) = selling {
            let pr = self.price(items, p, loot, 1);
            let cost = pr.as_ref().map_or(0.0, |(cur, val)| {
                val.as_f64().unwrap_or(0.0) * if cur == "uridium" { 378.0 } else { 1.0 }
            });
            if cost > 0.0 && v >= cost {
                v = cost * items.e["sale_ratio"].as_f64().unwrap_or(0.5);
            }
            return Some(("credits".to_string(), (v * n as f64) as i64));
        }
        if let Some(fixed) = items.e["ship_sale"].get(loot).and_then(Value::as_array) {
            let cur = fixed.first().and_then(Value::as_str)?.to_string();
            let v = fixed.get(1).and_then(num)?;
            return Some((cur, (v * n as f64) as i64));
        }
        let pr = self
            .price(items, p, loot, 1)
            .or_else(|| self.ref_value(items, settings, p, loot))?;
        Some((
            pr.0,
            (pr.1.as_f64().unwrap_or(0.0)
                * n as f64
                * items.e["sale_ratio"].as_f64().unwrap_or(0.5)) as i64,
        ))
    }

    /// `ref_value`: the value of an item that is not in the shop, scaled against the strongest uridium item of its
    /// table, otherwise the prefix table.
    fn ref_value(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &Profile,
        loot: &str,
    ) -> Option<(String, Value)> {
        let _ = settings;
        for (table, key) in [
            ("lasers", "damage"),
            ("shield_generators", "shield"),
            ("speed_generators", "speed"),
        ] {
            let value = items.e[table]
                .get(loot)
                .and_then(|r| r.get(key))
                .and_then(num)
                .unwrap_or(0.0);
            if value == 0.0 {
                continue;
            }
            let mut best: Option<(String, Value)> = None;
            let mut best_key = 0.0;
            for (l, r) in items.e[table].as_object().into_iter().flatten() {
                if l == loot {
                    continue;
                }
                let Some(k) = r.get(key).and_then(num) else {
                    continue;
                };
                let Some((cur, val)) = self.price(items, p, l, 1).filter(|pr| pr.0 == "uridium")
                else {
                    continue;
                };
                if k > best_key {
                    best_key = k;
                    best = Some((cur, val));
                }
            }
            if let Some((cur, val)) = best {
                return Some((cur, json!(val.as_f64().unwrap_or(0.0) * value / best_key)));
            }
        }
        items.e["sale_values"].as_object().and_then(|m| {
            m.iter()
                .find(|(k, _)| loot.starts_with(k.as_str()))
                .and_then(|(_, v)| v.as_array())
                .map(|a| {
                    (
                        a.first().and_then(Value::as_str).unwrap_or("").to_string(),
                        a.get(1).cloned().unwrap_or(json!(0)),
                    )
                })
        })
    }

    /// `galaxy_gates.screen(text, big=True)`.
    pub fn screen_big(text: &str) -> Msg {
        let (n, mut f) = Self::screen(text);
        f["displayStyle"] = json!(0);
        (n, f)
    }

    /// `galaxy_gates.screen("key:…")`: the client's own text, with its placeholders filled in.
    pub fn screen_key(key: &str, big: bool, wild: &[(&str, &str)]) -> Msg {
        let (n, mut f) = if big {
            Self::screen_big(key)
        } else {
            Self::screen(key)
        };
        let m = &mut f["messageModule"]["message"];
        m["baseKeyType"]["typeValue"] = json!(5);
        m["wildCardReplacements"] = wild
            .iter()
            .map(|(k, v)| {
                json!({"_": "MessageWildcardReplacementModule", "wildcard": format!("%{k}%"), "replacement": v,
                       "replacementType": {"_": "ReplacementTypeModule", "typeValue": 0}})
            })
            .collect();
        (n, f)
    }

    /// `galaxy_gates.screen`: an on-screen message (`MessageCommand`).
    pub fn screen(text: &str) -> Msg {
        (
            "MessageCommand".to_string(),
            json!({
                "displayTarget": 2,
                "displayStyle": 1,
                "messageModule": {
                    "_": "WildcardMessageModule",
                    "message": {
                        "_": "MessageKeyListWildcardModule",
                        "wildCardReplacements": [],
                        "baseKey": text,
                        "baseKeyType": {"_": "ReplacementTypeModule", "typeValue": 0},
                        "textStyle": 0,
                    },
                },
            }),
        )
    }

    /// `import_config`: everything fitted on the source ship goes to the target (`HangarShipImportConfigRequest`);
    /// what cannot be fitted there (and the target's old items) stays in the inventory.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn import_config(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let src = py_str(&f["originShipId"]);
        let dst = py_str(&f["targetShipId"]);
        let fail = |dst: &str| {
            vec![(
                "HangarShipImportConfigCommand".to_string(),
                json!({
                    "shipId": dst.parse::<i64>().unwrap_or(0),
                    "errorMessage": self.stack_msg("error_can_not_equip_to_slot"),
                    "resultId": 0,
                }),
            )]
        };
        if src == dst || p.d["ships"].get(&src).is_none() || p.d["ships"].get(&dst).is_none() {
            return fail(&dst);
        }
        let a = p.ship(Some(&src)).clone();
        let b = p.ship(Some(&dst)).clone();
        let es = p.d["items"].clone();
        let mut dropped = 0;
        let mut go: Map<String, Value> = Map::new();
        for (c, cfg) in a["configs"].as_object().into_iter().flatten() {
            let mut out: Map<String, Value> = Map::new();
            for (s, ids) in cfg.as_object().into_iter().flatten() {
                let mut keep: Vec<Value> = Vec::new();
                for i in ids.as_array().into_iter().flatten() {
                    let iid = i.as_i64().unwrap_or(0);
                    let drop = s == "upgrades"
                        && !modules.equip_allowed(
                            p,
                            &iid.to_string(),
                            b["lootId"].as_str().unwrap_or(""),
                            rng,
                        )
                        || s == "QuantumFluidCore"
                            && self
                                .qfc
                                .equip_allowed(p, iid, b["lootId"].as_str().unwrap_or(""), &[])
                                .is_some();
                    if drop {
                        dropped += 1;
                    } else {
                        keep.push(i.clone());
                    }
                }
                out.insert(s.clone(), Value::Array(keep));
            }
            go.insert(c.clone(), Value::Object(out));
        }
        for (c, cfg) in &go {
            let extras: Vec<String> = cfg["extra"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| es.get(py_str(i)).and_then(Value::as_str))
                .map(str::to_string)
                .collect();
            for (s, ids) in cfg.as_object().into_iter().flatten() {
                let cap = crate::stats::capacity(
                    items,
                    modules,
                    p,
                    s,
                    Some(&dst),
                    Some(c),
                    Some(&extras),
                );
                let n = ids.as_array().map_or(0, Vec::len) as i64;
                if n > cap {
                    log(&format!(
                        "   hangar: no transfer: {} {s} slots {n} > {cap}",
                        b["lootId"].as_str().unwrap_or("")
                    ));
                    return fail(&dst);
                }
            }
        }
        let mut touched: Vec<i64> = p.ship_items(Some(&src), None);
        touched.extend(p.ship_items(Some(&dst), None));
        // apply: the target takes the source's configs, the source is emptied
        let a_drone = a.get("drone_config").cloned().unwrap_or(json!({}));
        let a_design = a.get("drone_design").cloned().unwrap_or(json!({}));
        let a_pet = a.get("pet_config").cloned().unwrap_or(json!({}));
        let empty_cfg: Map<String, Value> = a["configs"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(c, _)| (c.clone(), json!({})))
            .collect();
        for sid in [&src, &dst] {
            let Some(ship) = p.d["ships"]
                .as_object_mut()
                .and_then(|s| s.get_mut(sid))
                .and_then(Value::as_object_mut)
            else {
                continue;
            };
            if sid == &dst {
                ship.insert("configs".into(), Value::Object(go.clone()));
                ship.insert("drone_config".into(), a_drone.clone());
                ship.insert("drone_design".into(), a_design.clone());
                ship.insert("pet_config".into(), a_pet.clone());
            } else {
                ship.insert("configs".into(), Value::Object(empty_cfg.clone()));
                ship.insert("drone_config".into(), Value::Object(empty_cfg.clone()));
                ship.insert("drone_design".into(), json!({}));
                ship.insert("pet_config".into(), json!({}));
            }
        }
        p.mark_dirty();
        p.sync_equipment();
        log(&format!(
            "   hangar: config {} -> {} transferred{}",
            a["lootId"].as_str().unwrap_or(""),
            b["lootId"].as_str().unwrap_or(""),
            if dropped > 0 {
                format!(" ({dropped} items could not be fitted, to the inventory)")
            } else {
                String::new()
            }
        ));
        let mut msgs: Vec<Msg> = vec![(
            "HangarShipImportConfigCommand".to_string(),
            json!({
                "shipId": dst.parse::<i64>().unwrap_or(0),
                "errorMessage": Value::Null,
                "resultId": 1,
            }),
        )];
        if let Some(eq) = self.equipment_cmd(items, modules, p, Some(&dst)) {
            msgs.push(eq);
        }
        msgs.extend(self.item_updates(items, modules, p, rng, &touched));
        if dropped > 0 {
            let (en, tr) = REASONS
                .iter()
                .find(|(k, _)| *k == "transfer_inventory")
                .map_or(("", ""), |(_, v)| *v);
            msgs.push(Shop::screen(if self.lang == "tr" { tr } else { en }));
        }
        let active = p.ship_id(None);
        if active == src || active == dst {
            msgs.extend(crate::stats::apply_stats(
                items, modules, skills, settings, p, rng, now, cal,
            ));
            msgs.extend(self.drone_msgs(items, p));
        }
        msgs
    }

    /// `activate`: another ship becomes the active one, at the station only (`HangarShipActivateShipRequest`). Each ship
    /// stays where it was left, with its own hull and shortcut bars. `true`: the session reloads the ship.
    #[allow(clippy::too_many_arguments)]
    pub fn activate(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        links: &crate::map_links::MapLinks,
        p: &mut Profile,
        rng: &mut Random,
        sid: &str,
        in_station: bool,
        travel: bool,
        now: f64,
        log: &dyn Fn(&str),
    ) -> (Vec<Msg>, bool) {
        const DONE: &str = "info_text_switch_active_hangar_success";
        let reply = |p: &Profile, res: i64, key: &str| {
            let text = self.stack_msg(key);
            let (err, ok) = if res == 1 {
                (Value::Null, text)
            } else {
                (text, Value::Null)
            };
            (
                "HangarShipActivateShipCommand".to_string(),
                json!({"errorMessage": err, "successMessage": ok,
                       "currentShipLootId": p.ship(None)["lootId"], "result": res}),
            )
        };
        if p.d["ships"].get(sid).is_none() {
            return (vec![reply(p, 0, "eqt_error_generic")], false);
        }
        let old_sid = py_str(&p.d["active_ship"]);
        if sid == old_sid {
            return (vec![reply(p, 1, DONE)], false);
        }
        let loot = p.ship(Some(sid))["lootId"]
            .as_str()
            .unwrap_or("")
            .to_string();
        if !crate::admin_mode::ship_allowed(settings, &loot) {
            log(&format!(
                "   moderator ship not allowed: {loot} (setting mod_ships_players)"
            ));
            return (vec![reply(p, 0, "eqt_error_generic")], false);
        }
        if !in_station {
            log("   ship not changed: not at the station");
            return (
                vec![reply(p, 0, "info_text_switch_hangar_station_only")],
                false,
            );
        }
        let old_loot = p.ship(None)["lootId"].as_str().unwrap_or("").to_string();
        let whole = |v: Option<&Value>, none: i64| v.and_then(num).map_or(none, |n| n as i64);
        let g = p.d["ship"].clone();
        let at = p.d["position"].clone();
        let shortcuts = p.d.get("shortcuts").cloned();
        let ship = &mut p.d["ships"][&old_sid];
        ship["hull"] = json!({"hitPoints": whole(g.get("hitPoints"), 0), "nanoHull": whole(g.get("nanoHull"), 0)});
        if links.parked(whole(at.get("mapId"), 0)) {
            ship["position"] = json!({"mapId": at["mapId"], "x": whole(at.get("x"), 0), "y": whole(at.get("y"), 0)});
        }
        if let Some(bars) = shortcuts {
            ship["shortcuts"] = bars;
        }
        p.d["active_ship"] = json!(sid);
        let new = p.d["ships"][sid].clone();
        if let Some(bars) = new.get("shortcuts") {
            p.d["shortcuts"] = bars.clone();
        }
        if let Some(dest) = new
            .get("position")
            .filter(|d| travel && links.parked(whole(d.get("mapId"), 0)))
        {
            for (k, v) in dest.as_object().into_iter().flatten() {
                p.d["position"][k] = v.clone();
            }
        }
        let row = crate::stats::ship_row(items, p, Some(sid));
        let hp = whole(row.get("hp"), whole(g.get("hitMax"), 0));
        let cargo = whole(row.get("cargo"), whole(g.get("cargoSpaceMax"), 0));
        let hull = new
            .get("hull")
            .filter(|h| truthy(h))
            .cloned()
            .unwrap_or_else(|| json!({"hitPoints": hp, "nanoHull": 0}));
        let look = p.ship_look(Some(sid));
        let state = &mut p.d["ship"];
        state["typeId"] = json!(look);
        state["hitMax"] = json!(hp);
        state["maxNanoHull"] = json!(hp);
        state["hitPoints"] = json!(whole(hull.get("hitPoints"), hp).min(hp));
        state["nanoHull"] = hull["nanoHull"].clone();
        state["cargoSpaceMax"] = json!(cargo);
        p.sync_cargo(settings);
        p.sync_equipment();
        p.mark_dirty();
        let stats = crate::stats::apply_stats(items, modules, skills, settings, p, rng, now, cal);
        log(&format!(
            "   ship changed: {old_loot} -> {loot} (shipId {sid})"
        ));
        let mut msgs = vec![reply(p, 1, DONE)];
        msgs.extend(stats);
        (msgs, true)
    }

    /// The key of a refusal's text: its `REASONS` key (raw text) or the client's key.
    pub fn refusal_key(&self, e: &Value) -> Option<String> {
        if e["type"] == 1 {
            let text = e["stringBasekey"].as_str()?;
            if text == "XXX" {
                let alias = e["argsList"].as_array()?.last()?["value"].as_str()?;
                let alias = alias.strip_prefix(":res:")?;
                return RES_REPLACEMENT
                    .iter()
                    .find(|(_, a)| *a == alias)
                    .map(|(k, _)| k.to_string());
            }
            return Some(
                REASONS
                    .iter()
                    .find(|(_, (en, tr))| *en == text || *tr == text)
                    .map_or(text, |(k, _)| *k)
                    .to_string(),
            );
        }
        let id = e.get("enumBaseKey")?;
        self.basekeys
            .iter()
            .rfind(|(_, v)| *v == id)
            .map(|(k, _)| k.clone())
    }

    /// The panel's name of a `BaseStackCommand` (`panel_channel.error_name`): its raw text or its key.
    pub fn stack_name(&self, e: &Value) -> Option<String> {
        if !truthy(e) {
            return None;
        }
        if e["type"] == 1 {
            return e["stringBasekey"].as_str().map(str::to_string);
        }
        let id = e.get("enumBaseKey")?;
        let mut keys = self.basekeys.iter();
        keys.rfind(|(_, v)| *v == id).map(|(k, _)| k.clone())
    }

    /// `switch_config`: the client's `S|CFG|n` (save: t~591 and 598). The shield belongs to each config, the interface and the
    /// values (HP, shield, speed) are resent in the save's order. `last` is the session's last switch time.
    #[allow(clippy::too_many_arguments)]
    pub fn switch_config(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        n: i64,
        now: f64,
        last: &mut f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        const CONFIG_COOLDOWN_SEC: f64 = 5.0;
        let sid = py_str(&p.d["active_ship"]);
        let has = p.d["ships"][&sid]["configs"].get(n.to_string()).is_some();
        if !has {
            return Vec::new();
        }
        // in Astral only Config 1, while inside the run (a run left without ending it does not close the player's own ship)
        if n != 1 && truthy(&p.d["pve"]["astral"]["run"]["inside"]) {
            log(&format!("   Astral: Config {n} is closed"));
            let (nm, m) = items.legacy("0|S|CFG|1");
            return vec![(nm.to_string(), m)];
        }
        if now - *last < CONFIG_COOLDOWN_SEC {
            log("   config switch waiting");
            let (nm, m) = items.legacy("0|A|STM|config_change_failed_time");
            return vec![(nm.to_string(), m)];
        }
        *last = now;
        let cur = p.d["ships"][&sid]["active_config"].as_i64().unwrap_or(1);
        let shield = p.d["ship"].get("shield").and_then(num).unwrap_or(0.0) as i64;
        if let Some(ship) = p.d["ships"].get_mut(&sid).and_then(Value::as_object_mut) {
            let shields = ship
                .entry("shield_generators".to_string())
                .or_insert_with(|| json!({}));
            if let Some(o) = shields.as_object_mut() {
                o.insert(cur.to_string(), json!(shield));
            }
            ship.insert("active_config".into(), json!(n));
        }
        p.sync_equipment();
        p.mark_dirty();
        let later: Vec<Msg> =
            crate::stats::apply_stats(items, modules, skills, settings, p, rng, now, cal)
                .into_iter()
                .filter(|(nm, _)| {
                    !matches!(
                        nm.as_str(),
                        "AttributeShipSpeedUpdateCommand"
                            | "HitpointInfoCommand"
                            | "AttributeShieldUpdateCommand"
                            | "ShipExtensionsCommand"
                    )
                })
                .collect();
        let own = p.d["ships"][&sid]["shield_generators"]
            .get(n.to_string())
            .and_then(num)
            .unwrap_or(0.0) as i64;
        let cap = p.d["ship"].get("shieldMax").and_then(num).unwrap_or(0.0) as i64;
        let set = own.clamp(0, cap);
        p.d["ship"]["shield"] = json!(set);
        p.mark_dirty();
        let uid = p.user_id().unwrap_or(0);
        let ext =
            p.d.get("expansion_stage")
                .and_then(Value::as_i64)
                .unwrap_or(1);
        let stage = || {
            (
                "ShipExtensionsCommand".to_string(),
                json!({"userId": uid, "extensionStage": ext}),
            )
        };
        let g = &p.d["ship"];
        let mut msgs: Vec<Msg> = vec![
            ("RefreshSelectedUICategoryCommand".to_string(), json!({})),
            stage(),
            (
                "HitpointInfoCommand".to_string(),
                json!({
                    "hitpoints": g.get("hitPoints").and_then(num).unwrap_or(0.0) as i64,
                    "hitpointsMax": g.get("hitMax").and_then(num).unwrap_or(0.0) as i64,
                    "nanoHull": g.get("nanoHull").and_then(num).unwrap_or(0.0) as i64,
                    "nanoHullMax": g.get("maxNanoHull").and_then(num).unwrap_or(0.0) as i64,
                }),
            ),
            (
                "AttributeShieldUpdateCommand".to_string(),
                json!({"shieldNow": set, "shieldMax": cap}),
            ),
            skills.shield_cmd(p),
        ];
        let e = items.legacy(&format!("0|n|e|{uid}|0|0"));
        msgs.push((e.0.to_string(), e.1));
        msgs.push(stage());
        let hidden = if p.d.get("cpu_hidden").is_some_and(truthy) {
            1
        } else {
            0
        };
        let i = items.legacy(&format!("0|n|INV|{uid}|{hidden}"));
        msgs.push((i.0.to_string(), i.1));
        let c = items.legacy(&format!("0|S|CFG|{n}"));
        msgs.push((c.0.to_string(), c.1));
        let s = crate::stats::stats(items, modules, skills, settings, p, rng, None, now, cal);
        if let (Some(speed), Some(display)) = (s.speed, s.display) {
            msgs.push((
                "AttributeShipSpeedUpdateCommand".to_string(),
                json!({"newSpeed": speed, "displaySpeed": display}),
            ));
        }
        let eq: Vec<String> = p.d["equipment"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| v.as_array().is_some_and(|a| !a.is_empty()))
            .map(|(k, v)| format!("{} {}", k, v.as_array().map_or(0, Vec::len)))
            .collect();
        log(&format!("   config {n}: {}", eq.join(", ")));
        msgs.extend(later);
        msgs.extend(self.drone_msgs(items, p));
        // pet.refresh: an active P.E.T. resends gears and status; the P.E.T. does not fly in LibreOrbit yet
        msgs
    }

    /// `trim_slots`: lasers, generators and launchers fitted beyond their slots go back to the inventory -> their ids.
    pub fn trim_slots(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        sid: &str,
    ) -> Vec<i64> {
        let mut trimmed: Vec<i64> = Vec::new();
        let cids: Vec<String> = p.d["ships"][sid]["configs"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        for cid in cids {
            for slot in ["laser", "generators", "rocket"] {
                let cap = crate::stats::capacity(items, modules, p, slot, Some(sid), None, None);
                if let Some(a) = p
                    .config_mut(Some(&cid), Some(sid))
                    .get_mut(slot)
                    .and_then(Value::as_array_mut)
                    && a.len() as i64 > cap
                {
                    while a.len() as i64 > cap {
                        if let Some(i) = a.pop().and_then(|v| v.as_i64()) {
                            trimmed.push(i);
                        }
                    }
                }
            }
        }
        trimmed
    }

    /// `change_model`: the ship's appearance (design) from the hangar (`HangarShipChangeShipModelRequest`). Returns the
    /// messages and whether the ship must be reloaded (`active` and the look changed); reloading the client is not
    /// ported yet.
    #[allow(clippy::too_many_arguments)]
    pub fn change_model(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> (Vec<Msg>, bool) {
        let sid = py_str(f.get("shipId").unwrap_or(&Value::Null));
        let reply = |res: i64, err: Option<Value>| {
            (
                "HangarShipChangeShipModelCommand".to_string(),
                json!({"resultId": res, "errorMessage": err}),
            )
        };
        if p.d["ships"].get(&sid).is_none() {
            return (
                vec![reply(0, Some(self.stack_msg("dse_ship_not_exist")))],
                false,
            );
        }
        let loot = f["lootId"].as_str().unwrap_or("").to_string();
        let mut designs = vec![
            p.ship(Some(&sid))["lootId"]
                .as_str()
                .unwrap_or("")
                .to_string(),
        ];
        designs.extend(
            p.ship(Some(&sid))["designs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string),
        );
        if !designs.contains(&loot) {
            log(&format!(
                "   no design: {loot} ({})",
                p.ship(Some(&sid))["lootId"].as_str().unwrap_or("")
            ));
            return (
                vec![reply(0, Some(self.stack_msg("eqt_error_generic")))],
                false,
            );
        }
        let old = p.ship_look(Some(&sid));
        let ship_loot = p.ship(Some(&sid))["lootId"]
            .as_str()
            .unwrap_or("")
            .to_string();
        if let Some(ship) = p.d["ships"].get_mut(&sid).and_then(Value::as_object_mut) {
            ship.insert(
                "design".into(),
                if loot == ship_loot {
                    Value::Null
                } else {
                    json!(loot)
                },
            );
        }
        // the worn design's slots: the excess goes to the inventory
        let trimmed = self.trim_slots(items, modules, p, &sid);
        let active = sid == p.ship_id(None);
        if active {
            let look = p.ship_look(Some(&sid));
            p.d["ship"]["typeId"] = json!(look);
            p.sync_equipment();
        }
        p.mark_dirty();
        log(&format!(
            "   appearance: {old} -> {}",
            p.ship_look(Some(&sid))
        ));
        let mut msgs = vec![reply(1, None)];
        if !trimmed.is_empty() {
            if let Some(eq) = self.equipment_cmd(items, modules, p, Some(&sid)) {
                msgs.push(eq);
            }
            msgs.extend(self.item_updates(items, modules, p, rng, &trimmed));
        }
        if active {
            msgs.extend(crate::stats::apply_stats(
                items, modules, skills, settings, p, rng, now, cal,
            ));
        }
        let reload = active && old != p.ship_look(Some(&sid));
        (msgs, reload)
    }

    /// `clear_config`: every item of a config goes to the inventory (`HangarShipClearConfigRequest`).
    #[allow(clippy::too_many_arguments)]
    pub fn clear_config(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let sid = f["shipId"]
            .as_i64()
            .map(|s| s.to_string())
            .filter(|s| p.d["ships"].get(s).is_some())
            .unwrap_or_else(|| p.ship_id(None));
        let ship = p.ship(Some(&sid)).clone();
        let cid = f["configId"]
            .as_i64()
            .map(|c| c.to_string())
            .filter(|c| ship["configs"].get(c).is_some())
            .unwrap_or_else(|| py_str(&ship["active_config"]));
        let ids = p.ship_items(Some(&sid), Some(&cid));
        let n = ids.len();
        let mut msgs = vec![(
            "HangarShipClearConfigCommand".to_string(),
            json!({"resultId": 1, "errorMessage": Value::Null}),
        )];
        if !ids.is_empty() {
            let mf = json!({
                "items": ids.clone(),
                "source": "ship",
                "destination": "inventory",
                "hangarId": ship["hangarId"],
                "configId": cid,
            });
            let moved =
                self.move_items(items, modules, skills, settings, cal, p, rng, &mf, now, log);
            msgs.extend(
                moved
                    .into_iter()
                    .filter(|(n, _)| n != "HangarShipMoveItemsCommand"),
            );
        }
        log(&format!(
            "   hangar: {} config {cid} cleared ({n} items)",
            ship["lootId"].as_str().unwrap_or("")
        ));
        msgs
    }

    /// `save_config`: the ship's fitted equipment is recorded (`HangarShipSaveConfigRequest`).
    pub fn save_config(&self, p: &mut Profile, f: &Value, log: &dyn Fn(&str)) -> Vec<Msg> {
        let sid = f["shipId"]
            .as_i64()
            .map(|s| s.to_string())
            .filter(|s| p.d["ships"].get(s).is_some())
            .unwrap_or_else(|| p.ship_id(None));
        let pet = p.d.get("pet").is_some_and(truthy);
        if let Some(ship) = p.d["ships"]
            .as_object_mut()
            .and_then(|s| s.get_mut(&sid))
            .and_then(Value::as_object_mut)
        {
            let cfg = ship.get("configs").cloned().unwrap_or(json!({}));
            ship.insert("saved_config".into(), cfg);
            let dc = ship.get("drone_config").cloned().unwrap_or(json!({}));
            ship.insert("saved_drone_config".into(), dc);
            let dd = ship.get("drone_design").cloned().unwrap_or(json!({}));
            ship.insert("saved_drone_design".into(), dd);
            if pet {
                let pc = ship.get("pet_config").cloned().unwrap_or(json!({}));
                ship.insert("saved_pet_config".into(), pc);
            }
        }
        p.mark_dirty();
        log(&format!(
            "   hangar: {} config saved",
            p.ship(Some(&sid))["lootId"].as_str().unwrap_or("")
        ));
        vec![(
            "HangarShipSaveConfigCommand".to_string(),
            json!({
                "title": self.stack_msg("popup_save_success_title"),
                "description": self.stack_msg("popup_save_success_description"),
                "resultId": 1,
            }),
        )]
    }

    /// `load_config`: the recorded equipment is fitted again (`HangarShipLoadConfigRequest`); items that no longer
    /// exist or are fitted on another ship are skipped.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn load_config(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let sid = f["shipId"]
            .as_i64()
            .map(|s| s.to_string())
            .filter(|s| p.d["ships"].get(s).is_some())
            .unwrap_or_else(|| p.ship_id(None));
        let ship0 = p.ship(Some(&sid)).clone();
        let Some(saved) = ship0.get("saved_config").filter(|v| truthy(v)) else {
            return vec![(
                "HangarShipLoadConfigCommand".to_string(),
                json!({
                    "title": self.stack_msg("eqt_error_generic"),
                    "description": self.stack_msg("empty"),
                    "resultId": 0,
                }),
            )];
        };
        let pet_owned = p.d.get("pet").is_some_and(truthy);
        let s_drones = ship0.get("saved_drone_config").cloned();
        let s_designs = ship0.get("saved_drone_design").cloned();
        let s_pet = if pet_owned {
            ship0.get("saved_pet_config").cloned()
        } else {
            None
        };
        let hid = ship0["hangarId"].as_i64().unwrap_or(0);
        let busy = p.hangar_map();
        let es = p.d["items"].clone();
        let drones = p.d["drones"].clone();
        let mut ship = ship0.clone();
        let mut touched: Vec<i64> = Vec::new();
        let mut used: std::collections::HashMap<String, std::collections::HashSet<i64>> =
            std::collections::HashMap::new();
        let mut free = |i: i64, c: &str| {
            let ok = es.get(i.to_string()).is_some()
                && busy.get(&i).copied().unwrap_or(hid) == hid
                && !used.entry(c.to_string()).or_default().contains(&i);
            if ok {
                used.entry(c.to_string()).or_default().insert(i);
            }
            ok
        };
        // every touched item: what is fitted now and what the record holds
        if let Some(cfgs) = ship["configs"].as_object() {
            for cfg in cfgs.values() {
                for ids in cfg.as_object().into_iter().flatten().map(|(_, v)| v) {
                    touched.extend(
                        ids.as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_i64),
                    );
                }
            }
        }
        for cfg in saved.as_object().into_iter().flatten().map(|(_, v)| v) {
            for ids in cfg.as_object().into_iter().flatten().map(|(_, v)| v) {
                touched.extend(
                    ids.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_i64),
                );
            }
        }
        // the ship's slots are emptied first
        if let Some(cfgs) = ship["configs"].as_object_mut() {
            for cfg in cfgs.values_mut() {
                if let Some(o) = cfg.as_object_mut() {
                    for k in o.keys().cloned().collect::<Vec<_>>() {
                        o.insert(k, json!([]));
                    }
                }
            }
        }
        if s_drones.is_some() {
            for cfg in ship
                .get_mut("drone_config")
                .and_then(Value::as_object_mut)
                .into_iter()
                .flatten()
                .map(|(_, v)| v)
            {
                if let Some(o) = cfg.as_object_mut() {
                    for k in o.keys().cloned().collect::<Vec<_>>() {
                        o.insert(k, json!([]));
                    }
                }
            }
            if let Some(cfg) = ship.get("drone_design").and_then(Value::as_object) {
                for c in cfg.values() {
                    for per in c.as_object().into_iter().flatten().map(|(_, v)| v) {
                        touched.extend(
                            per.as_object()
                                .into_iter()
                                .flatten()
                                .filter_map(|(_, i)| i.as_i64()),
                        );
                    }
                }
            }
            ship["drone_design"] = json!({});
        }
        if s_pet.is_some() {
            for cfg in ship
                .get_mut("pet_config")
                .and_then(Value::as_object_mut)
                .into_iter()
                .flatten()
                .map(|(_, v)| v)
            {
                if let Some(o) = cfg.as_object_mut() {
                    for k in o.keys().cloned().collect::<Vec<_>>() {
                        o.insert(k, json!([]));
                    }
                }
            }
        }
        let mut missing = 0;
        // the ship's slots
        for (c, slots) in saved.as_object().into_iter().flatten() {
            let extras: Vec<String> = slots["extra"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| es.get(py_str(i)).and_then(Value::as_str))
                .map(str::to_string)
                .collect();
            if ship["configs"].get(c).is_none() {
                ship["configs"][c] = json!({});
            }
            for (s, ids) in slots.as_object().into_iter().flatten() {
                for i in ids
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64)
                {
                    let cur = Shop::group_of(Some(&ship["configs"][c][s]));
                    let type_taken = s == "upgrades" && modules.type_taken(p, i, &cur);
                    let cap = if s == "upgrades" {
                        modules.slots(ship["lootId"].as_str().unwrap_or(""))
                    } else {
                        crate::stats::capacity(
                            items,
                            modules,
                            p,
                            s,
                            Some(&sid),
                            None,
                            Some(&extras),
                        )
                    };
                    if type_taken || cur.len() as i64 >= cap || !free(i, c) {
                        missing += 1;
                    } else if let Some(a) = ship["configs"][c][s].as_array_mut() {
                        a.push(json!(i));
                    } else {
                        ship["configs"][c][s] = json!([i]);
                    }
                }
            }
        }
        // the drones' items
        for (c, per) in s_drones
            .as_ref()
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            for (d, ids) in per.as_object().into_iter().flatten() {
                let drone = drones
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|x| py_str(&x["uid"]) == *d);
                let cap = drone
                    .and_then(|x| {
                        items.e["drones"][x["lootId"].as_str().unwrap_or("")]["slot"].as_i64()
                    })
                    .unwrap_or(0);
                for i in ids
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64)
                {
                    let loot = es.get(i.to_string()).and_then(Value::as_str).unwrap_or("");
                    let fits = loot.starts_with("equipment_weapon_laser_")
                        || loot.starts_with("equipment_generator_shield_")
                        || items.client_items["items"][loot]
                            .get("equippable")
                            .is_some_and(|e| format!("{e:?}").contains("DRONE"));
                    let cur = ship["drone_config"][c][d].as_array().map_or(0, Vec::len) as i64;
                    if drone.is_none() || !fits || cur >= cap || !free(i, c) {
                        missing += 1;
                    } else {
                        if ship["drone_config"].get(c).is_none() {
                            ship["drone_config"][c] = json!({});
                        }
                        if ship["drone_config"][c][d].as_array().is_none() {
                            ship["drone_config"][c][d] = json!([]);
                        }
                        if let Some(a) = ship["drone_config"][c][d].as_array_mut() {
                            a.push(json!(i));
                        }
                    }
                }
            }
        }
        // the drones' designs
        for (c, cfg) in s_designs
            .as_ref()
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            for (d, per) in cfg.as_object().into_iter().flatten() {
                let exists = drones
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|x| py_str(&x["uid"]) == *d);
                for (k, i) in per.as_object().into_iter().flatten() {
                    let slot = match k.as_str() {
                        "design" => "design",
                        "appearance" => "visual",
                        _ => "",
                    };
                    let loot = es.get(py_str(i)).and_then(Value::as_str).unwrap_or("");
                    let ok = exists
                        && !slot.is_empty()
                        && items.e["drone_designs"][loot]["slot"].as_str() == Some(slot)
                        && free(i.as_i64().unwrap_or(0), c);
                    if ok {
                        let iid = i.as_i64().unwrap_or(0);
                        if ship["drone_design"].get(c).is_none() {
                            ship["drone_design"][c] = json!({});
                        }
                        if ship["drone_design"][c][d].as_object().is_none() {
                            ship["drone_design"][c][d] = json!({});
                        }
                        ship["drone_design"][c][d][k] = json!(iid);
                    } else if !slot.is_empty() {
                        missing += 1;
                    }
                }
            }
        }
        // the P.E.T.'s items
        for (c, slots) in s_pet
            .as_ref()
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            for (s, ids) in slots.as_object().into_iter().flatten() {
                for i in ids
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64)
                {
                    if free(i, c) {
                        if ship["pet_config"].get(c).is_none() {
                            ship["pet_config"][c] = json!({});
                        }
                        if ship["pet_config"][c][s].as_array().is_none() {
                            ship["pet_config"][c][s] = json!([]);
                        }
                        if let Some(a) = ship["pet_config"][c][s].as_array_mut() {
                            a.push(json!(i));
                        }
                    } else {
                        missing += 1;
                    }
                }
            }
        }
        p.d["ships"][&sid] = ship;
        p.mark_dirty();
        p.sync_equipment();
        log(&format!(
            "   hangar: {} config loaded ({missing} items not found)",
            p.ship(Some(&sid))["lootId"].as_str().unwrap_or("")
        ));
        let desc = if missing > 0 {
            self.reason("incomplete_load")
        } else {
            self.stack_msg("popup_load_success_description")
        };
        let mut msgs = vec![(
            "HangarShipLoadConfigCommand".to_string(),
            json!({
                "title": self.stack_msg("popup_load_success_title"),
                "description": desc,
                "resultId": 1,
            }),
        )];
        if let Some(eq) = self.equipment_cmd(items, modules, p, Some(&sid)) {
            msgs.push(eq);
        }
        msgs.extend(self.item_updates(items, modules, p, rng, &touched));
        if sid != p.ship_id(None) {
            return msgs;
        }
        msgs.extend(crate::stats::apply_stats(
            items, modules, skills, settings, p, rng, now, cal,
        ));
        if s_designs.is_some() {
            msgs.extend(self.drone_msgs(items, p));
        }
        msgs
    }

    /// `prize`: a quest, gate, mode, event or Dispatch reward, with the panel's multipliers (`source`: the panel's
    /// sub-setting).
    #[allow(clippy::too_many_arguments)]
    pub fn prize(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        menu: &Map<String, Value>,
        loot: &str,
        n: i64,
        source: &str,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        let key = match loot {
            "currency_uridium" => Some("uridium"),
            "currency_credits" => Some("credits"),
            "currency_experience" => Some("ep"),
            "currency_honour" => Some("honor"),
            _ => None,
        };
        let n = if let Some(k) = key {
            settings.amount(k, n, Some(source), rng)
        } else if (loot.starts_with("ammunition_")
            || loot.starts_with("resource_")
            || loot.starts_with("tech_"))
            && !PASS_ITEMS.contains(&loot)
        {
            settings.amount("mode_reward", n, Some(source), rng)
        } else {
            n
        };
        if n <= 0 {
            return Some(Vec::new());
        }
        self.reward(
            items, modules, skills, settings, cal, p, rng, menu, loot, n, 1, now, log,
        )
    }

    /// `reward`: `reward_inner` plus the Restabilize list when an Unstable Shard or an OptiGrad Chip arrived (the tab
    /// takes its counters and its list from this command; the particle balls/breakers' path is not ported).
    #[allow(clippy::too_many_arguments)]
    pub fn reward(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        menu: &Map<String, Value>,
        loot: &str,
        n: i64,
        level: i64,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        let msgs = self.reward_inner(
            items, modules, skills, settings, cal, p, rng, menu, loot, n, level, now, log,
        );
        if loot == crate::ship_module::SHARD
            || loot == crate::ship_module::CHIP
            || self.particle.restabilizable(loot)
        {
            let mut out = msgs.unwrap_or_default();
            let (name, f) = modules.list_cmd(items, settings, &self.particle, p, rng);
            out.push((name, f));
            return Some(out);
        }
        msgs
    }

    /// `_reward`: what a reward gives (quest, Assembly result, box): ammo, equipment (fitted when a slot is free), ship,
    /// design, ore, booster, drone, formation, resource or money. `None`: the grant path is not ported yet (P.E.T.,
    /// season reserves, passes, technologies, gates); the caller answers nothing.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn reward_inner(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        menu: &Map<String, Value>,
        loot: &str,
        n: i64,
        level: i64,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        ranks::note(p, "received_item", loot, n, Some(now));
        let pet_loot = items.e["pet"]["loot"].as_str().unwrap_or("");
        if loot == pet_loot {
            // the P.E.T. icon on the bar (`UILayoutCommand`) comes with the next interface bundle
            if !crate::pet::grant(items, p, "") {
                return Some(Vec::new());
            }
            log(&format!("   new P.E.T.: {loot}"));
            let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|1"));
            return Some(vec![
                ("PetPurchasedCommand".to_string(), json!({})),
                crate::pet::init_msg(p),
                (name.to_string(), line),
            ]);
        }
        if PASS_ITEMS.contains(&loot) || loot == "resource_wordpuzzle-letter" {
            return None;
        }
        if let Some(msgs) = self.reward_counter(items, p, menu, loot, n, now) {
            return Some(msgs);
        }
        if crate::particle::is_item(loot) {
            // `new_systems.reward` -> `particle`: a new instance with its attributes, the item and its hangar row
            let mut msgs: Vec<Msg> = Vec::new();
            let count = n.max(0);
            for _ in 0..count {
                let iid = self.particle.create(p, loot, rng, 0);
                let hangar = p.hangar_map().get(&iid).copied().unwrap_or(0);
                msgs.push(self.inv_item(p, iid, loot, 1, hangar, None));
                msgs.push(Self::pack(vec![
                    self.hangar_item(items, modules, p, rng, iid, loot, 1, hangar, None),
                ]));
            }
            if self.particle.d["drives"].get(loot).is_some()
                || self.particle.d["lenses"].get(loot).is_some()
            {
                let (name, f) = self.particle.lock_list_cmd(p, rng);
                msgs.push((name, f));
            } else {
                let (name, f) = modules.list_cmd(items, settings, &self.particle, p, rng);
                msgs.push((name, f));
            }
            let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|{n}"));
            msgs.push((name.to_string(), line));
            return Some(msgs);
        }
        if loot.starts_with("captain_") {
            // new_systems.reward -> N.O.V.A. hire (a section, or Neo/Eos for the generic captain)
            return Some(self.nova.hire(self, items, p, rng, loot, n, now, log));
        }
        if loot.starts_with(crate::qfc::PREFIX) {
            // new_systems.reward -> qfc.grant: the core, its hangar row, the log line and the Hyperforge list
            if let Some(msgs) = self.qfc.grant(self, items, modules, p, rng, loot, n, log) {
                return Some(msgs);
            }
        }
        if loot == crate::chromin::LOOT {
            // chromin.py: up to the cap into storage; the excess into credits while the event runs
            let cal = cal?;
            return Some(
                self.chromin
                    .gain(self, items, modules, cal, p, rng, now, n, log),
            );
        }
        let mut msgs: Vec<Msg> = Vec::new();
        let currency = match loot {
            "currency_uridium" => Some(("uridium", "URI")),
            "currency_credits" => Some(("credits", "CRE")),
            "currency_honour" => Some(("honourPoints", "HON")),
            _ => None,
        };
        if let Some((field, kind)) = currency {
            let have = p.d["pilot"].get(field).and_then(num).unwrap_or(0.0);
            p.d["pilot"][field] = json!((have + n as f64) as i64);
            if field == "uridium" {
                // `bank.accrue`: earned uridium is mirrored into the bank (up to its maximum)
                let cur = p.d.get("bank").and_then(num).unwrap_or(0.0) as i64;
                p.d["bank"] = json!(self.bank_max.min(cur + n));
            }
            p.mark_dirty();
            msgs.extend(self.money_msgs(items, p));
            let total = p.d["pilot"].get(field).and_then(num).unwrap_or(0.0) as i64;
            let (name, line) = items.legacy(&format!("0|LM|ST|{kind}|{n}|{total}"));
            msgs.push((name.to_string(), line));
            return Some(msgs);
        }
        if loot.starts_with("ammunition_") {
            let total = p.add_ammo(loot, n as f64).round() as i64;
            let iid = self.item_id(p, loot);
            if let Some(st) = ammo_menu_status(items, p, menu, loot) {
                msgs.push(("MenuItemStatusCommand".to_string(), Value::Object(st)));
            }
            msgs.push(self.inv_item(p, iid, loot, total, 0, None));
            msgs.push(Shop::pack(vec![
                self.hangar_item(items, modules, p, rng, iid, loot, total, 0, None),
            ]));
            let (name, line) = loot_line(items, loot, n);
            msgs.push((name.to_string(), line));
            return Some(msgs);
        }
        if let Some(slot) = slot_of(loot) {
            let auto = p.d.get("auto_equip").is_none_or(truthy);
            let mut equipped = false;
            for _ in 0..n {
                let iid = p.new_item(loot, level);
                msgs.push(self.inv_item(p, iid, loot, 1, 0, None));
                msgs.push(Shop::pack(vec![
                    self.hangar_item(items, modules, p, rng, iid, loot, 1, 0, None),
                ]));
                let room = self.free_slots(items, modules, p, slot, None, None);
                if auto
                    && room > 0
                    && !Shop::pet_only(items, loot)
                    && self.fits(items, modules, p, rng, slot, iid, loot, &[])
                {
                    p.config_mut(None, None)
                        .entry(slot.to_string())
                        .or_insert_with(|| json!([]))
                        .as_array_mut()
                        .expect("slot")
                        .push(json!(iid));
                    p.sync_equipment();
                    p.mark_dirty();
                    let hangar = self.hangar_id(p);
                    msgs.push(self.inv_item(p, iid, loot, 1, hangar, None));
                    equipped = true;
                }
            }
            if equipped {
                if let Some(eq) = self.equipment_cmd(items, modules, p, None) {
                    msgs.push(eq);
                }
                msgs.extend(crate::stats::apply_stats(
                    items, modules, skills, settings, p, rng, now, cal,
                ));
            }
            let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|{n}"));
            msgs.push((name.to_string(), line));
            return Some(msgs);
        }
        if items.e["ships"].get(loot).is_some() {
            let owned = p.d["ships"]
                .as_object()
                .into_iter()
                .flatten()
                .any(|(_, s)| s["lootId"].as_str() == Some(loot));
            if !owned {
                let sid = p.add_ship(loot);
                let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|1"));
                msgs.push((name.to_string(), line));
                msgs.extend(self.pending_designs(items, p, loot, log));
                msgs.extend(self.ship_count_msgs(items, p, &[loot.to_string()]));
                let hangar = p.d["ships"][sid.to_string()]["hangarId"].clone();
                log(&format!(
                    "   new ship: {loot} (shipId {sid}, hangarId {hangar})"
                ));
            }
            return Some(msgs);
        }
        if design_base(loot).is_some() && self.grant_design(p, loot, log) {
            msgs.push((
                "ShipDesignAddedCommand".to_string(),
                json!({"lootId": loot}),
            ));
            let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|1"));
            msgs.push((name.to_string(), line));
            return Some(msgs);
        }
        if items.ores.contains_key(loot) {
            let t = items.ores[loot];
            let totals = p.add_ores(&[(t, n)], settings);
            msgs.push((
                "AttributeOreCountUpdateCommand".to_string(),
                json!({"oreCountList": totals}),
            ));
            msgs.push(self.ore_pack(items, modules, p, rng, &[t]));
            msgs.push((
                "LMCollectResourcesCommand".to_string(),
                json!({
                    "priorityMode": {"_": "LogMessengerPriorityModule", "priorityModeValue": 0},
                    "contentList": [{
                        "_": "OreCountModule",
                        "oreType": {"_": "OreTypeModule", "typeValue": t},
                        "count": n,
                    }],
                }),
            ));
            return Some(msgs);
        }
        if loose_item(items, loot) {
            for _ in 0..n {
                let iid = p.new_item(loot, level);
                msgs.push(self.inv_item(p, iid, loot, 1, 0, None));
                msgs.push(Shop::pack(vec![
                    self.hangar_item(items, modules, p, rng, iid, loot, 1, 0, None),
                ]));
            }
            let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|{n}"));
            msgs.push((name.to_string(), line));
            return Some(msgs);
        }
        if booster::is_booster(items, loot) {
            booster::add(
                items,
                p,
                settings,
                loot,
                // a reward's count is in hours
                booster::Gain::Shop {
                    n,
                    hours: Some(1.0),
                },
                now,
            );
            msgs.push((
                "AttributeBoosterUpdateCommand".to_string(),
                booster::update_cmd(items, p, settings, &[], now),
            ));
            let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|{n}"));
            msgs.push((name.to_string(), line));
            msgs.extend(crate::stats::apply_stats(
                items, modules, skills, settings, p, rng, now, cal,
            ));
            return Some(msgs);
        }
        if items.e["drones"].get(loot).is_some() {
            for _ in 0..n {
                if !self.drone_room(items, p, loot) {
                    break;
                }
                let did = p.add_drone(loot);
                let x = p.drone(did).cloned().unwrap_or(Value::Null);
                msgs.push(self.drone_item(p, &x));
            }
            let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|{n}"));
            msgs.push((name.to_string(), line));
            msgs.extend(self.drone_msgs(items, p));
            msgs.extend(self.formation_status_msgs(items, p, menu));
            return Some(msgs);
        }
        if items.e["formations"].get(loot).is_some() {
            if !p.d["formations"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(loot)))
            {
                p.d["formations"]
                    .as_array_mut()
                    .expect("formations")
                    .push(json!(loot));
                p.mark_dirty();
            }
            if let Some(st) = formation_menu_status(items, p, menu, loot) {
                msgs.push(("MenuItemStatusCommand".to_string(), Value::Object(st)));
            }
            let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|1"));
            msgs.push((name.to_string(), line));
            return Some(msgs);
        }
        {
            // the store: a resource keeps its counter, anything else waits there (OpenOrbit's last branch)
            let total = ranks::add_resource(items, p, loot, n);
            // a yet-unowned ship design waits in the store: the fork only sends its log line
            if !crate::upgrades::no_traits(items).contains(loot) && design_base(loot).is_none() {
                let iid = self.item_id(p, loot);
                msgs.push(self.inv_item(p, iid, loot, total, 0, None));
                msgs.push(Shop::pack(vec![
                    self.hangar_item(items, modules, p, rng, iid, loot, total, 0, None),
                ]));
            }
            let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|{n}"));
            msgs.push((name.to_string(), line));
            if let Some(Some(code)) = self.loot_keys.get(loot) {
                let (name, line) = items.legacy(&format!("0|A|{code}|{total}"));
                msgs.push((name.to_string(), line));
            }
            if !loot.starts_with("resource_")
                && !loot.starts_with("module_")
                && design_base(loot).is_none()
            {
                log(&format!(
                    "   WARNING: reward not recognized, will not show in the inventory: {loot} x{n} (kept in the store, total {total})"
                ));
            } else {
                log(&format!(
                    "   reward in the store: {loot} x{n} (total {total})"
                ));
            }
            Some(msgs)
        }
    }

    /// `_reward`'s counters kept outside the inventory: Premium time, experience, the Shop Discount's days, technologies, gate energy,
    /// repair vouchers, P.E.T. fuel and log discs. `None`: another kind of reward.
    #[allow(clippy::too_many_arguments)]
    fn reward_counter(
        &self,
        items: &ItemData,
        p: &mut Profile,
        menu: &Map<String, Value>,
        loot: &str,
        n: i64,
        now: f64,
    ) -> Option<Vec<Msg>> {
        let line = |text: String| {
            let (name, f) = items.legacy(&text);
            (name.to_string(), f)
        };
        let lot = |n: i64| line(format!("0|LM|ST|LOT|{loot}|{n}"));
        let gates = |p: &mut Profile, key: &str| {
            let have = p.d["gates"].get(key).and_then(num).unwrap_or(0.0) as i64;
            if !p.d["gates"].is_object() {
                p.d["gates"] = json!({"energy": 0, "multiplier": 0, "spin": 1, "log_disk": 0, "voucher": 0, "gates": {}});
            }
            p.d["gates"][key] = json!(have + n);
        };
        // one text for a single piece, another with the count
        let gathered = |one: &str, many: &str| {
            line(if n == 1 {
                format!("0|A|STM|{one}")
            } else {
                format!("0|A|STM|{many}|%COUNT%|{n}")
            })
        };
        let day = items.e["shop_discount"]["day"].get(loot).and_then(num);
        let out = if loot.starts_with("resource_premium-")
            && items.client_items["items"][loot]["type"].as_str() == Some("PREMIUM")
        {
            // Premium is always on here: only the record
            p.d["pilot"]["premium"] = json!(true);
            vec![lot(n)]
        } else if loot == "currency_experience" {
            let ep = p.d["pilot"].get("ep").and_then(num).unwrap_or(0.0) as i64 + n;
            let old = p.d["pilot"].get("level").and_then(num).unwrap_or(1.0) as i64;
            let level = self
                .levels
                .iter()
                .filter(|(_, need)| *need <= ep)
                .map(|(l, _)| *l)
                .max()
                .unwrap_or(1)
                .max(old);
            p.d["pilot"]["ep"] = json!(ep);
            p.d["pilot"]["level"] = json!(level);
            vec![line(format!("0|LM|ST|EP|{n}|{ep}|{level}"))]
        } else if let Some(days) = day {
            // the discount's duration is added (the gauge comes at the next login)
            let end = p.d.get("shop_discount").and_then(num).unwrap_or(0.0);
            p.d["shop_discount"] = json!(end.max(now) + days * 86400.0 * n as f64);
            vec![lot(n)]
        } else if loot.starts_with("tech_") {
            let have = p.d["technology"].get(loot).and_then(num).unwrap_or(0.0) as i64;
            if !p.d["technology"].is_object() {
                p.d["technology"] = json!({});
            }
            p.d["technology"][loot] = json!(have + n);
            let st = menu
                .get(loot)
                .and_then(Value::as_object)
                .cloned()
                .and_then(|st| crate::technology::menu_status(items, p, loot, st, now));
            st.map(|st| ("MenuItemStatusCommand".to_string(), Value::Object(st)))
                .into_iter()
                .chain([lot(n)])
                .collect()
        } else if loot == "resource_extra-energy" {
            gates(p, "energy");
            vec![gathered(
                "log_msg_gather_extra-energy_s_collected",
                "log_msg_gather_extra-energy_p_collected",
            )]
        } else if loot == "resource_repairvoucher" {
            gates(p, "voucher");
            vec![gathered(
                "log_msg_gather_repair-voucher_s",
                "log_msg_gather_repair-voucher_p",
            )]
        } else if loot == "resource_logfile" {
            gates(p, "log_disk");
            vec![lot(n)]
        } else if loot == PET_FUEL && crate::pet::owned(p) {
            let before = crate::pet::fuel(p);
            let max = crate::pet::max_fuel(items);
            let add = (max - before).min(n as f64).max(0.0);
            p.d["pet"]["fuel"] = json!((before + add) as i64);
            let mut out = Vec::new();
            if add > 0.0 {
                out.push(lot(add as i64));
                out.push(crate::pet::fuel_msg(items, p));
                if before <= 0.0 {
                    // the window still said "no fuel": launch possible again
                    out.push(crate::pet::init_msg(p));
                }
            }
            if add < n as f64 {
                out.push(("PetFuelCargoFullMessage".to_string(), json!({})));
            }
            out
        } else {
            return None;
        };
        p.mark_dirty();
        Some(out)
    }

    /// `package_fit`: what can be given now of a package's contents, and what is skipped: owned ships, P.E.T., formations and designs, drones
    /// over the room -> (given, [(lootId, count, error key)]).
    fn package_fit(
        &self,
        items: &ItemData,
        p: &Profile,
        grants: Vec<(String, i64)>,
    ) -> (Vec<(String, i64)>, Vec<Skipped>) {
        let ships = || {
            p.d["ships"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, s)| s)
        };
        let has = |v: &Value, l: &str| {
            v.as_array()
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(l)))
        };
        let pet_loot = items.e["pet"]["loot"].as_str().unwrap_or("");
        let (mut fit, mut skipped) = (Vec::new(), Vec::new());
        let mut taken = 0; // Flax and Iris share the room
        for (g, n) in grants {
            let design = design_base(&g).is_some();
            let skip = if g.starts_with("ship_")
                && !design
                && ships().any(|s| s["lootId"].as_str() == Some(&g))
            {
                Some("items_shop_error_ship_contains_ship")
            } else if g == pet_loot && crate::pet::owned(p) {
                Some("eqt_error_generic")
            } else if items.e["formations"].get(&g).is_some()
                && (g == "drone_formation_default" || has(&p.d["formations"], &g))
            {
                Some("items_drone_formation_already_in_use")
            } else if design && ships().any(|s| has(&s["designs"], &g)) {
                Some("items_design_already_in_use")
            } else {
                None
            };
            if let Some(key) = skip {
                skipped.push((g, 1, key));
            } else if let Some(d) = items.e["drones"].get(&g) {
                let shared = !d.get("single").is_some_and(truthy);
                let room = self.drone_slots(items, p, &g) - if shared { taken } else { 0 };
                let k = n.min(room).max(0);
                if shared {
                    taken += k;
                }
                if k > 0 {
                    fit.push((g.clone(), k));
                }
                if k < n {
                    skipped.push((g, n - k, "drone_have_max"));
                }
            } else {
                fit.push((g, n));
            }
        }
        (fit, skipped)
    }

    /// `skipped_msg`: what a package could not give, on the screen.
    fn skipped_msg(items: &ItemData, skipped: &[Skipped]) -> Msg {
        let list: Vec<String> = skipped
            .iter()
            .map(|(g, n, _)| {
                let name = if items.e["pet"]["loot"].as_str() == Some(g) {
                    "P.E.T.".to_string()
                } else {
                    ranks::title(g.rsplit('_').next().unwrap_or(g))
                };
                if *n > 1 { format!("{n}x {name}") } else { name }
            })
            .collect();
        Self::screen(&format!("Already owned, not given: {}", list.join(", ")))
    }

    /// `pass_owned`: a pass or a time-limited pack active on this save leaves the shop until its period ends.
    fn pass_owned(&self, p: &Profile, cal: &EventCalendar, loot: &str, now: f64) -> bool {
        let on =
            |record: &str, key: &str| p.d.get(record).and_then(|r| r.get(key)).is_some_and(truthy);
        match loot {
            "resource_monthly-deluxe" => {
                let day = p.d["monthly_deluxe"]["start"]
                    .as_str()
                    .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
                    .zip(lo_core::pytime::localtime(now as i64))
                    .map(|(start, t)| (t.at.date() - start).num_days());
                day.is_some_and(|d| (0..DELUXE_DAYS).contains(&d))
            }
            "resource_recall-pass-vip-badge" => on("return_pass", "vip"),
            "resource_battle-pass" => {
                // bought for the pass that runs now
                let event = p.d["battle_pass"]["period"]
                    .as_str()
                    .and_then(|k| k.rsplit_once('-'));
                on("battle_pass", "purchased") && event.is_some_and(|(k, _)| cal.is_active(k, now))
            }
            "resource_gold-pass" => on("season", "gold"),
            "resource_ext-gold-pass" => on("season", "ext"),
            _ => PASS_BADGES.contains(&loot) && p.resource(loot) > 0.0,
        }
    }

    /// `pass_package_owned`: a package holding passes whose passes are all active.
    fn pass_package_owned(
        &self,
        items: &ItemData,
        p: &Profile,
        cal: &EventCalendar,
        loot: &str,
        now: f64,
    ) -> bool {
        const OTHERS: [&str; 5] = [
            "resource_battle-pass",
            "resource_gold-pass",
            "resource_ext-gold-pass",
            "resource_monthly-deluxe",
            "resource_recall-pass-vip-badge",
        ];
        if !loot.starts_with("package_") && !loot.starts_with("deal_") {
            return self.pass_owned(p, cal, loot, now);
        }
        let passes: Vec<String> = self
            .contents(items, p, loot, 1)
            .unwrap_or_default()
            .into_iter()
            .map(|(g, _)| g)
            .filter(|g| OTHERS.contains(&g.as_str()) || PASS_BADGES.contains(&g.as_str()))
            .collect();
        !passes.is_empty() && passes.iter().all(|g| self.pass_owned(p, cal, g, now))
    }

    /// `lab_cmd`: the lab's loaded ores (`LabUpdateItemCommand`).
    pub fn lab_cmd(&self, p: &Profile) -> Msg {
        (
            "LabUpdateItemCommand".to_string(),
            json!({"itemsUpdatedInfo": crate::templates::lab_items(p)}),
        )
    }

    /// `refine`: the raw materials of a recipe are spent, the product added (`LabRefinementRequest`).
    #[allow(clippy::too_many_arguments)]
    pub fn refine(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let t = f["toProduce"]["oreType"]["typeValue"].as_i64().unwrap_or(0);
        let n = f["toProduce"]["count"].as_i64().unwrap_or(0);
        let lab = &items.e["lab"];
        let Some(recipe) = lab["recipes"][t.to_string()].as_object() else {
            return Vec::new();
        };
        if n <= 0 {
            return Vec::new();
        }
        let need: Vec<(i64, i64)> = recipe
            .iter()
            .filter_map(|(k, v)| Some((k.parse::<i64>().ok()?, v.as_i64()? * n)))
            .collect();
        let short: Vec<i64> = need
            .iter()
            .filter(|(k, v)| p.ore_count(*k) < *v as f64)
            .map(|(k, _)| *k)
            .collect();
        if !short.is_empty() {
            log(&format!(
                "   refining failed: {} x{n} (missing {})",
                ore_name(items, t),
                short
                    .iter()
                    .map(|k| ore_name(items, *k))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            return vec![(
                "AttributeOreCountUpdateCommand".to_string(),
                json!({"oreCountList": p.d["ores"]}),
            )];
        }
        let neg: Vec<(i64, i64)> = need.iter().map(|(k, v)| (*k, -*v)).collect();
        let _ = p.add_ores(&neg, settings);
        let totals = p.add_ores(&[(t, n)], settings);
        log(&format!(
            "   rafine: {} x{n} ({})",
            ore_name(items, t),
            need.iter()
                .map(|(k, v)| format!("{} {v}", ore_name(items, *k)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        let mut types: Vec<i64> = need.iter().map(|(k, _)| *k).collect();
        types.sort_unstable();
        types.push(t);
        let mut msgs = vec![(
            "AttributeOreCountUpdateCommand".to_string(),
            json!({"oreCountList": totals}),
        )];
        msgs.push(self.ore_pack(items, modules, p, rng, &types));
        msgs
    }

    /// `upgrade`: ore loaded into a part (`LabUpdateItemRequest`); the same ore adds, another replaces.
    #[allow(clippy::too_many_arguments)]
    pub fn upgrade(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let part = f["itemToUpdate"]["itemValue"].as_i64().unwrap_or(0);
        let t = f["updateWith"]["oreType"]["typeValue"]
            .as_i64()
            .unwrap_or(0);
        let mut n = f["updateWith"]["count"].as_i64().unwrap_or(0);
        let lab = &items.e["lab"];
        let unit = lab["unit"][part.to_string()].as_i64().unwrap_or(0);
        if lab["bonuses"][part.to_string()]
            .get(t.to_string())
            .is_none()
            || n <= 0
            || p.ore_count(t) < n as f64
        {
            log(&format!(
                "   upgrade failed: part {part}, ore {t} x{n} (have {})",
                p.ore_count(t) as i64
            ));
            return vec![self.lab_cmd(p)];
        }
        let old = p.d["upgrades"].get(part.to_string()).cloned();
        let have = old
            .as_ref()
            .and_then(|v| v.as_array())
            .filter(|a| a.first().and_then(Value::as_i64) == Some(t))
            .and_then(|a| a.get(1))
            .and_then(num)
            .unwrap_or(0.0) as i64;
        let max = lab["maximum"].as_i64().unwrap_or(0);
        n = n.min((max - have).max(0) / unit.max(1));
        if n <= 0 {
            log(&format!("   upgrade failed: part {part} is full ({have})"));
            return vec![self.lab_cmd(p)];
        }
        let totals = p.add_ores(&[(t, -n)], settings);
        let total = have + n * unit;
        if p.d.get("upgrades").and_then(Value::as_object).is_none() {
            p.d["upgrades"] = json!({});
        }
        p.d["upgrades"][part.to_string()] = json!([t, total]);
        if have == 0 {
            if p.d.get("lab_clock").and_then(Value::as_object).is_none() {
                p.d["lab_clock"] = json!({});
            }
            p.d["lab_clock"][part.to_string()] = json!(now);
        }
        p.mark_dirty();
        let key = match part {
            1 => "lab_upgrade_laser",
            2 => "lab_upgrade_rocket",
            3 => "lab_upgrade_speed",
            _ => "lab_upgrade_shield",
        };
        log(&format!(
            "   upgrade: part {part} <- {} x{n} (total {total})",
            ore_name(items, t)
        ));
        let mut msgs = vec![
            (
                "AttributeOreCountUpdateCommand".to_string(),
                json!({"oreCountList": totals}),
            ),
            self.ore_pack(items, modules, p, rng, &[t]),
            self.lab_cmd(p),
        ];
        msgs.extend(crate::stats::apply_stats(
            items, modules, skills, settings, p, rng, now, cal,
        ));
        let (name, line) = items.legacy(&format!("0|A|STM|{key}"));
        msgs.push((name.to_string(), line));
        msgs
    }

    /// `item_updates`: the item updates of a set of items (their hangar changed).
    pub fn item_updates(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        rng: &mut Random,
        ids: &[i64],
    ) -> Vec<Msg> {
        let es = p.d["items"].clone();
        let hm = p.hangar_map();
        let mut sorted: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|i| es.get(i.to_string()).is_some())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        sorted.dedup();
        let mut msgs: Vec<Msg> = Vec::new();
        let mut pack_items: Vec<Value> = Vec::new();
        for i in sorted {
            let Some(loot) = es
                .get(i.to_string())
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                continue;
            };
            let hangar = hm.get(&i).copied().unwrap_or(0);
            msgs.push(self.inv_item(p, i, &loot, 1, hangar, None));
            pack_items.push(self.hangar_item(items, modules, p, rng, i, &loot, 1, hangar, None));
        }
        for chunk in pack_items.chunks(255) {
            msgs.push(Shop::pack(chunk.to_vec()));
        }
        msgs
    }

    /// `sell_drone`: a drone from the hangar (`HangarShipSellDroneRequest`); its items and design return to the inventory.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn sell_drone(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        rng: &mut Random,
        menu: &Map<String, Value>,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let uid = f["droneId"].as_i64().unwrap_or(0);
        let Some(drone) = p.drone(uid).cloned() else {
            return vec![(
                "HangarShipSellDroneCommand".to_string(),
                json!({
                    "resultId": 0,
                    "errorMessage": self.stack_msg("eqt_error_generic"),
                    "drones": self.drone_views(items, p),
                }),
            )];
        };
        let loot = drone["lootId"].as_str().unwrap_or("").to_string();
        let info = &items.e["drones"][&loot];
        if info.get("single").is_some_and(truthy) {
            return vec![(
                "HangarShipSellDroneCommand".to_string(),
                json!({
                    "resultId": 0,
                    "errorMessage": self.stack_msg("eqt_error_generic"),
                    "drones": self.drone_views(items, p),
                }),
            )];
        }
        if crate::upgrades::busy(p, uid, true) {
            return vec![(
                "HangarShipSellDroneCommand".to_string(),
                json!({
                    "resultId": 0,
                    "errorMessage": self.reason("upgrading"),
                    "drones": self.drone_views(items, p),
                }),
            )];
        }
        let same = p.d["drones"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|y| y["lootId"].as_str() == Some(loot.as_str()))
            .count();
        let prices = info["prices"].as_array().cloned().unwrap_or_default();
        let idx = same.min(prices.len()).saturating_sub(1);
        let ratio = items.e["sale_ratio"].as_f64().unwrap_or(0.5);
        let mut cur = info["currency"].as_str().unwrap_or("credits").to_string();
        let mut amount = (prices.get(idx).and_then(num).unwrap_or(0.0) * ratio) as i64;
        if let Some(selling) = items.client_items["items"][&loot]["selling"]
            .as_f64()
            .filter(|v| *v > 0.0)
        {
            cur = "credits".into();
            amount = selling as i64;
        }
        let mut freed: Vec<i64> = Vec::new();
        // in every ship the drone's items and designs go to the inventory
        let keys: Vec<String> = p.d["ships"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        for sid in keys {
            let cids: Vec<String> = p.d["ships"][&sid]
                .get("drone_config")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(k, _)| k.clone())
                .collect();
            for cid in cids {
                if let Some(v) =
                    p.d.get_mut("ships")
                        .and_then(|s| s.get_mut(&sid))
                        .and_then(|s| s.get_mut("drone_config"))
                        .and_then(|c| c.get_mut(&cid))
                        .and_then(Value::as_object_mut)
                        .and_then(|m| m.shift_remove(&uid.to_string()))
                {
                    freed.extend(v.as_array().into_iter().flatten().filter_map(Value::as_i64));
                }
            }
            let dcids: Vec<String> = p.d["ships"][&sid]
                .get("drone_design")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(k, _)| k.clone())
                .collect();
            for cid in dcids {
                if let Some(v) =
                    p.d.get_mut("ships")
                        .and_then(|s| s.get_mut(&sid))
                        .and_then(|s| s.get_mut("drone_design"))
                        .and_then(|c| c.get_mut(&cid))
                        .and_then(Value::as_object_mut)
                        .and_then(|m| m.shift_remove(&uid.to_string()))
                {
                    freed.extend(
                        v.as_object()
                            .into_iter()
                            .flatten()
                            .filter_map(|(_, i)| i.as_i64()),
                    );
                }
            }
        }
        if let Some(a) = p.d["drones"].as_array_mut()
            && let Some(pos) = a.iter().position(|x| x["uid"].as_i64() == Some(uid))
        {
            a.remove(pos);
        }
        let have = p.d["pilot"].get(&cur).and_then(num).unwrap_or(0.0);
        p.d["pilot"][&cur] = json!((have + amount as f64) as i64);
        p.sync_equipment();
        p.mark_dirty();
        ranks::money(p, &cur, amount, "sell_drone", &loot, 1, Some(now));
        log(&format!(
            "   drone sold: {loot} (id {uid}) = {amount} {cur}"
        ));
        let mut msgs = self.money_msgs(items, p);
        msgs.push((
            "InventoryItemRemovedCommand".to_string(),
            json!({"itemId": uid}),
        ));
        msgs.push((
            "HangarShipSellDroneCommand".to_string(),
            json!({
                "resultId": 1,
                "errorMessage": Value::Null,
                "drones": self.drone_views(items, p),
            }),
        ));
        msgs.extend(self.formation_status_msgs(items, p, menu));
        msgs.extend(self.drone_msgs(items, p));
        if let Some(eq) = self.equipment_cmd(items, modules, p, None) {
            msgs.push(eq);
        }
        msgs.extend(self.item_updates(items, modules, p, rng, &freed));
        msgs.extend(crate::stats::apply_stats(
            items, modules, skills, settings, p, rng, now, cal,
        ));
        msgs
    }

    /// `sell`: items or ammo from the inventory (`HangarShipSellItemRequest`); all of them or none.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn sell(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        settings: &Settings,
        p: &mut Profile,
        menu: &Map<String, Value>,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let equipped = p.equipped_ids();
        let (_, rented) = on_loan(p);
        let ammo_ids: HashMap<i64, String> = p.d["ammunition"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(l, _)| (self.item_id(p, l), l.clone()))
            .collect();
        let mut plan: Vec<(i64, String, i64, (String, i64))> = Vec::new();
        for pk in f["itemList"].as_array().into_iter().flatten() {
            let iid = pk["itemId"].as_i64().unwrap_or(0);
            let mut q = pk["quantity"].as_i64().unwrap_or(1).max(1);
            if plan.iter().any(|x| x.0 == iid) {
                return self.refuse_sale(None);
            }
            let loot = match p.d["items"]
                .get(iid.to_string())
                .and_then(Value::as_str)
                .map(str::to_string)
            {
                Some(l) => {
                    if equipped.contains(&iid) {
                        log(&format!("   no sale: {l} is fitted"));
                        return self.refuse_sale(Some("equipped_sale"));
                    }
                    if rented.contains(&iid) {
                        log(&format!("   no sale: {l} is rented"));
                        return self.refuse_sale(Some("rented_sale"));
                    }
                    if crate::upgrades::busy(p, iid, false) {
                        log(&format!("   no sale: {l} is being upgraded"));
                        return self.refuse_sale(Some("upgrading"));
                    }
                    if l.starts_with("equipment_core_") {
                        log(&format!("   no sale: {l} (QFC)"));
                        return self.refuse_sale(Some("qfc_sale"));
                    }
                    q = 1;
                    l
                }
                None => match ammo_ids.get(&iid) {
                    Some(l) => {
                        q = q.min(p.ammo(l) as i64);
                        l.clone()
                    }
                    None => {
                        log(&format!("   no sale: item {iid} (None)"));
                        return self.refuse_sale(None);
                    }
                },
            };
            let val = if q > 0 {
                self.sale_value(items, settings, p, &loot, q)
            } else {
                None
            };
            let Some(val) = val else {
                log(&format!("   no sale: item {iid} ({loot})"));
                return self.refuse_sale(None);
            };
            plan.push((iid, loot, q, val));
        }
        if plan.is_empty() {
            return self.refuse_sale(None);
        }
        let mut msgs: Vec<Msg> = Vec::new();
        let mut got: HashMap<String, i64> = HashMap::new();
        for (iid, loot, q, (cur, amount)) in plan {
            if p.d["items"].get(iid.to_string()).is_some() {
                p.d["items"]
                    .as_object_mut()
                    .expect("items")
                    .shift_remove(&iid.to_string());
                forget(p, iid);
                p.mark_dirty();
                msgs.push((
                    "InventoryItemRemovedCommand".to_string(),
                    json!({"itemId": iid}),
                ));
            } else {
                let total = p.add_ammo(&loot, -(q as f64)).round() as i64;
                if let Some(st) = ammo_menu_status(items, p, menu, &loot) {
                    msgs.push(("MenuItemStatusCommand".to_string(), Value::Object(st)));
                }
                let id = self.item_id(p, &loot);
                msgs.push(self.inv_item(p, id, &loot, total, 0, None));
                msgs.push(Shop::pack(vec![self.hangar_item(
                    items,
                    modules,
                    p,
                    &mut Random::default(),
                    id,
                    &loot,
                    total,
                    0,
                    None,
                )]));
            }
            *got.entry(cur.clone()).or_insert(0) += amount;
            ranks::money(
                p,
                &cur,
                amount,
                &ranks::sell_desc(&loot),
                &loot,
                q,
                Some(now),
            );
            log(&format!("   sold: {loot} x{q} = {amount} {cur}"));
        }
        for (cur, amount) in got {
            let have = p.d["pilot"].get(&cur).and_then(num).unwrap_or(0.0);
            p.d["pilot"][&cur] = json!((have + amount as f64) as i64);
        }
        p.mark_dirty();
        msgs.extend(self.money_msgs(items, p));
        msgs.push((
            "HangarShipSellItemCommand".to_string(),
            json!({"errorMessage": Value::Null, "resultId": 1}),
        ));
        msgs
    }

    /// `toggle_subscription`: a booster bought now and again before it runs out, or the end of that.
    #[allow(clippy::too_many_arguments)]
    pub fn toggle_subscription(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        menu: &Map<String, Value>,
        rng: &mut Random,
        f: &Value,
        docked: bool,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        let text = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or("");
        let (loot, category, buy_category) =
            (text("lootId"), text("category"), text("buyCategory"));
        let answer = |p: &mut Profile, result: i64, error: Option<Value>, success: Option<&str>| {
            let free = 0;
            let (name, mut m) = self.buy_cmd(
                items,
                p,
                loot,
                category,
                buy_category,
                result,
                0,
                error,
                &[],
                free,
                now,
            );
            m["sucessMessage"] = success.map_or(Value::Null, |k| self.reason(k));
            (name, m)
        };
        if !booster::is_booster(items, loot) {
            let error = self.stack_msg("shop_item_not_found");
            return Some(vec![answer(p, 0, Some(error), None)]);
        }
        let subs =
            p.d.get_mut("booster_subscription")
                .and_then(Value::as_object_mut);
        if subs.is_some_and(|s| s.shift_remove(loot).is_some()) {
            p.mark_dirty();
            log(&format!("   booster subscription ended: {loot}"));
            return Some(vec![answer(p, 1, None, Some("subscription_ended"))]);
        }
        let one =
            json!({"lootId": loot, "category": category, "buyCategory": buy_category, "amount": 1});
        let mut msgs = self.buy(
            items, modules, skills, settings, cal, p, menu, rng, &one, false, docked, now, log,
        )?;
        let bought = |m: &Msg| m.0 == "ShopItemBuyCommand" && m.1["resultId"] == 1;
        if !msgs.iter().any(bought) {
            return Some(msgs); // not enough money: the subscription does not start
        }
        if !p.d["booster_subscription"].is_object() {
            p.d["booster_subscription"] = json!({});
        }
        p.d["booster_subscription"][loot] = json!({"state": "active"});
        p.mark_dirty();
        log(&format!("   booster subscription: {loot}"));
        msgs.push(answer(p, 1, None, Some("subscribed")));
        Some(msgs)
    }

    /// `subscription_tick`: a subscribed booster with less than a minute left is bought again, or its subscription pauses without money.
    #[allow(clippy::too_many_arguments)]
    pub fn subscription_tick(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        menu: &Map<String, Value>,
        rng: &mut Random,
        docked: bool,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let subs = p.d.get("booster_subscription").and_then(Value::as_object);
        let loots: Vec<String> = subs
            .map(|s| s.keys().cloned().collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        for loot in loots {
            if booster::left(p, &loot, now) > 60.0 {
                continue;
            }
            let price = self.buy_price(items, settings, p, &loot, 1, now);
            let ok = price.is_some_and(|(cur, v)| {
                let field = if cur == "uridium" {
                    "uridium"
                } else {
                    "credits"
                };
                let have = p.d["pilot"].get(field).and_then(num).unwrap_or(0.0);
                have >= v.as_f64().unwrap_or(0.0)
            });
            if ok {
                let f = json!({"lootId": loot, "amount": 1});
                let bought = self.buy(
                    items, modules, skills, settings, cal, p, menu, rng, &f, false, docked, now,
                    log,
                );
                let rest = bought.into_iter().flatten();
                out.extend(rest.filter(|(n, _)| n != "ShopItemBuyCommand"));
            }
            let state = if ok { "active" } else { "paused" };
            if p.d["booster_subscription"][&loot]["state"] != state {
                p.d["booster_subscription"][&loot]["state"] = json!(state);
                p.mark_dirty();
                if !ok {
                    log(&format!(
                        "   booster subscription paused (no money): {loot}"
                    ));
                }
            }
        }
        out
    }

    /// `buy`: one purchase (`ShopItemBuyRequest`). `log` receives OpenOrbit's gs.log lines. `None`: the product's
    /// grant path is not ported yet — nothing is charged and the session logs it. Ported: ammunition, the resource
    /// store's plain resources (`resource_msgs`), ships, drones, formations and boosters (with `apply_stats`); the
    /// equipment, packages and the P.E.T. follow.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn buy(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: Option<&EventCalendar>,
        p: &mut Profile,
        menu: &Map<String, Value>,
        rng: &mut Random,
        f: &Value,
        quick: bool,
        docked: bool,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        let loot = f.get("lootId").and_then(Value::as_str).unwrap_or("");
        let category = f.get("category").and_then(Value::as_str).unwrap_or("");
        let buy_category = f.get("buyCategory").and_then(Value::as_str).unwrap_or("");
        let mut amount = f.get("amount").and_then(Value::as_i64).unwrap_or(1).max(1);
        // the 3X button sends the level as "3X" (levelGrades): 4th tier
        let level_raw = f.get("level").and_then(Value::as_str).unwrap_or("");
        let mut level = if level_raw.eq_ignore_ascii_case("3X") {
            4
        } else {
            level_raw.parse::<i64>().unwrap_or(1).max(1)
        };
        if let Some(prices) = level_prices(items, loot) {
            let sold = prices.get((level - 1).max(0) as usize).is_some_and(truthy);
            if level as usize > prices.len() || !sold {
                log(&format!(
                    "   no purchase: {loot} level {level} (not sold in the shop)"
                ));
                return Some(self.refuse(
                    items,
                    p,
                    loot,
                    category,
                    buy_category,
                    "pet_gear_shop_level_limit",
                    quick,
                    now,
                ));
            }
            let pet_level =
                p.d.get("pet")
                    .filter(|v| truthy(v))
                    .and_then(|pet| pet.get("level"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
            if level > 1 && pet_level < level_need(items, level) {
                log(&format!(
                    "   no purchase: {loot} level {level} (P.E.T. level {} required)",
                    level_need(items, level)
                ));
                return Some(self.refuse(
                    items,
                    p,
                    loot,
                    category,
                    buy_category,
                    "pet_gear_shop_level_limit",
                    quick,
                    now,
                ));
            }
        } else {
            level = 1;
        }
        if self.package_done(items, settings, p, loot)
            && p.d["unique_packages"]
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(loot)))
        {
            log(&format!(
                "   no purchase: {loot} (unique package already bought)"
            ));
            return Some(self.refuse(
                items,
                p,
                loot,
                category,
                buy_category,
                "shop_item_not_found",
                quick,
                now,
            ));
        }
        let gate = match cal {
            Some(c) => self.gate_ok_at(settings, c, p, loot, now),
            None => self.gate_ok(settings, loot),
        };
        if !gate {
            log(&format!("   no purchase: {loot} (not sold now)"));
            return Some(self.refuse(
                items,
                p,
                loot,
                category,
                buy_category,
                "shop_item_not_found",
                quick,
                now,
            ));
        }
        if let Some(entry) = self.extra_entry.get(loot) {
            if entry.get("once").is_some_and(truthy) {
                amount = 1;
            } else if let Some(max) = entry.get("max_count").and_then(Value::as_i64) {
                amount = amount.min(max);
            }
        }
        if loot == PET_FUEL {
            // as much as the tank's free space (the excess is not charged)
            let room = self.fuel_room(items, p);
            if room <= 0 {
                log("   no purchase: P.E.T. fuel tank is full or there is no P.E.T.");
                return Some(self.refuse(
                    items,
                    p,
                    loot,
                    category,
                    buy_category,
                    "fuel_full",
                    quick,
                    now,
                ));
            }
            amount = amount.min(room);
        }
        let pr = match self.buy_price(items, settings, p, loot, level, now) {
            Some(pr) => pr,
            None => {
                log(&format!("   no purchase: {loot} (not in the shop)"));
                return Some(self.refuse(
                    items,
                    p,
                    loot,
                    category,
                    buy_category,
                    "shop_item_not_found",
                    quick,
                    now,
                ));
            }
        };
        let grants = match self.contents(items, p, loot, amount) {
            Some(g) => g,
            None => {
                log(&format!(
                    "   no purchase: {loot} (contents not on the server yet)"
                ));
                return Some(self.refuse(
                    items,
                    p,
                    loot,
                    category,
                    buy_category,
                    "shop_item_not_found",
                    quick,
                    now,
                ));
            }
        };
        let pkg = loot.starts_with("package_") || loot.starts_with("deal_");
        // a package gives what is not owned yet (S-OS-01 = Yamato + Defcom, Stellar)
        let (grants, mut skipped) = if pkg {
            self.package_fit(items, p, grants)
        } else {
            (grants, Vec::new())
        };
        if let (true, Some((_, _, key))) = (grants.is_empty(), skipped.first()) {
            log(&format!(
                "   no purchase: {loot} (all of its contents already exist)"
            ));
            return Some(self.refuse(items, p, loot, category, buy_category, key, quick, now));
        }
        // the grant paths ported so far; anything else is left to OpenOrbit (no answer, no charge)
        let simple = |g: &str| {
            ((g.starts_with("ammunition_") || g.starts_with("resource_"))
                && g != "resource_wordpuzzle-letter"
                && !PASS_ITEMS.contains(&g))
                || g.starts_with("currency_")
                || g.starts_with("tech_")
                || g.starts_with("captain_")
                || loose_item(items, g)
                || design_base(g).is_some()
                || items.e["ships"].get(g).is_some()
                || items.e["drones"].get(g).is_some()
                || items.e["formations"].get(g).is_some()
                || booster::is_booster(items, g)
                || slot_of(g).is_some()
        };
        if !grants.iter().all(|(g, _)| simple(g)) {
            return None;
        }
        let pet_loot = items.e["pet"]["loot"].as_str().unwrap_or("");
        let hull = items.e["pet"]["hp_upgrade"]["loot"].as_str().unwrap_or("");
        let owned_ships: HashSet<String> = p.d["ships"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(_, s)| s["lootId"].as_str().map(str::to_string))
            .collect();
        // game.py: one ship of each type; a design only while its ship exists and is not worn yet
        if grants.iter().any(|(g, _)| {
            g.starts_with("ship_") && design_base(g).is_none() && owned_ships.contains(g)
        }) {
            log(&format!(
                "   no purchase: {loot} (this ship already exists)"
            ));
            return Some(self.refuse(
                items,
                p,
                loot,
                category,
                buy_category,
                "items_shop_error_ship_contains_ship",
                quick,
                now,
            ));
        }
        for (g, _) in &grants {
            if let Some(base) = design_base(g).filter(|_| !pkg) {
                if !owned_ships.contains(&base) {
                    log(&format!("   no purchase: {g} ({base} missing)"));
                    return Some(self.refuse(
                        items,
                        p,
                        loot,
                        category,
                        buy_category,
                        "dse_ship_not_exist",
                        quick,
                        now,
                    ));
                }
                if p.d["ships"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .any(|(_, s)| {
                        s["designs"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|d| d.as_str() == Some(g.as_str())))
                    })
                {
                    log(&format!("   no purchase: {g} (design already exists)"));
                    return Some(self.refuse(
                        items,
                        p,
                        loot,
                        category,
                        buy_category,
                        "items_design_already_in_use",
                        quick,
                        now,
                    ));
                }
            }
            if items.e["drones"].get(g).is_some() && !self.drone_room(items, p, g) {
                let max = items.e["max_drones"].as_i64().unwrap_or(8);
                log(&format!("   no purchase: {g} (at most {max} drones)"));
                return Some(self.refuse(
                    items,
                    p,
                    loot,
                    category,
                    buy_category,
                    "drone_have_max",
                    quick,
                    now,
                ));
            }
            if items.e["formations"].get(g).is_some()
                && (g == "drone_formation_default"
                    || p.d["formations"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(g.as_str()))))
            {
                log(&format!("   no purchase: {g} (formation already exists)"));
                return Some(self.refuse(
                    items,
                    p,
                    loot,
                    category,
                    buy_category,
                    "items_drone_formation_already_in_use",
                    quick,
                    now,
                ));
            }
            if g == pet_loot && p.d.get("pet").is_some_and(truthy) {
                log("   no purchase: P.E.T. already exists");
                return Some(self.refuse(
                    items,
                    p,
                    loot,
                    category,
                    buy_category,
                    "eqt_error_generic",
                    quick,
                    now,
                ));
            }
        }
        // the contents also by one piece when something in them is unique
        let mut grants = grants;
        if amount != 1
            && grants.iter().any(|(g, _)| {
                g.starts_with("ship_")
                    || items.e["drones"].get(g).is_some()
                    || items.e["formations"].get(g).is_some()
                    || g == pet_loot
                    || g == hull
            })
        {
            amount = 1;
            grants = self.contents(items, p, loot, 1).unwrap_or_default();
            if pkg {
                (grants, skipped) = self.package_fit(items, p, grants);
            }
        }
        // a second ship brings the changing-ships hint (`tips.py`, after the purchase)
        let (cur, unit) = pr;
        let unit = unit.as_f64().unwrap_or(0.0);
        let cost = (unit * amount as f64 - 1e-9).ceil() as i64;
        let have = p.d["pilot"].get(&cur).and_then(num).unwrap_or(0.0) as i64;
        if have < cost {
            log(&format!(
                "   not enough money: {loot} x{amount} = {cost} {cur} (have {have})"
            ));
            return Some(self.refuse(
                items,
                p,
                loot,
                category,
                buy_category,
                &format!("not_enough_{cur}"),
                quick,
                now,
            ));
        }
        p.d["pilot"][&cur] = json!((have - cost) as i64);
        p.mark_dirty();
        ranks::money(
            p,
            &cur,
            -cost,
            ranks::buy_desc(loot),
            loot,
            amount,
            Some(now),
        );
        let mut msgs = self.quick_buy_msgs(items, settings, p, menu, Some(&cur), now);
        msgs.extend(self.money_msgs(items, p));
        let mut equip_ids: Vec<i64> = Vec::new();
        let mut free = 0i64;
        for (g, n) in &grants {
            let (g, n) = (g.as_str(), *n);
            if let Some(base) = design_base(g) {
                if self.grant_design(p, g, log) {
                    msgs.push(("ShipDesignAddedCommand".to_string(), json!({"lootId": g})));
                    let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{g}|1"));
                    msgs.push((name.to_string(), line));
                } else {
                    // the design waits in the store until its ship is bought
                    if p.resource(g) == 0.0 {
                        ranks::add_resource(items, p, g, 1);
                    }
                    log(&format!("   design stored: {g} ({base} missing)"));
                }
            } else if [
                "resource_",
                "currency_",
                "tech_",
                "pet_designs_",
                "captain_",
            ]
            .iter()
            .any(|pre| g.starts_with(pre))
                || (pkg && booster::is_booster(items, g))
            {
                // the resource store, money, technology, an hourly booster
                msgs.extend(
                    self.reward(
                        items, modules, skills, settings, cal, p, rng, menu, g, n, 1, now, log,
                    )
                    .unwrap_or_default(),
                );
            } else if items.e["ships"].get(g).is_some() {
                let sid = p.add_ship(g);
                let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{g}|1"));
                msgs.push((name.to_string(), line));
                msgs.extend(self.pending_designs(items, p, g, log));
                msgs.extend(self.ship_count_msgs(items, p, &[g.to_string()]));
                let hangar = p.d["ships"][sid.to_string()]["hangarId"].clone();
                log(&format!(
                    "   new ship: {g} (shipId {sid}, hangarId {hangar})"
                ));
            } else if items.e["drones"].get(g).is_some() {
                let mut last = 0;
                for _ in 0..n {
                    last = p.add_drone(g);
                    let drone = p.drone(last).cloned().unwrap_or(Value::Null);
                    msgs.push(self.drone_item(p, &drone));
                }
                let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{g}|{n}"));
                msgs.push((name.to_string(), line));
                msgs.extend(self.drone_msgs(items, p));
                msgs.extend(self.formation_status_msgs(items, p, menu));
                let total = p.d["drones"].as_array().map_or(0, Vec::len);
                p.ach("formation", json!({"drone": total}));
                log(&format!(
                    "   new drone: {g} x{n} (id {last}, total {total})"
                ));
            } else if items.e["formations"].get(g).is_some() {
                p.d["formations"]
                    .as_array_mut()
                    .expect("formations")
                    .push(json!(g));
                p.mark_dirty();
                if let Some(st) = formation_menu_status(items, p, menu, g) {
                    msgs.push(("MenuItemStatusCommand".to_string(), Value::Object(st)));
                }
                let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{g}|1"));
                msgs.push((name.to_string(), line));
                log(&format!("   new formation: {g}"));
            } else if let Some(slot) = slot_of(g) {
                let room = self.free_slots(items, modules, p, slot, None, None);
                free += room;
                let mut got = 0;
                for _ in 0..n {
                    let iid = p.new_item(g, 1);
                    msgs.push(self.inv_item(p, iid, g, 1, 0, None));
                    msgs.push(Shop::pack(vec![
                        self.hangar_item(items, modules, p, rng, iid, g, 1, 0, None),
                    ]));
                    if got < room && self.fits(items, modules, p, rng, slot, iid, g, &equip_ids) {
                        equip_ids.push(iid);
                        got += 1;
                    }
                }
                if g == "equipment_extra_hmd-07" {
                    // the trade drone appears on the shortcut bar at once (`p.menu_changes([g])`): the session's
                    // menu state is not available here yet
                    return None;
                }
                let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{g}|{n}"));
                msgs.push((name.to_string(), line));
            } else if booster::is_booster(items, g) {
                booster::add(
                    items,
                    p,
                    settings,
                    g,
                    booster::Gain::Shop { n, hours: None },
                    now,
                );
                msgs.push((
                    "AttributeBoosterUpdateCommand".to_string(),
                    booster::update_cmd(items, p, settings, &[], now),
                ));
                let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{g}|{n}"));
                msgs.push((name.to_string(), line));
                msgs.extend(crate::stats::apply_stats(
                    items, modules, skills, settings, p, rng, now, cal,
                ));
                let left = booster::left(p, g, now).round() as i64;
                log(&format!("   booster: {g} x{n} ({left} s left)"));
            } else if g.starts_with("ammunition_") {
                let before = p.ammo(g);
                let total = p.add_ammo(g, n as f64).round() as i64;
                let iid = self.item_id(p, g);
                if let Some(st) = ammo_menu_status(items, p, menu, g) {
                    msgs.push(("MenuItemStatusCommand".to_string(), Value::Object(st)));
                }
                if before == 0.0 {
                    msgs.push(("RefreshSelectedUICategoryCommand".to_string(), json!({})));
                }
                msgs.push(self.inv_item(p, iid, g, total, 0, None));
                msgs.push(Shop::pack(vec![
                    self.hangar_item(items, modules, p, rng, iid, g, total, 0, None),
                ]));
                let (name, line) = loot_line(items, g, n);
                msgs.push((name.to_string(), line));
            } else {
                let total = ranks::add_resource(items, p, g, n);
                // `resource_msgs`: the inventory counter and the log line (no counter for an item the client
                // cannot show in the inventory: NO_TRAITS)
                if !upgrades::no_traits(items).contains(g) {
                    let iid = self.item_id(p, g);
                    msgs.push(self.inv_item(p, iid, g, total, 0, None));
                    msgs.push(Shop::pack(vec![
                        self.hangar_item(items, modules, p, rng, iid, g, total, 0, None),
                    ]));
                }
                let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{g}|{n}"));
                msgs.push((name.to_string(), line));
            }
        }
        // a second ship brings the changing-ships hint (`tips.py`)
        let after = p.d["pilot"].get(&cur).and_then(num).unwrap_or(0.0) as i64;
        log(&format!(
            "   purchased: {loot} x{amount} = {cost} {cur} (remaining {after})"
        ));
        if !skipped.is_empty() {
            let list: Vec<String> = skipped
                .iter()
                .map(|(g, n, _)| format!("{g} x{n}"))
                .collect();
            log(&format!(
                "   not given from the package (already owned): {}",
                list.join(", ")
            ));
            msgs.push(Self::skipped_msg(items, &skipped));
        }
        if pkg
            && self
                .contents(items, p, loot, 1)
                .unwrap_or_default()
                .iter()
                .any(|(g, _)| unique_loot(items, g))
        {
            // bought once (`package_done`)
            match p.d.get_mut("unique_packages").and_then(Value::as_array_mut) {
                Some(a) => a.push(json!(loot)),
                None => p.d["unique_packages"] = json!([loot]),
            }
            p.mark_dirty();
        }
        // `PveModes.bought`: the client does not ask for the pass again
        let got = self.contents(items, p, loot, amount).unwrap_or_default();
        msgs.extend(self.passes.bought(&got, p, now));
        if let Some(cal) = cal {
            msgs.extend(self.stores.bought(
                items,
                p,
                cal,
                self.extra_entry.get(loot),
                loot,
                now,
                log,
            ));
        }
        for (g, _) in &grants {
            let first_equipment = slot_of(g).is_some() && !g.starts_with("ammunition_");
            if let Some(kind) = crate::tips::for_purchase(p, g, first_equipment) {
                msgs.extend(crate::tips::show(settings, p, kind, log));
            }
        }
        if quick {
            return Some(msgs);
        }
        // away from a station, equipping is refused: no auto-equip question
        let equip: &[i64] = if docked { &equip_ids } else { &[] };
        let buy = self.buy_cmd(
            items,
            p,
            loot,
            category,
            buy_category,
            1,
            amount,
            None,
            equip,
            free,
            now,
        );
        let list = self.shop_list(items, settings, p, category, now, cal);
        match (list, equip.is_empty()) {
            (Some(list), false) => {
                msgs.push(list);
                msgs.push(buy);
            }
            (Some(list), true) => {
                msgs.push(buy);
                msgs.push(list);
            }
            (None, _) => msgs.push(buy),
        }
        Some(msgs)
    }
    pub fn money_msgs(&self, items: &ItemData, p: &Profile) -> Vec<Msg> {
        let credits = p.d["pilot"].get("credits").and_then(num).unwrap_or(0.0) as i64;
        let uridium = p.d["pilot"].get("uridium").and_then(num).unwrap_or(0.0) as i64;
        let (name, f) = items.legacy(&format!("0|A|C|{credits}|{uridium}"));
        vec![
            (name.to_string(), f),
            self.inv_item(
                p,
                self.item_id(p, "currency_uridium"),
                "currency_uridium",
                uridium,
                0,
                None,
            ),
            self.inv_item(
                p,
                self.item_id(p, "currency_credits"),
                "currency_credits",
                credits,
                0,
                None,
            ),
        ]
    }

    /// `pack`: an `InventoryItemPack` of hangar items.
    pub fn pack(items: Vec<Value>) -> Msg {
        ("InventoryItemPack".to_string(), json!({"items": items}))
    }

    /// `hangar_item`: a hangar inventory item (unstable modules, P.E.T. levels and upgrade badges included).
    #[allow(clippy::too_many_arguments)]
    pub fn hangar_item(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        rng: &mut Random,
        iid: i64,
        loot: &str,
        count: i64,
        hangar: i64,
        level: Option<i64>,
    ) -> Value {
        let mut it = match &self.item_tpl {
            Some(t) => t.clone(),
            None => json!({
                "_": "HangarShipEquipmentInventoryItem",
                "moduleRepairCosts": 0, "modifiers": "", "star": 0, "UpgradeLevel": [],
                "charges": -1, "setBonusAmt": 0, "setBonusInfo": [], "attachedAmmo": "",
                "extAttributes": [], "setBonusActiveConfig1": false, "setBonusActiveConfig2": false,
                "currentHitPoints": 1, "maxHitPoints": 0, "asteroidId": -1, "level": 0,
                "setBonus": false, "modifier": "", "isUnstableShipUpgrade": false, "ships": "",
            }),
        };
        if let Some(o) = it.as_object_mut() {
            o.insert("itemid".into(), json!(iid));
            o.insert("lootId".into(), json!(loot));
            o.insert("itemCount".into(), json!(count));
            o.insert("hangarId".into(), json!(hangar));
            o.insert("lootType".into(), json!(loot_type(items, loot)));
        }
        let owned = p.d["items"].get(iid.to_string()).is_some();
        if modules.unstable(loot) && owned {
            if let Some(o) = it.as_object_mut() {
                o.insert("isUnstableShipUpgrade".into(), json!(true));
            }
            let ships = modules
                .state(p, &iid.to_string(), rng)
                .and_then(|r| r.get("ships").cloned())
                .unwrap_or(json!([]));
            let ids: Vec<String> = ships
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            let modifiers = modules.modifiers_str(p, &iid.to_string(), rng);
            if let Some(o) = it.as_object_mut() {
                o.insert("ships".into(), json!(modules.ship_ids(&ids)));
                o.insert("modifiers".into(), json!(modifiers));
            }
        }
        if self.resonator.is_item(loot) && owned {
            for (k, v) in self.resonator.hangar_fields(p, iid, loot, rng) {
                if let Some(o) = it.as_object_mut() {
                    o.insert(k, v);
                }
            }
        }
        if loot.starts_with(crate::qfc::PREFIX) && owned {
            if let Some(rec) = p.d["qfc"].get(iid.to_string()).and_then(Value::as_object) {
                let ships = rec
                    .get("ship")
                    .and_then(Value::as_str)
                    .map(|s| json!([s]))
                    .unwrap_or(json!([]));
                let ids: Vec<String> = ships
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(str::to_string))
                    .collect();
                let modifiers = self.qfc.modifiers_str(p, iid);
                if let Some(o) = it.as_object_mut() {
                    o.insert("ships".into(), json!(modules.ship_ids(&ids)));
                    o.insert("modifiers".into(), json!(modifiers));
                }
            }
        }
        if crate::particle::is_item(loot) && owned {
            let fields = self.particle.hangar_fields(modules, p, iid, loot, rng);
            if let Some(o) = it.as_object_mut() {
                for (k, v) in fields {
                    o.insert(k, v);
                }
            }
        }
        if let Some(ammo) = crate::extras::attached(p, loot).filter(truthy) {
            it["attachedAmmo"] = ammo; // the auto-buy CPU's choice
        }
        if has_levels(items, loot) {
            let lv = level.unwrap_or_else(|| profile_item_level(p, iid).max(1));
            if let Some(o) = it.as_object_mut() {
                o.insert("level".into(), json!(lv));
            }
        } else if upgrades::max_level(items, loot) > 0 && owned {
            let lv = upgrades::item_level(p, iid);
            let badge = upgrades::badge(items, loot, lv);
            if let Some(o) = it.as_object_mut() {
                o.insert("level".into(), json!(lv));
                o.insert("UpgradeLevel".into(), json!(badge));
            }
        }
        it
    }

    /// `resource_msgs`: a resource's counter and item pack, and the log line of a gain.
    #[allow(clippy::too_many_arguments)]
    pub fn resource_msgs(
        &self,
        items: &ItemData,
        modules: &ShipModules,
        p: &mut Profile,
        rng: &mut Random,
        loot: &str,
        total: i64,
        n: i64,
    ) -> Vec<Msg> {
        let mut out = Vec::new();
        if !crate::upgrades::no_traits(items).contains(loot) {
            let iid = self.item_id(p, loot);
            out.push(self.inv_item(p, iid, loot, total, 0, None));
            out.push(Shop::pack(vec![
                self.hangar_item(items, modules, p, rng, iid, loot, total, 0, None),
            ]));
        }
        if n > 0 {
            let (name, line) = items.legacy(&format!("0|LM|ST|LOT|{loot}|{n}"));
            out.push((name.to_string(), line));
        }
        out
    }

    /// `inv_item`: an inventory item update (`InventoryItemUpdatedCommand`).
    pub fn inv_item(
        &self,
        p: &Profile,
        iid: i64,
        loot: &str,
        amount: i64,
        hangar: i64,
        level: Option<i64>,
    ) -> Msg {
        let owned = p.d["items"].get(iid.to_string()).is_some();
        let lv = level.unwrap_or_else(|| {
            if owned {
                upgrades::item_level(p, iid)
            } else {
                0
            }
        });
        let item = json!({
            "upgradeLevel": lv,
            "lootId": loot,
            "amount": amount,
            "itemId": iid,
            // `star` comes from the particle cannons' state (`particle.py`), not ported yet
            "star": 0,
            "isNew": false,
            "hangarId": hangar,
            "extAttributes": [],
            "inventoryItemAttributes": [],
            "_": "InventoryItemModule",
        });
        (
            "InventoryItemUpdatedCommand".to_string(),
            json!({"item": item}),
        )
    }

    /// `drone_item`: a drone as an inventory item (its level as attribute 1).
    pub fn drone_item(&self, p: &Profile, x: &Value) -> Msg {
        let uid = x["uid"].as_i64().unwrap_or(0);
        let loot = x["lootId"].as_str().unwrap_or("");
        let (name, mut f) = self.inv_item(
            p,
            uid,
            loot,
            1,
            self.hangar_id(p),
            Some(upgrades::drone_level(x)),
        );
        if let Some(item) = f.get_mut("item").and_then(Value::as_object_mut) {
            item.insert(
                "inventoryItemAttributes".into(),
                json!([{"key": 1, "value": x["level"].to_string(), "_": "InventoryItemAttributeModule"}]),
            );
        }
        (name, f)
    }

    /// `drone_msgs`: the drones in space, "0|n|d|user|formation|type|level|design|appearance…".
    pub fn drone_msgs(&self, items: &ItemData, p: &Profile) -> Vec<Msg> {
        let drones = p.d["drones"].as_array().cloned().unwrap_or_default();
        if drones.is_empty() {
            return Vec::new();
        }
        let designs = &items.e["drone_designs"];
        let rows = &items.e["drones"];
        let look = |x: &Value, slot: &str| -> i64 {
            p.drone_design(x, slot)
                .and_then(|loot| {
                    designs
                        .get(loot.as_str())
                        .and_then(|d| d.get("id"))
                        .and_then(Value::as_i64)
                })
                .unwrap_or(0)
        };
        let body: Vec<String> = drones
            .iter()
            .map(|x| {
                let kind = rows
                    .get(x["lootId"].as_str().unwrap_or(""))
                    .and_then(|r| r["type"].as_i64())
                    .unwrap_or(0);
                let level = x["level"].as_i64().unwrap_or(0);
                format!("{kind}|{level}|{}|{}", look(x, "design"), look(x, "visual"))
            })
            .collect();
        let uid = p.user_id().unwrap_or(0);
        let formation = p.d.get("formation").and_then(num).unwrap_or(0.0) as i64;
        let (name, f) = items.legacy(&format!("0|n|d|{uid}|{formation}|{}", body.join("|")));
        vec![(name.to_string(), f)]
    }

    /// `count_msgs`: the client's item counters at login (`InventoryItemUpdatedCommand`).
    pub fn count_msgs(&self, items: &ItemData, settings: &Settings, p: &Profile) -> Vec<Msg> {
        let (mut amounts, single) = self.count_parts(items, settings, p);
        amounts.extend(single);
        amounts
    }

    /// `count_msgs(split=True)`: the amounts, then the items one by one.
    fn count_parts(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &Profile,
    ) -> (Vec<Msg>, Vec<Msg>) {
        let no_traits = upgrades::no_traits(items);
        let held: BTreeSet<String> =
            p.d.get("other_items")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter(|(k, v)| {
                    v.as_f64().unwrap_or(0.0) > 0.0
                        && k.starts_with("resource_")
                        && !no_traits.contains(*k)
                })
                .map(|(k, _)| k.clone())
                .collect();
        // the currencies first, then everything else sorted (OpenOrbit's list order)
        let mut loots = vec![
            "currency_credits".to_string(),
            "currency_uridium".to_string(),
        ];
        let mut rest = BTreeSet::new();
        for loot in upgrades::ingredients(items)
            .into_iter()
            .chain(self.assembly_ingredients.iter().cloned())
            .chain(held)
        {
            if loot != "currency_credits" && loot != "currency_uridium" {
                rest.insert(loot);
            }
        }
        loots.extend(rest);
        let free = settings.switch("assembly_free");
        let mut out = Vec::new();
        for loot in loots {
            if loot.starts_with("equipment_")
                || loot.starts_with("drone_")
                || loot.starts_with("recipe_")
            {
                continue;
            }
            let mut n = inventory::client_count(items, p, &loot);
            if free && !loot.starts_with("ship_") {
                n = n.max(1_000_000);
            }
            if n > 0 || loot.starts_with("currency_") {
                out.push(self.inv_item(p, self.item_id(p, &loot), &loot, n, 0, None));
            }
        }
        let hangar = p.hangar_map();
        let mut ids: Vec<i64> = p.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(i, l)| {
                let loot = l.as_str()?;
                (loot.starts_with("equipment_")
                    || loot.starts_with("drone_designs_")
                    || loot.starts_with("pet_designs_"))
                .then_some(i.parse::<i64>().ok())
                .flatten()
            })
            .collect();
        ids.sort_unstable();
        let mut single = Vec::new();
        for iid in ids {
            let loot = p.d["items"]
                .get(iid.to_string())
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            single.push(self.inv_item(
                p,
                iid,
                &loot,
                1,
                hangar.get(&iid).copied().unwrap_or(0),
                None,
            ));
        }
        for x in p.d["drones"].as_array().into_iter().flatten() {
            single.push(self.drone_item(p, x));
        }
        for (iid, m) in self.cbs.iter().flat_map(|c| c.spare(p)) {
            let loot = m["loot"].as_str().unwrap_or("");
            let level = m["level"].as_f64().unwrap_or(0.0) as i64;
            let mut item = self.inv_item(p, iid, loot, 1, 0, Some(level));
            let hp = m["hp"].as_f64().unwrap_or(0.0) as i64;
            item.1["item"]["inventoryItemAttributes"] =
                json!([{"key": 0, "value": hp.to_string(), "_": "InventoryItemAttributeModule"}]);
            single.push(item);
        }
        (out, single)
    }
}

/// `has_levels`: a P.E.T. gear or protocol (its level is chosen in the shop).
pub fn has_levels(items: &ItemData, loot: &str) -> bool {
    let pet = &items.e["pet"];
    pet["gears"].get(loot).is_some() || pet["protocols"].get(loot).is_some()
}

/// `p.item_level(iid)`: the P.E.T. gear's/protocol's level record.
fn profile_item_level(p: &Profile, iid: i64) -> i64 {
    p.d.get("item_level")
        .and_then(|m| m.get(iid.to_string()))
        .and_then(num)
        .unwrap_or(0.0) as i64
}

const ITEM_TYPE: &str = "net.bigpoint.darkorbit.asset.item.ItemType";

fn design_type(slot: &str) -> &'static str {
    if slot == "appearance" {
        "net.bigpoint.darkorbit.asset.drone.design.DroneCustomizationType"
    } else {
        "net.bigpoint.darkorbit.asset.drone.design.DroneDesignType"
    }
}

/// The client's item class paths (`CLASS_PATHS`).
fn class_path(short: &str) -> Option<&'static str> {
    Some(match short {
        "CannonShieldType" => "net.bigpoint.darkorbit.asset.cannonshield.CannonShieldType",
        "CannonType" => "net.bigpoint.darkorbit.asset.weapon.CannonType",
        "DriveType" => "net.bigpoint.darkorbit.asset.weapon.DriveType",
        "LensType" => "net.bigpoint.darkorbit.asset.lens.LensType",
        "QuantumFluidCoreType" => "net.bigpoint.darkorbit.asset.quantum.QuantumFluidCoreType",
        "ShipUpgradeType" => "net.bigpoint.darkorbit.asset.shipupgrade.ShipUpgradeType",
        "ExtraType" => "net.bigpoint.darkorbit.asset.extra.ExtraType",
        "ModuleType" => "net.bigpoint.darkorbit.asset.extra.ModuleType",
        "UpgradeType" => "net.bigpoint.darkorbit.asset.extra.UpgradeType",
        "StationModuleType" => "net.bigpoint.darkorbit.asset.module.StationModuleType",
        "DroneType" => "net.bigpoint.darkorbit.asset.drone.DroneType",
        "DroneFormationType" => "net.bigpoint.darkorbit.asset.drone.formation.DroneFormationType",
        "DroneCustomizationType" => {
            "net.bigpoint.darkorbit.asset.drone.design.DroneCustomizationType"
        }
        "DroneDesignType" => "net.bigpoint.darkorbit.asset.drone.design.DroneDesignType",
        "PetType" => "net.bigpoint.darkorbit.asset.pet.PetType",
        "PetCustomizationType" => "net.bigpoint.darkorbit.asset.pet.design.PetCustomizationType",
        "HardwareType" => "net.bigpoint.darkorbit.asset.item.HardwareType",
        "SynthesisResourceType" => "net.bigpoint.darkorbit.asset.item.SynthesisResourceType",
        "CaptainType" => "net.bigpoint.darkorbit.asset.captain.CaptainType",
        _ => return None,
    })
}

/// `loot_type`: designs first, then the `loot_types` prefixes, then the client's own class.
fn loot_type(items: &ItemData, loot: &str) -> String {
    if let Some(d) = items.e["drone_designs"].get(loot) {
        return design_type(d["slot"].as_str().unwrap_or("design")).to_string();
    }
    let mut best: Option<(&str, &str)> = None;
    for (prefix, t) in items.e["loot_types"].as_object().into_iter().flatten() {
        if loot.starts_with(prefix.as_str())
            && best.is_none_or(|(p, _)| prefix.len() > p.len())
            && let Some(t) = t.as_str()
        {
            best = Some((prefix, t));
        }
    }
    let t = best.map_or(ITEM_TYPE, |(_, t)| t);
    if t == ITEM_TYPE
        && let Some(class) = items.client_items["items"][loot]
            .get("class_name")
            .and_then(Value::as_str)
        && let Some(path) = class_path(class)
    {
        return path.to_string();
    }
    t.to_string()
}

/// `keyed('ttip_currency_missing', CURRENCY=…)['commandList'][0]`: the missing-money tooltip line.
fn currency_missing_line(currency: &str) -> Value {
    json!({
        "wildCardReplacements": [{
            "wildcard": "%CURRENCY%",
            "replacement": format!("ttip_{currency}"),
            "replacementType": {"typeValue": 5, "_": "ReplacementTypeModule"},
            "_": "MessageWildcardReplacementModule",
        }],
        "baseKey": "ttip_currency_missing",
        "baseKeyType": {"typeValue": 5, "_": "ReplacementTypeModule"},
        "textStyle": 0,
        "_": "MessageKeyListWildcardModule",
    })
}

/// The P.E.T. fuel's loot.
const PET_FUEL: &str = "resource_pet-fuel";
/// Products that do nothing (hidden in the shop).
const NO_EFFECT: [&str; 1] = ["equipment_extra_cpu_rd-x"];
const NEW_RESOURCES: [&str; 11] = [
    "resource_collectable_evocation-chip",
    "resource_collectable_calling-chip",
    "resource_collectable_luminaflux-alloy",
    "resource_collectable_armory-token",
    "resource_collectable_armory-token-mega",
    "resource_collectable_optigrad-chip",
    "resource_collectable_horizon-shard",
    "resource_collectable_containment-node",
    "resource_collectable_pulse-core",
    "resource_ignishard-l01",
    "resource_beacon-crystal",
];
const PASS_ITEMS: [&str; 5] = [
    "resource_season-pass-point",
    "resource_gold-pass",
    "resource_ext-gold-pass",
    "resource_battle-pass",
    "resource_monthly-deluxe",
];
/// What a package could not give: (lootId, count, the client's error key).
type Skipped = (String, i64, &'static str);
/// Monthly Deluxe runs this many days.
const DELUXE_DAYS: i64 = 28;
/// Event VIP badges: held = active.
const PASS_BADGES: [&str; 3] = [
    "resource_voyagers-vip-badge",
    "resource_trinity-vip-badge",
    "resource_vog-vanguard",
];
const EVENT_ITEMS: [&str; 5] = [
    "resource_collectable_voyagers-oath-token",
    "resource_voyagers-vip-badge",
    "resource_ftl-key",
    "resource_collectable_galaxy-coupon",
    "resource_lottery-capsule",
];
/// The ship slot prefixes (`SLOTS`), in OpenOrbit's order.
pub(crate) const SLOT_PREFIXES: [(&str, &str); 10] = [
    ("equipment_weapon_laser_", "laser"),
    ("equipment_weapon_rocketlauncher_", "rocket"),
    ("equipment_generator_", "generators"),
    ("equipment_extra_", "extra"),
    ("equipment_shipupgrade_", "upgrades"),
    ("equipment_core_", "QuantumFluidCore"),
    ("equipment_weapon_cannon_", "cannon"),
    ("equipment_cannon_shield_", "cannonShield"),
    ("equipment_weapon_drive_", "drive"),
    ("equipment_lens_", "lens"),
];
/// The P.E.T. slot prefixes (`SLOTS` of pet.py).
const PET_SLOT_PREFIXES: [(&str, &str); 5] = [
    ("equipment_weapon_laser_", "lasers"),
    ("equipment_generator_shield_", "generators"),
    ("equipment_petgear_", "gears"),
    ("equipment_aiprotocol_", "protocols"),
    ("pet_designs_", "visual"),
];

/// `DRONE_EXTRAS`: the extras a drone can carry (slot CPUs and the trade drone left out).
fn drone_extra(items: &ItemData, loot: &str) -> bool {
    let e = &items.client_items["items"][loot];
    loot.starts_with("equipment_extra_")
        && e["equippable"]
            .as_array()
            .is_some_and(|a| a.iter().any(|x| x == "DRONE"))
        && e["type"] != "MERCHANT_DRONE"
        && crate::extras::slot_bonus_of(items, &[loot.to_string()]) == 0.0
}

/// `drone_ok`: lasers, shield generators and the drone extras fit on a drone.
pub fn drone_ok(items: &ItemData, loot: &str) -> bool {
    loot.starts_with("equipment_weapon_laser_")
        || loot.starts_with("equipment_generator_shield_")
        || drone_extra(items, loot)
}

/// `RES_REPLACEMENT`: the keys the client finds no text for -> the same text's key in a resource it loads.
const RES_REPLACEMENT: [(&str, &str); 5] = [
    ("drone_have_max", "items_drone_have_max"),
    ("drone_slotCPUinUse", "drone_slotCPUinUse"),
    ("special_generic_hint", "items_special_generic_hint"),
    (
        "tf_message_not_enough_seprom",
        "tf_message_not_enough_seprom",
    ),
    ("clan_errmsg_desc_to_long", "clan_errmsg_to_long"),
];

/// `design_base`: ship design -> the ship it belongs to.
pub fn design_base(loot: &str) -> Option<String> {
    (loot.starts_with("ship_") && loot.contains("_design_"))
        .then(|| loot.split("_design_").next().unwrap_or("").to_string())
}

pub fn slot_of(loot: &str) -> Option<&'static str> {
    SLOT_PREFIXES
        .iter()
        .find(|(p, _)| loot.starts_with(p))
        .map(|(_, s)| *s)
}

pub fn pet_slot_for(loot: &str) -> Option<&'static str> {
    PET_SLOT_PREFIXES
        .iter()
        .find(|(p, _)| loot.starts_with(p))
        .map(|(_, s)| *s)
}

/// `booster.is_booster`.
fn is_booster(items: &ItemData, loot: &str) -> bool {
    items.booster_kinds.contains_key(loot) || items.o6["boosters"]["alias"].get(loot).is_some()
}

/// `resonator.SOURCES`: the Xeno Resonator window's resources.
fn rs_sources(items: &ItemData) -> HashSet<String> {
    let d = &items.o6["resonator"];
    let mut out = HashSet::new();
    for rows in d["effects"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, rows)| rows)
    {
        for e in rows.as_array().into_iter().flatten() {
            if let Some(m) = e["material"].as_str() {
                out.insert(m.to_string());
            }
        }
    }
    for v in d["chips"].as_object().into_iter().flatten().map(|(_, v)| v) {
        if let Some(s) = v.as_str() {
            out.insert(s.to_string());
        }
    }
    if let Some(f) = d["fragments"].as_str() {
        out.insert(f.to_string());
    }
    out
}

/// `unique_loot`: an item owned once.
fn unique_loot(items: &ItemData, g: &str) -> bool {
    g.starts_with("ship_")
        || items.e["formations"].get(g).is_some()
        || g == items.e["pet"]["loot"].as_str().unwrap_or("")
        || (items.e["drones"].get(g).is_some()
            && items.e["drones"][g].get("single").is_some_and(truthy))
}

/// `NO_LIMIT`: a purchase limit with its countdown belongs to its own product, a row copied from it gets none.
fn no_limit(row: &mut Map<String, Value>) {
    for k in ["limitType", "limitMax", "limitAmount", "expiresSeconds"] {
        row.insert(k.into(), json!(0));
    }
}

/// `ship_energy`: `resource_collectable_energy-<element>-<ship>` -> the ship's lootId (the energy is exclusive to it).
fn ship_energy(items: &ItemData, loot: &str) -> Option<String> {
    let (_, name) = loot
        .strip_prefix("resource_collectable_energy-")?
        .split_once('-')?;
    let ship = format!("ship_{name}");
    items.e["ships"].get(&ship).is_some().then_some(ship)
}

/// The shop list counter is one byte (`SHOP_MAX`).
const SHOP_MAX: usize = 255;
const FREE_COUNT: i64 = 1_000_000;
const FREE_PRICE: f64 = 1e-9;

/// `level_need`: the P.E.T. level needed for a gear's/protocol's level.
fn level_need(items: &ItemData, lv: i64) -> i64 {
    let req = items.e["pet"]["item_level_req"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let idx = (lv.max(1).min(req.len() as i64) - 1).max(0) as usize;
    req.get(idx).and_then(Value::as_i64).unwrap_or(0)
}

fn round4(x: f64) -> f64 {
    format!("{x:.4}").parse().unwrap_or(x)
}

fn round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap_or(x)
}

fn ceil_i(x: f64) -> i64 {
    (x - 1e-9).ceil() as i64
}

/// `isPaymentItem`: a product sold for real money (here, for uridium).
fn is_payment(it: &Value) -> bool {
    it["cost"].as_str() == Some("Payment") || it.get("isPaymentItem").is_some_and(truthy)
}

/// Python's `'{:,}'`: thousands separators.
fn thousands(n: i64) -> String {
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    let mut out: String = out.chars().rev().collect();
    if n < 0 {
        out.insert(0, '-');
    }
    out
}

/// `Profile.menu_status`'s drone formation branch: the owned formations are visible and available when the drones
/// suffice (Arrow and Dome 4, Heart and Pincer 6), the selected one is the profile's formation.
fn formation_menu_status(
    items: &ItemData,
    p: &Profile,
    menu: &Map<String, Value>,
    id: &str,
) -> Option<Map<String, Value>> {
    let mut st = menu.get(id)?.as_object().cloned()?;
    let owned = id == "drone_formation_default"
        || p.d["formations"]
            .as_array()
            .is_some_and(|f| f.iter().any(|x| x.as_str() == Some(id)));
    let fid = items.e["formations"].get(id).map(|f| f["id"].clone());
    let cur = p.d.get("formation").cloned().unwrap_or(json!(0));
    let sel = fid.is_some_and(|f| num(&f).is_some() && num(&f) == num(&cur));
    let need = items.e["formation_rules"]
        .get(id)
        .and_then(|r| r.get("min_drones"))
        .and_then(num)
        .unwrap_or(0.0);
    let enough = p.d["drones"].as_array().map_or(0, Vec::len) as f64 >= need;
    st.insert("visible".into(), json!(owned));
    st.insert("available".into(), json!(owned && enough));
    st.insert("activatable".into(), json!(owned && enough));
    st.insert("selected".into(), json!(owned && sel));
    if owned {
        crate::templates::drop_line(&mut st, "ttip_item_not_owned");
    }
    if owned && !enough {
        crate::combat_items::tips(
            &mut st,
            &[crate::combat_items::line(
                "ttip_inactive_not_enough_drones",
                &[],
                5,
            )],
        );
    }
    Some(st)
}

/// The refusal texts that have no key in the client (`REASONS`): English and Turkish.
pub static REASONS: [(&str, (&str, &str)); 22] = [
    (
        "other_ship",
        (
            "This item is equipped on another ship. Unequip it there first.",
            "Bu eşya başka bir gemide takılı; önce oradan çıkar.",
        ),
    ),
    (
        "same_cannon",
        (
            "Your ship already has a cannon of this type.",
            "Gemide bu türden bir top zaten takılı.",
        ),
    ),
    (
        "qfc_ship",
        (
            "This Quantum Fluid Core is bound to another ship.",
            "Bu Quantum Fluid Core başka bir gemiye bağlı.",
        ),
    ),
    (
        "same_qfc",
        (
            "Your ship already has a Quantum Fluid Core of this type.",
            "Gemide bu türden bir Quantum Fluid Core zaten takılı.",
        ),
    ),
    (
        "single_slot_cpu",
        (
            "Only one Slot CPU is allowed per configuration.",
            "Bir config'e yalnız bir Slot CPU takılabilir.",
        ),
    ),
    (
        "same_module",
        (
            "Only one module of each type (Damage, HP, Shield, Special) can be equipped on a ship.",
            "Bir gemiye her türden (hasar, can, kalkan, özel) yalnız bir modül takılabilir.",
        ),
    ),
    (
        "equipped_sale",
        (
            "Equipped items cannot be sold. Unequip it first (check both configurations).",
            "Takılı eşya satılamaz; önce çıkar (iki config'e de bak).",
        ),
    ),
    (
        "rented_sale",
        ("Rented items cannot be sold.", "Kiralık eşyalar satılamaz."),
    ),
    (
        "upgrading",
        (
            "This item is being upgraded. Collect the upgrade first.",
            "Bu eşya yükseltiliyor; önce yükseltmeyi teslim al.",
        ),
    ),
    (
        "qfc_sale",
        (
            "Quantum Fluid Cores cannot be sold. You can recycle them in the Hyperforge (Assembly).",
            "Quantum Fluid Core satılamaz; Hyperforge'da (Assembly) geri dönüştürebilirsin.",
        ),
    ),
    (
        "fuel_full",
        (
            "Your P.E.T.'s fuel tank is full.",
            "P.E.T.'inin yakıt deposu dolu.",
        ),
    ),
    (
        "name_cooldown",
        (
            "You can only rename your Pilot once every 48 hours. (Your last name change: %DATETIME%)",
            "Pilotunun adını en fazla 48 saatte bir değiştirebilirsin. (Son ad değişikliğin: %DATETIME%)",
        ),
    ),
    (
        "name_banned",
        (
            "This Pilot name is not permitted.",
            "Bu Pilot adına izin verilmiyor.",
        ),
    ),
    (
        "subscribed",
        (
            "You have subscribed to this booster. It will be bought again automatically.",
            "Bu güçlendiriciye abone oldun; süresi bitmeden kendiliğinden yeniden alınacak.",
        ),
    ),
    (
        "subscription_ended",
        (
            "Your booster subscription has been cancelled.",
            "Güçlendirici aboneliğin sona erdi.",
        ),
    ),
    (
        "pet_already",
        (
            "This item is already equipped on your P.E.T.",
            "Bu eşya P.E.T.'inde zaten takılı.",
        ),
    ),
    (
        "pet_full",
        (
            "Your P.E.T. has no free slot for this item.",
            "P.E.T.'inde bu eşya için boş yuva yok.",
        ),
    ),
    (
        "incomplete_load",
        (
            "Some equipment were not available to be loaded into the saved configuration.",
            "Kayıtlı config'teki bazı eşyalar yüklenemedi (satılmış ya da başka gemide).",
        ),
    ),
    (
        "special_rocket_pvp",
        (
            "Special rockets cannot be used against players.",
            "Özel roketler oyunculara karşı kullanılamaz.",
        ),
    ),
    (
        "transfer_inventory",
        (
            "Some equipment cannot be equipped on the new ship and was moved to your inventory.",
            "Bazı eşyalar yeni gemiye takılamadığı için envantere kaldırıldı.",
        ),
    ),
    (
        "research_points",
        (
            "Not enough Research Points available.",
            "Yeterli araştırma puanı yok.",
        ),
    ),
    (
        "prerequisite",
        (
            "The prerequisites for the next level of this skill are not met.",
            "Bu yeteneğin sonraki seviyesinin ön koşulları karşılanmıyor.",
        ),
    ),
];

/// `inventory.forget`: the item's own records go with it.
fn forget(p: &mut Profile, iid: i64) {
    for k in [
        "item_level",
        "upgrade_level",
        "upgrade_paid",
        "unstable",
        "particle",
        "qfc",
        "resonators",
    ] {
        if let Some(m) = p.d.get_mut(k).and_then(Value::as_object_mut) {
            m.shift_remove(&iid.to_string());
        }
    }
}

/// `inventory.on_loan`: the Astral run's rented ships and items (`(ships, items)`).
fn on_loan(
    p: &Profile,
) -> (
    std::collections::HashSet<String>,
    std::collections::HashSet<i64>,
) {
    let r =
        p.d.get("pve")
            .and_then(|v| v.get("astral"))
            .and_then(|v| v.get("run"))
            .cloned()
            .unwrap_or(json!({}));
    let mut ships: std::collections::HashSet<String> = std::collections::HashSet::new();
    if let Some(sid) = r.get("sid").filter(|v| truthy(v)) {
        ships.insert(py_str(sid));
    }
    if r.get("inside").is_some_and(truthy)
        && let Some(a) = r
            .get("backup")
            .and_then(|b| b.get("active"))
            .filter(|v| !v.is_null())
    {
        ships.insert(py_str(a));
    }
    let mut items: std::collections::HashSet<i64> = std::collections::HashSet::new();
    for k in ["items", "inventory"] {
        for i in r.get(k).and_then(Value::as_array).into_iter().flatten() {
            if let Some(i) = i.as_i64() {
                items.insert(i);
            }
        }
    }
    (ships, items)
}

/// `loose_item`: an item with no ship slot that enters the inventory (drone and P.E.T. designs, P.E.T. gears and
/// protocols, Xeno Resonators).
fn loose_item(items: &ItemData, loot: &str) -> bool {
    items.e["drone_designs"].get(loot).is_some()
        || items.e["pet"]["designs"].get(loot).is_some()
        || items.ores.contains_key(loot)
        || items.o6["resonator"]["items"].get(loot).is_some()
        || matches!(pet_slot_for(loot), Some("gears") | Some("protocols"))
}

/// The ore's item name for an ore type (`ORES`).
fn ore_name(items: &ItemData, t: i64) -> String {
    items.e["ores"]["kinds"][t.to_string()]
        .as_str()
        .unwrap_or("")
        .to_string()
}

/// `loot_line`: the log line of `n` items received (`legacy_protocol.py`): its own item type (BAT laser, RL launcher, ROK
/// rocket ammo, LOT otherwise), and the client's text for the two mines that have no category text.
pub(crate) fn loot_line(items: &ItemData, loot: &str, n: i64) -> (&'static str, Value) {
    let code = match loot {
        "ammunition_mine_acm-01" => Some("ACM-1"),
        "ammunition_mine_empm-01" => Some("EMP-M01"),
        _ => None,
    };
    if let Some(c) = code {
        return items.legacy(&format!(
            "0|A|STM|log_msg_gather_mine_{}|%COUNT%|{n}|%TYPE%|{c}",
            if n == 1 { "s" } else { "p" }
        ));
    }
    let kind = if loot.starts_with("ammunition_laser_") {
        "BAT"
    } else if loot.starts_with("ammunition_rocketlauncher_") {
        "RL"
    } else if loot.starts_with("ammunition_rocket_") {
        "ROK"
    } else {
        "LOT"
    };
    items.legacy(&format!("0|LM|ST|{kind}|{loot}|{n}"))
}

/// `Profile.menu_status`'s ammunition branch (`combat_items.menu_status` and `technology.menu_status` return `None`
/// for ammo): the counter, the selection and the tooltip's `%COUNT%`.
pub(crate) fn ammo_menu_status(
    items: &ItemData,
    p: &Profile,
    menu: &Map<String, Value>,
    id: &str,
) -> Option<Map<String, Value>> {
    let mut st = menu.get(id)?.as_object().cloned()?;
    let n = p.ammo(id);
    st.insert("counterValue".into(), json!(n as i64));
    st.insert("counterStyle".into(), json!(if n > 0.0 { 4 } else { 1 }));
    st.insert("available".into(), json!(n > 0.0));
    st.insert("activatable".into(), json!(n > 0.0));
    let sel = combat_items::ammo_kind(items, id)
        .is_some_and(|k| p.d["selected"].get(k).and_then(Value::as_str) == Some(id));
    st.insert("selected".into(), json!(sel));
    let vis = st.get("visible").is_some_and(truthy) || n > 0.0;
    st.insert("visible".into(), json!(vis));
    for tip in ["toolTipSlotBar", "toolTipItemBar"] {
        let Some(lines) = st
            .get_mut(tip)
            .and_then(|t| t.get_mut("commandList"))
            .and_then(Value::as_array_mut)
        else {
            continue;
        };
        for line in lines {
            let Some(reps) = line
                .get_mut("wildCardReplacements")
                .and_then(Value::as_array_mut)
            else {
                continue;
            };
            for rep in reps {
                if rep.get("wildcard").and_then(Value::as_str) == Some("%COUNT%") {
                    // Python writes str(n): the field is a string
                    rep["replacement"] = json!((n as i64).to_string());
                }
            }
        }
    }
    Some(st)
}

/// The P.E.T. gear or protocol level prices (`pet.level_prices`).
fn level_prices<'a>(items: &'a ItemData, loot: &str) -> Option<&'a Vec<Value>> {
    let pet = &items.e["pet"];
    pet["gears"]
        .get(loot)
        .or_else(|| pet["protocols"].get(loot))
        .and_then(|i| i.get("price"))
        .and_then(Value::as_array)
}

/// `build_catalog` + `apply_prices`: the lists, the catalog, the Payment prices, the extra shop, the credit prices.
#[allow(clippy::type_complexity)]
fn build_catalog(
    responses: &Value,
    items: &Value,
    prices: &Value,
) -> (
    Map<String, Value>,
    Map<String, Value>,
    Map<String, Value>,
    Map<String, Value>,
    Map<String, Value>,
) {
    let mut lists: Map<String, Value> = Map::new();
    let mut catalog: Map<String, Value> = Map::new();
    let mut payment: Map<String, Value> = Map::new();
    let price_cfg = &items["payment_prices"];
    for e in responses["ShopItemListRequest"]
        .as_array()
        .into_iter()
        .flatten()
    {
        for m in e["response"].as_array().into_iter().flatten() {
            if m["_m"] != "ShopItemListCommand" {
                continue;
            }
            let category = m["category"].as_str().unwrap_or("").to_string();
            lists.entry(category.clone()).or_insert_with(|| m.clone());
            for it in m["itemList"].as_array().into_iter().flatten() {
                let loot = it["lootId"].as_str().unwrap_or("").to_string();
                catalog.entry(loot.clone()).or_insert_with(|| it.clone());
                if is_payment(it) {
                    let price = price_cfg["special"]
                        .get(&loot)
                        .or_else(|| price_cfg.get(&category))
                        .cloned()
                        .unwrap_or_else(|| price_cfg["default"].clone());
                    payment.entry(loot).or_insert(price);
                }
            }
        }
    }
    let mut extra_entry = Map::new();
    if let Some(extra) = items["extra_shop"].as_object() {
        for (category, rows) in extra {
            if category.starts_with('_') {
                continue;
            }
            let Some(rows) = rows.as_array() else {
                continue;
            };
            let Some(list) = lists.get_mut(category) else {
                continue;
            };
            for x in rows {
                let Some(loot) = x["lootId"].as_str() else {
                    continue;
                };
                extra_entry.insert(loot.to_string(), x.clone());
                let Some(tpl) = catalog.get(x["template"].as_str().unwrap_or("")).cloned() else {
                    continue;
                };
                if catalog.contains_key(loot) {
                    continue;
                }
                let is_credit = x.get("credits").is_some();
                let amount = if is_credit {
                    x["credits"].as_f64().unwrap_or(0.0)
                } else {
                    x["uridium"].as_f64().unwrap_or(0.0)
                };
                let mut item = tpl;
                if let Some(o) = item.as_object_mut() {
                    no_limit(o);
                    o.insert("lootId".into(), json!(loot));
                    o.insert("price".into(), json!([amount]));
                    o.insert(
                        "currency".into(),
                        json!(if is_credit { "virtual" } else { "real" }),
                    );
                    o.insert("isPaymentItem".into(), json!(0));
                    o.insert(
                        "cost".into(),
                        json!(format!(
                            "{} {}",
                            thousands(amount as i64),
                            if is_credit { "C." } else { "U." }
                        )),
                    );
                }
                if let Some(list) = list.get_mut("itemList").and_then(Value::as_array_mut) {
                    list.push(item.clone());
                }
                catalog.insert(loot.to_string(), item);
            }
        }
    }
    // P.E.T. fuel on the PET/GEAR tab, at the shortcut's unit price
    let fuel = "resource_pet-fuel";
    if !catalog.contains_key(fuel)
        && let (Some(list), Some(tpl)) = (
            lists.get_mut("petgear"),
            catalog.get("ammunition_rocketlauncher_ubr-100").cloned(),
        )
    {
        let f = &items["pet"]["fuel_buy"];
        let count = f["count"].as_f64().unwrap_or(1.0);
        let unit = f["uridium"].as_f64().unwrap_or(0.0) / count;
        let mut item = tpl;
        if let Some(o) = item.as_object_mut() {
            no_limit(o);
            o.insert("lootId".into(), json!(fuel));
            o.insert("category".into(), json!("petgear"));
            o.insert("price".into(), json!([unit]));
            o.insert("currency".into(), json!("real"));
            o.insert("cost".into(), json!(format!("{} U.", fmt_g(unit))));
        }
        if let Some(list) = list.get_mut("itemList").and_then(Value::as_array_mut) {
            list.push(item.clone());
        }
        catalog.insert(fuel.to_string(), item);
    }
    // market balance prices (data/prices.json)
    let mut credit = Map::new();
    if let Some(table) = prices["prices"].as_object() {
        for (loot, row) in table {
            let currency = row["currency"].as_str().unwrap_or("");
            let price = &row["price"];
            if currency == "C" {
                payment.shift_remove(loot);
                if let Some(it) = catalog.get_mut(loot) {
                    if is_payment(it) {
                        credit.insert(loot.clone(), price.clone());
                    } else if let Some(o) = it.as_object_mut() {
                        o.insert("price".into(), json!([price.as_f64().unwrap_or(0.0)]));
                        o.insert("currency".into(), json!("virtual"));
                        o.insert(
                            "cost".into(),
                            json!(format!(
                                "{} C.",
                                thousands(price.as_f64().unwrap_or(0.0) as i64)
                            )),
                        );
                    }
                }
            } else if payment.contains_key(loot) {
                payment.insert(loot.clone(), price.clone());
            } else if catalog.contains_key(loot)
                && extra_entry.contains_key(loot)
                && let Some(o) = catalog.get_mut(loot).and_then(Value::as_object_mut)
            {
                o.insert("price".into(), json!([price.as_f64().unwrap_or(0.0)]));
                o.insert("currency".into(), json!("real"));
                o.insert(
                    "cost".into(),
                    json!(format!(
                        "{} U.",
                        thousands(price.as_f64().unwrap_or(0.0) as i64)
                    )),
                );
            }
        }
    }
    // OpenOrbit's lists and catalog share the same item objects: a price applied to the catalog must show in the lists.
    for list in lists.values_mut() {
        if let Some(arr) = list.get_mut("itemList").and_then(Value::as_array_mut) {
            for it in arr.iter_mut() {
                let loot = it["lootId"].as_str().unwrap_or("").to_string();
                if let Some(c) = catalog.get(&loot) {
                    *it = c.clone();
                }
            }
        }
    }
    (lists, catalog, payment, extra_entry, credit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn data() -> (Shop, ItemData) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let data = GameData::new(dir.canonicalize().expect("data"), None);
        (
            Shop::load(&data).expect("shop"),
            ItemData::load(&data).expect("items"),
        )
    }

    #[test]
    fn derived_item_ids_are_stable() {
        let (shop, _) = data();
        let p = Profile::from_value("x.json", json!({}));
        let id = shop.item_id(&p, "resource_test");
        assert!((900_000_000..990_000_000).contains(&id));
        assert_eq!(id, shop.item_id(&p, "resource_test"));
        // a recorded id wins
        let p = Profile::from_value("x.json", json!({"item_id": {"resource_test": 42}}));
        assert_eq!(shop.item_id(&p, "resource_test"), 42);
    }

    #[test]
    fn inventory_item_fields() {
        let (shop, _) = data();
        let p = Profile::from_value(
            "x.json",
            json!({"items": {"10": "equipment_weapon_laser_lf-3"}, "upgrade_level": {"10": 3}}),
        );
        let (name, f) = shop.inv_item(&p, 10, "equipment_weapon_laser_lf-3", 1, 0, None);
        assert_eq!(name, "InventoryItemUpdatedCommand");
        assert_eq!(f["item"]["upgradeLevel"], 3);
        assert_eq!(f["item"]["itemId"], 10);
        assert_eq!(f["item"]["star"], 0);
        assert_eq!(f["item"]["isNew"], false);
    }

    #[test]
    fn drones_in_space() {
        let (shop, items) = data();
        let p = Profile::from_value(
            "x.json",
            json!({
                "pilot": {"userId": 7}, "formation": 0,
                "drones": [{"uid": 9, "lootId": "drone_flax", "level": 2}],
                "items": {"5": "drone_designs_havoc"},
                "ships": {"1": {"lootId": "ship_goliath", "active_config": "1",
                                "drone_design": {"1": {"9": {"design": 5}}}}},
                "active_ship": "1",
            }),
        );
        let msgs = shop.drone_msgs(&items, &p);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].0, "LegacyModule");
        assert_eq!(msgs[0].1["message"], "0|n|d|7|0|1|2|1|0");
    }
}
