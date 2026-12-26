//! Team Deathmatch in a session (`team_deathmatch.py`): the battlemaster of the X-1 maps, the queue, the match on the pilot's own copy of its
//! map, the ways out. The bots' task flies the others (`bots.rs`); both hold the match (`lo_game::deathmatch::Match`).

use crate::bots::Order;
use crate::{DeathCtx, Msg, Session, death_ctx};
use lo_game::deathmatch::{
    ASSET_BASE, BATTLEMASTER, Deathmatch, EVENT, Fill, Match, NEAR, Outcome, Own, Pilot, Queue,
    REPAIR, Step, asset_cmd, asset_gone, company, home, is_home,
};
use lo_game::map_links::asset_available;
use lo_world::{MapCmd, Pos};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::sync::oneshot;

/// A match, held by the pilot's session and by the bots.
pub(crate) type Shared = Arc<Mutex<Match>>;

pub(crate) fn open<T: ?Sized>(game: &Mutex<T>) -> MutexGuard<'_, T> {
    game.lock().unwrap_or_else(|e| e.into_inner())
}

/// The bots answer at once, or they are not there.
pub(crate) const ANSWER: Duration = Duration::from_secs(1);
/// Without a match nobody stays on its map.
pub(crate) const STRAY_SEC: f64 = 2.0;
/// The low gate, where no queue is allowed either.
pub(crate) const LOW: i64 = 200;

/// The station in reach, with its text.
pub(crate) type Near = Option<(i64, &'static str)>;

#[derive(Default)]
pub(crate) struct Duty {
    queue: Option<Queue>,
    asked: Option<oneshot::Receiver<Vec<Pilot>>>,
    game: Option<Shared>,
    near: Near,
    /// The client has the battlemaster on its map.
    shown: bool,
    /// The way back to the X-1.
    home: Option<f64>,
    next: f64,
}

impl Session {
    fn duel(&self) -> Option<&Shared> {
        self.duty.game.as_ref()
    }

    /// The pilot is on the map of its match.
    pub(crate) fn in_deathmatch(&self) -> bool {
        self.duel()
            .is_some_and(|g| open(g).begin.is_some() && self.map.is_some())
    }

    fn own_match(&self, now: f64) -> Option<Own> {
        if let Some(g) = self.duel() {
            return Some(open(g).as_own(now));
        }
        self.duty.queue.as_ref().map(|q| Own {
            mid: q.mid,
            running: false,
            size: [q.own.len() as i64 + 1, q.opp.len() as i64],
            ..Own::default()
        })
    }

    /// The matches of the others, up to date.
    fn follow_matches(&self, now: f64) {
        let game = &self.game;
        let rows = self.hub.matches.lock().unwrap_or_else(|e| e.into_inner());
        let rows = rows.clone();
        game.deathmatch
            .follow(&game.cal, &mut game.lock(), &rows, now);
    }

    fn lobby(&self, first: bool, now: f64) -> Msg {
        self.follow_matches(now);
        let own = self.own_match(now);
        let game = &self.game;
        game.deathmatch.overview(&game.lock(), own, first)
    }

    pub(crate) fn order(&self, order: Order) -> bool {
        let bots = self.hub.bots.lock().unwrap_or_else(|e| e.into_inner());
        bots.as_ref().is_some_and(|b| b.send(order).is_ok())
    }

    // ------------------------------------------------------------ the window
    pub(crate) async fn deathmatch_asks(&mut self, name: &str, f: &Value, now: f64) -> Vec<Msg> {
        if name == "TeamDeathMatchExitRequest" {
            self.leave_match(now).await;
            return Vec::new();
        }
        if !self.game.cal.is_active(EVENT, now) {
            return vec![Deathmatch::ended()];
        }
        let mid = f["matchId"].as_i64().unwrap_or(-1);
        match name {
            "TeamDeathMatchOverviewInitRequest" => {
                vec![self.lobby(true, now), self.lobby(false, now)]
            }
            "TeamDeathMatchDetailRequest" => {
                self.follow_matches(now);
                let (own, game) = (self.own_match(now), &self.game);
                vec![game.deathmatch.detail(&game.lock(), own, mid, now)]
            }
            "TeamDeathMatchJoinRequest" => self.join_queue(mid, now).await,
            "TeamDeathMatchLeaveQueueRequest" => {
                self.quit_queue();
                vec![self.lobby(false, now)]
            }
            "TeamDeathMatchDraftConfirmationRequest" => {
                let dead = self.game.lock().d["ship"]["hitPoints"]
                    .as_f64()
                    .is_some_and(|h| h <= 0.0);
                let Some(q) = self.duty.queue.take_if(|q| q.draft.is_some()) else {
                    return Vec::new();
                };
                self.duty.asked = None;
                self.game.log("   TDM: left the queue");
                if !f["accepted"].as_bool().unwrap_or(false) || dead {
                    return vec![self.lobby(false, now)];
                }
                self.start_match(q, now).await
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn on_gate(&self) -> bool {
        self.gate_visit.is_some() || self.mode_visit.is_some() || self.here() == LOW
    }

    async fn join_queue(&mut self, mid: i64, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let rules = &game.deathmatch;
        self.follow_matches(now);
        let found = rules.join(&game.lock(), mid, &mut self.rng, now);
        let mut q = match found {
            Ok(q) => q,
            Err(why) => return vec![*why],
        };
        if self.duty.game.is_some() {
            return Vec::new();
        }
        if self.on_gate() {
            return vec![self.stm("msg_tdm_kicked_from_queue")];
        }
        self.quit_queue();
        if q.wait <= 0.0 {
            // those who wait for this match play it
            let (reply, waiting) = oneshot::channel();
            let map = q.map;
            if self.order(Order::Take {
                sectors: false,
                running: false,
                map,
                mid,
                reply,
            }) && let Ok(Ok(waiting)) = tokio::time::timeout(ANSWER, waiting).await
            {
                let own = company(&game.lock());
                let (own, opp) = waiting.into_iter().partition(|b| b.company == own);
                rules.welcome(&mut q, own, opp);
            }
        }
        game.log(&format!(
            "   TDM: queued for match {mid} ({})",
            game.links.name(q.map)
        ));
        self.duty.queue = Some(q);
        vec![
            self.lobby(false, now),
            self.stm("tdm_queue_position|%POSITION%|1"),
        ]
    }

    fn quit_queue(&mut self) {
        self.duty.asked = None;
        if self.duty.queue.take().is_some() {
            self.game.log("   TDM: left the queue");
        }
    }

    /// One more bot for each side, then the confirmation window.
    fn fill_queue(&mut self, now: f64) {
        let game = self.game.clone();
        let rules = &game.deathmatch;
        if let Some(asked) = &mut self.duty.asked {
            let came = match asked.try_recv() {
                Err(oneshot::error::TryRecvError::Empty) => return,
                came => came.unwrap_or_default(),
            };
            self.duty.asked = None;
            let Some(q) = &mut self.duty.queue else {
                return;
            };
            for b in came {
                let side = if b.company == q.opponent {
                    &mut q.opp
                } else {
                    &mut q.own
                };
                side.push(b);
            }
            let ready = rules.ready(q, now);
            if ready.is_some() {
                let (own, opp) = (q.own.len() + 1, q.opp.len());
                game.log(&format!("   TDM: match ready {own} v {opp}, confirmation"));
            }
            let mut msgs: Vec<Msg> = ready.into_iter().collect();
            msgs.push(self.lobby(false, now));
            return self.reply(msgs);
        }
        let Some(q) = &mut self.duty.queue else {
            return;
        };
        let fill = rules.fill(q, &game.lock(), &mut self.rng, now);
        match fill {
            Fill::Nothing => {}
            Fill::Out => {
                self.quit_queue();
                let msg = self.lobby(false, now);
                self.reply(vec![msg]);
            }
            Fill::Need(companies) => {
                let taken = q.own.iter().chain(&q.opp).map(|b| b.uid).collect();
                let (levels, level) = {
                    let p = game.lock();
                    let level = p.d["pilot"]["level"].as_i64().unwrap_or(1);
                    let band = rules.band(&p).unwrap_or(&Value::Null);
                    let of = |k: &str| band[k].as_i64().unwrap_or(0);
                    ((of("min_level"), of("max_level")), level)
                };
                let (reply, asked) = oneshot::channel();
                self.duty.asked = Some(asked);
                self.order(Order::Pick {
                    companies,
                    levels,
                    level,
                    taken,
                    reply,
                });
            }
        }
    }

    // ------------------------------------------------------------ the match
    async fn start_match(&mut self, q: Queue, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let playing = {
            let bots = self.hub.bots.lock().unwrap_or_else(|e| e.into_inner());
            bots.is_some()
        };
        if !playing || game.deathmatch.band(&game.lock()).is_none() {
            return vec![Deathmatch::ended()];
        }
        let m = Match::new(&game.deathmatch, &game.lock(), &q);
        let (map, (x, y)) = (m.map, m.spawn(m.own));
        let m = Arc::new(Mutex::new(m));
        self.duty.game = Some(m.clone());
        self.order(Order::Draft {
            game: m,
            taken: None,
        });
        game.log(&format!(
            "   TDM: match {} starts on {}",
            q.mid,
            game.links.name(map)
        ));
        self.duty.home = None;
        game.lock().team_match = true;
        self.change_map(map, x, y, false, now).await;
        Vec::new()
    }

    /// The exit point, or the way home: the match goes on without the pilot, so for nobody.
    async fn leave_match(&mut self, now: f64) {
        let Some(g) = self.duel().cloned() else {
            return;
        };
        if !open(&g).over && self.map.is_some() {
            let msg = open(&g).result(Outcome::Lose, &[], &mut self.rng);
            self.reply(vec![msg]);
        }
        self.close_match();
        self.back_home(now).await;
    }

    /// `close`: the points count, the bots go home.
    pub(crate) fn close_match(&mut self) {
        let Some(g) = self.duty.game.take() else {
            return;
        };
        let mut p = self.game.lock();
        p.team_match = false;
        let mut g = open(&g);
        if g.close() {
            g.count(&mut p);
        }
    }

    async fn back_home(&mut self, now: f64) {
        self.duty.home = None;
        self.close_match();
        if self.game.deathmatch.on_map(self.here()) {
            let to = home(company(&self.game.lock()));
            let (x, y) = self.home_station(to);
            self.change_map(to, x, y, false, now).await;
        }
    }

    // ------------------------------------------------------------ the maps
    fn battlemaster(&self, map: i64) -> Option<(i64, i64)> {
        let game = &self.game;
        let fac = game.lock().d["pilot"]["factionId"].as_i64();
        let st = game.templates.station(&game.links, map, fac)?;
        let (w, h) = game.links.map_size(map);
        let at = (st["posX"].as_f64()?, st["posY"].as_f64()?);
        let place = game.deathmatch.battlemaster_at(at, (w as f64, h as f64));
        is_home(map).then_some(place)
    }

    fn battlemaster_msg(&self, map: i64) -> Option<Msg> {
        let at = self.battlemaster(map)?;
        let id = ASSET_BASE + map;
        Some(asset_cmd(id, BATTLEMASTER, at, "Team Deathmatch", 0))
    }

    /// `attach`, on a new map; `known`: the client already has the battlemaster.
    pub(crate) fn deathmatch_attach(&mut self, map: i64, known: bool, now: f64) -> Vec<Msg> {
        (self.duty.near, self.duty.shown) = (None, false);
        let rules = self.game.deathmatch.on_map(map);
        let mut msgs = Vec::new();
        if self.duty.queue.is_some() && !rules && self.on_gate() {
            self.quit_queue();
            msgs.push(self.stm("msg_tdm_kicked_from_queue"));
        }
        if !rules {
            // it left the match another way: the repair on the X-1
            self.close_match();
            if self.game.cal.is_active(EVENT, now)
                && let Some(m) = self.battlemaster_msg(map)
            {
                self.duty.shown = true;
                if !known {
                    msgs.push(m);
                }
            }
            return msgs;
        }
        let game = self.duel().filter(|g| !open(g).over && open(g).map == map);
        let (Some(g), Some(link)) = (game.cloned(), &self.map) else {
            self.close_match();
            self.duty.home = Some(now + STRAY_SEC);
            return msgs;
        };
        let _ = link.handle.try_send(MapCmd::OpenGate { wide: false });
        let mut m = open(&g);
        m.arrive(now);
        // nobody can hurt anybody in the start phase
        let _ = link.handle.try_send(MapCmd::Effect {
            player: Some(link.player),
            alien: None,
            kind: "immune_until".to_string(),
            sec: m.attack_at - now,
            value: json!(1),
            source: Some(EVENT.to_string()),
        });
        msgs.extend(m.exits());
        if now < m.attack_at {
            msgs.push(self.stm("tdm_no_attack_phase"));
        }
        let handle = link.handle.clone();
        let hero = m.hero;
        drop(m);
        self.order(Order::Field { hero, handle });
        msgs
    }

    /// `resend_msgs`: the client cleared its map.
    pub(crate) fn deathmatch_again(&mut self, map: i64, known: bool) -> Vec<Msg> {
        self.duty.near = None;
        if let Some(g) = self.duel().filter(|_| self.game.deathmatch.on_map(map)) {
            let g = open(g);
            return if g.over { Vec::new() } else { g.exits() };
        }
        let shown = self.duty.shown && !known;
        let m = shown.then(|| self.battlemaster_msg(map));
        m.flatten().into_iter().collect()
    }

    /// `on_ready`: the client's map is loaded.
    pub(crate) fn deathmatch_ready(&mut self, now: f64) {
        let Some(g) = self.duel().filter(|_| self.in_deathmatch()).cloned() else {
            return;
        };
        if !open(&g).over {
            open(&g).ready = true;
            self.match_status(now);
        }
    }

    fn match_status(&self, now: f64) {
        if let Some(g) = self.duel() {
            let all = self.game.lock().d["tdm"]["overall"].clone();
            let msg = open(g).status(&all, now);
            self.reply(vec![msg]);
        }
    }

    /// The radiation outside of the start zone.
    pub(crate) fn deathmatch_safe(&self, at: Pos, now: f64) -> bool {
        let Some(g) = self.duel().filter(|_| self.in_deathmatch()) else {
            return true;
        };
        let (safe, warn) = open(g).safe((at.x, at.y), now);
        if warn {
            self.reply(vec![self.stm("tdm_no_attack_phase_radiation")]);
        }
        safe
    }

    // ------------------------------------------------------------ the clock
    pub(crate) async fn deathmatch_tick(&mut self, now: f64) {
        let game = self.game.clone();
        let rules = &game.deathmatch;
        let active = game.cal.is_active(EVENT, now);
        if self.duty.asked.is_some() {
            self.fill_queue(now);
        }
        if now >= self.duty.next {
            self.duty.next = now + 1.0;
            if active {
                self.follow_matches(now);
                self.fill_queue(now);
                let late = rules.sec("draft_sec") + 5.0;
                let draft = self.duty.queue.as_ref().and_then(|q| q.draft);
                if draft.is_some_and(|t| now - t > late) {
                    self.quit_queue();
                    let msg = self.lobby(false, now);
                    self.reply(vec![msg]);
                }
            } else {
                self.quit_queue();
                let playing = self.duel().is_some_and(|g| !open(g).over);
                let mut p = game.lock();
                rules.record(&game.cal, &mut p, now);
                if !playing && rules.settle(&mut p, now) {
                    game.log("   TDM: own company won the event, +10% reward for 24 h");
                }
            }
        }
        if self.map.is_none() || self.map_pending {
            return;
        }
        let map = self.here();
        if self.duty.shown != active
            && let Some(m) = self.battlemaster_msg(map)
        {
            // the event began or ended meanwhile
            self.duty.shown = active;
            self.reply(vec![if active {
                m
            } else {
                asset_gone(ASSET_BASE + map, BATTLEMASTER)
            }]);
        }
        self.match_step(now);
        let dead = game.lock().d["ship"]["hitPoints"].as_f64().unwrap_or(1.0) <= 0.0;
        if dead {
            // the repair on the X-1 is the way home
            return;
        }
        if self.duty.home.is_some_and(|t| now >= t) {
            return self.back_home(now).await;
        }
        let place = if let Some(g) = self.duel().filter(|_| self.in_deathmatch()) {
            let g = open(g);
            let (x, y) = g.spawn(g.own);
            let id = ASSET_BASE + 1000 + g.own;
            Some((id, "tdm_popup_leavegame_title", Pos::new(x, y)))
        } else if active {
            let at = self.battlemaster(map);
            let at = at.map(|(x, y)| Pos::new(x as f64, y as f64));
            at.map(|at| (ASSET_BASE + map, "tdm_register", at))
        } else {
            None
        };
        self.duty.near = self.near_station(self.duty.near, place).await;
    }

    /// The station's action is offered to a ship near it, and withdrawn -> what is offered now.
    pub(crate) async fn near_station(
        &self,
        old: Near,
        place: Option<(i64, &'static str, Pos)>,
    ) -> Near {
        if place.is_none() && old.is_none() {
            return old;
        }
        let Some(pos) = self.map_pos().await else {
            return old;
        };
        let near = place.filter(|p| p.2.distance(pos) <= NEAR);
        let near = near.map(|p| (p.0, p.1));
        if near == old {
            return old;
        }
        let msg = |(id, tip): (i64, &str), on: bool| {
            let (name, fields) = asset_available(&json!(id), tip, on, &[]);
            (name.to_string(), fields)
        };
        let gone = old.map(|n| msg(n, false));
        let new = near.map(|n| msg(n, true));
        self.reply(gone.into_iter().chain(new).collect());
        near
    }

    /// What the match has to say.
    fn match_step(&mut self, now: f64) {
        let Some(g) = self.duel().filter(|_| self.in_deathmatch()).cloned() else {
            return;
        };
        let steps = open(&g).tick(now);
        for step in steps {
            match step {
                Step::Say(key) => self.reply(vec![self.stm(key)]),
                Step::Log(line) => self.game.log(&line),
                Step::Status => self.match_status(now),
                Step::Kill => {
                    let mut p = self.game.lock();
                    let n = p.d["tdm"]["kills"].as_i64().unwrap_or(0);
                    p.d["tdm"]["kills"] = json!(n + 1);
                    p.ach("tdm_kill", json!({}));
                    p.mark_dirty();
                }
                Step::Over(outcome, pays) => {
                    open(&g).count(&mut self.game.lock());
                    self.game.lock().team_match = false;
                    if !std::mem::replace(&mut open(&g).told, true) {
                        let rewards = if pays {
                            self.match_pay(&g, now)
                        } else {
                            Vec::new()
                        };
                        self.match_status(now);
                        let msg = open(&g).result(outcome, &rewards, &mut self.rng);
                        self.reply(vec![msg]);
                    }
                    self.duty.home = Some(now + self.game.deathmatch.sec("result_sec"));
                }
            }
        }
        let late = open(&g).too_late(now);
        if late {
            open(&g).told = true;
            let msg = open(&g).result(Outcome::Lose, &[], &mut self.rng);
            self.reply(vec![msg]);
            self.death_again(now);
            self.game
                .log("   TDM: the repair window ran out, removed from the match");
        }
    }

    fn match_pay(&mut self, g: &Shared, now: f64) -> Vec<(String, i64)> {
        let game = self.game.clone();
        let (kills, deaths) = {
            let mut g = open(g);
            g.paid = true;
            (g.player.kills, g.player.deaths)
        };
        let rewards = game.deathmatch.reward(kills, deaths);
        let mut msgs = Vec::new();
        for (loot, n) in &rewards {
            msgs.extend(self.grant(&mut game.lock(), loot, *n, now));
        }
        self.reply(msgs);
        rewards
    }

    // ------------------------------------------------------------ its death
    /// `hero_killed`: a life less -> the death screen.
    pub(crate) fn deathmatch_fell(
        &mut self,
        by: Option<u64>,
        pos: Pos,
        now: f64,
    ) -> Option<DeathCtx> {
        let g = self.duel().filter(|_| self.in_deathmatch())?.clone();
        if !open(&g).over {
            let left = open(&g).hero_fell(by.map(|b| b as i64), now);
            self.match_step(now);
            self.game
                .log(&format!("   TDM: player destroyed ({left} lives left)"));
            if left <= 0 {
                open(&g).told = true;
                let rewards = self.match_pay(&g, now);
                let msg = open(&g).result(Outcome::NoLives, &rewards, &mut self.rng);
                self.reply(vec![msg]);
            }
        }
        self.deathmatch_options(pos, now)
    }

    /// `repair_offers`: the repair on the X-1, and at the spawn while there is a life and time left.
    pub(crate) fn deathmatch_options(&self, pos: Pos, now: f64) -> Option<DeathCtx> {
        let g = open(self.duel().filter(|_| self.in_deathmatch())?);
        let mut ctx = death_ctx(&self.game, pos, Vec::new(), None, None);
        ctx.offers.truncate(1);
        ctx.options.truncate(1);
        let left = g.repair_left(now);
        if g.can_repair(now) && left > 0.0 {
            let text = |key: &str, wild: Option<(&str, i64)>| {
                let mut text = crate::loc_key(key);
                if let Some((name, n)) = wild {
                    text = crate::loc_count(key, n);
                    text["wildCardReplacements"][0]["wildcard"] = json!(format!("%{name}%"));
                }
                text
            };
            let count = Some(("COUNT", g.player.lives));
            let left = Some(("COUNTDOWN", left.ceil() as i64));
            ctx.offers.insert(0, (REPAIR, 0));
            let option = json!({
                "_": "KillScreenOptionModule",
                "repairType": {"_": "KillScreenOptionTypeModule", "repairTypeValue": REPAIR},
                "price": {"_": "PriceModule", "type": 1, "amount": 0}, "affordableForPlayer": true, "cooldownTime": 0,
                "descriptionKey": text("desc_killscreen_free_repair_cause_tdm", count),
                "descriptionKeyAddon": text("desc_killscreen_option_available_countdown_tdm", left),
                "toolTipKey": text("ttip_killscreen_repair_tdm", None),
                "buttonKey": text("btn_killscreen_repair_for_free", None),
            });
            ctx.options.insert(0, option);
        }
        Some(ctx)
    }

    /// `repair`: back at the spawn, protected for a while.
    pub(crate) fn deathmatch_repair(&mut self, now: f64) -> Option<(Pos, f64)> {
        let g = self.duel()?.clone();
        let mut g = open(&g);
        if !g.can_repair(now) {
            return None;
        }
        let own = g.own;
        let (x, y) = g.scattered(own, Some(200.0), &mut self.rng);
        Some((Pos::new(x, y), g.repaired()))
    }
}
