//! A Frozen Labyrinth map in a session (`labyrinth.Labyrinth`): its aliens per region, Skoll, Iceterion's mines, the Synk, the
//! keys. The map is the pilot's own copy, so the session alone runs it.

use crate::{FromMap, Game, Session};
use lo_game::bundles::Msg;
use lo_game::labyrinth::{self, Hunter, ICETERION, SKOLL, SYNK, ZONES};
use lo_game::loot;
use lo_game::shop::Shop;
use lo_world::{AlienKind, MapCmd, Pos};
use serde_json::{Value, json};
use std::collections::HashMap;

/// One visit of a labyrinth map.
pub(crate) struct Visit {
    map: i64,
    kinds: HashMap<String, AlienKind>,
    /// The aliens were put on the map.
    filled: bool,
    next_skoll: f64,
    /// The Synk stands on this map.
    synk: bool,
    /// Iceterion's next mine.
    next_mine: f64,
    /// Aliens to come back: `(when, type, region)`.
    again: Vec<(f64, String, usize)>,
}

impl Game {
    /// The labyrinth's portals of the map.
    pub(crate) fn labyrinth_portals(&self, map_id: i64, faction: Option<i64>) -> Vec<Value> {
        let home = lo_game::extra_portals::home_map(faction);
        self.labyrinth.portals(&self.links, map_id, home)
    }
}

impl Session {
    /// A new map: the keys of an event that is over are lost, and a labyrinth map starts.
    pub(crate) fn labyrinth_enter(&mut self, map_id: i64, now: f64) {
        let game = self.game.clone();
        if game.labyrinth.expire_keys(&mut game.lock(), &game.cal, now) {
            game.log("   labyrinth: the event is over, the keys are gone");
        }
        self.visit = game.labyrinth.has(map_id).then(|| {
            let mut kinds = game.all_alien_kinds();
            kinds.retain(|tip, _| tip.starts_with("lab_"));
            Visit {
                map: map_id,
                kinds,
                filled: false,
                next_skoll: now + self.lab_num("skoll", "interval_sec", 300.0),
                synk: false,
                next_mine: 0.0,
                again: Vec::new(),
            }
        });
    }

    fn lab_num(&self, what: &str, k: &str, d: f64) -> f64 {
        self.game.labyrinth.d[what][k].as_f64().unwrap_or(d)
    }

    /// The pilots on the server; no save may be locked by the caller.
    fn hunters(&self) -> Vec<Hunter> {
        let all = self.hub.everyone();
        all.iter().map(|x| Hunter::of(&x.lock())).collect()
    }

    /// The labyrinth's window and the Synk's state (`info_msgs`).
    fn labyrinth_info(&mut self, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let all = self.hunters();
        let mut p = game.lock();
        let info = game.labyrinth.info(&p, &all, &game.cal, now);
        vec![info, game.labyrinth.synk_cmd(&mut p, now, &mut self.rng)]
    }

    async fn lab_spawn(&mut self, tip: &str, zone: usize) -> Option<()> {
        let gates: Vec<(f64, f64)> = self
            .gate_ctx
            .iter()
            .flat_map(|g| &g.gates)
            .filter_map(|g| Some((g["x"].as_f64()?, g["y"].as_f64()?)))
            .collect();
        let v = self.visit.as_ref()?;
        let (map, kind) = (v.map, Box::new(v.kinds.get(tip)?.clone()));
        let game = self.game.clone();
        let (x, y) = game
            .labyrinth
            .spot(&game.links, map, zone, &gates, &mut self.rng);
        let pos = Pos::new(x, y);
        let made = self.map_ask(|reply| MapCmd::Summon { kind, pos, reply });
        made.await.map(|_| ())
    }

    /// `Labyrinth.tick`.
    pub(crate) async fn labyrinth_tick(&mut self, now: f64) {
        if self.map_pending || self.map.is_none() {
            return;
        }
        let Some(v) = &self.visit else {
            return;
        };
        let map = v.map;
        if !v.filled {
            self.lab_fill(map, now).await;
        }
        let Some(v) = &mut self.visit else {
            return;
        };
        let (due, later) = std::mem::take(&mut v.again)
            .into_iter()
            .partition(|(at, ..)| *at <= now);
        v.again = later;
        let due: Vec<(f64, String, usize)> = due;
        let skoll = now >= v.next_skoll;
        for (_, tip, zone) in due {
            self.lab_spawn(&tip, zone).await;
        }
        self.ice_mine(now).await;
        if skoll {
            self.lab_skoll(map, now).await;
        }
        self.lab_synk(map, now).await;
    }

    /// The regions' population; what a map kept from a visit a short time ago stays.
    async fn lab_fill(&mut self, map: i64, now: f64) {
        let game = self.game.clone();
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return;
        };
        let around = self.map_ask(|reply| MapCmd::Around { player, reply }).await;
        let here = around.unwrap_or_default().aliens;
        for zone in 0..ZONES.len() {
            for (tip, n) in game.labyrinth.population(map, zone) {
                let same = |a: &&lo_world::Near| {
                    a.tip == tip && game.labyrinth.zone_of(&game.links, map, a.at.x, a.at.y) == zone
                };
                let have = here.iter().filter(same).count() as i64;
                for _ in have..game.settings.count("npc_count", n, None) {
                    self.lab_spawn(&tip, zone).await;
                }
            }
        }
        if !here.iter().any(|a| a.tip == ICETERION) {
            let zone = self.rng.randint(0, 3) as usize;
            self.lab_spawn(ICETERION, zone).await;
        }
        if let Some(v) = &mut self.visit {
            v.filled = true;
            v.synk = here.iter().any(|a| a.tip == SYNK);
            v.next_mine = now + game.labyrinth.ice_mine().map_or(30.0, |m| m.every);
        }
        let msgs = self.labyrinth_info(now);
        self.reply(msgs);
    }

    /// Skoll comes from time to time while none is on the map.
    async fn lab_skoll(&mut self, map: i64, now: f64) {
        let game = self.game.clone();
        if let Some(v) = &mut self.visit {
            v.next_skoll = now
                + game.labyrinth.d["skoll"]["interval_sec"]
                    .as_f64()
                    .unwrap_or(300.0);
        }
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return;
        };
        let around = self.map_ask(|reply| MapCmd::Around { player, reply }).await;
        let there = around.is_none_or(|a| a.aliens.iter().any(|a| a.tip == SKOLL));
        if there || self.rng.random() >= self.lab_num("skoll", "probability", 1.0) {
            return;
        }
        let zone = self.rng.randint(0, 3) as usize;
        for _ in 0..self.lab_num("skoll", "count", 1.0) as i64 {
            self.lab_spawn(SKOLL, zone).await;
        }
        let name = game.labyrinth.name(map);
        self.reply(vec![game.labyrinth.notice(
            "msg_npc_skoll-labyrinth_spawn_now",
            map,
            zone,
        )]);
        game.log(&format!(
            "   labyrinth: Skoll spawned ({name} {})",
            ZONES[zone]
        ));
    }

    /// The Synk appears where and when the save says.
    async fn lab_synk(&mut self, map: i64, now: f64) {
        let game = self.game.clone();
        let (at, zone, spawn) = game.labyrinth.synk(&mut game.lock(), now, &mut self.rng);
        let here = self.visit.as_ref().is_none_or(|v| v.synk);
        if at != map || now < spawn || here || self.lab_spawn(SYNK, zone).await.is_none() {
            return;
        }
        if let Some(v) = &mut self.visit {
            v.synk = true;
        }
        let state = game
            .labyrinth
            .synk_cmd(&mut game.lock(), now, &mut self.rng);
        self.reply(vec![
            game.labyrinth.notice("msg_npc_synk_spawn_now", map, zone),
            state,
        ]);
        let name = game.labyrinth.name(map);
        game.log(&format!(
            "   labyrinth: Synk spawned ({name} {})",
            ZONES[zone]
        ));
    }

    /// Iceterion lays a mine around a pilot nearby, never beside a portal.
    async fn ice_mine(&mut self, now: f64) {
        let game = self.game.clone();
        let Some(m) = game.labyrinth.ice_mine() else {
            return;
        };
        match &mut self.visit {
            Some(v) if now >= v.next_mine => v.next_mine = now + m.every,
            _ => return,
        }
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return;
        };
        let Some(around) = self.map_ask(|reply| MapCmd::Around { player, reply }).await else {
            return;
        };
        let Some(ice) = around.aliens.iter().find(|a| a.tip == ICETERION) else {
            return;
        };
        if ice.at.distance(around.ship) > m.range {
            return;
        }
        let (a, r) = (
            self.rng.uniform(0.0, std::f64::consts::TAU),
            self.rng.uniform(m.radius.0, m.radius.1),
        );
        let at = Pos::new(around.ship.x + a.cos() * r, around.ship.y + a.sin() * r);
        let peace = lo_game::map_links::GATE_PEACE_RADIUS;
        let beside = |g: &Value| {
            let gate = Pos::new(
                g["x"].as_f64().unwrap_or(0.0),
                g["y"].as_f64().unwrap_or(0.0),
            );
            gate.distance(at) <= peace
        };
        if self.gate_ctx.iter().flat_map(|g| &g.gates).any(beside) {
            return;
        }
        let s = &game.items.e["combat_items"];
        let order = Box::new(lo_world::mines::MineOrder {
            player: lo_core::PlayerId(ice.id.0),
            hash: String::new(),
            loot: m.loot.clone(),
            cfg: s["mines"][&m.loot].clone(),
            rule: s["mine"].clone(),
            damage: 1.0,
            radius: s["mine"]["explosion"].as_f64().unwrap_or(0.0),
            own: false,
            looks: (false, false),
        });
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(MapCmd::AlienMine {
                order,
                at,
                limit: m.max_count,
            });
        }
    }

    /// `on_kill`: the keys and items of a labyrinth alien; it comes back in its region, the Synk hides elsewhere.
    pub(crate) fn labyrinth_kill(&mut self, data: &Value, at: Pos, now: f64) {
        let (Some(tip), Some(map)) = (data["lab"].as_str(), self.visit.as_ref().map(|v| v.map))
        else {
            return;
        };
        let game = self.game.clone();
        let mut msgs = Vec::new();
        {
            let mut p = game.lock();
            let (keys, items) = game.labyrinth.loot(data, &mut self.rng);
            if keys > 0 {
                msgs.extend(labyrinth::add_keys(&mut p, keys));
                game.log(&format!(
                    "   labyrinth: +{keys} keys ({})",
                    labyrinth::keys(&p)
                ));
            }
            for (loot, n) in items {
                msgs.extend(self.grant_loot(&mut p, &loot, n, "mod", now));
            }
        }
        if tip == SYNK {
            msgs.extend(self.synk_killed(data, at, now));
        } else if tip != SKOLL {
            let zone = game.labyrinth.zone_of(&game.links, map, at.x, at.y);
            let wait = data["renew_sec"]
                .as_f64()
                .unwrap_or_else(|| self.rng.uniform(45.0, 90.0));
            let wait = wait * game.settings.multiplier("npc_respawn", None);
            if let Some(v) = &mut self.visit {
                v.again.push((now + wait, tip.to_string(), zone));
            }
        }
        self.reply(msgs);
    }

    fn synk_killed(&mut self, data: &Value, at: Pos, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        if let Some(v) = &mut self.visit {
            v.synk = false;
        }
        let spec = &data["box"];
        let chance = spec["probability"].as_f64().unwrap_or(1.0);
        if spec.is_object()
            && self.rng.random() < game.settings.chance("drop", chance, Some("event"))
        {
            self.event_box(spec, at);
        }
        let mut msgs = {
            let mut p = game.lock();
            let hunts = game.labyrinth.synk_killed(&mut p, now, &mut self.rng);
            game.log(&format!("   labyrinth: Synk hunted ({hunts})"));
            let name = p.d["pilot"]["userName"].as_str().unwrap_or("").to_string();
            vec![
                Shop::screen_key("msg_npc_synk_killed", true, &[("PLAYER", &name)]),
                game.labyrinth.synk_cmd(&mut p, now, &mut self.rng),
            ]
        };
        // the others see the new top ten without opening the window
        let all = self.hunters();
        for x in self.hub.everyone().iter().filter(|x| x.uid() != game.uid()) {
            let me = Hunter::of(&x.lock());
            let _ = x.tell(FromMap::Group(vec![labyrinth::top_rankers(&all, &me)]));
        }
        msgs.extend(self.labyrinth_info(now));
        msgs
    }

    /// A corner portal: whether the pilot may pass; the key is spent.
    pub(crate) fn labyrinth_fee(&mut self, target: i64, now: f64) -> bool {
        let game = self.game.clone();
        let paid = game
            .labyrinth
            .pay(&mut game.lock(), &game.cal, &game.settings, now);
        let (ok, msg) = match paid {
            Ok((n, msg)) => {
                let left = labyrinth::keys(&game.lock());
                let name = game.labyrinth.name(target);
                game.log(&format!(
                    "   labyrinth: {n} keys spent ({left} left) -> {name}"
                ));
                (true, msg)
            }
            Err(key) => {
                if labyrinth::keys(&game.lock()) == 0 {
                    game.log("   labyrinth: no key (1 needed)");
                } else {
                    game.log("   labyrinth: closed at this hour");
                }
                (false, Shop::screen_key(key, false, &[]))
            }
        };
        self.reply(vec![msg]);
        ok
    }

    /// A box whose contents are drawn when it is opened (`event_maps`).
    pub(crate) fn event_box(&self, spec: &Value, at: Pos) {
        let item = lo_world::Placed::Box {
            tip: spec["type"].as_str().unwrap_or("").to_string(),
            life: spec["lifetime_sec"].as_f64().unwrap_or(300.0),
            load: json!({"event": spec}),
            tag: None,
            only: None,
        };
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(MapCmd::Place {
                delay: 0.0,
                pos: at,
                item,
            });
        }
    }

    /// What such a box gives.
    pub(crate) fn open_event_box(
        &mut self,
        spec: &Value,
        tip: &str,
        now: f64,
    ) -> (Vec<Msg>, crate::pickup::Events) {
        let game = self.game.clone();
        let mut p = game.lock();
        let mods = game.mods(&mut p, &mut self.rng, now);
        let got = loot::roll(spec, &Value::Object(mods), &mut self.rng);
        let (mut msgs, mut events) = (Vec::new(), crate::pickup::Events::new());
        for (loot, n) in &got {
            msgs.extend(self.grant_loot(&mut p, loot, *n, "box", now));
            if loot.starts_with("resource_collectable_") {
                events.push(crate::pickup::event(
                    "loot",
                    json!({"loot": loot, "amount": n}),
                ));
            }
        }
        let shown: Vec<String> = got.iter().map(|(l, n)| format!("{l} x{n}")).collect();
        game.log(&format!("   event box {tip}: {}", shown.join(", ")));
        (msgs, events)
    }
}
