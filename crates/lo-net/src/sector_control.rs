//! Sector Control in a session (`sector_control.py`): the beacon of the X-1 maps, the standby, the match on the pilot's own copy of its map, the
//! ways out. As in Team Deathmatch the bots' task flies the others, and both hold the match.

use crate::bots::Order;
use crate::deathmatch::{ANSWER, Near, STRAY_SEC, open};
use crate::{DeathCtx, Msg, Session, death_ctx};
use lo_core::PlayerId;
use lo_game::deathmatch::{Pilot, asset_cmd, asset_gone, company, home, is_home};
use lo_game::kill::Amounts;
use lo_game::sector_control::{
    ASSET_BASE, BATTLEMASTER, EVENT, Entry, Fill, HUD_AGAIN, Hero, Match, Own, Queue, REPAIR,
    SectorControl, Step, Unit, name as company_name,
};
use lo_world::{MapCmd, Pos};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

type Shared = Arc<Mutex<Match>>;

#[derive(Default)]
pub(crate) struct Standby {
    queue: Option<Queue>,
    asked: Option<oneshot::Receiver<Vec<Pilot>>>,
    game: Option<Shared>,
    near: Near,
    /// The client has the beacon on its map.
    shown: bool,
    /// The way back to the X-1.
    home: Option<f64>,
    /// The match's window opens again.
    window: Option<f64>,
    next: f64,
}

impl Session {
    fn sectors(&self) -> Option<&Shared> {
        self.sector.game.as_ref()
    }

    /// The pilot is on the map of its match.
    pub(crate) fn in_sectors(&self) -> bool {
        self.sectors()
            .is_some_and(|g| open(g).begin.is_some() && self.map.is_some())
    }

    /// A match of two teams or three, where the others are bots.
    pub(crate) fn in_team_match(&self) -> bool {
        self.in_deathmatch() || self.in_sectors()
    }

    fn own_sectors(&self, now: f64) -> Option<Own> {
        if let Some(g) = self.sectors() {
            return Some(open(g).as_own(now));
        }
        let own = company(&self.game.lock());
        self.sector.queue.as_ref().map(|q| q.as_own(own))
    }

    /// The matches of the others, up to date.
    fn follow_sectors(&self, now: f64) {
        let rows = self.hub.sectors.lock().unwrap_or_else(|e| e.into_inner());
        let rows = rows.clone();
        let game = &self.game;
        game.sectors.follow(&mut game.lock(), &rows, now);
    }

    fn sector_lobby(&self, now: f64) -> Msg {
        self.follow_sectors(now);
        let own = self.own_sectors(now);
        self.game.sectors.overview(&self.game.lock(), own)
    }

    // ------------------------------------------------------------ the window
    pub(crate) async fn sectors_ask(&mut self, name: &str, f: &Value, now: f64) -> Vec<Msg> {
        if name == "SectorControlMatchExitRequest" {
            // the door: at once, without the bonus
            if self.sector.game.is_some() {
                self.sectors_home(now).await;
            }
            return Vec::new();
        }
        if !self.game.cal.is_active(EVENT, now) {
            let asks = name == "SectorControlMatchOverviewRequest";
            return asks.then(SectorControl::closed).into_iter().collect();
        }
        let mid = f["matchId"].as_i64().unwrap_or(-1);
        match name {
            "SectorControlMatchOverviewRequest" => vec![self.sector_lobby(now)],
            "SectorControlMatchDetailRequest" => {
                self.follow_sectors(now);
                let (own, game) = (self.own_sectors(now), &self.game);
                let detail = game.sectors.detail(&game.lock(), own, mid, now);
                detail.into_iter().collect()
            }
            "SectorControlMatchJoinRequest" => self.join_sectors(mid, now).await,
            "SectorControlMatchLeaveQueueRequest" => {
                let mut msgs = self.leave_standby();
                msgs.push(self.sector_lobby(now));
                msgs
            }
            "SectorControlDraftConfirmationRequest" => {
                let dead = self.hull() <= 0.0;
                if self.sector.queue.as_ref().is_none_or(|q| q.draft.is_none()) {
                    return Vec::new();
                }
                if !f["accepted"].as_bool().unwrap_or(false) || dead {
                    let mut msgs = self.leave_standby();
                    msgs.push(self.sector_lobby(now));
                    return msgs;
                }
                self.start_sectors(now).await;
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn hull(&self) -> f64 {
        let p = self.game.lock();
        p.d["ship"]["hitPoints"].as_f64().unwrap_or(1.0)
    }

    async fn waiting_bots(&self, map: i64, mid: i64, running: bool) -> Vec<Pilot> {
        let (reply, waiting) = oneshot::channel();
        let order = Order::Take {
            sectors: true,
            running,
            map,
            mid,
            reply,
        };
        if !self.order(order) {
            return Vec::new();
        }
        let answer = tokio::time::timeout(ANSWER, waiting).await;
        answer.ok().and_then(Result::ok).unwrap_or_default()
    }

    async fn join_sectors(&mut self, mid: i64, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let rules = &game.sectors;
        if rules.band(&game.lock()).is_some() {
            if self.sector.game.is_some() {
                return Vec::new();
            }
            if self.on_gate() {
                return vec![self.stm("msg_sectorcontrol_kicked_from_queue")];
            }
        }
        self.follow_sectors(now);
        let entry = rules.join(&game.lock(), mid, now);
        let mut q = match entry {
            Entry::Nothing => return Vec::new(),
            Entry::Refused(why) => return vec![why],
            Entry::Queue(q) => *q,
        };
        let own = company(&game.lock());
        self.leave_standby();
        if q.taken.is_some() {
            // the bots' match goes on as the pilot's
            let playing = self.waiting_bots(q.map, mid, true).await;
            rules.welcome(&mut q, own, playing, now);
        }
        if q.taken.is_none() {
            let waiting = self.waiting_bots(q.map, mid, false).await;
            rules.welcome(&mut q, own, waiting, now);
        }
        let text = format!("msg_sectorcontrol_queue_status|%POSITION%|1|%MATCHID%|{mid}");
        let (map, taken) = (q.map, q.taken.is_some());
        self.sector.queue = Some(q);
        let mut msgs = vec![self.sector_lobby(now), self.stm(&text)];
        if taken {
            game.log(&format!("   SC: joining running match {mid}"));
            msgs.push(rules.confirmation());
        } else {
            let place = game.links.name(map);
            game.log(&format!("   SC: queued for match {mid} ({place})"));
        }
        msgs
    }

    fn leave_standby(&mut self) -> Vec<Msg> {
        self.sector.asked = None;
        let left = self.sector.queue.take();
        left.map(|_| self.stm("msg_sectorcontrol_queue_left"))
            .into_iter()
            .collect()
    }

    /// One more bot for each company, then the confirmation window.
    fn fill_standby(&mut self, now: f64) {
        let game = self.game.clone();
        let rules = &game.sectors;
        if let Some(asked) = &mut self.sector.asked {
            let came = match asked.try_recv() {
                Err(oneshot::error::TryRecvError::Empty) => return,
                came => came.unwrap_or_default(),
            };
            self.sector.asked = None;
            let own = company(&game.lock());
            let Some(q) = &mut self.sector.queue else {
                return;
            };
            for b in came {
                q.teams[(b.company - 1).clamp(0, 2) as usize].push(b);
            }
            let ready = rules.ready(q, own, now);
            let mut msgs = Vec::new();
            if let Some((msg, sizes)) = ready {
                game.log(&format!("   SC: match ready {sizes}, confirmation"));
                msgs.push(msg);
            }
            msgs.push(self.sector_lobby(now));
            return self.reply(msgs);
        }
        let Some(q) = &mut self.sector.queue else {
            return;
        };
        let fill = rules.fill(q, &game.lock(), &mut self.rng, now);
        match fill {
            Fill::Nothing => {}
            Fill::Out => {
                self.leave_standby();
                let msg = self.sector_lobby(now);
                self.reply(vec![msg]);
            }
            Fill::Need(companies) => {
                let taken = q.teams.iter().flatten().map(|b| b.uid).collect();
                let (levels, level) = {
                    let p = game.lock();
                    let level = p.d["pilot"]["level"].as_i64().unwrap_or(1);
                    let band = rules.band(&p).unwrap_or(&Value::Null);
                    let of = |k: &str| band[k].as_i64().unwrap_or(0);
                    ((of("min_level"), of("max_level")), level)
                };
                let (reply, asked) = oneshot::channel();
                self.sector.asked = Some(asked);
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
    async fn start_sectors(&mut self, now: f64) {
        let game = self.game.clone();
        self.sector.asked = None;
        let Some(q) = self.sector.queue.take() else {
            return;
        };
        let playing = {
            let bots = self.hub.bots.lock().unwrap_or_else(|e| e.into_inner());
            bots.is_some()
        };
        if !playing || game.sectors.band(&game.lock()).is_none() {
            return;
        }
        let m = Match::new(&game.sectors, &game.lock(), &q);
        let (map, own) = (m.map, m.own);
        let (x, y) = m.scattered(own, Some(300.0), &mut self.rng);
        let m = Arc::new(Mutex::new(m));
        self.sector.game = Some(m.clone());
        self.order(Order::Draft {
            game: m,
            taken: q.taken.map(|t| (q.map, q.mid, t.start)),
        });
        let place = game.links.name(map);
        game.log(&format!("   SC: match {} on {place}", q.mid));
        self.sector.home = None;
        game.lock().sector_match = true;
        self.change_map(map, x, y, false, now).await;
    }

    /// `close`: the bots go home.
    pub(crate) fn close_sectors(&mut self) {
        let Some(g) = self.sector.game.take() else {
            return;
        };
        self.sector.window = None;
        {
            let mut p = self.game.lock();
            (p.sector_match, p.underdog) = (false, 0.0);
        }
        open(&g).close();
    }

    async fn sectors_home(&mut self, now: f64) {
        self.sector.home = None;
        self.close_sectors();
        if self.game.sectors.on_map(self.here()) {
            let to = home(company(&self.game.lock()));
            let (x, y) = self.home_station(to);
            self.change_map(to, x, y, false, now).await;
        }
    }

    // ------------------------------------------------------------ the maps
    fn sector_beacon(&self, map: i64) -> Option<(i64, i64)> {
        let (w, h) = self.game.links.map_size(map);
        let at = self.game.sectors.beacon_at((w as f64, h as f64));
        is_home(map).then_some(at)
    }

    fn beacon_msg(&self, map: i64) -> Option<Msg> {
        let at = self.sector_beacon(map)?;
        let id = ASSET_BASE + map;
        Some(asset_cmd(id, BATTLEMASTER, at, "Sector Control", 0))
    }

    /// `attach`, on a new map; `known`: the client already has the beacon.
    pub(crate) fn sectors_attach(&mut self, map: i64, known: bool, now: f64) -> Vec<Msg> {
        (self.sector.near, self.sector.shown) = (None, false);
        let rules = self.game.sectors.on_map(map);
        let mut msgs = Vec::new();
        if self.sector.queue.is_some() && !rules && self.on_gate() {
            self.leave_standby();
            msgs.push(self.stm("msg_sectorcontrol_kicked_from_queue"));
        }
        if !rules {
            // it left the match another way: the repair on the X-1
            self.close_sectors();
            if self.game.cal.is_active(EVENT, now)
                && let Some(m) = self.beacon_msg(map)
            {
                self.sector.shown = true;
                if !known {
                    msgs.push(m);
                }
            }
            return msgs;
        }
        let game = self
            .sectors()
            .filter(|g| !open(g).over && open(g).map == map);
        let (Some(g), Some(link)) = (game.cloned(), &self.map) else {
            self.close_sectors();
            self.sector.home = Some(now + STRAY_SEC);
            return msgs;
        };
        let _ = link.handle.try_send(MapCmd::OpenGate { wide: false });
        let mut m = open(&g);
        m.arrive(now);
        // nobody can hurt anybody in the countdown
        let _ = link.handle.try_send(MapCmd::Effect {
            player: Some(link.player),
            alien: None,
            kind: "immune_until".to_string(),
            sec: m.attack_at - now,
            value: json!(1),
            source: Some(EVENT.to_string()),
        });
        msgs.extend(m.places());
        let handle = link.handle.clone();
        let hero = m.hero;
        drop(m);
        self.order(Order::Field { hero, handle });
        msgs
    }

    /// `resend_msgs`: the client cleared its map; its window opens again once the scene is there.
    pub(crate) fn sectors_again(&mut self, map: i64, known: bool, now: f64) -> Vec<Msg> {
        self.sector.near = None;
        if self.game.sectors.on_map(map) {
            let game = self.sectors().filter(|g| !open(g).over).cloned();
            let Some(g) = game else {
                return Vec::new();
            };
            self.sector.window = Some(now + HUD_AGAIN);
            return open(&g).again();
        }
        let shown = self.sector.shown && !known;
        let m = shown.then(|| self.beacon_msg(map));
        m.flatten().into_iter().collect()
    }

    /// `on_ready`: the client's map is loaded.
    pub(crate) fn sectors_ready(&mut self) {
        let Some(g) = self.sectors().filter(|_| self.in_sectors()) else {
            return;
        };
        let msgs = {
            let mut g = open(g);
            if g.over {
                return;
            }
            g.ready = true;
            g.hud(true)
        };
        self.reply(msgs);
    }

    /// The radiation outside of the start area in the countdown.
    pub(crate) fn sectors_safe(&self, at: Pos, now: f64) -> bool {
        let game = self.sectors().filter(|_| self.in_sectors());
        game.is_none_or(|g| open(g).safe((at.x, at.y), now))
    }

    // ------------------------------------------------------------ the clock
    pub(crate) async fn sectors_tick(&mut self, now: f64) {
        let game = self.game.clone();
        let active = game.cal.is_active(EVENT, now);
        if self.sector.asked.is_some() {
            self.fill_standby(now);
        }
        if now >= self.sector.next {
            self.sector.next = now + 1.0;
            if active {
                self.fill_standby(now);
                let late = game.sectors.sec("draft_sec") + 5.0;
                let draft = self.sector.queue.as_ref().and_then(|q| q.draft);
                if draft.is_some_and(|t| now - t > late) {
                    let mut msgs = self.leave_standby();
                    msgs.push(self.sector_lobby(now));
                    self.reply(msgs);
                }
            } else {
                self.leave_standby();
            }
        }
        if self.map.is_none() || self.map_pending {
            return;
        }
        let map = self.here();
        if self.sector.shown != active
            && let Some(m) = self.beacon_msg(map)
        {
            // the event began or ended meanwhile
            self.sector.shown = active;
            self.reply(vec![if active {
                m
            } else {
                asset_gone(ASSET_BASE + map, BATTLEMASTER)
            }]);
        }
        self.sectors_step(now).await;
        if self.sector.window.is_some_and(|t| now >= t) {
            self.sector.window = None;
            let playing = self.sectors().is_some_and(|g| !open(g).over);
            if playing {
                let ids = std::iter::once("sectorcontrol");
                let msgs = game.windows(&game.lock(), ids, true, now);
                self.reply(msgs);
            }
        }
        if self.hull() <= 0.0 {
            // the repair on the X-1 is the way home
            return;
        }
        if self.sector.home.is_some_and(|t| now >= t) {
            return self.sectors_home(now).await;
        }
        let place = if let Some(g) = self.sectors().filter(|_| self.in_sectors()) {
            let g = open(g);
            let (x, y) = g.spawn(g.own);
            let id = ASSET_BASE + 1000 + g.own;
            Some((id, "sectorcontrol_popup_leavegame_title", Pos::new(x, y)))
        } else if active {
            let at = self.sector_beacon(map);
            let at = at.map(|(x, y)| Pos::new(x as f64, y as f64));
            at.map(|at| (ASSET_BASE + map, "ttip_sector_control_beacon", at))
        } else {
            None
        };
        self.sector.near = self.near_station(self.sector.near, place).await;
    }

    /// What the match has to say.
    async fn sectors_step(&mut self, now: f64) {
        let Some(g) = self.sectors().filter(|_| self.in_sectors()).cloned() else {
            return;
        };
        let mut hero = Hero {
            at: (0.0, 0.0),
            dead: true,
            hidden: false,
        };
        let mut units = Vec::new();
        if open(&g).due(now) {
            // who counts at the control points
            let Some(link) = &self.map else { return };
            let (reply, scene) = oneshot::channel();
            if !link.handle.try_send(MapCmd::Scene { reply }) {
                return;
            }
            let own = link.player;
            let Ok(scene) = scene.await else { return };
            let m = open(&g);
            for s in scene.ships.iter().filter(|s| s.alive) {
                let PlayerId(uid) = s.player;
                let at = (s.at.x, s.at.y);
                if s.player == own {
                    (hero.at, hero.dead, hero.hidden) = (at, false, s.cloaked);
                } else if let Some(b) = m.bot(uid as i64).filter(|_| !s.cloaked) {
                    let company = b.company;
                    units.push(Unit { company, at });
                }
            }
        }
        self.sectors_say(&g, now, hero, &units);
    }

    fn sectors_say(&mut self, g: &Shared, now: f64, hero: Hero, units: &[Unit]) {
        let steps = open(g).tick(now, hero, units);
        for step in steps {
            match step {
                Step::Say(key) => self.reply(vec![self.stm(&key)]),
                Step::Log(line) => self.game.log(&line),
                Step::Msgs(msgs) => self.reply(msgs),
                Step::Repair(hp) => {
                    let whole = {
                        let p = self.game.lock();
                        let of = |k: &str| p.d["ship"][k].as_f64().unwrap_or(0.0);
                        of("hitPoints") >= of("hitMax")
                    };
                    if !whole {
                        self.gate_heal(hp as i64);
                    }
                }
                Step::Over(won) => self.sectors_over(g, won, now),
            }
        }
        let (over, bonus) = {
            let g = open(g);
            (g.over, g.underdog(g.own))
        };
        self.game.lock().underdog = if over { 0.0 } else { bonus };
        let late = open(g).too_late(now);
        if late {
            self.death_again(now);
            self.game
                .log("   SC: the free respawn ran out, out of the match");
        }
    }

    /// The winners get a share of what they earned in the match.
    fn sectors_over(&mut self, g: &Shared, won: bool, now: f64) {
        let game = self.game.clone();
        game.lock().sector_match = false;
        self.sector.window = None;
        if won {
            let own = open(g).own;
            let mut msgs = Vec::new();
            let prize = open(g).prize(&game.lock());
            let text = format!("msg_sectorcontrol_team_won|%COMPANY%|{}", company_name(own));
            msgs.push(self.stm(&text));
            if prize.ep != 0 || prize.honor != 0 {
                let o = Amounts {
                    ep: prize.ep,
                    honor: prize.honor,
                    ..Amounts::default()
                };
                let mut p = game.lock();
                let uid = p.user_id().unwrap_or(0);
                let tot = game.kills.gain(&mut p, &game.bank, o, Some(EVENT), "");
                msgs.extend(self.gain_msgs(&mut p, uid, &tot, &o, None, now));
            }
            msgs.push(self.stm(&prize.text));
            game.log(&prize.log);
            self.reply(msgs);
        }
        self.sector.home = Some(now + game.sectors.sec("end_sec"));
    }

    // ------------------------------------------------------------ its death
    /// `hero_killed`: a ticket less -> the death screen.
    pub(crate) fn sectors_fell(&mut self, by: Option<u64>, pos: Pos, now: f64) -> Option<DeathCtx> {
        let g = self.sectors().filter(|_| self.in_sectors())?.clone();
        if !open(&g).over {
            open(&g).hero_fell(by.map(|b| b as i64), now);
        }
        self.sectors_options(pos, now)
    }

    /// `repair_offers`: the repair on the X-1, and at the start area for a few seconds.
    pub(crate) fn sectors_options(&self, pos: Pos, now: f64) -> Option<DeathCtx> {
        let g = open(self.sectors().filter(|_| self.in_sectors())?);
        let mut ctx = death_ctx(&self.game, pos, Vec::new(), None, None);
        ctx.offers.truncate(1);
        ctx.options.truncate(1);
        if g.offers_repair(now) {
            let left = g.repair_left(now).ceil() as i64;
            let mut addon = crate::loc_count(
                "desc_killscreen_option_available_countdown_spawnpoint",
                left,
            );
            addon["wildCardReplacements"][0]["wildcard"] = json!("%COUNTDOWN%");
            ctx.offers.insert(0, (REPAIR, 0));
            let option = json!({
                "_": "KillScreenOptionModule",
                "repairType": {"_": "KillScreenOptionTypeModule", "repairTypeValue": REPAIR},
                "price": {"_": "PriceModule", "type": 1, "amount": 0}, "affordableForPlayer": true, "cooldownTime": 0,
                "descriptionKey": crate::loc_key("desc_killscreen_free_repair_cause_sectorcontrol"),
                "descriptionKeyAddon": addon,
                "toolTipKey": crate::loc_key("ttip_killscreen_repair_spawnpoint"),
                "buttonKey": crate::loc_key("btn_killscreen_repair_for_free"),
            });
            ctx.options.insert(0, option);
        }
        Some(ctx)
    }

    /// `repair`: back at the start area, protected as after a repair on the spot.
    pub(crate) fn sectors_repair(&mut self, now: f64) -> Option<(Pos, f64)> {
        let g = self.sectors()?.clone();
        let mut g = open(&g);
        if !g.can_repair(now) {
            return None;
        }
        g.repaired();
        let (x, y) = g.scattered(g.own, Some(250.0), &mut self.rng);
        let spot = self.game.settings.level("on_spot_protection") as f64;
        Some((Pos::new(x, y), spot.max(g.attack_at - now)))
    }
}
