//! The Clan Battle Stations in a session (`cbs.py`, `world.asset_*`): the work of every second, the windows, the pilot's shots at the modules,
//! the stations' fire, the raids, and what reaches the other pilots.

use crate::player::{Kind, Player};
use crate::{FromMap, Session};
use lo_game::bundles::Msg;
use lo_game::cbs::{self, Cbs, Foe, Impact, Post, RaidAct, Raider, Shared, Unit};
use lo_game::kill::Amounts;
use lo_game::ship_ability;
use lo_save::Profile;
use lo_world::{MapCmd, Pos, Tune};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::MutexGuard;

const STAR_MAP: &str = "StarmapStationCommand";
/// The speed of a raid's alien, at least.
const RAID_SPEED: f64 = 150.0;
const FAR_FUTURE: f64 = 1e6;

/// The stations as this session's client knows them, and its raids.
#[derive(Default)]
pub(crate) struct Stations {
    view: cbs::View,
    /// A raid's alien: its asteroid, name, damage to the station, speed, and whether its laser is on.
    raiders: HashMap<i64, Attacker>,
}

struct Attacker {
    asteroid: i64,
    name: String,
    damage: i64,
    speed: f64,
    firing: bool,
}

impl crate::Game {
    /// The asteroids everybody shares. A save may be locked before them, never after; the clans' records after them.
    pub(crate) fn shared_stations(&self) -> MutexGuard<'_, Option<Shared>> {
        self.stations.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn station_vacant(&self, asteroid: i64) -> bool {
        let shared = self.shared_stations();
        shared.as_ref().is_none_or(|h| h.vacant(asteroid))
    }

    /// The built stations of the clans, for the company hierarchy.
    pub(crate) fn stations_by_clan(&self) -> HashMap<i64, Vec<String>> {
        let ids: Vec<i64> = self.clans().ids();
        let shared = self.shared_stations();
        let Some(h) = shared.as_ref() else {
            return HashMap::new();
        };
        ids.into_iter().map(|id| (id, h.built_by(id))).collect()
    }
}

impl Player {
    /// What everybody shares goes back into the save of the server's own player.
    pub(crate) fn stations_to_save(&self, p: &mut Profile) {
        if matches!(self.kind, Kind::Main)
            && let Some(h) = self.shared_stations().as_mut()
        {
            h.put(p);
        }
    }

    /// The bots' clans race for the asteroids from now on, or not: they are everybody's then, for a single player too.
    pub(crate) fn bots_build(&self, on: bool) {
        let mut p = self.lock();
        let mut shared = self.shared_stations();
        if on && shared.is_none() {
            self.cbs.absorb(&mut p);
            *shared = Some(Shared::take(&mut p));
        }
        if let Some(h) = shared.as_mut() {
            h.let_bots(on);
        }
    }

    /// Another pilot's news of a station, for someone without a session.
    pub(crate) fn station_pay(&self, p: &mut Profile, uridium: i64, credits: i64, reason: &str) {
        let g = Amounts {
            uridium,
            credits,
            ..Default::default()
        };
        self.kills.gain(p, &self.bank, g, Some(reason), "");
    }
}

impl Session {
    /// Runs the stations' rules on the pilot's save, then passes on what concerns the others.
    pub(crate) fn with_stations<R>(
        &mut self,
        here: Option<cbs::Here>,
        f: impl FnOnce(&mut cbs::Cx) -> R,
    ) -> R {
        let game = self.game.clone();
        let log = |s: &str| game.log(s);
        let everybodys = game.shared_stations().is_some();
        let people: Vec<String> = if everybodys {
            let all = self.hub.everyone();
            all.iter()
                .map(|x| lo_game::clan::pilot_key(&x.lock()))
                .collect()
        } else {
            Vec::new()
        };
        let (out, posts) = {
            let mut p = game.lock();
            let mut shared = game.shared_stations();
            let mut book = game.clans();
            let mut cx = cbs::Cx {
                cbs: &game.cbs,
                book: &mut book,
                shared: shared.as_mut(),
                host: matches!(game.kind, Kind::Main),
                p: &mut p,
                view: &mut self.stations.view,
                here,
                shop: &game.shop,
                items: &game.items,
                links: &game.links,
                bank: &game.bank,
                people: &people,
                now: lo_core::pytime::now(),
                attack_interval: game.combat.npc_period,
                rng: &mut self.rng,
                log: &log,
                posts: Vec::new(),
            };
            cx.prepare();
            let out = f(&mut cx);
            (out, std::mem::take(&mut cx.posts))
        };
        self.station_posts(posts);
        out
    }

    fn station_posts(&mut self, posts: Vec<Post>) {
        for post in posts {
            match post {
                Post::Hit { asset, msgs } => {
                    let own = self.game.uid();
                    for x in self.hub.everyone().iter().filter(|x| x.uid() != own) {
                        let _ = x.tell(FromMap::StationHit(asset, msgs.clone()));
                    }
                }
                Post::Say { to, msgs } => {
                    if to == lo_game::clan::pilot_key(&self.game.lock()) {
                        self.reply(msgs);
                    } else if let Some(x) = self.hub.find_name(&to) {
                        let _ = x.tell(FromMap::Station { msgs, gain: None });
                    }
                }
                Post::Pay {
                    to,
                    msgs,
                    uridium,
                    credits,
                    reason,
                } => {
                    let Some(x) = self.hub.find_name(&to) else {
                        continue;
                    };
                    let gain = Some((uridium, credits, reason));
                    if x.tell(FromMap::Station { msgs, gain }).is_err() {
                        x.station_pay(&mut x.lock(), uridium, credits, reason);
                    }
                }
            }
        }
    }

    /// Another session's news: an announcement, or a share of a destruction reward.
    pub(crate) fn station_news(
        &mut self,
        mut msgs: Vec<Msg>,
        gain: Option<(i64, i64, &'static str)>,
    ) {
        if let Some((uridium, credits, reason)) = gain {
            let mut p = self.game.lock();
            self.game.station_pay(&mut p, uridium, credits, reason);
            msgs.extend(self.game.shop.money_msgs(&self.game.items, &p));
        }
        self.reply(msgs);
    }

    /// Another pilot hit the module this one has as a target.
    pub(crate) fn station_watched(&self, asset: i64, msgs: Vec<Msg>) {
        if *self.selected.lock().unwrap_or_else(|e| e.into_inner()) == Some(asset) {
            self.show(msgs);
        }
    }

    /// Where the ship is, for the stations.
    async fn station_here(&self) -> Option<cbs::Here> {
        let at = self.map_pos().await?;
        let target = *self.selected.lock().unwrap_or_else(|e| e.into_inner());
        let p = self.game.lock();
        let hp = p.d["ship"].get("hitPoints").and_then(Value::as_f64);
        Some(cbs::Here {
            map: p.d["position"]["mapId"].as_i64().unwrap_or(1),
            x: at.x,
            y: at.y,
            dead: hp.unwrap_or(1.0) <= 0.0,
            target,
        })
    }

    /// Before the login bundle: the modules that came meanwhile and the boosters.
    pub(crate) fn stations_login(&mut self) {
        let mods = self.with_stations(None, |c| c.mods());
        self.game.lock().cbs_mods = mods;
    }

    /// The login's star map shows the stations as they are.
    pub(crate) fn star_map(&mut self, msgs: &mut [Msg]) {
        for m in msgs.iter_mut().filter(|m| m.0 == STAR_MAP) {
            *m = self.with_stations(None, |c| c.starmap(&m.1));
        }
    }

    /// `attach`: the asteroids and stations of the map.
    pub(crate) fn stations_attach(&mut self, map: i64) -> Vec<Msg> {
        self.stations.raiders.clear();
        let here = cbs::Here {
            map,
            ..Default::default()
        };
        self.with_stations(Some(here), |c| c.attach(map))
    }

    /// The stations' requests.
    pub(crate) async fn station_request(&mut self, name: &str, f: &Value) -> Vec<Msg> {
        let here = self.station_here().await;
        self.with_stations(here, |c| c.handle(name, f))
    }

    /// `MapAssetActivationRequest`: the window's data; `None`: not an asteroid.
    pub(crate) async fn station_clicked(&mut self, asset: i64) -> Option<Vec<Msg>> {
        let aid = self.game.cbs.asteroid_of(asset)?;
        let here = self.station_here().await;
        Some(self.with_stations(here, |c| c.clicked(aid)))
    }

    /// Whether the stations matter where the ship is.
    fn stations_around(&self) -> bool {
        self.map.is_some() && self.game.cbs.any_on(self.here())
    }

    /// `tick`, once a second.
    pub(crate) async fn station_tick(&mut self) {
        // before the client is ready the map says nothing
        if self.map.is_none() || self.jump.is_some() {
            return;
        }
        let Some(here) = self.station_here().await else {
            return;
        };
        let (mut msgs, mods) = self.with_stations(Some(here), |c| (c.tick(), c.mods()));
        self.game.lock().cbs_mods = mods;
        if !here.dead && self.game.cbs.any_on(here.map) {
            msgs.extend(self.raids(here).await);
        }
        let msgs = self.with_stations(Some(here), |c| c.background(msgs));
        self.reply(msgs);
        if !here.dead && self.game.cbs.any_on(here.map) {
            self.station_fire(here).await;
        }
    }

    /// `World.send`: the damage numbers and misses only over the own ship and the target, their sums once a second.
    fn show(&self, msgs: Vec<Msg>) {
        let (me, pet) = {
            let p = self.game.lock();
            (p.user_id().unwrap_or(0), lo_game::pet::uid(&p))
        };
        let target = *self.selected.lock().unwrap_or_else(|e| e.into_inner());
        let now = lo_core::pytime::now();
        let mut hits = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        let msgs = hits.pass(msgs, me, pet, target, now);
        drop(hits);
        self.reply(msgs);
    }

    // ------------------------------------------------------------ the raids

    async fn raids(&mut self, here: cbs::Here) -> Vec<Msg> {
        let due = self.with_stations(Some(here), |c| {
            let due = c.raids_due();
            let say = |(aid, r): (i64, Vec<Raider>)| (aid, r, c.raid_msg(aid));
            due.into_iter().map(say).collect::<Vec<_>>()
        });
        let mut msgs = Vec::new();
        for (aid, raiders, said) in due {
            self.raid_comes(aid, raiders).await;
            msgs.push(said);
        }
        if self.stations.raiders.is_empty() {
            return msgs;
        }
        let Some(living) = self.map_ask(|reply| MapCmd::Living { reply }).await else {
            return msgs;
        };
        let known = |id: i64| living.iter().find(|a| a.id.0 as i64 == id);
        self.stations.raiders.retain(|id, _| known(*id).is_some());
        let mut asteroids: Vec<i64> = self.stations.raiders.values().map(|r| r.asteroid).collect();
        asteroids.sort_unstable();
        asteroids.dedup();
        for aid in asteroids {
            let mut units: Vec<Unit> = Vec::new();
            for (id, r) in self.stations.raiders.iter().filter(|r| r.1.asteroid == aid) {
                let Some(a) = known(*id) else { continue };
                units.push(Unit {
                    id: *id,
                    name: r.name.clone(),
                    at: (a.at.x, a.at.y),
                    goal: (a.goal.x, a.goal.y),
                    engaged: a.engaged,
                    damage: r.damage,
                });
            }
            units.sort_by_key(|u| u.id);
            let (said, acts) = self.with_stations(Some(here), |c| c.raid_fight(aid, &units));
            msgs.extend(said);
            for act in acts {
                self.raid_act(act);
            }
            let fell = self.with_stations(Some(here), |c| !c.stands(aid));
            if fell {
                self.stations.raiders.retain(|_, r| r.asteroid != aid);
            }
        }
        msgs
    }

    /// The aliens of a raid: with the station's strength, and only the raid moves them.
    pub(crate) async fn raid_comes(&mut self, aid: i64, raiders: Vec<Raider>) {
        let game = self.game.clone();
        let kinds = game.all_alien_kinds();
        for r in raiders {
            let Some(mut kind) = kinds.get(&r.kind).cloned() else {
                continue;
            };
            let of = |k: &str| kind.data[k].as_f64().unwrap_or(0.0);
            let scale = lo_game::mode_run::Scale {
                hp: (r.hp / (of("hp") + of("shield")).max(1.0)).max(1.0),
                damage: 1.0,
                reward: 1.0,
                extra: json!({}),
            };
            crate::modes::strengthen(&mut kind, &scale);
            kind.respawn = 0.0;
            let (name, own, speed) = (kind.name.clone(), kind.damage, kind.speed.max(RAID_SPEED));
            let now = lo_core::pytime::now();
            let made = self.map_ask(|reply| MapCmd::WaveAlien {
                kind: Box::new(kind),
                pos: Pos::new(r.at.0, r.at.1),
                hold: now + FAR_FUTURE,
                ambush: None,
                reply,
            });
            let Some(id) = made.await else { return };
            let raider = Attacker {
                asteroid: aid,
                name,
                damage: own.max(r.damage),
                speed,
                firing: false,
            };
            self.stations.raiders.insert(id.0 as i64, raider);
            self.raid_act(RaidAct::Move {
                id: id.0 as i64,
                to: r.to,
            });
        }
    }

    fn raid_act(&mut self, act: RaidAct) {
        let Some(link) = &self.map else { return };
        let entity = |id: i64| lo_core::EntityId(id.max(0) as u64);
        match act {
            RaidAct::Move { id, to } => {
                let Some(r) = self.stations.raiders.get(&id) else {
                    return;
                };
                let _ = link.handle.try_send(MapCmd::Tune {
                    alien: entity(id),
                    tune: Tune::Hold(FAR_FUTURE),
                });
                let _ = link.handle.try_send(MapCmd::MoveAlien {
                    id: entity(id),
                    to: Pos::new(to.0, to.1),
                    speed: r.speed,
                });
            }
            RaidAct::Cease(id) => {
                let on = self.stations.raiders.get_mut(&id).map(|r| &mut r.firing);
                if on.is_some_and(std::mem::take) {
                    self.reply(vec![("AttackAbortLaserCommand".into(), json!({"uid": id}))]);
                }
            }
            RaidAct::Fired(id) => {
                if let Some(r) = self.stations.raiders.get_mut(&id) {
                    r.firing = true;
                }
            }
            RaidAct::Hit {
                id,
                from,
                damage,
                attack,
            } => {
                let _ = link.handle.try_send(MapCmd::StationShot {
                    player: link.player,
                    alien: entity(id),
                    station: entity(from),
                    damage,
                    attack,
                });
            }
            RaidAct::Say(msgs) => self.show(msgs),
        }
    }

    // ------------------------------------------------------------ the stations' fire

    async fn station_fire(&mut self, here: cbs::Here) {
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return;
        };
        let now = lo_core::pytime::now();
        let pet_at = self.map_ask(|reply| MapCmd::PetAt { player, reply });
        let pet_at = pet_at.await.flatten();
        let game = self.game.clone();
        let mut foes = Vec::new();
        let absorb;
        {
            let mut p = game.lock();
            let mods = game.mods(&mut p, &mut self.rng, now);
            let m = |k: &str| mods.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            let cloaked = ship_ability::cloaked(&game.items, &p, now);
            if !cloaked {
                let full = p.d["ship"].get("shield").and_then(Value::as_f64);
                foes.push(Foe {
                    id: p.user_id().unwrap_or(0),
                    at: (here.x, here.y),
                    pet: false,
                    evasion: m("evasion"),
                    laser: 1.0 + m("laser_taken"),
                    shield: game.skill_tree.maxed(&mut p, "8") && full.unwrap_or(0.0) > 0.0,
                });
            }
            if let Some((id, at)) = pet_at
                && (!cloaked || now - self.pet_last_fight < 3.0)
            {
                foes.push(Foe {
                    id,
                    at: (at.x, at.y),
                    pet: true,
                    evasion: lo_game::pet::proto(&game.items, &mut p, "evasion"),
                    laser: 1.0,
                    shield: false,
                });
            }
            absorb = lo_game::pet::absorb(&game.items, &mut p, now);
        }
        if foes.is_empty() {
            return;
        }
        let shots = self.with_stations(Some(here), |c| c.fire(&foes));
        for s in shots {
            let mut msgs = vec![s.visual];
            if !s.hit {
                msgs.push(cbs::missed(s.target, s.attack));
            }
            self.show(msgs);
            if let Some(link) = self.map.as_ref().filter(|_| s.hit) {
                let _ = link.handle.try_send(MapCmd::StationHit {
                    player,
                    station: lo_core::EntityId(s.from as u64),
                    name: s.name,
                    amount: s.damage,
                    attack: s.attack,
                    pet: s.pet.then_some(absorb),
                });
                if s.pet {
                    self.pet_last_fight = now;
                }
            }
        }
    }

    // ------------------------------------------------------------ the pilot's shots at a module

    /// Whether this id is a module's.
    pub(crate) fn at_module(&self, uid: i64) -> bool {
        self.game.cbs.asset_slot(uid).is_some()
    }

    /// `asset_at`: the module under this id on the ship's map, as a target.
    pub(crate) async fn aim_at_station(&mut self, uid: i64) -> Option<lo_world::Aim> {
        self.game.cbs.asset_slot(uid)?;
        let here = self.station_here().await?;
        let at = self.with_stations(Some(here), |c| c.asset_pos(uid))?;
        Some(lo_world::Aim {
            distance: (at.0 - here.x).hypot(at.1 - here.y),
            at: lo_world::Pos::new(at.0, at.1),
            name: String::new(),
            data: None,
            faction: 0,
            ship: None,
        })
    }

    /// The client's warning when the module cannot be attacked (`asset_attackable`).
    pub(crate) async fn station_denied(&mut self, uid: i64) -> Option<Vec<Msg>> {
        self.game.cbs.asset_slot(uid)?;
        let here = self.station_here().await;
        let denied = self.with_stations(here, |c| c.asset_denied(uid));
        denied.map(|m| vec![m])
    }

    /// The selected module's bars.
    pub(crate) async fn station_select(&mut self, uid: i64) -> Vec<Msg> {
        if self.game.cbs.asset_slot(uid).is_none() {
            return Vec::new();
        }
        let here = self.station_here().await;
        self.with_stations(here, |c| c.asset_select(uid))
    }

    /// `hit_asset`: a blow's shield part, then its damage -> the shield it took.
    pub(crate) async fn station_struck(&mut self, uid: i64, blow: &lo_world::Blow) -> i64 {
        if !self.can_fire() {
            return 0;
        }
        let Some(here) = self.station_here().await else {
            return 0;
        };
        let own = self.uid();
        let kind = i64::from(blow.attack_type);
        // only the laser's damage keeps its type after the shield part
        let then = i64::from(kind == 1);
        let whole = if blow.hull_only {
            Impact::Hull
        } else {
            Impact::Both
        };
        let mut drained = 0;
        for (n, part, kind) in [
            (blow.shield, Impact::Shield, kind),
            (blow.damage, whole, then),
        ] {
            if n <= 0 {
                continue;
            }
            let hit = |c: &mut cbs::Cx| {
                c.asset_pos(uid)?;
                Some(c.asset_damage(uid, n, kind, part, own))
            };
            let Some((msgs, shield)) = self.with_stations(Some(here), hit) else {
                break;
            };
            if part == Impact::Shield {
                drained = shield;
            }
            self.show(msgs);
        }
        drained
    }

    // ------------------------------------------------------------ docking and trade

    /// `docking_station`: the own or an allied station the ship is at.
    pub(crate) fn station_dock(&mut self, at: Pos) -> Option<Value> {
        if !self.stations_around() {
            return None;
        }
        let map = self.here();
        let (x, y, r) = self.with_stations(None, |c| c.docking(map, at.x, at.y))?;
        Some(json!({"posX": x, "posY": y, "peaceRadius": r, "pvpPeace": false}))
    }

    /// The better ore price at the clan's own station.
    pub(crate) fn station_trade(&mut self) -> Option<f64> {
        if !self.stations_around() {
            return None;
        }
        self.with_stations(None, |c| c.trade_mult())
    }

    /// The stations' part of a clan request: before a clan goes, after a member left.
    pub(crate) fn stations_and_clan(
        &mut self,
        f: impl FnOnce(&mut cbs::Cx) -> Vec<Msg>,
    ) -> Vec<Msg> {
        let map = self.here();
        let here = self.map.is_some().then_some(cbs::Here {
            map,
            ..Default::default()
        });
        self.with_stations(here, f)
    }
}

/// `CBS.Cbs`'s start: what everybody shares comes out of the save of the server's own player.
pub(crate) fn open_shared(multiplayer: bool, cbs: &Cbs, p: &mut Profile) -> Option<Shared> {
    // a bots' clan raced here: they stay everybody's
    if !multiplayer && !lo_save::truthy(&p.d["cbs"]["bot_clans"]) {
        return None;
    }
    cbs.absorb(p);
    Some(Shared::take(p))
}
