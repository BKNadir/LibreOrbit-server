//! World Boss in a session (`world_boss.py`): the portal, the event's map, the window's requests and what the battle does to its aliens. The
//! rules are `lo_game::world_boss`; the battle runs as a mode's visit (`modes`).

use crate::Session;
use lo_core::EntityId;
use lo_game::bundles::Msg;
use lo_game::kill::Amounts;
use lo_game::mode_run::{Act, Look};
use lo_game::world_boss::FORTRESS;
use lo_game::world_boss_run::Battle;
use lo_world::{MapCmd, OutPacket, Pos, Tune};
use serde_json::{Value, json};

/// The run places the Fortress itself: it makes no move of its own meanwhile.
const HELD: f64 = 3600.0;

impl Session {
    /// `portal_window`: to the map while a window is open.
    pub(crate) async fn boss_portal(&mut self, now: f64) {
        let game = self.game.clone();
        let b = &game.world_boss;
        match b.enter(&game.cal, &game.settings, &mut self.rng, now) {
            Ok(at) => self.mode_jump(b.map(), Some(at), now).await,
            Err(msg) => self.reply(vec![msg]),
        }
    }

    /// `scale` against the Fortress.
    fn boss_power(&mut self, now: f64) -> f64 {
        let game = self.game.clone();
        self.power(FORTRESS, &game.world_data.cfg["types"][FORTRESS], now)
    }

    /// Its strength when the Fortress is about to come.
    pub(crate) fn boss_due(&mut self, now: f64) {
        let visit = self.mode_visit.as_mut();
        if visit.is_some_and(|v| v.rules().power_due(now)) {
            let emperor = self.mode_visit.as_ref().is_some_and(|v| v.emperor);
            let power = if emperor {
                self.emperor_power(now)
            } else {
                self.boss_power(now)
            };
            if let Some(v) = &mut self.mode_visit {
                v.rules().set_power(power);
            }
        }
    }

    /// `attach`: the battle begins or goes on, or the pilot goes home.
    pub(crate) fn boss_enter(&mut self, map_id: i64, now: f64) -> (Vec<Act>, Option<Battle>) {
        let game = self.game.clone();
        let power = self.boss_power(now);
        let (w, h) = game.links.map_size(map_id);
        let size = (w as f64, h as f64);
        let mut p = game.lock();
        let (cal, set) = (&game.cal, &game.settings);
        let saved = self.boss_saved.take();
        let (mut acts, run) =
            game.world_boss
                .arrive(&mut p, &mut self.rng, cal, set, size, saved, power, now);
        if run.is_none() {
            let faction = p.d["pilot"]["factionId"].as_i64();
            acts.push(Act::Home(lo_game::extra_portals::home_map(faction), 3.0));
        }
        (acts, run)
    }

    /// `PublicWorldBossRequest`: the lists come once the window is built.
    pub(crate) fn boss_request(&mut self, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let visit = self.mode_visit.as_mut();
        let battle = visit.and_then(|v| v.rules().progress());
        let (first, later) =
            game.world_boss
                .handle(&mut game.lock(), &game.cal, &game.settings, battle, now);
        self.fire
            .later
            .push((now + 0.5, crate::fire::Later::Say(later)));
        first
    }

    /// Once a second: when the event is over the fragments left become honor.
    pub(crate) fn boss_tick(&mut self, now: f64) {
        let game = self.game.clone();
        let running = self.mode_visit.as_mut().is_some_and(|v| v.battle());
        let msgs = {
            let mut p = game.lock();
            let ended = game.world_boss.tick(&mut p, &game.cal, running, now);
            let Some(e) = ended else {
                return;
            };
            let mut msgs = game.shop.money_msgs(&game.items, &p);
            let g = Amounts {
                honor: e.honor,
                ..Amounts::default()
            };
            let reason = Some("worldboss_fragments");
            game.kills.gain(&mut p, &game.bank, g, reason, "");
            msgs.push(game.items.stm(
                "history_msg_event_infiltrator_fragment_honor_converted",
                &[("AMOUNT", e.fragments.to_string())],
            ));
            game.log(&format!(
                "   World Boss ended: {} Infiltrator Fragments to honor",
                e.fragments
            ));
            msgs
        };
        self.reply(msgs);
    }

    // ------------------------------------------------------------ what the battle does
    fn boss_look(&mut self, id: EntityId, l: Look) {
        let data = json!({"userId": id.0, "modifier": l.modifier, "attribute": l.attribute, "additionalAttribute": l.extra,
                          "count": i64::from(l.on), "activated": l.on});
        if let Some(link) = self.map.as_ref().filter(|_| l.keep) {
            let image = OutPacket {
                class: "VisualModifierCommand",
                data: data.clone(),
            };
            let images = if l.on { vec![image] } else { Vec::new() };
            let _ = link.handle.try_send(MapCmd::Images { id, images });
        }
        self.reply(vec![("VisualModifierCommand".into(), data)]);
    }

    fn boss_mine(&self, id: EntityId, loot: String, at: (f64, f64)) {
        let s = &self.game.items.e["combat_items"];
        let order = Box::new(lo_world::mines::MineOrder {
            player: lo_core::PlayerId(id.0),
            hash: String::new(),
            cfg: s["mines"][&loot].clone(),
            loot,
            rule: s["mine"].clone(),
            damage: 1.0,
            radius: s["mine"]["explosion"].as_f64().unwrap_or(0.0),
            own: false,
            looks: (false, false),
        });
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(MapCmd::AlienMine {
                order,
                at: Pos::new(at.0, at.1),
                limit: usize::MAX,
            });
        }
    }

    /// The acts on one of the run's aliens, or on the pilot by one of them.
    pub(crate) fn boss_act(&mut self, act: Act) {
        let unit = match &act {
            Act::Look(l) => l.unit,
            Act::Engage(u, _)
            | Act::Floor(u, _)
            | Act::Reduce(u, _)
            | Act::Hull(u, ..)
            | Act::Fly(u, ..)
            | Act::Strike(u, _)
            | Act::Rocket(u)
            | Act::Mine(u, ..) => *u,
            Act::Withdraw(units) => {
                for u in units {
                    let id = self.mode_visit.as_mut().and_then(|v| v.ids.remove(u));
                    if let (Some(id), Some(link)) = (id, &self.map) {
                        let _ = link.handle.try_send(MapCmd::RemoveAlien { id });
                    }
                }
                return;
            }
            Act::Affect {
                kind,
                sec,
                value,
                source,
            } => {
                if let Some(link) = &self.map {
                    let _ = link.handle.try_send(MapCmd::Effect {
                        player: Some(link.player),
                        alien: None,
                        kind: (*kind).into(),
                        sec: *sec,
                        value: value.clone(),
                        source: Some((*source).into()),
                    });
                }
                return;
            }
            _ => return,
        };
        let id = self
            .mode_visit
            .as_ref()
            .and_then(|v| v.ids.get(&unit).copied());
        let (Some(alien), Some(link)) = (id, &self.map) else {
            return;
        };
        let (player, handle) = (link.player, link.handle.clone());
        let tune = |tune| {
            let _ = handle.try_send(MapCmd::Tune { alien, tune });
        };
        match act {
            Act::Look(l) => self.boss_look(alien, l),
            Act::Engage(_, held) => {
                let _ = handle.try_send(MapCmd::Provoke { player, alien });
                if held {
                    tune(Tune::Hold(HELD));
                }
            }
            Act::Floor(_, hp) => tune(Tune::Floor(hp)),
            Act::Reduce(_, off) => tune(Tune::Reduce(off)),
            Act::Hull(_, hp, shield) => tune(Tune::Hull(hp, shield)),
            Act::Fly(_, to, speed) => {
                let to = Pos::new(to.0, to.1);
                let _ = handle.try_send(MapCmd::MoveAlien {
                    id: alien,
                    to,
                    speed,
                });
                tune(Tune::Hold(HELD));
            }
            Act::Strike(_, amount) => {
                let _ = handle.try_send(MapCmd::AlienHit {
                    player,
                    alien,
                    amount,
                    attack: 0,
                    asset: false,
                });
            }
            Act::Rocket(_) => {
                let line = format!("0|v|{}|{}|H|1|0|0", alien.0, player.0);
                let (name, f): (_, Value) = self.game.items.legacy(&line);
                self.reply(vec![(name.to_string(), f)]);
            }
            Act::Mine(_, loot, at) => self.boss_mine(alien, loot, at),
            _ => {}
        }
    }
}
