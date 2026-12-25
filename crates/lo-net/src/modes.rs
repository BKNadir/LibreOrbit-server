//! The PvE modes on their maps (`pve_modes.py`, `pve_common.py`): the entry windows, the waves of a visit, the death that ends it.
//! The rules are `lo_game::mode_run` and the mode's own module (`arena`).

use crate::pickup::Events;
use crate::{Game, Session, tough};
use lo_core::EntityId;
use lo_core::pyrandom::Random;
use lo_game::arena::{self, Visit, Which};
use lo_game::astral;
use lo_game::bundles::Msg;
use lo_game::echoes::{self, HALL_ARRIVAL, Level};
use lo_game::expedition::Expedition;
use lo_game::mode_run::{
    Act, Coins, Ctx, Foe, Free, Hangar, Mode, Phase, Run, Scale, Spawn, Stage, View,
};
use lo_save::Profile;
use lo_world::{AlienKind, MapCmd, Pos, Tune};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// The waits before the panel's multiplier: before the first wave, and between two.
const ARENA_WAIT: (f64, f64) = (6.0, 4.0);
const EBL_WAIT: (f64, f64) = (6.0, 2.0);
const ASTRAL_WAIT: (f64, f64) = (6.0, 3.0);
const ECHOES_WAIT: (f64, f64) = (5.0, 4.0);

/// The waves on the map the pilot is on.
pub(crate) struct ModeVisit {
    run: Run,
    mode: Box<dyn Mode>,
    pub(crate) ids: BTreeMap<u64, EntityId>,
    pub(crate) kinds: std::collections::HashMap<String, AlienKind>,
    /// The friendly ship.
    ally: Option<EntityId>,
    /// Where it was last seen.
    ally_at: Option<(f64, f64)>,
    /// An alien fell: its reward comes before what its end brings.
    fell: bool,
    /// Vortex of Greed: a session, its boxes by their hash, its evacuation zones.
    pub(crate) raid: bool,
    /// The World Boss' battle.
    pub(crate) boss: bool,
    /// The fight against Emperor Kristallon.
    pub(crate) emperor: bool,
    pub(crate) coins: BTreeMap<String, Coins>,
    pub(crate) zones: Vec<EntityId>,
}

impl ModeVisit {
    pub(crate) fn rules(&mut self) -> &mut dyn Mode {
        self.mode.as_mut()
    }

    /// Mimesis Mutiny's escort, still under way or not.
    pub(crate) fn escort(&self) -> bool {
        self.mode.own_loop() && !(self.raid || self.boss || self.emperor || self.over())
    }

    /// The World Boss' battle, still under way or not.
    pub(crate) fn battle(&self) -> bool {
        self.boss && !self.over()
    }

    pub(crate) fn over(&self) -> bool {
        self.mode.over()
    }

    /// What the fight needs to go on.
    pub(crate) fn state(&self) -> Option<Value> {
        self.mode.snapshot()
    }

    pub(crate) fn free_repair(&self, now: f64) -> Option<Free> {
        self.mode.free_repair(now)
    }

    /// Whether the mode's radiation spares this place.
    pub(crate) fn safe(&self, at: Pos) -> bool {
        self.mode.safe((at.x, at.y), self.ally_at).unwrap_or(true)
    }
}

/// The entry window's portal and the visit that was paid for.
#[derive(Default)]
pub(crate) struct Entry {
    /// `last_where`: the map class of the last window.
    pub(crate) from: Option<String>,
    booked: Option<Visit>,
    /// Deep Space Echoes' level that was started.
    level: Option<Level>,
}

impl Game {
    fn mode_ctx<'a>(&'a self, none: &'a Map<String, Value>) -> Ctx<'a> {
        Ctx {
            gates: &self.gates,
            settings: &self.settings,
            links: &self.links,
            passes: &self.mode_passes,
            kinds: self.world_data.cfg["types"].as_object().unwrap_or(none),
            hangar: self,
        }
    }
}

impl Hangar for Game {
    fn activate(&self, p: &mut Profile, rng: &mut Random, sid: &str, now: f64) -> Vec<String> {
        let said = std::cell::RefCell::new(Vec::new());
        let (modules, skills) = (&self.ship_modules, &self.skill_tree);
        // the messages are dropped: the login bundle of the next map has the ship
        self.shop.activate(
            &self.items,
            modules,
            skills,
            &self.settings,
            Some(&self.cal),
            &self.links,
            p,
            rng,
            sid,
            true,
            false,
            now,
            &|s| said.borrow_mut().push(s.to_string()),
        );
        said.into_inner()
    }
}

/// The hull and shield the profile has.
fn hull(p: &Profile) -> (f64, f64) {
    let of = |k: &str| p.d["ship"].get(k).and_then(Value::as_f64).unwrap_or(0.0);
    (of("hitPoints"), of("shield"))
}

/// `scale_npc`.
pub(crate) fn strengthen(kind: &mut AlienKind, s: &Scale) {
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
            Some("mimesis") => {
                self.escort_portal(now).await;
                return true;
            }
            Some("vortex") => {
                self.raid_portal(now).await;
                return true;
            }
            Some("world_boss") => {
                self.boss_portal(now).await;
                return true;
            }
            Some("apotheosis") => {
                self.emperor_portal(now).await;
                return true;
            }
            Some("fiesta") => {
                let window = self.game.fiesta.gate_cmd(&mut self.game.lock(), now);
                self.reply(vec![window]);
                return true;
            }
            Some("astral") => {
                self.astral_jump(now).await;
                return true;
            }
            Some("astral_reward") => {
                let game = self.game.clone();
                let log = |s: &str| game.log(s);
                let dest = game.astral.choose_gate(&mut game.lock(), gate, &log);
                self.mode_jump(dest, None, now).await;
                return true;
            }
            Some(kind) if kind.starts_with("echoes_") => {
                self.echoes_window(kind, now).await;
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

    /// The Astral CPU of the shortcut bar.
    pub(crate) fn astral_cpu(&mut self, map_id: i64) -> Option<Vec<Msg>> {
        let game = self.game.clone();
        let log = |s: &str| game.log(s);
        let (msgs, portals) = {
            let mut p = game.lock();
            let (links, set) = (&game.links, &game.settings);
            let msgs = game.astral.use_cpu(links, set, &mut p, map_id, &log)?;
            (msgs, game.astral.portals(links, &p, map_id))
        };
        for g in portals {
            self.add_portal(g);
        }
        Some(msgs)
    }

    /// The Astral portal: back to the rift, or the ships to choose from.
    async fn astral_jump(&mut self, now: f64) {
        let game = self.game.clone();
        let log = |s: &str| game.log(s);
        let there = {
            let mut p = game.lock();
            let who = &mut astral::Pilot {
                hangar: &**game,
                p: &mut p,
                rng: &mut self.rng,
                now,
            };
            game.astral.gate_jump(who, &game.items, &log)
        };
        match there {
            Ok(map) => self.mode_jump(map, None, now).await,
            Err(window) => self.reply(vec![window]),
        }
    }

    /// `RogueLiteSelectShipRequest`: the run starts.
    pub(crate) async fn astral_ship(&mut self, f: &Value, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let log = |s: &str| game.log(s);
        let there = {
            let mut p = game.lock();
            let who = &mut astral::Pilot {
                hangar: &**game,
                p: &mut p,
                rng: &mut self.rng,
                now,
            };
            game.astral.select_ship(who, f, &log)
        };
        match there {
            Ok(map) => {
                self.mode_jump(map, None, now).await;
                Vec::new()
            }
            Err(msg) => vec![msg],
        }
    }

    /// The reward chosen, or the rented ship's equipment changed.
    pub(crate) async fn astral_equip(&mut self, name: &str, f: &Value, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let (w, h) = game.links.map_size(self.here());
        let mut acts = {
            let mut p = game.lock();
            if name == "RogueLiteChangeEquipmentRequest" {
                game.astral.change_equipment(&mut p, &game.items, f)
            } else {
                let who = &mut astral::Pilot {
                    hangar: &**game,
                    p: &mut p,
                    rng: &mut self.rng,
                    now,
                };
                let size = (w as f64, h as f64);
                game.astral.select_reward(who, &game.items, f, size)
            }
        };
        // the portals open first, the rest is the answer
        let opened = Act::Astral(astral::Window::Info { at_gate: true });
        let own = acts.iter().position(|a| *a == opened).map_or(0, |i| i + 1);
        let answer = acts.split_off(own);
        self.mode_acts(acts, now).await;
        let mut msgs = Vec::new();
        let mut p = game.lock();
        for act in answer {
            match act {
                Act::Grant(loot, n) => msgs.extend(self.grant(&mut p, &loot, n, now)),
                Act::Stats => msgs.extend(self.ship_stats(&mut p, now)),
                Act::Astral(w) => msgs.push(game.astral.window(w, &mut p, &game.rankings, now)),
                _ => {}
            }
        }
        msgs
    }

    /// `on_jump`: out of the rifts.
    pub(crate) fn astral_leave(&mut self, now: f64) {
        let game = self.game.clone();
        let log = |s: &str| game.log(s);
        let who = &mut astral::Pilot {
            hangar: &**game,
            p: &mut game.lock(),
            rng: &mut self.rng,
            now,
        };
        game.astral.leaving(who, &log);
    }

    async fn ebl_jump(&mut self, now: f64) {
        let game = self.game.clone();
        let dest = game.ebl.gate_jump(&mut game.lock(), now, &|s| game.log(s));
        self.mode_jump(dest, None, now).await;
    }

    /// `PveModes.jump`: to the point, or next to the way back.
    pub(crate) async fn mode_jump(&mut self, dest: i64, at: Option<(f64, f64)>, now: f64) {
        let (x, y) = {
            let mut p = self.game.lock();
            p.ach("jump", Value::Null);
            let old = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            let faction = p.d["pilot"]["factionId"].as_i64();
            at.unwrap_or_else(|| {
                let (x, y) = self.game.links.arrival(old, dest, faction);
                (x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0))
            })
        };
        self.change_map(dest, x, y, at.is_none(), now).await;
    }

    /// The Command Hall's portals.
    async fn echoes_window(&mut self, kind: &str, now: f64) {
        let game = self.game.clone();
        let e = &game.expedition;
        let msgs = match kind {
            "echoes_entry" => {
                let hall = e.enter_hall(&game.lock());
                match hall {
                    Ok(hall) => return self.mode_jump(hall, Some(HALL_ARRIVAL), now).await,
                    Err(msg) => vec![msg],
                }
            }
            "echoes_start" => e.start_window(&game.items, &mut game.lock(), now),
            "echoes_ship" => vec![e.ship_list(&game.items, &mut game.lock(), now)],
            _ => vec![echoes::show_ui(echoes::UI_LEAVE)],
        };
        self.reply(msgs);
    }

    /// `ExpeditionActivateShipRequest`: the level starts with this ship, on its map.
    pub(crate) async fn echoes_start(&mut self, f: &Value, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let log = |s: &str| game.log(s);
        let started = {
            let mut p = game.lock();
            let mut activate = |p: &mut Profile, rng: &mut Random, sid: &str| {
                let said = game.activate(p, rng, sid, now);
                said.iter().for_each(|s| log(s));
            };
            let rng = &mut self.rng;
            let e = &game.expedition;
            e.start_level(&mut p, rng, f, now, &log, &mut activate)
        };
        match started {
            Ok((level, dest, close)) => {
                self.mode_entry.level = Some(level);
                self.mode_jump(dest, None, now).await;
                vec![close]
            }
            Err(msg) => vec![msg],
        }
    }

    /// `resend_msgs`: the hall's building again after a reload.
    pub(crate) fn mode_resend(&self, map_id: i64) -> Vec<Msg> {
        let hall = self.game.expedition.is_hall(map_id);
        let mut msgs: Vec<Msg> = hall.then(Expedition::hangar_cmd).into_iter().collect();
        if let Some(v) = &self.mode_visit {
            msgs.extend(v.mode.again(v.ally_at));
        }
        msgs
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
        let visit = {
            let mut p = game.lock();
            let log = |s: &str| game.log(s);
            game.mode_passes.os_level(&mut p, now, &log);
            let set = &game.settings;
            match game.arena.enter(name, &mut p, f, from, set, now, &log) {
                Ok(v) => v,
                Err(msgs) => return msgs,
            }
        };
        let map = visit.map;
        self.mode_entry.booked = Some(visit);
        self.mode_jump(map, None, now).await;
        Vec::new()
    }

    /// A new map: a mode's waves start there if the visit was paid for, otherwise there is only the way home.
    pub(crate) fn mode_enter(&mut self, map_id: i64, now: f64) {
        let mut first = self.mode_leave(now);
        self.mode_todo = Vec::new();
        self.mode_home = None;
        let (acts, escort) = self.escort_enter(map_id, now);
        let escorting = escort.is_some();
        self.escorting
            .store(escorting, std::sync::atomic::Ordering::SeqCst);
        self.boss_fight
            .store(false, std::sync::atomic::Ordering::SeqCst);
        first.extend(acts);
        let (week, fight) = self.emperor_enter(map_id, now);
        let fighting = fight.is_some();
        if let Some(run) = fight {
            if let Some(link) = &self.map {
                let _ = link.handle.try_send(MapCmd::OpenGate { wide: false });
            }
            self.mode_start(Box::new(run), (0.0, 0.0), ARENA_WAIT, now);
            self.mode_visit.iter_mut().for_each(|v| v.emperor = true);
            self.escorting
                .store(true, std::sync::atomic::Ordering::SeqCst);
        } else if let Some(run) = escort {
            if let Some(link) = &self.map {
                let _ = link.handle.try_send(MapCmd::OpenGate { wide: false });
            }
            self.mode_start(Box::new(run), (0.0, 0.0), ARENA_WAIT, now);
        } else if map_id == self.game.vortex.map() {
            let (acts, run) = self.raid_enter(map_id, now);
            first.extend(acts);
            if let Some(run) = run {
                if let Some(link) = &self.map {
                    let _ = link.handle.try_send(MapCmd::OpenGate { wide: false });
                }
                self.mode_start(Box::new(run), (0.0, 0.0), ARENA_WAIT, now);
                self.mode_visit.iter_mut().for_each(|v| v.raid = true);
                self.escorting
                    .store(true, std::sync::atomic::Ordering::SeqCst);
            }
        } else if map_id == self.game.world_boss.map() {
            let (acts, run) = self.boss_enter(map_id, now);
            first.extend(acts);
            if let Some(run) = run {
                if let Some(link) = &self.map {
                    let _ = link.handle.try_send(MapCmd::OpenGate { wide: false });
                }
                self.mode_start(Box::new(run), (0.0, 0.0), ARENA_WAIT, now);
                self.mode_visit.iter_mut().for_each(|v| v.boss = true);
                for flag in [&self.escorting, &self.boss_fight] {
                    flag.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
        } else {
            self.mode_open(map_id, now);
        }
        self.mode_todo.splice(0..0, first);
        // the calendar's events come after the modes, and after a gate's own first messages
        if fighting || self.gate_visit.is_none() {
            self.mode_todo.extend(week);
        } else {
            let gifts = |a: &Act| matches!(a, Act::Prize(..));
            let (gifts, texts): (Vec<Act>, Vec<Act>) = week.into_iter().partition(gifts);
            self.mode_todo.extend(gifts);
            let texts = self.emperor_say(texts);
            self.gate_todo.push(lo_game::gate_run::Act::Send(texts));
        }
    }

    /// The visit is over: what it leaves behind.
    pub(crate) fn mode_leave(&mut self, now: f64) -> Vec<Act> {
        let visit = self.mode_visit.take();
        if let Some(v) = &visit
            && let Some(state) = v.state()
        {
            let saved = if v.emperor {
                &mut self.harvest.saved
            } else {
                &mut self.boss_saved
            };
            *saved = Some(state);
        }
        let over = visit.map(|mut v| v.mode.leave(&mut self.game.lock(), now));
        over.unwrap_or_default()
    }

    /// The modes on their own maps.
    fn mode_open(&mut self, map_id: i64, now: f64) {
        let game = self.game.clone();
        let which = game.arena.on_map(map_id);
        let echoes = game.expedition.on_map(map_id);
        let astral = game.astral.on_map(map_id);
        if which.is_none() && !echoes && !astral && !game.ebl.on_map(map_id) {
            return;
        }
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(MapCmd::OpenGate { wide: false });
        }
        let (w, h) = game.links.map_size(map_id);
        let size = (w as f64, h as f64);
        if echoes {
            let level = self.mode_entry.level.take();
            let none = Map::new();
            let ctx = game.mode_ctx(&none);
            let a = {
                let mut p = game.lock();
                game.expedition.arrive(&ctx, &mut p, map_id, level, now)
            };
            self.mode_todo = a.acts;
            if let Some(v) = a.visit {
                self.mode_start(Box::new(v), size, ECHOES_WAIT, now);
            }
            return;
        }
        if astral {
            let a = {
                let who = &mut astral::Pilot {
                    hangar: &**game,
                    p: &mut game.lock(),
                    rng: &mut self.rng,
                    now,
                };
                game.astral.arrive(who, size)
            };
            self.mode_todo = a.acts;
            if let Some(v) = a.visit {
                self.mode_start(Box::new(v), size, ASTRAL_WAIT, now);
            }
            if let Some(v) = self.mode_visit.as_mut().filter(|_| a.cleared) {
                v.run.phase = Phase::Hold;
            }
            return;
        }
        let Some(which) = which else {
            let p = game.lock();
            let a = game.ebl.arrive(&game.rankings, &p, map_id, size, now);
            drop(p);
            self.mode_todo = a.acts;
            if let Some(v) = a.visit {
                self.mode_start(Box::new(v), size, EBL_WAIT, now);
            }
            return;
        };
        let booked = &mut self.mode_entry.booked;
        let Some(mode) = booked.take_if(|v| v.which == which) else {
            let faction = game.lock().d["pilot"]["factionId"].as_i64();
            self.mode_todo = vec![Act::AddPortal(arena::exit_portal(which, size, faction))];
            return;
        };
        self.mode_start(Box::new(mode), size, ARENA_WAIT, now);
    }

    fn mode_start(&mut self, mode: Box<dyn Mode>, size: (f64, f64), wait: (f64, f64), now: f64) {
        let game = self.game.clone();
        let none = Map::new();
        self.mode_visit = Some(ModeVisit {
            run: Run::new(&game.mode_ctx(&none), size, 0, wait, now),
            mode,
            ids: BTreeMap::new(),
            kinds: game.all_alien_kinds(),
            ally: None,
            ally_at: None,
            fell: false,
            raid: false,
            boss: false,
            emperor: false,
            coins: BTreeMap::new(),
            zones: Vec::new(),
        });
    }

    pub(crate) async fn mode_tick(&mut self, now: f64) {
        if self.map_pending || self.map.is_none() {
            return;
        }
        let first = std::mem::take(&mut self.mode_todo);
        self.mode_acts(first, now).await;
        if let Some((home, _)) = self.mode_home.filter(|(_, at)| now >= *at) {
            self.mode_home = None;
            let at = self.home_station(home);
            return self.mode_jump(home, Some(at), now).await;
        }
        if self.mode_visit.is_none() {
            return;
        }
        self.boss_due(now);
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
        let gone = |id: &EntityId| !living.iter().any(|a| a.id == *id);
        if !v.fell && v.ids.values().any(gone) {
            v.fell = true;
            return;
        }
        v.fell = false;
        for a in living.iter().filter(|a| a.helper) {
            if !v.ids.values().any(|id| *id == a.id) {
                v.ids.insert(v.run.adopt(), a.id);
            }
        }
        let friend = living.iter().find(|a| Some(a.id) == v.ally);
        let ally = friend.map(|a| (a.at.x, a.at.y));
        let ally_hp = friend.map_or(0, |a| a.hp);
        v.ally_at = ally.or(v.ally_at);
        let mut alive = BTreeMap::new();
        v.ids.retain(|unit, id| {
            let found = living.iter().find(|a| a.id == *id);
            if let Some(a) = found {
                let foe = Foe {
                    hp: a.hp,
                    shield: a.shield,
                    taken: a.taken,
                    at: (a.at.x, a.at.y),
                    last_hit: a.last_hit,
                    engaged: a.engaged,
                };
                alive.insert(*unit, foe);
            }
            found.is_some()
        });
        let none = Map::new();
        let (acts, more) = {
            let mut p = game.lock();
            let had = hull(&p);
            let view = View {
                now,
                ship: (ship.x, ship.y),
                dead: p.d["ship"]["hitPoints"].as_f64().unwrap_or(1.0) <= 0.0,
                jumping,
                alive,
                ally,
                ally_hp,
            };
            let ctx = game.mode_ctx(&none);
            let rng = &mut self.rng;
            let acts = v.run.tick(v.mode.as_mut(), &ctx, &mut p, rng, &view);
            let has = hull(&p);
            (acts, (has.0 - had.0, has.1 - had.1))
        };
        self.tell_map(more.0, more.1);
        self.mode_acts(acts, now).await;
    }

    pub(crate) async fn mode_acts(&mut self, acts: Vec<Act>, now: f64) {
        let game = self.game.clone();
        let mut over = false;
        for act in acts {
            match act {
                Act::Send(msgs) => self.reply(msgs),
                Act::Log(line) => game.log(&line),
                Act::Line(key) => {
                    let (name, f) = game.items.legacy(&format!("0|A|STM|{key}"));
                    self.reply(vec![(name.to_string(), f)]);
                }
                Act::Spawn(s) => self.mode_spawn(s, true, now).await,
                Act::Wild(s) => self.mode_spawn(s, false, now).await,
                Act::Coins(c) => self.coin_box(c, now),
                Act::CoinsGone(units) => self.coins_gone(&units),
                Act::Zone(at) => self.raid_zone(at).await,
                Act::ZonesOff => self.zones_off(),
                Act::Repairs => self.death_again(now),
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
                Act::Ally(tip, at, hp, shield) => self.mode_ally(&tip, at, (hp, shield), now).await,
                Act::AllyMove(to, speed) => {
                    let id = self.mode_visit.as_ref().and_then(|v| v.ally);
                    if let (Some(id), Some(link)) = (id, &self.map) {
                        let to = Pos::new(to.0, to.1);
                        let _ = link.handle.try_send(MapCmd::MoveAlien { id, to, speed });
                    }
                }
                Act::AllyStop(at) => {
                    let id = self.mode_visit.as_ref().and_then(|v| v.ally);
                    if let (Some(id), Some(link)) = (id, &self.map) {
                        let pos = Pos::new(at.0, at.1);
                        let _ = link.handle.try_send(MapCmd::TeleportAlien { id, pos });
                    }
                }
                Act::AllyBoom => {
                    let id = self.mode_visit.as_mut().and_then(|v| v.ally.take());
                    if let (Some(id), Some(link)) = (id, &self.map) {
                        let _ = link.handle.try_send(MapCmd::Ally(None));
                        let _ = link.handle.try_send(MapCmd::BlowUp { id });
                    }
                }
                Act::Resource(loot, n) => {
                    let msgs = self.resource_now(&mut game.lock(), &loot, n);
                    self.reply(msgs);
                }
                Act::Money => {
                    let msgs = game.shop.money_msgs(&game.items, &game.lock());
                    self.reply(msgs);
                }
                Act::Home(map, delay) => self.mode_home = Some((map, now + delay)),
                Act::AllyGone => {
                    let id = self.mode_visit.as_mut().and_then(|v| v.ally.take());
                    if let (Some(id), Some(link)) = (id, &self.map) {
                        let _ = link.handle.try_send(MapCmd::Ally(None));
                        let _ = link.handle.try_send(MapCmd::RemoveAlien { id });
                    }
                }
                Act::Clear => {
                    let ids = self.mode_visit.as_mut().map(|v| std::mem::take(&mut v.ids));
                    if let Some(link) = &self.map {
                        for id in ids.unwrap_or_default().into_values() {
                            let _ = link.handle.try_send(MapCmd::RemoveAlien { id });
                        }
                    }
                }
                Act::KeyedBox(tip, at, life) => {
                    if let Some(link) = &self.map {
                        let _ = link.handle.try_send(MapCmd::AddBox {
                            hash: format!("ECHO-{:08x}", self.rng.randint(0, 0xffff_ffff)),
                            tip,
                            pos: Pos::new(at.0, at.1),
                            end_time: life.map(|sec| now + sec),
                        });
                    }
                }
                Act::Astral(w) => {
                    let msg = game.astral.window(w, &mut game.lock(), &game.rankings, now);
                    self.reply(vec![msg]);
                }
                Act::Missile(u, amount) => {
                    let id = self.mode_visit.as_ref().and_then(|v| v.ids.get(&u));
                    if let (Some(alien), Some(link)) = (id.copied(), &self.map) {
                        let _ = link.handle.try_send(MapCmd::AlienHit {
                            player: link.player,
                            alien,
                            amount,
                            attack: 2,
                            asset: false,
                        });
                    }
                }
                act => self.boss_act(act),
            }
        }
        if over {
            // the achievements and quests the end completes
            let msgs = self.progress(Events::new(), now);
            self.reply(msgs);
        }
    }

    async fn mode_ally(&mut self, tip: &str, at: (f64, f64), hull: (i64, i64), now: f64) {
        let kind = self.mode_visit.as_ref().and_then(|v| v.kinds.get(tip));
        let Some(mut kind) = kind.cloned() else {
            return;
        };
        (kind.hp, kind.shield) = hull;
        (kind.data["hp"], kind.data["shield"]) = (hull.0.into(), hull.1.into());
        (kind.friendly, kind.respawn) = (true, 0.0);
        let made = self.map_ask(|reply| MapCmd::WaveAlien {
            kind: Box::new(kind),
            pos: Pos::new(at.0, at.1),
            hold: now,
            ambush: None,
            reply,
        });
        let id = made.await;
        if let (Some(v), Some(link)) = (&mut self.mode_visit, &self.map) {
            v.ally = id;
            let _ = link.handle.try_send(MapCmd::Ally(id));
        }
    }

    /// `wave`: it comes for the pilot; otherwise it lives there like a map's own.
    async fn mode_spawn(&mut self, s: Spawn, wave: bool, now: f64) {
        let kind = self.mode_visit.as_ref().and_then(|v| v.kinds.get(&s.tip));
        let Some(mut kind) = kind.cloned() else {
            return;
        };
        if let Some(scale) = &s.scale {
            strengthen(&mut kind, scale);
        }
        kind.hunt = wave && s.lair.is_none();
        kind.respawn = 0.0;
        // the kinds have the maps' toughness
        if wave {
            tough(&mut kind, &self.game.settings, "wave");
        }
        let made = self.map_ask(|reply| MapCmd::WaveAlien {
            kind: Box::new(kind),
            pos: Pos::new(s.at.0, s.at.1),
            hold: now,
            ambush: s.lair,
            reply,
        });
        let id = made.await;
        if let (Some(v), Some(id)) = (&mut self.mode_visit, id) {
            v.ids.insert(s.unit, id);
        }
    }

    /// The mode's own free repair: where it brings the pilot back.
    pub(crate) fn mode_revive(&mut self, now: f64) -> Option<Pos> {
        let v = self.mode_visit.as_mut()?;
        let at = v.mode.revive(&mut self.rng, now)?;
        Some(Pos::new(at.0, at.1))
    }

    /// The pilot was destroyed on a mode's map: -> the lives left, `None` when no waves run there.
    pub(crate) async fn mode_death(&mut self, at: Pos, now: f64) -> Option<i64> {
        let game = self.game.clone();
        let v = self.mode_visit.as_mut()?;
        let (none, view, tips) = (
            Map::new(),
            View {
                now,
                ship: (at.x, at.y),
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
                over: false,
            };
            let lives = v.run.on_death(v.mode.as_mut(), &mut s);
            let acts = s.acts;
            // a rented ship gone, the pilot's own is back with its hull: still destroyed until the repair
            p.d["ship"]["hitPoints"] = 0.into();
            (lives, acts)
        };
        self.mode_acts(acts, now).await;
        Some(lives.unwrap_or(0))
    }
}
