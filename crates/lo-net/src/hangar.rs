//! Another ship: chosen in the hangar, a new appearance, or brought by the ship warp (`game.py`, `world.reload_ship`, `ship_warp.py`).

use super::*;
use lo_core::pytime::now as clock;
use std::sync::atomic::Ordering::SeqCst;

/// `ship_warp.COUNTDOWN`, in seconds.
const COUNTDOWN: i64 = 10;
const VOUCHER: &str = "resource_jumpvoucher";
const URIDIUM: i64 = 200;

/// `Warp.busy`: a warp that counts down.
pub(crate) struct Warp {
    ship: String,
    pay: Option<(String, i64)>,
    since: f64,
    from: lo_world::Pos,
    /// The seconds last announced.
    left: i64,
}

fn not_allowed() -> Msg {
    ("ShipWarpNotAllowedCommand".to_string(), json!({}))
}

impl Session {
    /// `world.in_station`: docked, alive, out of combat; with no map loaded too.
    pub(crate) fn docked(&self) -> bool {
        match (&self.map, self.equip_ready) {
            (None, _) => true,
            (Some(_), Some(ready)) => ready,
            // right after a reload, before the first look at the surroundings
            (Some(_), None) => self.at_station(&self.game.lock()),
        }
    }

    /// `world.reload_msgs`: the ship and the map's objects. The client clears its map and answers `ReadyRequest`, which announces the rest.
    pub(crate) fn reload_client(&mut self) -> std::io::Result<()> {
        let game = self.game.clone();
        let seed = &game.templates.entry["seed"];
        let msgs = {
            let mut p = game.lock();
            let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            let w = game.world(seed, clock());
            let ship = bundles::gemi(&w, &mut p).into_iter();
            let map = game
                .templates
                .world_msgs(&game.links, map_id, "entry", None);
            let objects = map.into_iter().filter(|(n, _)| n == "AssetCreateCommand");
            ship.chain(objects).collect::<Vec<Msg>>()
        };
        self.map_ready.store(false, SeqCst);
        self.map_pending = true;
        self.write(game.encode_msgs(msgs))
    }

    /// `world.reload_ship`; `at`: the new ship's place on this map.
    async fn reload_ship(&mut self, at: Option<(f64, f64)>) -> std::io::Result<()> {
        self.stop_repair().await;
        let pos = match at {
            Some((x, y)) => Some(lo_world::Pos::new(x, y)),
            None => self.map_pos().await,
        };
        *self.attack.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let (Some(pos), Some(link)) = (pos, &self.map) {
            let (hp, shield) = {
                let mut p = self.game.lock();
                p.d["position"]["x"] = json!(pos.x as i64);
                p.d["position"]["y"] = json!(pos.y as i64);
                p.mark_dirty();
                let n = |k: &str| p.d["ship"][k].as_f64().unwrap_or(0.0) as i64;
                (n("hitPoints"), n("shield"))
            };
            let _ = link.handle.try_send(lo_world::MapCmd::Respawn {
                player: link.player,
                pos: lo_world::Pos::new(pos.x.trunc(), pos.y.trunc()),
                hp,
                shield,
                protection_sec: 0.0,
            });
        }
        self.reload_client()
    }

    /// `HangarShipActivateShipRequest`: only at the station; the pilot goes to where the new ship was left.
    pub(crate) async fn hangar_activate(&mut self, sid: &str) -> std::io::Result<()> {
        let game = self.game.clone();
        let docked = self.docked();
        let now = clock();
        let place = |p: &Profile| {
            let k = &p.d["position"];
            let n = |k: &Value| k.as_f64().unwrap_or(0.0);
            (k["mapId"].as_i64().unwrap_or(1), n(&k["x"]), n(&k["y"]))
        };
        let (msgs, changed, here, there) = {
            let mut p = game.lock();
            let here = place(&p);
            let (msgs, changed) = game.shop.activate(
                &game.items,
                &game.ship_modules,
                &game.skill_tree,
                &game.settings,
                Some(&game.cal),
                &game.links,
                &mut p,
                &mut self.rng,
                sid,
                docked,
                true,
                now,
                &|s| game.log(s),
            );
            (msgs, changed, here, place(&p))
        };
        self.send_bundle(msgs, "hangar: activate ship").await?;
        if !changed || self.map.is_none() {
            return Ok(());
        }
        self.uncloak("lost_invisible_attack", now);
        if there.0 == here.0 {
            let at = (there != here).then_some((there.1, there.2));
            return self.reload_ship(at).await;
        }
        self.change_map(there.0, there.1, there.2, false, now).await;
        Ok(())
    }

    /// `HangarShipChangeShipModelRequest`: the active ship has another appearance.
    pub(crate) async fn hangar_model(&mut self) -> std::io::Result<()> {
        if self.map.is_none() {
            return Ok(());
        }
        self.reload_ship(None).await
    }

    fn warp_price(&self) -> i64 {
        // `Profile.premium`: every player is Premium
        let game = &self.game;
        let off = game.items.e["shop_discount"]["premium_rate"].as_f64();
        let price = game.settings.price("service_price", URIDIUM, Some("warp"));
        (price as f64 * (1.0 - off.unwrap_or(0.0))).round_ties_even() as i64
    }

    /// `Warp.window`: the ships that can come, and what it costs.
    pub(crate) fn warp_window(&self) -> Vec<Msg> {
        let game = &self.game;
        let near = self.map.is_some() && self.docked();
        let pay = if near { 0 } else { self.warp_price() };
        let p = game.lock();
        let ships = event_systems::EventSystems::warp_ships(&p);
        if ships.is_empty() {
            return vec![game.items.stm("msg_swnoactiveships", &[]), not_allowed()];
        }
        let home = p.d["position"]["mapId"].as_i64().unwrap_or(1);
        let rows: Vec<Value> = ships
            .iter()
            .map(|sid| {
                let s = p.ship(Some(sid));
                let id: i64 = sid.parse().unwrap_or(0);
                json!({"_": "ShipWarpModule", "shipId": id, "typeId": s["lootId"],
                       "shipDesignName": s["design"].as_str().unwrap_or(""), "uridiumPrice": pay,
                       "voucherPrice": i64::from(!near), "hangarId": id, "hangarName": "",
                       "mapId": s["position"]["mapId"].as_i64().unwrap_or(home)})
            })
            .collect();
        let uridium = p.d["pilot"]["uridium"].as_f64().unwrap_or(0.0) as i64;
        vec![(
            "ShipWarpWindowCommand".to_string(),
            json!({"jumpVoucherCount": p.resource(VOUCHER) as i64, "uridium": uridium,
                   "isNearSpacestation": near, "ships": rows}),
        )]
    }

    fn warp_refused(&self, key: &str) -> Vec<Msg> {
        self.game.log(&format!("   warp refused: {key}"));
        vec![self.game.items.stm(key, &[]), not_allowed()]
    }

    fn warp_countdown(&self, left: i64) -> Msg {
        let items = &self.game.items;
        if left == 1 {
            items.stm("msg_swcountdown_s", &[])
        } else {
            items.stm("msg_swcountdown_p", &[("%SECONDS%", left.to_string())])
        }
    }

    /// `Warp.warp` (`ShipWarpRequest`).
    pub(crate) async fn warp_request(&mut self, sid: &str) -> Vec<Msg> {
        let game = self.game.clone();
        let now = clock();
        let known =
            event_systems::EventSystems::warp_ships(&game.lock()).contains(&sid.to_string());
        if !known {
            return self.warp_refused("msg_swnoactiveships");
        }
        if self.warp.is_some() {
            return Vec::new();
        }
        let map_id = game.lock().d["position"]["mapId"].as_i64().unwrap_or(0);
        let from = match game.links.parked(map_id) {
            true => self.map_pos().await,
            false => None,
        };
        let Some(from) = from else {
            return self.warp_refused("msg_swnotallowed_map");
        };
        let calm = game.items.e["out_of_combat_sec"].as_f64().unwrap_or(5.0);
        if now - self.last_combat() < calm {
            return self.warp_refused("msg_swnotallowed_fight");
        }
        let pay = if self.docked() {
            None
        } else if game.lock().resource(VOUCHER) >= 1.0 {
            Some((VOUCHER.to_string(), 1))
        } else {
            Some(("currency_uridium".to_string(), self.warp_price()))
        };
        let need = pay.iter().cloned().collect();
        if !lo_game::inventory::missing(&game.items, &game.lock(), &need).is_empty() {
            return vec![self.no_uridium(), not_allowed()];
        }
        let cost = pay
            .as_ref()
            .map_or("free".to_string(), |(k, n)| format!("{{'{k}': {n}}}"));
        game.log(&format!("   warp started: shipId {sid} ({cost})"));
        self.warp = Some(Warp {
            ship: sid.to_string(),
            pay,
            since: now,
            from,
            left: COUNTDOWN,
        });
        vec![
            ("ShipWarpWindowCloseCommand".to_string(), json!({})),
            game.items.stm("msg_swstarted", &[]),
            self.warp_countdown(COUNTDOWN),
        ]
    }

    fn no_uridium(&self) -> Msg {
        let what = [("%CURRENCY%", "Uridium".to_string())];
        self.game.items.stm("ttip_currency_missing", &what)
    }

    /// The countdown, then the ship.
    pub(crate) async fn warp_tick(&mut self, now: f64) -> std::io::Result<()> {
        let Some(w) = &mut self.warp else {
            return Ok(());
        };
        let left = COUNTDOWN - (now - w.since) as i64;
        if left > 0 {
            if left < w.left {
                w.left = left;
                let msg = self.warp_countdown(left);
                self.reply(vec![msg]);
            }
            return Ok(());
        }
        let Some(w) = self.warp.take() else {
            return Ok(());
        };
        // the countdown belongs to the map where it began
        let Some(pos) = self.map_pos().await else {
            return Ok(());
        };
        let (msgs, changed) = self.warp_finish(w, pos, now);
        self.send_bundle(msgs, "ship teleport").await?;
        if changed {
            self.reload_ship(None).await?;
        }
        Ok(())
    }

    /// `Warp.finish`: the messages, and whether the ship changed.
    fn warp_finish(&mut self, w: Warp, pos: lo_world::Pos, now: f64) -> (Vec<Msg>, bool) {
        let game = self.game.clone();
        let canceled = || ("ShipWarpCanceledCommand".to_string(), json!({}));
        let attacked = self.last_combat() > w.since;
        if attacked || (pos.x - w.from.x).abs() + (pos.y - w.from.y).abs() > 5.0 {
            let why = if attacked { "attack" } else { "movement" };
            game.log(&format!("   warp canceled: {why}"));
            return (
                vec![game.items.stm("msg_swblocked", &[]), canceled()],
                false,
            );
        }
        let need: Vec<(String, i64)> = w.pay.into_iter().collect();
        let spent = lo_game::inventory::spend(
            &game.items,
            &mut game.lock(),
            &need,
            "balance_ship_warp_completed",
            "",
        );
        let Some(spent) = spent else {
            return (vec![self.no_uridium(), canceled()], false);
        };
        let changed = game
            .shop
            .activate(
                &game.items,
                &game.ship_modules,
                &game.skill_tree,
                &game.settings,
                Some(&game.cal),
                &game.links,
                &mut game.lock(),
                &mut self.rng,
                &w.ship,
                true,
                false,
                now,
                &|s| game.log(s),
            )
            .1;
        if !changed {
            return (vec![canceled()], false);
        }
        self.uncloak("lost_invisible_attack", now);
        let mut p = game.lock();
        let loot = p.ship(None)["lootId"].as_str().unwrap_or("").to_string();
        let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
        ranks::note(
            &mut p,
            &format!("ship_warp_completed_{map_id}"),
            &loot,
            0,
            None,
        );
        let mut msgs = vec![(
            "ShipWarpCompletedCommand".to_string(),
            json!({"currentShipLootId": loot}),
        )];
        if !need.is_empty() {
            let ctx = templates::Ctx {
                items: &game.items,
                maps: &game.links,
                markers: &game.markers,
                cal: &game.cal,
                settings: &game.settings,
                now,
                hook: &|_| None,
                daily: None,
            };
            let loots: Vec<String> = need.into_iter().map(|(k, _)| k).collect();
            msgs.extend(lo_game::inventory::update_msgs(
                &game.shop,
                &game.ship_modules,
                &ctx,
                &self.menu,
                &mut p,
                &mut self.rng,
                &loots,
                &spent,
            ));
        }
        msgs.push(game.shop.ships_cmd(
            &game.items,
            &game.ship_modules,
            &game.settings,
            &mut p,
            &mut self.rng,
            now,
        ));
        (msgs, true)
    }
}
