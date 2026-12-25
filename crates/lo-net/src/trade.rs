//! Ore trade and the station's repair (`world.trade_info`, `sell_ore`, `trade_palladium`, `instant_repair`; `pet.trade_*`): at the
//! refinery, at the trader in 5-2, anywhere with the HM-7 drone or the P.E.T.'s cargo trader.
//!
//! Not ported yet: the sale in one's own battle station (`cbs.py`) and at the station of Low Orbit.

use crate::Session;
use lo_game::bundles::Msg;
use lo_game::combat_items::HM7;
use lo_game::{assets, extras, kill, pet, world};
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering::SeqCst;

const TRADE_STATION: i64 = 1;
const TRADE_DRONE: i64 = 2;
const TRADE_PET: i64 = 3;
/// At the clan's own battle station.
const TRADE_CLAN: i64 = 4;
const TRADE_PIRATE: i64 = 5;
const PALLADIUM: i64 = 8;
/// 5-2: its trader pays more and takes palladium.
const PIRATE_MARKET: i64 = 92;
const PIRATE_PRICE: f64 = 1.05;
/// The P.E.T.'s gears: cargo trader and passive.
const TRADE_POD: i64 = 8;
const PASSIVE: i64 = 1;
/// The client's icon of the trade cooldown (`petBuffs`).
const TRADE_BUFF: i64 = 3;

#[derive(Default)]
pub(crate) struct Trade {
    /// Ore was sold at the station: the window closes with the next move.
    sold: bool,
    /// The P.E.T.'s cargo trader is open, and its fuel paid.
    pet: bool,
    paid: bool,
    /// The P.E.T. is locked until then.
    locked: Option<f64>,
}

fn cmd(name: &str, f: Value) -> Msg {
    (name.to_string(), f)
}

impl Session {
    /// `at_station`, and whether trading is possible there (`at_trade`).
    async fn at_trade(&self) -> bool {
        let Some(at) = self.map_pos().await else {
            return false;
        };
        let game = &self.game;
        let (faction, map_id) = {
            let p = game.lock();
            let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
            (p.d["pilot"]["factionId"].as_i64(), map_id)
        };
        let f = |s: &Value, k: &str| s[k].as_f64().unwrap_or(0.0);
        let station = game.templates.station(&game.links, map_id, faction);
        let home = station.filter(|s| s["type"].as_i64() == faction);
        home.is_some_and(|s| {
            (at.x - f(&s, "posX")).hypot(at.y - f(&s, "posY")) <= f(&s, "peaceRadius")
        }) || self
            .station_assets
            .as_ref()
            .is_some_and(|a| a.near_tip(at.x, at.y, "ttip_ore_trade").is_some())
    }

    fn hm7_ready(&self, p: &mut Profile) -> bool {
        extras::owned(p, HM7) && extras::uses(&self.game.items, p, HM7) > 0
    }

    /// The trade drone's icon opens the window.
    pub(crate) async fn drone_trade(&mut self) {
        if self.hm7_ready(&mut self.game.lock()) {
            let info = self.trade_info().await;
            self.reply(vec![info]);
        }
    }

    fn pet_trade(&self) -> bool {
        self.trade.pet && self.pet_active.load(SeqCst)
    }

    /// Where a sale happens now, and the prices there.
    async fn market(&mut self) -> (Option<i64>, BTreeMap<i64, i64>) {
        let at_trade = self.at_trade().await;
        let clan = if at_trade { None } else { self.station_trade() };
        let game = self.game.clone();
        let mut p = game.lock();
        let honor = num(&p.d["pilot"]["honourPoints"]).unwrap_or(0.0) as i64;
        let mods = game.mods(&mut p, &mut self.rng, lo_core::pytime::now());
        // Team Deathmatch's company reward
        let bonus = mods.get("ore_price").and_then(num).unwrap_or(0.0);
        let mut prices = world::ore_prices(&game.items, &game.settings, honor);
        let mut raise = |k: f64| {
            for v in prices.values_mut() {
                *v = (*v as f64 * k) as i64;
            }
        };
        if bonus != 0.0 {
            raise(1.0 + bonus);
        }
        if let Some(k) = clan {
            raise(k);
        }
        let pirate = at_trade && p.d["position"]["mapId"].as_i64() == Some(PIRATE_MARKET);
        if pirate {
            raise(PIRATE_PRICE);
        }
        let hm7 = self.hm7_ready(&mut p);
        let kind = if pirate {
            Some(TRADE_PIRATE)
        } else if at_trade {
            Some(TRADE_STATION)
        } else if clan.is_some() {
            Some(TRADE_CLAN)
        } else if self.pet_trade() {
            Some(TRADE_PET)
        } else {
            hm7.then_some(TRADE_DRONE)
        };
        (kind, prices)
    }

    /// `trade_info`: the trade window's prices.
    pub(crate) async fn trade_info(&mut self) -> Msg {
        let (kind, prices) = self.market().await;
        let game = &self.game;
        let rate = game.items.e["ores"]["palladium_energy"]
            .as_i64()
            .unwrap_or(15);
        let charges = match kind {
            Some(TRADE_DRONE) => extras::charges(&game.items, &mut game.lock(), HM7),
            _ => 0,
        };
        let rate = if kind == Some(TRADE_PIRATE) { rate } else { -1 };
        world::trade_info(&prices, kind.unwrap_or(0), rate, charges)
    }

    /// `sell_ore`.
    pub(crate) async fn sell_ore(&mut self, f: &Value) {
        let m = &f["toSell"];
        let t = m["oreType"]["typeValue"].as_i64();
        let n = num(&m["count"]).unwrap_or(0.0) as i64;
        if t == Some(PALLADIUM) {
            return self.trade_palladium(n).await;
        }
        let (kind, prices) = self.market().await;
        let at_trade = matches!(kind, Some(TRADE_STATION | TRADE_PIRATE));
        let game = self.game.clone();
        let have = t.map_or(0, |t| game.lock().ore_count(t) as i64);
        let price = t.and_then(|t| prices.get(&t)).copied();
        let (Some(kind), Some(mut price), Some(t), true) = (kind, price, t, n > 0 && n <= have)
        else {
            let shown = t.map_or_else(|| "None".to_string(), |t| t.to_string());
            let at = if at_trade { "True" } else { "False" };
            game.log(&format!(
                "   no sale: type {shown} x{n} (held {have}, at the station {at})"
            ));
            return;
        };
        let now = lo_core::pytime::now();
        let mut msgs = Vec::new();
        if kind == TRADE_PET {
            let fuel = self.trade_fuel();
            let mut p = game.lock();
            if !self.trade.paid {
                let held = pet::fuel(&p);
                if held < fuel {
                    game.log(&format!(
                        "   P.E.T. sale did not happen: not enough fuel ({} < {})",
                        held as i64, fuel as i64
                    ));
                    drop(p);
                    return self.reply(vec![self.legacy("0|A|STM|msg_pet_no_fuel_to_activate")]);
                }
                // once for as long as the window is open
                self.trade.paid = true;
                p.d["pet"]["fuel"] = json!((held - fuel).max(0.0));
                p.mark_dirty();
                msgs.push(pet::fuel_msg(&game.items, &p));
            }
            let bonus = pet::gear_value(&game.items, &mut p, TRADE_POD, "trade_bonus");
            price = (price as f64 * (1.0 + bonus)) as i64;
        }
        let credits = n * price;
        let name = self.ore_name(t);
        {
            let mut p = game.lock();
            if kind == TRADE_DRONE {
                let left = extras::use_extra(&game.items, &mut p, HM7, 1);
                game.log(&format!("   sale with HM-7 (left {left})"));
            }
            let totals = p.add_ores(&[(t, -n)], &game.settings);
            msgs.push(cmd(
                "AttributeOreCountUpdateCommand",
                json!({"oreCountList": totals}),
            ));
            let gain = kill::Amounts {
                credits,
                ..Default::default()
            };
            let reason = world::ore_desc(t);
            let tot = game
                .kills
                .gain_counted(&mut p, &game.bank, gain, Some(&reason), "", n);
            let uid = p.user_id().unwrap_or(0);
            msgs.extend(kill::reward_msgs(&game.items, uid, &tot, &gain));
            msgs.push(self.ore_pack(&mut p, &[t]));
        }
        let mut sold = serde_json::Map::new();
        sold.insert("ore".into(), json!(t));
        sold.insert("amount".into(), json!(n));
        msgs.extend(self.progress(vec![("sell".to_string(), sold)], now));
        if kind == TRADE_DRONE {
            // the last use spent: the icon goes off at once
            msgs.extend(self.menu_items(&mut game.lock(), &[HM7], now));
        }
        self.reply(msgs);
        self.drain_events();
        self.trade.sold |= at_trade;
        game.log(&format!("   sold: {name} x{n} = {credits} credits"));
    }

    /// `trade_palladium`: 15 for one gate energy at the trader in 5-2; the rest stays in the hold.
    pub(crate) async fn trade_palladium(&mut self, n: i64) {
        let at_trade = self.at_trade().await;
        let game = self.game.clone();
        let rate = game.items.e["ores"]["palladium_energy"]
            .as_i64()
            .unwrap_or(15);
        let mut msgs = Vec::new();
        let units = {
            let mut p = game.lock();
            let there = at_trade && p.d["position"]["mapId"].as_i64() == Some(PIRATE_MARKET);
            let units = n.min(p.ore_count(PALLADIUM) as i64).div_euclid(rate);
            if !there || units <= 0 {
                let there = if there { "True" } else { "False" };
                game.log(&format!(
                    "   Palladium exchange did not happen: {n} (at the 5-2 trader: {there})"
                ));
                return;
            }
            let totals = p.add_ores(&[(PALLADIUM, -units * rate)], &game.settings);
            msgs.push(cmd(
                "AttributeOreCountUpdateCommand",
                json!({"oreCountList": totals}),
            ));
            let energy = p.d["gates"]["energy"].as_i64().unwrap_or(0) + units;
            p.d["gates"]["energy"] = json!(energy);
            p.mark_dirty();
            msgs.push(self.legacy(&if units == 1 {
                "0|A|STM|log_msg_gather_extra-energy_s_collected".to_string()
            } else {
                format!("0|A|STM|log_msg_gather_extra-energy_p_collected|%COUNT%|{units}")
            }));
            msgs.push(self.ore_pack(&mut p, &[PALLADIUM]));
            units
        };
        let mut sold = serde_json::Map::new();
        sold.insert("ore".into(), json!(PALLADIUM));
        sold.insert("amount".into(), json!(units * rate));
        msgs.extend(self.progress(vec![("sell".to_string(), sold)], lo_core::pytime::now()));
        self.reply(msgs);
        self.drain_events();
        game.log(&format!(
            "   Palladium x{} -> {units} gate energy",
            units * rate
        ));
    }

    /// `instant_repair`: ten coupons at the repair station for a full hull.
    pub(crate) async fn instant_repair(&mut self, f: &Value) {
        let game = self.game.clone();
        let at = self.map_pos().await;
        let id = f["repairAssetId"].as_i64();
        let (hp, max, coupons) = {
            let p = game.lock();
            let ship = |k: &str| num(&p.d["ship"][k]).unwrap_or(0.0);
            let coupons = p.d["gates"]["voucher"].as_i64().unwrap_or(0);
            (ship("hitPoints"), ship("hitMax"), coupons)
        };
        let near = at.zip(self.station_assets.as_ref()).and_then(|(at, a)| {
            a.near_tip(at.x, at.y, "ttip_instant_repair")
                .filter(|x| Some(*x) == id)
        });
        let Some(asset) = near.filter(|_| hp > 0.0) else {
            game.log("   no instant repair: repair station not nearby");
            return;
        };
        let hint = |s: &Session, n: i64| {
            let a = s.station_assets.as_ref();
            a.map(|a| a.asset_msg(asset, "ttip_instant_repair", true, n))
        };
        if hp >= max || coupons < assets::REPAIR_VOUCHERS {
            let why = if hp >= max { "hull full" } else { "no coupon" };
            game.log(&format!("   instant repair did not happen: {why}"));
            return self.reply(hint(self, coupons).into_iter().collect());
        }
        let left = coupons - assets::REPAIR_VOUCHERS;
        {
            let mut p = game.lock();
            p.d["gates"]["voucher"] = json!(left);
            p.mark_dirty();
        }
        let mut msgs = self.heal(max - hp, 0.0);
        msgs.push(self.legacy("0|A|STM|repair_voucher_used"));
        msgs.extend(hint(self, left));
        self.reply(msgs);
        game.log(&format!(
            "   instant repair: +{} HP (coupons left {left})",
            (max - hp) as i64
        ));
    }

    /// The ship moves: the station's trade window closes after a sale, the P.E.T.'s in any case.
    pub(crate) fn trade_moved(&mut self) {
        self.trade_close();
        if std::mem::take(&mut self.trade.sold) {
            self.reply(vec![self.legacy("0|UI|W|MIW|ore_trade")]);
        }
    }

    // ------------------------------------------------------------ the P.E.T.'s cargo trader
    /// A sale's fuel, paid once.
    fn trade_fuel(&self) -> f64 {
        let game = &self.game;
        let mut p = game.lock();
        let fuel = pet::gear_value(&game.items, &mut p, TRADE_POD, "trade_fuel");
        let saved = pet::proto(&game.items, &mut p, "fuel");
        fuel * (1.0 + saved) * game.settings.multiplier("pet_fuel", None)
    }

    /// Whether the cargo trader answers a gear's shortcut instead of `pet.select`.
    pub(crate) fn trade_gear(&mut self, gear: i64) -> bool {
        if self.pet_trade() && gear != TRADE_POD {
            // another gear ends the trade too
            self.trade_close();
            return true;
        }
        let now = lo_core::pytime::now();
        let game = self.game.clone();
        if let Some(until) = self.trade.locked.filter(|t| now < *t) {
            game.log(&format!(
                "   P.E.T. locked: trade cooldown ({} s)",
                (until - now) as i64
            ));
            self.reply(vec![pet::select_msg(&game.lock())]);
            return true;
        }
        if gear != TRADE_POD {
            return false;
        }
        let (fuel, held) = (self.trade_fuel(), pet::fuel(&game.lock()));
        if held < fuel {
            game.log(&format!(
                "   cargo trader could not be selected: not enough fuel ({} < {})",
                held as i64, fuel as i64
            ));
            let select = pet::select_msg(&game.lock());
            self.reply(vec![
                select,
                self.legacy("0|A|STM|msg_pet_no_fuel_to_activate"),
            ]);
            return true;
        }
        false
    }

    /// The cargo trader was selected: its window opens.
    pub(crate) async fn trade_open(&mut self) {
        self.trade.pet = true;
        self.trade.paid = false;
        let info = self.trade_info().await;
        self.reply(vec![cmd("PetTradeWindowShowCommand", json!({})), info]);
    }

    /// `trade_close`: the P.E.T. goes away and stays locked for the gear's cooldown.
    pub(crate) fn trade_close(&mut self) {
        let open = self.pet_trade();
        self.trade.pet = false;
        if !open {
            return;
        }
        self.trade.paid = false;
        let now = lo_core::pytime::now();
        let game = self.game.clone();
        let (cool, select, heat, id) = {
            let mut p = game.lock();
            let cool = pet::gear_value(&game.items, &mut p, TRADE_POD, "cooldown_sec");
            p.d["pet"]["gear"] = json!(PASSIVE);
            if cool > 0.0 {
                if !p.d["pet"]["cd"].is_object() {
                    p.d["pet"]["cd"] = json!({"ready": {}});
                }
                p.d["pet"]["cd"]["trade_ready"] = json!(now + cool);
            }
            p.mark_dirty();
            let heat = pet::heat_msg_for(&game.items, &mut p, now, false);
            (cool, pet::select_msg(&p), heat, pet::uid(&p))
        };
        self.trade.locked = (cool > 0.0).then_some(now + cool);
        if let Some(link) = &self.map {
            let player = link.player;
            let _ = link
                .handle
                .try_send(lo_world::MapCmd::PetDeactivate { player });
        }
        self.pet_active.store(false, SeqCst);
        self.pet_shooting = None;
        let mut msgs = vec![heat];
        msgs.extend(self.ship_stats(&mut game.lock(), now));
        msgs.push(select);
        msgs.extend(self.trade_block(now));
        // the window keeps the P.E.T., the lock's icon sits on it: only the unit goes
        msgs.push(cmd("ShipRemoveCommand", json!({"userId": id})));
        self.reply(msgs);
        game.log(&format!(
            "   trade ended: P.E.T. locked for {} s",
            cool as i64
        ));
    }

    /// `trade_block_msgs`: the locked P.E.T. window with the time left.
    fn trade_block(&self, now: f64) -> Vec<Msg> {
        let Some(until) = self.trade.locked else {
            return Vec::new();
        };
        vec![
            cmd(
                "PetBlockUICommand",
                json!({"blocked": true, "blockAll": true}),
            ),
            cmd(
                "PetBuffCommand",
                json!({"effectAction": 0, "effectId": TRADE_BUFF, "addingParameters": [(until - now) as i64]}),
            ),
        ]
    }

    /// A map was loaded: the lock survives a new login, and the client asks for it again.
    pub(crate) fn trade_ready(&mut self) {
        let now = lo_core::pytime::now();
        let until = num(&self.game.lock().d["pet"]["cd"]["trade_ready"]);
        self.trade.locked = until.filter(|t| *t > now);
        self.trade.pet = false;
        self.reply(self.trade_block(now));
    }

    pub(crate) fn trade_locked(&self, now: f64) -> bool {
        self.trade.locked.is_some_and(|t| now < t)
    }

    pub(crate) fn trade_tick(&mut self, now: f64) {
        if self.trade.locked.is_none_or(|t| now < t) {
            return;
        }
        self.trade.locked = None;
        if let Some(cd) = self.game.lock().d["pet"]["cd"].as_object_mut() {
            cd.remove("trade_ready");
        }
        self.reply(vec![
            cmd(
                "PetBlockUICommand",
                json!({"blocked": false, "blockAll": false}),
            ),
            cmd(
                "PetBuffCommand",
                json!({"effectAction": 1, "effectId": TRADE_BUFF, "addingParameters": []}),
            ),
        ]);
        self.game.log("   P.E.T. trade cooldown ended");
    }
}
