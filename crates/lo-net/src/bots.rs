//! The bots of the server (`bot/manager.server`, `bot/ship.tick`): the pack named by `OO_BOT` lives here, and its pilots fly where players are.
//!
//! One task owns the whole pack. A bot's ship is on a map like a player's: it joins, sends the same orders and gets the same messages; only
//! the socket is missing.

use crate::Game;
use crate::beacons::{self, SharedBall};
use crate::bot_chat::{self, Switchboard};
use crate::deathmatch::open;
use crate::multiplayer::Hub;
use lo_bots::catalog::{Catalog, roamed};
use lo_bots::crowd::{AtClans, Crowd, Society};
use lo_bots::drafts::Draft;
use lo_bots::gear::power_score;
use lo_bots::matches::Team;
use lo_bots::particles::ELEMENTS;
use lo_bots::ship::active::Shell;
use lo_bots::ship::fight::Rival;
use lo_bots::ship::tactics::Battle;
use lo_bots::ship::tactics::beacon::{Ball, RaidNews, RaidPlan, deliverers};
use lo_bots::ship::{Act, Entrance, Exit, Ground, Haul, View, Watcher};
use lo_bots::society::{Ask, News, Person, Squad};
use lo_core::pyrandom::Random;
use lo_core::settings::truthy;
use lo_core::{EntityId, Layout, PlayerId, pytime};
use lo_data::GameData;
use lo_game::clan::{Notice, Person as Member};
use lo_game::contacts::Step;
use lo_game::deathmatch::Pilot;
use lo_game::gate_check::{GateContext, WorldGates};
use lo_game::group::{Wingman, is_bot};
use lo_game::shot::ship_lasers;
use lo_game::team_match::TeamMatch;
use lo_world::scene::Scene;
use lo_world::shared::packet;
use lo_world::{
    Blow, Defense, MapCmd, MapHandle, OutPacket, PeaceZone, Placed, Pos, SessionMsg, Stance,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

const STEP: Duration = Duration::from_millis(200);
const SAVE_SEC: f64 = 60.0;
/// The clans' logos, in the panel's pictures.
const LOGOS: &str = "frontend/openorbit/images/clan_logo";
/// A laser and a rocket (`AttackTypeModule`).
const LASER: i32 = 1;
const ROCKET: i32 = 0;

/// What the sessions ask of the pack.
pub(crate) enum Order {
    /// It saves itself and stops.
    Stop(oneshot::Sender<()>),
    /// The bots that wait for this match, or play it (`running`), for the player who joins it.
    Take {
        /// In Sector Control, not in Team Deathmatch.
        sectors: bool,
        running: bool,
        map: i64,
        mid: i64,
        reply: oneshot::Sender<Vec<Pilot>>,
    },
    /// One more pilot for each of these companies.
    Pick {
        companies: Vec<i64>,
        levels: (i64, i64),
        level: i64,
        taken: Vec<i64>,
        reply: oneshot::Sender<Vec<Pilot>>,
    },
    /// Its bots leave what they do for the match.
    Draft {
        game: Shared,
        /// The bots' own match that goes on as this one: its map, its number and when it began.
        taken: Option<(i64, i64, f64)>,
    },
    /// The player of this match is on its own copy of the map.
    Field { hero: i64, handle: MapHandle },
    /// Bots come for a beacon of the player's X-2; the raid ends when nobody listens any more.
    Raid {
        hero: i64,
        plan: RaidPlan,
        tell: mpsc::UnboundedSender<RaidNews>,
    },
    /// The player carries a beacon of a company (and their own), or none.
    Carries {
        hero: i64,
        beacon: Option<(i64, i64)>,
    },
    /// The player's Spaceball.
    Ball { hero: i64, ball: Option<SharedBall> },
}

pub(crate) type Orders = mpsc::UnboundedSender<Order>;

type Shared = Arc<Mutex<dyn TeamMatch>>;

/// A player's match with its bots.
struct Arena {
    game: Shared,
    map: i64,
    pilots: Vec<usize>,
    /// The start areas repair the ships again at that time.
    repair: f64,
}

/// Among the maps of the bots' ships, that of a player's match.
fn place_of(hero: i64) -> i64 {
    -hero
}

type Rivals = Arc<Mutex<HashMap<i64, Rival>>>;
/// Map, place.
type Admins = Arc<Mutex<Vec<(i64, f64, f64)>>>;

/// What the server knows about its players, for the bots.
struct Server {
    hub: Arc<Hub>,
    game: Arc<crate::Player>,
    rivals: Rivals,
    admins: Admins,
}

impl Server {
    fn known(p: &crate::Player) -> Person {
        let online = p.connected();
        let d = p.lock();
        let whole = |v: &Value| num(v) as i64;
        let pilot = &d.d["pilot"];
        Person {
            uid: d.user_id().unwrap_or(0),
            name: pilot["userName"].as_str().unwrap_or("").to_string(),
            level: whole(&pilot["level"]),
            company: whole(&pilot["factionId"]),
            clan: whole(&pilot["clanId"]),
            map: whole(&d.d["position"]["mapId"]),
            online,
        }
    }
}

impl Society for Server {
    fn open(&self) -> bool {
        true
    }

    fn squad(&self, uid: i64) -> Option<Squad> {
        let (id, leader, members) = self.hub.groups().squad(uid)?;
        Some(Squad {
            id,
            leader,
            members,
        })
    }

    fn ask(&mut self, uid: i64, ask: Ask, wings: &[Wingman]) -> bool {
        self.hub.bot_asks(uid, ask, wings)
    }

    fn news(&mut self) -> Vec<(i64, News)> {
        let mut news = self.hub.bot_news.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *news)
    }

    fn contact(&mut self, to: &str, step: Step, from: &str) {
        self.hub.tell_contact(to, step, from);
    }

    fn contact_news(&mut self) -> Vec<(i64, Step, String)> {
        let mut news = self
            .hub
            .bot_contacts
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *news)
    }

    fn clans(&mut self, bots: &Arc<Vec<Member>>, f: &mut AtClans) {
        {
            let mut all = self
                .hub
                .bot_people
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            *all = bots.clone();
        }
        let people = self.hub.people();
        self.game
            .with_yard(people, |book, cx, yard| f(book, cx, yard));
    }

    fn vacant(&self, asteroid: i64) -> bool {
        self.game.station_vacant(asteroid)
    }

    fn clans_told(&mut self, notices: Vec<(String, Notice)>) {
        self.hub.tell_clans(notices);
    }

    fn clan_news(&mut self) -> Vec<(String, Notice)> {
        let mut news = self.hub.bot_clans.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *news)
    }

    fn letters(&mut self) -> Vec<lo_game::mail::Letter> {
        let mut mail = self.hub.bot_mail.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *mail)
    }

    fn players(&self) -> Vec<Person> {
        let all = self.hub.everyone();
        let all = all.iter().map(|p| Self::known(p));
        all.filter(|p| p.online).collect()
    }

    fn admins(&self) -> Vec<(i64, f64, f64)> {
        self.admins
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn hurt_at(&self, uid: i64) -> f64 {
        let all = self.hub.everyone();
        let p = all.iter().find(|p| p.uid() == uid);
        p.map_or(0.0, |p| {
            *p.hurt_at.lock().unwrap_or_else(|e| e.into_inner())
        })
    }

    fn ship_of(&self, name: &str) -> Option<String> {
        let p = self.hub.find_name(name)?;
        let ship = &p.lock().d["ship"];
        ship["lootId"].as_str().map(str::to_string)
    }

    fn mail(&mut self, letter: lo_game::mail::Letter) {
        self.hub.deliver(letter);
    }

    fn died(&mut self, uid: i64, now: f64) {
        self.hub.groups().note_death(uid, now);
    }

    fn recent_deaths(&self, uid: i64, sec: f64, now: f64) -> usize {
        self.hub.groups().recent_deaths(uid, sec, now)
    }

    fn person(&self, uid: i64) -> Option<Person> {
        let all = self.hub.everyone();
        all.iter().find(|p| p.uid() == uid).map(|p| Self::known(p))
    }

    fn person_named(&self, name: &str) -> Option<Person> {
        let name = name.trim().to_lowercase();
        let all = self.hub.everyone();
        let found = all.iter().find(|p| p.name().to_lowercase() == name);
        found.map(|p| Self::known(p))
    }

    fn relation(&self, clan: i64, other: i64) -> i64 {
        if clan == 0 || other == 0 {
            return 0;
        }
        let all = self.game.clans().relations(clan, pytime::now());
        all.iter().find(|r| r.0 == other).map_or(0, |r| r.1)
    }

    fn rival(&self, uid: i64) -> Option<Rival> {
        let all = self.rivals.lock().unwrap_or_else(|e| e.into_inner());
        all.get(&uid).copied()
    }
}

/// A map as the bots of each company use it.
struct Field {
    handle: MapHandle,
    grounds: [Ground; 3],
    zones: [Vec<PeaceZone>; 3],
    /// The zones aliens stay out of.
    guarded: [Arc<Vec<PeaceZone>>; 3],
    lairs: HashMap<String, Vec<Pos>>,
}

/// A bot's ship on a map.
struct Aboard {
    map: i64,
    player: PlayerId,
    inbox: mpsc::UnboundedReceiver<SessionMsg>,
    stance: Stance,
    clan: i64,
    company: usize,
    cloaked: bool,
    /// The group it shares its kills with.
    group: i64,
}

/// A rocket on its way.
struct Flying {
    at: f64,
    shown: bool,
    bot: usize,
    map: i64,
    target: u64,
    kind: i64,
    damage: i64,
    ammo: String,
    hit: bool,
}

struct Fleet {
    hub: Arc<Hub>,
    game: Arc<crate::Player>,
    crowd: Crowd,
    rivals: Rivals,
    admins: Admins,
    board: Switchboard,
    /// The timetabled aliens seen on each map.
    drifters: HashMap<i64, HashSet<u64>>,
    /// Company and rank points of the players: the bots' ranks count them.
    ranked: Vec<(i64, f64)>,
    fields: HashMap<i64, Arc<Field>>,
    /// The players' matches, by the player's uid.
    arenas: HashMap<i64, Arena>,
    /// Who hears of the raids, by the player's uid.
    raids: HashMap<i64, mpsc::UnboundedSender<RaidNews>>,
    balls: Vec<(i64, SharedBall)>,
    aboard: HashMap<usize, Aboard>,
    rockets: Vec<Flying>,
    mines: u64,
    r: Random,
    state: PathBuf,
}

/// Starts the pack of `OO_BOT`, if there is one; the game does not wait for it.
pub(crate) fn start(hub: &Arc<Hub>) {
    let Some(pack) = std::env::var_os("OO_BOT").filter(|p| !p.is_empty()) else {
        return;
    };
    let (orders, asked) = mpsc::unbounded_channel();
    *hub.bots.lock().unwrap_or_else(|e| e.into_inner()) = Some(orders);
    tokio::spawn(live(hub.clone(), PathBuf::from(pack), asked));
}

async fn live(hub: Arc<Hub>, pack: PathBuf, mut orders: mpsc::UnboundedReceiver<Order>) {
    let own = hub.clone();
    let start = Instant::now();
    let loading = tokio::task::spawn_blocking(move || Fleet::load(own, &pack));
    let mut fleet = match loading.await {
        Ok(Ok(f)) => f,
        Ok(Err(e)) => return hub.main.log(&format!("   bots: {e}")),
        Err(e) => {
            return hub
                .main
                .log(&format!("   bots: could not start the pack: {e}"));
        }
    };
    hub.main.log(&format!(
        "bots: {} bots, {:.1} s",
        fleet.crowd.bots.len(),
        start.elapsed().as_secs_f64()
    ));
    let mut clock = tokio::time::interval(STEP);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (mut second, mut ranked, mut saved) = (0.0, 0.0, pytime::now());
    loop {
        let order = tokio::select! {
            _ = clock.tick() => None,
            order = orders.recv() => Some(order),
        };
        let now = pytime::now();
        match order {
            None => {}
            Some(None) => return fleet.save(now),
            Some(Some(Order::Stop(done))) => {
                fleet.save(now);
                let _ = done.send(());
                return;
            }
            Some(Some(order)) => {
                fleet.obey(order, now);
                fleet.show_matches(&hub, now);
                continue;
            }
        }
        let whole = now - second >= 1.0;
        fleet.hear(now);
        if whole {
            second = now;
            fleet.watch(&hub);
            tokio::task::block_in_place(|| {
                if now - ranked >= SAVE_SEC {
                    ranked = now;
                    fleet.crowd.rank_all(&fleet.ranked);
                }
                fleet.board.hand_over(&mut fleet.crowd);
                fleet.crowd.tick(now);
                fleet.roll_call();
            });
            fleet.talk(now).await;
            fleet.show_matches(&hub, now);
            fleet.contests(&hub, now);
        }
        fleet.step(&hub, whole, now).await;
        if now - saved >= SAVE_SEC {
            saved = now;
            tokio::task::block_in_place(|| fleet.save(now));
        }
    }
}

/// The hub asks the pack to save itself before the server stops.
pub(crate) async fn stop(hub: &Hub) {
    let bots = hub.bots.lock().unwrap_or_else(|e| e.into_inner()).take();
    let Some(bots) = bots else { return };
    let (tx, rx) = oneshot::channel();
    if bots.send(Order::Stop(tx)).is_ok() {
        let _ = tokio::time::timeout(Duration::from_secs(5), rx).await;
    }
}

fn chat_of(game: &crate::Player) -> Option<Arc<lo_chat::Chat>> {
    game.chat.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn read(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

impl Fleet {
    fn load(hub: Arc<Hub>, pack: &Path) -> Result<Fleet, String> {
        let game = hub.main.clone();
        let package =
            read(pack).map_err(|e| format!("could not read pack ({}): {e}", pack.display()))?;
        // The state is next to the pack, in a folder of its name.
        let state = pack.with_extension("").join("state.json");
        let mut saved = Value::Null;
        if state.exists() {
            saved = read(&state).unwrap_or_else(|e| {
                game.log(&format!(
                    "   bots: could not read state ({e}), starting over"
                ));
                // Kept aside: the next save would overwrite the pilots' progress for good.
                let _ = std::fs::rename(&state, state.with_extension("json.unreadable"));
                Value::Null
            });
        }
        let layout = Layout::from_env();
        let data = GameData::from_env(&layout.data);
        let links = Arc::new(lo_game::map_links::MapLinks::load(&data)?);
        let settings = game.settings.clone();
        let mut calendar = lo_game::event_calendar::EventCalendar::load(&data, settings.clone())?;
        calendar.configure(&std::env::args().skip(1).collect::<Vec<_>>());
        let catalog = Catalog::load(&layout, &data, links, settings, Arc::new(calendar))?;
        let rivals = Rivals::default();
        let admins = Admins::default();
        let society = Box::new(Server {
            hub: hub.clone(),
            game: game.clone(),
            rivals: rivals.clone(),
            admins: admins.clone(),
        });
        let now = pytime::now();
        let mut crowd = Crowd::load(
            Arc::new(catalog),
            &package,
            &saved,
            society,
            Random::default(),
            now,
        );
        // the bots' clans last, even without a shared file
        if let Some(dir) = state.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        game.clans().keep_in(state.with_file_name("clans.json"));
        let logos = std::fs::read_dir(layout.root.join(LOGOS));
        let logos = logos.into_iter().flatten().flatten();
        let logos =
            logos.filter_map(|f| Some(f.file_name().to_str()?.strip_suffix(".webp")?.to_string()));
        crowd.logos = logos.collect();
        crowd.logos.sort();
        crowd.open_auction(game.auction.clone());
        crowd.open_stations(game.cbs.clone());
        game.bots_build(crowd.builds_stations());
        let board = Switchboard::default();
        if let Some(chat) = chat_of(&game) {
            chat.listen(Arc::new(board.clone()));
            crowd.open_chat();
        }
        Ok(Fleet {
            hub,
            game,
            crowd,
            rivals,
            admins,
            board,
            drifters: HashMap::new(),
            ranked: Vec::new(),
            fields: HashMap::new(),
            arenas: HashMap::new(),
            raids: HashMap::new(),
            balls: Vec::new(),
            aboard: HashMap::new(),
            rockets: Vec::new(),
            mines: 0,
            r: Random::default(),
            state,
        })
    }

    fn save(&mut self, now: f64) {
        let text = self.crowd.save(now);
        let write = || -> std::io::Result<()> {
            if let Some(dir) = self.state.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let part = self.state.with_extension("json.tmp");
            std::fs::write(&part, text)?;
            std::fs::rename(&part, &self.state)
        };
        if let Err(e) = write() {
            self.game
                .log(&format!("   bots: could not save the state: {e}"));
        }
    }

    /// The players as the bots weigh them.
    fn watch(&mut self, hub: &Hub) {
        let mut all = HashMap::new();
        self.ranked.clear();
        let now = pytime::now();
        for p in std::iter::once(hub.main.clone()).chain(hub.players()) {
            if p.connected() {
                let (uid, rival) = rival(&p);
                all.insert(uid, rival);
                if !rival.untouchable {
                    let points = p.ranks.breakdown(&mut p.lock(), now);
                    self.ranked
                        .push((rival.company, num(&points["rankPoints"])));
                }
            }
        }
        *self.rivals.lock().unwrap_or_else(|e| e.into_inner()) = all;
    }

    /// The bots as the group windows show them.
    fn roll_call(&mut self) {
        let bots = self.crowd.bots.iter_mut().filter(|b| b.registered());
        let wings: Vec<Wingman> = bots.map(|b| b.wingman()).collect();
        *self.hub.wings.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(wings);
    }

    /// The lines whose time has come go to their chat room.
    async fn talk(&mut self, now: f64) {
        let lines = self.crowd.take_said();
        self.board.refresh(&self.crowd, now);
        if lines.is_empty() {
            return;
        }
        if let Some(chat) = chat_of(&self.game) {
            let lines = bot_chat::signed(&self.crowd, lines);
            bot_chat::deliver(&chat, lines).await;
        }
    }

    /// The group whose kills it shares: only one with a player on this map.
    fn tie(&self, i: usize, scene: &Scene) -> i64 {
        let squad = self.hub.groups().squad(self.crowd.bots[i].uid());
        let here = |u: &i64| !is_bot(*u) && scene.ship(PlayerId(*u as u64)).is_some();
        squad.filter(|s| s.2.iter().any(here)).map_or(0, |s| s.0)
    }

    fn field(&mut self, map: i64) -> Arc<Field> {
        if let Some(f) = self.fields.get(&map) {
            return f.clone();
        }
        let f = Arc::new(Field::new(&self.game, map));
        self.fields.insert(map, f.clone());
        f
    }

    /// The maps where players are.
    fn busy_maps(&self, hub: &Hub) -> Vec<i64> {
        let mut maps: Vec<i64> = std::iter::once(hub.main.clone())
            .chain(hub.players())
            .filter(|p| p.connected())
            .filter_map(|p| p.lock().d["position"]["mapId"].as_i64())
            .filter(|m| roamed(*m) && self.game.links.is_shared(*m))
            .collect();
        maps.sort_unstable();
        maps.dedup();
        maps
    }

    async fn step(&mut self, hub: &Hub, whole: bool, now: f64) {
        let mut heroes: Vec<i64> = self.arenas.keys().copied().collect();
        heroes.sort_unstable();
        for hero in heroes {
            self.arena_step(hero, now).await;
        }
        let mut maps = self.busy_maps(hub);
        maps.extend(self.aboard.values().map(|a| a.map).filter(|m| *m > 0));
        maps.sort_unstable();
        maps.dedup();
        let mut admins = Vec::new();
        for map in maps {
            let field = self.field(map);
            let (reply, scene) = oneshot::channel();
            if !field.handle.try_send(MapCmd::Scene { reply }) {
                self.fields.remove(&map);
                self.clear(map, &field, now);
                continue;
            }
            let Ok(scene) = scene.await else { continue };
            let players: Vec<Watcher> = scene
                .ships
                .iter()
                .filter(|s| self.crowd.pilot_of(s.player.0).is_none())
                .map(|s| Watcher {
                    uid: s.player.0 as i64,
                    name: s.name.clone(),
                    at: s.at,
                })
                .collect();
            if players.is_empty() {
                // Nobody watches: the bots go on without a ship, and the map can rest.
                self.drifters.remove(&map);
                self.clear(map, &field, now);
                continue;
            }
            self.dismiss(map, &field, now);
            self.look_around(map, &scene, &mut admins, now);
            if whole {
                let size = scene.size;
                let new = self.crowd.sync(map, &field.grounds, size, &players, now);
                for e in new {
                    self.join(map, &field, e);
                }
            }
            self.fly(map, &field, &scene, now).await;
        }
        *self.admins.lock().unwrap_or_else(|e| e.into_inner()) = admins;
        let sights =
            std::mem::take(&mut *self.hub.sights.lock().unwrap_or_else(|e| e.into_inner()));
        for (map, at, what) in sights {
            self.crowd.witness(map, at, None, &what, now);
        }
        self.rockets(now);
    }

    /// The administrators on this map, and the timetabled aliens that have just come.
    fn look_around(
        &mut self,
        map: i64,
        scene: &Scene,
        admins: &mut Vec<(i64, f64, f64)>,
        now: f64,
    ) {
        {
            let rivals = self.rivals.lock().unwrap_or_else(|e| e.into_inner());
            for s in &scene.ships {
                let admin = rivals
                    .get(&(s.player.0 as i64))
                    .is_some_and(|r| r.untouchable);
                if s.alive && admin {
                    admins.push((map, s.at.x, s.at.y));
                }
            }
        }
        let timetable = &self.game.world_data.cfg["maps"][map.to_string()]["scheduled"];
        let tips = timetable.as_array().into_iter().flatten();
        let tips: Vec<&str> = tips.filter_map(|e| e["tip"].as_str()).collect();
        if tips.is_empty() {
            return;
        }
        let here = scene
            .aliens
            .iter()
            .filter(|a| tips.contains(&a.tip.as_str()));
        let known = self.drifters.get(&map);
        for a in here.clone() {
            if known.is_some_and(|k| !k.contains(&a.id.0)) {
                let what = json!({"sub": "spawn", "name": a.name});
                self.crowd.witness(map, a.at, None, &what, now);
            }
        }
        let here = here.map(|a| a.id.0).collect();
        self.drifters.insert(map, here);
    }

    // ------------------------------------------------------------ the players' matches
    fn show_matches(&self, hub: &Hub, now: f64) {
        let rows = self.crowd.match_rows(Team::Deathmatch, now);
        *hub.matches.lock().unwrap_or_else(|e| e.into_inner()) = rows;
        let rows = self.crowd.match_rows(Team::Sector, now);
        *hub.sectors.lock().unwrap_or_else(|e| e.into_inner()) = rows;
    }

    fn obey(&mut self, order: Order, now: f64) {
        match order {
            Order::Stop(_) => {}
            Order::Take {
                sectors,
                running,
                map,
                mid,
                reply,
            } => {
                let team = if sectors {
                    Team::Sector
                } else {
                    Team::Deathmatch
                };
                let key = (team, map, mid);
                let _ = reply.send(if running {
                    self.crowd.playing(&key, now)
                } else {
                    self.crowd.take_lobby(&key, now)
                });
            }
            Order::Pick {
                companies,
                levels,
                level,
                mut taken,
                reply,
            } => {
                let mut out = Vec::new();
                for company in companies {
                    let pick = self
                        .crowd
                        .pick_pilot_for(company, levels, level, &taken, now);
                    if let Some(p) = pick {
                        taken.push(p.uid);
                        out.push(p);
                    }
                }
                let _ = reply.send(out);
            }
            Order::Draft { game, taken } => {
                if let Some((map, mid, start)) = taken {
                    self.crowd.drop_match(&(Team::Sector, map, mid), start);
                }
                self.draft(game, now);
            }
            Order::Raid { hero, plan, tell } => self.raid(hero, &plan, tell, now),
            Order::Carries { hero, beacon } => self.crowd.carries(hero, beacon),
            Order::Ball { hero, ball } => {
                self.balls.retain(|b| b.0 != hero);
                self.balls.extend(ball.map(|b| (hero, b)));
            }
            Order::Field { hero, handle } => {
                let map = self.arenas.get(&hero).map(|a| a.map);
                if let Some(map) = map {
                    let field = Field::of(&self.game, map, handle);
                    self.fields.insert(place_of(hero), Arc::new(field));
                }
            }
        }
    }

    /// The raids, the ball, and how many pilots could steal a beacon now.
    fn contests(&mut self, hub: &Hub, now: f64) {
        let ctb = &self.game.ctb;
        let maps = [1, 2, 3].map(|c| lo_game::ctb::CtbData::x2(c).unwrap_or(0));
        let n = deliverers(&self.crowd, &maps, ctb.min_level(), now);
        *hub.thieves.lock().unwrap_or_else(|e| e.into_inner()) = Some(n);
        self.balls.retain(|b| b.1.hits.strong_count() > 0);
        self.crowd.contests.ball = self.balls.first().map(|(_, b)| Ball {
            id: beacons::alien(b).0,
            map: b.map,
            owner: b.owner,
        });
        // the player left the map or the game
        let gone = self.raids.iter().filter(|r| r.1.is_closed());
        let gone: Vec<i64> = gone.map(|r| *r.0).collect();
        for hero in gone {
            self.crowd.end_raid(hero, now);
            self.raids.remove(&hero);
        }
        self.crowd.close_raids(now);
        self.tell_raids();
    }

    fn tell_raids(&mut self) {
        for (hero, news) in self.crowd.raid_news() {
            let over = news == RaidNews::Over;
            if let RaidNews::Taken { uid, .. } = &news
                && let Some(i) = self.crowd.pilot_of(*uid as u64)
            {
                self.crowd.bots[i].refit = true;
            }
            if let Some(t) = self.raids.get(&hero) {
                let _ = t.send(news);
            }
            if over {
                self.raids.remove(&hero);
            }
        }
    }

    fn raid(
        &mut self,
        hero: i64,
        plan: &RaidPlan,
        tell: mpsc::UnboundedSender<RaidNews>,
        now: f64,
    ) {
        self.crowd.end_raid(hero, now);
        self.tell_raids();
        for i in self.crowd.start_raid(hero, plan, now) {
            if let Some(from) = self.aboard.get(&i).map(|a| a.map) {
                let field = self.field(from);
                self.leave(i, &field);
            }
            self.raids.insert(hero, tell.clone());
        }
        self.tell_raids();
    }

    /// Its hits push the ball for its company.
    fn ball_hit(&self, i: usize, target: u64, damage: i64, now: f64) {
        let company = self.crowd.bots[i].company();
        beacons::hit(&self.balls, target, company, damage, now);
    }

    fn draft(&mut self, game: Shared, now: f64) {
        let (hero, map, sides, player, bots, hold) = {
            let g = open(&game);
            let (sides, bots) = (g.companies(), g.pilots());
            (g.hero(), g.map(), sides, g.hero_name(), bots, g.hold(now))
        };
        self.disband(hero, now);
        let mut pilots = Vec::new();
        for bot in &bots {
            let Some(i) = self.crowd.pilot_of(bot.uid as u64) else {
                continue;
            };
            if let Some(from) = self.aboard.get(&i).map(|a| a.map) {
                let field = self.field(from);
                self.leave(i, &field);
            }
            let side = bots
                .iter()
                .filter(|b| b.company == bot.company && b.uid != bot.uid);
            let mut mates: Vec<String> = side.map(|b| b.name.clone()).take(8).collect();
            if bot.company == sides[0] {
                mates.push(player.clone());
            }
            self.crowd.draft(i, map, hold, Draft { hero, mates }, now);
            pilots.push(i);
        }
        let battle = {
            let g = open(&game);
            Battle {
                map,
                hero,
                spawns: sides.iter().map(|c| g.spawn(*c)).collect(),
                sides,
                radius: g.radius(),
                front: g.front(),
                attack_at: f64::INFINITY,
                pilots: pilots.clone(),
                ..Battle::default()
            }
        };
        self.crowd.battles.insert(hero, battle);
        let arena = Arena {
            game,
            map,
            pilots,
            repair: 0.0,
        };
        self.arenas.insert(hero, arena);
    }

    /// The match is over: its bots go home (`release`).
    fn disband(&mut self, hero: i64, now: f64) {
        let Some(a) = self.arenas.remove(&hero) else {
            return;
        };
        let place = place_of(hero);
        if let Some(field) = self.fields.remove(&place) {
            for i in self.on(place) {
                self.leave(i, &field);
            }
        }
        self.crowd.battles.remove(&hero);
        for i in a.pilots {
            self.dismiss_pilot(i, &a.game, a.map, now);
        }
    }

    /// `release_bots`: home, with its result.
    fn dismiss_pilot(&mut self, i: usize, game: &Shared, map: i64, now: f64) {
        let (uid, company) = (self.crowd.bots[i].uid(), self.crowd.bots[i].company());
        let (score, winner, mode) = {
            let g = open(game);
            (g.score(uid), g.winner(), g.mode())
        };
        let result = json!({"kills": score.0, "deaths": score.1, "won": winner == Some(company), "mode": mode});
        let event = if mode == "sc" { "sc_done" } else { "tdm_done" };
        self.crowd.release(i, map, event, result, now);
    }

    /// Its company has no ticket left: the others play on without it.
    fn send_home(&mut self, hero: i64, out: &[i64], field: &Field, now: f64) {
        let Some(a) = self.arenas.get_mut(&hero) else {
            return;
        };
        let bots = &self.crowd.bots;
        let lost = |i: &usize| out.contains(&bots[*i].company());
        let gone: Vec<usize> = a.pilots.iter().copied().filter(lost).collect();
        a.pilots.retain(|i| !gone.contains(i));
        let (game, map) = (a.game.clone(), a.map);
        for i in gone {
            self.leave(i, field);
            self.dismiss_pilot(i, &game, map, now);
            if let Some(b) = self.crowd.battles.get_mut(&hero) {
                b.pilots.retain(|p| *p != i);
            }
        }
    }

    /// The ships of a match: those that come back, and what each does.
    async fn arena_step(&mut self, hero: i64, now: f64) {
        let Some(a) = self.arenas.get(&hero) else {
            return;
        };
        // the session is gone, or it closed the match
        let over = Arc::strong_count(&a.game) == 1 || open(&a.game).over();
        if over {
            return self.disband(hero, now);
        }
        let place = place_of(hero);
        let Some(field) = self.fields.get(&place).cloned() else {
            return;
        };
        let (reply, scene) = oneshot::channel();
        if !field.handle.try_send(MapCmd::Scene { reply }) {
            return;
        }
        let Ok(scene) = scene.await else { return };
        let out = self.arenas.get(&hero).map(|a| open(&a.game).out());
        if let Some(out) = out.filter(|o| !o.is_empty()) {
            self.send_home(hero, &out, &field, now);
        }
        self.home_repair(hero, &field, &scene, now);
        let spot = self.game.settings.level("on_spot_protection") as f64;
        let Some(a) = self.arenas.get(&hero) else {
            return;
        };
        let (game, pilots) = (a.game.clone(), a.pilots.clone());
        let online = pilots.iter().map(|i| &self.crowd.bots[*i]);
        let online = online.filter(|b| b.online).map(|b| b.uid()).collect();
        let mut new = Vec::new();
        {
            let mut g = open(&game);
            g.set_online(online);
            let roster = g.roster(now);
            for i in &pilots {
                let b = &self.crowd.bots[*i];
                let uid = b.uid();
                if roster.contains(&uid) && !self.aboard.contains_key(i) {
                    let at = g.arrival(b.company(), &mut self.r);
                    new.push((*i, at, g.protection(uid, spot, now)));
                }
            }
            if let Some(b) = self.crowd.battles.get_mut(&hero) {
                (b.over, b.attack_at, b.front) = (g.over(), g.attack_at(), g.front());
                let fell = |i: &&usize| g.score(self.crowd.bots[**i].uid()).1 > 0;
                b.fell = pilots.iter().filter(fell).copied().collect();
            }
        }
        for i in self.on(place) {
            if !self.crowd.bots[i].online {
                self.leave(i, &field);
            }
        }
        let source = if self
            .crowd
            .battles
            .get(&hero)
            .is_some_and(|b| b.front.is_some())
        {
            "sector_control"
        } else {
            "team_deathmatch"
        };
        for (i, at, sec) in new {
            let grounds = &field.grounds;
            let mut e = self.crowd.embark(i, at, grounds, scene.size, now);
            e.protection = 0.0;
            let player = PlayerId(e.uid as u64);
            self.join(place, &field, e);
            // unlike a pilot's repair, a shot does not end it
            field.handle.try_send(MapCmd::Effect {
                player: Some(player),
                alien: None,
                kind: "immune_until".to_string(),
                sec,
                value: json!(1),
                source: Some(source.to_string()),
            });
        }
        self.fly(place, &field, &scene, now).await;
    }

    /// The start areas repair the hulls of their company, once a second.
    fn home_repair(&mut self, hero: i64, field: &Field, scene: &Scene, now: f64) {
        let Some(a) = self.arenas.get_mut(&hero) else {
            return;
        };
        let g = open(&a.game);
        let hp = g.home_repair();
        if hp <= 0.0 || now < a.repair {
            return;
        }
        let late = if a.repair > 0.0 { now - a.repair } else { 0.0 };
        a.repair = now + 1.0;
        let hp = (hp * (late + 1.0).min(3.0)) as i64;
        for s in scene.ships.iter().filter(|s| s.alive && s.hp < s.max_hp) {
            if s.player.0 as i64 == hero {
                continue;
            }
            let (x, y) = g.spawn(s.faction);
            if s.at.distance(Pos::new(x, y)) <= g.radius() {
                field.handle.try_send(MapCmd::Refill {
                    player: s.player,
                    hp,
                    shield: 0,
                });
            }
        }
    }

    /// A ship of a match hit another, or was destroyed.
    fn arena_told(&mut self, i: usize, place: i64, msg: &SessionMsg, now: f64) -> bool {
        let Some(game) = self.arenas.get(&-place).map(|a| a.game.clone()) else {
            return false;
        };
        let me = self.crowd.bots[i].uid();
        match msg {
            SessionMsg::Packets(packets) => {
                let mut g = open(&game);
                for p in packets.iter().filter(|p| p.class == "AttackHitCommand") {
                    let id = |k: &str| p.data[k].as_i64().unwrap_or(0);
                    let (from, to) = (id("attackerId"), id("victimId"));
                    // each hit once: told by its victim, the player's by who fired
                    if to == me || from == me && to == g.hero() {
                        g.hit(from, to, id("damage"));
                    }
                }
                false
            }
            SessionMsg::Died { killer, .. } => {
                let by = killer.map(|k| k.0 as i64);
                open(&game).bot_fell(me, by, &mut self.r, now);
                self.crowd.drafted_fell(i, now);
                let field = self.field(place);
                self.leave(i, &field);
                true
            }
            // in Team Deathmatch no reward for a bot of the match
            SessionMsg::PlayerKilled { victim_uid, .. } => {
                !open(&game).pays() && self.crowd.pilot_of(*victim_uid).is_some()
            }
            _ => false,
        }
    }

    // ------------------------------------------------------------ coming and going
    fn join(&mut self, map: i64, field: &Field, e: Entrance) {
        let player = PlayerId(e.uid as u64);
        let (out, inbox) = mpsc::unbounded_channel();
        let h = &field.handle;
        // First its look: those near must not see a ship without one.
        self.dress(field, &e, 0);
        h.try_send(MapCmd::Join {
            ship: lo_world::ShipSnapshot {
                player,
                name: e.name.clone(),
                map: map as i32,
                pos: e.at,
                speed: e.speed,
                hp: e.hp,
                shield: e.shield,
                faction: e.company as i32,
            },
            out,
        });
        h.try_send(MapCmd::ShipLoot {
            player,
            loot: e.ship.clone(),
        });
        self.protect(field, &e);
        if e.protection > 0.0 {
            h.try_send(MapCmd::Respawn {
                player,
                pos: e.at,
                hp: e.hp,
                shield: e.shield,
                protection_sec: e.protection,
            });
        }
        let ship = Aboard {
            map,
            player,
            inbox,
            stance: Stance::default(),
            clan: e.clan,
            company: (e.company - 1).clamp(0, 2) as usize,
            cloaked: false,
            group: 0,
        };
        self.aboard.insert(e.bot, ship);
    }

    fn protect(&self, field: &Field, e: &Entrance) {
        let player = PlayerId(e.uid as u64);
        field.handle.try_send(MapCmd::Defense {
            player,
            defense: Box::new(Defense {
                max_hp: e.max_hp,
                max_shield: e.max_shield,
                hp: e.hp,
                shield: e.shield,
                absorb: e.absorb,
                evasion: e.evasion,
                base_hp: e.max_hp,
                laser_taken: e.guard.laser_taken,
                damage_taken: e.guard.damage_taken,
                shield_damage_taken: e.guard.shield_damage_taken,
                mirror: e.guard.mirror,
                absorb_hp: e.guard.absorb_hp,
                reflect: e.guard.reflect,
                undying: e.guard.undying,
                last_stand: e.guard.last_stand,
                shell: Some(self.crowd.bots[e.bot].shell()),
                ..Defense::default()
            }),
        });
    }

    /// How the others see it.
    fn dress(&self, field: &Field, e: &Entrance, group: i64) {
        let player = PlayerId(e.uid as u64);
        let relations = if e.clan == 0 {
            Vec::new()
        } else {
            self.game.clans().relations(e.clan, pytime::now())
        };
        let settings = &self.game.settings;
        field.handle.try_send(MapCmd::Look {
            player,
            look: self.look(e),
            hidden: self.crowd.is_cloaked(e.bot),
            ties: lo_world::Ties {
                clan: e.clan,
                relations,
                group,
            },
            share: lo_world::share::ShareRules {
                tag: settings.switch("tag"),
                split: settings.switch("group_split"),
            },
        });
    }

    /// How its ship, its title and its drones look (`bot/appearance.py`).
    fn look(&self, e: &Entrance) -> Vec<OutPacket> {
        let b = &self.crowd.bots[e.bot];
        let stage = match b.outfit_lasers() {
            12.. => 3,
            6.. => 2,
            _ => 1,
        };
        let done = b.k["gate"]["done"].as_array();
        let done = |gate: &str| done.is_some_and(|d| d.iter().any(|g| g == gate));
        let rings = lo_game::login_markers::RINGS.iter();
        let rings: i64 = rings.filter(|r| done(r.0)).map(|r| r.1).sum();
        let (modifiers, running) = b.ability_looks(pytime::now());
        let create = json!({
            "userId": e.uid, "typeId": b.look(), "expansionStage": stage, "clanTag": b.clan_tag(), "userName": e.name, "x": 0, "y": 0,
            "factionId": e.company, "clanId": e.clan, "dailyRank": self.crowd.rank(e.bot, &self.ranked), "warnBox": false,
            "clanDiplomacy": {"_": "ClanRelationModule", "type": 0}, "galaxyGatesDone": rings, "useSystemFont": false,
            "npc": false, "cloaked": false, "motherShipId": 0, "positionIndex": 0, "designSet": "", "modifier": modifiers,
            "minimapStrategyModule": {"_": "MinimapStrategyModule", "minimapStrategy": 0}, "specialNpcType": "",
        });
        let mut out = vec![packet("ShipCreateCommand", create)];
        if let Some(beacon) = self.crowd.stolen_by(e.bot) {
            let held = json!({"userId": e.uid, "beaconId": beacon});
            out.push(packet("CTBBeaconCapturedCommand", held));
        }
        if let Some(title) = b.title() {
            let id = self.game.achievement.title_id(title);
            out.push(self.line(&format!("0|n|t|{}|{id}|{title}", e.uid)));
        }
        let drones = b.drone_sequence();
        if !drones.is_empty() {
            let (table, level) = (&self.game.items.e["drones"], b.drone_level());
            let worn = drones.iter().zip(b.drone_ids());
            let body: Vec<String> = worn
                .map(|(d, (design, extra))| {
                    format!(
                        "{}|{level}|{design}|{extra}",
                        num(&table[*d]["type"]) as i64
                    )
                })
                .collect();
            let formation = b.k["formation"].as_str().unwrap_or_default();
            let formation = lo_bots::appearance::formation_id(formation);
            let line = format!("0|n|d|{}|{formation}|{}", e.uid, body.join("|"));
            out.push(self.line(&line));
        }
        out.extend(running.into_iter().map(|(n, d)| self.message(&n, d)));
        out
    }

    /// A message of `lo-bots`: a command, or an old text.
    fn message(&self, name: &str, data: Value) -> OutPacket {
        match data.as_str() {
            Some(text) if name == lo_bots::ship::ability::LINE => self.line(text),
            _ => packet(name, data),
        }
    }

    fn line(&self, text: &str) -> OutPacket {
        let (name, fields) = self.game.items.legacy(text);
        packet(name, fields)
    }

    fn leave(&mut self, i: usize, field: &Field) {
        if let Some(a) = self.aboard.remove(&i) {
            field.handle.try_send(MapCmd::Leave {
                player: a.player,
                left: None,
            });
        }
    }

    /// Every bot leaves the map.
    fn clear(&mut self, map: i64, field: &Field, now: f64) {
        for i in self.on(map) {
            self.crowd.disembody(i, map, &field.grounds, now);
            self.leave(i, field);
        }
    }

    /// Those that logged off, died or were sent elsewhere.
    fn dismiss(&mut self, map: i64, field: &Field, now: f64) {
        for i in self.on(map) {
            if !self.crowd.belongs(i, map, now) {
                self.crowd.disembody(i, map, &field.grounds, now);
                self.leave(i, field);
            }
        }
    }

    fn on(&self, map: i64) -> Vec<usize> {
        let here = self.aboard.iter().filter(|(_, a)| a.map == map);
        let mut here: Vec<usize> = here.map(|a| *a.0).collect();
        here.sort_unstable();
        here
    }

    // ------------------------------------------------------------ what the map says
    fn hear(&mut self, now: f64) {
        let mut ships: Vec<usize> = self.aboard.keys().copied().collect();
        ships.sort_unstable();
        for i in ships {
            while let Some(msg) = self
                .aboard
                .get_mut(&i)
                .and_then(|a| a.inbox.try_recv().ok())
            {
                self.told(i, msg, now);
            }
        }
    }

    fn told(&mut self, i: usize, msg: SessionMsg, now: f64) {
        let Some((me, map)) = self.aboard.get(&i).map(|a| (a.player.0, a.map)) else {
            return;
        };
        if map < 0 && self.arena_told(i, map, &msg, now) {
            return;
        }
        match msg {
            SessionMsg::Packets(packets) => {
                for p in packets {
                    if p.class == "AttackHitCommand"
                        && p.data["victimId"].as_u64() == Some(me)
                        && let Some(by) = p.data["attackerId"].as_u64().filter(|b| *b != me)
                    {
                        self.crowd.bot_hit(i, by, now);
                        let laser = p.data["attackType"]["attackTypeValue"] == LASER;
                        let damage = p.data["damage"].as_i64().unwrap_or(0);
                        self.crowd.bot_wounded(i, by, damage, laser);
                    }
                }
            }
            SessionMsg::Damaged { hp, shield } => self.crowd.bot_hull(i, hp, shield, now),
            SessionMsg::Saved { last_stand } => self.crowd.bot_saved(i, last_stand, now),
            SessionMsg::Died {
                killer,
                killer_name,
                cause,
                ..
            } => {
                let by = killer.map(|k| k.0);
                self.crowd.raider_fell(i, now);
                self.tell_raids();
                self.crowd
                    .bot_destroyed(i, by, &killer_name, cause != 0, now);
                let field = self.field(map);
                self.leave(i, &field);
            }
            SessionMsg::PlayerKilled {
                victim_uid,
                victim_name,
                victim_loot,
                ..
            } => {
                self.crowd
                    .pilot_killed(i, victim_uid, &victim_name, &victim_loot, now);
            }
            SessionMsg::Reward(d) => self.rewarded(i, map, d, now),
            _ => {}
        }
    }

    fn rewarded(&mut self, i: usize, map: i64, d: lo_world::RewardDelta, now: f64) {
        let Some((name, alien)) = d.alien else {
            return;
        };
        let boss = name.contains("Boss") || name.contains("Uber") || alien["boss"] == true;
        if let Some(at) = d.at.filter(|_| boss && d.part.own) {
            self.crowd.boss_killed(i, map, at, &name, now);
        }
        let tip = alien["tip"].as_str().unwrap_or_default().to_string();
        let (part, reward) = (d.part, &alien["reward"]);
        let share = part.share as f64 / part.ratio.max(1e-9);
        self.crowd
            .alien_killed(i, &tip, reward, share, part.own, now);
        // by damage the box goes to who dealt the most, in a group to who destroyed it
        let box_too = part.cargo && (part.own || part.ratio < 1.0);
        let Some(at) = d.at.filter(|_| box_too) else {
            return;
        };
        let cargo = self.crowd.cargo_of(i, &tip);
        if cargo.is_empty() {
            return;
        }
        let cargo: serde_json::Map<String, Value> = cargo
            .into_iter()
            .map(|(t, n)| (t.to_string(), json!(n)))
            .collect();
        let owner = self.aboard.get(&i).map(|a| a.player);
        let handle = self.field(map).handle.clone();
        let combat = &self.game.world_data.cfg["combat"];
        let item = Placed::Box {
            tip: "FROM_SHIP".to_string(),
            life: num(&combat["box_life_sec"]),
            load: json!({"cargo": cargo, "extra": {}}),
            tag: owner.filter(|_| self.game.settings.switch("cargo_ownership")),
            only: None,
        };
        handle.try_send(MapCmd::Place {
            delay: num(&combat["box_delay_sec"]),
            pos: Pos::new(at.x.trunc(), at.y.trunc()),
            item,
        });
    }

    // ------------------------------------------------------------ what the bots do
    async fn fly(&mut self, map: i64, field: &Field, scene: &Scene, now: f64) {
        let battle = (map < 0).then_some(-map);
        let real = battle.and_then(|h| self.arenas.get(&h)).map(|a| a.map);
        let view = View {
            map: real.unwrap_or(map),
            battle,
            now,
            scene,
            grounds: &field.grounds,
            lairs: &field.lairs,
        };
        let acts = self.crowd.look(&view);
        for i in self.on(map) {
            if self.crowd.bots[i].refit {
                self.refit(i, field, scene);
            }
            self.stand(i, field, scene, now);
        }
        for (i, acts) in acts {
            for act in acts {
                self.act(i, field, &view, act).await;
            }
        }
    }

    /// New equipment: its values change at once, its look for those who meet it later.
    fn refit(&mut self, i: usize, field: &Field, scene: &Scene) {
        let mut e = self.crowd.outfitted(i);
        let player = PlayerId(e.uid as u64);
        if let Some(s) = scene.ship(player) {
            (e.hp, e.shield) = (s.hp.min(e.max_hp), s.shield.min(e.max_shield));
        }
        let speed = e.speed;
        field.handle.try_send(MapCmd::Speed { player, speed });
        self.protect(field, &e);
        let look = self.look(&e);
        field.handle.try_send(MapCmd::NextLook { player, look });
    }

    /// The zone around its ship and its fight, when they change.
    fn stand(&mut self, i: usize, field: &Field, scene: &Scene, now: f64) {
        let fighting = self.crowd.in_fight(i, now);
        let cloaked = self.crowd.is_cloaked(i);
        let group = self.tie(i, scene);
        let clan = self.crowd.bots[i].clan();
        let same = |a: &Aboard| a.cloaked == cloaked && a.group == group && a.clan == clan;
        if self.aboard.get(&i).is_some_and(|a| !same(a)) {
            let e = self.crowd.outfitted(i);
            self.dress(field, &e, group);
        }
        let Some(a) = self.aboard.get_mut(&i) else {
            return;
        };
        let Some(ship) = scene.ship(a.player) else {
            return;
        };
        (a.cloaked, a.group, a.clan) = (cloaked, group, clan);
        let zones = field.zones[a.company].iter();
        let stance = Stance {
            peace: zones
                .into_iter()
                .find(|z| z.holds(ship.at.x, ship.at.y, 0.0))
                .copied(),
            fighting,
            cloaked,
            gone: false,
            clan: a.clan,
            zones: field.guarded[a.company].clone(),
        };
        if a.stance != stance {
            a.stance = stance.clone();
            let player = a.player;
            field.handle.try_send(MapCmd::Stance { player, stance });
        }
    }

    async fn act(&mut self, i: usize, field: &Field, view: &View<'_>, act: Act) {
        let Some(player) = self.aboard.get(&i).map(|a| a.player) else {
            return;
        };
        let map = view.battle.map_or(view.map, place_of);
        let (now, scene) = (view.now, view.scene);
        let h = &field.handle;
        let uid = player.0;
        let show = |p: OutPacket| {
            h.try_send(MapCmd::Mirror {
                player,
                packets: vec![p],
            });
        };
        match act {
            Act::Fly(to) => {
                h.try_send(MapCmd::Move {
                    player,
                    to: Pos::new(to.x.trunc(), to.y.trunc()),
                    from: None,
                });
            }
            Act::Leave => {
                self.crowd.left(i, &field.grounds, now);
                self.leave(i, field);
            }
            Act::Laser {
                target,
                color,
                damage,
                ammo,
                hit,
            } => {
                show(packet(
                    "AttackLaserRunCommand",
                    json!({"attackerId": uid, "targetId": target, "laserColor": color, "isDiminishedBySkillShield": false,
                           "skilledLaser": false, "visualType": 0}),
                ));
                if hit {
                    self.ball_hit(i, target, damage, now);
                    strike(h, player, target, damage, LASER, ammo);
                } else {
                    let (name, fields) = lo_game::shot::missed_msg(target as i64, i64::from(LASER));
                    show(packet(&name, fields));
                }
            }
            Act::Cease => show(packet("AttackAbortLaserCommand", json!({"uid": uid}))),
            Act::Rocket {
                target,
                kind,
                damage,
                ammo,
                hit,
                delay,
            } => self.rockets.push(Flying {
                at: now + delay,
                shown: false,
                bot: i,
                map,
                target,
                kind,
                damage,
                ammo,
                hit,
            }),
            Act::Mine(loot) => self.lay(field, player, loot),
            Act::Show(name, data) => {
                let p = self.message(&name, data);
                // A repair pod is not a ship: those near get it as it is.
                if name.starts_with("Asset") {
                    let packets = vec![p];
                    h.try_send(MapCmd::Others { player, packets });
                } else {
                    show(p);
                }
            }
            Act::Later(delay, name, data) => {
                let h = h.clone();
                let packets = vec![self.message(&name, data)];
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs_f64(delay)).await;
                    h.try_send(MapCmd::Mirror { player, packets });
                });
            }
            Act::Blast {
                target,
                damage,
                hull,
            } => {
                self.ball_hit(i, target, damage, now);
                let target = EntityId(target);
                h.try_send(MapCmd::Pvp { target });
                let (reply, _) = oneshot::channel();
                let blow = Blow {
                    damage,
                    attack_type: LASER,
                    hull_only: hull,
                    pierce: if hull { 1.0 } else { 0.0 },
                    ..Blow::default()
                };
                h.try_send(MapCmd::Strike {
                    player,
                    target,
                    blow,
                    reply,
                });
            }
            Act::Beam {
                target,
                damage,
                kind,
                cannon,
                ammo,
                shield,
            } => {
                self.ball_hit(i, target, damage, now);
                let target = EntityId(target);
                h.try_send(MapCmd::Pvp { target });
                let (reply, _) = oneshot::channel();
                let blow = Blow {
                    damage,
                    attack_type: kind,
                    split: shield.then_some((damage, 0)),
                    cannon,
                    ammo,
                    ..Blow::default()
                };
                h.try_send(MapCmd::Strike {
                    player,
                    target,
                    blow,
                    reply,
                });
            }
            Act::Jam(sec) => {
                h.try_send(MapCmd::Jam { player, sec });
            }
            Act::Suffer { target, damage } => {
                h.try_send(MapCmd::Damage {
                    player: PlayerId(target),
                    amount: damage,
                });
            }
            Act::Mend { target, hp, shield } => {
                let alien = EntityId(target);
                let player = PlayerId(target);
                h.try_send(if scene.alien(alien).is_some() {
                    MapCmd::ShieldBack {
                        alien,
                        amount: shield,
                    }
                } else if self.crowd.pilot_of(target).is_some() {
                    MapCmd::Refill { player, hp, shield }
                } else {
                    MapCmd::Mend { player, hp, shield }
                });
            }
            Act::Afflict {
                target,
                kind,
                sec,
                value,
                source,
            } => {
                let alien = Some(EntityId(target)).filter(|a| scene.alien(*a).is_some());
                h.try_send(match alien.filter(|_| kind == "shot_disrupted") {
                    Some(alien) => MapCmd::Afflict {
                        player,
                        alien,
                        kind: kind.into(),
                        sec,
                        value: json!(0),
                        source,
                        extra: serde_json::Map::from_iter([("interval".to_string(), value)]),
                    },
                    None => MapCmd::Effect {
                        player: alien.is_none().then_some(PlayerId(target)),
                        alien,
                        kind: kind.into(),
                        sec,
                        value,
                        source: Some(source),
                    },
                });
            }
            Act::Help(whom) => {
                let whom = whom.map(PlayerId);
                h.try_send(MapCmd::Help { player, whom });
            }
            Act::Draw(radius) => {
                h.try_send(MapCmd::DrawFire { player, radius });
            }
            Act::Jump(to) => {
                h.try_send(MapCmd::Teleport { player, to });
                show(packet(
                    "MoveCommand",
                    json!({"userId": uid, "x": to.x as i64, "y": to.y as i64, "timeToTarget": 0}),
                ));
            }
            Act::Heal { hp, shield } => {
                h.try_send(MapCmd::Refill { player, hp, shield });
            }
            Act::Take {
                hash,
                seen,
                left,
                haul,
            } => {
                let (reply, taken) = oneshot::channel();
                h.try_send(MapCmd::TakeItem {
                    player,
                    hash: hash.clone(),
                    seen,
                    left,
                    reply,
                });
                if taken.await == Ok(true) {
                    let tip = scene.boxes.iter().find(|b| b.hash == hash);
                    if let Some(b) = tip {
                        self.again(map, field, &b.tip, &haul, scene.size);
                    }
                    self.crowd.box_taken(i, &haul);
                }
            }
            Act::Harvest(hash) => {
                let (reply, mined) = oneshot::channel();
                h.try_send(MapCmd::HarvestOre {
                    player,
                    hash,
                    reply,
                });
                if let Ok(Some(kind)) = mined.await {
                    self.grow(field, map, kind, scene.size);
                    self.crowd.box_taken(i, &Haul::Palladium);
                }
            }
        }
    }

    fn lay(&mut self, field: &Field, player: PlayerId, loot: String) {
        let rules = &self.game.items.e["combat_items"];
        self.mines += 1;
        let order = lo_world::mines::MineOrder {
            player,
            hash: format!("M{}_{}", player.0, self.mines),
            cfg: rules["mines"][&loot].clone(),
            loot,
            rule: rules["mine"].clone(),
            damage: 1.0,
            radius: num(&rules["mine"]["explosion"]),
            own: false,
            looks: (false, false),
        };
        let (reply, _) = oneshot::channel();
        field.handle.try_send(MapCmd::LayMine {
            order: Box::new(order),
            reply,
        });
    }

    /// The rockets that leave, and those that arrive.
    fn rockets(&mut self, now: f64) {
        let flight = num(&self.game.world_data.cfg["combat"]["rocket_flight_sec"]);
        let (due, later): (Vec<_>, Vec<_>) = self.rockets.drain(..).partition(|r| r.at <= now);
        self.rockets = later;
        for mut r in due {
            // Those of a ship that is gone do not hit.
            let ship = self.aboard.get(&r.bot).filter(|a| a.map == r.map);
            let Some(player) = ship.map(|a| a.player) else {
                continue;
            };
            let field = self.field(r.map);
            if r.shown {
                self.ball_hit(r.bot, r.target, r.damage, now);
                strike(&field.handle, player, r.target, r.damage, ROCKET, r.ammo);
                continue;
            }
            let way = if r.hit { "H" } else { "M" };
            let line = format!("0|v|{}|{}|{way}|{}|0|0", player.0, r.target, r.kind);
            field.handle.try_send(MapCmd::Mirror {
                player,
                packets: vec![self.line(&line)],
            });
            if r.hit {
                r.shown = true;
                r.at = now + flight;
                self.rockets.push(r);
            }
        }
    }

    // ------------------------------------------------------------ what comes back
    /// A new box elsewhere, for the kinds that come back.
    fn again(&mut self, map: i64, field: &Field, tip: &str, haul: &Haul, size: (f64, f64)) {
        let game = self.game.clone();
        let mut load = Value::Null;
        let delay = match haul {
            Haul::Bonus => self.r.uniform(30.0, 60.0),
            Haul::Keyed(kind) if game.loot.comes_back(kind) => {
                game.loot.respawn_delay(kind, &mut self.r)
            }
            Haul::Event(spec) => {
                let every = &spec["renew_sec"];
                let (Some(a), Some(b)) = (every[0].as_f64(), every[1].as_f64()) else {
                    return;
                };
                load = json!({"event": spec});
                self.r.uniform(a, b)
            }
            _ => return,
        };
        let item = Placed::Box {
            tip: tip.to_string(),
            life: 0.0,
            load,
            tag: None,
            only: None,
        };
        let delay = delay * game.settings.multiplier("box_respawn", None);
        let pos = self.free_spot(map, field, size);
        field.handle.try_send(MapCmd::Place { delay, pos, item });
    }

    /// `random_spot`: away from the protected zones and the walls.
    fn free_spot(&mut self, map: i64, field: &Field, (w, h): (f64, f64)) -> Pos {
        const MARGIN: f64 = 700.0;
        for _ in 0..50 {
            let x = self.r.uniform(600.0, w - 600.0).trunc();
            let y = self.r.uniform(600.0, h - 600.0).trunc();
            let zones = field.guarded.iter().flat_map(|z| z.iter());
            let held = zones.into_iter().any(|z| z.holds(x, y, MARGIN));
            if !held && !self.game.links.layout.blocked(map, x, y, 300.0) {
                return Pos::new(x, y);
            }
        }
        Pos::new((w / 2.0).trunc(), (h / 2.0).trunc())
    }

    /// The Palladium grows again in its fog.
    fn grow(&mut self, field: &Field, map: i64, type_id: i64, size: (f64, f64)) {
        let game = self.game.clone();
        let every = &game.items.e["ores"]["respawn_sec"];
        let delay = self.r.uniform(num(&every[0]), num(&every[1]))
            * game.settings.multiplier("ore_respawn", None);
        let layout = &game.links.layout;
        let spot = layout.of(map).get("palladium").and_then(|f| {
            let v = |i: usize| num(&f["area"][i]);
            let area = (v(0), v(1), v(2), v(3));
            layout.free_spot(map, area, lo_game::map_layout::SHIP_PAD, 40, &mut self.r)
        });
        let pos = match spot {
            Some((x, y)) => Pos::new(x as f64, y as f64),
            None => self.free_spot(map, field, size),
        };
        let item = Placed::Ore {
            type_id,
            loot: lo_bots::palladium::LOOT.to_string(),
            home: pos,
        };
        field.handle.try_send(MapCmd::Place { delay, pos, item });
    }
}

fn strike(h: &MapHandle, player: PlayerId, target: u64, damage: i64, kind: i32, ammo: String) {
    let target = EntityId(target);
    h.try_send(MapCmd::Pvp { target });
    let (reply, _) = oneshot::channel();
    h.try_send(MapCmd::Strike {
        player,
        target,
        blow: Blow {
            damage,
            attack_type: kind,
            ammo,
            ..Blow::default()
        },
        reply,
    });
}

/// `hero_power`: a rough idea of a player's strength.
fn rival(p: &crate::Player) -> (i64, Rival) {
    let mut d = p.lock();
    let (points, evasion, lens) = p.particle.shell(&mut d, ELEMENTS.map(|e| e.0));
    let items = &p.items.e;
    let lasers = ship_lasers(&d, &p.lasers);
    let lasers: f64 = lasers
        .iter()
        .map(|l| num(&items["lasers"][l]["damage"]))
        .sum();
    let ammo = d.d["selected"]["laser"].as_str().unwrap_or_default();
    let more = items["laser_ammo"][ammo]["multiplier"]
        .as_f64()
        .unwrap_or(1.0);
    let interval = num(&p.world_data.cfg["combat"]["laser_interval_sec"]).max(0.1);
    let dps = lasers * more.min(3.0) * 0.88 * 0.8 / interval;
    let ship = &d.d["ship"];
    let ehp = num(&ship["hitMax"]) + num(&ship["shieldMax"]) * 2.5 * 0.9;
    let admin = p.who().host && lo_game::admin_mode::is_open(&p.settings);
    let rival = Rival {
        power: power_score(dps, ehp),
        company: d.d["pilot"]["factionId"].as_i64().unwrap_or(0),
        untouchable: admin,
        shell: Shell {
            points,
            evasion,
            lens,
        },
    };
    (d.user_id().unwrap_or(0), rival)
}

impl Field {
    fn new(game: &Game, map: i64) -> Field {
        let handle = game.maps.handle(map as i32, lo_core::Clock::system());
        Field::of(game, map, handle)
    }

    fn of(game: &Game, map: i64, handle: MapHandle) -> Field {
        let contexts = [1, 2, 3].map(|company| {
            let gates = WorldGates::from_template(&game.links, map, Some(company)).gates;
            let (templates, links) = (&game.templates, &game.links);
            GateContext::build(
                templates,
                links,
                &game.settings,
                map,
                Some(company),
                gates,
                0.0,
            )
        });
        let circle = |s: &Value| (num(&s["posX"]), num(&s["posY"]), num(&s["peaceRadius"]));
        // A portal zone that ends after the arrival protects nobody for long.
        let soft = |c: &GateContext| -> Vec<(f64, f64, f64)> {
            let gates = c.gate_peace.iter().filter(|_| c.dmz_after.is_none());
            c.safe
                .iter()
                .chain(&c.givers)
                .chain(gates)
                .copied()
                .collect()
        };
        let zone =
            |station: bool| move |&(x, y, r): &(f64, f64, f64)| PeaceZone { x, y, r, station };
        let grounds = contexts.each_ref().map(|c| {
            let home = c.home.as_ref().map(circle);
            Ground {
                home,
                station: c.station.as_ref().map(circle).map(|s| Pos::new(s.0, s.1)),
                zones: home.into_iter().chain(soft(c)).collect(),
                exits: c.gates.iter().filter_map(exit).collect(),
            }
        });
        let zones = contexts.each_ref().map(|c| {
            let home = c.home.as_ref().map(circle);
            let home = home.iter().map(zone(true)).collect::<Vec<_>>();
            home.into_iter()
                .chain(soft(c).iter().map(zone(false)))
                .collect()
        });
        let guarded = contexts.each_ref().map(|c| {
            let station = c.station.as_ref().map(circle);
            let mut all = game.cbs_assets.zones(&game.templates, &game.links, map);
            all.extend(station);
            let mut all: Vec<PeaceZone> = all.iter().map(zone(true)).collect();
            all.extend(soft(c).iter().map(zone(false)));
            Arc::new(all)
        });
        let lairs = game.links.layout.lairs(map).into_iter().map(|(tip, at)| {
            let at = at.as_array().into_iter().flatten();
            let at = at.map(|p| Pos::new(num(&p[0]), num(&p[1]))).collect();
            (tip, at)
        });
        Field {
            handle,
            grounds,
            zones,
            guarded,
            lairs: lairs.collect(),
        }
    }
}

/// A portal a bot can use.
fn exit(g: &Value) -> Option<Exit> {
    if truthy(&g["gate"]) || truthy(&g["hidden"]) {
        return None;
    }
    Some(Exit {
        at: Pos::new(num(&g["x"]), num(&g["y"])),
        to: g["target"].as_i64()?,
        fee: truthy(&g["fee"]),
    })
}
