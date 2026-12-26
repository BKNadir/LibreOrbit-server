//! A gate map in a session (`galaxy_gates.Run`): the waves' engine (`lo_game::gate_run`) decides, this module carries it out on the
//! pilot's own map; the rewards of a completed gate (`Gates.finish`).

use crate::pickup::{Events, event};
use crate::{DeathCtx, FromMap, Game, JumpState, Session, death_ctx};
use lo_core::EntityId;
use lo_core::settings::truthy;
use lo_game::bundles::Msg;
use lo_game::gate_run::{Act, Ctx, Run, Spawn, View};
use lo_game::kill::Amounts;
use lo_game::mode_run::Free;
use lo_game::shop::Shop;
use lo_save::Profile;
use lo_world::{AlienKind, MapCmd, Pos, Tune};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};

/// Hades: the pilot may come back on the gate map for that long.
const RESPAWN_SEC: f64 = 30.0;
/// The death screen's option for it.
pub(crate) const REPAIR_RAID_GATE: i64 = 7;
/// Vortex of Greed's (`STRIKE_AND_EXIT`).
pub(crate) const REPAIR_SESSION: i64 = 13;

/// One visit of a gate map.
pub(crate) struct Visit {
    pub(crate) run: Run,
    kinds: HashMap<String, AlienKind>,
    /// The run's aliens on the map.
    ids: BTreeMap<u64, EntityId>,
    /// The way home by itself: when, by which portal.
    leave: Option<(f64, Value)>,
    /// Lives left at the last death, and when it was.
    fell: Option<(i64, f64)>,
}

/// What a completed gate gave.
pub(crate) struct Finished {
    parts: usize,
    /// Kronos parts: `(new, total)`.
    kronos: Option<(i64, i64)>,
    money: Amounts,
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

impl Game {
    pub(crate) fn gate_ctx(&self) -> Ctx<'_> {
        Ctx {
            gates: &self.gates,
            items: &self.items,
            settings: &self.settings,
            events: &self.event_portals,
            cal: &self.cal,
            links: &self.links,
            ranks: &self.rankings,
        }
    }
}

impl Session {
    /// A new map: a gate's waves start there.
    pub(crate) fn gate_enter(&mut self, map_id: i64, now: f64) {
        self.gate_visit = None;
        let game = self.game.clone();
        let mine = game.gates.on_map(map_id);
        let event = mine.is_none();
        let Some(key) = mine.or_else(|| game.event_portals.on_map(map_id)) else {
            return;
        };
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(MapCmd::OpenGate { wide: true });
        }
        let mut kinds = game.all_alien_kinds();
        let own = format!("{}_{key}_", if event { "eg" } else { "gg" });
        kinds.retain(|tip, _| tip.starts_with(&own));
        let (w, h) = game.links.map_size(map_id);
        let (run, acts) = {
            let mut p = game.lock();
            game.gates.ensure(&mut p);
            if event {
                game.event_portals.record(&mut p, key);
            }
            Run::new(
                &game.gate_ctx(),
                &mut p,
                (key, event),
                map_id,
                (w as f64, h as f64),
                now,
            )
        };
        self.gate_visit = Some(Visit {
            run,
            kinds,
            ids: BTreeMap::new(),
            leave: None,
            fell: None,
        });
        self.gate_todo = acts;
    }

    /// Ten times a second: the waves go on.
    pub(crate) async fn gate_tick(&mut self, now: f64) {
        if self.map_pending || self.map.is_none() || self.gate_visit.is_none() {
            return;
        }
        let first = std::mem::take(&mut self.gate_todo);
        self.gate_acts(first, now).await;
        let Some(living) = self.map_ask(|reply| MapCmd::Living { reply }).await else {
            return;
        };
        let Some(ship) = self.map_pos().await else {
            return;
        };
        let game = self.game.clone();
        let jumping = self.jump.is_some();
        let Some(v) = &mut self.gate_visit else {
            return;
        };
        for a in living.iter().filter(|a| a.helper) {
            if !v.ids.values().any(|id| *id == a.id) {
                v.ids.insert(v.run.adopt(), a.id);
            }
        }
        let bare: Vec<EntityId> = living
            .iter()
            .filter(|a| a.shield <= 0)
            .map(|a| a.id)
            .collect();
        let living: HashMap<EntityId, (i64, Pos)> =
            living.into_iter().map(|a| (a.id, (a.hp, a.at))).collect();
        v.ids.retain(|_, id| living.contains_key(id));
        let alive = v.ids.iter().map(|(u, id)| {
            let (hp, at) = living[id];
            (*u, (hp, (at.x, at.y)))
        });
        let mut view = View {
            now,
            ship: (ship.x, ship.y),
            dead: false,
            jumping,
            alive: alive.collect(),
            bare: v
                .ids
                .iter()
                .filter(|(_, id)| bare.contains(id))
                .map(|(u, _)| *u)
                .collect(),
        };
        let acts = {
            let mut p = game.lock();
            view.dead = p.d["ship"]["hitPoints"].as_f64().unwrap_or(1.0) <= 0.0;
            v.run.tick(&game.gate_ctx(), &mut p, &mut self.rng, &view)
        };
        self.gate_acts(acts, now).await;
        self.gate_leave(view.dead, now).await;
    }

    async fn gate_acts(&mut self, acts: Vec<Act>, now: f64) {
        for act in acts {
            match act {
                Act::Send(msgs) => self.reply(msgs),
                Act::Log(line) => self.game.log(&line),
                Act::Spawn(s) => self.gate_spawn(s, now).await,
                Act::Guard(u, on) => self.gate_tune(u, Tune::Guard(on)),
                Act::Shield(u, on) => self.gate_tune(u, Tune::Shield(on)),
                Act::Floor(u, hp) => self.gate_tune(u, Tune::Floor(hp)),
                Act::AddPortal(g) => self.add_portal(g),
                Act::RemovePortal(id) => self.remove_portal(id),
                Act::Wave(total) => self.event_gate_wave(total),
                Act::AutoJump(g, wait) => {
                    if let Some(v) = &mut self.gate_visit {
                        v.leave = Some((now + wait, g));
                    }
                }
                Act::Started => {
                    if let Some(v) = &self.gate_visit {
                        self.gate_start.insert(v.run.key.clone(), now);
                    }
                }
                Act::Complete if self.event_gate().is_some() => self.event_gate_complete(now),
                Act::Complete => self.gate_complete(now),
                Act::Heal(n) => self.gate_heal(n),
                Act::Hurt(u, amount) => {
                    let alien = self.gate_visit.as_ref().and_then(|v| v.ids.get(&u));
                    if let (Some(alien), Some(link)) = (alien.copied(), &self.map) {
                        let _ = link.handle.try_send(MapCmd::AlienHit {
                            player: link.player,
                            alien,
                            amount,
                            attack: 0,
                            asset: true,
                        });
                    }
                }
            }
        }
    }

    async fn gate_spawn(&mut self, s: Spawn, now: f64) {
        let kind = self.gate_visit.as_ref().and_then(|v| v.kinds.get(&s.tip));
        let Some(mut kind) = kind.cloned() else {
            return;
        };
        kind.hunt = true;
        kind.gate = true;
        kind.keep = lo_game::gate_run::RING;
        kind.permanent = s.permanent;
        kind.respawn = 0.0;
        if s.own_look {
            let look = json!(self.game.lock().ship_look(None));
            kind.create["typeId"] = look.clone();
            kind.model = look;
        }
        crate::tough(&mut kind, &self.game.settings, "wave");
        let cmd = |reply| MapCmd::WaveAlien {
            kind: Box::new(kind),
            pos: Pos::new(s.at.0, s.at.1),
            hold: s.hold.unwrap_or(now),
            ambush: None,
            reply,
        };
        let id = self.map_ask(cmd).await;
        if let (Some(v), Some(id)) = (&mut self.gate_visit, id) {
            v.ids.insert(s.unit, id);
        }
    }

    fn gate_tune(&self, unit: u64, tune: Tune) {
        let id = self.gate_visit.as_ref().and_then(|v| v.ids.get(&unit));
        if let (Some(alien), Some(link)) = (id.copied(), &self.map) {
            let _ = link.handle.try_send(MapCmd::Tune { alien, tune });
        }
    }

    // ------------------------------------------------------------ portals that come and go
    /// `add_gate`: a portal that opens while the pilot is on the map.
    pub(crate) fn add_portal(&mut self, g: Value) {
        let game = self.game.clone();
        let map_id = int(&game.lock().d["position"]["mapId"]);
        let (w, h) = game.links.map_size(map_id);
        let Some(gc) = &mut self.gate_ctx else {
            return;
        };
        if gc.gates.iter().any(|x| x["gateId"] == g["gateId"]) {
            return;
        }
        let design = g["designId"]
            .as_i64()
            .and_then(|d| game.links.layout.design_pos(map_id, d))
            .map(|(x, y)| (x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)));
        let g = lo_game::extra_portals::fit_gate(design, w, h, &gc.gates, g);
        gc.gates.push(g.clone());
        let shown = lo_game::extra_portals::jumpgate_create(&g);
        self.extra_gates.push(g);
        self.reply(shown.into_iter().collect());
    }

    pub(crate) fn remove_portal(&mut self, id: i64) {
        let Some(gc) = &mut self.gate_ctx else {
            return;
        };
        let n = gc.gates.len();
        gc.gates.retain(|g| g["gateId"] != id);
        self.extra_gates.retain(|g| g["gateId"] != id);
        if gc.gates.len() == n {
            return;
        }
        if self.near_gate == Some(id) {
            self.near_gate = None;
        }
        self.reply(vec![(
            "JumpGateRemoveCommand".to_string(),
            json!({"gateId": id}),
        )]);
    }

    /// A gate was prepared: its portal in X-1, if the pilot is there.
    pub(crate) fn gate_prepared(&mut self) {
        let game = self.game.clone();
        let portals = {
            let p = game.lock();
            let map_id = int(&p.d["position"]["mapId"]);
            let fac = p.d["pilot"].get("factionId").and_then(Value::as_i64);
            let station = game.templates.station(&game.links, map_id, fac);
            game.gates.home_portals(&p, map_id, station.as_ref())
        };
        for g in portals {
            self.add_portal(g);
        }
    }

    /// `auto_jump`: the pilot goes home by itself.
    async fn gate_leave(&mut self, dead: bool, now: f64) {
        let Some(v) = &mut self.gate_visit else {
            return;
        };
        let Some((_, g)) = v.leave.take_if(|l| now >= l.0) else {
            return;
        };
        if dead || self.jump.is_some() {
            return;
        }
        let game = self.game.clone();
        let dest = int(&g["target"]);
        let fac = game.lock().d["pilot"]["factionId"].as_i64();
        let st = game.templates.station(&game.links, dest, fac);
        let at = |k: &str| st.as_ref().and_then(|s| s[k].as_f64()).unwrap_or(0.0);
        self.reply(vec![(
            "JumpInitiatedCommand".to_string(),
            json!({"mapId": dest, "gateId": g["gateId"]}),
        )]);
        *self.attack.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.jump = Some(JumpState {
            at: now + lo_game::map_links::JUMP_DELAY_SEC,
            dest,
            arrive: (at("posX"), at("posY")),
            at_portal: false,
            event_gate: None,
            astral_exit: false,
        });
    }

    // ------------------------------------------------------------ death
    /// The pilot was destroyed on a gate map: a life less, and a death screen with the free repair at the base.
    pub(crate) async fn gate_death(
        &mut self,
        by: Option<u64>,
        killer: String,
        cause: i64,
        pos: Pos,
        now: f64,
    ) {
        if let Some(ctx) = self.deathmatch_fell(by, pos, now) {
            return self.show_death(&killer, cause, ctx);
        }
        if let Some(ctx) = self.sectors_fell(by, pos, now) {
            return self.show_death(&killer, cause, ctx);
        }
        let game = self.game.clone();
        let Some(v) = &mut self.gate_visit else {
            // a mode's map: the visit is over; without one, a death like any other
            let left = self.mode_death(pos, now).await.map(|n| (n, None));
            let ctx = death_ctx(&game, pos, Vec::new(), left, self.free_repair());
            self.show_death(&killer, cause, ctx);
            return;
        };
        let (lives, acts) = v.run.on_death(&game.gate_ctx(), &mut game.lock(), now);
        let lives = lives.unwrap_or(0);
        v.fell = Some((lives, now));
        let raid = v.run.key == "hades" && lives > 0;
        self.gate_acts(acts, now).await;
        let ctx = death_ctx(
            &game,
            pos,
            Vec::new(),
            Some((lives, raid.then_some(RESPAWN_SEC as i64 - 1))),
            None,
        );
        if raid {
            // the choice to come back is lifted when its time is over
            let (tx, gone) = (self.events_tx.clone(), RESPAWN_SEC + 0.5);
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs_f64(gone)).await;
                let _ = tx.send(FromMap::RaidOver);
            });
        }
        self.show_death(&killer, cause, ctx);
    }

    /// The death screen's options again: in Hades the way back has less time left, then none.
    pub(crate) fn raid_over(&mut self, now: f64) {
        let game = self.game.clone();
        let dead = game.lock().d["ship"]["hitPoints"].as_f64().unwrap_or(1.0) <= 0.0;
        let fell = self.gate_visit.as_ref().and_then(|v| v.fell);
        let Some((lives, at)) = fell.filter(|_| dead) else {
            return;
        };
        let raid = self
            .gate_visit
            .as_ref()
            .is_some_and(|v| v.run.key == "hades" && lives > 0);
        let left = Some(RESPAWN_SEC - (now - at)).filter(|s| raid && *s > 0.0);
        let left = left.map(|s| s as i64);
        let pos = {
            let shown = self.death.lock().unwrap_or_else(|e| e.into_inner());
            shown.as_ref().map_or(Pos::new(0.0, 0.0), |c| c.pos)
        };
        let ctx = death_ctx(&game, pos, Vec::new(), Some((lives, left)), None);
        self.reply(vec![(
            "KillScreenUpdateCommand".to_string(),
            json!({"options": ctx.options}),
        )]);
        *self.death.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
    }

    fn free_repair(&self) -> Option<Free> {
        let v = self.mode_visit.as_ref()?;
        v.free_repair(lo_core::pytime::now())
    }

    /// The same on a mode's map.
    pub(crate) fn death_again(&mut self, now: f64) {
        if self.gate_visit.is_some() {
            return self.raid_over(now);
        }
        let game = self.game.clone();
        let shown = self.death.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(shown) = shown else {
            return;
        };
        let duel = self.deathmatch_options(shown.pos, now);
        let duel = duel.or_else(|| self.sectors_options(shown.pos, now));
        let ctx = match &self.mode_visit {
            _ if duel.is_some() => duel.unwrap_or(shown),
            Some(_) => {
                let free = self.free_repair();
                death_ctx(&game, shown.pos, Vec::new(), Some((0, None)), free)
            }
            None => shown,
        };
        self.reply(vec![(
            "KillScreenUpdateCommand".to_string(),
            json!({"options": ctx.options}),
        )]);
        *self.death.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
    }

    /// Hades: back in the middle of the gate map; the wave goes on.
    pub(crate) async fn gate_revive(&mut self, now: f64) -> Option<Pos> {
        let game = self.game.clone();
        let v = self.gate_visit.as_mut()?;
        let acts = v.run.revive(&game.gate_ctx());
        let (w, h) = game.links.map_size(v.run.map);
        self.gate_acts(acts, now).await;
        Some(Pos::new((w / 2) as f64, (h / 2) as f64))
    }

    fn show_death(&mut self, killer: &str, cause: i64, ctx: DeathCtx) {
        let game = self.game.clone();
        let msgs = crate::death_msgs(
            &game,
            &self.kill_screen,
            &self.pet_active,
            killer,
            cause,
            &ctx,
        );
        *self.death.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
        self.reply(msgs);
    }

    // ------------------------------------------------------------ the end
    /// `Run.complete`: the rewards, then home.
    fn gate_complete(&mut self, now: f64) {
        let game = self.game.clone();
        let Some(v) = &self.gate_visit else {
            return;
        };
        let (key, map) = (v.run.key.clone(), v.run.map);
        let start = self.gate_start.remove(&key);
        let mut events = Events::new();
        let (mut msgs, info, home) = {
            let mut p = game.lock();
            if let Some(t0) = start {
                record_time(&mut p, &key, now - t0);
            }
            let (msgs, info) = self.gate_finish(&mut p, &key, false, 1.0, &mut events, now);
            let fac = p.d["pilot"]["factionId"].as_i64();
            (msgs, info, lo_game::extra_portals::home_map(fac))
        };
        let out = game.gates.exit_portal(&key, map, home, false);
        self.add_portal(out.clone());
        let wait = game.gates.d["exit_wait_sec"].as_f64().unwrap_or(5.0);
        let Some(v) = &mut self.gate_visit else {
            return;
        };
        v.leave = Some((now + wait, out));
        let g = &game.gates.d["gates"][&key];
        msgs.push((
            "GalaxyGateBuilderGateCompleteCommand".to_string(),
            json!({"gateId": g["uid"], "currPart": info.parts}),
        ));
        {
            let (ctx, p) = (game.gate_ctx(), game.lock());
            let waves = list(&g["waves"]).len().to_string();
            let vals = [("wave", waves), ("sec", "0".to_string())];
            msgs.extend(
                v.run
                    .say(&ctx, &p, "wave_finished", &vals, &[])
                    .into_iter()
                    .take(1),
            );
            msgs.extend(v.run.say(&ctx, &p, "done", &[], &[]));
            if let Some((got, total)) = info.kronos {
                let sk = if got == 1 { "s" } else { "p" }.to_string();
                let count = [("COUNT", got.to_string())];
                msgs.extend(v.run.say(&ctx, &p, "kronos_part", &[("sk", sk)], &count));
                if total
                    >= game
                        .gates
                        .kronos()
                        .map_or(0, |k| int(&game.gates.d["gates"][k]["part"]))
                {
                    msgs.push(Shop::screen_key(
                        "log_msg_gg_build_complete_kronos",
                        false,
                        &[],
                    ));
                }
            }
        }
        msgs.extend(self.progress(events, now));
        self.reply(msgs);
    }

    pub(crate) fn prize(&mut self, p: &mut Profile, loot: &str, n: i64, now: f64) -> Vec<Msg> {
        self.prize_from(p, loot, n, "gate", now)
    }

    /// `shop.prize`; `source`: the panel's setting.
    pub(crate) fn prize_from(
        &mut self,
        p: &mut Profile,
        loot: &str,
        n: i64,
        source: &str,
        now: f64,
    ) -> Vec<Msg> {
        let game = self.game.clone();
        let got = game.shop.prize(
            &game.items,
            &game.ship_modules,
            &game.skill_tree,
            &game.settings,
            Some(&game.cal),
            p,
            &mut self.rng,
            &self.menu.status_cache,
            loot,
            n,
            source,
            now,
            &|s| game.log(s),
        );
        got.unwrap_or_default()
    }

    /// The money of a completed gate. Dispatch shows the counters only.
    pub(crate) fn gate_money(
        &mut self,
        p: &mut Profile,
        g: Amounts,
        dispatch: bool,
        now: f64,
    ) -> Vec<Msg> {
        let game = self.game.clone();
        let tot = game
            .kills
            .gain(p, &game.bank, g, Some("galaxy_gate_done"), "");
        if dispatch {
            return game.shop.money_msgs(&game.items, p);
        }
        let uid = p.user_id().unwrap_or(0);
        self.gain_msgs(p, uid, &tot, &g, None, now)
    }

    /// `Gates.finish`: the rewards of a completed gate, a Kronos part, the gate starts over.
    pub(crate) fn gate_finish(
        &mut self,
        p: &mut Profile,
        key: &str,
        dispatch: bool,
        multiplier: f64,
        events: &mut Events,
        now: f64,
    ) -> (Vec<Msg>, Finished) {
        let game = self.game.clone();
        let (gates, set, cal) = (&game.gates, &game.settings, &game.cal);
        gates.ensure(p);
        let g = &gates.d["gates"][key];
        let r = &g["reward"];
        let double = if cal.is_active("gg_double_reward", now) {
            2
        } else {
            1
        };
        let first = int(&p.d["gates"]["gates"][key]["done"]) == 0;
        let kind = format!("{}_GATE", key.to_uppercase());
        p.ach("gate", json!({"type": kind, "dispatch": dispatch}));
        if !dispatch && cal.is_active("battle_for_influence", now) {
            let pts = cal
                .event("battle_for_influence")
                .and_then(|e| e.data.get("influence"));
            p.ach(
                "influence",
                json!({"points": pts.map_or(0, |v| int(&v[key]))}),
            );
        }
        let mut of_event = Vec::new();
        if !dispatch {
            let mut give = |p: &mut Profile, loot: &str, n: i64| self.prize(p, loot, n, now);
            let points = game.event_points.lock();
            let points = points.unwrap_or_else(|e| e.into_inner());
            of_event = points.gate(p, key, cal, now, &mut give);
        }
        // EP and honor with the pilot's bonuses; Dispatch has none
        let base = f64::from(double) * multiplier;
        let (mut ep, mut honor) = (base, base);
        let sum = |all: &[(String, f64)], k: &str| -> f64 {
            all.iter().filter(|m| m.0 == k).map(|m| m.1).sum()
        };
        let boosts = lo_game::booster::mods(&game.items, p, set, now);
        if !dispatch {
            let mods = game.mods(p, &mut self.rng, now);
            let formation = lo_game::stats::formation_loot(&game.items, &p.d["formation"]);
            let own = lo_game::stats::design_mods_in(&game.items, p, None, None);
            let ship = lo_game::stats::ship_mods(&game.items, &game.ship_modules, p, &mut self.rng);
            let of = |v: &Value| v.as_f64().unwrap_or(0.0);
            let gear = of(&game.items.e["formations"][&formation]["honor"])
                + own.get("honor").map_or(0.0, of)
                + ship.get("honor").map_or(0.0, of);
            let skills = game.skill_tree.mods(p);
            ep *= 1.0 + sum(&boosts, "ep") + p.cbs_mod("ep") + mods.get("gate_ep").map_or(0.0, of);
            let clan = p.cbs_mod("honor");
            honor *=
                (1.0 + gear) * (1.0 + sum(&boosts, "honor") + clan) * (1.0 + sum(&skills, "honor"));
        }
        let times =
            |v: &Value, k: f64| ((v.as_f64().unwrap_or(0.0) * k * 1e8).round() / 1e8) as i64;
        let money = Amounts {
            ep: set.amount("ep", times(&r["ep"], ep), Some("gate"), &mut self.rng),
            honor: set.amount(
                "honor",
                times(&r["honor"], honor),
                Some("gate"),
                &mut self.rng,
            ),
            credits: 0,
            uridium: set.amount(
                "uridium",
                times(&r["uridium"], multiplier),
                Some("gate"),
                &mut self.rng,
            ),
        };
        let mut msgs = self.gate_money(p, money, dispatch, now);
        msgs.extend(of_event);
        if !dispatch && self.pet_active.load(std::sync::atomic::Ordering::SeqCst) {
            let (pet, _) = lo_game::pet::gain_xp(&game.items, p, money.ep, true, set, now, &boosts);
            msgs.extend(pet);
        }

        // the fixed part
        let mut much = |v: f64| {
            let n = (v * multiplier).round_ties_even() as i64;
            set.amount("mode_reward", n, Some("gate"), &mut self.rng)
        };
        let f = |v: &Value| v.as_f64().unwrap_or(0.0);
        let x2 = f64::from(double);
        let mut grants: BTreeMap<String, i64> = BTreeMap::new();
        for (loot, n) in r["ammunition"].as_object().into_iter().flatten() {
            let k = if loot == "ammunition_laser_ucb-100" {
                1.0
            } else {
                x2
            };
            grants.insert(loot.clone(), much(f(n) * k));
        }
        for k in ["xenomit", "voucher", "log_disk", "energy"] {
            grants.insert(k.to_string(), much(f(&r[k]) * x2));
        }
        let mut booty: BTreeMap<String, i64> = BTreeMap::new();
        for (k, n) in r["booty"].as_object().into_iter().flatten() {
            let k2 = if k == "green_key" { x2 } else { 1.0 };
            booty.insert(k.clone(), much(f(n) * k2));
        }
        let schism = &gates.d["schism"][key];
        if !dispatch && schism.is_array() && cal.always().iter().any(|k| k == "AllGatesSchism") {
            let n = self.rng.randint(int(&schism[0]), int(&schism[1]));
            let n = (n as f64 * multiplier).round_ties_even() as i64;
            *booty.entry("schism".into()).or_default() +=
                set.amount("mode_reward", n, Some("gate"), &mut self.rng);
        }
        let mut order: Vec<String> = r["booty"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        if booty.len() > order.len() {
            order.push("schism".into());
        }
        let menu = &self.menu.status_cache;
        msgs.extend(gates.give(
            &game.shop,
            &game.items,
            &game.ship_modules,
            set,
            p,
            &mut self.rng,
            menu,
            &grants,
        ));
        let xenomit = grants["xenomit"];
        if xenomit > 0 {
            events.push(event(
                "loot",
                json!({"loot": "resource_ore_xenomit", "amount": xenomit}),
            ));
        }
        for (k, n) in &booty {
            lo_game::ranks::add_resource(&game.items, p, lo_game::gates::loot_id(k), *n);
        }
        for row in list(&r["items"]) {
            let n = (f(&row[1]) * x2 * multiplier).round_ties_even() as i64;
            let n = set.amount("mode_reward", n, Some("gate"), &mut self.rng);
            msgs.extend(self.prize(p, text(&row[0]), n, now));
        }
        let mut got = self.gate_luck(p, r, (first, dispatch), double, &mut msgs, now);
        if !dispatch {
            self.gate_event_luck(p, key, &mut msgs, &mut got, now);
        }

        // the gate starts over; what was gathered meanwhile and the reward's part go to the new one
        let total = int(&g["part"]).max(0);
        let mut new: Value = p.d["gates"]["gates"][key].clone();
        let used = new
            .as_object_mut()
            .and_then(|r| r.shift_remove("dispatched"));
        let sent = dispatch && used.is_some_and(|v| truthy(&v));
        if !sent {
            new = gates.fresh(key, Some(&p.d["gates"]["gates"][key]));
        }
        new["done"] = json!(int(&new["done"]) + 1);
        let bucket = if sent && truthy(&new["ready"]) {
            "next"
        } else {
            "parts"
        };
        let all: Vec<i64> = (1..=total).collect();
        let extra = self
            .rng
            .sample(&all, int(&r["part"]).clamp(0, total) as usize);
        let mut parts: Vec<i64> = list(&new[bucket]).iter().map(int).chain(extra).collect();
        parts.sort_unstable();
        parts.dedup();
        new[bucket] = json!(parts);
        let count = list(&new["parts"]).len();
        p.d["gates"]["gates"][key] = new;
        p.mark_dirty();

        let two = cal.is_active("kronos_day", now) && !dispatch;
        let kronos = gates.kronos_part(p, key, if two { 2 } else { 1 });
        if let Some((n, total)) = kronos {
            let name = text(&g["name"]);
            game.log(&format!(
                "   Kronos part: {name} +{n} ({total}/{})",
                gates
                    .kronos()
                    .map_or(0, |k| int(&gates.d["gates"][k]["part"]))
            ));
        }
        self.gate_bonus(p, key, !dispatch, &mut msgs, now);
        if let Some(t) = g["title"].as_str() {
            lo_game::ranks::grant_title(p, t);
        }
        let quoted = |k: &String, n: &i64| format!("'{k}': {n}");
        let mut shown: Vec<String> = Vec::new();
        let ammo = r["ammunition"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone());
        let rest = ["xenomit", "voucher", "log_disk", "energy"].map(String::from);
        for k in ammo.chain(rest) {
            shown.push(quoted(&k, &grants[&k]));
        }
        let inner: Vec<String> = order.iter().map(|k| quoted(k, &booty[k])).collect();
        shown.push(format!("'booty': {{{}}}", inner.join(", ")));
        let lucky: Vec<String> = got.iter().map(|k| format!("'{k}'")).collect();
        game.log(&format!(
            "   {} gate completed: +{} EP, +{} honor, +{} U, {{{}}}{}",
            text(&g["name"]),
            int(&r["ep"]),
            int(&r["honor"]),
            int(&r["uridium"]),
            shown.join(", "),
            if lucky.is_empty() {
                String::new()
            } else {
                format!(", lucky: [{}]", lucky.join(", "))
            }
        ));
        let done = Finished {
            parts: count,
            kronos,
            money,
        };
        (msgs, done)
    }

    fn hit(&mut self, probability: &Value) -> bool {
        let chance = probability.as_f64().unwrap_or(1.0);
        self.rng.random() < self.game.settings.chance("drop", chance, Some("gate"))
    }

    fn amount(&mut self, n: &Value) -> i64 {
        match n.as_array() {
            Some(a) => self.rng.randint(int(&a[0]), int(&a[1])),
            None => n.as_i64().unwrap_or(1),
        }
    }

    /// The gate's lucky rewards.
    fn gate_luck(
        &mut self,
        p: &mut Profile,
        r: &Value,
        (first, dispatch): (bool, bool),
        double: i32,
        msgs: &mut Vec<Msg>,
        now: f64,
    ) -> Vec<String> {
        let game = self.game.clone();
        let rows = list(&r["chance"]).iter();
        let rows: Vec<&Value> = rows
            .filter(|s| double == 1 || !truthy(&s["no_double_reward"]))
            .collect();
        let owned: Vec<String> = p.d["ships"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, s)| text(&s["lootId"]).to_string())
            .collect();
        // some rows share one draw
        let mut draw = self.rng.random();
        let mut pick = None;
        for (i, s) in rows
            .iter()
            .enumerate()
            .filter(|r| truthy(&r.1["single_spin"]))
        {
            let chance = s["probability"].as_f64().unwrap_or(0.0);
            draw -= game.settings.chance("drop", chance, Some("gate"));
            if draw < 0.0 {
                pick = Some(i);
                break;
            }
        }
        let mut hits = Vec::new();
        for (i, s) in rows.iter().enumerate() {
            let sure = first && truthy(&s["first_guaranteed"]);
            if pick == Some(i)
                || !truthy(&s["single_spin"]) && (sure || self.hit(&s["probability"]))
            {
                hits.push(*s);
            }
        }
        let mut got = Vec::new();
        for s in hits {
            let item = text(&s["item"]);
            let single = item.starts_with("ship_") || item == "design_choice";
            let factor = if single { 1 } else { i64::from(double) };
            if item == "ore_pack" {
                let pack = list(&s["package"]);
                let total: f64 = pack.iter().filter_map(|r| r[2].as_f64()).sum();
                let mut u = self.rng.random() * total;
                let row = pack.iter().find(|r| {
                    u -= r[2].as_f64().unwrap_or(0.0);
                    u < 0.0
                });
                let Some(row) = row.or(pack.last()) else {
                    continue;
                };
                let n = factor * self.amount(&row[1]);
                msgs.extend(self.prize(p, text(&row[0]), n, now));
                got.push(text(&row[0]).to_string());
                continue;
            }
            let loot = if item == "design_choice" {
                text(self.rng.choice(list(&s["options"]))).to_string()
            } else {
                item.to_string()
            };
            got.push(loot.clone());
            let instead = int(&s["fallback_uridium"]);
            if instead > 0 && owned.contains(&loot) {
                let n = game
                    .settings
                    .amount("uridium", instead, Some("gate"), &mut self.rng);
                let money = Amounts {
                    uridium: n,
                    ..Amounts::default()
                };
                msgs.extend(self.gate_money(p, money, dispatch, now));
                continue;
            }
            let mut gifts = vec![(
                loot,
                if truthy(&s["max_count"]) {
                    json!([s["count"], s["max_count"]])
                } else {
                    s["count"].clone()
                },
            )];
            if truthy(&s["together"]) {
                let more = self.rng.choice(list(&s["together"])).clone();
                gifts.push((text(&more[0]).to_string(), more[1].clone()));
                got.push(text(&more[0]).to_string());
            }
            for (loot, n) in gifts {
                let n = factor * self.amount(&n);
                msgs.extend(self.prize(p, &loot, n, now));
            }
        }
        got
    }

    /// The running events' own rewards for this gate.
    fn gate_event_luck(
        &mut self,
        p: &mut Profile,
        key: &str,
        msgs: &mut Vec<Msg>,
        got: &mut Vec<String>,
        now: f64,
    ) {
        let game = self.game.clone();
        for row in game.cal.gate_rewards(key, now) {
            if self.hit(&row[2]) {
                msgs.extend(self.prize(p, text(&row[0]), int(&row[1]), now));
                got.push(text(&row[0]).to_string());
            }
        }
        for s in game.cal.gate_choices(key, now) {
            let s = Value::Object(s);
            let instead = int(&s["fallback_uridium"]);
            let all = list(&s["choice"]).iter();
            let skip = instead == 0 && truthy(&s["non_repeating"]);
            let rows: Vec<Value> = all
                .filter(|r| !(skip && game.loot.gone(p, r)))
                .cloned()
                .collect();
            if rows.is_empty() || !self.hit(&s["probability"]) {
                continue;
            }
            let weights: Vec<f64> = rows.iter().map(|r| r[2].as_f64().unwrap_or(1.0)).collect();
            let row = self.rng.choices(&rows, &weights, 1).remove(0);
            if instead > 0 && game.loot.gone(p, &row) {
                msgs.extend(self.prize(p, "currency_uridium", instead, now));
                got.push("currency_uridium".to_string());
            } else if row[0] == "package" {
                for part in list(&row[1]) {
                    msgs.extend(self.prize(p, text(&part[0]), int(&part[1]), now));
                    got.push(text(&part[0]).to_string());
                }
            } else {
                msgs.extend(self.prize(p, text(&row[0]), int(&row[1]), now));
                got.push(text(&row[0]).to_string());
            }
        }
        for s in game.cal.gate_bundles(key, now) {
            let s = Value::Object(s);
            if !self.hit(&s["probability"]) {
                continue;
            }
            for row in list(&s["items"]) {
                if self.rng.random() < row[2].as_f64().unwrap_or(1.0) {
                    msgs.extend(self.prize(p, text(&row[0]), int(&row[1]), now));
                    got.push(text(&row[0]).to_string());
                }
            }
            p.ach("package", json!({"package": s["package"]}));
        }
    }

    /// `claim_bonus`: the period's timed bonus, with a chance of a ship. Dispatch does not use it up.
    fn gate_bonus(
        &mut self,
        p: &mut Profile,
        key: &str,
        mark: bool,
        msgs: &mut Vec<Msg>,
        now: f64,
    ) {
        let game = self.game.clone();
        let Some((loot, n)) = game.gates.claim_bonus(p, &game.settings, key, mark, now) else {
            return;
        };
        let name = text(&game.gates.d["gates"][key]["name"]);
        game.log(&format!("   {name}: gate bonus {loot} x{n}"));
        msgs.extend(self.grant(p, &loot, n, now));
        let s = &game.gates.d["bonus"]["ship_chance"];
        if !s.is_object() || !self.hit(&s["probability"]) {
            return;
        }
        let ship = text(self.rng.choice(list(&s["ships"]))).to_string();
        let ships = p.d["ships"].as_object();
        let had = ships.is_some_and(|all| all.values().any(|x| x["lootId"] == ship.as_str()));
        if had {
            let n = int(&s["fallback_uridium"]);
            msgs.extend(self.prize(p, "currency_uridium", n, now));
            game.log(&format!("   {name}: bonus ship {ship} (owned: {n} U)"));
        } else {
            msgs.extend(self.grant(p, &ship, 1, now));
            game.log(&format!("   {name}: bonus ship {ship}"));
        }
    }

    /// `Dispatch.collect_gate`: the gate Dispatch brought back, with its rewards.
    pub(crate) fn collect_gate(&mut self, f: &Value, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let mut events = Events::new();
        let mut p = game.lock();
        let key = match game.dispatch.collect_gate(&mut p, f, now) {
            Ok(key) => key,
            Err(refusal) => return refusal,
        };
        let (day, extra) = game.dispatch.gate_extras(&game.cal, &mut self.rng, now);
        let (got, info) = self.gate_finish(&mut p, &key, true, day, &mut events, now);
        let m = info.money;
        let rows = [
            ("currency_experience", m.ep),
            ("currency_honour", m.honor),
            ("currency_uridium", m.uridium),
        ];
        let rows = rows.iter().filter(|r| r.1 != 0);
        let rows = rows.map(|(l, n)| (l.to_string(), *n));
        let loots: Vec<Value> = rows
            .chain(extra.iter().cloned())
            .map(|(l, n)| json!({"_": "LootModule", "lootId": l, "amount": n, "modifier": ""}))
            .collect();
        let mut msgs = Vec::new();
        for (loot, n) in &extra {
            msgs.extend(self.prize(&mut p, loot, *n, now));
        }
        msgs.extend(got);
        msgs.push((
            "DispatchLootMessageCommand".to_string(),
            json!({"messageType": 1, "loots": loots}),
        ));
        let list = game
            .dispatch
            .gate_list(&mut p, &game.gates, &game.settings, now);
        msgs.extend(list);
        drop(p);
        msgs.extend(self.progress(events, now));
        msgs
    }
}

/// `record_duration`: a gate's times for the statistics.
fn record_time(p: &mut Profile, key: &str, sec: f64) {
    let sec = (sec as i64).max(1);
    if !p.d["gate_times"].is_object() {
        p.d["gate_times"] = json!({});
    }
    let old = p.d["gate_times"][key].clone();
    let best = int(&old["best"]);
    let mut d = Map::new();
    d.insert(
        "best".into(),
        json!(if best > 0 { best.min(sec) } else { sec }),
    );
    d.insert("last".into(), json!(sec));
    d.insert("number".into(), json!(int(&old["number"]) + 1));
    p.d["gate_times"][key] = Value::Object(d);
    p.mark_dirty();
}
