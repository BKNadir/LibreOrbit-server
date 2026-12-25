//! Vortex of Greed in a session (`vortex.py`): the portal in X-1, its map, the boxes of Stellar Coins, the evacuation zones and the exchange
//! shop. The rules are `lo_game::vortex`; the session on the map runs as a mode's visit (`modes`).

use crate::Session;
use lo_core::EntityId;
use lo_game::bundles::Msg;
use lo_game::mode_run::{Act, Coins};
use lo_game::vortex::ZONE_TYPE;
use lo_game::vortex_run::Raid;
use lo_world::{MapCmd, OutPacket, Pos};
use serde_json::{Value, json};

/// The evacuation zone's effect (`VisualModifierCommand`).
const EXIT_AREA: i64 = 142;

fn zone_effect(id: EntityId, radius: Option<&Value>) -> Value {
    json!({"userId": id.0, "modifier": EXIT_AREA, "attribute": radius.cloned().unwrap_or(json!(0)), "additionalAttribute": "",
           "count": i64::from(radius.is_some()), "activated": radius.is_some()})
}

impl Session {
    /// `portal_window`: to the map if a session is open.
    pub(crate) async fn raid_portal(&mut self, now: f64) {
        let game = self.game.clone();
        let v = &game.vortex;
        let size = game.links.map_size(v.map());
        let to = v.enter(&game.lock(), &game.settings, size, &mut self.rng, now);
        match to {
            Ok(at) => self.mode_jump(v.map(), Some(at), now).await,
            Err(act) => self.mode_acts(vec![*act], now).await,
        }
    }

    /// `attach`: the session begins, or the pilot who came at a closed hour goes home.
    pub(crate) fn raid_enter(&mut self, map_id: i64, now: f64) -> (Vec<Act>, Option<Raid>) {
        let game = self.game.clone();
        if map_id != game.vortex.map() {
            return (Vec::new(), None);
        }
        let (w, h) = game.links.map_size(map_id);
        let size = (w as f64, h as f64);
        let mut p = game.lock();
        match game
            .vortex
            .arrive(&mut p, &game.cal, &game.settings, size, now)
        {
            Some((acts, run)) => (acts, Some(run)),
            None => {
                let faction = p.d["pilot"]["factionId"].as_i64();
                let home = lo_game::extra_portals::home_map(faction);
                (vec![Act::Home(home, 3.0)], None)
            }
        }
    }

    /// Once a second: Vanguard goes with the event.
    pub(crate) fn raid_tick(&mut self, now: f64) {
        let game = self.game.clone();
        let running = self.mode_visit.as_ref().is_some_and(|v| v.raid);
        let said = game.vortex.tick(&mut game.lock(), &game.cal, running, now);
        if let Some(line) = said {
            game.log(&line);
        }
    }

    // ------------------------------------------------------------ the boxes
    pub(crate) fn coin_box(&mut self, c: Coins, now: f64) {
        let (Some(v), Some(link)) = (&mut self.mode_visit, &self.map) else {
            return;
        };
        let hash = format!("VOG-{:08x}", self.rng.randint(0, 0xffff_ffff));
        let _ = link.handle.try_send(MapCmd::AddBox {
            hash: hash.clone(),
            tip: c.tip.clone(),
            pos: Pos::new(c.at.0, c.at.1),
            end_time: Some(now + c.life as f64),
        });
        v.coins.insert(hash, c);
    }

    /// The boxes of the wave before that nobody took.
    pub(crate) fn coins_gone(&mut self, units: &[u64]) {
        let (Some(v), Some(link)) = (&mut self.mode_visit, &self.map) else {
            return;
        };
        let gone = |c: &Coins| units.contains(&c.unit);
        let old = v.coins.iter().filter(|(_, c)| gone(c));
        let old: Vec<String> = old.map(|(h, _)| h.clone()).collect();
        v.coins.retain(|_, c| !gone(c));
        let _ = link.handle.try_send(MapCmd::DropBoxes(old));
    }

    pub(crate) fn is_coin_box(&self, hash: &str) -> bool {
        let v = self.mode_visit.as_ref();
        v.is_some_and(|v| v.coins.contains_key(hash))
    }

    pub(crate) fn collect_coins(&mut self, hash: &str) -> Vec<Msg> {
        let v = self.mode_visit.as_mut();
        let taken = v.and_then(|v| {
            v.coins
                .remove(hash)
                .map(|c| v.rules().collect(c.unit, c.amount))
        });
        taken.unwrap_or_default()
    }

    // ------------------------------------------------------------ the zones
    /// `add_zone`: an invisible ship that carries the zone's effect.
    pub(crate) async fn raid_zone(&mut self, at: (f64, f64)) {
        let kind = self
            .mode_visit
            .as_ref()
            .and_then(|v| v.kinds.get(ZONE_TYPE));
        let Some(mut kind) = kind.cloned() else {
            return;
        };
        kind.create["cloaked"] = true.into();
        (kind.hidden, kind.managed, kind.respawn) = (true, true, 0.0);
        let made = self.map_ask(|reply| MapCmd::WaveAlien {
            kind: Box::new(kind),
            pos: Pos::new(at.0, at.1),
            hold: f64::MAX,
            ambush: None,
            reply,
        });
        let Some(id) = made.await else {
            return;
        };
        let radius = self.game.vortex.zone_radius().clone();
        let look = zone_effect(id, Some(&radius));
        if let (Some(v), Some(link)) = (&mut self.mode_visit, &self.map) {
            v.zones.push(id);
            // again when it comes into view
            let image = OutPacket {
                class: "VisualModifierCommand",
                data: look.clone(),
            };
            let images = vec![image];
            let _ = link.handle.try_send(MapCmd::Images { id, images });
        }
        self.reply(vec![("VisualModifierCommand".into(), look)]);
    }

    pub(crate) fn zones_off(&mut self) {
        let zones = self.mode_visit.as_ref().map(|v| v.zones.clone());
        let off = |id| ("VisualModifierCommand".to_string(), zone_effect(id, None));
        let msgs = zones.into_iter().flatten().map(off).collect();
        self.reply(msgs);
    }

    // ------------------------------------------------------------ the shop
    /// `StrikeAndExitInfoRequest`, `ExchangeShopRequest`; `None`: not answered.
    pub(crate) fn raid_request(&mut self, name: &str, f: &Value, now: f64) -> Option<Vec<Msg>> {
        let game = self.game.clone();
        let (v, cal) = (&game.vortex, &game.cal);
        let mut p = game.lock();
        let event = f["eventName"].as_str().unwrap_or("");
        if name == "ExchangeShopRequest" && f["action"] == 1 && v.has_shop(event) {
            let eid = f["eId"].as_i64().unwrap_or(0);
            let got = match v.buy(event, eid, cal, &mut p, now) {
                Ok(got) => got,
                Err(msgs) => return Some(msgs),
            };
            let mut more = self.resource_now(&mut p, v.coin(), -got.price);
            more.extend(self.grant(&mut p, &got.loot, got.count, now));
            game.log(&format!(
                "   Vortex shop ({event}): {} x{}, {} SC",
                got.loot, got.count, got.price
            ));
            let mut msgs: Vec<Msg> = v.shop_cmd(event, cal, &mut p, now).into_iter().collect();
            msgs.extend(more);
            msgs.extend(game.shop.money_msgs(&game.items, &p));
            return Some(msgs);
        }
        v.handle(name, f, &game.settings, cal, &mut p, now)
    }
}
