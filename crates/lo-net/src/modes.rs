//! The PvE modes on their maps (`pve_modes.py`, `pve_common.py`): the entry windows, the waves of a visit, the death that ends it.
//! The rules are `lo_game::mode_run` and the mode's own module (`arena`).

use crate::pickup::Events;
use crate::{Game, Session, tough};
use lo_core::EntityId;
use lo_game::arena::{self, Visit, Which};
use lo_game::bundles::Msg;
use lo_game::mode_run::{Act, Ctx, Foe, Mode, Run, Scale, Spawn, Stage, View};
use lo_world::{AlienKind, MapCmd, Pos, Tune};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// The pauses between two waves, before the panel's multiplier.
const ARENA_BREAK_SEC: f64 = 4.0;
const EBL_BREAK_SEC: f64 = 2.0;

/// The waves on the map the pilot is on.
pub(crate) struct ModeVisit {
    run: Run,
    mode: Box<dyn Mode>,
    ids: BTreeMap<u64, EntityId>,
    kinds: std::collections::HashMap<String, AlienKind>,
}

/// The entry window's portal and the visit that was paid for.
#[derive(Default)]
pub(crate) struct Entry {
    /// `last_where`: the map class of the last window.
    pub(crate) from: Option<String>,
    booked: Option<Visit>,
}

impl Game {
    fn mode_ctx<'a>(&'a self, none: &'a Map<String, Value>) -> Ctx<'a> {
        Ctx {
            gates: &self.gates,
            settings: &self.settings,
            links: &self.links,
            passes: &self.mode_passes,
            kinds: self.world_data.cfg["types"].as_object().unwrap_or(none),
        }
    }
}

/// `scale_npc`.
fn strengthen(kind: &mut AlienKind, s: &Scale) {
    let d = &mut kind.data;
    s.apply(d);
    let of = |k: &str| d[k].as_i64().unwrap_or(0);
    (kind.hp, kind.shield, kind.damage) = (of("hp"), of("shield"), of("damage"));
    kind.speed = d["speed"].as_f64().unwrap_or(kind.speed);
    let reward = |k: &str| d["reward"][k].as_i64().unwrap_or(0);
    kind.reward.credits = reward("credits");
    kind.reward.uridium = reward("uridium");
    kind.reward.experience = reward("ep");
    kind.reward.honor = reward("honor");
}

impl Session {
    /// `PveModes.window`: a portal that opens a window instead of jumping. `false`: not one of these modes.
    pub(crate) async fn mode_window(&mut self, gate: &Map<String, Value>, now: f64) -> bool {
        let which = match gate.get("windowed").and_then(Value::as_str) {
            Some("voyagers") => Which::Voyagers,
            Some("trinity") => Which::Trinity,
            Some("ebl") => {
                self.ebl_jump(now).await;
                return true;
            }
            _ => return false,
        };
        let from = gate.get("entry").and_then(Value::as_str).unwrap_or("X-1");
        self.mode_entry.from = Some(from.to_string());
        let game = self.game.clone();
        let window = {
            let mut p = game.lock();
            game.mode_passes.os_level(&mut p, now, &|s| game.log(s));
            game.arena.window(which, &mut p, from, &game.settings, now)
        };
        self.reply(vec![window]);
        true
    }

    /// The Eternal CPU of the shortcut bar.
    pub(crate) fn ebl_cpu(&mut self, map_id: i64) -> Option<Vec<Msg>> {
        let game = self.game.clone();
        let log = |s: &str| game.log(s);
        let (msgs, portals) = {
            let mut p = game.lock();
            let (links, set) = (&game.links, &game.settings);
            let msgs = game.ebl.use_cpu(links, set, &mut p, map_id, &log)?;
            (msgs, game.ebl.portals(links, &p, map_id))
        };
        for g in portals {
            self.add_portal(g);
        }
        Some(msgs)
    }

    async fn ebl_jump(&mut self, now: f64) {
        let game = self.game.clone();
        let (dest, x, y) = {
            let mut p = game.lock();
            let old = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            let dest = game.ebl.gate_jump(&mut p, now, &|s| game.log(s));
            let faction = p.d["pilot"]["factionId"].as_i64();
            let (x, y) = game.links.arrival(old, dest, faction);
            let of = |v: Value| v.as_f64().unwrap_or(0.0);
            (dest, of(x), of(y))
        };
        self.change_map(dest, x, y, true, now).await;
    }

    pub(crate) fn ebl_choose(&mut self, f: &Value, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let mut p = game.lock();
        let log = |s: &str| game.log(s);
        let (chosen, window) = game.ebl.choose(&mut p, &mut self.rng, f, &log);
        let mut msgs = Vec::new();
        if chosen {
            msgs = self.ship_stats(&mut p, now);
        }
        msgs.push(window);
        msgs
    }

    /// The window's entry request: the pilot leaves at once, or learns why not.
    pub(crate) async fn arena_enter(&mut self, name: &str, f: &Value, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let from = self.mode_entry.from.clone();
        let from = from.as_deref().unwrap_or("X-1");
        let (visit, x, y) = {
            let mut p = game.lock();
            let log = |s: &str| game.log(s);
            game.mode_passes.os_level(&mut p, now, &log);
            let set = &game.settings;
            let visit = match game.arena.enter(name, &mut p, f, from, set, now, &log) {
                Ok(v) => v,
                Err(msgs) => return msgs,
            };
            let old = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            let faction = p.d["pilot"]["factionId"].as_i64();
            let (x, y) = game.links.arrival(old, visit.map, faction);
            let of = |v: Value| v.as_f64().unwrap_or(0.0);
            (visit, of(x), of(y))
        };
        let map = visit.map;
        self.mode_entry.booked = Some(visit);
        self.change_map(map, x, y, true, now).await;
        Vec::new()
    }

    /// A new map: a mode's waves start there if the visit was paid for, otherwise there is only the way home.
    pub(crate) fn mode_enter(&mut self, map_id: i64, now: f64) {
        self.mode_visit = None;
        self.mode_todo = Vec::new();
        let game = self.game.clone();
        let which = game.arena.on_map(map_id);
        if which.is_none() && !game.ebl.on_map(map_id) {
            return;
        }
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(MapCmd::OpenGate { wide: false });
        }
        let (w, h) = game.links.map_size(map_id);
        let size = (w as f64, h as f64);
        let Some(which) = which else {
            let p = game.lock();
            let a = game.ebl.arrive(&game.rankings, &p, map_id, size, now);
            drop(p);
            self.mode_todo = a.acts;
            if let Some(v) = a.visit {
                self.mode_start(Box::new(v), size, EBL_BREAK_SEC, now);
            }
            return;
        };
        let booked = &mut self.mode_entry.booked;
        let Some(mode) = booked.take_if(|v| v.which == which) else {
            let faction = game.lock().d["pilot"]["factionId"].as_i64();
            self.mode_todo = vec![Act::AddPortal(arena::exit_portal(which, size, faction))];
            return;
        };
        self.mode_start(Box::new(mode), size, ARENA_BREAK_SEC, now);
    }

    fn mode_start(&mut self, mode: Box<dyn Mode>, size: (f64, f64), break_sec: f64, now: f64) {
        let game = self.game.clone();
        let none = Map::new();
        let mut kinds = game.all_alien_kinds();
        kinds.retain(|tip, _| tip.starts_with("pm_"));
        self.mode_visit = Some(ModeVisit {
            run: Run::new(&game.mode_ctx(&none), size, 0, break_sec, now),
            mode,
            ids: BTreeMap::new(),
            kinds,
        });
    }

    pub(crate) async fn mode_tick(&mut self, now: f64) {
        if self.map_pending || self.map.is_none() {
            return;
        }
        let first = std::mem::take(&mut self.mode_todo);
        self.mode_acts(first, now).await;
        if self.mode_visit.is_none() {
            return;
        }
        let Some(living) = self.map_ask(|reply| MapCmd::Living { reply }).await else {
            return;
        };
        let Some(ship) = self.map_pos().await else {
            return;
        };
        let (game, jumping) = (self.game.clone(), self.jump.is_some());
        let Some(v) = &mut self.mode_visit else {
            return;
        };
        for a in living.iter().filter(|a| a.helper) {
            if !v.ids.values().any(|id| *id == a.id) {
                v.ids.insert(v.run.adopt(), a.id);
            }
        }
        let mut alive = BTreeMap::new();
        v.ids.retain(|unit, id| {
            let found = living.iter().find(|a| a.id == *id);
            if let Some(a) = found {
                let foe = Foe {
                    hp: a.hp,
                    at: (a.at.x, a.at.y),
                    last_hit: a.last_hit,
                    engaged: a.engaged,
                };
                alive.insert(*unit, foe);
            }
            found.is_some()
        });
        let none = Map::new();
        let acts = {
            let mut p = game.lock();
            let view = View {
                now,
                ship: (ship.x, ship.y),
                dead: p.d["ship"]["hitPoints"].as_f64().unwrap_or(1.0) <= 0.0,
                jumping,
                alive,
            };
            let ctx = game.mode_ctx(&none);
            v.run
                .tick(v.mode.as_mut(), &ctx, &mut p, &mut self.rng, &view)
        };
        self.mode_acts(acts, now).await;
    }

    async fn mode_acts(&mut self, acts: Vec<Act>, now: f64) {
        let game = self.game.clone();
        let mut over = false;
        for act in acts {
            match act {
                Act::Send(msgs) => self.reply(msgs),
                Act::Log(line) => game.log(&line),
                Act::Spawn(s) => self.mode_spawn(s, now).await,
                Act::Guard(u, on) => {
                    let id = self.mode_visit.as_ref().and_then(|v| v.ids.get(&u));
                    if let (Some(alien), Some(link)) = (id.copied(), &self.map) {
                        let tune = Tune::Guard(on);
                        let _ = link.handle.try_send(MapCmd::Tune { alien, tune });
                    }
                }
                Act::AddPortal(g) => {
                    over = true;
                    self.add_portal(g);
                }
                Act::Grant(loot, n) => {
                    let msgs = {
                        let mut p = game.lock();
                        if loot.starts_with("currency_") {
                            self.grant_loot(&mut p, &loot, n, "mod", now)
                        } else {
                            self.grant(&mut p, &loot, n, now)
                        }
                    };
                    self.reply(msgs);
                }
                Act::Prize(loot, n) => {
                    let msgs = self.prize_from(&mut game.lock(), &loot, n, "mod", now);
                    self.reply(msgs);
                }
                Act::Stats => {
                    let msgs = self.ship_stats(&mut game.lock(), now);
                    self.reply(msgs);
                }
                Act::Missile(u, amount) => {
                    let id = self.mode_visit.as_ref().and_then(|v| v.ids.get(&u));
                    if let (Some(alien), Some(link)) = (id.copied(), &self.map) {
                        let _ = link.handle.try_send(MapCmd::AlienHit {
                            player: link.player,
                            alien,
                            amount,
                            attack: 2,
                        });
                    }
                }
            }
        }
        if over {
            // the achievements and quests the end completes
            let msgs = self.progress(Events::new(), now);
            self.reply(msgs);
        }
    }

    async fn mode_spawn(&mut self, s: Spawn, now: f64) {
        let kind = self.mode_visit.as_ref().and_then(|v| v.kinds.get(&s.tip));
        let Some(mut kind) = kind.cloned() else {
            return;
        };
        if let Some(scale) = &s.scale {
            strengthen(&mut kind, scale);
        }
        kind.hunt = true;
        kind.respawn = 0.0;
        tough(&mut kind, &self.game.settings, "wave");
        let made = self.map_ask(|reply| MapCmd::WaveAlien {
            kind: Box::new(kind),
            pos: Pos::new(s.at.0, s.at.1),
            hold: now,
            reply,
        });
        let id = made.await;
        if let (Some(v), Some(id)) = (&mut self.mode_visit, id) {
            v.ids.insert(s.unit, id);
        }
    }

    /// The pilot was destroyed on a mode's map: -> the lives left, `None` when no waves run there.
    pub(crate) async fn mode_death(&mut self, now: f64) -> Option<i64> {
        let game = self.game.clone();
        let v = self.mode_visit.as_mut()?;
        let (none, view, tips) = (
            Map::new(),
            View {
                now,
                ..View::default()
            },
            BTreeMap::new(),
        );
        let (lives, acts) = {
            let mut p = game.lock();
            let mut s = Stage {
                ctx: &game.mode_ctx(&none),
                p: &mut p,
                rng: &mut self.rng,
                view: &view,
                size: (0.0, 0.0),
                tips: &tips,
                acts: Vec::new(),
            };
            let lives = v.run.on_death(v.mode.as_mut(), &mut s);
            (lives, s.acts)
        };
        self.mode_acts(acts, now).await;
        Some(lives.unwrap_or(0))
    }
}
