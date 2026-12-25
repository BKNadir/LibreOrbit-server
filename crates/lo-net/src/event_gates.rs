//! The event gates in a session (`event_gate.py`, `pve_modes.gate_cpu`): the entry, the CPUs that open one, the reward, the Gauntlet
//! of Plutus window. The waves themselves run in `gates`.

use crate::pickup::Events;
use crate::{Game, Session};
use lo_core::settings::truthy;
use lo_game::bundles::Msg;
use lo_game::fiesta::Entry;
use lo_game::shop::Shop;
use lo_save::Profile;
use lo_world::MapCmd;
use serde_json::{Value, json};

/// The gate CPUs of the shortcut bar.
pub(crate) const GATE_CPU: &str = "ammunition_ggportal_";
/// `world.FLASHLIGHT`: a dark map with a cone of light ahead of the ship.
const FLASHLIGHT: i64 = 62;

impl Game {
    /// `EventGates.enter` then `dest`: the gate is set up, and the map its first wave is on.
    fn event_gate_enter(
        &self,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        key: &str,
        now: f64,
    ) -> i64 {
        let log = |s: &str| self.log(s);
        let gates = &self.event_portals;
        gates.enter(p, rng, &self.cal, &self.settings, key, now, &log);
        gates.dest(key, p)
    }
}

impl Session {
    /// The event gate on whose map the pilot is.
    pub(crate) fn event_gate(&self) -> Option<&str> {
        let run = self.gate_visit.as_ref().map(|v| &v.run);
        run.filter(|r| r.event).map(|r| r.key.as_str())
    }

    /// The jump through an entry portal ends: where to.
    pub(crate) fn event_gate_enter(&mut self, key: &str, now: f64) -> i64 {
        let game = self.game.clone();
        game.event_gate_enter(&mut game.lock(), &mut self.rng, key, now)
    }

    /// What the client loses when it clears its map: the flashlight, the green circles.
    pub(crate) fn map_effects(&self, again: bool) -> Vec<Msg> {
        let mut msgs = Vec::new();
        let run = self.gate_visit.as_ref().map(|v| &v.run);
        if again && let Some(r) = run {
            msgs.extend(r.again());
        }
        let map_id = self.here();
        if self.game.event_portals.is_dark(map_id) && self.game.settings.switch("dark") {
            msgs.push((
                "VisualModifierCommand".to_string(),
                json!({"userId": self.uid(), "modifier": FLASHLIGHT, "attribute": 0,
                       "additionalAttribute": "", "count": 0, "activated": true}),
            ));
        }
        msgs
    }

    /// `ExtraEvents.plutus`: the window while the event runs.
    pub(crate) fn plutus_window(&self, now: f64) -> Vec<Msg> {
        let game = &self.game;
        game.plutus_window(&mut game.lock(), now)
    }

    /// Inside a green circle: the hull is repaired.
    pub(crate) fn gate_heal(&mut self, n: i64) {
        let (old, max, nano, nano_max) = {
            let p = self.game.lock();
            let of = |k: &str| p.d["ship"][k].as_f64().unwrap_or(0.0) as i64;
            (
                of("hitPoints"),
                of("hitMax"),
                of("nanoHull"),
                of("maxNanoHull"),
            )
        };
        let hp = (old + n).min(max.max(old));
        let mut msgs = vec![(
            "HitpointInfoCommand".to_string(),
            json!({"hitpoints": hp, "hitpointsMax": max, "nanoHull": nano, "nanoHullMax": nano_max}),
        )];
        if hp > old {
            let uid = self.uid();
            msgs.push(self.legacy(&format!("0|A|HL|{uid}|{uid}|HPT|{hp}|{}", hp - old)));
        }
        self.reply(msgs);
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(MapCmd::HealShip {
                player: link.player,
                amount: n,
            });
        }
    }

    /// `wave_hooks`: the old Invasion's counter and the text of the next attack wave.
    pub(crate) fn event_gate_wave(&mut self, total: i64) {
        let game = self.game.clone();
        if self.event_gate().is_some_and(|k| game.invasion.is_gate(k)) {
            let info = game.invasion.wave(&mut game.lock(), total);
            let text = format!("0|A|STM|atk_wave_started|%COUNT%|{}", total + 1);
            self.reply(vec![info, self.legacy(&text)]);
        }
    }

    /// `Birthday2025GateEnterRequest`: the coupons, then into the gate. -> what the window gets.
    pub(crate) async fn fiesta_enter(&mut self, f: &Value, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let entry = {
            let mut p = game.lock();
            let gates = &game.event_portals;
            game.fiesta.enter(f, gates, &game.cal, &mut p, now)
        };
        let (gate, price) = match entry {
            Entry::Window(msgs) => return msgs,
            Entry::Go { gate, price } => (gate, price),
        };
        let mut msgs = Vec::new();
        let dest = {
            let mut p = game.lock();
            let rng = &mut self.rng;
            if let Some(n) = price {
                p.add_resource(game.fiesta.coupon(), -n);
            }
            let dest = game.event_gate_enter(&mut p, rng, &gate, now);
            if let Some(n) = price {
                game.log(&game.fiesta.paid(&gate));
                let (items, modules) = (&game.items, &game.ship_modules);
                let loot = game.fiesta.coupon();
                let left = p.resource(loot) as i64;
                msgs = game
                    .shop
                    .resource_msgs(items, modules, &mut p, rng, loot, left, -n);
            }
            dest
        };
        let (w, h) = game.links.map_size(dest);
        let at = ((w / 2) as f64, (h / 2) as f64);
        self.mode_jump(dest, Some(at), now).await;
        msgs
    }

    /// `EventGates.finish` and `Run.complete`: the rewards, the way home.
    pub(crate) fn event_gate_complete(&mut self, now: f64) {
        let game = self.game.clone();
        let Some((key, map)) = self
            .gate_visit
            .as_ref()
            .map(|v| (v.run.key.clone(), v.run.map))
        else {
            return;
        };
        let log = |s: &str| game.log(s);
        let gates = &game.event_portals;
        let (mut msgs, sec, home) = {
            let mut p = game.lock();
            let table = game.fiesta.table(&key, now);
            let rng = &mut self.rng;
            let (money, items) = gates.rewards(&mut p, rng, &game.settings, &key, table);
            let some =
                money.ep != 0 || money.honor != 0 || money.credits != 0 || money.uridium != 0;
            let mut msgs = Vec::new();
            if some {
                msgs.extend(self.gate_money(&mut p, money, false, now));
            }
            for (loot, n) in items {
                msgs.extend(self.prize(&mut p, &loot, n, now));
            }
            msgs.extend(game.fiesta.finish(&key, &mut p, now, &log));
            let sec = gates.close(&mut p, &key, now, &log);
            let fac = p.d["pilot"]["factionId"].as_i64();
            (msgs, sec, lo_game::extra_portals::home_map(fac))
        };
        self.add_portal(gates.exit_portal(&game.links, &key, map, home, false));
        if let Some(v) = &self.gate_visit {
            let mut p = game.lock();
            let time = [("duration", lo_game::event_gates::fmt_time(sec))];
            msgs.extend(v.run.say(&game.gate_ctx(), &p, "done", &time, &[]));
            msgs.extend(gates.plutus_cmds(&mut p, &game.cal, &game.rankings, &key, now));
        }
        self.reply(msgs);
        // the achievements and quests the end completes
        let msgs = self.progress(Events::new(), now);
        self.reply(msgs);
    }

    /// `PveModes.portal_cpu`: a gate CPU of the shortcut bar.
    pub(crate) fn gate_cpu(&mut self, item: &str, now: f64) {
        let game = self.game.clone();
        let map_id = self.here();
        let key = game.event_portals.of_cpu(item).map(str::to_string);
        let opened = if item == game.ebl.cpu() {
            self.ebl_cpu(map_id)
        } else if item == game.astral.cpu() {
            self.astral_cpu(map_id)
        } else {
            key.and_then(|key| self.open_with_cpu(&key, item, map_id, now))
        };
        let mut msgs = match opened {
            Some(msgs) => msgs,
            None => {
                let name = game.links.name(map_id);
                game.log(&format!("   gate CPU unavailable: {item} ({name})"));
                vec![Shop::screen("This CPU cannot be used here.")]
            }
        };
        msgs.extend(self.menu_items(&mut game.lock(), &[item], now));
        self.reply(msgs);
    }

    /// `gate_cpu`: the gate is set up and its portal opens; a gate already open gets more lives, if its CPU gives some.
    fn open_with_cpu(&mut self, key: &str, item: &str, map_id: i64, now: f64) -> Option<Vec<Msg>> {
        let game = self.game.clone();
        let gates = &game.event_portals;
        let g = gates.gate(key);
        let name = g["name"].as_str().unwrap_or("");
        let more = g["rule"]["cpu_hp"].as_i64().unwrap_or(0);
        let fac;
        {
            let mut p = game.lock();
            let entry = g["entry"].as_str().unwrap_or("X-1");
            let ready = truthy(&gates.record(&mut p, key)["ready"]);
            if !gates.is_here(entry, &game.links, &p, map_id)
                || ready && more == 0
                || !lo_game::shot::use_ammo(&mut p, &game.settings, item, 1)
            {
                return None;
            }
            if ready {
                let st = gates.record(&mut p, key);
                let hp = st["hp"].as_i64().unwrap_or(0) + more;
                st["hp"] = json!(hp);
                p.mark_dirty();
                game.log(&format!("   {name}: +{more} lives ({hp})"));
                let text = format!("{name}: {more} lives added.");
                return Some(vec![Shop::screen_big(&text)]);
            }
            game.event_gate_enter(&mut p, &mut self.rng, key, now);
            fac = p.d["pilot"].get("factionId").and_then(Value::as_i64);
        }
        let portals = {
            let p = game.lock();
            let (links, cal, set) = (&game.links, &game.cal, &game.settings);
            gates.event_entries(links, &p, cal, set, map_id, fac, now, None)
        };
        for x in portals.into_iter().filter(|x| x["gate"] == key) {
            self.add_portal(x);
        }
        game.log(&format!("   {item}: {name} gate"));
        let text = format!("The {name} gate has opened.");
        Some(vec![Shop::screen_big(&text)])
    }

    /// `Run.points`, and the runaway's gift: more damage and speed for a while.
    pub(crate) fn event_gate_kill(&mut self, p: &mut Profile, alien: &Value, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        if let Some(sec) = alien["empower"]["duration_sec"].as_f64() {
            let (hit, speed) = (&alien["empower"]["damage"], &alien["empower"]["speed"]);
            if let Some(link) = &self.map {
                let _ = link.handle.try_send(MapCmd::Effect {
                    player: Some(link.player),
                    alien: None,
                    kind: "skill".into(),
                    sec,
                    value: json!({"mods": {"laser": hit, "rocket": hit, "speed": speed}}),
                    source: Some("fugitive".into()),
                });
            }
        }
        let Some(key) = self.event_gate().map(str::to_string) else {
            return Vec::new();
        };
        if !alien["gate"].is_null() {
            // the save is already locked here
            let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            game.invasion.kill(p, &game.cal, map_id, now);
        }
        let gates = &game.event_portals;
        gates.kill_points(p, &mut self.rng, &game.cal, &key, alien, now)
    }
}

impl Game {
    pub(crate) fn plutus_window(&self, p: &mut Profile, now: f64) -> Vec<Msg> {
        if !self.cal.is_active("plutus", now) {
            return Vec::new();
        }
        self.event_portals
            .plutus_cmds(p, &self.cal, &self.rankings, "plutus", now)
    }
}
