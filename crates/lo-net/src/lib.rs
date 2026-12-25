//! The game server's network layer (OpenOrbit's `game.py`, TCP 8081): the listener, the
//! sessions, request routing and the login bundles. The game rules live in `lo-game`.
//!
//! Extracted from `lo-game` without behaviour change (migration step 1).

mod abilities;
mod boss;
mod clans;
mod escort;
mod event_gates;
mod experiment;
mod fire;
mod gates;
mod gear;
mod groups;
mod hits;
mod hull;
mod jumps;
mod labyrinth;
mod map_events;
mod mines;
mod modes;
mod multiplayer;
mod pickup;
mod player;
mod pvp;
mod raid;
mod tech;
mod trade;

use lo_core::pyrandom::Random;
use lo_core::settings::{Settings, truthy};
use lo_core::{Layout, LogDir};
use lo_data::GameData;
use lo_game::bundles::{Msg, Templates};
use lo_game::mode_run::Free;
use lo_game::*;
use lo_protocol::display::{fmt, redact, secrets_of};
use lo_protocol::{Framer, Spec, Struct, frame};
use lo_save::Profile;
use lo_save::hangar::py_str;
use multiplayer::{Friends, Hub};
use player::Kind;
pub use player::Player;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Requests never written to the log (`UNLOGGED`).
const UNLOGGED: [&str; 4] = [
    "MoveRequest",
    "KeepAlive",
    "AttackRocketRequest",
    "EggTriggerRequest",
];

/// Settings, with the command-line names of `game.py`.
#[derive(Debug, Clone)]
pub struct Config {
    pub log_dir: PathBuf,
    /// `--profile`: the save slot's profile (default: the active slot's).
    pub profile: Option<PathBuf>,
    /// `--settings`: the game settings file.
    pub settings: Option<PathBuf>,
    /// `--stop-file`: when it appears the profile is saved and the server stops.
    pub stop_file: Option<PathBuf>,
    pub no_popups: bool,
    pub near_npc: bool,
    pub invulnerable: bool,
    pub control: bool,
    pub multiplayer: bool,
    /// The settings of `OO_MULTIPLAYER`, when they do not come from the environment (`libreorbit serve`).
    pub friends: Option<String>,
    pub address: String,
    pub port: u16,
}

impl Config {
    /// `<log_folder> [--profile=] [--settings=] [--stop-file=] [--no-popups] [--near-npc] [--invulnerable] [--control]
    /// [--multiplayer]`, plus LibreOrbit's `--port=8081`.
    pub fn from_args(args: &[String]) -> Result<Config, String> {
        let log_dir = args
            .iter()
            .find(|a| !a.starts_with("--"))
            .cloned()
            .unwrap_or_else(|| ".".into());
        let mut c = Config {
            log_dir: log_dir.into(),
            profile: None,
            settings: None,
            stop_file: None,
            no_popups: false,
            near_npc: false,
            invulnerable: false,
            control: false,
            multiplayer: false,
            friends: None,
            address: "127.0.0.1".into(),
            port: 8081,
        };
        for a in args.iter().filter(|a| a.starts_with("--")) {
            let (k, v) = a[2..].split_once('=').unwrap_or((&a[2..], ""));
            match k {
                "profile" => c.profile = Some(v.into()),
                "settings" => c.settings = Some(v.into()),
                "stop-file" => c.stop_file = Some(v.into()),
                "no-popups" => c.no_popups = true,
                "near-npc" => c.near_npc = true,
                "invulnerable" => c.invulnerable = true,
                "control" => c.control = true,
                "multiplayer" => c.multiplayer = true,
                "port" => c.port = v.parse().map_err(|_| format!("invalid --port {v:?}"))?,
                _ => {}
            }
        }
        Ok(c)
    }
}

/// The game server's shared state.
pub struct Game {
    pub cfg: Config,
    pub spec: Spec,
    pub logs: LogDir,
    pub settings: Arc<Settings>,
    pub templates: Templates,
    pub links: map_links::MapLinks,
    /// The maps' geometry (`map_layout.py`: safe zones, obstacles, mine fields).
    pub layout: map_layout::MapLayout,
    pub items: items::ItemData,
    pub markers: login_markers::LoginMarkers,
    pub cal: event_calendar::EventCalendar,
    pub ranks: ranks::Ranks,
    pub quests: quest::QuestData,
    pub world_data: world::WorldData,
    /// The ship module data and the unstable module reads (`ship_module.py`).
    pub ship_modules: ship_module::ShipModules,
    /// The particle cannons, breakers, drives and lenses (`particle.py`).
    pub particle: particle::Particle,
    /// The Assembly's recipes and states (`assembly.py`).
    pub assembly: assembly::Assembly,
    /// The Armory Unlock's pools and draws (`armory.py`).
    pub armory: armory::Armory,
    /// Dispatch's retrievers and gates (`dispatch.py`).
    pub dispatch: dispatch::Dispatch,
    /// The shop data and the login item builders (`shop.py`).
    pub shop: shop::Shop,
    /// The pilot skill tree's login state (`skill_tree.py`).
    pub skill_tree: skill_tree::SkillTree,
    /// The auction (`auction.py`).
    pub auction: auction::Auction,
    /// The autopilot's settings data (`autopilot.py`).
    pub autopilot: autopilot::Autopilot,
    /// The Galaxy Gates' data (`galaxy_gates.py`).
    pub gates: lo_game::gates::Gates,
    /// The Uridium Bank (`bank.py`).
    pub bank: bank::Bank,
    /// The ranking reward tables (`rankings.py`).
    pub rankings: rankings::Rankings,
    /// `daily_login.json`: the months' rewards of the daily login calendar.
    pub daily_months: Value,
    /// The events' requests outside their events (`galactic_strife.py`, `hitac_lottery.py`).
    pub event_requests: event_requests::EventRequests,
    /// The Vortex of Greed's window and shop.
    pub vortex: Arc<vortex::Vortex>,
    pub world_boss: Arc<lo_game::world_boss::WorldBoss>,
    /// The event systems' extra portals (`event_gate.entry_portals`, Fiesta, Mimesis, World Boss).
    pub event_portals: event_portals::EventPortals,
    pub experiment: lo_game::experiment::Experiment,
    /// Capture the Beacon's data (`capture_beacon.py`).
    pub ctb: ctb::CtbData,
    /// Spaceball's data (`spaceball.py`).
    pub spaceball: spaceball::SpaceballData,
    pub labyrinth: lo_game::labyrinth::Labyrinth,
    /// The Clan Battle Stations' asteroids (`cbs.json`).
    pub cbs_assets: cbs_assets::CbsAssets,
    /// Eternal Black Light (`ebl.py`).
    pub ebl: ebl::Ebl,
    /// Astral Ascension (`astral.py`).
    pub astral: Arc<astral::Astral>,
    /// Voyagers' Ascent and Trinity Trials entrances (`arena.py`).
    pub arena: arena::Arena,
    /// Mimesis Mutiny (`mimesis.py`).
    pub mimesis: Arc<lo_game::mimesis::Mimesis>,
    /// Team Deathmatch and Sector Control (`team_deathmatch.py`, `sector_control.py`).
    pub match_modes: match_modes::MatchModes,
    /// Deep Space Echoes (`echoes.py`), the first refusals.
    pub expedition: Arc<expedition::Expedition>,
    /// The Skylab (`skylab.py`), the module page.
    pub skylab: skylab::Skylab,
    /// The Season Pass (`season.py`), the level purchase refusal.
    pub season: season::Season,
    /// The mode passes (`mode_passes.py`), the lists.
    pub mode_passes: mode_passes::ModePasses,
    /// The daily reward windows (`daily_rewards.py`).
    pub daily_rewards: daily_rewards::DailyRewards,
    /// Fever, the Ship Boost Event (`fever.py`).
    pub fever: fever::Fever,
    /// Kristallon Apotheosis (`apotheosis.py`), the week and collection windows.
    pub apotheosis: lo_game::apotheosis::Apotheosis,
    /// Clan Battle Stations (`cbs.py`), without a station.
    pub cbs: cbs::Cbs,
    /// The Fiesta Gate (Birthday) outside its event.
    pub fiesta: fiesta::Fiesta,
    /// The old Invasion (`invasion.py`).
    pub invasion: invasion::Invasion,
    /// The ship icons of the group window.
    pub icons: group::Icons,
    /// The GM console (disabled unless the panel enables it).
    pub gm_console: gm_console::GmConsole,
    /// Return of Hero's Battle Pass (`return_pass.py`).
    pub return_pass: return_pass::ReturnPass,
    /// The Battle Pass (`battle_pass.py`).
    pub battle_pass: battle_pass::BattlePass,
    /// What a destroyed alien gives, and the level table.
    pub kills: kill::Rules,
    /// Achievements and titles (`achievement.py`).
    pub achievement: Arc<achievement::Achievement>,
    /// Event systems outside their events (`galaxy_trek.py`, `urgent_quests.py`, `ship_warp.py`, `nova.py`, `qfc.py`).
    pub event_systems: event_systems::EventSystems,
    /// `extra_events.json`'s `infiltration` block; each session owns its round state.
    pub infiltration: Value,
    /// Event points and their end-of-event rewards (`event_points.py`).
    pub event_points: event_points::EventPoints,
    /// The currencies and CPUs cleaned up when an event ends (`event_end.py`).
    pub event_end: event_end::EventEnd,
    /// The Synthesis window (`synthesis.py`).
    pub synthesis: synthesis::Synthesis,
    /// The Xeno Resonators (`resonator.py`).
    pub resonator: resonator::Resonator,
    /// The Rankings window's Events page (`title_hunt.py`, `world_boss.py`).
    pub event_rankings: event_rankings::EventRankings,
    /// The chat server (port 7771), started with the game server (`game.py`).
    pub chat: Mutex<Option<Arc<lo_chat::Chat>>>,
    /// The maps' tasks (`world.py`): one per map, reached only through their channels.
    pub maps: lo_world::MapRegistry,
    /// Radiation outside the map (`world.radiation_tick`).
    pub radiation: lo_game::radiation::RadiationCfg,
    /// The game events bus: the rank counters and the achievements. The quests run right after it in the
    /// session (they need the quest giver, the marks and the session's random for their rewards).
    pub progressions: Mutex<progression::Bus>,
    /// The save store (OpenOrbit's JSON files, byte for byte).
    pub store: lo_store::JsonFileStore,
    /// `items.json`'s lasers and their multipliers (`lasers.py`).
    pub lasers: lo_game::lasers::Lasers,
    /// `npc.json`'s combat block (ranges, cadences, damage roll).
    pub combat: lo_game::combat::CombatCfg,
    /// The keyed loot boxes (`loot.py`).
    pub loot: lo_game::loot::Loot,
    /// The saves folder.
    pub save_dir: PathBuf,
}

fn read_json(p: Option<PathBuf>) -> Value {
    p.and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| Value::Object(Default::default()))
}

impl Game {
    /// Loads the data, the templates, the settings and the profile -> the server's own player. `args`: the command line (`--event`).
    pub fn load(
        cfg: Config,
        spec: Spec,
        layout: &Layout,
        args: &[String],
    ) -> Result<Arc<Player>, String> {
        let logs = LogDir::new(&cfg.log_dir).map_err(|e| format!("log folder: {e}"))?;
        let settings_path = cfg
            .settings
            .clone()
            .unwrap_or_else(|| layout.settings_path(None));
        let settings = Arc::new(Settings::bind(settings_path));
        let data = GameData::from_env(&layout.data);
        let links = map_links::MapLinks::load(&data)?;
        let map_layout = map_layout::MapLayout::load(&data)?;
        let templates = Templates::new(
            read_json(layout.template("login.json")),
            read_json(layout.template("maps.json")),
            read_json(layout.template("responses.json")),
            &links,
        );
        let items = items::ItemData::load(&data)?;
        let markers = login_markers::LoginMarkers::load(&data)?;
        let ranks = ranks::Ranks::load(&data)?;
        let quests = quest::QuestData::load(&data)?;
        let world_data = world::WorldData::load(&data)?;
        let radiation = lo_game::radiation::RadiationCfg::load(&world_data.cfg["combat"]);
        let ship_modules = ship_module::ShipModules::load(&data)?;
        let particle = particle::Particle::load(&data)?;
        let shop = shop::Shop::load(&data)?;
        let assembly = assembly::Assembly::load(&data)?;
        let armory = armory::Armory::load(&data)?;
        let dispatch = dispatch::Dispatch::load(&data)?;
        let event_rankings = event_rankings::EventRankings::load(&data)?;
        let resonator = resonator::Resonator::load(&data)?;
        let synthesis = synthesis::Synthesis::load(&data)?;
        let battle_pass = battle_pass::BattlePass::load(&data)?;
        let mut kills = kill::Rules::load(&data, &world_data.cfg)?;
        // shared clans: what happened to an offline member applies at the next login
        if cfg.multiplayer {
            kills.clans = Mutex::new(clan::Book::open(layout.save.join("clans.json")));
        }
        let achievement = achievement::Achievement::load(&data)?;
        let event_systems = event_systems::EventSystems::load(&data)?;
        let infiltration = data
            .raw("extra_events.json")
            .map(|v| v["infiltration"].clone())
            .unwrap_or(Value::Null);
        let event_points = event_points::EventPoints::load(&data)?;
        let event_end = event_end::EventEnd::load(&data)?;
        let return_pass = return_pass::ReturnPass::load(&data)?;
        let gm_console = gm_console::GmConsole::new();
        let event_requests = event_requests::EventRequests::load(&data)?;
        let icons = group::Icons::load(&data)?;
        let fiesta = fiesta::Fiesta::load(&data)?;
        let invasion = invasion::Invasion::load(&data)?;
        let cbs = cbs::Cbs::new();
        let fever = fever::Fever::load(&data)?;
        let apotheosis = lo_game::apotheosis::Apotheosis::load(&data);
        let daily_rewards = daily_rewards::DailyRewards::load(&data)?;
        let mode_passes = mode_passes::ModePasses::load(&data)?;
        let expedition = Arc::new(expedition::Expedition::load(&data)?);
        let match_modes = match_modes::MatchModes::load(&data)?;
        let season = season::Season::load(&data)?;
        let skylab = skylab::Skylab::load(&data)?;
        let arena = arena::Arena::load(&data)?;
        let mimesis = Arc::new(lo_game::mimesis::Mimesis::load(&data)?);
        let astral = Arc::new(astral::Astral::load(&data)?);
        let ebl = ebl::Ebl::load(&data)?;
        let vortex = Arc::new(vortex::Vortex::load(&data)?);
        let world_boss = Arc::new(lo_game::world_boss::WorldBoss::load(&data)?);
        let event_portals = event_portals::EventPortals::load(&data)?;
        let experiment = lo_game::experiment::Experiment::load(&data)?;
        let ctb = ctb::CtbData::load(&data)?;
        let spaceball = spaceball::SpaceballData::load(&data)?;
        let labyrinth = lo_game::labyrinth::Labyrinth::load(&data)?;
        let cbs_assets = cbs_assets::CbsAssets::load(&data)?;
        let auction = auction::Auction::load(&data)?;
        let autopilot = autopilot::Autopilot::load(&data)?;
        let gates = lo_game::gates::Gates::load(&data)?;
        let bank = bank::Bank::load(&data, settings.clone())?;
        let rankings = rankings::Rankings::load(&data)?;
        let daily_months = data
            .raw("daily_login.json")
            .map(|v| v["months"].clone())
            .unwrap_or_else(|_| json!({}));
        let skill_tree = skill_tree::SkillTree::load(&data)?;
        let mut cal = event_calendar::EventCalendar::load(&data, settings.clone())?;
        cal.configure(args);
        let profile_path = cfg
            .profile
            .clone()
            .unwrap_or_else(|| layout.profile_path(None));
        let seed = templates.entry.get("seed").cloned().unwrap_or(Value::Null);
        let profile =
            Profile::load(&profile_path, &seed, &settings).map_err(|e| format!("profile: {e}"))?;
        let lasers = lo_game::lasers::Lasers::load(&data)?;
        let combat = lo_game::combat::CombatCfg::load(&world_data.cfg, &items.e);
        let loot = lo_game::loot::Loot::load(&data)?;
        let ach = Arc::new(achievement);
        let game = Arc::new(Game {
            cfg,
            spec,
            logs,
            settings,
            templates,
            links,
            layout: map_layout,
            items,
            markers,
            cal,
            ranks,
            quests,
            world_data,
            kills,
            ship_modules,
            particle,
            assembly,
            armory,
            dispatch,
            event_rankings,
            resonator,
            synthesis,
            battle_pass,
            achievement: ach.clone(),
            event_systems,
            event_points,
            event_end,
            infiltration,
            return_pass,
            gm_console,
            event_requests,
            icons,
            fiesta,
            invasion,
            cbs,
            fever,
            apotheosis,
            daily_rewards,
            mode_passes,
            expedition,
            match_modes,
            season,
            skylab,
            arena,
            mimesis,
            astral,
            ebl,
            vortex,
            world_boss,
            event_portals,
            experiment,
            ctb,
            spaceball,
            labyrinth,
            cbs_assets,
            auction,
            autopilot,
            gates,
            bank,
            rankings,
            daily_months,
            shop,
            skill_tree,
            chat: Mutex::new(None),
            maps: lo_world::MapRegistry::new(),
            radiation,
            progressions: Mutex::new(progression::Bus::with_counters()),
            store: lo_store::JsonFileStore::new(layout.save.clone()),
            lasers,
            combat,
            loot,
            save_dir: layout.save.clone(),
        });
        Ok(Arc::new(Player::new(game, profile, Kind::Main)))
    }

    /// `world.extra_gates`: the portals the systems add to the map (arena, Echoes, events), placed by `fit_gate`.
    fn extra_portals(
        &self,
        map_id: i64,
        p: &Profile,
        station: Option<&Value>,
        escort: bool,
        now: f64,
        rng: &mut Random,
    ) -> Vec<Value> {
        let fac = p.d["pilot"].get("factionId").and_then(Value::as_i64);
        let (w, h) = self.links.map_size(map_id);
        let mut gates: Vec<Value> = self
            .links
            .gates(map_id, fac)
            .into_iter()
            .map(|g| Value::Object(g.clone()))
            .collect();
        // `world.start`: the event gates, then the modes' portals, then the event systems' (`extra_events.systems`).
        let mut candidates = self.event_portals.event_entries(
            &self.links,
            p,
            &self.cal,
            &self.settings,
            map_id,
            fac,
            now,
            self.labyrinth.entry(&self.links, &self.cal, now, rng),
        );
        let own = self.gates.home_portals(p, map_id, station);
        candidates.splice(0..0, own);
        if !escort {
            // otherwise the labyrinth's zone of this number is closed
            candidates.extend(self.labyrinth_portals(map_id, fac));
        }
        candidates.extend(self.arena.portals(&self.links, p, map_id, station));
        candidates.extend(self.astral.portals(&self.links, p, map_id));
        candidates.extend(self.expedition.portals(&self.links, p, map_id));
        candidates.extend(self.ebl.portals(&self.links, p, map_id));
        candidates.extend(self.event_portals.fiesta(
            &self.links,
            p,
            &self.cal,
            map_id,
            station,
            now,
        ));
        candidates.extend(
            self.vortex
                .portals(&self.links, &self.cal, p, map_id, station, now),
        );
        candidates.extend(self.event_portals.world_boss(
            &self.links,
            p,
            &self.cal,
            &self.settings,
            map_id,
            station,
            now,
        ));
        candidates.extend(self.event_portals.mimesis(
            &self.links,
            p,
            &self.cal,
            map_id,
            station,
            now,
        ));
        let mut out = Vec::new();
        for g in candidates {
            let design = g["designId"]
                .as_i64()
                .and_then(|d| self.links.layout.design_pos(map_id, d))
                .map(|(x, y)| (x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0)));
            let g = lo_game::extra_portals::fit_gate(design, w, h, &gates, g);
            gates.push(g.clone());
            out.push(g);
        }
        out
    }

    /// The kind of a dynamically spawned alien (Infiltration's commandos): passive, hidden, with its multiplier.
    fn event_alien_kind(&self, tip: &str, id: i64, multiplier: f64) -> Option<lo_world::AlienKind> {
        let d = self.world_data.cfg["types"].get(tip)?.clone();
        let f = |k: &str| d.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let speed = f("speed");
        let reward = |k: &str| {
            d.get("reward")
                .and_then(|r| r.get(k))
                .and_then(Value::as_i64)
                .unwrap_or(0)
        };
        let abilities = self.world_data.ability_for(&d);
        Some(lo_world::AlienKind {
            name: d
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            hp: d.get("hp").and_then(Value::as_i64).unwrap_or(100),
            shield: d.get("shield").and_then(Value::as_i64).unwrap_or(0),
            shield_absorb: d
                .get("shield_absorb")
                .and_then(Value::as_f64)
                .unwrap_or(self.combat.npc_shield_absorb),
            speed,
            damage: d.get("damage").and_then(Value::as_i64).unwrap_or(0),
            range: d
                .get("range")
                .and_then(Value::as_f64)
                .unwrap_or(if speed <= 0.0 {
                    self.combat.npc_fixed_range
                } else {
                    self.combat.npc_range
                })
                * self.settings.multiplier("npc_range", None),
            period: d
                .get("shot_interval_sec")
                .and_then(Value::as_f64)
                .unwrap_or(self.combat.npc_period),
            reward: lo_world::RewardDelta {
                credits: reward("credits"),
                uridium: reward("uridium"),
                experience: reward("ep"),
                honor: reward("honor"),
                items: Vec::new(),
                alien: None,
                at: None,
                part: lo_world::Part::default(),
            },
            create: lo_game::world::create_template(&self.world_ctx(), tip, id, true)?,
            model: d.get("model").cloned().unwrap_or(json!(tip)),
            data: d,
            friendly: false,
            aggressive: false,
            hunt: false,
            passive: true,
            hidden: true,
            reward_multiplier: multiplier,
            notice_distance: 0.0,
            keep: 0.0,
            follow: None,
            respawn: 0.0,
            managed: false,
            tip: tip.to_string(),
            abilities,
            gate: false,
            permanent: false,
        })
    }

    /// Every alien type as a map kind (the summoners' helpers are spawned by the map from this table).
    fn all_alien_kinds(&self) -> std::collections::HashMap<String, lo_world::AlienKind> {
        let ctx = self.world_ctx();
        let mut out = std::collections::HashMap::new();
        for (tip, d) in self.world_data.cfg["types"]
            .as_object()
            .into_iter()
            .flatten()
        {
            let Some(create) = lo_game::world::create_template(&ctx, tip, 0, false) else {
                continue;
            };
            let f = |k: &str| d.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            let speed = f("speed");
            let reward = |k: &str| {
                d.get("reward")
                    .and_then(|r| r.get(k))
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
            };
            let aggressive = {
                let lv = self.settings.level("npc_aggression");
                if lv == 1 {
                    true
                } else if lv == 2 {
                    false
                } else {
                    d.get("aggressive").is_some_and(truthy)
                }
            };
            out.insert(
                tip.clone(),
                lo_world::AlienKind {
                    name: d
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    hp: d.get("hp").and_then(Value::as_i64).unwrap_or(100),
                    shield: d.get("shield").and_then(Value::as_i64).unwrap_or(0),
                    shield_absorb: d
                        .get("shield_absorb")
                        .and_then(Value::as_f64)
                        .unwrap_or(self.combat.npc_shield_absorb),
                    speed,
                    damage: d.get("damage").and_then(Value::as_i64).unwrap_or(0),
                    range: d
                        .get("range")
                        .and_then(Value::as_f64)
                        .unwrap_or(if speed <= 0.0 {
                            self.combat.npc_fixed_range
                        } else {
                            self.combat.npc_range
                        })
                        * self.settings.multiplier("npc_range", None),
                    period: d
                        .get("shot_interval_sec")
                        .and_then(Value::as_f64)
                        .unwrap_or(self.combat.npc_period),
                    reward: lo_world::RewardDelta {
                        credits: reward("credits"),
                        uridium: reward("uridium"),
                        experience: reward("ep"),
                        honor: reward("honor"),
                        items: Vec::new(),
                        alien: None,
                        at: None,
                        part: lo_world::Part::default(),
                    },
                    create,
                    model: d.get("model").cloned().unwrap_or(json!(tip)),
                    data: d.clone(),
                    friendly: d.get("friendly").is_some_and(truthy),
                    aggressive,
                    hunt: false,
                    passive: false,
                    hidden: false,
                    reward_multiplier: 1.0,
                    notice_distance: d
                        .get("notice_distance")
                        .and_then(Value::as_f64)
                        .unwrap_or(self.combat.npc_notice_distance)
                        * self.settings.multiplier("npc_notice", None),
                    keep: 0.0,
                    follow: self.world_data.follow(tip, aggressive),
                    respawn: self.combat.respawn_sec.0,
                    managed: d.get("managed").is_some_and(truthy),
                    tip: tip.clone(),
                    abilities: self.world_data.ability_for(d),
                    gate: false,
                    permanent: false,
                },
            );
        }
        for kind in out.values_mut() {
            tough(kind, &self.settings, "map");
        }
        out
    }

    /// The Spaceball's kind: a managed object, its model by the season, no damage and no reward.
    fn ball_kind(&self, id: i64, model: &str) -> Option<lo_world::AlienKind> {
        let tip = self.spaceball.npc();
        let d = self.world_data.cfg["types"].get(tip)?.clone();
        let mut create = lo_game::world::create_template(&self.world_ctx(), tip, id, false)?;
        create["typeId"] = json!(model);
        Some(lo_world::AlienKind {
            name: d
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Spaceball")
                .to_string(),
            hp: d.get("hp").and_then(Value::as_i64).unwrap_or(100_000_000),
            shield: 0,
            shield_absorb: 0.0,
            speed: 0.0,
            damage: 0,
            range: 0.0,
            period: 1.0,
            reward: lo_world::RewardDelta::default(),
            create,
            model: json!(model),
            data: d,
            friendly: false,
            aggressive: false,
            hunt: false,
            passive: true,
            hidden: false,
            reward_multiplier: 1.0,
            notice_distance: 0.0,
            keep: 0.0,
            follow: None,
            respawn: 0.0,
            managed: true,
            tip: tip.to_string(),
            abilities: Value::Null,
            gate: false,
            permanent: false,
        })
    }

    /// A line in `gs.log`.
    pub fn log(&self, text: &str) {
        self.logs.log("gs.log", text);
    }

    pub(crate) fn world_ctx(&self) -> world::Ctx<'_> {
        world::Ctx {
            data: &self.world_data,
            links: &self.links,
            cal: &self.cal,
            settings: &self.settings,
            loot: &self.loot,
            mine_type: self
                .layout
                .mine
                .get("type")
                .and_then(Value::as_str)
                .and_then(|t| self.items.e.get("mines").and_then(|m| m.get(t)))
                .and_then(|m| m.get("tip"))
                .and_then(Value::as_i64)
                .unwrap_or(0),
        }
    }
}

impl Player {
    fn world<'a>(&'a self, seed: &'a Value, now: f64) -> bundles::World<'a> {
        bundles::World {
            templates: &self.templates,
            links: &self.links,
            items: &self.items,
            markers: &self.markers,
            cal: &self.cal,
            settings: &self.settings,
            bank: &self.bank,
            quests: &self.quests,
            assembly: &self.assembly,
            dispatch: &self.dispatch,
            battle_pass: &self.battle_pass,
            daily_rewards: &self.daily_rewards,
            season: &self.season,
            rankings: &self.rankings,
            ebl: &self.ebl,
            astral: &self.astral,
            shop: &self.shop,
            seed,
            now,
            no_popups: self.cfg.no_popups,
            who: self.who(),
            chat_host: self.chat_host(),
        }
    }

    /// Frames of the messages; one that cannot be encoded is logged and skipped (`encode`).
    pub fn encode_msgs(&self, msgs: Vec<Msg>) -> Vec<u8> {
        // what everyone near sees also goes to the other players of the map (`World.send` -> `Map.mirror`)
        if let Some(link) = &*self.map.lock().unwrap_or_else(|e| e.into_inner()) {
            let shown: Vec<_> = msgs
                .iter()
                .filter(|(n, f)| lo_world::shared::mirrored_ids(n, f).is_some())
                .map(|(n, f)| lo_world::shared::packet(n, f.clone()))
                .collect();
            if !shown.is_empty() {
                let _ = link.handle.try_send(lo_world::MapCmd::Mirror {
                    player: link.player,
                    packets: shown,
                });
            }
        }
        self.encode_own(msgs)
    }

    /// Encodes messages for this player's client alone (the map already gave the others theirs).
    fn encode_own(&self, msgs: Vec<Msg>) -> Vec<u8> {
        let mut data = Vec::new();
        // the hangar grid's pack alone only while the hangar is open: received with the hangar closed, the client's hangar opened black the
        // next time. It gets the whole list when it opens.
        let closed = self
            .hangar_closed
            .load(std::sync::atomic::Ordering::Relaxed);
        for (name, fields) in msgs {
            if closed && name == "InventoryItemPack" {
                continue;
            }
            let mut f = fields;
            if let Some(o) = f.as_object_mut() {
                o.shift_remove("_m");
                // `hide_buttons`: a hidden menu button stays hidden, whichever system sends it
                if name == "WindowItemCommand"
                    && o.get("itemId").and_then(Value::as_str).is_some_and(|id| {
                        self.hidden_buttons
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .contains(id)
                    })
                {
                    o.insert("visible".into(), json!(false));
                }
            }
            let encoded = Struct::from_json(&f, Some(&name))
                .map_err(|e| e.to_string())
                .and_then(|mut s| {
                    s.class = name.clone();
                    self.spec.encode(&s).map_err(|e| e.to_string())
                })
                .and_then(|p| frame(&p).map_err(|e| e.to_string()));
            match encoded {
                Ok(fr) => data.extend(fr),
                Err(e) => self.log(&format!("   could not encode, not sent: {name}: {e}")),
            }
        }
        data
    }

    /// The ship as the other players see it.
    fn look(&self, player: lo_core::PlayerId, now: f64) -> lo_world::MapCmd {
        let mut p = self.lock();
        let hidden = ship_ability::cloaked(&self.items, &p, now);
        let look = lo_game::appearance::appearance(
            &self.items,
            &self.ship_modules,
            &self.settings,
            &self.achievement,
            &self.shop,
            &mut p,
            self.who().host,
            hidden,
        );
        let look = look
            .into_iter()
            .map(|(n, f)| lo_world::shared::packet(&n, f))
            .collect();
        let clan = p.d["pilot"]
            .get("clanId")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let relations = self.clans().relations(clan, now);
        lo_world::MapCmd::Look {
            player,
            look,
            hidden,
            ties: lo_world::Ties {
                clan,
                relations,
                group: self.group.load(std::sync::atomic::Ordering::SeqCst),
            },
            share: lo_world::share::ShareRules {
                tag: self.settings.switch("tag"),
                split: self.settings.switch("group_split"),
            },
        }
    }

    /// Every bonus of the active ship (`Profile.mods`).
    fn mods(&self, p: &mut Profile, rng: &mut Random, now: f64) -> serde_json::Map<String, Value> {
        stats::mods(
            &self.items,
            &self.ship_modules,
            &self.skill_tree,
            &self.settings,
            p,
            rng,
            now,
            Some(&self.cal),
        )
    }

    /// `badge_refresh`: the client reads the rank only from its ship's own message, and rebuilds the ship in place when the type changes:
    /// first another type, then the real one, with its title, drones, modules and formation.
    fn badge(
        &self,
        seed: &Value,
        p: &mut Profile,
        pos: Option<lo_world::Pos>,
        now: f64,
    ) -> Vec<Msg> {
        let Some((name, mut f)) = bundles::gemi(&self.world(seed, now), p) else {
            return Vec::new();
        };
        f["refreshMap"] = json!(false);
        if let Some(at) = pos {
            f["x"] = json!(at.x as i64);
            f["y"] = json!(at.y as i64);
        }
        let mut other = f.clone();
        other["typeId"] = json!(if f["typeId"] == "ship_phoenix" {
            "ship_yamato"
        } else {
            "ship_phoenix"
        });
        let mut msgs = vec![(name.clone(), other), (name, f)];
        msgs.extend(self.achievement.title_msgs(p, &self.items));
        msgs.extend(self.shop.drone_msgs(&self.items, p));
        msgs.push(stats::module_update(&self.items, &self.ship_modules, p));
        msgs
    }

    /// Whether the client's hangar is known to be closed (the feature bar item's last `UIWindowUpdateRequest`).
    fn note_hangar(&self, p: &Profile) {
        let rows = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let closed = rows(&p.d["ui"]["featureBars"])
            .iter()
            .flat_map(|b| rows(&b["featureBarItems"]))
            .find(|it| it["itemId"].as_str() == Some("hangar"))
            .is_some_and(|it| it["maximized"].as_bool() == Some(false));
        self.hangar_closed
            .store(closed, std::sync::atomic::Ordering::Relaxed);
    }

    /// Menu buttons hidden or shown again on the panel while the game runs (`game.hidden_tick`): the changed buttons'
    /// `WindowItemCommand`. A shown one gets its own visibility back.
    fn hidden_tick(&self, p: &Profile, now: f64) -> Vec<Msg> {
        let hidden = login_markers::hidden_buttons(&self.settings, p);
        let changed: Vec<String> = {
            let mut sent = self
                .hidden_buttons
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if *sent == hidden {
                return Vec::new();
            }
            let mut c: Vec<String> = hidden.symmetric_difference(&sent).cloned().collect();
            c.sort();
            sent.clone_from(&hidden);
            c
        };
        self.windows(p, changed.iter().map(String::as_str), false, now)
    }

    /// These menu buttons' `WindowItemCommand`, their window open or not.
    fn windows<'a>(
        &self,
        p: &Profile,
        ids: impl Iterator<Item = &'a str>,
        open: bool,
        now: f64,
    ) -> Vec<Msg> {
        let returnee = self.shop.stores.returnee_active(p, now);
        let pass = self.battle_pass.running(&self.cal, &self.settings, p, now);
        let hook = |id: &str| match id {
            "diminish_quests" | "tdm" | "sectorcontrol" => Some(false),
            "returnee_login" => Some(returnee),
            "battle_pass" => Some(pass),
            _ => None,
        };
        let ctx = templates::Ctx {
            items: &self.items,
            maps: &self.links,
            markers: &self.markers,
            cal: &self.cal,
            settings: &self.settings,
            now,
            hook: &hook,
            daily: None,
        };
        ids.filter_map(|id| templates::window_item(&ctx, p, &json!(id)))
            .map(|mut it| {
                it.insert("maximized".into(), json!(open));
                ("WindowItemCommand".to_string(), Value::Object(it))
            })
            .collect()
    }

    /// The profile to disk if it changed (`save_profile`); an error is logged and tried again later.
    pub fn save_profile(&self) {
        let mut p = self.lock();
        if !p.is_dirty() {
            return;
        }
        if matches!(self.kind, Kind::Guest(_)) {
            self.publish(&p); // a guest's save is not written here: their panel takes it
            p.mark_saved();
            return;
        }
        // The store handles OpenOrbit's `save/slots/<slot>/profile.json`; a profile given by `--profile`
        // (tests, a single save) is written where it is, exactly as `Profile.save` does.
        let parent = p.path.parent();
        let in_slots = parent
            .and_then(|d| d.parent())
            .and_then(|d| d.file_name())
            .is_some_and(|n| n == "slots");
        let saved = if in_slots {
            let slot = parent
                .and_then(|d| d.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "main".to_string());
            self.store
                .save_now(&lo_core::SaveId(slot), &p)
                .map_err(|e| e.to_string())
        } else {
            p.save(false).map_err(|e| e.to_string())
        };
        match saved {
            Ok(()) => p.mark_saved(),
            Err(e) => self.log(&format!("   could not save the profile: {e}")),
        }
    }
}

/// `('127.0.0.1', 51000)` like Python's address tuple.
fn py_addr(a: SocketAddr) -> String {
    format!("('{}', {})", a.ip(), a.port())
}

/// Listens on the game port and serves every connection.
pub async fn run(main: Arc<Player>) -> std::io::Result<()> {
    let game = main.clone();
    let friends = game.cfg.multiplayer.then(|| {
        let env = || std::env::var("OO_MULTIPLAYER").ok();
        Friends::from_env(game.cfg.friends.clone().or_else(env))
    });
    let address = friends
        .as_ref()
        .map_or(game.cfg.address.clone(), |f| f.address.clone());
    let hub = Arc::new(Hub::new(main, friends));
    // game.py starts the chat (port 7771) before the game port; the rooms and the authentication come next
    let chat_game = game.clone();
    let chat_log: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |s: &str| chat_game.log(s));
    let report = game.logs.dir().join("chat_reports.jsonl");
    if let Some((_, chat)) = lo_chat::start(&address, lo_chat::PORT, chat_log, Some(report)).await {
        *game.chat.lock().unwrap_or_else(|e| e.into_inner()) = Some(chat);
    }
    let listener = TcpListener::bind((address.as_str(), game.cfg.port)).await?;
    game.log(&format!(
        "gs listening {address}:{} | LibreOrbit {}{}",
        game.cfg.port,
        env!("CARGO_PKG_VERSION"),
        match &hub.friends {
            Some(f) if f.guests => format!(
                " | friend server: at most {} guests{}",
                f.max_count,
                if f.password.is_empty() {
                    ""
                } else {
                    ", encrypted"
                }
            ),
            Some(_) => " | multi-client (this computer only)".into(),
            None => String::new(),
        }
    ));
    tokio::spawn(autosave(hub.clone()));
    tokio::spawn(hub.clone().group_loop());
    loop {
        let (sock, addr) = listener.accept().await?;
        let hub = hub.clone();
        tokio::spawn(async move {
            if hub.friends.is_some() {
                match multiplayer::is_http(&sock).await {
                    Some(true) => return hub.http(sock, addr).await,
                    Some(false) => multiplayer::keepalive(&sock),
                    None => return,
                }
            }
            Session::new(hub, sock, addr).run().await;
        });
    }
}

/// The saves to disk every 10 s if they changed; `--stop-file`: saved and closed when the file appears (`autosave`).
async fn autosave(hub: Arc<Hub>) {
    let g = hub.main.clone();
    // the events that are open decide which achievements progress
    let achievements = || {
        let groups = g.cal.achievement_groups(lo_core::pytime::now());
        g.achievement.set_events(groups);
    };
    achievements();
    let mut last = std::time::Instant::now();
    let mut clans = std::time::Instant::now();
    loop {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        if clans.elapsed().as_secs_f64() >= 2.0 {
            clans = std::time::Instant::now();
            g.save_clans();
        }
        if let Some(stop) = &g.cfg.stop_file
            && stop.exists()
        {
            if let Err(e) = g.lock().save(true) {
                g.log(&format!("panel: save error while stopping {e}"));
            }
            hub.shutdown().await;
            g.save_clans();
            g.log("panel: stop request, profile saved, server shutting down");
            let _ = std::fs::remove_file(stop);
            std::process::exit(0);
        }
        if last.elapsed().as_secs_f64() >= 10.0 {
            last = std::time::Instant::now();
            achievements();
            g.save_profile();
            for p in hub.players() {
                p.save_profile();
            }
            hub.tick().await;
        }
    }
}

/// A localized text from the client's own translation file (`world.loc`).
fn loc_key(key: &str) -> Value {
    json!({"_": "MessageLocalizedWildcardCommand", "baseKey": key,
           "baseKeyType": {"_": "ReplacementTypeModule", "typeValue": 5}, "wildCardReplacements": []})
}

/// The same with its `%COUNT%` wildcard (`world.loc`'s `COUNT`).
fn loc_count(key: &str, count: i64) -> Value {
    json!({"_": "MessageLocalizedWildcardCommand", "baseKey": key,
           "baseKeyType": {"_": "ReplacementTypeModule", "typeValue": 5},
           "wildCardReplacements": [{"_": "MessageWildcardReplacementModule", "wildcard": "%COUNT%",
                                     "replacement": count.to_string(),
                                     "replacementType": {"_": "ReplacementTypeModule", "typeValue": 0}}]})
}

/// `player_combat.destroy_reward`: `[EP, honor]` for a victim's ship class, the next lower row for an unlisted class.
fn pvp_destroy_reward(game: &Game, loot: &str) -> (i64, i64) {
    let table = &game.items.e["player_kill"]["destroy_rewards"];
    let points = game.ranks.r["ship_points"][loot]["points"]
        .as_i64()
        .unwrap_or(1);
    let mut keys: Vec<i64> = table
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, _)| k.parse::<i64>().ok())
        .collect();
    keys.sort_unstable();
    let key = keys
        .iter()
        .rev()
        .find(|k| **k <= points)
        .copied()
        .unwrap_or_else(|| keys.first().copied().unwrap_or(1));
    let row = &table[key.to_string()];
    (
        row.get(0).and_then(Value::as_i64).unwrap_or(0),
        row.get(1).and_then(Value::as_i64).unwrap_or(0),
    )
}

/// The death screen's context (`world.repair_offers`/`kill_screen_repair`).
#[derive(Clone, Debug)]
struct DeathCtx {
    pos: lo_world::Pos,
    portals: Vec<lo_world::Pos>,
    /// `(repairTypeValue, uridium price)` as offered on the death screen, and their option modules.
    offers: Vec<(i64, i64)>,
    options: Vec<Value>,
}

/// The panel's hull multiplier (`npc_hp`) on an alien of the map or of a wave.
pub(crate) fn tough(kind: &mut lo_world::AlienKind, settings: &Settings, place: &str) {
    let k = settings.multiplier("npc_hp", Some(place));
    if kind.friendly {
        return;
    }
    let of = |name: &str| kind.data.get(name).and_then(Value::as_f64);
    if let Some(hp) = of("hp") {
        kind.hp = ((hp * k) as i64).max(1);
    }
    if let Some(shield) = of("shield") {
        kind.shield = ((shield * k) as i64).min(i64::from(i32::MAX));
    }
}

/// `world.repair_options`: what the death screen offers. `gate`: on a gate map, the lives left and in Hades the seconds to come back;
/// `free`: there, also the mode's own free repair.
pub(crate) fn death_ctx(
    game: &Player,
    pos: lo_world::Pos,
    portals: Vec<lo_world::Pos>,
    gate: Option<(i64, Option<i64>)>,
    own: Option<Free>,
) -> DeathCtx {
    // `world.repair_offers`: the station is free; the portal and the spot cost uridium
    // unless a repair coupon or a free-repair map covers them.
    let (uridium, vouchers, map_id, fever) = {
        let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
        (
            p.d["pilot"]
                .get("uridium")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            p.d["gates"]
                .get("voucher")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .max(0),
            p.d["position"]["mapId"].as_i64().unwrap_or(1),
            lo_game::fever::Fever::free_repair(&p),
        )
    };
    let map_free = game.world_data.cfg["maps"][map_id.to_string()]["free_repair"]
        .as_bool()
        .unwrap_or(false);
    let free = map_free || fever || vouchers > 0;
    let death = &game.items.e["death_screen"];
    let k = game.settings.multiplier("repair_cost", None);
    let portal_price = (death["portal_uridium"].as_f64().unwrap_or(0.0) * k).round() as i64;
    let place_price = (death["in_place_uridium"].as_f64().unwrap_or(0.0) * k).round() as i64;
    let mut offers = vec![(1i64, 0i64)];
    match gate {
        Some((_, Some(_))) => offers.push((gates::REPAIR_RAID_GATE, 0)),
        Some(_) => match own {
            Some(Free::Spot) => offers.push((3, 0)),
            Some(Free::Session(_)) => offers.push((gates::REPAIR_SESSION, 0)),
            None => {}
        },
        None => {
            if !portals.is_empty() {
                offers.push((2, if free { 0 } else { portal_price }));
            }
            offers.push((3, if free { 0 } else { place_price }));
        }
    }
    let lives = gate.map_or(0, |g| g.0);
    let voucher_texts = vouchers > 0 && !map_free && !fever;
    let mut options = Vec::new();
    for (kind, price) in &offers {
        let (mut desc, tooltip, mut btn, mut count) = match *kind {
            1 if gate.is_some() => (
                if lives > 0 {
                    "desc_killscreen_free_repair_cause_galaxygate_lives"
                } else {
                    "desc_killscreen_free_repair_cause_galaxygate"
                },
                "ttip_killscreen_basic_repair",
                "btn_killscreen_repair_for_free",
                lives,
            ),
            gates::REPAIR_RAID_GATE => (
                "desc_killscreen_free_repair_cause_hadesgate",
                "ttip_killscreen_repair_hadesgate",
                "btn_killscreen_repair_for_free",
                lives,
            ),
            gates::REPAIR_SESSION => (
                "ttip_killscreen_repair_sae",
                "ttip_killscreen_repair_sae",
                "btn_killscreen_repair_for_free",
                0,
            ),
            1 => (
                "desc_killscreen_free_repair_cause_unknown",
                "ttip_killscreen_basic_repair",
                "btn_killscreen_repair_for_free",
                *price,
            ),
            2 => (
                "desc_killscreen_repair_gate",
                "ttip_killscreen_repair_jumpgate",
                "btn_killscreen_repair_for_uri",
                *price,
            ),
            _ => (
                "desc_killscreen_repair_location",
                "ttip_killscreen_repair_location",
                "btn_killscreen_repair_for_uri",
                *price,
            ),
        };
        if matches!(*kind, 2 | 3) && voucher_texts {
            desc = if vouchers == 1 {
                "desc_killscreen_repair_voucher_s"
            } else {
                "desc_killscreen_repair_voucher_p"
            };
            btn = "btn_killscreen_repair_voucher";
            count = vouchers;
        }
        let mut addon = loc_key("");
        if let (gates::REPAIR_RAID_GATE, Some((_, Some(left)))) = (*kind, gate) {
            addon = loc_count("desc_killscreen_option_available_countdown_hadesgate", left);
            addon["wildCardReplacements"][0]["wildcard"] = json!("%COUNTDOWN%");
        }
        // the session's texts have no count
        let mut text: fn(&str, i64) -> Value = loc_count;
        if let (gates::REPAIR_SESSION, Some(Free::Session(left))) = (*kind, own) {
            text = |key, _| loc_key(key);
            if left > 0 {
                addon = loc_count("desc_killscreen_option_available_countdown_sae", left);
                addon["wildCardReplacements"][0]["wildcard"] = json!("%COUNTDOWN%");
            }
        }
        options.push(json!({
            "_": "KillScreenOptionModule",
            "repairType": {"_": "KillScreenOptionTypeModule", "repairTypeValue": kind},
            "price": {"_": "PriceModule", "type": 1, "amount": price},
            "affordableForPlayer": uridium >= *price,
            "cooldownTime": 0,
            "descriptionKey": text(desc, count),
            "descriptionKeyAddon": addon,
            "toolTipKey": loc_key(tooltip),
            "buttonKey": text(btn, count),
        }));
    }
    DeathCtx {
        pos,
        portals,
        offers,
        options,
    }
}

/// `world.hero_death`: the death screen; the P.E.T. stops with its ship.
pub(crate) fn death_msgs(
    game: &Player,
    shown_before: &std::sync::atomic::AtomicBool,
    pet_active: &std::sync::atomic::AtomicBool,
    killer_name: &str,
    cause: i64,
    ctx: &DeathCtx,
) -> Vec<Msg> {
    // game.py's death screen: the free repair at the station is the option it shows; a
    // second screen clears the options the client still holds (`world.hero_death`).
    let mut msgs = Vec::new();
    if shown_before.swap(true, std::sync::atomic::Ordering::SeqCst) {
        msgs.push((
            "KillScreenUpdateCommand".to_string(),
            json!({"options": []}),
        ));
    }
    let shown = if killer_name.is_empty() {
        "?".to_string()
    } else {
        killer_name.to_string()
    };
    game.log(&format!("   player destroyed ({shown}): death screen"));
    msgs.push((
        "KillScreenPostCommand".to_string(),
        json!({
            "killerName": killer_name,
            "killerEpppLink": "",
            "playerShipAlias": game.lock().ship_look(None),
            "cause": {"_": "DestructionTypeModule", "cause": cause},
            "options": ctx.options,
        }),
    ));
    // the P.E.T. stops with its ship (`pet.hero_died`: deactivate).
    if pet_active.swap(false, std::sync::atomic::Ordering::SeqCst) {
        let (pid, init) = {
            let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            (lo_game::pet::uid(&p), lo_game::pet::init_msg(&p))
        };
        msgs.push(("PetDeactivationCommand".to_string(), json!({"petId": pid})));
        msgs.push(("ShipRemoveCommand".to_string(), json!({"userId": pid})));
        msgs.push(init);
    }
    msgs
}

/// A client connection.
struct Session {
    game: Arc<Player>,
    /// Everyone on the server; the player of this connection is known at its login.
    hub: Arc<Hub>,
    /// Held while this connection plays with its player; `None` before the login.
    seat: Option<tokio::sync::OwnedMutexGuard<()>>,
    /// Ends this connection (`Player::hand_over`).
    kick: Arc<tokio::sync::Notify>,
    rd: tokio::net::tcp::OwnedReadHalf,
    /// Frames to the writer task (the world loop sends through it too).
    tx: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    /// Frames queued but not written yet: a client that falls too far behind is disconnected, as the
    /// architecture asks (`MAX_QUEUE`).
    pending: Arc<std::sync::atomic::AtomicUsize>,
    alive: Arc<std::sync::atomic::AtomicBool>,
    addr: SocketAddr,
    secrets: Vec<String>,
    menu: templates::MenuState,
    quest: quest::Quests,
    /// The map's game events, processed by the session itself (`game.py`'s `ach_event`/`quest_event`): the map
    /// task owns no profile, so it hands them back here to keep quest rewards and their random draws on one task.
    events_tx: tokio::sync::mpsc::UnboundedSender<FromMap>,
    events_rx: tokio::sync::mpsc::UnboundedReceiver<FromMap>,
    /// The kill rewards' log lines waiting for their report, and the kill streak.
    notice: lo_game::kill::Notice,
    streak: lo_game::kill::Streak,
    /// Achievement notices the client could not show yet: it drops them while its map loads.
    held: Vec<Msg>,
    /// The distance and play time counters (`ach_tick`): the next check, the last position, what is left over, the seconds.
    travel: Travel,
    /// The pilot's guns.
    fire: fire::Fire,
    gear: gear::Gear,
    jump_cpu: jumps::JumpCpu,
    hero_effects: mines::HeroEffects,
    tech: tech::Tech,
    abilities: abilities::Abilities,
    /// The last state sent of the items whose counter depends on mines and Xenomit.
    gear_shown: std::collections::HashMap<String, Value>,
    /// The clicked box the ship is flying to, and until when (`collect_wish`).
    wish: Option<(String, f64)>,
    /// The repair robot, the shield refill and the combat music.
    hull: hull::Hull,
    /// When the map's last hit reached the ship (`last_hurt`).
    hurt_at: Arc<Mutex<f64>>,
    /// Python's global `random` for the systems that draw (the unstable modules roll on first look).
    rng: Random,
    /// The login bundle was sent; the ready bundle answers the next `ReadyRequest`.
    map_pending: bool,
    /// The chat's welcome announcement was sent (`chat_login`'s `welcomed`).
    welcomed: bool,
    /// The clan room joined in the chat.
    clan_rooms: Vec<(String, String, String)>,
    group_room: Option<(String, String, String)>,
    trade: trade::Trade,
    /// The Amor/Psyche bonus in force.
    pair: Vec<(&'static str, f64)>,
    ready_n: u32,
    /// The last config switch (`shop.last_config`, 5 s apart).
    last_config: f64,
    /// The map's size (`world.map_w/map_h`): outside it is the radiation zone.
    map_size: (i64, i64),
    /// Since when the ship is outside the map (`world.radiation_since`), and the next damage second.
    radiation_since: Option<f64>,
    next_radiation: f64,
    /// When the ship's look goes to the map again (the map only acts on a change).
    next_look: f64,
    /// The radiation flag in the last beacon.
    beacon_radiation: bool,
    /// Categories whose shop list already went with the hangar (`Shop.sent_lists`).
    sent_lists: std::collections::HashSet<String>,
    /// The exit countdown (`game.logout_timer`).
    logout: Option<tokio::task::JoinHandle<()>>,
    /// The countdown ended: the run loop stops and the connection closes (`logout_done`).
    logged_out: Arc<tokio::sync::Notify>,
    /// The last window notified (`UIButtonTriggerRequest`, `social.last_window`): (item, time).
    last_window: Option<(String, f64)>,
    /// The contacts the client saw last (`contacts.LAST`).
    contacts_last: Option<contacts::Rows>,
    /// When the pilot card last accounted for the time played (`play_start`).
    play_start: Option<f64>,
    /// The gate info the client holds (`Gates.sent`).
    gates_sent: Option<String>,
    /// The R-Zone is queued (`refraction_zone.queued`); the world's start sends it again.
    rzone_queued: bool,
    /// The map task this session is on (migration step 4).
    map: Option<MapLink>,
    /// The alien the lasers keep firing at (`laser_start` / the 1.1 s salvo).
    attack: Arc<Mutex<Option<AttackTarget>>>,
    /// The client's selected entity (`world.target`), cleared by an EMP pulse.
    selected: Arc<Mutex<Option<i64>>>,
    /// The damage numbers waiting for their second.
    hits: Arc<Mutex<hits::Hits>>,
    /// Whether a death screen was already shown (`world.kill_screen_shown`): the next one clears its options first.
    kill_screen: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// `friend_warned`: the own-company attack warning was sent once.
    friend_warned: bool,
    /// The last shot at or from another pilot.
    last_pvp: f64,
    /// The death screen's context: where the ship died, the map's portals and the offered (kind, price) pairs.
    death: Arc<Mutex<Option<DeathCtx>>>,
    /// The P.E.T. is in space (`pet.active`).
    pet_active: Arc<std::sync::atomic::AtomicBool>,
    /// Its fuel tick (`pet.fuel_clock`), the gauge's last value and its 10 s limit.
    pet_fuel_clock: f64,
    pet_fuel_sent: i64,
    pet_next_fuel_msg: f64,
    pet_tick_at: f64,
    /// The P.E.T.'s next shot (`pet.next_shot`).
    pet_next_shot: f64,
    /// The P.E.T.'s one-second tick (`pet.next_second`), its heat gauge and the last fight (`pet.last_fight`).
    pet_next_second: f64,
    pet_heat_sent: i64,
    pet_next_heat_msg: f64,
    pet_last_fight: f64,
    /// The locator gears' chosen target and the lists last sent (`pet.locate`/`pet.targets_sent`), the 5 s refresh.
    pet_locate: std::collections::BTreeMap<i64, i64>,
    pet_targets_sent: std::collections::BTreeMap<i64, Vec<i64>>,
    pet_next_locate: f64,
    /// G-CSR2's repair window and cooldown (`pet.csr_end`/`pet.csr_ready`).
    pet_csr_end: f64,
    pet_csr_ready: f64,
    /// G-REP's button state last sent (`pet.rep_state`): on while the P.E.T. is hurt.
    pet_rep_state: Option<bool>,
    /// HP Link's end (`pet.link_end`).
    pet_link_end: f64,
    /// HP Link's cooldown end (`pet.ready[HP_LINK]`).
    pet_link_ready: f64,
    /// Heat Release's window and cooldown (`pet.release_end`/`pet.release_ready`).
    pet_release_end: f64,
    pet_release_ready: f64,
    /// Kamikaze's cooldown end (`pet.ready[KAMIKAZE]`).
    pet_kamikaze_ready: f64,
    /// Mega Mine's cooldown end (`pet.ready[MEGA_MINE]`).
    pet_mine_ready: f64,
    /// The P.E.T.'s target while its laser salvo plays (`pet.shooting`).
    pet_shooting: Option<i64>,
    /// The session's Infiltration round and scores (`infiltration.py`).
    infiltration: Arc<Mutex<infiltration::Infiltration>>,
    /// The portal jump's countdown (`world.jump` -> `jump_done`).
    jump: Option<JumpState>,
    /// The ship's recalculated values (`shop.apply_stats`) held until the ready notices are sent, as OpenOrbit sends
    /// them on the world's first tick, after `check_gates`.
    deferred_stats: Option<Vec<u8>>,
    /// `world.check_gates`: the map's portals and peace zones, rebuilt on every map change.
    gate_ctx: Option<lo_game::gate_check::GateContext>,
    /// The portals the systems added at the world's start (sent as `JumpgateCreateCommand`).
    extra_gates: Vec<Value>,
    /// Capture the Beacon: the carrier, the beacons at rest and the clicked one.
    ctb: lo_game::ctb::Ctb,
    /// `world.check_assets`: the station objects and quest giver near the ship.
    station_assets: Option<lo_game::assets::StationAssets>,
    /// Spaceball: the ball, its goals and the prize boxes the session grants.
    spaceball: lo_game::spaceball::Spaceball,
    visit: Option<labyrinth::Visit>,
    gate_visit: Option<gates::Visit>,
    /// What the gate's run asked for before the map was there.
    gate_todo: Vec<lo_game::gate_run::Act>,
    /// Plutus' Experiments: the tower or its alien.
    encounter: Option<experiment::Encounter>,
    /// A PvE mode: its waves here, what they do first, the entry window.
    mode_visit: Option<modes::ModeVisit>,
    mode_todo: Vec<lo_game::mode_run::Act>,
    mode_entry: modes::Entry,
    mutiny: escort::Mutiny,
    /// The way home from a mode's map, and when.
    mode_home: Option<(i64, f64)>,
    /// The map belongs to an escort: its deaths are the mode's.
    escorting: Arc<std::sync::atomic::AtomicBool>,
    /// The World Boss' battle is on this map: its achievement counts the damage.
    boss_fight: Arc<std::sync::atomic::AtomicBool>,
    /// The battle the pilot left, to go on with.
    boss_saved: Option<Value>,
    /// When the first wave of a gate began.
    gate_start: std::collections::HashMap<String, f64>,
    events_here: map_events::Here,
    ball_id: Arc<Mutex<Option<u64>>>,
    ball_hits: Arc<Mutex<std::collections::VecDeque<(f64, i64, i64)>>>,
    ball_goals: std::collections::BTreeMap<i64, (f64, f64, i64)>,
    /// When the ball may be spawned (OpenOrbit waits one second after the world starts).
    ball_next: f64,
    /// The client loaded its map: before its `ReadyRequest` the map task's packets are held back, as OpenOrbit
    /// builds the map's `World` only then.
    map_ready: Arc<std::sync::atomic::AtomicBool>,
    /// The portal the ship was last announced near (`world.near_gate`).
    near_gate: Option<i64>,
    /// `gate_peace`, `station_inside`, `peace_void` and `equip_ready`: the last state `check_gates` announced.
    gate_peace: bool,
    station_inside: Option<bool>,
    peace_void: bool,
    equip_ready: Option<bool>,
    /// When the ship last gave or took a hit (`world.last_combat`); the world's loop updates it too.
    combat_at: Arc<Mutex<f64>>,
    /// The pilot's last offensive action (`world.attack_until`, `hero_fighting`).
    attack_until: f64,
}

/// What the lasers keep firing at.
#[derive(Clone)]
struct AttackTarget {
    id: i64,
    /// The target's name (the P.E.T.'s lasers use it like the ship's).
    name: String,
}

/// The session's link to its map task.
#[derive(Clone)]
pub(crate) struct MapLink {
    player: lo_core::PlayerId,
    handle: lo_world::MapHandle,
}

/// What a map's task leaves to the session, which alone writes the profile.
enum FromMap {
    Events(Vec<lo_core::GameEvent>),
    Reward(lo_world::RewardDelta),
    PetItem(String),
    Pvp,
    Effects(lo_core::status_effects::Effects),
    /// An infection mine: how long, which mine.
    Infected(f64, String),
    Uncloak,
    /// Last Stand (or Volt Back-up) worked.
    Saved(bool),
    Killed(pvp::Victim),
    /// Another pilot changed the clan, or sent a mail.
    Clan(lo_game::clan::Notice),
    Mail(lo_game::mail::Letter),
    /// The group's messages.
    Group(Vec<Msg>),
    /// The ship was destroyed.
    Fell,
    /// Destroyed on a gate map: the killer's name, the cause and the place.
    GateFell(String, i64, lo_world::Pos),
    /// Hades: the time to come back is over.
    RaidOver,
    /// The calendar's events on this map.
    MapEvent(lo_world::events::Counts, lo_world::events::News),
    /// A group member's ability repairs the ship.
    Heal(groups::Heal),
}

/// See `Session::ach_tick`.
#[derive(Default)]
struct Travel {
    next: f64,
    last: Option<lo_world::Pos>,
    distance: f64,
    seconds: u32,
}

/// A portal jump's 3.05 s countdown (`world.jump`: `JumpInitiatedCommand`, then `jump_done`).
struct JumpState {
    at: f64,
    dest: i64,
    arrive: (f64, f64),
    /// The landing is next to the destination's return portal (`position.at_portal`), not an explicit point.
    at_portal: bool,
    /// An event gate's entry portal: the gate is set up on the way.
    event_gate: Option<String>,
    /// Out of Astral Ascension: the pilot's own equipment comes back.
    astral_exit: bool,
}

impl Session {
    fn new(hub: Arc<Hub>, sock: TcpStream, addr: SocketAddr) -> Session {
        let _ = sock.set_nodelay(true);
        let (rd, mut wr) = sock.into_split();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let pending = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let pending_w = pending.clone();
        tokio::spawn(async move {
            while let Some(data) = rx.recv().await {
                if wr.write_all(&data).await.is_err() {
                    break;
                }
                // Only `write` increments, and this writer is the only decrementer; the tick tasks send
                // through `tx` without counting, so the counter must not go below zero.
                if pending_w.load(std::sync::atomic::Ordering::Relaxed) > 0 {
                    pending_w.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
        });
        let game = hub.main.clone();
        let infiltration = Arc::new(Mutex::new(infiltration::Infiltration::new(
            game.infiltration.clone(),
        )));
        let (events_tx, events_rx) = tokio::sync::mpsc::unbounded_channel();
        Session {
            game,
            hub,
            seat: None,
            kick: Arc::default(),
            rd,
            tx,
            pending,
            alive: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            addr,
            secrets: Vec::new(),
            menu: templates::MenuState::default(),
            quest: quest::Quests::default(),
            events_tx,
            events_rx,
            notice: Default::default(),
            streak: Default::default(),
            held: Vec::new(),
            travel: Travel::default(),
            fire: Default::default(),
            gear: Default::default(),
            jump_cpu: Default::default(),
            hero_effects: Default::default(),
            tech: Default::default(),
            abilities: Default::default(),
            gear_shown: Default::default(),
            wish: None,
            hull: Default::default(),
            hurt_at: Default::default(),
            rng: Random::default(),
            map_pending: false,
            welcomed: false,
            clan_rooms: Vec::new(),
            group_room: None,
            trade: Default::default(),
            pair: Vec::new(),
            ready_n: 0,
            last_config: 0.0,
            map_size: (0, 0),
            radiation_since: None,
            next_radiation: 0.0,
            next_look: 0.0,
            beacon_radiation: false,
            sent_lists: std::collections::HashSet::new(),
            logout: None,
            logged_out: Arc::new(tokio::sync::Notify::new()),
            last_window: None,
            contacts_last: Some(contacts::Rows::new()),
            play_start: None,
            gates_sent: None,
            rzone_queued: false,
            map: None,
            attack: Arc::new(Mutex::new(None)),
            selected: Arc::new(Mutex::new(None)),
            hits: Default::default(),
            kill_screen: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            friend_warned: false,
            last_pvp: 0.0,
            death: Arc::new(Mutex::new(None)),
            pet_active: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            pet_fuel_clock: 0.0,
            pet_fuel_sent: 0,
            pet_next_fuel_msg: 0.0,
            pet_tick_at: 0.0,
            pet_next_shot: 0.0,
            pet_next_second: 0.0,
            pet_heat_sent: 0,
            pet_next_heat_msg: 0.0,
            pet_last_fight: 0.0,
            pet_locate: std::collections::BTreeMap::new(),
            pet_targets_sent: std::collections::BTreeMap::new(),
            pet_next_locate: 0.0,
            pet_csr_end: 0.0,
            pet_csr_ready: 0.0,
            pet_rep_state: None,
            pet_link_end: 0.0,
            pet_link_ready: 0.0,
            pet_release_end: 0.0,
            pet_release_ready: 0.0,
            pet_kamikaze_ready: 0.0,
            pet_mine_ready: 0.0,
            pet_shooting: None,
            infiltration,
            jump: None,
            deferred_stats: None,
            gate_ctx: None,
            extra_gates: Vec::new(),
            ctb: lo_game::ctb::Ctb::new(),
            station_assets: None,
            spaceball: lo_game::spaceball::Spaceball::new(),
            visit: None,
            gate_visit: None,
            gate_todo: Vec::new(),
            encounter: None,
            mode_visit: None,
            mode_todo: Vec::new(),
            mode_entry: modes::Entry::default(),
            mutiny: escort::Mutiny::default(),
            mode_home: None,
            escorting: Arc::default(),
            boss_fight: Arc::default(),
            boss_saved: None,
            gate_start: std::collections::HashMap::new(),
            events_here: Default::default(),
            ball_id: Arc::new(Mutex::new(None)),
            ball_hits: Arc::new(Mutex::new(std::collections::VecDeque::new())),
            ball_goals: std::collections::BTreeMap::new(),
            ball_next: 0.0,
            map_ready: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            near_gate: None,
            gate_peace: false,
            station_inside: None,
            peace_void: false,
            equip_ready: None,
            combat_at: Arc::new(Mutex::new(0.0)),
            attack_until: 0.0,
        }
    }

    /// Where the station of a company's X-1 map is.
    fn home_station(&self, home: i64) -> (f64, f64) {
        let (fac, map_id) = {
            let p = self.game.lock();
            let fac = p.d["pilot"].get("factionId").and_then(Value::as_i64);
            (fac, p.d["position"]["mapId"].as_i64().unwrap_or(5))
        };
        let links = &self.game.links;
        let station = self.game.templates.station(links, home, fac);
        let at = station.and_then(|s| Some((s.get("posX")?.as_f64()?, s.get("posY")?.as_f64()?)));
        at.unwrap_or_else(|| {
            let (x, y) = links.arrival(map_id, home, fac);
            (x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0))
        })
    }

    /// `Auction.handle`: the ended periods' settlement (and the auto bids) before the reply.
    fn auction_settle(
        &mut self,
        game: &Arc<Player>,
        p: &mut Profile,
        now: f64,
        auto: bool,
    ) -> Vec<Msg> {
        Self::auction_settle_msgs(
            game,
            p,
            &mut self.rng,
            &mut self.menu.status_cache,
            now,
            auto,
        )
    }

    /// `Auction.settle` + `Auction.auto` (the tick and the requests share it).
    fn auction_settle_msgs(
        game: &Arc<Player>,
        p: &mut Profile,
        rng: &mut Random,
        menu: &mut serde_json::Map<String, Value>,
        now: f64,
        auto: bool,
    ) -> Vec<Msg> {
        let log = |s: &str| game.log(s);
        let lang = game.shop.lang.clone();
        let mut reward = |p: &mut Profile, loot: &str, n: i64| {
            game.shop
                .reward(
                    &game.items,
                    &game.ship_modules,
                    &game.skill_tree,
                    &game.settings,
                    Some(&game.cal),
                    p,
                    rng,
                    menu,
                    loot,
                    n,
                    1,
                    now,
                    &log,
                )
                .unwrap_or_default()
        };
        let mut gain = |p: &mut Profile, kind: &str, n: i64| match kind {
            "credits" => ranks::gain_currency(p, "credits", n, Some("auction_bookMoneyBack"), ""),
            "uridium" => {
                ranks::gain_currency(p, "uridium", n, Some("auction_bookMoneyBack"), "");
                game.bank.accrue(p, n, Some("auction_bookMoneyBack"));
            }
            _ => {}
        };
        let mut money = |p: &Profile| game.shop.money_msgs(&game.items, p);
        let mut mail = |p: &mut Profile, loot: &str, kind: &str, amount: i64, msg_type: i64| {
            let extra = json!({"lootId": loot, "auctionType": kind, "amount": amount,
                               "msgType": msg_type, "auctionId": 0});
            let Some(extra) = extra.as_object() else {
                return Vec::new();
            };
            let rec = lo_game::mail::add_record(p, now, 60, "", "", "", 0, extra, true);
            vec![(
                "UserMessageNewCommand".to_string(),
                json!({"userMessageInfoCommand": lo_game::mail::info(p, &rec, true),
                       "unreadCount": lo_game::mail::unread(p)}),
            )]
        };
        let mut msgs = game.auction.settle(
            &game.shop,
            &game.items,
            &game.settings,
            p,
            now,
            &mut reward,
            &mut gain,
            &mut money,
            &mut mail,
            &lang,
            &log,
        );
        if auto {
            msgs.extend(game.auction.auto(
                &game.shop,
                &game.items,
                &game.settings,
                p,
                now,
                &lang,
                &log,
            ));
        }
        msgs
    }

    /// One quest event (`quest.py`'s `event`): the active quests advance and their rewards are paid.
    async fn run_quest_event(
        &mut self,
        kind: &str,
        kw: serde_json::Map<String, Value>,
    ) -> Vec<(String, Value)> {
        let game = self.game.clone();
        let now = lo_core::pytime::now();
        let log = |s: &str| game.log(s);
        let (msgs, completed) = {
            let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let ctx = quest::QuestCtx {
                data: &game.quests,
                links: &game.links,
                cal: &game.cal,
                settings: &game.settings,
                now,
            };
            let mult = 1.0
                + lo_game::booster::mods(&game.items, &mut p, &game.settings, now)
                    .iter()
                    .find(|(k, _)| k == "quest_reward")
                    .map_or(0.0, |(_, v)| *v);
            let mut rng = std::mem::take(&mut self.rng);
            let mut reward = |p: &mut Profile, loot: &str, n: i64| {
                game.shop
                    .reward(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        p,
                        &mut rng,
                        &self.menu.status_cache,
                        loot,
                        n,
                        1,
                        now,
                        &log,
                    )
                    .unwrap_or_default()
            };
            let res = self.quest.event(
                &ctx,
                &mut p,
                kind,
                &kw,
                mult,
                &mut |p, loot, n| {
                    game.quest_tax(p, loot, n);
                    reward(p, loot, n)
                },
                &log,
            );
            self.rng = rng;
            (res.msgs, res.completed)
        };
        if !completed.is_empty() {
            let mut p = game.lock();
            for quest in completed {
                p.ach("quest", json!({"id": quest}));
            }
        }
        msgs
    }

    /// `quest.tick`: every 5 s — the event's end, the 14-day limit, a quest's duration, the time-limit display and
    /// the daily/weekly list refresh.
    async fn quest_tick(&mut self) {
        // The world loop only ticks once the player's map is built (`game.tick` runs from it).
        if self.map.is_none() {
            return;
        }
        let game = self.game.clone();
        let now = lo_core::pytime::now();
        let log = |s: &str| game.log(s);
        let msgs = {
            let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let ctx = quest::QuestCtx {
                data: &game.quests,
                links: &game.links,
                cal: &game.cal,
                settings: &game.settings,
                now,
            };
            self.quest.tick(&ctx, &mut p, now, &log)
        };
        if !msgs.is_empty() {
            let _ = self.send_bundle(msgs, "quest: tick").await;
        }
    }

    /// The map's game events: the ordered progression systems (counters, achievements), then the active quests
    /// (`game.py`'s `ach_event`/`quest_event`). The session alone writes the profile and grants the rewards.
    fn on_events(&mut self, events: Vec<lo_core::GameEvent>) {
        let game = self.game.clone();
        let now = lo_core::pytime::now();
        let log = |s: &str| game.log(s);
        let (mut msgs, mut list) = (Vec::new(), Vec::new());
        {
            let mut p = game.lock();
            let mut bus = game.progressions.lock().unwrap_or_else(|e| e.into_inner());
            for ev in &events {
                msgs.extend(bus.apply(ev, &mut p, now, &log));
                let (kind, mut kw) = progression::event_kw(ev);
                if kind == "kill" {
                    kw.insert("radiation".into(), json!(self.radiation_since.is_some()));
                }
                if kind == "death" {
                    self.streak.reset();
                }
                list.push((kind.to_string(), kw));
            }
        }
        msgs.extend(self.progress(list, now));
        self.send_progress(msgs);
    }

    /// The events raised while the session worked (`Profile::ach`), and those they raise in turn.
    fn drain_events(&mut self) {
        let game = self.game.clone();
        let now = lo_core::pytime::now();
        let log = |s: &str| game.log(s);
        let mut msgs = Vec::new();
        // a quest's reward may complete an achievement or another quest: a few rounds, never an endless one
        for _ in 0..20 {
            let list = {
                let mut p = game.lock();
                if let Some(level) = game.kills.level_up(&mut p) {
                    let uid = p.user_id().unwrap_or(0);
                    msgs.push((
                        "LevelUpCommand".to_string(),
                        json!({"uid": uid, "newLevel": level}),
                    ));
                }
                let list = std::mem::take(&mut p.pending);
                let player = lo_core::PlayerId(p.user_id().unwrap_or(0).max(0) as u64);
                for (_, kw) in list.iter().filter(|(k, _)| k == "quest") {
                    let quest = kw.get("id").and_then(Value::as_i64).unwrap_or(0);
                    let ev = lo_core::GameEvent::QuestCompleted { player, quest };
                    let mut bus = game.progressions.lock().unwrap_or_else(|e| e.into_inner());
                    msgs.extend(bus.apply(&ev, &mut p, now, &log));
                }
                list
            };
            if list.is_empty() {
                break;
            }
            msgs.extend(self.progress(list, now));
        }
        self.send_progress(msgs);
    }

    /// Sends the messages of the events; an achievement notice waits until the client's map is loaded (`Achievements.held`).
    fn send_progress(&mut self, msgs: Vec<Msg>) {
        const HELD_MAX: usize = 20;
        let ready = self.map_ready.load(std::sync::atomic::Ordering::SeqCst);
        let notice = |m: &Msg| {
            let text = m.1.get("message").and_then(Value::as_str);
            text.is_some_and(|t| t.starts_with("0|A|ACG|"))
        };
        let (notices, mut msgs): (Vec<Msg>, Vec<Msg>) = msgs.into_iter().partition(notice);
        self.held.extend(notices);
        if ready {
            msgs.append(&mut self.held);
        } else {
            let extra = self.held.len().saturating_sub(HELD_MAX);
            self.held.drain(..extra);
        }
        if !msgs.is_empty() {
            let n = msgs.len();
            self.game
                .log(&format!("-> event ({n} messages, at end of step)"));
            let _ = self.tx.send(self.game.encode_msgs(msgs));
        }
    }

    /// One player's events through the Passes, the quests and the achievements, in `game.py`'s order (`ach_event`, `quest_event`).
    fn progress(
        &mut self,
        list: Vec<(String, serde_json::Map<String, Value>)>,
        now: f64,
    ) -> Vec<Msg> {
        let game = self.game.clone();
        let log = |s: &str| game.log(s);
        let mut p = game.lock();
        let ctx = quest::QuestCtx {
            data: &game.quests,
            links: &game.links,
            cal: &game.cal,
            settings: &game.settings,
            now,
        };
        let mods = game.mods(&mut p, &mut self.rng, now);
        let mult = 1.0
            + mods
                .get("quest_reward")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
        let map_id = p.d["position"].get("mapId").and_then(Value::as_i64);
        let mut out = Vec::new();
        for (kind, kw) in &list {
            let rng = &mut self.rng;
            let menu = &self.menu.status_cache;
            let mut reward = |p: &mut Profile, loot: &str, n: i64| {
                game.shop
                    .reward(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        p,
                        rng,
                        menu,
                        loot,
                        n,
                        1,
                        now,
                        &log,
                    )
                    .unwrap_or_default()
            };
            // Dispatch's gate does not count as a quest
            if !kw.get("dispatch").is_some_and(truthy) {
                out.extend(game.season.event(kind, kw, &game.cal, &mut p, now, &log));
                out.extend(game.battle_pass.event(
                    kind,
                    kw,
                    map_id,
                    &game.cal,
                    &game.settings,
                    &game.items,
                    &mut p,
                    now,
                    &mut reward,
                    &log,
                ));
                out.extend(
                    game.daily_rewards
                        .unity_event(kind, kw, &game.cal, &mut p, now, &log),
                );
                let q = self.quest.event(
                    &ctx,
                    &mut p,
                    kind,
                    kw,
                    mult,
                    &mut |p, loot, n| {
                        game.quest_tax(p, loot, n);
                        reward(p, loot, n)
                    },
                    &log,
                );
                out.extend(q.msgs);
                for quest in q.completed {
                    p.ach("quest", json!({"id": quest}));
                }
            }
            let period = |ev: &str| game.cal.period(ev, now).map_or(0, |(a, _)| a as i64);
            // a group member's kill is no achievement
            if !kw.get("group").is_some_and(truthy) {
                let (_, m) = game.achievement.event(kind, kw, &mut p, now, &period, &log);
                out.extend(m);
            }
        }
        out
    }

    /// `ach_tick`: once a second, the distance covered (a teleport does not count) and the position for the quests; once a minute,
    /// the play time.
    async fn ach_tick(&mut self, pos: lo_world::Pos, now: f64) {
        if now < self.travel.next {
            return;
        }
        self.travel.next = now + 1.0;
        let map_id = {
            let mut p = self.game.lock();
            let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            let dead = p.d["ship"]["hitPoints"].as_f64().unwrap_or(1.0) <= 0.0;
            let t = &mut self.travel;
            let last = t.last.replace(pos);
            t.seconds += 1;
            if dead {
                return;
            }
            let d = last.map_or(0.0, |l| l.distance(pos));
            if d < 2000.0 {
                t.distance += d;
            }
            if t.distance >= 1.0 {
                p.ach("distance", json!({"count": t.distance as i64}));
                t.distance = t.distance.fract();
            }
            if t.seconds >= 60 {
                t.seconds = 0;
                let company = self.game.links.company(map_id);
                let own = p.d["pilot"].get("factionId").and_then(Value::as_i64);
                let pet = self.pet_active.load(std::sync::atomic::Ordering::SeqCst);
                p.ach(
                    "minute",
                    json!({"pet": pet, "pvp_map": self.game.links.name(map_id).starts_with("4-"),
                           "enemy_map": company.is_some() && company != own}),
                );
                if lo_game::ship_ability::cloaked(&self.game.items, &p, now) {
                    p.ach("cloak_minute", json!({}));
                }
            }
            map_id
        };
        let kw = json!({"map": map_id, "x": pos.x as i64, "y": pos.y as i64, "ms": 1000});
        let kw = kw.as_object().cloned().unwrap_or_default();
        let msgs = self.run_quest_event("pos", kw).await;
        if !msgs.is_empty() {
            let _ = self.write(self.game.encode_msgs(msgs));
        }
    }

    /// `reward_msgs`: the gains' lines, the quick-buy prices and a new rank.
    pub(crate) fn gain_msgs(
        &self,
        p: &mut Profile,
        uid: i64,
        tot: &kill::Totals,
        o: &kill::Amounts,
        pos: Option<lo_world::Pos>,
        now: f64,
    ) -> Vec<Msg> {
        let game = &self.game;
        let mut msgs = kill::reward_msgs(&game.items, uid, tot, o);
        if o.credits != 0 || o.uridium != 0 {
            let menu = &self.menu.status_cache;
            let buy = &game.shop;
            msgs.extend(buy.quick_buy_msgs(&game.items, &game.settings, p, menu, None, now));
        }
        if o.ep == 0 && o.honor == 0 {
            return msgs;
        }
        // rank points changed: a crossed threshold shows at once
        if let Some((old, new)) = game.ranks.live_rank(p, &game.settings, game.who(), now) {
            game.log(&format!("   rank {old} -> {new}"));
            let up = old.as_i64().is_none_or(|o| new > o);
            for text in [
                if up { "rank_up" } else { "rank_down" }.to_string(),
                format!("rang_{new}"),
            ] {
                let (n, m) = game.items.legacy(&format!("0|A|STM|{text}"));
                msgs.push((n.to_string(), m));
            }
            let seed = game.templates.entry.get("seed").cloned();
            msgs.extend(game.badge(&seed.unwrap_or(Value::Null), p, pos, now));
        }
        msgs
    }

    pub(crate) fn ship_stats(&mut self, p: &mut Profile, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let mut msgs = stats::apply_stats(
            &game.items,
            &game.ship_modules,
            &game.skill_tree,
            &game.settings,
            p,
            &mut self.rng,
            now,
            Some(&game.cal),
        );
        let ctx = templates::Ctx {
            items: &game.items,
            maps: &game.links,
            markers: &game.markers,
            cal: &game.cal,
            settings: &game.settings,
            now,
            hook: &|_| None,
            daily: None,
        };
        msgs.extend(templates::menu_changes(&ctx, p, &mut self.menu));
        msgs
    }

    /// The drones that went up a level: their bonus, their look and their inventory entry.
    pub(crate) fn drones_up(&mut self, p: &mut Profile, up: &[Value], now: f64) -> Vec<Msg> {
        if up.is_empty() {
            return Vec::new();
        }
        let game = self.game.clone();
        let text = |x: &Value| {
            let loot = x["lootId"].as_str().unwrap_or("");
            format!("{} {}", loot.get(6..).unwrap_or(""), x["level"])
        };
        let names: Vec<String> = up.iter().map(text).collect();
        game.log(&format!("   drone leveled up: {}", names.join(", ")));
        let mut msgs = game.shop.drone_msgs(&game.items, p);
        msgs.extend(self.ship_stats(p, now));
        msgs.extend(up.iter().map(|x| game.shop.drone_item(p, x)));
        msgs
    }

    /// `npc_reward`: what a destroyed alien gives this player.
    async fn alien_reward(&mut self, d: lo_world::RewardDelta) {
        let Some((name, data)) = d.alien else {
            return;
        };
        let part = d.part;
        let mut events = Vec::new();
        if part.own {
            // Momentum and Stockpile: one charge per kill
            lo_game::ship_ability::charge(&self.game.items, &mut self.game.lock(), "kills", 1.0);
        } else {
            events.push(("kill".to_string(), self.group_kill(&name, &data)));
        }
        let game = self.game.clone();
        let now = lo_core::pytime::now();
        let pos = self.map_pos().await;
        let log = |s: &str| game.log(s);
        let base = kill::Amounts {
            ep: d.experience,
            honor: d.honor,
            credits: d.credits,
            uridium: d.uridium,
        };
        let msgs = {
            let mut p = game.lock();
            let uid = p.user_id().unwrap_or(0);
            let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            let boosts = lo_game::booster::mods(&game.items, &mut p, &game.settings, now);
            let mods = game.mods(&mut p, &mut self.rng, now);
            let o = game
                .kills
                .reward(
                    base,
                    &mods,
                    &game.links,
                    map_id,
                    &game.settings,
                    &p,
                    &mut self.rng,
                )
                .part(part.share, part.ratio);
            let reason = Some("bonus_abschussAlien");
            let tot = game.kills.gain(&mut p, &game.bank, o, reason, "");
            if part.own {
                self.fire.gun.killed(&game.lasers, &p, now);
                kill::note_kill(&mut p, &data["npc_id"], &o, now);
            }
            let msgs = self.gain_msgs(&mut p, uid, &tot, &o, pos, now);
            let mut msgs = self.notice.hold(msgs, now);
            if part.own {
                let points =
                    kill::drone_points(&game.items, &p, &name, &game.settings, &mut self.rng);
                let up = kill::add_drone_points(&game.items, &mut p, points);
                msgs.extend(self.drones_up(&mut p, &up, now));
            }
            if o.ep > 0 && self.pet_active.load(std::sync::atomic::Ordering::SeqCst) {
                let (pet, level) = lo_game::pet::gain_xp(
                    &game.items,
                    &mut p,
                    o.ep,
                    true,
                    &game.settings,
                    now,
                    &boosts,
                );
                if let Some(level) = level {
                    game.log(&format!("   P.E.T. leveled up: {level}"));
                    p.ach("pet_level", json!({"value": level}));
                }
                msgs.extend(pet);
            }
            if let Some((loot, hours, shown)) = kill::booster_drop(
                &game.items,
                &mut p,
                &name,
                &game.settings,
                &mut self.rng,
                now,
            ) {
                game.log(&format!("   booster found: {loot} ({hours} hours)"));
                msgs.push((
                    "BoosterFoundOnMapCommand".to_string(),
                    json!({"lootId": loot, "hours": shown}),
                ));
                msgs.push((
                    "AttributeBoosterUpdateCommand".to_string(),
                    lo_game::booster::update_cmd(&game.items, &mut p, &game.settings, &[], now),
                ));
                msgs.extend(self.ship_stats(&mut p, now));
            }
            if part.own && data["saturn"] == true {
                // the Saturn Transmitter's alien counts as an enemy pilot in the quests
                let own = p.d["pilot"]["factionId"].as_i64().unwrap_or(1);
                let foes: Vec<i64> = (1..=3).filter(|f| *f != own).collect();
                let faction = self.rng.choice(&foes);
                let mut kw = serde_json::Map::new();
                kw.insert("ship".into(), data["saturn_look"].clone());
                kw.insert("faction".into(), json!(faction));
                events.push(("kill_player".to_string(), kw));
            }
            if let Some(at) = d.at {
                msgs.extend(self.alien_drops(&mut p, &data, (at, part), &boosts, &mut events, now));
                msgs.extend(self.event_drops(&mut p, &data, (at, part), &boosts, &mut events, now));
            }
            if part.own {
                msgs.extend(self.event_gate_kill(&mut p, &data, now));
                if let Some(at) = d.at {
                    msgs.extend(self.mode_kill(&mut p, &data, (at.x, at.y), now));
                    self.experiment_kill(&data, at);
                }
            }
            if part.own
                && let Some((n, key)) = self.streak.kill(now)
                && game.settings.switch("kill_streak")
            {
                game.log(&format!("   kill streak: {n} ({key})"));
                let (n, m) = game.items.legacy(&format!("0|n|KSMSG|{key}"));
                msgs.push((n.to_string(), m));
                msgs.push(game.items.stm(key, &[]));
            }
            if part.own {
                let hint = lo_game::tips::WEALTHY_FAMOUS;
                msgs.extend(lo_game::tips::show(&game.settings, &mut p, hint, &log));
            }
            let who = if part.own {
                ""
            } else {
                ", hit by a group member"
            };
            let shared = if part.share > 1 {
                format!(" (group share 1/{}{who})", part.share)
            } else {
                String::new()
            };
            game.log(&format!(
                "   {name} destroyed{shared}: +{} EP, +{} honor, +{} credits, +{} uridium (level {})",
                o.ep, o.honor, o.credits, o.uridium, tot.level
            ));
            msgs
        };
        if !msgs.is_empty() {
            let _ = self.write(self.game.encode_msgs(msgs));
        }
        if part.own
            && let Some(at) = d.at
        {
            self.labyrinth_kill(&data, at, now);
        }
        let msgs = self.progress(events, now);
        self.send_progress(msgs);
    }

    async fn run(mut self) {
        self.game.log(&format!("connect {}", py_addr(self.addr)));
        let mut framer = Framer::new(true);
        let mut buf = vec![0u8; 65536];
        // `world.check_gates` runs on the world's 0.1 s step; the position is the map task's.
        let mut gates_tick = tokio::time::interval(std::time::Duration::from_millis(100));
        gates_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // `quest.tick` (timed quests, the 5 s list refresh).
        let mut quest_tick = tokio::time::interval(std::time::Duration::from_secs(5));
        quest_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let jump_at = self.jump.as_ref().map(|j| j.at);
            let kick = self.kick.clone();
            let n = tokio::select! {
                r = self.rd.read(&mut buf) => match r {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) => {
                        self.note_closed(&e);
                        break;
                    }
                },
                // `logout_done`: the connection closes after `0|l`
                () = self.logged_out.notified() => break,
                // The portal jump's countdown (`world.jump_done`).
                () = async {
                    match jump_at {
                        Some(at) => {
                            let secs = (at - lo_core::pytime::now()).max(0.0);
                            tokio::time::sleep(std::time::Duration::from_secs_f64(secs)).await;
                        }
                        None => std::future::pending::<()>().await,
                    }
                } => {
                    self.finish_jump().await;
                    continue;
                }
                // The same player connected again, or the server let go of them.
                () = kick.notified() => break,
                // `world.step` -> `check_gates`.
                _ = gates_tick.tick(), if self.seat.is_some() => {
                    let now = lo_core::pytime::now();
                    self.pet_tick(now).await;
                    self.check_gates(now).await;
                    self.ctb_tick(now).await;
                    self.spaceball_tick(now).await;
                    self.assets_tick().await;
                    self.labyrinth_tick(now).await;
                    self.map_events_tick(now);
                    self.gate_tick(now).await;
                    self.mode_tick(now).await;
                    if now >= self.next_look {
                        self.next_look = now + 1.0;
                        self.pair_tick(now);
                        self.experiment_tick(now).await;
                        self.escort_tick(now).await;
                        self.raid_tick(now);
                        self.boss_tick(now);
                        if let Some(link) = &self.map {
                            let _ = link.handle.try_send(self.game.look(link.player, now));
                        }
                    }
                    self.fire_tick(now).await;
                    self.hull_tick(now).await;
                    self.wish_tick(now).await;
                    self.gear_tick(now);
                    self.jump_cpu_tick(now).await;
                    self.ability_tick(now).await;
                    self.tech_tick(now).await;
                    let sums = self
                        .hits
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .flush(now);
                    if !sums.is_empty() {
                        let _ = self.tx.send(self.game.encode_own(sums));
                    }
                    let report = self.notice.flush(now);
                    if !report.is_empty() {
                        let _ = self.write(self.game.encode_msgs(report));
                    }
                    self.drain_events();
                    continue;
                }
                // The map's game events (`game.py`'s ach_event/quest_event): the session alone runs the
                // progression systems and grants the quests' rewards.
                Some(m) = self.events_rx.recv() => {
                    match m {
                        FromMap::Events(events) => self.on_events(events),
                        FromMap::Reward(d) => self.alien_reward(d).await,
                        FromMap::Pvp => self.last_pvp = lo_core::pytime::now(),
                        FromMap::Effects(e) => self.effects_changed(e),
                        FromMap::Infected(sec, source) => self.infected(sec, &source),
                        FromMap::Uncloak => {
                            let now = lo_core::pytime::now();
                            self.ability_reveal(now);
                            self.uncloak("msg_uncloaked", now);
                        }
                        FromMap::Saved(last_stand) => self.saved(last_stand).await,
                        FromMap::Killed(v) => self.player_kill(v).await,
                        FromMap::Clan(n) => self.clan_notice(n).await,
                        FromMap::Mail(m) => self.mail_arrived(m).await,
                        FromMap::Group(msgs) => self.group_told(msgs).await,
                        FromMap::Fell => self.group_death().await,
                        FromMap::Heal(h) => self.healed(h),
                        FromMap::GateFell(killer, cause, pos) => {
                            self.gate_death(killer, cause, pos, lo_core::pytime::now()).await;
                        }
                        FromMap::RaidOver => self.raid_over(lo_core::pytime::now()),
                        FromMap::MapEvent(counts, news) => {
                            self.map_event(counts, news, lo_core::pytime::now());
                        }
                        FromMap::PetItem(hash) => {
                            self.pickup(&hash, true).await;
                        }
                    }
                    self.drain_events();
                    continue;
                }
                // `quest.tick`: timed quests, the 14-day limit, the 5 s list refresh.
                _ = quest_tick.tick(), if self.seat.is_some() => {
                    self.quest_tick().await;
                    continue;
                }
            };
            let packets = match framer.feed(&buf[..n]) {
                Ok(p) => p,
                Err(e) => {
                    self.game.log(&format!("error\n{e}"));
                    break;
                }
            };
            for p in packets {
                if let Err(e) = self.on_packet(&p).await {
                    self.note_closed(&e);
                    self.close().await;
                    return;
                }
                self.drain_events();
                if let Err(e) = self.uridium_spent().await {
                    self.note_closed(&e);
                    self.close().await;
                    return;
                }
            }
        }
        self.close().await;
    }

    /// Uridium spent by the request just answered advances the Passes' "make a payment" quests (`ranks.money` -> `ach('recharge')`: in the
    /// real game, a payment).
    async fn uridium_spent(&mut self) -> std::io::Result<()> {
        let spent = {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut p.uridium_spent)
        };
        if spent {
            self.pass_event("recharge", None, lo_core::pytime::now())
                .await?;
        }
        Ok(())
    }

    /// `pet.tick`'s fuel: the P.E.T. uses its level's rate per minute while in space; the gauge goes out at most
    /// every 10 s, a warning comes at 10 % and an empty tank stops it.
    async fn pet_tick(&mut self, now: f64) {
        self.trade_tick(now);
        let active = self.pet_active.load(std::sync::atomic::Ordering::SeqCst);
        let dt = if !active || self.pet_tick_at == 0.0 {
            0.0
        } else {
            (now - self.pet_tick_at).min(5.0)
        };
        self.pet_tick_at = now;
        if !active {
            return;
        }
        let dead = {
            let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            p.d["ship"]
                .get("hitPoints")
                .and_then(Value::as_i64)
                .unwrap_or(1)
                <= 0
        };
        if dead {
            return;
        }
        let rate = {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            lo_game::pet::fuel_per_min(&self.game.items, &mut p, now, &self.game.settings)
        };
        self.pet_fuel_clock += rate * dt / 60.0;
        if self.pet_fuel_clock < 1.0 {
            return;
        }
        let used = self.pet_fuel_clock.floor() as i64;
        self.pet_fuel_clock -= used as f64;
        let max_fuel = lo_game::pet::max_fuel(&self.game.items);
        let (before, after, init) = {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let before = lo_game::pet::fuel(&p);
            let after = (before as i64 - used).max(0) as f64;
            p.d["pet"]["fuel"] = json!(after as i64);
            p.mark_dirty();
            (before, after, lo_game::pet::init_msg(&p))
        };
        let mut msgs: Vec<Msg> = Vec::new();
        if after <= 0.0 {
            let fuel_msg = {
                let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                lo_game::pet::fuel_msg(&self.game.items, &p)
            };
            msgs.push(fuel_msg);
            msgs.push(("PetOutOfFuelCommand".to_string(), json!({})));
            msgs.push(init);
            let (init, pid) = {
                let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                (lo_game::pet::init_msg(&p), lo_game::pet::uid(&p))
            };
            msgs.push(("PetDeactivationCommand".to_string(), json!({"petId": pid})));
            msgs.push(("ShipRemoveCommand".to_string(), json!({"userId": pid})));
            msgs.push(init);
            msgs.push((
                "LegacyModule".to_string(),
                json!({"message": "0|A|STM|msg_pet_out_of_fuel"}),
            ));
            self.pet_active
                .store(false, std::sync::atomic::Ordering::SeqCst);
            if let Some(link) = &self.map {
                let _ = link.handle.try_send(lo_world::MapCmd::PetDeactivate {
                    player: link.player,
                });
            }
            self.game.log("   P.E.T. stopped (msg_pet_out_of_fuel)");
        } else {
            if after <= max_fuel * 0.1 && before > max_fuel * 0.1 {
                msgs.push((
                    "LegacyModule".to_string(),
                    json!({"message": "0|A|STM|msg_pet_running_out_of_fuel"}),
                ));
            }
            if after as i64 != self.pet_fuel_sent && now >= self.pet_next_fuel_msg {
                self.pet_fuel_sent = after as i64;
                self.pet_next_fuel_msg = now + 10.0;
                let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                msgs.push(lo_game::pet::fuel_msg(&self.game.items, &p));
            }
        }
        if !msgs.is_empty() && self.write(self.game.encode_msgs(msgs)).is_err() {
            // the connection is gone; the session closes on its own
        }
        // `pet.each_second`: HEAT rises while in space, faster in combat; the gauge goes out at most every 5 s and
        // the level-up sends the gauge and the HP (HEAT's HP bonus).
        if now >= self.pet_next_second {
            self.pet_next_second = now + 1.0;
            // G-HR1's second (`pet.release_step`): HEAT drops, the P.E.T. spends HP, aliens in range take damage.
            if self.pet_release_end > 0.0 {
                if now >= self.pet_release_end {
                    self.pet_release_end = 0.0;
                    let msgs = {
                        let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let cooldown =
                            lo_game::pet::gear_value(&self.game.items, &mut p, 20, "cooldown_sec");
                        self.pet_release_ready = now + cooldown;
                        p.d["pet"]["gear"] = json!(2);
                        p.mark_dirty();
                        vec![
                            lo_game::pet::release_visual(&p, false),
                            lo_game::pet::select_msg(&p),
                            (
                                "PetGearActivationChangeCommand".to_string(),
                                json!({"gearType": {"_": "PetGearTypeModule", "typeValue": 20},
                                       "active": false}),
                            ),
                        ]
                    };
                    let _ = self.write(self.game.encode_msgs(msgs));
                } else {
                    let (msgs, blast) = {
                        let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let items = &self.game.items;
                        let heat_sec = lo_game::pet::gear_value(items, &mut p, 20, "heat_sec");
                        lo_game::pet::add_heat(items, &mut p, now, -heat_sec);
                        let hp_sec = lo_game::pet::gear_value(items, &mut p, 20, "hp_sec");
                        let max_hp = lo_game::pet::hp_max_now(items, &mut p, now) as f64;
                        let hp = (lo_game::pet::hp_now(&p) - hp_sec).max(1.0).min(max_hp);
                        p.d["pet"]["hp"] = json!(hp as i64);
                        p.mark_dirty();
                        let msgs = vec![
                            lo_game::pet::hp_msg(items, &mut p, now),
                            lo_game::pet::heat_msg(items, &mut p, now),
                        ];
                        let blast = (
                            (lo_game::pet::gear_value(items, &mut p, 20, "range")
                                * self.game.settings.multiplier("pet_range", None)),
                            lo_game::pet::gear_value(items, &mut p, 20, "damage_per_sec"),
                        );
                        (msgs, blast)
                    };
                    let _ = self.write(self.game.encode_msgs(msgs));
                    if blast.0 > 0.0 {
                        if let Some(link) = &self.map {
                            let _ = link.handle.try_send(lo_world::MapCmd::PetBlast {
                                player: link.player,
                                range: blast.0,
                                damage: blast.1 as i64,
                            });
                        }
                    }
                    self.pet_last_fight = now;
                    let heat = {
                        let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        (lo_game::pet::heat_now(&p), lo_game::pet::hp_now(&p))
                    };
                    let hp_sec = {
                        let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        lo_game::pet::gear_value(&self.game.items, &mut p, 20, "hp_sec")
                    };
                    if heat.0 <= 0.0 || heat.1 <= hp_sec {
                        self.pet_release_end = 0.0;
                        let msgs = {
                            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                            let cooldown = lo_game::pet::gear_value(
                                &self.game.items,
                                &mut p,
                                20,
                                "cooldown_sec",
                            );
                            self.pet_release_ready = now + cooldown;
                            p.d["pet"]["gear"] = json!(2);
                            p.mark_dirty();
                            vec![
                                lo_game::pet::release_visual(&p, false),
                                lo_game::pet::select_msg(&p),
                                (
                                    "PetGearActivationChangeCommand".to_string(),
                                    json!({"gearType": {"_": "PetGearTypeModule", "typeValue": 20},
                                           "active": false}),
                                ),
                            ]
                        };
                        let _ = self.write(self.game.encode_msgs(msgs));
                    }
                }
            }
            // the locator gears: the arrow to the chosen target, and their lists refreshed every 5 s
            let gear_now = {
                let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                p.d["pet"].get("gear").and_then(Value::as_i64).unwrap_or(0)
            };
            if matches!(gear_now, 6 | 7) {
                let range = if self.game.settings.switch("infinite_pet_range") {
                    1e9
                } else {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    lo_game::pet::gear_value(&self.game.items, &mut p, gear_now, "range")
                        * self.game.settings.multiplier("pet_range", None)
                };
                let chosen = self.pet_locate.get(&gear_now).copied();
                let Some(me) = self.map.as_ref().map(|l| l.player) else {
                    return;
                };
                let spot = self
                    .map_ask(|reply| lo_world::MapCmd::LocatorSpot {
                        player: me,
                        enemy: (gear_now == 6).then_some(chosen).flatten(),
                        ore: (gear_now == 7).then_some(chosen).flatten(),
                        range,
                        reply,
                    })
                    .await
                    .flatten();
                let (x, y) = spot.map(|(x, y)| (x as i64, y as i64)).unwrap_or((-1, -1));
                let msgs = vec![("PetGearLocatorUpdate".to_string(), json!({"x": x, "y": y}))];
                let _ = self.write(self.game.encode_msgs(msgs));
                if now >= self.pet_next_locate {
                    self.pet_next_locate = now + 5.0;
                    let installed: Vec<i64> = {
                        let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        lo_game::pet::installed_gears(&self.game.items, &mut p)
                            .keys()
                            .copied()
                            .collect()
                    };
                    if let Some((enemies, ores)) = self
                        .map_ask(|reply| lo_world::MapCmd::LocatorTargets { reply })
                        .await
                    {
                        let mut msgs = Vec::new();
                        for g in [6i64, 7] {
                            if !installed.contains(&g) {
                                continue;
                            }
                            let values = if g == 6 { &enemies } else { &ores };
                            if self.pet_targets_sent.get(&g) != Some(values) {
                                self.pet_targets_sent.insert(g, values.clone());
                                msgs.push(lo_game::pet::locator_msg(g, values));
                            }
                        }
                        if !msgs.is_empty() {
                            let _ = self.write(self.game.encode_msgs(msgs));
                        }
                    }
                }
            }
            let combat = *self.combat_at.lock().unwrap_or_else(|e| e.into_inner());
            let combat_sec = lo_game::pet::heat_combat_sec(&self.game.items);
            let fighting = now - combat.max(self.pet_last_fight) < combat_sec;
            let (leveled, heat, level, msgs) = {
                let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                let gain = lo_game::pet::heat_gain(&self.game.items, &mut p, fighting);
                let leveled = lo_game::pet::add_heat(&self.game.items, &mut p, now, gain);
                let heat = lo_game::pet::heat_now(&p) as i64;
                let level = lo_game::pet::heat_lv(&self.game.items, &mut p, now);
                let mut msgs: Vec<Msg> = Vec::new();
                if leveled {
                    msgs.push(lo_game::pet::heat_msg(&self.game.items, &mut p, now));
                    msgs.push(lo_game::pet::hp_msg(&self.game.items, &mut p, now));
                } else if heat != self.pet_heat_sent && now >= self.pet_next_heat_msg {
                    msgs.push(lo_game::pet::heat_msg(&self.game.items, &mut p, now));
                }
                (leveled, heat, level, msgs)
            };
            if leveled {
                self.pet_heat_sent = heat;
                self.pet_next_heat_msg = now + 5.0;
                self.game
                    .log(&format!("   P.E.T. HEAT level {level} ({heat} points)"));
            } else if heat != self.pet_heat_sent {
                self.pet_heat_sent = heat;
                self.pet_next_heat_msg = now + 5.0;
            }
            if !msgs.is_empty() {
                let _ = self.write(self.game.encode_msgs(msgs));
            }
            // G-REP heals the P.E.T. itself and its shield regenerates, both out of combat (`pet.each_second`).
            let combat = *self.combat_at.lock().unwrap_or_else(|e| e.into_inner());
            let out_of_combat = now - combat.max(self.pet_last_fight)
                >= lo_game::pet::out_of_combat_sec(&self.game.items);
            let msgs = {
                let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                let items = &self.game.items;
                let mut out: Vec<Msg> = Vec::new();
                let gear = p.d["pet"].get("gear").and_then(Value::as_i64).unwrap_or(0);
                let hp = lo_game::pet::hp_now(&p);
                let max_hp = lo_game::pet::hp_max_now(items, &mut p, now);
                if gear == 9 && hp < max_hp as f64 && out_of_combat {
                    let gain = lo_game::pet::gear_value(items, &mut p, 9, "hp_sec");
                    let hp = (hp + gain).min(max_hp as f64);
                    p.d["pet"]["hp"] = json!(hp as i64);
                    p.mark_dirty();
                    out.push(lo_game::pet::hp_msg(items, &mut p, now));
                }
                // G-KK1: HP below the threshold and an enemy at hand -> straight at it and explodes (`pet.kamikaze`).
                {
                    let due = {
                        let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let items = &self.game.items;
                        let gear = p.d["pet"].get("gear").and_then(Value::as_i64).unwrap_or(0);
                        let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(1);
                        let name = self.game.links.name(map_id);
                        let start_map = matches!(name.as_str(), "1-1" | "2-1" | "3-1");
                        let threshold = lo_game::pet::gear_value(items, &mut p, 10, "threshold");
                        let ship = &p.d["ship"];
                        let ship_hurt = ship.get("hitPoints").and_then(Value::as_i64).unwrap_or(1)
                            <= (ship.get("hitMax").and_then(Value::as_i64).unwrap_or(1) as f64
                                * threshold) as i64;
                        let pet_hurt = lo_game::pet::hp_now(&p)
                            <= lo_game::pet::hp_max_now(items, &mut p, now) as f64 * threshold;
                        gear == 10
                            && !start_map
                            && now >= self.pet_kamikaze_ready
                            && (ship_hurt || pet_hurt)
                            && self
                                .attack
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .is_some()
                    };
                    if due {
                        let (range, damage, cooldown) = {
                            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                            let items = &self.game.items;
                            (
                                (lo_game::pet::gear_value(items, &mut p, 10, "range")
                                    * self.game.settings.multiplier("pet_range", None)),
                                lo_game::pet::gear_value(items, &mut p, 10, "damage"),
                                lo_game::pet::gear_value(items, &mut p, 10, "cooldown_sec"),
                            )
                        };
                        self.pet_kamikaze_ready = now + cooldown;
                        {
                            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                            p.d["pet"]["gear"] = json!(2);
                            p.mark_dirty();
                        }
                        if let Some(link) = &self.map {
                            let _ = link.handle.try_send(lo_world::MapCmd::PetKamikaze {
                                player: link.player,
                                range,
                                damage: damage as i64,
                            });
                        }
                        let msgs = vec![
                            lo_game::pet::select_msg(
                                &self.game.profile.lock().unwrap_or_else(|e| e.into_inner()),
                            ),
                            (
                                "PetGearActivationChangeCommand".to_string(),
                                json!({"gearType": {"_": "PetGearTypeModule", "typeValue": 10},
                                   "active": false}),
                            ),
                        ];
                        let _ = self.write(self.game.encode_msgs(msgs));
                    }
                }
                // HP Link ends after its duration: the visual closes, the gear returns to guard (`pet.end_link`).
                if self.pet_link_end > 0.0 && now >= self.pet_link_end {
                    self.pet_link_end = 0.0;
                    let msgs = {
                        let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let ship = p.user_id().unwrap_or(0).max(0);
                        p.d["pet"]["gear"] = json!(2);
                        p.mark_dirty();
                        vec![
                            lo_game::pet::link_visual(&p, false, ship),
                            lo_game::pet::select_msg(&p),
                            (
                                "PetGearActivationChangeCommand".to_string(),
                                json!({"gearType": {"_": "PetGearTypeModule", "typeValue": 16},
                                   "active": false}),
                            ),
                        ]
                    };
                    let _ = self.write(self.game.encode_msgs(msgs));
                }
                // G-REP's button: on while the P.E.T. is hurt (`pet.each_second`)
                if lo_game::pet::installed_gears(items, &mut p).contains_key(&9) {
                    let hurt = lo_game::pet::hp_now(&p)
                        < lo_game::pet::hp_max_now(items, &mut p, now) as f64;
                    if self.pet_rep_state != Some(hurt) {
                        self.pet_rep_state = Some(hurt);
                        out.push((
                            "PetGearActivationChangeCommand".to_string(),
                            json!({"gearType": {"_": "PetGearTypeModule", "typeValue": 9},
                                   "active": hurt}),
                        ));
                    }
                }
                let shield = lo_game::pet::shield_now(&p);
                let max_shield = lo_game::pet::shield_max_now(items, &mut p, now);
                if shield < max_shield as f64 && out_of_combat {
                    let step = (max_shield as f64 * lo_game::pet::shield_regen(items)).max(1.0);
                    let shield = (shield + step).min(max_shield as f64);
                    p.d["pet"]["shield"] = json!(shield as i64);
                    p.mark_dirty();
                    out.push(lo_game::pet::shield_msg(items, &mut p, now));
                }
                out
            };
            if !msgs.is_empty() {
                let _ = self.write(self.game.encode_msgs(msgs));
            }
            // G-CSR2 (`pet.each_second`): a 5 s repair of the ship, 15 s cooldown, fuel on activation; the map
            // heals the ship too.
            let mut heal_gain = 0i64;
            let csr = {
                let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                let items = &self.game.items;
                let mut out: Vec<Msg> = Vec::new();
                let gear = p.d["pet"].get("gear").and_then(Value::as_i64).unwrap_or(0);
                if gear == 11 {
                    let hit_max = p.d["ship"]
                        .get("hitMax")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let hit = p.d["ship"]
                        .get("hitPoints")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let fuel = lo_game::pet::fuel(&p);
                    let cost = lo_game::pet::gear_value(items, &mut p, 11, "extra_fuel")
                        * self.game.settings.multiplier("pet_fuel", None);
                    let hp_sec = lo_game::pet::gear_value(items, &mut p, 11, "hp_sec");
                    let duration = lo_game::pet::gear_value(items, &mut p, 11, "duration_sec");
                    let cooldown = lo_game::pet::gear_value(items, &mut p, 11, "cooldown_sec");
                    let hurt = hit < hit_max && out_of_combat;
                    if hurt && now >= self.pet_csr_end && now >= self.pet_csr_ready && fuel >= cost
                    {
                        self.pet_csr_end = now + duration;
                        self.pet_csr_ready = self.pet_csr_end + cooldown;
                        p.d["pet"]["fuel"] = json!((fuel - cost) as i64);
                        p.mark_dirty();
                        let pid = lo_game::pet::uid(&p);
                        let uid = p.user_id().unwrap_or(0).max(0);
                        out.push((
                            "AbilityEffectActivationCommand".to_string(),
                            json!({"selectedAbilityId": 101, "activatorId": pid,
                                   "isPersistent": false, "targetIds": [uid]}),
                        ));
                    }
                    if hurt && now < self.pet_csr_end {
                        let hp = (hit as f64 + hp_sec).min(hit_max as f64) as i64;
                        p.d["ship"]["hitPoints"] = json!(hp);
                        p.mark_dirty();
                        out.push((
                            "HitpointInfoCommand".to_string(),
                            json!({"hitpoints": hp, "hitpointsMax": hit_max,
                                   "nanoHull": p.d["ship"].get("nanoHull").and_then(Value::as_i64).unwrap_or(0),
                                   "nanoHullMax": p.d["ship"].get("maxNanoHull").and_then(Value::as_i64).unwrap_or(0)}),
                        ));
                        // `heal_msgs`: the "+amount" number over the ship
                        let uid = p.user_id().unwrap_or(0).max(0);
                        let gain = hp - hit;
                        if gain > 0 {
                            let (n, m) = self
                                .game
                                .items
                                .legacy(&format!("0|A|HL|{uid}|{uid}|HPT|{hp}|{gain}"));
                            out.push((n.to_string(), m));
                        }
                        heal_gain = gain;
                    }
                }
                out
            };
            if !csr.is_empty() {
                let _ = self.write(self.game.encode_msgs(csr));
                if heal_gain > 0
                    && let Some(link) = &self.map
                {
                    let _ = link.handle.try_send(lo_world::MapCmd::HealShip {
                        player: link.player,
                        amount: heal_gain,
                    });
                }
            }
        }
        // `pet.fight`: a fighting gear (`GUARD`/`COMBO_GUARD`) fires at the ship's target with the P.E.T.'s lasers.
        let (active, gear) = {
            let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            (
                self.pet_active.load(std::sync::atomic::Ordering::SeqCst),
                p.d["pet"].get("gear").and_then(Value::as_i64).unwrap_or(0),
            )
        };
        let target_now = self
            .attack
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let shooting = matches!(gear, 2 | 12) && active && target_now.is_some();
        if let Some(shot) = self.pet_shooting {
            if !shooting || target_now.as_ref().map(|t| t.id) != Some(shot) {
                // the salvo ends when the target goes away, the gear changes or the P.E.T. stops
                self.pet_shooting = None;
                let msgs = self.pet_abort();
                let _ = self.write(self.game.encode_msgs(msgs));
            }
        }
        if !active || !matches!(gear, 2 | 12) || now < self.pet_next_shot {
            return;
        }
        let Some(target) = self
            .attack
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        else {
            return;
        };
        let damage = {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            lo_game::pet::laser_damage(
                &self.game.items,
                &self.game.lasers,
                &mut p,
                Some(&target.name),
                &mut self.rng,
                now,
                &self.game.combat,
            )
        };
        if damage <= 0 {
            return;
        }
        self.pet_next_shot = now + self.game.combat.laser_interval;
        self.pet_last_fight = now;
        if self.pet_shooting != Some(target.id) {
            self.pet_shooting = Some(target.id);
            let (lasers, ammo) = {
                let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                let count = lo_game::pet::lasers(&self.game.items, &mut p, now).len();
                let ammo = p.d["selected"]
                    .get("laser")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                (count, ammo)
            };
            self.game.log(&format!(
                "   P.E.T. firing: {} ({lasers} lasers, {ammo})",
                target.name
            ));
        }
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(lo_world::MapCmd::PetAttack {
                player: link.player,
                target: lo_core::EntityId(target.id.max(0) as u64),
                damage,
            });
        }
    }

    /// `pet.gear_request`/`launch_into`: a gear shortcut; an off P.E.T. launches in it.
    async fn pet_gear_select(&mut self, t: i64, opt: i64) -> std::io::Result<()> {
        // G-KK1: not on the starting maps, not while cooling down
        if t == 10 {
            let (start_map, ready) = {
                let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(1);
                let name = self.game.links.name(map_id);
                (
                    matches!(name.as_str(), "1-1" | "2-1" | "3-1"),
                    lo_core::pytime::now() >= self.pet_kamikaze_ready,
                )
            };
            if start_map || !ready {
                let msg = {
                    let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    lo_game::pet::select_msg(&p)
                };
                let mut msgs = vec![msg];
                if start_map {
                    let (n, m) = self
                        .game
                        .items
                        .legacy("0|A|STM|msg_pet_kamikaze-gear_not_on_start_maps");
                    msgs.push((n.to_string(), m));
                }
                self.write(self.game.encode_msgs(msgs))?;
                return Ok(());
            }
        }
        // G-MM1: single use, the selected gear does not change
        if t == 17 {
            let active = self.pet_active.load(std::sync::atomic::Ordering::SeqCst);
            if !active || lo_core::pytime::now() < self.pet_mine_ready {
                let msg = {
                    let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    lo_game::pet::select_msg(&p)
                };
                self.write(self.game.encode_msgs(vec![msg]))?;
                return Ok(());
            }
            let (arm, pulses, duration, gap, range, damage, cooldown) = {
                let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                let items = &self.game.items;
                let arm = lo_game::pet::gear_value(items, &mut p, 17, "arm_sec");
                let pulses = lo_game::pet::gear_value(items, &mut p, 17, "pulses").max(1.0) as i64;
                let duration = lo_game::pet::gear_value(items, &mut p, 17, "duration_sec");
                let gap = if pulses > 1 {
                    (duration - arm).max(0.0) / (pulses - 1) as f64
                } else {
                    0.0
                };
                (
                    arm,
                    pulses,
                    duration,
                    gap,
                    (lo_game::pet::gear_value(items, &mut p, 17, "range")
                        * self.game.settings.multiplier("pet_range", None)),
                    lo_game::pet::gear_value(items, &mut p, 17, "damage"),
                    lo_game::pet::gear_value(items, &mut p, 17, "cooldown_sec"),
                )
            };
            let _ = duration;
            self.pet_mine_ready = lo_core::pytime::now() + cooldown;
            if let Some(link) = &self.map {
                let _ = link.handle.try_send(lo_world::MapCmd::PetMine {
                    player: link.player,
                    arm,
                    pulses,
                    gap,
                    range,
                    damage: damage as i64,
                });
            }
            let msgs = vec![
                lo_game::pet::select_msg(
                    &self.game.profile.lock().unwrap_or_else(|e| e.into_inner()),
                ),
                (
                    "PetGearActivationChangeCommand".to_string(),
                    json!({"gearType": {"_": "PetGearTypeModule", "typeValue": 17},
                           "active": false}),
                ),
            ];
            self.write(self.game.encode_msgs(msgs))?;
            return Ok(());
        }
        let (owned, usable) = {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            (
                lo_game::pet::owned(&p),
                lo_game::pet::gear_list(&self.game.items, &mut p)
                    .into_iter()
                    .filter(|(_, _, ok)| *ok)
                    .map(|(t, _, _)| t)
                    .collect::<Vec<i64>>(),
            )
        };
        if !owned {
            return Ok(());
        }
        let active = self.pet_active.load(std::sync::atomic::Ordering::SeqCst);
        if !active && usable.contains(&t) && !self.pet_launch().await? {
            return Ok(());
        }
        if usable.contains(&t) && self.trade_gear(t) {
            return Ok(());
        }
        if self.pet_active.load(std::sync::atomic::Ordering::SeqCst) {
            let msgs = {
                let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                let items = &self.game.items;
                let ship = p.user_id().unwrap_or(0).max(0);
                let mut msgs: Vec<Msg> = Vec::new();
                // another gear selected: HP Link ends early (`pet.end_link`)
                if self.pet_link_end > 0.0 && t != 16 {
                    self.pet_link_end = 0.0;
                    p.d["pet"]["gear"] = json!(2);
                    let cooldown = lo_game::pet::gear_value(items, &mut p, 16, "cooldown_sec");
                    self.pet_link_ready = lo_core::pytime::now() + cooldown;
                    p.mark_dirty();
                    msgs.push(lo_game::pet::link_visual(&p, false, ship));
                    msgs.push(lo_game::pet::select_msg(&p));
                    msgs.push((
                        "PetGearActivationChangeCommand".to_string(),
                        json!({"gearType": {"_": "PetGearTypeModule", "typeValue": 16},
                                       "active": false}),
                    ));
                }
                if usable.contains(&t) {
                    p.d["pet"]["gear"] = json!(t);
                    p.mark_dirty();
                }
                let current = p.d["pet"].get("gear").and_then(Value::as_i64).unwrap_or(2);
                let chosen = self.pet_locate.get(&current).copied();
                msgs.push(lo_game::pet::select_msg_opt(&p, chosen));
                // another gear selected: Heat Release ends early (`pet.end_release`)
                if self.pet_release_end > 0.0 && t != 20 {
                    self.pet_release_end = 0.0;
                    let cooldown = lo_game::pet::gear_value(items, &mut p, 20, "cooldown_sec");
                    self.pet_release_ready = lo_core::pytime::now() + cooldown;
                    p.d["pet"]["gear"] = json!(2);
                    p.mark_dirty();
                    msgs.push(lo_game::pet::release_visual(&p, false));
                    msgs.push(lo_game::pet::select_msg(&p));
                    msgs.push((
                        "PetGearActivationChangeCommand".to_string(),
                        json!({"gearType": {"_": "PetGearTypeModule", "typeValue": 20},
                                       "active": false}),
                    ));
                }
                // G-HPL1 selected in space: the link starts and its visual opens
                if t == 16
                    && usable.contains(&t)
                    && self.pet_link_end == 0.0
                    && lo_core::pytime::now() >= self.pet_link_ready
                {
                    let duration = lo_game::pet::gear_value(items, &mut p, 16, "duration_sec");
                    self.pet_link_end = lo_core::pytime::now() + duration;
                    msgs.push(lo_game::pet::link_visual(&p, true, ship));
                }
                // G-HR1 selected in space with heat and off cooldown: the release starts
                if t == 20
                    && usable.contains(&t)
                    && self.pet_release_end == 0.0
                    && lo_core::pytime::now() >= self.pet_release_ready
                    && lo_game::pet::heat_now(&p) > 0.0
                {
                    let duration = lo_game::pet::gear_value(items, &mut p, 20, "duration_sec");
                    self.pet_release_end = lo_core::pytime::now() + duration;
                    msgs.push(lo_game::pet::release_visual(&p, true));
                }
                msgs
            };
            self.write(self.game.encode_msgs(msgs))?;
            if let Some(link) = &self.map {
                let _ = link.handle.try_send(lo_world::MapCmd::PetLink {
                    player: link.player,
                    linked: self.pet_link_end > 0.0,
                });
            }
            if matches!(t, 2 | 12) {
                self.pet_next_shot = 0.0;
            }
            if t == 8 && usable.contains(&t) {
                self.trade_open().await;
            }
            if matches!(t, 6 | 7) && opt > 0 {
                self.pet_locate.insert(t, opt);
            }
            let range = {
                let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                lo_game::pet::gear_value(&self.game.items, &mut p, t, "range")
                    * self.game.settings.multiplier("pet_range", None)
            };
            if let Some(link) = &self.map {
                let _ = link.handle.try_send(lo_world::MapCmd::PetGear {
                    player: link.player,
                    gear: t,
                    range,
                    ore_delay: lo_game::pet::ore_delay(&self.game.items),
                });
            }
        }
        Ok(())
    }

    /// `pet.launch`: the P.E.T. comes out passive at `follow_distance` from the ship; its messages and values are
    /// sent and the map starts following it. False when it cannot launch (dead ship, destroyed P.E.T., no fuel).
    async fn pet_launch(&mut self) -> std::io::Result<bool> {
        let now = lo_core::pytime::now();
        let (owned, dead, fuel, destroyed) = {
            let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            (
                lo_game::pet::owned(&p),
                p.d["ship"]
                    .get("hitPoints")
                    .and_then(Value::as_i64)
                    .unwrap_or(1)
                    <= 0,
                lo_game::pet::fuel(&p),
                lo_game::pet::destroyed(&p),
            )
        };
        if !owned || dead || self.trade_locked(now) {
            return Ok(false);
        }
        if destroyed {
            let (button, init) = {
                let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                (
                    lo_game::pet::repair_button(&self.game.items, &p, &self.game.settings),
                    lo_game::pet::init_msg(&p),
                )
            };
            let msgs = vec![
                button,
                (
                    "LegacyModule".to_string(),
                    json!({"message": "0|A|STM|msg_pet_is_dead"}),
                ),
                init,
            ];
            self.write(self.game.encode_msgs(msgs))?;
            return Ok(false);
        }
        if fuel <= 0.0 {
            let init = {
                let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                lo_game::pet::init_msg(&p)
            };
            let msgs = vec![
                (
                    "LegacyModule".to_string(),
                    json!({"message": "0|A|STM|msg_pet_no_fuel_to_launch"}),
                ),
                init,
            ];
            self.write(self.game.encode_msgs(msgs))?;
            return Ok(false);
        }
        let Some(me) = self.map.as_ref().map(|l| l.player) else {
            return Ok(false);
        };
        let (uid, speed, hp, max_hp, shield, max_shield) = {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let items = &self.game.items;
            (
                lo_game::pet::uid(&p),
                lo_game::pet::speed(&p),
                lo_game::pet::hp_now(&p) as i64,
                lo_game::pet::hp_max_now(items, &mut p, now),
                lo_game::pet::shield_now(&p) as i64,
                lo_game::pet::shield_max_now(items, &mut p, now),
            )
        };
        let follow = lo_game::pet::follow_distance(&self.game.items);
        let Some(pos) = self
            .map_ask(|reply| lo_world::MapCmd::PetActivate {
                player: me,
                id: uid,
                speed,
                follow,
                laser_range: self.game.combat.laser_range
                    * self.game.settings.multiplier("weapon_range", None),
                hp,
                max_hp,
                shield,
                max_shield,
                reply,
            })
            .await
        else {
            return Ok(false);
        };
        let (activation, status, gears, select, heat, logline, fuel_now) = {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let items = &self.game.items;
            let activation = lo_game::pet::activation_msg(items, &mut p, pos.0, pos.1);
            let status = lo_game::pet::status_msg(items, &mut p, now);
            let gears = lo_game::pet::gear_msgs(items, &mut p);
            let select = lo_game::pet::select_msg(&p);
            let heat = lo_game::pet::heat_msg_for(items, &mut p, now, true);
            let fuel_now = lo_game::pet::fuel(&p);
            let lasers = lo_game::pet::lasers(items, &mut p, now).len();
            let gear = p.d["pet"].get("gear").and_then(Value::as_i64).unwrap_or(1);
            let logline = format!(
                "   P.E.T. launched: level {}, HP {}/{}, shield {}, fuel {}, {} lasers, gear {gear}",
                lo_game::pet::level(&p),
                lo_game::pet::hp_now(&p) as i64,
                lo_game::pet::hp_max_now(items, &mut p, now),
                lo_game::pet::shield_now(&p) as i64,
                fuel_now as i64,
                lasers
            );
            (activation, status, gears, select, heat, logline, fuel_now)
        };
        let mut msgs = vec![activation, status];
        msgs.extend(gears);
        msgs.push(select);
        // `locator_msgs`: the equipped locators' target lists (the client replaces them).
        if let Some((enemies, ores)) = self
            .map_ask(|reply| lo_world::MapCmd::LocatorTargets { reply })
            .await
        {
            let installed: Vec<i64> = {
                let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                lo_game::pet::installed_gears(&self.game.items, &mut p)
                    .keys()
                    .copied()
                    .collect()
            };
            for gear in [6i64, 7] {
                if installed.contains(&gear) {
                    let values = if gear == 6 { &enemies } else { &ores };
                    msgs.push(lo_game::pet::locator_msg(gear, values));
                    self.pet_targets_sent.insert(gear, values.clone());
                }
            }
        }
        msgs.push(heat);
        self.write(self.game.encode_msgs(msgs))?;
        self.pet_active
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.pet_fuel_sent = fuel_now as i64;
        self.pet_fuel_clock = 0.0;
        self.pet_next_fuel_msg = 0.0;
        self.pet_tick_at = now;
        self.pet_next_shot = now;
        self.pet_next_second = now + 1.0;
        self.pet_next_heat_msg = 0.0;
        {
            let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            self.pet_heat_sent = lo_game::pet::heat_now(&p) as i64;
        }
        let (gear, range) = {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let gear = p.d["pet"].get("gear").and_then(Value::as_i64).unwrap_or(1);
            let range = lo_game::pet::gear_value(&self.game.items, &mut p, gear, "range")
                * self.game.settings.multiplier("pet_range", None);
            (gear, range)
        };
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(lo_world::MapCmd::PetGear {
                player: link.player,
                gear,
                range,
                ore_delay: lo_game::pet::ore_delay(&self.game.items),
            });
        }
        self.game.log(&logline);
        Ok(true)
    }

    /// `pet.repair`: a destroyed P.E.T. comes back with `repair_hp` of its HP and its shield, paid in uridium
    /// (`repair_pet`); without enough uridium the repair button and the text come back.
    fn pet_repair(&mut self) -> std::io::Result<()> {
        let now = lo_core::pytime::now();
        let (owned, destroyed, cost, uridium) = {
            let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            (
                lo_game::pet::owned(&p),
                lo_game::pet::destroyed(&p),
                lo_game::pet::repair_cost_now(&self.game.items, &p, &self.game.settings),
                p.d["pilot"]
                    .get("uridium")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
            )
        };
        if !owned || !destroyed {
            return Ok(());
        }
        if uridium < cost {
            let button = {
                let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                lo_game::pet::repair_button(&self.game.items, &p, &self.game.settings)
            };
            let msgs = vec![
                (
                    "LegacyModule".to_string(),
                    json!({"message": "0|A|STM|not_enough_uridium"}),
                ),
                button,
            ];
            self.write(self.game.encode_msgs(msgs))?;
            return Ok(());
        }
        let (msgs, log) = {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            if cost > 0 {
                lo_game::ranks::gain_currency(&mut p, "uridium", -cost, Some("repair_pet"), "");
            }
            let (hp, shield) = lo_game::pet::repair_values(&self.game.items, &mut p, now);
            p.d["pet"]["destroyed"] = json!(false);
            p.d["pet"]["hp"] = json!(hp);
            p.d["pet"]["shield"] = json!(shield);
            p.mark_dirty();
            let button = lo_game::pet::repair_button(&self.game.items, &p, &self.game.settings);
            let init = lo_game::pet::init_msg(&p);
            let mut msgs: Vec<Msg> = vec![
                ("PetRepairCompleteCommand".to_string(), json!({})),
                init,
                button,
            ];
            if cost > 0 {
                msgs.extend(self.game.shop.money_msgs(&self.game.items, &p));
            }
            (msgs, format!("   P.E.T. repaired ({cost} U)"))
        };
        self.write(self.game.encode_msgs(msgs))?;
        self.game.log(&log);
        Ok(())
    }

    /// `pet.buy_fuel`: the shortcut buys 1,000 units of fuel with uridium (`fuel_buy`, `service_price` of the
    /// panel), only while the P.E.T. is in space and with room left in the tank.
    fn pet_buy_fuel(&mut self) -> std::io::Result<()> {
        let active = self.pet_active.load(std::sync::atomic::Ordering::SeqCst);
        let (count, price) = lo_game::pet::fuel_buy(&self.game.items, &self.game.settings);
        let stm = |key: &str| {
            let (n, m) = self.game.items.legacy(&format!("0|A|STM|{key}"));
            (n.to_string(), m)
        };
        if !active {
            let msgs = vec![stm("log_msg_bought_fuel_hotkey_inactive")];
            self.write(self.game.encode_msgs(msgs))?;
            return Ok(());
        }
        let (fuel, max_fuel, uridium) = {
            let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            (
                lo_game::pet::fuel(&p),
                lo_game::pet::max_fuel(&self.game.items),
                p.d["pilot"]
                    .get("uridium")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
            )
        };
        if fuel + count as f64 > max_fuel {
            let msgs = vec![stm("log_msg_bought_fuel_hotkey_full")];
            self.write(self.game.encode_msgs(msgs))?;
            return Ok(());
        }
        if uridium < price {
            let msgs = vec![stm("not_enough_uridium")];
            self.write(self.game.encode_msgs(msgs))?;
            return Ok(());
        }
        let (msgs, log) = {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            lo_game::ranks::gain_currency(&mut p, "uridium", -price, Some("buy_PETFUEL"), "");
            let fuel = lo_game::pet::fuel(&p) + count as f64;
            p.d["pet"]["fuel"] = json!(fuel.min(max_fuel) as i64);
            p.mark_dirty();
            let mut msgs: Vec<Msg> = vec![
                lo_game::pet::fuel_msg(&self.game.items, &p),
                (
                    "LegacyModule".to_string(),
                    json!({"message": "0|A|STM|log_msg_bought_fuel_hotkey"}),
                ),
            ];
            msgs.extend(self.game.shop.money_msgs(&self.game.items, &p));
            (msgs, format!("   P.E.T. fuel bought: +{count} ({price} U)"))
        };
        self.write(self.game.encode_msgs(msgs))?;
        self.game.log(&log);
        Ok(())
    }

    /// `pet.abort_msgs`: the client keeps the P.E.T.'s laser salvo going until it is stopped.
    fn pet_abort(&mut self) -> Vec<Msg> {
        let pid = {
            let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            lo_game::pet::uid(&p)
        };
        vec![
            (
                "PetLaserAttackStopCommand".to_string(),
                json!({"petId": pid}),
            ),
            ("AttackAbortLaserCommand".to_string(), json!({"uid": pid})),
        ]
    }

    /// `pet.deactivate`: the unit leaves, the window refreshes, the map drops it and a message explains why.
    fn pet_stop(&mut self, msg: &str) -> std::io::Result<()> {
        let mut abort = if self.pet_shooting.is_some() {
            self.pet_shooting = None;
            self.pet_abort()
        } else {
            Vec::new()
        };
        let (init, pid) = {
            let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            (lo_game::pet::init_msg(&p), lo_game::pet::uid(&p))
        };
        abort.extend(vec![
            ("PetDeactivationCommand".to_string(), json!({"petId": pid})),
            ("ShipRemoveCommand".to_string(), json!({"userId": pid})),
            init,
            (
                "LegacyModule".to_string(),
                json!({"message": format!("0|A|STM|{msg}")}),
            ),
        ]);
        self.write(self.game.encode_msgs(abort))?;
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(lo_world::MapCmd::PetDeactivate {
                player: link.player,
            });
        }
        self.pet_active
            .store(false, std::sync::atomic::Ordering::SeqCst);
        if self.pet_link_end > 0.0 {
            self.pet_link_end = 0.0;
            let cooldown = {
                let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                lo_game::pet::gear_value(&self.game.items, &mut p, 16, "cooldown_sec")
            };
            self.pet_link_ready = lo_core::pytime::now() + cooldown;
        }
        self.game.log(&format!("   P.E.T. stopped ({msg})"));
        Ok(())
    }

    /// `world.jump_done`: the countdown is over, the session changes map.
    async fn finish_jump(&mut self) {
        let Some(j) = self.jump.take() else {
            return;
        };
        let now = lo_core::pytime::now();
        let dest = match &j.event_gate {
            Some(key) => self.event_gate_enter(key, now),
            None => j.dest,
        };
        self.game.lock().ach("jump", Value::Null);
        if j.astral_exit {
            self.astral_leave(now);
        }
        self.change_map(dest, j.arrive.0, j.arrive.1, j.at_portal, now)
            .await;
    }

    /// The connection ended: the world loop stops, the profile is saved (`close_session`).
    async fn close(&mut self) {
        self.alive.store(false, std::sync::atomic::Ordering::SeqCst);
        let now = lo_core::pytime::now();
        let left = self.mode_leave(now);
        self.mode_acts(left, now).await;
        let player = self.map.as_ref().map(|l| l.player);
        if let Some(player) = player
            && let Some(pos) = self
                .map_ask(|reply| lo_world::MapCmd::PositionOf { player, reply })
                .await
                .flatten()
        {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            p.d["position"]["x"] = Value::from(pos.x as i64);
            p.d["position"]["y"] = Value::from(pos.y as i64);
            p.mark_dirty();
        }
        if self.seat.is_some() {
            *self.game.inbox.lock().unwrap_or_else(|e| e.into_inner()) = None;
            // what the others sent until now
            while let Ok(m) = self.events_rx.try_recv() {
                match m {
                    FromMap::Clan(n) => self.clan_notice(n).await,
                    FromMap::Mail(m) => self.mail_arrived(m).await,
                    _ => {}
                }
            }
            self.game.touch();
            self.game.save_profile();
        }
        self.game.log(&format!("disconnect {}", py_addr(self.addr)));
    }

    /// A refused login already has its own line in the log.
    fn note_closed(&self, e: &std::io::Error) {
        if e.kind() != std::io::ErrorKind::PermissionDenied {
            self.game.log(&format!("   connection closed: {e}"));
        }
    }

    /// The session's player, from the login's session key; the connection that played with them until now ends first.
    async fn bind_login(&mut self, session: &str) -> std::io::Result<()> {
        let refuse = |why| std::io::Error::new(std::io::ErrorKind::PermissionDenied, why);
        let Some(player) = self.hub.find(session, self.addr) else {
            self.game.log(&format!(
                "   login rejected: unknown session ({})",
                py_addr(self.addr)
            ));
            return Err(refuse("unknown session"));
        };
        if player.connected() {
            player.hand_over();
        }
        let wait = std::time::Duration::from_secs(10);
        self.seat = Some(
            tokio::time::timeout(wait, player.seat.clone().lock_owned())
                .await
                .map_err(|_| refuse("the player's previous connection did not end"))?,
        );
        *player.kick.lock().unwrap_or_else(|e| e.into_inner()) = self.kick.clone();
        player.touch();
        let ip = self.addr.ip();
        match &player.kind {
            Kind::Main => {}
            Kind::Guest(_) => player.log(&format!(
                "   guest login: {} ({ip}), id on the server {}",
                player.name(),
                player.uid()
            )),
            Kind::Local(l) => player.log(&format!(
                "   extra client login: {} (record {}), id on the server {}",
                player.name(),
                l.save,
                player.uid()
            )),
        }
        *player.inbox.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.events_tx.clone());
        *player.fight.lock().unwrap_or_else(|e| e.into_inner()) = groups::Fight {
            target: self.selected.clone(),
            last: self.combat_at.clone(),
        };
        self.game = player;
        self.clan_login();
        Ok(())
    }

    async fn on_packet(&mut self, payload: &[u8]) -> std::io::Result<()> {
        let d = self.game.spec.decode(payload);
        let name = d.name.as_str();
        if name == "LoginRequest" {
            secrets_of(&d.msg, &mut self.secrets);
        }
        if !UNLOGGED.contains(&name) {
            let err = d
                .error
                .as_ref()
                .map(|e| format!(" [ERROR {e}]"))
                .unwrap_or_default();
            let mid = d.id.map_or_else(|| "None".into(), |i| i.to_string());
            self.game.log(&format!(
                "<- {name}({mid}) {}{err}",
                fmt(&redact(&d.msg, &self.secrets), true, 300)
            ));
        }
        if name == "LoginRequest" && self.seat.is_none() {
            let session = d.msg.str("sessionID").unwrap_or_default().to_string();
            self.bind_login(&session).await?;
        }
        // the player is known at the login
        if self.seat.is_none() && !matches!(name, "VersionRequest" | "KeepAlive") {
            return Ok(());
        }
        match name {
            "VersionRequest" => {
                let version = d.msg.str("version").unwrap_or_default().to_string();
                self.send(
                    vec![
                        Struct::new("VersionCommand")
                            .with("version", version)
                            .with("equal", true),
                    ],
                    false,
                )
                .await
            }
            "KeepAlive" => self.send(vec![Struct::new("StayinAlive")], true).await,
            "LoginRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    lo_game::mail::open(&mut p, lo_core::pytime::now());
                    autopilot::Autopilot::open(&mut p);
                    self.revive_on_login(&mut p);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    game.shop.stores.returnee_check(&mut p, now, &log);
                    let mut monthly = Vec::new();
                    game.ranks.daily_rank(
                        &game.items,
                        &mut p,
                        &game.settings,
                        game.who(),
                        now,
                        false,
                        &mut |kind| monthly.push(kind.to_string()),
                    );
                    for kind in monthly {
                        p.ach(&kind, json!({}));
                    }
                    // the place among today's rivals, then speed, HP, shield and cargo from today's values: the panel's multipliers may
                    // have changed since the last session
                    game.ranks
                        .live_rank(&mut p, &game.settings, game.who(), now);
                    stats::apply_stats(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        &mut p,
                        &mut self.rng,
                        now,
                        Some(&game.cal),
                    );
                    game.note_hangar(&p);
                    *game
                        .hidden_buttons
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()) =
                        login_markers::hidden_buttons(&game.settings, &p);
                    let seed = game
                        .templates
                        .entry
                        .get("seed")
                        .cloned()
                        .unwrap_or(Value::Null);
                    let w = game.world(&seed, lo_core::pytime::now());
                    let msgs = bundles::login_batch(&w, &mut p, &mut self.menu, "entry", true);
                    let log = |s: &str| game.log(s);
                    let rng = &mut self.rng;
                    let menu = &mut self.menu.status_cache;
                    let quest = &mut self.quest;
                    let mut grant = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .reward(
                                &game.items,
                                &game.ship_modules,
                                &game.skill_tree,
                                &game.settings,
                                Some(&game.cal),
                                p,
                                rng,
                                menu,
                                loot,
                                n,
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    let msgs = bundles::with_systems(&w, &mut p, quest, msgs, &mut grant, &log);
                    game.spaceball.replace_login(msgs, &game.cal, &mut p, now)
                };
                self.send_bundle(msgs, "login bundle").await?;
                self.map_pending = true;
                Ok(())
            }
            "ReadyRequest" if self.map_pending => {
                self.map_pending = false;
                self.map_ready
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                self.ready_n += 1;
                let mut msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let seed = game
                        .templates
                        .entry
                        .get("seed")
                        .cloned()
                        .unwrap_or(Value::Null);
                    let w = game.world(&seed, lo_core::pytime::now());
                    let mut msgs = bundles::login_batch(&w, &mut p, &mut self.menu, "ready", true);
                    // game.py ReadyRequest: the shop, then the P.E.T., then the Restabilize list
                    let now = lo_core::pytime::now();
                    msgs.extend(game.shop.login_msgs(
                        &game.items,
                        &game.settings,
                        &game.cal,
                        &game.skill_tree,
                        &self.menu.status_cache,
                        &mut p,
                        now,
                    ));
                    msgs.extend(pet::login_msgs(&game.items, &game.settings, &mut p, now));
                    // new_systems.login_msgs: the QFC list, the Synthesis list, the drives'/lenses' lock list
                    msgs.push(game.shop.qfc.list_cmd(&p));
                    msgs.push(game.synthesis.list_cmd(&game.resonator));
                    let (ln, lf) = game.particle.lock_list_cmd(&mut p, &mut self.rng);
                    msgs.push((ln, lf));
                    msgs.push(game.shop.nova.perk_update_cmd(&mut p, now));
                    // game.py ReadyRequest: the Restabilize list and the Recycle "don't show again" choice (`unstable`)
                    let (name, list) = game.ship_modules.list_cmd(
                        &game.items,
                        &game.settings,
                        &game.particle,
                        &mut p,
                        &mut self.rng,
                    );
                    msgs.push((name, list));
                    msgs.push((
                        "RerollWindowSettingsModule".to_string(),
                        json!({"rerollPopupSettings": game.ship_modules.reroll_popup(&p)}),
                    ));
                    // extra_events.login_msgs: the events' counters (Chromin Rush)
                    msgs.extend(game.shop.chromin.login_msgs(&game.cal, &p, now));
                    msgs.extend(game.fever.login_msgs(&game.cal, &game.links, &mut p, now));
                    // game.py: the monthly rankings' ended month pays at login
                    let log = |s: &str| game.log(s);
                    let rng = &mut self.rng;
                    let menu = &mut self.menu.status_cache;
                    let mut reward = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .reward(
                                &game.items,
                                &game.ship_modules,
                                &game.skill_tree,
                                &game.settings,
                                Some(&game.cal),
                                p,
                                rng,
                                menu,
                                loot,
                                n,
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    let mut gain = |p: &mut Profile, kind: &str, n: i64| match kind {
                        "uridium" => {
                            ranks::gain_currency(p, "uridium", n, Some("ranking_reward"), "");
                            game.bank.accrue(p, n, Some("ranking_reward"));
                        }
                        "credits" => {
                            ranks::gain_currency(p, "credits", n, Some("ranking_reward"), "")
                        }
                        "honor" => {
                            ranks::gain_currency(p, "honourPoints", n, Some("ranking_reward"), "")
                        }
                        "ep" => ranks::gain_currency(p, "ep", n, Some("ranking_reward"), ""),
                        _ => {}
                    };
                    msgs.extend(
                        game.monthly
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .login_msgs(&mut p, &game.rankings, now, &mut reward, &mut gain, &log),
                    );
                    game.spaceball.replace_login(msgs, &game.cal, &mut p, now)
                };
                let race = {
                    let game = &self.game;
                    let now = lo_core::pytime::now();
                    let mut race = game.invasion.window(&mut game.lock(), &game.cal, now);
                    race.extend(self.mimesis_window(now));
                    race
                };
                msgs.extend(Self::event_state_msgs(
                    &self.game.cal,
                    race,
                    lo_core::pytime::now(),
                ));
                {
                    let game = &self.game;
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    msgs.extend(game.shop.stores.login_msgs(
                        &game.items,
                        &mut p,
                        &game.cal,
                        lo_core::pytime::now(),
                        &|s: &str| game.log(s),
                    ));
                    msgs.extend(game.plutus_window(&mut p, lo_core::pytime::now()));
                }
                self.send_bundle(msgs, "ready bundle").await?;
                // OpenOrbit's recorded tail: the part before the notices (portals, beacons, event systems) and
                // the station's map assets after them. The middle is produced below.
                let map_id = {
                    let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    p.d["position"]["mapId"].as_i64().unwrap_or(1)
                };
                let tail_now = lo_core::pytime::now();
                // The recorded 1-1 tail carries the event systems' state of the recording; when an event is
                // closed (`--event none`), OpenOrbit sends none of it (`extra.login_msgs`/`attach` answer []).
                let tail_rest: Vec<Msg> = lo_game::ready_tail::ready_tail_parts(map_id)
                    .into_iter()
                    .filter(|(name, f)| match name.as_str() {
                        "UpdateEventSummaryScoreCommand" => self
                            .game
                            .cal
                            .is_active(lo_game::infiltration::EVENT, tail_now),
                        "CTBScoreUpdateCommand" => {
                            self.game.cal.is_active(lo_game::ctb::EVENT, tail_now)
                        }
                        "AssetCreateCommand" => match f.get("userName").and_then(Value::as_str) {
                            Some("Team Deathmatch") => {
                                self.game.cal.is_active("team_deathmatch", tail_now)
                            }
                            Some("Sector Control") => {
                                self.game.cal.is_active("sector_control", tail_now)
                            }
                            _ => true,
                        },
                        _ => true,
                    })
                    .collect();
                // `world.start`: the map's own state, then the extra portals, then `check_gates`, then the event
                // systems' state.
                // `apotheosis.ensure` on login: the week/window state and its log line; the notices themselves go
                // with the next one-second event tick (`extra.tick`), as in OpenOrbit.
                if self
                    .game
                    .apotheosis
                    .active(&self.game.cal, lo_core::pytime::now())
                {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let log = |s: &str| self.game.log(s);
                    let _ = self.game.apotheosis.ensure(
                        &mut p,
                        self.game.settings.switch("session_always_open"),
                        lo_core::pytime::now(),
                        &log,
                    );
                }
                let had_map = self.map.is_some();
                if !had_map {
                    self.start_world();
                } else if let Some(link) = &self.map {
                    // `world.resend`: the client cleared the map on the change; announce it again.
                    let _ = link.handle.try_send(lo_world::MapCmd::Resync {
                        player: link.player,
                    });
                    let again = self.mode_resend(self.here());
                    self.reply(again);
                }
                let gates: Vec<Msg> = self
                    .extra_gates
                    .iter()
                    .filter_map(lo_game::extra_portals::jumpgate_create)
                    .collect();
                if !gates.is_empty() {
                    let _ = self.write(self.game.encode_msgs(gates));
                }
                let effects = self.map_effects(had_map);
                if !effects.is_empty() {
                    let _ = self.write(self.game.encode_msgs(effects));
                }
                self.check_gates(lo_core::pytime::now()).await;
                let recorded_tail = !tail_rest.is_empty();
                let _ = self.write(self.game.encode_msgs(tail_rest));
                // The event systems' attach: the recorded 1-1 tail already carries it. It goes out before the
                // achievement notices (`extra.attach` and the map's quest/hint in `start_world`).
                let attach = if recorded_tail {
                    Vec::new()
                } else {
                    self.world_attach_msgs(lo_core::pytime::now())
                };
                if !attach.is_empty() {
                    let _ = self.write(self.game.encode_msgs(attach));
                }
                if let Some(m) = self.experiment_attach(lo_core::pytime::now()) {
                    self.reply(vec![m]);
                }
                // The map's CBS asteroids (`show_assets`; vacant ones here).
                let cbs = {
                    let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    self.game.cbs_assets.vacant_msgs(
                        &self.game.templates,
                        &self.game.links,
                        map_id,
                        &p,
                    )
                };
                if !cbs.is_empty() {
                    let _ = self.write(self.game.encode_msgs(cbs));
                }
                let now = lo_core::pytime::now();
                // game.py: another company's map or 4-X: the PvP warning hint (once).
                let pvp = {
                    let map_name = self.game.links.name(map_id);
                    let comp = self.game.links.company(map_id);
                    let own = {
                        let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        p.d["pilot"].get("factionId").and_then(Value::as_i64)
                    };
                    (comp.is_some() && comp != own) || map_name.starts_with("4-")
                };
                if pvp {
                    let hint = {
                        let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let log = |s: &str| self.game.log(s);
                        lo_game::tips::show(
                            &self.game.settings,
                            &mut p,
                            lo_game::tips::PVP_WARNING,
                            &log,
                        )
                    };
                    if !hint.is_empty() {
                        self.send_bundle(hint, "quest: map").await?;
                    }
                }
                // game.py: ach_event('login') — the level completes the achievement counters. The notices come
                // after the world started (the client drops ACG while its map is not loaded).
                let ach = {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let log = |s: &str| self.game.log(s);
                    let mut msgs = self.game.achievement.sync(&mut p, now, &log);
                    msgs.extend(self.game.achievement.title_msgs(&p, &self.game.items));
                    p.mark_dirty();
                    msgs
                };
                if !ach.is_empty() {
                    self.send_bundle(ach, "achievement").await?;
                }
                // game.py: pass_event('login'), then pass_event('level', value=level)
                self.pass_event("login", None, now).await?;
                let level = {
                    let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    p.d["pilot"]
                        .get("level")
                        .and_then(Value::as_i64)
                        .unwrap_or(1)
                };
                self.pass_event("level", Some(level), now).await?;
                // game.py: event_tips — the running event's description once per period.
                let tips = {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let specs = lo_game::event_maps::specs(&self.game.cal, now);
                    let period =
                        |k: &str| self.game.cal.period(k, now).map_or(0.0, |(start, _)| start);
                    let log = |s: &str| self.game.log(s);
                    lo_game::tips::event_tips(&self.game.settings, &mut p, &specs, &period, &log)
                };
                if !tips.is_empty() {
                    self.send_bundle(tips, "event notice").await?;
                }
                if !had_map {
                    self.group_login().await?;
                }
                self.trade_ready();
                // The station's map assets and the recalculated ship values come from `world.step` (0.1 s after the
                // world starts), not from the ready handler: a request the client sends right after the bundle is
                // answered first, then the step's messages, in the step's order (`check_assets`, `stats_msgs`).
                let first_assets = self.assets_msgs().await;
                let stats = self.deferred_stats.take();
                if !first_assets.is_empty() || stats.is_some() {
                    let mut bytes = if first_assets.is_empty() {
                        Vec::new()
                    } else {
                        self.game.encode_msgs(first_assets)
                    };
                    if let Some(stats) = stats {
                        bytes.extend(stats);
                    }
                    let tx = self.tx.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        let _ = tx.send(bytes);
                    });
                }
                // `pet.on_ready`: an active P.E.T. launches again on the new map (it passed through the portal).
                if self.pet_active.load(std::sync::atomic::Ordering::SeqCst) {
                    let _ = self.pet_launch().await?;
                }
                Ok(())
            }
            // game.py: `self.shop.handles(name, f)` -> `send(resp, 'shop/hangar: %s' % name)`
            "ShopItemListRequest" => {
                let category = d.msg.str("category").unwrap_or_default().to_string();
                let msgs = {
                    let game = self.game.clone();
                    let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    game.shop
                        .shop_list(
                            &game.items,
                            &game.settings,
                            &p,
                            &category,
                            lo_core::pytime::now(),
                            Some(&game.cal),
                        )
                        .into_iter()
                        .collect::<Vec<Msg>>()
                };
                if msgs.is_empty() {
                    // no list for this category: OpenOrbit then serves a recorded reply, which is not ported yet
                    Ok(())
                } else {
                    self.send_bundle(msgs, "shop/hangar: ShopItemListRequest")
                        .await
                }
            }
            "HangarShipFavouriteRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let sid = py_str(f.get("shipId").unwrap_or(&Value::Null));
                    let wanted = truthy(f.get("favourite").unwrap_or(&Value::Null));
                    let msgs = game.shop.favourite(
                        &game.items,
                        &game.ship_modules,
                        &game.settings,
                        &mut p,
                        &mut self.rng,
                        &f,
                        lo_core::pytime::now(),
                    );
                    // game.py: `hangar: <lootId> favorite (evet|no)`, on the success path only
                    if msgs.first().is_some_and(|m| m.1["resultId"] == json!(1))
                        && let Some(loot) = p.d["ships"][&sid]["lootId"].as_str()
                    {
                        game.log(&format!(
                            "   hangar: {loot} favorite {}",
                            if wanted { "evet" } else { "no" }
                        ));
                    }
                    msgs
                };
                self.send_bundle(msgs, "shop/hangar: HangarShipFavouriteRequest")
                    .await
            }
            "ShopItemBuyRequest" => {
                let docked = self.docked();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    game.shop.buy(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        &mut p,
                        &self.menu.status_cache,
                        &mut self.rng,
                        &f,
                        false,
                        docked,
                        lo_core::pytime::now(),
                        &log,
                    )
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        self.send_bundle(msgs, "shop/hangar: ShopItemBuyRequest")
                            .await
                    }
                    Some(_) => Ok(()),
                    None => {
                        // the product's grant path is not ported: nothing is charged, as game.py would not answer either
                        self.game
                            .log("   LibreOrbit: this purchase is not ported yet, no reply");
                        Ok(())
                    }
                }
            }
            // game.py: `handles` -> quick buy (`buy_<loot>` on the shortcut bar) or a formation change
            "UnstableModuleRerollRequest"
            | "UnstableModuleRestabiliseRequest"
            | "UnstableModuleRecycleRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let daily = lo_game::login_calendar::fields(&mut p, now);
                    let hook = |_: &str| None;
                    let ctx = templates::Ctx {
                        items: &game.items,
                        maps: &game.links,
                        markers: &game.markers,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                        hook: &hook,
                        daily: Some(daily),
                    };
                    let menu = &self.menu;
                    let updates = |p: &mut Profile,
                                   rng: &mut lo_core::pyrandom::Random,
                                   loots: &[String],
                                   removed: &[i64]| {
                        lo_game::inventory::update_msgs(
                            &game.shop,
                            &game.ship_modules,
                            &ctx,
                            menu,
                            p,
                            rng,
                            loots,
                            removed,
                        )
                    };
                    match kind.as_str() {
                        "UnstableModuleRerollRequest" => game.ship_modules.reroll(
                            &game.shop,
                            &game.items,
                            &game.skill_tree,
                            &game.settings,
                            Some(&game.cal),
                            &game.particle,
                            &mut p,
                            &mut self.rng,
                            &updates,
                            &f,
                            now,
                            &log,
                        ),
                        "UnstableModuleRestabiliseRequest" => game.ship_modules.restabilise(
                            &game.shop,
                            &game.items,
                            &game.skill_tree,
                            &game.settings,
                            Some(&game.cal),
                            &game.particle,
                            &mut p,
                            &mut self.rng,
                            &updates,
                            &f,
                            now,
                            &log,
                        ),
                        _ => game.ship_modules.recycle(
                            &game.shop,
                            &game.items,
                            &game.skill_tree,
                            &game.settings,
                            Some(&game.cal),
                            &game.particle,
                            &mut p,
                            &mut self.rng,
                            &self.menu.status_cache,
                            &f,
                            now,
                            &log,
                        ),
                    }
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        let note = format!("Restabilize: {kind}");
                        self.send_bundle(msgs, &note).await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(
                            "   LibreOrbit: this Restabilize action is not ported yet, no reply",
                        );
                        Ok(())
                    }
                }
            }
            // social.py: `chat_login` — the player's endpoint and rooms to the chat server, and the welcome once
            "ChatAuthenticateUserRequest" => {
                let chat = self
                    .game
                    .chat
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                if let Some(chat) = chat {
                    let ep = d.msg.str("endpointId").unwrap_or_default().to_string();
                    let lang = d.msg.str("language").map(str::to_string);
                    let (user, rooms, uid, name) = {
                        let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let pl = &p.d["pilot"];
                        let fac = pl.get("factionId").and_then(Value::as_i64).unwrap_or(0);
                        let uid = p.user_id().unwrap_or(0);
                        (
                            json!({
                                "userId": pl.get("userName").and_then(Value::as_str).unwrap_or(""),
                                "id": uid.to_string(),
                                "globalId": uid.to_string(),
                                "role": admin_mode::chat_role(&self.game.settings),
                                "clanTag": pl.get("clanTag").and_then(Value::as_str).unwrap_or(""),
                                "factionId": fac.to_string(),
                                "instanceId": "1",
                            }),
                            [
                                (
                                    "global".to_string(),
                                    "global".to_string(),
                                    "local".to_string(),
                                ),
                                (
                                    "faction".to_string(),
                                    "faction".to_string(),
                                    fac.to_string(),
                                ),
                            ]
                            .into_iter()
                            .chain(Player::clan_rooms(&p))
                            .chain(self.game.group_room())
                            .collect::<Vec<_>>(),
                            uid.to_string(),
                            pl.get("userName")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                        )
                    };
                    let ok = chat.authenticate(&ep, &user, &rooms, lang.as_deref()).await;
                    if ok && !self.welcomed {
                        self.welcomed = true;
                        let tr = lang.as_deref() == Some("tr");
                        let text = match self.hub.friends.as_ref().map(|f| f.guests) {
                            None if tr => {
                                "%s, yerel sunucuya hoş geldin. Burada sohbet, posta, klan ve müzayede tek oyunculudur."
                            }
                            None => {
                                "%s, welcome to your local server. Chat, mail, clan and auction are single-player here."
                            }
                            Some(true) if tr => {
                                "%s, arkadaş sunucusuna hoş geldin. Sohbet, posta, grup, rehber, klanlar ve sıralamalar ortak; müzayede her oyuncunun kendisinin."
                            }
                            Some(true) => {
                                "%s, welcome to your friend's server. Chat, mail, groups, contacts, clans and rankings are shared; auction is each player's own."
                            }
                            Some(false) if tr => {
                                "%s, yerel sunucuya hoş geldin. Bu bilgisayardaki öteki kayıtlarınla aynı evrendesin: sohbet, posta, grup, rehber, klanlar ve sıralamalar ortak; müzayede her oyuncunun kendisinin."
                            }
                            Some(false) => {
                                "%s, welcome to your local server. You share this universe with your other saves on this computer: chat, mail, groups, contacts, clans and rankings are shared; auction is each player's own."
                            }
                        };
                        chat.announcement(&text.replace("%s", &name), "global", Some(&uid))
                            .await;
                    }
                } else {
                    self.game.log("   no chat server");
                }
                Ok(())
            }
            "MenuActionRequest" => {
                let mid = d.msg.str("menuItemId").unwrap_or_default().to_string();
                let action_type = d.msg.int("actionType").unwrap_or(0);
                if mid.starts_with("buy_") && action_type == 1 {
                    let docked = self.docked();
                    let loot = mid.trim_start_matches("buy_").to_string();
                    // `quick_buy`: as many as the button's counter says (100 rockets, else 1000)
                    let amount = self
                        .menu
                        .status_cache
                        .get(&format!("buy_{loot}"))
                        .and_then(|v| v.get("counterValue"))
                        .and_then(Value::as_i64)
                        .filter(|n| *n > 0)
                        .unwrap_or(if loot.contains("rocket") { 100 } else { 1000 });
                    let f = json!({
                        "lootId": loot, "amount": amount, "category": "", "buyCategory": "",
                    });
                    let msgs = {
                        let game = self.game.clone();
                        let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let log = |s: &str| game.log(s);
                        game.shop.buy(
                            &game.items,
                            &game.ship_modules,
                            &game.skill_tree,
                            &game.settings,
                            Some(&game.cal),
                            &mut p,
                            &self.menu.status_cache,
                            &mut self.rng,
                            &f,
                            true,
                            docked,
                            lo_core::pytime::now(),
                            &log,
                        )
                    };
                    return match msgs {
                        Some(msgs) if !msgs.is_empty() => {
                            self.send_bundle(msgs, "shop/hangar: MenuActionRequest")
                                .await
                        }
                        Some(_) => Ok(()),
                        None => {
                            self.game
                                .log("   LibreOrbit: this quick buy is not ported yet, no reply");
                            Ok(())
                        }
                    };
                }
                // a formation from the bar (`change_formation`)
                if self.game.items.e["formations"].get(mid.as_str()).is_some() {
                    let msgs = {
                        let game = self.game.clone();
                        let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let log = |s: &str| game.log(s);
                        game.shop.change_formation(
                            &game.items,
                            &game.ship_modules,
                            &game.skill_tree,
                            &game.settings,
                            Some(&game.cal),
                            &mut p,
                            &mut self.rng,
                            &self.menu.status_cache,
                            &mid,
                            lo_core::pytime::now(),
                            &log,
                        )
                    };
                    return match msgs {
                        Some(msgs) if !msgs.is_empty() => {
                            self.send_bundle(msgs, "shop/hangar: MenuActionRequest")
                                .await
                        }
                        Some(_) | None => Ok(()),
                    };
                }
                if self.select_ammo(&mid, action_type).await? || self.use_item(&mid).await {
                    return Ok(());
                }
                if mid == combat_items::HM7 {
                    self.drone_trade().await;
                    return Ok(());
                }
                // SELECT (a single click in the item bar) has no answer; clicking again does not stop the repair
                if mid == "equipment_extra_repbot_rep" {
                    if action_type != 0 {
                        self.start_repair().await;
                    }
                    return Ok(());
                }
                self.game.log(
                    "   LibreOrbit: MenuActionRequest (not a quick buy) not ported yet, no reply",
                );
                Ok(())
            }
            "HangarShipDetailRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let sid = d.msg.int("shipId").unwrap_or(0).to_string();
                    let sid = if p.d["ships"].get(&sid).is_some() {
                        Some(sid)
                    } else {
                        None
                    };
                    game.shop.detail_cmd(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        &mut p,
                        &mut self.rng,
                        sid.as_deref(),
                        lo_core::pytime::now(),
                        Some(&game.cal),
                    )
                };
                match msgs {
                    Some(m) => {
                        self.send_bundle(vec![m], "shop/hangar: HangarShipDetailRequest")
                            .await
                    }
                    None => {
                        self.game
                            .log("   LibreOrbit: HangarShipDetailRequest not ported yet, no reply");
                        Ok(())
                    }
                }
            }
            "HangarListRequest" => {
                let (msgs, trimmed) = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let now = lo_core::pytime::now();
                    let sids: Vec<String> = p.d["ships"]
                        .as_object()
                        .map(|o| o.keys().cloned().collect())
                        .unwrap_or_default();
                    let mut trimmed = 0usize;
                    for sid in sids {
                        trimmed += game
                            .shop
                            .trim_slots(&game.items, &game.ship_modules, &mut p, &sid)
                            .len();
                    }
                    if trimmed > 0 {
                        p.sync_equipment();
                        p.mark_dirty();
                    }
                    let mut out: Vec<lo_game::bundles::Msg> = Vec::new();
                    if !self.sent_lists.contains("ship")
                        && let Some(m) = game.shop.shop_list(
                            &game.items,
                            &game.settings,
                            &p,
                            "ship",
                            now,
                            Some(&game.cal),
                        )
                    {
                        out.push(m);
                        self.sent_lists.insert("ship".to_string());
                    }
                    out.push(game.shop.ships_cmd(
                        &game.items,
                        &game.ship_modules,
                        &game.settings,
                        &mut p,
                        &mut self.rng,
                        now,
                    ));
                    (out, trimmed)
                };
                if trimmed > 0 {
                    self.game.log(&format!(
                        "   hangar: {trimmed} items without a slot moved to the inventory"
                    ));
                }
                self.send_bundle(msgs, "shop/hangar: HangarListRequest")
                    .await
            }
            "HangarShipChangeShipModelRequest" => {
                let (msgs, reload) = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    game.shop.change_model(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        &mut p,
                        &mut self.rng,
                        &f,
                        now,
                        &log,
                    )
                };
                self.send_bundle(msgs, "hangar: design").await?;
                if reload {
                    // the design's own values on the ship; the full reload is the ship initialization, sent at login
                    self.game.log(
                        "   LibreOrbit: ship reload after a change of appearance not ported yet",
                    );
                }
                Ok(())
            }
            "DisassemblyRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let daily = lo_game::login_calendar::fields(&mut p, now);
                    let hook = |_: &str| None;
                    let ctx = templates::Ctx {
                        items: &game.items,
                        maps: &game.links,
                        markers: &game.markers,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                        hook: &hook,
                        daily: Some(daily),
                    };
                    let menu = &self.menu;
                    let menu_map = self.menu.status_cache.clone();
                    let mut rng = std::mem::take(&mut self.rng);
                    let mut after = |p: &mut Profile,
                                     loots: &[String],
                                     removed: &[i64],
                                     back: &[(String, i64)]| {
                        let mut out = lo_game::inventory::update_msgs(
                            &game.shop,
                            &game.ship_modules,
                            &ctx,
                            menu,
                            p,
                            &mut rng,
                            loots,
                            removed,
                        );
                        for (l, n) in back {
                            out.extend(
                                game.shop
                                    .reward(
                                        &game.items,
                                        &game.ship_modules,
                                        &game.skill_tree,
                                        &game.settings,
                                        Some(&game.cal),
                                        p,
                                        &mut rng,
                                        &menu_map,
                                        l,
                                        *n,
                                        1,
                                        now,
                                        &log,
                                    )
                                    .unwrap_or_default(),
                            );
                        }
                        out
                    };
                    let msgs = upgrades::disassemble(
                        &game.items,
                        &game.settings,
                        &mut p,
                        &mut after,
                        &f,
                        now,
                        &log,
                    );
                    self.rng = rng;
                    msgs
                };
                if !msgs.is_empty() {
                    self.send_bundle(msgs, "Disassembly: DisassemblyRequest")
                        .await?;
                }
                Ok(())
            }
            "DispatchCollectGateRewardRequest" => {
                let f = d.msg.to_json(true);
                let msgs = self.collect_gate(&f, lo_core::pytime::now());
                self.send_bundle(
                    msgs,
                    "DispatchCollectGateReward: DispatchCollectGateRewardRequest",
                )
                .await
            }
            "DispatchSendRetrieverRequest"
            | "DispatchInstantCompleteRequest"
            | "DispatchBuySlotRequest"
            | "DispatchCollectRetrieverRequest"
            | "DispatchSendGateRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let daily = lo_game::login_calendar::fields(&mut p, now);
                    let hook = |_: &str| None;
                    let ctx = templates::Ctx {
                        items: &game.items,
                        maps: &game.links,
                        markers: &game.markers,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                        hook: &hook,
                        daily: Some(daily),
                    };
                    let updates = |p: &mut Profile,
                                   rng: &mut lo_core::pyrandom::Random,
                                   loots: &[String],
                                   removed: &[i64]| {
                        lo_game::inventory::update_msgs(
                            &game.shop,
                            &game.ship_modules,
                            &ctx,
                            &self.menu,
                            p,
                            rng,
                            loots,
                            removed,
                        )
                    };
                    match kind.as_str() {
                        "DispatchSendRetrieverRequest" => game.dispatch.send(
                            &game.items,
                            &game.settings,
                            &mut p,
                            &mut self.rng,
                            &updates,
                            &f,
                            now,
                            &log,
                        ),
                        "DispatchInstantCompleteRequest" => game.dispatch.instant(
                            &game.items,
                            &game.settings,
                            &mut p,
                            &mut self.rng,
                            &updates,
                            &game.cal,
                            &f,
                            now,
                        ),
                        "DispatchSendGateRequest" => game.dispatch.send_gate(
                            &game.items,
                            &game.gates,
                            &game.settings,
                            &mut p,
                            &mut self.rng,
                            &updates,
                            &f,
                            now,
                            &log,
                        ),
                        "DispatchCollectRetrieverRequest" => game.dispatch.collect(
                            &game.shop,
                            &game.items,
                            &game.ship_modules,
                            &game.skill_tree,
                            &game.settings,
                            &game.cal,
                            &mut p,
                            &mut self.rng,
                            &self.menu.status_cache,
                            &f,
                            now,
                            &log,
                        ),
                        _ => game.dispatch.buy_slot(
                            &game.items,
                            &mut p,
                            &mut self.rng,
                            &updates,
                            now,
                            &log,
                        ),
                    }
                };
                let note = format!("{}: {name}", name.split("Request").next().unwrap_or(name));
                self.send_bundle(msgs, &note).await
            }
            "DispatchGetRetrieverListRequest"
            | "DispatchGetGateListRequest"
            | "DispatchGetRewardPackageRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    game.dispatch.handle(
                        &kind,
                        &f,
                        &mut p,
                        &game.gates,
                        &game.settings,
                        &game.cal,
                        now,
                    )
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        let note =
                            format!("{}: {name}", name.split("Request").next().unwrap_or(name));
                        self.send_bundle(msgs, &note).await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            "VoyagersClaimPassRewardRequest" | "TrinityTrialsClaimPassRewardRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let mut grant = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .reward(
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
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    game.mode_passes
                        .claim(&kind, &f, &mut p, &mut grant, now, &log)
                };
                self.send_bundle(msgs, &format!("mod: {name}")).await
            }
            "TrinityTrialsDropLevelOptionalRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    game.mode_passes
                        .drop_level(&game.shop, &kind, &f, &mut p, now, &log)
                };
                self.send_bundle(msgs, &format!("mod: {name}")).await
            }
            "EternalBlacklightChooseOptionRequest" => {
                let msgs = self.ebl_choose(&d.msg.to_json(true), lo_core::pytime::now());
                self.send_bundle(msgs, &format!("mod: {name}")).await
            }
            "RogueLiteSelectShipRequest" => {
                let f = d.msg.to_json(true);
                let msgs = self.astral_ship(&f, lo_core::pytime::now()).await;
                self.send_bundle(msgs, &format!("mod: {name}")).await
            }
            "RogueLiteSelectRewardRequest" | "RogueLiteChangeEquipmentRequest" => {
                let f = d.msg.to_json(true);
                let now = lo_core::pytime::now();
                let msgs = self.astral_equip(name, &f, now).await;
                self.send_bundle(msgs, &format!("mod: {name}")).await
            }
            "VoyagersGateEnterRequest" | "TrinityTrialsGateEnterRequest" => {
                let (kind, f) = (name.to_string(), d.msg.to_json(true));
                let msgs = self.arena_enter(&kind, &f, lo_core::pytime::now()).await;
                if msgs.is_empty() {
                    Ok(())
                } else {
                    self.send_bundle(msgs, &format!("mod: {name}")).await
                }
            }
            _ if skylab::Skylab::handles(name) => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    game.skylab.handle(
                        &kind,
                        &f,
                        &game.shop,
                        &game.items,
                        &game.ship_modules,
                        &game.settings,
                        &mut p,
                        &mut self.rng,
                        now,
                        &log,
                    )
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        let note =
                            format!("{}: {name}", name.split("Request").next().unwrap_or(name));
                        self.send_bundle(msgs, &note).await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            _ if season::Season::handles(name) => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let mut grant = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .reward(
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
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    game.season.handle(
                        &kind,
                        &f,
                        &game.settings,
                        &game.items,
                        &game.shop,
                        &mut p,
                        now,
                        &mut grant,
                        &log,
                    )
                };
                match msgs {
                    Some(msgs) => {
                        let note = name.split("Request").next().unwrap_or(name).to_string();
                        self.send_bundle(msgs, &note).await
                    }
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            _ if match_modes::MatchModes::handles(name) => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    game.match_modes.handle(&kind, &game.cal, &mut p, &f, now)
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        self.send_bundle(msgs, &format!("event: {name}")).await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            "ExpeditionActivateShipRequest" => {
                let f = d.msg.to_json(true);
                let msgs = self.echoes_start(&f, lo_core::pytime::now()).await;
                self.send_bundle(msgs, &format!("mod: {name}")).await
            }
            _ if expedition::Expedition::handles(name) => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    game.expedition
                        .handle(&kind, &game.shop, &game.items, &mut p, &f, now, &log)
                };
                self.send_bundle(msgs, &format!("mod: {name}")).await
            }
            "VoyagersUIRequest" | "TrinityTrialsUIRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let mut grant = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .reward(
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
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    game.mode_passes.handle(&kind, &f, &mut p, &mut grant, now)
                };
                match msgs {
                    Some(msgs) => self.send_bundle(msgs, &format!("mod: {name}")).await,
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            _ if daily_rewards::DailyRewards::handles(name) => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let mut grant = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .reward(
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
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    game.daily_rewards
                        .handle(&kind, &f, &mut p, &game.cal, now, &mut grant, &log)
                        .unwrap_or_default()
                };
                if msgs.is_empty() {
                    Ok(())
                } else {
                    let note = name.split("Request").next().unwrap_or(name).to_string();
                    self.send_bundle(msgs, &note).await
                }
            }
            _ if stores::Stores::handles(name) => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let hook = |_: &str| None;
                    let ctx = templates::Ctx {
                        items: &game.items,
                        maps: &game.links,
                        markers: &game.markers,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                        hook: &hook,
                        daily: None,
                    };
                    let menu = &self.menu;
                    let mut urng = std::mem::take(&mut self.rng);
                    let mut rrng = lo_core::pyrandom::Random::default();
                    let mut reward = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .reward(
                                &game.items,
                                &game.ship_modules,
                                &game.skill_tree,
                                &game.settings,
                                Some(&game.cal),
                                p,
                                &mut rrng,
                                &menu.status_cache,
                                loot,
                                n,
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    let mut update = |p: &mut Profile, loots: &[String]| {
                        lo_game::inventory::update_msgs(
                            &game.shop,
                            &game.ship_modules,
                            &ctx,
                            menu,
                            p,
                            &mut urng,
                            loots,
                            &[],
                        )
                    };
                    let msgs = game.shop.stores.handle(
                        &kind,
                        &f,
                        &game.shop,
                        &game.items,
                        &mut p,
                        &game.cal,
                        &game.markers,
                        now,
                        &mut stores::Session {
                            reward: &mut reward,
                            update: &mut update,
                            log: &log,
                        },
                    );
                    self.rng = urng;
                    msgs
                };
                if msgs.is_empty() {
                    Ok(())
                } else {
                    self.send_bundle(msgs, &format!("event: {name}")).await
                }
            }
            "EquipModuleRequest"
            | "UnequipModuleRequest"
            | "BuildStationRequest"
            | "DeflectorShieldStatusChangeRequest"
            | "EmergencyRepairRequest"
            | "HangarShipRepairModuleRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    game.cbs.handle(&kind, &mut p)
                };
                if msgs.is_empty() {
                    Ok(())
                } else {
                    self.send_bundle(msgs, &format!("event: {name}")).await
                }
            }
            "Birthday2025GateEnterRequest" => {
                let f = d.msg.to_json(true);
                let msgs = self.fiesta_enter(&f, lo_core::pytime::now()).await;
                if msgs.is_empty() {
                    return Ok(());
                }
                self.send_bundle(msgs, &format!("event: {name}")).await
            }
            "Birthday2025PointRewardRequest" | "Birthday2025ClaimRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let mut give = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .prize(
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
                                "mod",
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    game.fiesta.handle(
                        &kind,
                        &f,
                        &game.shop,
                        &game.items,
                        &game.cal,
                        &mut p,
                        now,
                        &mut give,
                        &log,
                    )
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        self.send_bundle(msgs, &format!("event: {name}")).await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            "StrikeAndExitInfoRequest" | "ExchangeShopRequest" => {
                let kind = name.to_string();
                let f = d.msg.to_json(true);
                let msgs = self.raid_request(&kind, &f, lo_core::pytime::now());
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        self.send_bundle(msgs, &format!("event: {name}")).await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            _ if clan::is_handled(name) => {
                let f = d.msg.to_json(true);
                self.clan_request(name, &f).await
            }
            _ if group::is_handled(name) => {
                let f = d.msg.to_json(true);
                self.group_request(name, &f).await
            }
            "RewardContentRequest"
            | "LotteryRequest"
            | "RzoneSignUpRequest"
            | "RzoneCancelSignUpRequest"
            | "RzoneConfirmRequest"
            | "RzoneCancelRequest"
            | "RzoneLeaveMapRequest" => {
                self.rzone_queued = name == "RzoneSignUpRequest";
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    game.event_requests
                        .handle(&kind, &f, &mut p, &game.cal, now)
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        self.send_bundle(msgs, &format!("event: {name}")).await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            "LockAttributeItemRerollRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let iid = f.get("targetItemId").map_or(0, |v| match v {
                        Value::String(s) => s.parse().unwrap_or(0),
                        other => other.as_i64().unwrap_or(0),
                    });
                    let locks: Vec<i64> = f
                        .get("lockIndexList")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_i64)
                        .collect();
                    let ok =
                        game.particle
                            .lock_reroll(&game.items, &mut p, iid, &locks, &mut self.rng);
                    let loot = p.d["items"]
                        .get(iid.to_string())
                        .and_then(Value::as_str)
                        .unwrap_or("None")
                        .to_string();
                    log(&format!(
                        "   Singularity Drive re-roll: {loot} {}",
                        if ok { "done" } else { "failed" }
                    ));
                    let mut msgs = vec![
                        (
                            "LockAttributeItemRerollCommand".to_string(),
                            json!({"result": ok}),
                        ),
                        game.particle.lock_list_cmd(&mut p, &mut self.rng),
                    ];
                    if ok {
                        let daily = lo_game::login_calendar::fields(&mut p, now);
                        let hook = |_: &str| None;
                        let ctx = templates::Ctx {
                            items: &game.items,
                            maps: &game.links,
                            markers: &game.markers,
                            cal: &game.cal,
                            settings: &game.settings,
                            now,
                            hook: &hook,
                            daily: Some(daily),
                        };
                        let menu = &self.menu;
                        let renewal = game.particle.d["lock"]["renewal_item"]
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        let node = game.particle.d["lock"]["lock_item"]
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        msgs.extend(lo_game::inventory::update_msgs(
                            &game.shop,
                            &game.ship_modules,
                            &ctx,
                            menu,
                            &mut p,
                            &mut self.rng,
                            &[renewal, node],
                            &[],
                        ));
                    }
                    msgs
                };
                self.send_bundle(msgs, "yeni sistem: LockAttributeItemRerollRequest")
                    .await
            }
            "QuantumFluidCoreRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let daily = lo_game::login_calendar::fields(&mut p, now);
                    let hook = |_: &str| None;
                    let ctx = templates::Ctx {
                        items: &game.items,
                        maps: &game.links,
                        markers: &game.markers,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                        hook: &hook,
                        daily: Some(daily),
                    };
                    let menu = &self.menu;
                    let mut updates = |p: &mut Profile,
                                       rng: &mut lo_core::pyrandom::Random,
                                       loots: &[String],
                                       removed: &[i64]| {
                        lo_game::inventory::update_msgs(
                            &game.shop,
                            &game.ship_modules,
                            &ctx,
                            menu,
                            p,
                            rng,
                            loots,
                            removed,
                        )
                    };
                    let mut rrng = lo_core::pyrandom::Random::default();
                    let empty_menu = serde_json::Map::new();
                    let mut reward = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .reward(
                                &game.items,
                                &game.ship_modules,
                                &game.skill_tree,
                                &game.settings,
                                Some(&game.cal),
                                p,
                                &mut rrng,
                                &empty_menu,
                                loot,
                                n,
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    game.shop.qfc.handle(
                        &f,
                        &game.shop,
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        &mut p,
                        &mut self.rng,
                        &mut updates,
                        &mut reward,
                        now,
                        &log,
                    )
                };
                self.send_bundle(msgs, "yeni sistem: QuantumFluidCoreRequest")
                    .await
            }
            "CaptainActionRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let at_station = self.at_station(&p);
                    let items = &game.items;
                    let modules = &game.ship_modules;
                    let skills = &game.skill_tree;
                    let settings = &game.settings;
                    let cal = &game.cal;
                    let rng = &mut self.rng;
                    let mut stats = |p: &mut Profile| {
                        let mut out = lo_game::stats::apply_stats(
                            items,
                            modules,
                            skills,
                            settings,
                            p,
                            rng,
                            now,
                            Some(cal),
                        );
                        out.push(game.shop.nova.perk_update_cmd(p, now));
                        out
                    };
                    game.shop.nova.handle(
                        &f, &game.shop, items, &mut p, now, at_station, &mut stats, &log,
                    )
                };
                self.send_bundle(msgs, "yeni sistem: CaptainActionRequest")
                    .await
            }
            _ if event_systems::EventSystems::handles(name) => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    game.event_systems
                        .handle(&kind, &f, &mut p, &game.cal, now, &game.items, &log)
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        let note = match name {
                            "ShipWarpRequest" => format!("sosyal: {name}"),
                            "CaptainActionRequest"
                            | "QuantumFluidCoreRequest"
                            | "LockAttributeItemRerollRequest" => {
                                format!("yeni sistem: {name}")
                            }
                            _ => format!("event: {name}"),
                        };
                        self.send_bundle(msgs, &note).await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            "CCInitRequest" | "CCommandRequest" => {
                let kind = name.to_string();
                let note_name = d
                    .msg
                    .str("name")
                    .map(str::to_string)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| name.to_string());
                let msgs = {
                    let game = self.game.clone();
                    let log = |s: &str| game.log(s);
                    game.gm_console.handle(&kind, &game.settings, &log)
                };
                match msgs {
                    // game.py always sends here, so even an empty answer is logged
                    Some(msgs) => {
                        self.send_bundle(msgs, &format!("GM console: {note_name}"))
                            .await
                    }
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            "RecallBattlePassActionRequest"
            | "RecallBattlePassRewardClaimRequest"
            | "RecallBattlePassRewardClaimAllRequest"
            | "RecallBattlePassLevelPurchaseRequest"
            | "RecallBattlePassMissionRequest"
            | "RecallBattlePassMissionRefreshRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    game.return_pass.handle(&kind, &f, &mut p, &game.cal, now)
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        self.send_bundle(msgs, &format!("event: {name}")).await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            "BattlePassCollectRequest"
            | "BattlePassKeyExchangeRequest"
            | "BattlePassSetFilterRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let mut grant = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .reward(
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
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    game.battle_pass.handle(
                        &kind,
                        &f,
                        &game.cal,
                        &game.settings,
                        &game.items,
                        &mut p,
                        now,
                        &mut grant,
                        &log,
                    )
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        self.send_bundle(msgs, &format!("yeni sistem: {name}"))
                            .await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            "SynthesisInventoryRequest" | "SynthesisItemRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let daily = lo_game::login_calendar::fields(&mut p, now);
                    let hook = |_: &str| None;
                    let ctx = templates::Ctx {
                        items: &game.items,
                        maps: &game.links,
                        markers: &game.markers,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                        hook: &hook,
                        daily: Some(daily),
                    };
                    let menu = &self.menu;
                    let mut updates = |p: &mut Profile,
                                       rng: &mut lo_core::pyrandom::Random,
                                       loots: &[String],
                                       removed: &[i64]| {
                        lo_game::inventory::update_msgs(
                            &game.shop,
                            &game.ship_modules,
                            &ctx,
                            menu,
                            p,
                            rng,
                            loots,
                            removed,
                        )
                    };
                    let mut rrng = lo_core::pyrandom::Random::default();
                    let empty_menu = serde_json::Map::new();
                    let mut reward = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .reward(
                                &game.items,
                                &game.ship_modules,
                                &game.skill_tree,
                                &game.settings,
                                Some(&game.cal),
                                p,
                                &mut rrng,
                                &empty_menu,
                                loot,
                                n,
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    game.synthesis.handle(
                        &kind,
                        &f,
                        &game.shop,
                        &game.items,
                        &game.ship_modules,
                        &game.particle,
                        &game.settings,
                        &game.resonator,
                        &mut p,
                        &mut self.rng,
                        &mut updates,
                        &mut reward,
                        &log,
                    )
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        self.send_bundle(msgs, &format!("yeni sistem: {name}"))
                            .await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            "XenoResonatorConfigRequest"
            | "XenoResonatorInventoryRequest"
            | "XenoResonatorUpgradeRequest"
            | "XenoResonatorEffectRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    game.resonator.handle(
                        &kind,
                        &f,
                        &game.shop,
                        &game.items,
                        &game.ship_modules,
                        &mut p,
                        &mut self.rng,
                        &log,
                    )
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        self.send_bundle(msgs, &format!("yeni sistem: {name}"))
                            .await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(&format!("   unanswered: {name}"));
                        Ok(())
                    }
                }
            }
            "PublicWorldBossRequest" => {
                let msgs = self.boss_request(lo_core::pytime::now());
                self.send_bundle(msgs, "event: PublicWorldBossRequest")
                    .await
            }
            "RankingsEventsInfoRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    game.event_rankings.handle(&mut p, &game.cal, &f, now)
                };
                if msgs.is_empty() {
                    Ok(())
                } else {
                    self.send_bundle(msgs, "event: RankingsEventsInfoRequest")
                        .await
                }
            }
            "ArmoryUnlockInfoRequest"
            | "ArmoryUnlockSelectGroupRequest"
            | "ArmoryUnlockDrawRequest"
            | "ArmoryUnlockClaimRequest" => {
                let kind = name.to_string();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    match kind.as_str() {
                        "ArmoryUnlockInfoRequest" => {
                            vec![game.armory.info_cmd(&p, &game.items, now)]
                        }
                        "ArmoryUnlockSelectGroupRequest" => game.armory.select(
                            &mut p,
                            &game.items,
                            now,
                            f.get("group").and_then(Value::as_i64).unwrap_or(0),
                            &log,
                        ),
                        "ArmoryUnlockDrawRequest" => game.armory.draw(
                            &game.shop,
                            &game.items,
                            &game.ship_modules,
                            &game.skill_tree,
                            &game.settings,
                            Some(&game.cal),
                            &mut p,
                            &mut self.rng,
                            &self.menu.status_cache,
                            now,
                            f.get("count").and_then(Value::as_i64).unwrap_or(1),
                            f.get("type").and_then(Value::as_i64).unwrap_or(1),
                            &log,
                        ),
                        _ => game.armory.claim(
                            &game.shop,
                            &game.items,
                            &game.ship_modules,
                            &game.skill_tree,
                            &game.settings,
                            Some(&game.cal),
                            &mut p,
                            &mut self.rng,
                            &self.menu.status_cache,
                            now,
                            f.get("index").and_then(Value::as_i64).unwrap_or(0),
                            &log,
                        ),
                    }
                };
                self.send_bundle(msgs, &format!("yeni sistem: {name}"))
                    .await
            }
            "AssemblyBuildRequest" | "AssemblySkipRequest" => {
                let is_build = name == "AssemblyBuildRequest";
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let daily = lo_game::login_calendar::fields(&mut p, now);
                    let hook = |_: &str| None;
                    let ctx = templates::Ctx {
                        items: &game.items,
                        maps: &game.links,
                        markers: &game.markers,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                        hook: &hook,
                        daily: Some(daily),
                    };
                    let menu = &self.menu;
                    let updates = |p: &mut Profile,
                                   rng: &mut lo_core::pyrandom::Random,
                                   loots: &[String],
                                   removed: &[i64]| {
                        lo_game::inventory::update_msgs(
                            &game.shop,
                            &game.ship_modules,
                            &ctx,
                            menu,
                            p,
                            rng,
                            loots,
                            removed,
                        )
                    };
                    let up_key = f.get("recipeLootId").and_then(Value::as_str).unwrap_or("");
                    if game.items.client_items["upgrades"].get(up_key).is_some() {
                        // the Upgrade tab (`upgrades.py`): Assembly.handle routes an upgrade_ recipe there first
                        Some(
                            if is_build {
                                lo_game::upgrades::build(
                                    &game.shop,
                                    &game.items,
                                    &game.settings,
                                    &game.cal,
                                    &mut p,
                                    &mut self.rng,
                                    &updates,
                                    &f,
                                    now,
                                    &log,
                                )
                            } else {
                                lo_game::upgrades::skip(
                                    &game.items,
                                    &game.settings,
                                    &mut p,
                                    &mut self.rng,
                                    &updates,
                                    &f,
                                    now,
                                    &log,
                                )
                            }
                            .unwrap_or_default(),
                        )
                    } else if is_build {
                        game.assembly.build(
                            &game.shop,
                            &game.items,
                            &game.settings,
                            &mut p,
                            &game.cal,
                            &f,
                            now,
                            &log,
                            &mut self.rng,
                            &updates,
                        )
                    } else {
                        game.assembly.skip(
                            &game.shop,
                            &game.items,
                            &game.settings,
                            &mut p,
                            &game.cal,
                            &f,
                            now,
                            &log,
                            &mut self.rng,
                            &updates,
                        )
                    }
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        let note = if is_build {
                            "AssemblyBuild: AssemblyBuildRequest"
                        } else {
                            "AssemblySkip: AssemblySkipRequest"
                        };
                        self.send_bundle(msgs, note).await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(
                            "   LibreOrbit: this Assembly request is not ported yet, no reply",
                        );
                        Ok(())
                    }
                }
            }
            "AssemblyRecipeSelectRequest" | "AssemblySetFilterRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    if name == "AssemblyRecipeSelectRequest" {
                        game.assembly.select(
                            &game.shop,
                            &game.items,
                            &game.settings,
                            &mut p,
                            &game.cal,
                            &f,
                            now,
                        )
                    } else {
                        game.assembly.set_filter(&mut p, &f);
                        Vec::new()
                    }
                };
                if msgs.is_empty() {
                    Ok(())
                } else {
                    self.send_bundle(msgs, "AssemblyRecipeSelect: AssemblyRecipeSelectRequest")
                        .await
                }
            }
            "AssemblyCollectRequest" | "AssemblyCollectAllRequest" => {
                let all = name == "AssemblyCollectAllRequest";
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let up_key = f.get("recipeLootId").and_then(Value::as_str).unwrap_or("");
                    if !all && game.items.client_items["upgrades"].get(up_key).is_some() {
                        // the Upgrade tab (`upgrades.py`)
                        Some(
                            lo_game::upgrades::collect(
                                &game.shop,
                                &game.items,
                                &game.ship_modules,
                                &game.skill_tree,
                                &game.settings,
                                &game.cal,
                                &mut p,
                                &mut self.rng,
                                &f,
                                now,
                                &log,
                            )
                            .unwrap_or_default(),
                        )
                    } else if all {
                        game.assembly.collect_all(
                            &game.shop,
                            &game.items,
                            &game.ship_modules,
                            &game.skill_tree,
                            &game.settings,
                            &game.cal,
                            &mut p,
                            &mut self.rng,
                            &self.menu.status_cache,
                            &f,
                            now,
                            &log,
                        )
                    } else {
                        game.assembly.collect(
                            &game.shop,
                            &game.items,
                            &game.ship_modules,
                            &game.skill_tree,
                            &game.settings,
                            &game.cal,
                            &mut p,
                            &mut self.rng,
                            &self.menu.status_cache,
                            &f,
                            now,
                            &log,
                        )
                    }
                };
                match msgs {
                    Some(msgs) if !msgs.is_empty() => {
                        let note = if all {
                            "AssemblyCollectAll: AssemblyCollectAllRequest"
                        } else {
                            "AssemblyCollect: AssemblyCollectRequest"
                        };
                        self.send_bundle(msgs, note).await
                    }
                    Some(_) => Ok(()),
                    None => {
                        self.game.log(
                            "   LibreOrbit: this Assembly result's reward is not ported yet, no reply",
                        );
                        Ok(())
                    }
                }
            }
            "LabRefinementRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    game.shop.refine(
                        &game.items,
                        &game.ship_modules,
                        &game.settings,
                        &mut p,
                        &mut self.rng,
                        &f,
                        &log,
                    )
                };
                if msgs.is_empty() {
                    Ok(())
                } else {
                    self.send_bundle(msgs, "shop/hangar: LabRefinementRequest")
                        .await
                }
            }
            "LabUpdateItemRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    game.shop.upgrade(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        &mut p,
                        &mut self.rng,
                        &f,
                        lo_core::pytime::now(),
                        &log,
                    )
                };
                self.send_bundle(msgs, "shop/hangar: LabUpdateItemRequest")
                    .await
            }
            "LabUpdateRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    vec![game.shop.lab_cmd(&p)]
                };
                self.send_bundle(msgs, "shop/hangar: LabUpdateRequest")
                    .await
            }
            "HangarShipImportConfigRequest" => {
                let docked = self.docked();
                if !docked {
                    self.game
                        .log("   hangar: HangarShipImportConfigRequest refused (not at a station)");
                    let msg = (
                        "HangarShipImportConfigCommand".to_string(),
                        json!({
                            "shipId": d.msg.int("targetShipId").unwrap_or(0),
                            "errorMessage": self.game.shop.stack_msg("eqt_error_playerMayNotEquip2"),
                            "resultId": 0,
                        }),
                    );
                    return self
                        .send_bundle(vec![msg], "shop/hangar: HangarShipImportConfigRequest")
                        .await;
                }
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    let mut msgs = game.shop.import_config(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        &mut p,
                        &mut self.rng,
                        &f,
                        lo_core::pytime::now(),
                        &log,
                    );
                    msgs.extend(self.after_fitting(&mut p, true));
                    msgs
                };
                self.send_bundle(msgs, "shop/hangar: HangarShipImportConfigRequest")
                    .await
            }
            "HangarShipLoadConfigRequest" => {
                let docked = self.docked();
                if !docked {
                    self.game
                        .log("   hangar: HangarShipLoadConfigRequest refused (not at a station)");
                    let msg = (
                        "HangarShipLoadConfigCommand".to_string(),
                        json!({
                            "title": self.game.shop.stack_msg("eqt_error_generic"),
                            "description": self.game.shop.stack_msg("eqt_error_playerMayNotEquip2"),
                            "resultId": 0,
                        }),
                    );
                    return self
                        .send_bundle(vec![msg], "shop/hangar: HangarShipLoadConfigRequest")
                        .await;
                }
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    let pet = Self::pet_fit(&p);
                    let mut msgs = game.shop.load_config(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        &mut p,
                        &mut self.rng,
                        &f,
                        lo_core::pytime::now(),
                        &log,
                    );
                    let changed = Self::pet_fit(&p) != pet;
                    msgs.extend(self.after_fitting(&mut p, changed));
                    msgs
                };
                self.send_bundle(msgs, "shop/hangar: HangarShipLoadConfigRequest")
                    .await
            }
            "HangarShipClearConfigRequest" => {
                let docked = self.docked();
                if !docked {
                    self.game
                        .log("   hangar: HangarShipClearConfigRequest refused (not at a station)");
                    let msg = (
                        "HangarShipClearConfigCommand".to_string(),
                        json!({"resultId": 0, "errorMessage": self.game.shop.stack_msg("eqt_error_playerMayNotEquip2")}),
                    );
                    return self
                        .send_bundle(vec![msg], "shop/hangar: HangarShipClearConfigRequest")
                        .await;
                }
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    let pet = Self::pet_fit(&p);
                    let mut msgs = game.shop.clear_config(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        &mut p,
                        &mut self.rng,
                        &f,
                        lo_core::pytime::now(),
                        &log,
                    );
                    let changed = Self::pet_fit(&p) != pet;
                    msgs.extend(self.after_fitting(&mut p, changed));
                    msgs
                };
                self.send_bundle(msgs, "shop/hangar: HangarShipClearConfigRequest")
                    .await
            }
            "HangarShipSaveConfigRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    game.shop.save_config(&mut p, &f, &log)
                };
                self.send_bundle(msgs, "shop/hangar: HangarShipSaveConfigRequest")
                    .await
            }
            "HangarShipSellDroneRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    game.shop.sell_drone(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        &mut p,
                        &mut self.rng,
                        &self.menu.status_cache,
                        &f,
                        lo_core::pytime::now(),
                        &log,
                    )
                };
                self.send_bundle(msgs, "shop/hangar: HangarShipSellDroneRequest")
                    .await
            }
            "HangarShipRenamePetRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    lo_game::pet::rename(
                        &game.items,
                        &game.shop,
                        &game.settings,
                        &mut p,
                        &f,
                        lo_core::pytime::now(),
                        &log,
                    )
                };
                self.send_bundle(msgs, "shop/hangar: HangarShipRenamePetRequest")
                    .await
            }
            "HangarShipUnlockSlotRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    lo_game::pet::unlock(&game.items, &game.settings, &mut p, &f, &log).map(
                        |mut msgs| {
                            msgs.extend(game.shop.money_msgs(&game.items, &p));
                            msgs
                        },
                    )
                };
                match msgs {
                    Some(msgs) => {
                        self.send_bundle(msgs, "shop/hangar: HangarShipUnlockSlotRequest")
                            .await
                    }
                    None => {
                        self.game.log(
                            "   LibreOrbit: this P.E.T. slot purchase is not ported yet, no reply",
                        );
                        Ok(())
                    }
                }
            }
            "HangarShipSellItemRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    game.shop.sell(
                        &game.items,
                        &game.ship_modules,
                        &game.settings,
                        &mut p,
                        &self.menu.status_cache,
                        &f,
                        lo_core::pytime::now(),
                        &log,
                    )
                };
                if msgs.is_empty() {
                    Ok(())
                } else {
                    self.send_bundle(msgs, "shop/hangar: HangarShipSellItemRequest")
                        .await
                }
            }
            "HangarShipMoveItemsRequest" => {
                let docked = self.docked();
                if !docked {
                    self.game
                        .log("   hangar: HangarShipMoveItemsRequest refused (not at a station)");
                    let msg = (
                        "HangarShipMoveItemsCommand".to_string(),
                        json!({
                            "result": 0,
                            "errorMessage": self.game.shop.stack_msg("eqt_error_playerMayNotEquip2"),
                        }),
                    );
                    return self
                        .send_bundle(vec![msg], "shop/hangar: HangarShipMoveItemsRequest")
                        .await;
                }
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    let pet = Self::pet_fit(&p);
                    let mut msgs = game.shop.move_items(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        &mut p,
                        &mut self.rng,
                        &f,
                        lo_core::pytime::now(),
                        &log,
                    );
                    let changed = Self::pet_fit(&p) != pet;
                    msgs.extend(self.after_fitting(&mut p, changed));
                    msgs
                };
                self.send_bundle(msgs, "shop/hangar: HangarShipMoveItemsRequest")
                    .await
            }
            "HangarShipEquipmentRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    // `ship_sid`: an unknown shipId means the active ship
                    let sid = d.msg.int("shipId").unwrap_or(0).to_string();
                    let sid = if p.d["ships"].get(&sid).is_some() {
                        Some(sid)
                    } else {
                        None
                    };
                    game.shop
                        .equipment_cmd(&game.items, &game.ship_modules, &mut p, sid.as_deref())
                };
                match msgs {
                    Some(m) => {
                        self.send_bundle(vec![m], "shop/hangar: HangarShipEquipmentRequest")
                            .await?;
                        Ok(())
                    }
                    None => {
                        self.game.log(
                            "   LibreOrbit: HangarShipEquipmentRequest not ported yet, no reply",
                        );
                        Ok(())
                    }
                }
            }
            "QuestAcceptRequest" => {
                let id = d.msg.int("questId").unwrap_or(0);
                let near = self
                    .station_assets
                    .as_ref()
                    .and_then(lo_game::assets::StationAssets::near_giver)
                    .is_some();
                if !near {
                    // not next to the quest giver: the fork's text and the quest list
                    self.game.log(&format!(
                        "   quest not taken: far from the quest giver ({id})"
                    ));
                    let msgs = {
                        let game = self.game.clone();
                        let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let now = lo_core::pytime::now();
                        let ctx = quest::QuestCtx {
                            data: &game.quests,
                            links: &game.links,
                            cal: &game.cal,
                            settings: &game.settings,
                            now,
                        };
                        let (n, m) = game.items.legacy("0|A|STM|msg_maybe_quest_at_nyx");
                        vec![(n.to_string(), m), self.quest.list_cmd(&ctx, &mut p)]
                    };
                    return self.send_bundle(msgs, "quest: far away").await;
                }
                let game = self.game.clone();
                let now = lo_core::pytime::now();
                let msgs = {
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let log = |s: &str| game.log(s);
                    let ctx = quest::QuestCtx {
                        data: &game.quests,
                        links: &game.links,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                    };
                    let mult = 1.0
                        + lo_game::booster::mods(&game.items, &mut p, &game.settings, now)
                            .iter()
                            .find(|(k, _)| k == "quest_reward")
                            .map_or(0.0, |(_, v)| *v);
                    let mut rng = std::mem::take(&mut self.rng);
                    let mut reward = |p: &mut Profile, loot: &str, n: i64| {
                        game.shop
                            .reward(
                                &game.items,
                                &game.ship_modules,
                                &game.skill_tree,
                                &game.settings,
                                Some(&game.cal),
                                p,
                                &mut rng,
                                &self.menu.status_cache,
                                loot,
                                n,
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    let m = self.quest.accept(&ctx, &mut p, id, mult, &mut reward, &log);
                    self.rng = rng;
                    m
                };
                self.send_bundle(msgs, "quest: accept").await
            }
            "QuestCancelRequest" => {
                let id = d.msg.int("questId").unwrap_or(0);
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let ctx = quest::QuestCtx {
                        data: &game.quests,
                        links: &game.links,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                    };
                    self.quest.cancel(&ctx, &mut p, id, &log)
                };
                self.send_bundle(msgs, "quest: cancel").await
            }
            "MapAssetActivationRequest" => {
                // a Clan Battle Station asset: cbs.py is not ported, the fork answers nothing for other assets
                Ok(())
            }
            "PetRequest" => {
                // `pet.request`: launch, stop and the toggle; the gear shortcuts and the repair/fuel buttons come later.
                let kind = d.msg.int("petRequestType").unwrap_or(-1);
                let owned = {
                    let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    lo_game::pet::owned(&p)
                };
                if !owned {
                    return Ok(());
                }
                let active = self.pet_active.load(std::sync::atomic::Ordering::SeqCst);
                if kind == 4 {
                    self.pet_repair()?;
                } else if kind == 6 {
                    self.pet_buy_fuel()?;
                } else if kind == 3 || kind == 5 {
                    // `launch_into`: the shortcut's gear (combo versions when fitted)
                    let (wanted, fallback) = if kind == 3 { (12, 2) } else { (11, 9) };
                    let t = {
                        let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        if lo_game::pet::installed_gears(&self.game.items, &mut p)
                            .contains_key(&wanted)
                        {
                            wanted
                        } else {
                            fallback
                        }
                    };
                    self.pet_gear_select(t, 0).await?;
                } else if kind == 0 || (kind == 2 && !active) {
                    if self.pet_launch().await? {
                        let msgs = vec![(
                            "LegacyModule".to_string(),
                            json!({"message": "0|A|STM|msg_pet_activated"}),
                        )];
                        self.write(self.game.encode_msgs(msgs))?;
                    }
                } else if kind == 1 || kind == 2 {
                    if !active {
                        return Ok(());
                    }
                    self.pet_stop("msg_pet_deactivated")?;
                }
                Ok(())
            }
            "PetGearActivationRequest" => {
                let t = d
                    .msg
                    .module("gearTypeToActivate")
                    .and_then(|m| m.int("typeValue"))
                    .unwrap_or(0);
                let opt = d.msg.int("optParam").unwrap_or(0);
                self.pet_gear_select(t, opt).await
            }
            "QuestGiverApproachedRequest" => {
                let giver = d.msg.int("questGiverId").unwrap_or(0);
                let near = self
                    .station_assets
                    .as_ref()
                    .and_then(lo_game::assets::StationAssets::near_giver);
                let mut msgs = if near == Some(giver) {
                    self.run_quest_event("giver", serde_json::Map::new()).await
                } else {
                    Vec::new()
                };
                if msgs.is_empty() {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let now = lo_core::pytime::now();
                    let ctx = quest::QuestCtx {
                        data: &game.quests,
                        links: &game.links,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                    };
                    msgs.push(self.quest.list_cmd(&ctx, &mut p));
                }
                self.send_bundle(msgs, "quest giver").await
            }
            "HallOfFameTopRequest" => {
                // the ranking's main page
                let f = d.msg.to_json(true);
                let kind = f["type"].as_i64().unwrap_or(0);
                let msg = if matches!(kind, 12..=15 | 19) {
                    Some(self.hall_of_clans(kind))
                } else {
                    let now = lo_core::pytime::now();
                    self.hall_of_fame(0, |r, p| ranks::hof_top(r, p, &f, now))
                };
                match msg {
                    Some(m) => {
                        let shown = f
                            .get("type")
                            .map_or_else(|| "None".to_string(), Value::to_string);
                        self.send_bundle(vec![m], &format!("Hall of Fame: {shown}"))
                            .await
                    }
                    None => {
                        self.game
                            .log("   LibreOrbit: Hall of Fame page not known, no reply");
                        Ok(())
                    }
                }
            }
            "HallOfFamePagesRequest" => {
                let f = d.msg.to_json(true);
                let page = f["page"].as_i64().unwrap_or(1);
                let msg = self.hall_of_fame(page, |_, p| Some(ranks::hof_pages(p, &f)));
                self.send_bundle(msg.into_iter().collect(), "Hall of Fame page")
                    .await
            }
            "HallOfFameDataListRequest" => {
                let f = d.msg.to_json(true);
                let msg = self.hall_of_fame(0, |_, p| Some(ranks::hof_events(p, &f)));
                self.send_bundle(msg.into_iter().collect(), "Hall of Fame etkinlikleri")
                    .await
            }
            "GalaxyGateBuilderInfoRequest" => {
                // the builder's window: the recorded template with the profile's values; identical again while a
                // finished gate is shown and nothing changed (`Gates.info_request`)
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    game.gates.ensure(&mut p);
                    let now = lo_core::pytime::now();
                    let tpl = game
                        .templates
                        .response("GalaxyGateBuilderInfoRequest", &json!({}))
                        .and_then(|msgs| {
                            msgs.into_iter()
                                .find(|(n, _)| n == "GalaxyGateBuilderInfoCommand")
                                .map(|(_, f)| f)
                        })
                        .unwrap_or_else(|| {
                            json!({"gates": [], "spinAmounts": game.gates.d["spin_amounts"].clone(),
                                   "bonusRewardsDay": false, "galaxyGateDay": false})
                        });
                    let discount = game.shop.discount(&game.items, &p, now);
                    let cmd =
                        game.gates
                            .info_cmd(&tpl, &p, &game.settings, &game.cal, discount, now);
                    let seen = lo_game::gates::Gates::seen(&cmd.1);
                    let finished = cmd.1["gates"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|g| g["state"].as_i64() == Some(1));
                    if finished && self.gates_sent.as_deref() == Some(seen.as_str()) {
                        Vec::new()
                    } else {
                        self.gates_sent = Some(seen);
                        vec![cmd]
                    }
                };
                if msgs.is_empty() {
                    Ok(())
                } else {
                    self.send_bundle(msgs, "gate builder: info").await
                }
            }
            "GalaxyGateBuilderGetGatePartsRequest" => {
                // the parts collected for a gate (none while the builder is not played)
                let msg = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    game.gates.ensure(&mut p);
                    let f = d.msg.to_json(true);
                    game.gates.parts_cmd(&p, &f)
                };
                self.write(self.game.encode_msgs(vec![msg]))?;
                Ok(())
            }
            "GalaxyGateBuilderMultiEnergyRequest" => {
                // the builder's spins: free energy first, then uridium
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    game.gates.ensure(&mut p);
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let discount = game.shop.discount(&game.items, &p, now);
                    let log = |s: &str| game.log(s);
                    game.gates.spin(
                        &game.shop,
                        &game.items,
                        &game.ship_modules,
                        &game.settings,
                        &game.cal,
                        discount,
                        &mut p,
                        &mut self.rng,
                        &self.menu.status_cache,
                        &f,
                        now,
                        &log,
                    )
                };
                self.send_bundle(msgs, "gate builder: spin").await
            }
            "GalaxyGateBuilderBuyLifeRequest" => {
                // buying a life (five at most) once the gate is prepared
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    game.gates.ensure(&mut p);
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    game.gates.buy_life(
                        &game.shop,
                        &game.items,
                        &game.settings,
                        &mut p,
                        &f,
                        now,
                        &log,
                    )
                };
                self.send_bundle(msgs, "gate builder: lives").await
            }
            "GalaxyGateBuilderSetupGateRequest" => {
                // preparing a built gate: its profile record and the reply (the portal in X-1 is not added yet)
                let (msgs, sent) = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    game.gates.ensure(&mut p);
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    let tpl = game
                        .templates
                        .response("GalaxyGateBuilderInfoRequest", &json!({}))
                        .and_then(|msgs| {
                            msgs.into_iter()
                                .find(|(n, _)| n == "GalaxyGateBuilderInfoCommand")
                                .map(|(_, f)| f)
                        })
                        .unwrap_or_else(|| {
                            json!({"gates": [], "spinAmounts": game.gates.d["spin_amounts"].clone(),
                                   "bonusRewardsDay": false, "galaxyGateDay": false})
                        });
                    let discount = game.shop.discount(&game.items, &p, now);
                    game.gates.setup(
                        &tpl,
                        &mut p,
                        &game.settings,
                        &game.cal,
                        discount,
                        &f,
                        now,
                        &log,
                    )
                };
                if let Some(seen) = sent {
                    self.gates_sent = Some(seen);
                }
                self.gate_prepared();
                self.send_bundle(msgs, "gate builder: prepare").await
            }
            "GalaxyGateBuilderSaveSpinAmountRequest" => {
                // the spin amount chosen in the builder (no reply)
                let f = d.msg.to_json(true);
                let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                self.game.gates.ensure(&mut p);
                self.game.gates.save_spin(&mut p, &f);
                Ok(())
            }
            "AutopilotInfoRequest" | "AutopilotInfoSaveRequest" => {
                // the assistant's settings (info sends the JSON the client holds, save takes it back)
                let msgs = {
                    let game = self.game.clone();
                    let (map_id, alive) = if name == "AutopilotInfoRequest" && self.map.is_some() {
                        let map_id = {
                            let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                            p.d["position"]["mapId"].as_i64().unwrap_or(0)
                        };
                        let names = self
                            .map_ask(|reply| lo_world::MapCmd::NpcNames { reply })
                            .await
                            .unwrap_or_default();
                        (Some(map_id), names)
                    } else {
                        (None, Vec::new())
                    };
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    if name == "AutopilotInfoRequest" {
                        match map_id {
                            Some(map_id) => vec![game.autopilot.info_cmd(
                                &game.world_data.cfg,
                                map_id,
                                &alive,
                                &mut p,
                            )],
                            None => {
                                let text = autopilot::Autopilot::info_json(
                                    &mut p,
                                    None,
                                    &Default::default(),
                                );
                                vec![(
                                    "AutopilotInfoCommand".to_string(),
                                    json!({"remainingSeconds": game.autopilot.premium_sec,
                                           "laserRange": 0, "result": true,
                                           "autopilotInfos": text}),
                                )]
                            }
                        }
                    } else {
                        let f = d.msg.to_json(true);
                        let log = |s: &str| game.log(s);
                        vec![game.autopilot.save(&mut p, &f, &log)]
                    }
                };
                self.send_bundle(msgs, &format!("yeni sistem: {name}"))
                    .await
            }
            "HangarShipAutoBuyCpuAmmoRequest" => {
                // the ammo the auto-buy CPU will buy (ALB-X / RB-X)
                let iid = d.msg.int("itemId").unwrap_or(0);
                let ammo = d.msg.str("ammoLootId").unwrap_or("").to_string();
                let f = d.msg.to_json(true);
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let loot = p.d["items"]
                        .get(iid.to_string())
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let cfg = game.items.e["extras"]
                        .get(&loot)
                        .and_then(|x| x.get("auto_pickup"));
                    let kind = cfg.and_then(|c| c.get("type")).and_then(Value::as_str);
                    let prefix_ok = match kind {
                        Some("laser") => ammo.starts_with("ammunition_laser_"),
                        Some("rocket") => {
                            ammo.starts_with("ammunition_rocket_")
                                || ammo.starts_with("ammunition_rocketlauncher_")
                        }
                        _ => false,
                    };
                    let ok = prefix_ok && game.shop.price(&game.items, &p, &ammo, 1).is_some();
                    if ok {
                        if !p.d["auto_buy_ammo"].is_object() {
                            p.d["auto_buy_ammo"] = json!({});
                        }
                        p.d["auto_buy_ammo"][&loot] = json!(ammo);
                        p.mark_dirty();
                        game.log(&format!("   auto-buy: {loot} -> {ammo}"));
                    }
                    let _ = &f;
                    vec![(
                        "HangarShipAutoBuyCpuAmmoCommand".to_string(),
                        json!({
                            "result": if ok { 1 } else { 0 }, "cpuItemId": iid,
                            "ammoLootId": ammo,
                            "errorMessage": if ok { Value::Null } else { game.shop.stack_msg("eqt_error_generic") },
                        }),
                    )]
                };
                self.send_bundle(msgs, "auto-buy ammo").await
            }
            "CollectBoxRequest" => {
                // The box is taken when the ship is close enough; the loot itself still comes later.
                let h = d.msg.str("itemHash").unwrap_or("").to_string();
                let now = lo_core::pytime::now();
                // Capture the Beacon: a beacon at rest is a collectable (`AddBeaconCommand`), taken like a box.
                if h.starts_with("CTB-") {
                    let Some(pos) = self.map_pos().await else {
                        return Ok(());
                    };
                    let game = self.game.clone();
                    let map_id = {
                        let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        p.d["position"]["mapId"].as_i64().unwrap_or(0)
                    };
                    let harvest = game.combat.harvest_distance;
                    let msgs = {
                        let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let dead = p.d["ship"]
                            .get("hitPoints")
                            .and_then(Value::as_f64)
                            .unwrap_or(1.0)
                            <= 0.0;
                        let jumping = self.jump.is_some();
                        let active = game.ctb.active(&game.cal, now);
                        self.ctb.collect(
                            &game.ctb, active, &mut p, map_id, &h, pos.x, pos.y, now, harvest,
                            dead, jumping,
                        )
                    };
                    if !msgs.is_empty() {
                        let _ = self.write(self.game.encode_msgs(msgs));
                    }
                    return Ok(());
                }
                // Spaceball's prize boxes: the session holds their contents and grants them.
                if h.starts_with("SB-") {
                    let Some(pos) = self.map_pos().await else {
                        return Ok(());
                    };
                    let Some(bpos) = self
                        .map_ask(|reply| lo_world::MapCmd::BoxPos {
                            hash: h.clone(),
                            reply,
                        })
                        .await
                        .flatten()
                    else {
                        return Ok(());
                    };
                    let harvest = self.game.combat.harvest_distance;
                    if bpos.distance(pos) > harvest {
                        return Ok(());
                    }
                    let Some(contents) = self.spaceball.boxes.remove(&h) else {
                        return Ok(());
                    };
                    if let Some(link) = &self.map {
                        let _ = link.handle.try_send(lo_world::MapCmd::RemoveBox {
                            player: link.player,
                            hash: h.clone(),
                        });
                    }
                    let msgs = {
                        let game = self.game.clone();
                        let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let mut msgs: Vec<Msg> = vec![(
                            "RemoveCollectableCommand".to_string(),
                            json!({"collected": true, "hash": h}),
                        )];
                        for (loot, n) in &contents {
                            match loot.as_str() {
                                "credits" | "currency_credits" => {
                                    self.game.tax(&mut p, *n, "collect_bonusbox");
                                    lo_game::ranks::gain_currency(
                                        &mut p,
                                        "credits",
                                        *n,
                                        Some("collect_bonusbox"),
                                        "",
                                    );
                                }
                                "uridium" | "currency_uridium" => lo_game::ranks::gain_currency(
                                    &mut p,
                                    "uridium",
                                    *n,
                                    Some("collect_bonusbox"),
                                    "",
                                ),
                                "currency_experience" => lo_game::ranks::gain_currency(
                                    &mut p,
                                    "ep",
                                    *n,
                                    Some("collect_bonusbox"),
                                    "",
                                ),
                                "currency_honour" => lo_game::ranks::gain_currency(
                                    &mut p,
                                    "honourPoints",
                                    *n,
                                    Some("collect_bonusbox"),
                                    "",
                                ),
                                _ => {
                                    lo_game::ranks::add_resource(&game.items, &mut p, loot, *n);
                                }
                            }
                            msgs.push((
                                "LegacyModule".to_string(),
                                json!({"message": format!("0|LM|ST|LOT|{loot}|{n}")}),
                            ));
                        }
                        p.mark_dirty();
                        msgs.extend(game.shop.money_msgs(&game.items, &p));
                        msgs
                    };
                    let _ = self.write(self.game.encode_msgs(msgs));
                    self.game.log(&format!("   Spaceball box {h}"));
                    return Ok(());
                }
                if self.pickup(&h, false).await {
                    return Ok(());
                }
                let Some(player) = self.map.as_ref().map(|l| l.player) else {
                    return Ok(());
                };
                let Some(mut kind) = self
                    .map_ask(|reply| lo_world::MapCmd::BoxCheck {
                        player,
                        hash: h.clone(),
                        reply,
                    })
                    .await
                    .flatten()
                else {
                    return Ok(());
                };
                // A keyed box stays on the ground without its key (`world.py`: `open_booty`). The green key may
                // be bought silently when Settings > Gameplay has `autoBuyGreenBootyKeys` on.
                if let Some(key) = self.game.loot.key(&kind) {
                    let has_key = {
                        let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        p.resource(&key) >= 1.0
                    };
                    if !has_key {
                        if key == "resource_booty-key" {
                            let auto = {
                                let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                                p.gameplay("autoBuyGreenBootyKeys")
                            };
                            if !auto {
                                let _ = self.write(self.game.encode_msgs(vec![(
                                    "LegacyModule".to_string(),
                                    json!({"message": "0|A|STM|msg_booty-key-green_auto_buy_not_active"}),
                                )]));
                                return Ok(());
                            }
                            let docked = self.docked();
                            let bought = {
                                let game = self.game.clone();
                                let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                                let f = json!({"lootId": &key, "amount": 1});
                                let log = |s: &str| game.log(s);
                                game.shop.buy(
                                    &game.items,
                                    &game.ship_modules,
                                    &game.skill_tree,
                                    &game.settings,
                                    Some(&game.cal),
                                    &mut p,
                                    &self.menu.status_cache,
                                    &mut self.rng,
                                    &f,
                                    true,
                                    docked,
                                    now,
                                    &log,
                                )
                            };
                            if let Some(msgs) = bought.filter(|m| !m.is_empty()) {
                                self.send_bundle(msgs, "auto-buy green key").await?;
                            }
                            let has_key = {
                                let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                                p.resource(&key) >= 1.0
                            };
                            if !has_key {
                                let _ = self.write(self.game.encode_msgs(vec![(
                                    "LegacyModule".to_string(),
                                    json!({"message": "0|A|STM|msg_booty-key-green_no_uridium_for_auto_buy"}),
                                )]));
                                return Ok(());
                            }
                        } else {
                            let message = self.game.loot.missing_message(&kind).unwrap_or_default();
                            let _ = self.write(self.game.encode_msgs(vec![(
                                "LegacyModule".to_string(),
                                json!({"message": format!("0|A|STM|{message}")}),
                            )]));
                            return Ok(());
                        }
                    }
                }
                // Take the box (it may have been removed while the purchase ran).
                let mut taken = false;
                if let Some(current) = self
                    .map_ask(|reply| lo_world::MapCmd::TakeBox {
                        player,
                        hash: h.clone(),
                        reply,
                    })
                    .await
                    .flatten()
                {
                    kind = current;
                    taken = true;
                }
                if taken {
                    // The contents: `npc.json`'s bonus_boxes for a BONUS_BOX, `loot.py`'s draw for a keyed box.
                    let mut gained: Vec<(String, i64)> = Vec::new();
                    if self.game.loot.key(&kind).is_some() {
                        let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        gained =
                            self.game
                                .loot
                                .pick_all(&p, &kind, &self.game.cal, now, &mut self.rng);
                    }
                    // The map sends the box's `RemoveCollectableCommand`; here come the key and the loot lines.
                    let mut msgs: Vec<Msg> = Vec::new();
                    if let Some(key) = self.game.loot.key(&kind) {
                        let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        p.add_resource(&key, -1);
                        if let Some(line) = self.game.loot.key_line(&p, &kind) {
                            msgs.push(("LegacyModule".to_string(), json!({"message": line})));
                        }
                    }
                    if !gained.is_empty() {
                        let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        for (loot, n) in &gained {
                            match loot.as_str() {
                                "credits" | "currency_credits" => {
                                    self.game.tax(&mut p, *n, "collect_bonusbox");
                                    lo_game::ranks::gain_currency(
                                        &mut p,
                                        "credits",
                                        *n,
                                        Some("collect_bonusbox"),
                                        "",
                                    );
                                }
                                "uridium" | "currency_uridium" => lo_game::ranks::gain_currency(
                                    &mut p,
                                    "uridium",
                                    *n,
                                    Some("collect_bonusbox"),
                                    "",
                                ),
                                "currency_experience" => lo_game::ranks::gain_currency(
                                    &mut p,
                                    "ep",
                                    *n,
                                    Some("collect_bonusbox"),
                                    "",
                                ),
                                "currency_honour" => lo_game::ranks::gain_currency(
                                    &mut p,
                                    "honourPoints",
                                    *n,
                                    Some("collect_bonusbox"),
                                    "",
                                ),
                                _ => {
                                    lo_game::ranks::add_resource(
                                        &self.game.items,
                                        &mut p,
                                        loot,
                                        *n,
                                    );
                                }
                            }
                            msgs.push((
                                "LegacyModule".to_string(),
                                json!({"message": format!("0|LM|ST|LOT|{loot}|{n}")}),
                            ));
                        }
                        p.mark_dirty();
                    }
                    self.write(self.game.encode_msgs(msgs))?;
                    self.game.log(&format!("   collected box {h} ({kind})"));
                }
                Ok(())
            }
            "HarvestRequest" => {
                let h = d.msg.str("itemHash").unwrap_or("").to_string();
                self.harvest(&h).await;
                Ok(())
            }
            "AttackLaserRequest" => self.laser_start(d.msg.int("targetId").unwrap_or(0)).await,
            "AttackRocketRequest" => self.rocket(d.msg.int("targetId").unwrap_or(0)).await,
            "ExpeditionBackRequest" => {
                // pve_modes.py: back to the company's home map (X-1), at its station.
                let now = lo_core::pytime::now();
                let fac = {
                    let p = self.game.lock();
                    p.d["pilot"].get("factionId").and_then(Value::as_i64)
                };
                let home = match fac.unwrap_or(1) {
                    1 => 1,
                    2 => 5,
                    3 => 9,
                    _ => 5,
                };
                let pos = self.home_station(home);
                self.game.lock().ach("jump", Value::Null);
                self.change_map(home, pos.0, pos.1, false, now).await;
                Ok(())
            }
            "KillScreenRepairRequest" => {
                // `world.kill_screen_repair`: the station's free repair (full HP on the company's home map), the
                // portal's (full HP at the nearest portal) or the spot's (a share of the HP and attack protection).
                let now = lo_core::pytime::now();
                let kind = d
                    .msg
                    .module("selection")
                    .and_then(|s| s.int("repairTypeValue"))
                    .unwrap_or(1);
                let ctx = self.death.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let offers = ctx
                    .as_ref()
                    .map(|c| c.offers.clone())
                    .unwrap_or_else(|| vec![(1, 0)]);
                let Some(price) = offers.iter().find(|(k, _)| *k == kind).map(|(_, p)| *p) else {
                    self.game
                        .log(&format!("   no repair: option {kind}, price None"));
                    if self.gate_visit.is_some() || self.mode_visit.is_some() {
                        self.death_again(now);
                        return Ok(());
                    }
                    if let Some(ctx) = &ctx {
                        let msgs = vec![(
                            "KillScreenUpdateCommand".to_string(),
                            json!({"options": ctx.options}),
                        )];
                        self.write(self.game.encode_msgs(msgs))?;
                    }
                    return Ok(());
                };
                let (dead, faction, level, map_id, hp_max, shield_max, uridium, vouchers, fever) = {
                    let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    (
                        p.d["ship"]
                            .get("hitPoints")
                            .and_then(Value::as_i64)
                            .unwrap_or(1)
                            <= 0,
                        p.d["pilot"].get("factionId").and_then(Value::as_i64),
                        p.d["pilot"]
                            .get("level")
                            .and_then(Value::as_i64)
                            .unwrap_or(1),
                        p.d["position"]["mapId"].as_i64().unwrap_or(1),
                        p.d["ship"]
                            .get("hitMax")
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                        p.d["ship"]
                            .get("shieldMax")
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                        p.d["pilot"]
                            .get("uridium")
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                        p.d["gates"]
                            .get("voucher")
                            .and_then(Value::as_i64)
                            .unwrap_or(0)
                            .max(0),
                        lo_game::fever::Fever::free_repair(&p),
                    )
                };
                if !dead {
                    return Ok(());
                }
                if uridium < price {
                    self.game
                        .log(&format!("   no repair: option {kind}, price {price}"));
                    if let Some(ctx) = &ctx {
                        let msgs = vec![(
                            "KillScreenUpdateCommand".to_string(),
                            json!({"options": ctx.options}),
                        )];
                        self.write(self.game.encode_msgs(msgs))?;
                    }
                    return Ok(());
                }
                let map_free = self.game.world_data.cfg["maps"][map_id.to_string()]["free_repair"]
                    .as_bool()
                    .unwrap_or(false);
                // a repair coupon covers the portal and the spot (unless the map already repairs for free)
                let coupon = matches!(kind, 2 | 3) && vouchers > 0 && !map_free && !fever;
                // the station's: here if this is the own company's map, otherwise on the home map (`respawn_home`)
                let station = self
                    .game
                    .templates
                    .station(&self.game.links, map_id, faction)
                    .filter(|s| s["type"].as_i64() == faction)
                    .map(|_| self.home_station(map_id));
                if kind == 1 && station.is_none() {
                    {
                        let mut p = self.game.lock();
                        p.d["ship"]["hitPoints"] = json!(hp_max);
                        p.d["ship"]["shield"] = json!(shield_max);
                        p.mark_dirty();
                    }
                    self.game
                        .log("   repair at the station: respawning on the company home map");
                    let upper = self.game.links.x8_home(faction.unwrap_or(1), level, map_id);
                    let home = upper.unwrap_or(match faction {
                        Some(1) => 1,
                        Some(3) => 9,
                        _ => 5,
                    });
                    let (x, y) = self.home_station(home);
                    self.change_map(home, x, y, false, now).await;
                    return Ok(());
                }
                let Some(ctx) = &ctx else {
                    return Ok(());
                };
                let back = match kind {
                    gates::REPAIR_RAID_GATE => self.gate_revive(now).await,
                    gates::REPAIR_SESSION => {
                        let spot = self.mode_revive(now);
                        if spot.is_none() {
                            // not yet
                            self.death_again(now);
                        }
                        spot
                    }
                    _ => None,
                };
                let (hp, shield, x, y, protection) = match kind {
                    1 => {
                        let (x, y) = station.unwrap_or((ctx.pos.x, ctx.pos.y));
                        (hp_max, shield_max, x, y, 0.0)
                    }
                    gates::REPAIR_RAID_GATE | gates::REPAIR_SESSION => {
                        let Some(spot) = back else {
                            return Ok(());
                        };
                        (hp_max, shield_max, spot.x, spot.y, 0.0)
                    }
                    2 => {
                        let Some(spot) = ctx
                            .portals
                            .iter()
                            .min_by(|a, b| a.distance(ctx.pos).total_cmp(&b.distance(ctx.pos)))
                            .copied()
                        else {
                            return Ok(());
                        };
                        (hp_max, shield_max, spot.x, spot.y, 0.0)
                    }
                    _ => {
                        let ratio = self.game.settings.level("on_spot_hp") as f64 / 100.0;
                        let protection = self.game.settings.level("on_spot_protection") as f64;
                        (
                            ((hp_max as f64 * ratio).max(1.0)) as i64,
                            0,
                            ctx.pos.x,
                            ctx.pos.y,
                            protection,
                        )
                    }
                };
                let mut msgs: Vec<(String, Value)> = Vec::new();
                {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    if price > 0 {
                        lo_game::ranks::gain_currency(
                            &mut p,
                            "uridium",
                            -price,
                            Some("repair_ship"),
                            "",
                        );
                    }
                    if coupon && let Some(gates) = p.d["gates"].as_object_mut() {
                        gates.insert("voucher".into(), json!(vouchers - 1));
                    }
                    p.d["ship"]["hitPoints"] = json!(hp);
                    p.d["ship"]["shield"] = json!(shield);
                    if let Some(pos) = p.d["position"].as_object_mut() {
                        pos.insert("x".into(), json!(x as i64));
                        pos.insert("y".into(), json!(y as i64));
                    }
                    p.mark_dirty();
                    if price > 0 {
                        let shop = self.game.shop.money_msgs(&self.game.items, &p);
                        msgs.extend(shop);
                    }
                }
                self.reply(msgs);
                if let Some(link) = &self.map {
                    let _ = link.handle.try_send(lo_world::MapCmd::Respawn {
                        player: link.player,
                        pos: lo_world::Pos::new(x, y),
                        hp,
                        shield,
                        protection_sec: protection,
                    });
                }
                let label = match kind {
                    1 => "in_station",
                    2 => "at_portal",
                    gates::REPAIR_RAID_GATE => "run option 7",
                    gates::REPAIR_SESSION => "run option 13",
                    _ => "in_place",
                };
                self.game.log(&format!(
                    "   repair ({label}, {price} U): respawned at ({},{}) with {hp} HP",
                    x as i64, y as i64
                ));
                if coupon {
                    self.game
                        .log(&format!("   repair coupon used (left {})", vouchers - 1));
                }
                // `world.reload_msgs`: `@gemi` and the map's objects; the client's `ReadyRequest` then rebuilds
                // the ready bundle and the map announces itself again (`world.resend`).
                let seed = self
                    .game
                    .templates
                    .entry
                    .get("seed")
                    .cloned()
                    .unwrap_or(Value::Null);
                let reload = {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let w = self.game.world(&seed, now);
                    let mut msgs = Vec::new();
                    if let Some(g) = bundles::gemi(&w, &mut p) {
                        msgs.push(g);
                    }
                    for (name, a) in
                        self.game
                            .templates
                            .world_msgs(&self.game.links, map_id, "entry", None)
                    {
                        if name == "AssetCreateCommand" {
                            msgs.push((name, a));
                        }
                    }
                    msgs
                };
                self.map_ready
                    .store(false, std::sync::atomic::Ordering::SeqCst);
                self.map_pending = true;
                self.write(self.game.encode_msgs(reload))?;
                Ok(())
            }
            "JumpRequest" => {
                // `world.jump`: the nearest portal within `JUMP_RADIUS`, the level/key checks, `JumpInitiatedCommand`,
                // then the map change 3.05 s later (`jump_done`).
                let now = lo_core::pytime::now();
                if self.jump.is_some() {
                    return Ok(());
                }
                let (map_id, fac, level, dead) = {
                    let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    (
                        p.d["position"]["mapId"].as_i64().unwrap_or(1),
                        p.d["pilot"].get("factionId").and_then(Value::as_i64),
                        p.d["pilot"]
                            .get("level")
                            .and_then(Value::as_i64)
                            .unwrap_or(1),
                        p.d["ship"]
                            .get("hitPoints")
                            .and_then(Value::as_f64)
                            .unwrap_or(1.0)
                            <= 0.0,
                    )
                };
                // `world.jump` uses the portal `check_gates` announced as nearby, not the profile's move target.
                let gate = self.near_gate.and_then(|id| {
                    self.gate_ctx.as_ref().and_then(|gc| {
                        gc.gates
                            .iter()
                            .find(|g| g["gateId"].as_i64() == Some(id))
                            .cloned()
                    })
                });
                let Some(gate) = gate else {
                    if !dead {
                        let (n, m) = self.game.items.legacy("0|A|STM|jumpgate_failed_no_gate");
                        self.write(self.game.encode_msgs(vec![(n.to_string(), m)]))?;
                    }
                    self.game.log("   no jump: not near a portal");
                    return Ok(());
                };
                let gate = gate.as_object().cloned().unwrap_or_default();
                let gate_id = gate.get("gateId").and_then(Value::as_i64).unwrap_or(0);
                let target = gate.get("target").and_then(Value::as_i64).unwrap_or(0);
                let from = self.game.lock().d["position"]["mapId"].as_i64();
                if self.pvp_locks(from.unwrap_or(1), target, lo_core::pytime::now()) {
                    let (n, m) = self.game.items.legacy("0|A|STM|jumpgate_failed_pvp_map");
                    self.write(self.game.encode_msgs(vec![(n.to_string(), m)]))?;
                    self.game
                        .log(&format!("   portal {gate_id}: PvP in progress (4-X)"));
                    return Ok(());
                }
                // a gate-run portal (`gate`) has no level requirement
                let prepared = gate.get("gate").is_some_and(lo_core::settings::truthy);
                let need = if prepared {
                    0
                } else {
                    self.game
                        .links
                        .level_required(target, fac, &self.game.settings)
                };
                if level < need {
                    let (n, m) = self
                        .game
                        .items
                        .legacy(&format!("0|A|STM|jumplevelfalse|%!|{need}"));
                    self.write(self.game.encode_msgs(vec![(n.to_string(), m)]))?;
                    self.game.log(&format!(
                        "   portal {gate_id}: {} requires level {need}",
                        self.game.links.name(target)
                    ));
                    return Ok(());
                }
                if gate.get("fee").and_then(Value::as_str) == Some("silver_key") {
                    let key = "resource_booty-key-silver";
                    let has = {
                        let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        p.resource(key) >= 1.0
                    };
                    if !has {
                        let (n, m) = self
                            .game
                            .items
                            .legacy("0|A|STM|msg_hidden_pirate_map_no_silverkey");
                        self.write(self.game.encode_msgs(vec![(n.to_string(), m)]))?;
                        self.game
                            .log(&format!("   portal {gate_id}: no Silver Booty Key for 5-4"));
                        return Ok(());
                    }
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    p.add_resource(key, -1);
                    p.mark_dirty();
                }
                if gate.get("windowed").is_some_and(lo_core::settings::truthy) {
                    // the other modes' windows are not ported yet: no wrong jump
                    if self.mode_window(&gate, now).await {
                        return Ok(());
                    }
                    self.game
                        .log(&format!("   portal {gate_id}: windowed portal not ported"));
                    return Ok(());
                }
                if gate.get("paid").is_some_and(lo_core::settings::truthy)
                    && !self.labyrinth_fee(target, now)
                {
                    return Ok(());
                }
                // `change_map`: an explicit arrival, the destination's station, a random spot, or else next to the
                // return portal (which the entry beacon announces as `at_portal`).
                let (ax, ay, at_portal) = match gate.get("arrival") {
                    Some(Value::Array(a)) if a.len() >= 2 => (
                        a[0].as_f64().unwrap_or(0.0),
                        a[1].as_f64().unwrap_or(0.0),
                        false,
                    ),
                    Some(Value::String(s)) if s == "station" => {
                        match self.game.templates.station(&self.game.links, target, fac) {
                            Some(st) => (
                                st["posX"].as_f64().unwrap_or(0.0),
                                st["posY"].as_f64().unwrap_or(0.0),
                                false,
                            ),
                            None => {
                                let (ax, ay) = self.game.links.arrival(map_id, target, fac);
                                (
                                    ax.as_f64().unwrap_or(0.0),
                                    ay.as_f64().unwrap_or(0.0),
                                    false,
                                )
                            }
                        }
                    }
                    Some(Value::String(s)) if s == "random" => {
                        let (x, y) = self.game.links.random_arrival(target, &mut self.rng);
                        (x as f64, y as f64, false)
                    }
                    _ => {
                        let (ax, ay) = self.game.links.arrival(map_id, target, fac);
                        (ax.as_f64().unwrap_or(0.0), ay.as_f64().unwrap_or(0.0), true)
                    }
                };
                self.ability_reveal(lo_core::pytime::now());
                self.write(self.game.encode_msgs(vec![(
                    "JumpInitiatedCommand".to_string(),
                    json!({"mapId": target, "gateId": gate_id}),
                )]))?;
                self.game.log(&format!(
                    "   portal {gate_id}: {} -> {} jump started",
                    self.game.links.name(map_id),
                    self.game.links.name(target)
                ));
                *self.attack.lock().unwrap_or_else(|e| e.into_inner()) = None;
                self.jump = Some(JumpState {
                    at: now + lo_game::map_links::JUMP_DELAY_SEC,
                    dest: target,
                    arrive: (ax, ay),
                    at_portal,
                    event_gate: gate
                        .get("gate")
                        .and_then(Value::as_str)
                        .filter(|_| gate.contains_key("event_gate"))
                        .map(str::to_string),
                    astral_exit: gate.contains_key("astral_exit"),
                });
                Ok(())
            }
            "AttackAbortLaserRequest" => {
                self.laser_stop();
                Ok(())
            }
            "InstantRepairRequest" => {
                let f = d.msg.to_json(true);
                self.instant_repair(&f).await;
                Ok(())
            }
            "TradeSellOreRequest" => {
                let f = d.msg.to_json(true);
                self.sell_ore(&f).await;
                Ok(())
            }
            "TradeRequest" => {
                if self.map.is_none() {
                    return Ok(());
                }
                let msgs = vec![self.trade_info().await];
                self.send_bundle(msgs, "rafineri: fiyatlar").await
            }
            "ShipSelectRequest" => {
                // selecting an alien: `ShipSelectionCommand` and the attack hint (once); assets, P.E.T. and other players are not ported
                let tid = d.msg.int("targetId").unwrap_or(0);
                let (sel, hint) = match self
                    .map_ask(|reply| lo_world::MapCmd::NpcInfo {
                        id: tid,
                        select: true,
                        reply,
                    })
                    .await
                    .flatten()
                {
                    Some(n) => {
                        self.ability_retarget(tid).await;
                        let stype = match &n.model {
                            Value::String(s) => s
                                .parse::<i64>()
                                .ok()
                                .or_else(|| n.data["npc_id"].as_i64())
                                .unwrap_or(0),
                            v => v.as_i64().unwrap_or(0),
                        };
                        // the definition's shield/HP are the maxima (`world.selection`); `+1` for a shield, as
                        // the official recording shows (StreuneR 30,000 / 30,001)
                        let shield_max = n.data["shield"].as_f64().unwrap_or(0.0) as i64;
                        let hp_max = n.data["hp"].as_f64().unwrap_or(0.0) as i64;
                        (
                            Some((
                                "ShipSelectionCommand".to_string(),
                                json!({
                                    "userId": tid, "shipType": stype, "shield": n.shield,
                                    "shieldMax": if shield_max != 0 { shield_max + 1 } else { 0 },
                                    "hitpoints": n.hp, "hitpointsMax": hp_max, "nanoHull": 0,
                                    "maxNanoHull": 0, "shieldSkill": false,
                                }),
                            )),
                            !n.friendly,
                        )
                    }
                    None => match self
                        .map_ask(|reply| lo_world::MapCmd::ShipSelection {
                            id: lo_core::EntityId(tid.max(0) as u64),
                            reply,
                        })
                        .await
                        .flatten()
                    {
                        Some((hp, hp_max, shield, shield_max)) => (
                            Some((
                                "ShipSelectionCommand".to_string(),
                                json!({
                                    "userId": tid, "shipType": 0, "shield": shield,
                                    "shieldMax": shield_max, "hitpoints": hp,
                                    "hitpointsMax": hp_max, "nanoHull": 0,
                                    "maxNanoHull": 0, "shieldSkill": false,
                                }),
                            )),
                            false,
                        ),
                        // the player's own P.E.T. (`pet.selection_msg`)
                        None => match self
                            .map_ask(|reply| lo_world::MapCmd::PetSelection {
                                player: self
                                    .map
                                    .as_ref()
                                    .map(|l| l.player)
                                    .unwrap_or(lo_core::PlayerId(0)),
                                id: tid,
                                reply,
                            })
                            .await
                            .flatten()
                        {
                            Some((hp, hp_max, shield, shield_max)) => {
                                let stype = {
                                    let mut p =
                                        self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                                    lo_game::pet::ship_type(&self.game.items, &mut p)
                                };
                                (
                                    Some((
                                        "ShipSelectionCommand".to_string(),
                                        json!({
                                            "userId": tid, "shipType": stype, "shield": shield,
                                            "shieldMax": shield_max, "hitpoints": hp,
                                            "hitpointsMax": hp_max, "nanoHull": 0,
                                            "maxNanoHull": 0, "shieldSkill": false,
                                        }),
                                    )),
                                    false,
                                )
                            }
                            None => (None, false),
                        },
                    },
                };
                if let Some(sel) = sel {
                    // the attack ends when another target is selected
                    if self.attacking().is_some_and(|t| t != tid) {
                        self.laser_stop();
                    }
                    *self.selected.lock().unwrap_or_else(|e| e.into_inner()) = Some(tid);
                    let mut msgs = vec![sel];
                    if hint {
                        let log = |s: &str| self.game.log(s);
                        let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        msgs.extend(lo_game::tips::show(
                            &self.game.settings,
                            &mut p,
                            lo_game::tips::ATTACK,
                            &log,
                        ));
                    }
                    self.write(self.game.encode_msgs(msgs))?;
                }
                Ok(())
            }
            "MoveRequest" => {
                let g = |k: &str| d.msg.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
                self.game.log(&format!(
                    "<- MoveRequest position=({},{}) target=({},{})",
                    g("positionX") as i64,
                    g("positionY") as i64,
                    g("targetX") as i64,
                    g("targetY") as i64
                ));
                {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    p.d["position"]["x"] = Value::from(g("targetX") as i64);
                    p.d["position"]["y"] = Value::from(g("targetY") as i64);
                    p.mark_dirty();
                }
                if let Some(link) = &self.map {
                    let _ = link.handle.try_send(lo_world::MapCmd::Move {
                        player: link.player,
                        to: lo_world::Pos::new(g("targetX"), g("targetY")),
                        from: Some(lo_world::Pos::new(g("positionX"), g("positionY"))),
                    });
                }
                self.trade_moved();
                Ok(())
            }
            "UIButtonTriggerRequest" => {
                // the window opened (`windows.opened`) matters to the windows module only; the exit starts its countdown
                let item = d.msg.str("itemId").unwrap_or("").to_string();
                if item == "logout" {
                    self.logout_start();
                } else {
                    // `social.window`: the notification arrives twice at startup, the reply goes once; the warp
                    // window (`ship_warp.py`) is not ported
                    let now = lo_core::pytime::now();
                    let duplicate = self
                        .last_window
                        .as_ref()
                        .is_some_and(|(last, at)| *last == item && now - *at < 1.0);
                    let _ = duplicate;
                    if item == "plutus" {
                        self.reply(self.plutus_window(now));
                    }
                    if item == "payload_escort" {
                        let info = self.mimesis_window(now);
                        self.reply(info);
                    }
                    if item == invasion::EVENT {
                        let game = self.game.clone();
                        let mut p = game.lock();
                        self.reply(game.invasion.window(&mut p, &game.cal, now));
                    }
                    self.last_window = Some((item, now));
                }
                Ok(())
            }
            "LogoutCancelRequest" => {
                // the client closes its exit window (no reply when no countdown was running)
                let cancelled = self.logout.take();
                if cancelled.is_some() {
                    self.game.log("   exit cancelled");
                }
                let (n, m) = self.game.items.legacy("0|t");
                self.send_bundle(vec![(n.to_string(), m)], "exit cancelled")
                    .await
            }
            "ResetSettingsRequest" => {
                // Settings > Keyboard > Reset: the seed's key bindings, written to the profile (no reply)
                let kb = self.game.templates.entry["seed"]["UserKeyBindingsUpdate"]["changedKeyBindings"]
                    .clone();
                {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    p.d["key_bindings"] = kb;
                    p.mark_dirty();
                }
                self.game.log("   profile written: ResetSettingsRequest");
                Ok(())
            }
            "DailyLoginRewardDayRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let now = lo_core::pytime::now();
                    vec![(
                        "DailyLoginRewardDayCommand".to_string(),
                        Value::Object(login_calendar::fields(&mut p, now)),
                    )]
                };
                self.send_bundle(msgs, "daily login: info").await
            }
            "DailyLoginClaimTodayRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let now = lo_core::pytime::now();
                    let d = login_calendar::state(&mut p, now)
                        .get("day")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    if login_calendar::claimed_today(&mut p, now) || d >= login_calendar::DAYS {
                        let day = login_calendar::today_index(&mut p, now);
                        game.log(&format!(
                            "   daily login: claimed today or calendar finished (day {d})"
                        ));
                        vec![(
                            "DailyLoginClaimTodayCommand".to_string(),
                            json!({"err": "already_claimed", "claimed": false, "day": day}),
                        )]
                    } else {
                        let month = login_calendar::fields(&mut p, now)["month"]
                            .as_i64()
                            .unwrap_or(0);
                        let reward = game.daily_months[month.to_string()][d as usize].clone();
                        let loot = reward["item"].as_str().unwrap_or("").to_string();
                        let count = reward["count"].as_i64().unwrap_or(0);
                        let premium = reward["premium"].clone();
                        {
                            let today = lo_core::pytime::from_timestamp(now)
                                .map(|t| t.date().format("%Y-%m-%d").to_string())
                                .unwrap_or_default();
                            let o = p.d["daily_login"].as_object_mut().expect("daily_login");
                            o.insert("day".into(), json!(d + 1));
                            o.insert("last".into(), json!(today));
                            p.mark_dirty();
                        }
                        let log = |s: &str| game.log(s);
                        let mut msgs = game
                            .shop
                            .reward(
                                &game.items,
                                &game.ship_modules,
                                &game.skill_tree,
                                &game.settings,
                                Some(&game.cal),
                                &mut p,
                                &mut self.rng,
                                &self.menu.status_cache,
                                &loot,
                                count,
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default();
                        let mut extra = String::new();
                        if premium.get("item").is_some() {
                            let pl = premium["item"].as_str().unwrap_or("");
                            let pn = premium["count"].as_i64().unwrap_or(0);
                            msgs.extend(
                                game.shop
                                    .reward(
                                        &game.items,
                                        &game.ship_modules,
                                        &game.skill_tree,
                                        &game.settings,
                                        Some(&game.cal),
                                        &mut p,
                                        &mut self.rng,
                                        &self.menu.status_cache,
                                        pl,
                                        pn,
                                        1,
                                        now,
                                        &log,
                                    )
                                    .unwrap_or_default(),
                            );
                            extra = format!(" + {pl}");
                        }
                        game.log(&format!(
                            "   daily login: day {} reward {loot} x{count}{extra}",
                            d + 1
                        ));
                        let day = login_calendar::today_index(&mut p, now);
                        msgs.insert(
                            0,
                            (
                                "DailyLoginClaimTodayCommand".to_string(),
                                json!({"err": "", "claimed": true, "day": day}),
                            ),
                        );
                        msgs.push((
                            "DailyLoginRewardDayCommand".to_string(),
                            Value::Object(login_calendar::fields(&mut p, now)),
                        ));
                        msgs
                    }
                };
                self.send_bundle(msgs, "daily login: reward").await
            }
            "DisplaySettingsRequest" => {
                // the display settings, then the shortcut bars rebuilt (the fork's achievement call sends nothing)
                let f = d.msg.to_json(true);
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    settings_requests::apply(&mut p, "DisplaySettingsRequest", &f);
                    p.ach("display", json!({"use2d": f.get("displayUse2d")}));
                    let tpl = game.templates.entry["ready"]
                        .as_array()
                        .and_then(|a| a.iter().find(|m| m["_m"] == "MenuInitializationCommand"))
                        .cloned();
                    match tpl {
                        Some(tpl) => {
                            let now = lo_core::pytime::now();
                            let daily = login_calendar::fields(&mut p, now);
                            let hook = |_: &str| None;
                            let ctx = templates::Ctx {
                                items: &game.items,
                                maps: &game.links,
                                markers: &game.markers,
                                cal: &game.cal,
                                settings: &game.settings,
                                now,
                                hook: &hook,
                                daily: Some(daily),
                            };
                            let m = templates::patch_template(
                                &ctx,
                                &mut p,
                                &mut self.menu,
                                "MenuInitializationCommand",
                                &tpl,
                            );
                            vec![("MenuInitializationCommand".to_string(), m)]
                        }
                        None => Vec::new(),
                    }
                };
                if msgs.is_empty() {
                    Ok(())
                } else {
                    self.send_bundle(msgs, "UI: shortcut bars").await
                }
            }
            "SlotBarConfigSetRequest" => {
                // an item dropped on a shortcut bar: the menu is rebuilt (`MenuInitializationCommand`); quest events
                // (`slot_bar`) are not ported
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let tpl = game.templates.entry["ready"]
                        .as_array()
                        .and_then(|a| a.iter().find(|m| m["_m"] == "MenuInitializationCommand"))
                        .cloned();
                    let f = d.msg.to_json(true);
                    match tpl {
                        Some(tpl) if p.slot_bar_set(&f, &tpl["slotBars"]) => {
                            let now = lo_core::pytime::now();
                            let daily = login_calendar::fields(&mut p, now);
                            let hook = |_: &str| None;
                            let ctx = templates::Ctx {
                                items: &game.items,
                                maps: &game.links,
                                markers: &game.markers,
                                cal: &game.cal,
                                settings: &game.settings,
                                now,
                                hook: &hook,
                                daily: Some(daily),
                            };
                            let m = templates::patch_template(
                                &ctx,
                                &mut p,
                                &mut self.menu,
                                "MenuInitializationCommand",
                                &tpl,
                            );
                            Some(vec![("MenuInitializationCommand".to_string(), m)])
                        }
                        _ => None,
                    }
                };
                match msgs {
                    Some(msgs) => self.send_bundle(msgs, "shortcut bar").await,
                    None => Ok(()),
                }
            }
            "UIWindowUpdateRequest" => {
                // a window moved, resized or closed: the interface layout is written (event windows are not ported)
                let f = d.msg.to_json(true);
                {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    settings_requests::apply(&mut p, name, &f);
                    game.note_hangar(&p);
                }
                self.game.log("   profile written: UIWindowUpdateRequest");
                let trade = f["itemId"].as_str().is_some_and(|i| i.contains("trade"));
                if trade && !truthy(&f["maximized"]) {
                    self.trade_close();
                }
                Ok(())
            }
            "UserMessageInitRequest"
            | "UserMessageGetTargetRequest"
            | "UserMessageInboxListRequest"
            | "UserMessageOutboxListRequest"
            | "BlackListGetRequest"
            | "UserMessageDeleteRequest"
            | "UserMessageUpdateStatusRequest"
            | "UserMessageNoteListRequest"
            | "UserMessageNoteAddRequest"
            | "UserMessageNoteUpdateRequest"
            | "UserMessageNoteDeleteRequest"
            | "BlackListAddRequest"
            | "BlackListDeleteRequest"
            | "UserMessageSendRequest"
            | "UserMessageLootRequest" => {
                let others = if name == "UserMessageSendRequest" {
                    self.hub.addressees(&d.msg.to_json(true), &self.game)
                } else {
                    Vec::new()
                };
                let mut letter = None;
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    if name == "UserMessageSendRequest" {
                        let log = |s: &str| game.log(s);
                        let (msgs, sent) = mail::send(&mut p, &game.shop, &f, now, &others, &log);
                        letter = sent;
                        msgs
                    } else if name == "UserMessageLootRequest" {
                        let log = |s: &str| game.log(s);
                        let menu = self.menu.status_cache.clone();
                        let mut rng = std::mem::take(&mut self.rng);
                        let mut reward = |p: &mut Profile, loot: &str, n: i64| {
                            game.shop
                                .reward(
                                    &game.items,
                                    &game.ship_modules,
                                    &game.skill_tree,
                                    &game.settings,
                                    Some(&game.cal),
                                    p,
                                    &mut rng,
                                    &menu,
                                    loot,
                                    n,
                                    1,
                                    now,
                                    &log,
                                )
                                .unwrap_or_default()
                        };
                        let msgs = mail::loot(
                            &mut p,
                            f.get("ids").unwrap_or(&Value::Null),
                            &mut reward,
                            &log,
                        );
                        self.rng = rng;
                        msgs
                    } else {
                        match name {
                            "UserMessageInitRequest" => vec![mail::init_cmd(&p)],
                            "UserMessageGetTargetRequest" => vec![mail::targets()],
                            "UserMessageInboxListRequest" => {
                                let f = d.msg.to_json(true);
                                vec![mail::box_cmd(&p, true, f.get("startIndex"))]
                            }
                            "UserMessageOutboxListRequest" => {
                                let f = d.msg.to_json(true);
                                vec![mail::box_cmd(&p, false, f.get("startIndex"))]
                            }
                            "UserMessageDeleteRequest" => mail::delete(
                                &mut p,
                                &game.shop,
                                f.get("inbox").is_some_and(truthy),
                                f.get("deleteIds").unwrap_or(&Value::Null),
                            ),
                            "UserMessageUpdateStatusRequest" => mail::status(
                                &mut p,
                                &game.shop,
                                f.get("inbox").is_some_and(truthy),
                                f.get("status")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(mail::READ),
                                f.get("ids").unwrap_or(&Value::Null),
                            ),
                            n if n.starts_with("UserMessageNote") => {
                                mail::notes(&mut p, &game.shop, n, &f, now)
                            }
                            "BlackListAddRequest" | "BlackListDeleteRequest" => {
                                mail::blacklist(&mut p, &game.shop, name, &f)
                            }
                            _ => vec![mail::blacklist_get(&p)],
                        }
                    }
                };
                if let Some(m) = letter {
                    self.hub.deliver(m);
                }
                self.send_bundle(msgs, &format!("sosyal: {name}")).await
            }
            "ContactListRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    vec![contacts::list_cmd(&mut p, &f, &mut self.contacts_last)]
                };
                self.send_bundle(msgs, "sosyal: ContactListRequest").await
            }
            "ContactRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    contacts::request(&game.items, &mut p, &f, &mut self.contacts_last)
                };
                self.send_bundle(msgs, "sosyal: ContactRequest").await
            }
            "ContactListSettingsModule" => {
                // the contacts window's filters, written to the profile (no reply)
                let f = d.msg.to_json(true);
                let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                if !p.d["contacts"].is_object() {
                    p.d["contacts"] = json!({});
                }
                let defaults = [
                    ("showClanMembers", true),
                    ("showRequests", true),
                    ("showFriends", true),
                    ("showBlacklistPlayers", false),
                ];
                let mut filters = serde_json::Map::new();
                for (k, v) in defaults {
                    let on = f.get(k).and_then(Value::as_bool).unwrap_or(v);
                    filters.insert(k.to_string(), json!(on));
                }
                p.d["contacts"]["filters"] = Value::Object(filters);
                p.mark_dirty();
                Ok(())
            }
            "ContactListBlockInvitationsModule" => {
                // "block all invitations": the profile flag, the module and the client's confirmation window
                let f = d.msg.to_json(true);
                let on = f
                    .get("blockAllInvitations")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    if !p.d["contacts"].is_object() {
                        p.d["contacts"] = json!({});
                    }
                    p.d["contacts"]["invite_block"] = json!(on);
                    p.mark_dirty();
                }
                let shop = &self.game.shop;
                let text = if on {
                    "messaging_successLayer_blockAllInvites_text"
                } else {
                    "messaging_successLayer_unblockAllInvites_text"
                };
                self.send_bundle(
                    vec![
                        (
                            "ContactListBlockInvitationsModule".to_string(),
                            json!({"_": "ContactListBlockInvitationsModule", "blockAllInvitations": on}),
                        ),
                        (
                            "ContactListBlockInvitationsTipsCommand".to_string(),
                            json!({
                                "_": "ContactListBlockInvitationsTipsCommand",
                                "title": shop.stack_msg("messaging_confirmLayer_blockAllInvites_title"),
                                "text": shop.stack_msg(text),
                            }),
                        ),
                    ],
                    "sosyal: ContactListBlockInvitationsModule",
                )
                .await
            }
            "InternalPilotBioRequest" => {
                // the recorded card with the profile's saved fields and the rank; the time played is accounted here
                let f = d.msg.to_json(true);
                let clan = self.clan_card();
                let ranking = self.hall_place();
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let now = lo_core::pytime::now();
                    let start = self.play_start.unwrap_or(now);
                    let played =
                        p.d.get("play_sec")
                            .and_then(lo_save::hangar::num)
                            .unwrap_or(0.0)
                            + (now - start).max(0.0);
                    self.play_start = Some(now);
                    p.d["play_sec"] = json!(played);
                    p.mark_dirty();
                    let bio = p.d.get("pilot_bio").cloned().unwrap_or_else(|| json!({}));
                    let rank = json!({
                        "rank": p.d["pilot"].get("dailyRank").cloned().unwrap_or(json!(1)),
                        "playTime": played as i64 / 3600,
                        "userName": p.d["pilot"].get("userName").cloned().unwrap_or(json!("")),
                        "userId": p.user_id().unwrap_or(0),
                        "registrationDate": format!(
                            "{}.0",
                            p.d.get("created").and_then(Value::as_str).unwrap_or("")
                        ),
                        "ranking": ranking,
                        "clanName": clan.0,
                        "clanRank": clan.1,
                        "clanMemberCount": clan.2,
                    });
                    game.templates
                        .response("InternalPilotBioRequest", &f)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|(n, m)| {
                            if n != "InternalPilotBioUserProfileCommand" {
                                return (n, m);
                            }
                            let mut o = m.as_object().cloned().unwrap_or_default();
                            if let Some(b) = bio.as_object() {
                                for (k, v) in b {
                                    o.insert(k.clone(), v.clone());
                                }
                            }
                            if let Some(r) = rank.as_object() {
                                for (k, v) in r {
                                    o.insert(k.clone(), v.clone());
                                }
                            }
                            o.retain(|k, _| m.get(k).is_some() || k == "_");
                            (n, Value::Object(o))
                        })
                        .collect::<Vec<Msg>>()
                };
                self.send_bundle(msgs, "pilot card").await
            }
            "InternalPilotBioUpdateUserNameRequest" => {
                // the pilot's name (game.rename): 3-20 characters, printable, no banned names, 48 h apart with the setting on
                let name = d.msg.str("userName").unwrap_or("").trim().to_string();
                let now = lo_core::pytime::now();
                let other = self.hub.find_name(&name);
                let other = other.is_some_and(|x| !Arc::ptr_eq(&x, &self.game));
                let old = self.game.name();
                let (reply, changed) = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let last =
                        p.d.get("name_change")
                            .and_then(lo_save::hangar::num)
                            .unwrap_or(0.0);
                    let problem = lo_game::name_problem(&name);
                    let why = if problem == Some("length") {
                        Some("change_pilotname_error_signs_number")
                    } else if problem.is_some() {
                        Some("change_pilotname_error_signs_illegal")
                    } else if lo_game::name_banned(&name) {
                        Some("name_banned")
                    } else if other || game.clans().is_member_name(&name, &old) {
                        Some("change_pilotname_error_inUse")
                    } else if game.settings.switch("clan_cooldown") && now - last < 48.0 * 3600.0 {
                        Some("name_cooldown")
                    } else {
                        None
                    };
                    match why {
                        None => {
                            if let Some(pl) = p.d["pilot"].as_object_mut() {
                                pl.insert("userName".into(), json!(name));
                            }
                            p.d["name_change"] = json!(now);
                            p.mark_dirty();
                            game.log(&format!("   pilot name: {name}"));
                            (
                                json!({"_": "InternalPilotBioUpdateResultsCommand", "success": true,
                                       "baseStackCommand": game.shop.stack_msg("change_pilotname_success")}),
                                true,
                            )
                        }
                        Some(w) => {
                            game.log(&format!(
                                "   pilot name not changed: {} ({w})",
                                lo_game::py_repr(&name)
                            ));
                            let raw = match w {
                                "name_banned" => Some("This Pilot name is not permitted."),
                                // the fork's English text, the last change's date filled in
                                "name_cooldown" => Some(
                                    "You can only rename your Pilot once every 48 hours. (Your last name change: %DATETIME%)",
                                ),
                                _ => None,
                            };
                            let stack = match raw {
                                Some(text) => {
                                    let when = lo_core::pytime::localtime(last.floor() as i64)
                                        .map(|t| t.at.format("%d.%m.%Y %H:%M").to_string())
                                        .unwrap_or_default();
                                    json!({"_": "BaseStackCommand", "type": 1, "enumBaseKey": 0,
                                           "stringBasekey": text.replace("%DATETIME%", &when),
                                           "argsList": []})
                                }
                                None => game.shop.stack_msg(w),
                            };
                            (
                                json!({"_": "InternalPilotBioUpdateResultsCommand", "success": false,
                                       "baseStackCommand": stack}),
                                false,
                            )
                        }
                    }
                };
                if changed {
                    self.clan_renamed(&old, &name);
                    let chat = self
                        .game
                        .chat
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    if let Some(chat) = chat {
                        let uid = {
                            let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                            p.user_id().unwrap_or(0).to_string()
                        };
                        chat.update_user(Some(&uid), Some(&name), None).await;
                    }
                }
                self.send_bundle(
                    vec![("InternalPilotBioUpdateResultsCommand".to_string(), reply)],
                    "pilot card: name",
                )
                .await
            }
            "InternalPilotBioUpdateRequest" => {
                // the pilot card's saved fields (the status text keeps its own request)
                let f = d.msg.to_json(true);
                {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let mut bio = serde_json::Map::new();
                    if let Some(o) = f.as_object() {
                        for (k, v) in o {
                            if k != "_" && k != "userId" {
                                bio.insert(k.clone(), v.clone());
                            }
                        }
                    }
                    if let Some(old) = p.d["pilot_bio"].get("statusMessage") {
                        bio.insert("statusMessage".into(), old.clone());
                    }
                    p.d["pilot_bio"] = Value::Object(bio);
                    p.mark_dirty();
                }
                self.send_bundle(
                    vec![(
                        "InternalPilotBioUpdateResultsCommand".to_string(),
                        json!({"_": "InternalPilotBioUpdateResultsCommand", "success": true, "baseStackCommand": null}),
                    )],
                    "pilot card: record",
                )
                .await
            }
            "InternalPilotBioUpdateStatusRequest" => {
                let text = d
                    .msg
                    .str("statusMessage")
                    .unwrap_or("")
                    .chars()
                    .take(200)
                    .collect::<String>();
                {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    if !p.d["pilot_bio"].is_object() {
                        p.d["pilot_bio"] = json!({});
                    }
                    p.d["pilot_bio"]["statusMessage"] = json!(text);
                    p.mark_dirty();
                }
                self.send_bundle(
                    vec![(
                        "InternalPilotBioUpdateResultsCommand".to_string(),
                        json!({"_": "InternalPilotBioUpdateResultsCommand", "success": true, "baseStackCommand": null}),
                    )],
                    "pilot card: status",
                )
                .await
            }
            "GroupInvitationBlockToggleRequest" => {
                // group invitations blocked or not (toggled at each request)
                let active = {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let v = !p.d.get("invite_block").is_some_and(truthy);
                    p.d["invite_block"] = json!(v);
                    p.mark_dirty();
                    v
                };
                self.send_bundle(
                    vec![(
                        "InvitationBlockModule".to_string(),
                        json!({"_": "InvitationBlockModule", "active": active}),
                    )],
                    "group invitation block",
                )
                .await
            }
            "RankRewardRequest" => {
                let f = d.msg.to_json(true);
                match self.game.rankings.reward(&f, lo_core::pytime::now()) {
                    Some(msgs) => self.send_bundle(msgs, "ranking rewards").await,
                    None => {
                        self.game.log("   unanswered: RankRewardRequest");
                        Ok(())
                    }
                }
            }
            "EvoucherHistoryListRequest" => {
                // no code decoding locally: the history is empty
                self.send_bundle(
                    vec![(
                        "EvoucherHistoryListCommand".to_string(),
                        json!({"list": []}),
                    )],
                    "voucher history",
                )
                .await
            }
            "QuestPrivilegeRequest" => {
                // the quest window's privilege check, quietly (no log line in the fork)
                let qid = d.msg.int("questId").unwrap_or(0);
                self.send_quiet(vec![(
                    "QuestPrivilegeCommand".to_string(),
                    json!({"questId": qid}),
                )])
            }
            "QuestInfoRequest" => {
                // the quest window's definition, quietly (no log line in the fork)
                let msgs = {
                    let game = self.game.clone();
                    let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let qid = d.msg.int("questId").unwrap_or(0);
                    let now = lo_core::pytime::now();
                    let ctx = quest::QuestCtx {
                        data: &game.quests,
                        links: &game.links,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                    };
                    quest::Quests::info(&ctx, &p, qid)
                };
                self.send_quiet(msgs)
            }
            "QuestSettingsRequest" | "QuestListRequest" => {
                // the quest window's filter is written, then the list goes quietly (no log line in the fork)
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    if name == "QuestSettingsRequest" {
                        let f = d.msg.to_json(true);
                        settings_requests::apply(&mut p, name, &f);
                    }
                    let now = lo_core::pytime::now();
                    let ctx = quest::QuestCtx {
                        data: &game.quests,
                        links: &game.links,
                        cal: &game.cal,
                        settings: &game.settings,
                        now,
                    };
                    vec![self.quest.list_cmd(&ctx, &mut p)]
                };
                self.send_quiet(msgs)
            }
            "GameplaySettingsRequest"
            | "AudioSettingsRequest"
            | "QualitySettingsRequest"
            | "WindowSettingsRequest" => {
                // the settings window's Save: written to the profile, no reply (Display also has an achievement and the bars)
                let f = d.msg.to_json(true);
                {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    settings_requests::apply(&mut p, name, &f);
                }
                self.game.log(&format!("   profile written: {name}"));
                Ok(())
            }
            "CommandCenterGetDontShowRequest" => {
                // the recorded reply, filtered like `no_popups`: the Command Center module always says inspected
                let f = d.msg.to_json(true);
                let mut msgs = self
                    .game
                    .templates
                    .response("CommandCenterGetDontShowRequest", &f)
                    .unwrap_or_default();
                if let Some(i) = msgs
                    .iter_mut()
                    .position(|(n, _)| n == "CommandCenterDontShowInfoCommand")
                {
                    msgs[i].1["inspected"] = json!(true);
                }
                self.send_bundle(msgs, "recorded reply: CommandCenterGetDontShowRequest")
                    .await
            }
            // `SILENT`: the fork answers nothing and does not mark them unanswered
            // hidden achievements; it has no reply
            "EggTriggerRequest" => {
                const EGGS: [&str; 4] = [
                    "MINIMAP_PING",
                    "GOING_ROUND_THE_MAP",
                    "GALAXY_GATE_FIREWORK",
                    "RAINBOW_LASER",
                ];
                let egg = d.msg.int("eggTriggerType");
                if let Some(e) = egg.and_then(|i| EGGS.get(usize::try_from(i).ok()?)) {
                    self.game.lock().ach("egg", json!({"type": e}));
                }
                Ok(())
            }
            "TrackVariableRequest"
            | "PerformanceTrackingSendInfoRequest"
            | "ProActionBarOpenStateChangeRequest"
            | "QuestGiverWindowClosedRequest"
            | "CommandCenterUpdateDontShowRequest" => Ok(()),
            "CommandCenterNewsClickedRequest" => {
                // the news' click counter (`news_read`)
                if let Some(id) = d.msg.str("newsId") {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    if !p.d["news_read"].is_object() {
                        p.d["news_read"] = json!({});
                    }
                    let n = p.d["news_read"][id].as_i64().unwrap_or(0) + 1;
                    p.d["news_read"][id] = json!(n);
                    p.mark_dirty();
                }
                Ok(())
            }
            "CommandCenterNewsInfoRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let items = d.msg.list("newsInfo").unwrap_or(&[]);
                    let ids: Vec<Value> = items
                        .iter()
                        .filter_map(|x| {
                            let j = x.to_json();
                            let id = j["newsId"].as_str()?.to_string();
                            let c = p.d["news_read"].get(&id).and_then(Value::as_i64)?;
                            Some(json!({
                                "_": "CommandCenterNewsModule", "eventId": j.get("eventId").cloned().unwrap_or(json!(0)),
                                "newsId": id, "clickCount": c,
                            }))
                        })
                        .collect();
                    vec![("CommandCenterInfoCommand".to_string(), json!({"ids": ids}))]
                };
                let n = d
                    .msg
                    .list("newsInfo")
                    .map_or(0, <[lo_protocol::Value]>::len);
                self.send_bundle(msgs, &format!("Command Center: {n} news"))
                    .await
            }
            "LogbookDataListRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    vec![ranks::logbook(&p, &f)]
                };
                self.send_bundle(msgs, "seyir defteri").await
            }
            "BalanceInfoListRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    vec![ranks::balance(&p, &f)]
                };
                self.send_bundle(msgs, "account history").await
            }
            "AuctionQuickBuyRequest" => {
                // the lot at once with uridium
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    let now = lo_core::pytime::now();
                    let menu = self.menu.status_cache.clone();
                    let mut msgs = self.auction_settle(&game, &mut p, now, false);
                    msgs.extend(game.auction.quick(
                        &game.shop,
                        &game.items,
                        &game.settings,
                        &game.ship_modules,
                        &game.skill_tree,
                        Some(&game.cal),
                        &mut p,
                        &mut self.rng,
                        &menu,
                        &f,
                        now,
                        &log,
                    ));
                    msgs
                };
                self.send_bundle(msgs, "sosyal: AuctionQuickBuyRequest")
                    .await
            }
            "AuctionBidRequest" => {
                // a bid on a lot (virtual rivals are off by default)
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    let now = lo_core::pytime::now();
                    let mut msgs = self.auction_settle(&game, &mut p, now, false);
                    msgs.extend(game.auction.bid(
                        &game.shop,
                        &game.items,
                        &game.settings,
                        &mut p,
                        &f,
                        now,
                        &log,
                    ));
                    msgs
                };
                self.send_bundle(msgs, "sosyal: AuctionBidRequest").await
            }
            "AuctionListRequest" => {
                // the auction window's lots and periods
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let now = lo_core::pytime::now();
                    let mut msgs = self.auction_settle(&game, &mut p, now, false);
                    msgs.extend(game.auction.list_cmd(
                        &game.shop,
                        &game.items,
                        &game.settings,
                        &p,
                        now,
                    ));
                    msgs
                };
                self.send_bundle(msgs, "sosyal: AuctionListRequest").await
            }
            "GetNamFIagRequest" => {
                // the auction's "confirmation messages" switch
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let now = lo_core::pytime::now();
                    let mut msgs = self.auction_settle(&game, &mut p, now, false);
                    let open = p.d["auction"]
                        .get("confirm_mail")
                        .is_some_and(lo_core::settings::truthy);
                    msgs.push(("GetNamFlagCommand".to_string(), json!({"open": open})));
                    msgs
                };
                self.send_bundle(msgs, "sosyal: GetNamFIagRequest").await
            }
            "UpdateNamFIagRequest" => {
                let open = d.msg.bool("open").unwrap_or(false);
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let now = lo_core::pytime::now();
                    let mut msgs = self.auction_settle(&game, &mut p, now, false);
                    if !p.d["auction"].is_object() {
                        p.d["auction"] = json!({});
                    }
                    p.d["auction"]["confirm_mail"] = json!(open);
                    p.mark_dirty();
                    msgs.push((
                        "UpdateNamFIagCommand".to_string(),
                        json!({"open": open, "success": true}),
                    ));
                    msgs
                };
                self.send_bundle(msgs, "sosyal: UpdateNamFIagRequest").await
            }
            "AuctionTestRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let now = lo_core::pytime::now();
                    let mut msgs = self.auction_settle(&game, &mut p, now, false);
                    msgs.push(("AuctionTestCommand".to_string(), json!({"args": []})));
                    msgs
                };
                self.send_bundle(msgs, "sosyal: AuctionTestRequest").await
            }
            "HangarShipActivateShipRequest" => {
                // switching ships in the hangar at the station (the reload that follows is not ported)
                let sid = d.msg.int("shipId").unwrap_or(0).to_string();
                let (msgs, reload) = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let in_station = self.at_station(&p);
                    let (mut msgs, reload) = game.shop.activate(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        &game.links,
                        &mut p,
                        &mut self.rng,
                        &sid,
                        in_station,
                        true,
                        lo_core::pytime::now(),
                        &|s| game.log(s),
                    );
                    if reload {
                        msgs.extend(self.after_fitting(&mut p, false));
                    }
                    (msgs, reload)
                };
                self.send_bundle(msgs, "hangar: activate ship").await?;
                if reload {
                    self.game.log(
                        "   LibreOrbit: ship reload after the switch not ported yet (ShipInitializationCommand)",
                    );
                }
                Ok(())
            }
            "AchievementListRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    game.achievement.request(&f, &mut p, &game.items, now, &log)
                };
                self.send_bundle(msgs, "achievements").await
            }
            "SkillTreeListRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    vec![game.skill_tree.list_cmd(&mut p)]
                };
                self.send_bundle(msgs, "skill tree").await
            }
            "ConvertResearchPointsRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let log = |s: &str| game.log(s);
                    vec![game.skill_tree.convert(&mut p, &log)]
                };
                self.send_bundle(msgs, "skill tree: pilot points").await
            }
            "UpLevelSkillTreeRequest" => {
                let msg = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let f = d.msg.to_json(true);
                    let log = |s: &str| game.log(s);
                    game.skill_tree.up_level(&game.shop, &mut p, &f, &log)
                };
                match msg {
                    Some(m) => self.send_bundle(vec![m], "skill tree: level").await,
                    None => {
                        self.game.log(
                            "   LibreOrbit: skill level-up not ported yet (Skylab Seprom), no reply",
                        );
                        Ok(())
                    }
                }
            }
            "ResetSkillTreeRequest" => {
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let now = lo_core::pytime::now();
                    let log = |s: &str| game.log(s);
                    game.skill_tree.reset(
                        &game.shop,
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        &mut p,
                        &mut self.rng,
                        now,
                        &log,
                    )
                };
                self.send_bundle(msgs, "skill tree: reset").await
            }
            "UridiumBankClaimRequest" => {
                // the accumulation bought with credits (the bank empties)
                let msgs = {
                    let game = self.game.clone();
                    let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let log = |s: &str| game.log(s);
                    let uridium = |p: &Profile| p.d["pilot"].get("uridium").and_then(Value::as_f64);
                    let before = uridium(&p);
                    let msgs = game.bank.claim(&game.shop, &game.items, &mut p, &log);
                    // the bank bought: a payment too
                    p.uridium_spent |= uridium(&p) > before;
                    msgs
                };
                self.send_bundle(msgs, "Uridium Bank").await
            }
            "HintWindowClosedRequest" => {
                // the real server does not reply; a closed hint must not open again (hints_closed)
                let c = d.msg.module("closedWindow").and_then(|m| m.int("content"));
                let archive = d.msg.bool("wasOpenedFromArchive").unwrap_or(false);
                if let Some(c) = c.filter(|_| !archive) {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let lst = p.d["hints_closed"].as_array_mut();
                    let lst = match lst {
                        Some(a) => a,
                        None => {
                            p.d["hints_closed"] = json!([]);
                            p.d["hints_closed"]
                                .as_array_mut()
                                .unwrap_or_else(|| unreachable!())
                        }
                    };
                    if !lst.iter().any(|v| v.as_i64() == Some(c)) {
                        lst.push(json!(c));
                        p.mark_dirty();
                    }
                }
                Ok(())
            }
            "RerollWindowSettingsRequest" => {
                // the Recycle window's "don't show again" choice (`RerollWindowSettingsRequest`)
                let v = d
                    .msg
                    .get("rerollWindowSettingsModule")
                    .map(|v| v.to_json())
                    .unwrap_or(Value::Null);
                let v = if truthy(&v) { v } else { json!({}) };
                {
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    p.d["reroll_settings"] = v;
                    p.mark_dirty();
                }
                Ok(())
            }
            "LegacyModule" => {
                // the old text protocol (`legacy_protocol.parse`): only the config switch is answered for now
                let text = d.msg.str("message").unwrap_or("");
                let parts: Vec<&str> = text.split('|').collect();
                let key = if parts.first() == Some(&"S") && parts.len() > 1 {
                    format!("{}|{}", parts[0], parts[1])
                } else {
                    parts.first().copied().unwrap_or("").to_string()
                };
                if key == "AEQ" && parts.len() > 1 {
                    // Settings > Gameplay "Auto-equip new items" (the client's AutoEquip patch)
                    let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    p.d["auto_equip"] = json!(parts[1] == "1");
                    p.mark_dirty();
                } else if key == "LF" {
                    // sent at every login; the real server does not reply either
                } else if key == "JCPU" {
                    // advanced jump (AJP-01): the map list and the coupons left; without AJP no reply either
                    let msgs = {
                        let game = self.game.clone();
                        let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        if combat_items::has_ajp(&game.items, &mut p)
                            && parts.get(1) == Some(&"GET")
                        {
                            Some(vec![
                                combat_items::jcpu_list(
                                    &game.items,
                                    &game.links,
                                    &game.settings,
                                    &p,
                                ),
                                {
                                    let (n, f) = combat_items::vouchers_msg(&game.items, &p);
                                    (n.to_string(), f)
                                },
                            ])
                        } else {
                            None
                        }
                    };
                    if let Some(msgs) = msgs {
                        self.send_bundle(msgs, "advanced jump list").await?;
                    } else {
                        self.jcpu(&parts).await;
                    }
                } else if key == "i" && parts.len() > 1 {
                    // the client asks about an entity it does not know; the map answers when it is in view
                    if let (Some(link), Ok(id)) = (self.map.as_ref(), parts[1].parse::<i64>()) {
                        let _ = link
                            .handle
                            .send(lo_world::MapCmd::ShowAlien {
                                player: link.player,
                                id: lo_core::EntityId(id.max(0) as u64),
                            })
                            .await;
                    }
                } else if key == "S|CFG" && parts.len() > 2 {
                    let Some(n) = parts[2].parse::<i64>().ok() else {
                        return Ok(());
                    };
                    let msgs = {
                        let game = self.game.clone();
                        let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                        let now = lo_core::pytime::now();
                        let log = |s: &str| game.log(s);
                        let mut msgs = game.shop.switch_config(
                            &game.items,
                            &game.ship_modules,
                            &game.skill_tree,
                            &game.settings,
                            Some(&game.cal),
                            &mut p,
                            &mut self.rng,
                            n,
                            now,
                            &mut self.last_config,
                            &log,
                        );
                        if !msgs.is_empty() {
                            msgs.extend(self.after_fitting(&mut p, true));
                        }
                        msgs
                    };
                    if !msgs.is_empty() {
                        self.send_bundle(msgs, "config switch").await?;
                    }
                } else if key == "XCP" {
                    // the palladium window of 5-2
                    if let Some(n) = parts.get(1).and_then(|n| n.parse::<i64>().ok()) {
                        self.trade_palladium(n).await;
                    }
                } else if !matches!(key.as_str(), "AEQ" | "LF" | "JCPU" | "i") {
                    self.game.log(&format!("   unanswered: LegacyModule {key}"));
                }
                Ok(())
            }
            _ => {
                if !UNLOGGED.contains(&name) {
                    self.game.log("   LibreOrbit: not ported yet, no reply");
                }
                Ok(())
            }
        }
    }

    /// The ship's position on the map, with the movement interpolated at the current time (`world.hero_pos`).
    async fn map_pos(&self) -> Option<lo_world::Pos> {
        let link = self.map.as_ref()?;
        let (reply, rx) = tokio::sync::oneshot::channel();
        if !link
            .handle
            .send(lo_world::MapCmd::PositionOf {
                player: link.player,
                reply,
            })
            .await
        {
            return None;
        }
        rx.await.ok().flatten()
    }

    /// Asks the map a question and waits for its answer; `None` when the session is not on a map.
    async fn map_ask<T>(
        &self,
        make: impl FnOnce(tokio::sync::oneshot::Sender<T>) -> lo_world::MapCmd,
    ) -> Option<T> {
        let link = self.map.as_ref()?;
        let (reply, rx) = tokio::sync::oneshot::channel();
        if !link.handle.send(make(reply)).await {
            return None;
        }
        rx.await.ok()
    }

    /// At the map's station or in a safe zone, from the profile's position (`world.py`'s station check); with no
    /// map loaded the player counts as docked.
    fn at_station(&self, p: &Profile) -> bool {
        if self.map.is_none() {
            return true;
        }
        let x = p.d["position"]["x"].as_f64().unwrap_or(0.0);
        let y = p.d["position"]["y"].as_f64().unwrap_or(0.0);
        let fac = p.d["pilot"].get("factionId").and_then(Value::as_i64);
        let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
        let station = self.game.templates.station(&self.game.links, map_id, fac);
        lo_game::world::in_station(
            station.as_ref(),
            fac,
            map_id,
            &self.game.layout,
            &self.game.settings,
            x,
            y,
        )
    }

    /// `docked`: can the equipment change now — at a station or with no map loaded (`shop.docked`).
    fn docked(&self) -> bool {
        let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
        self.at_station(&p)
    }

    /// Portal jump (`game.change_map`): leaves the old map, `JumpToServerCommand`, then the new map's entry.
    async fn change_map(&mut self, dest: i64, x: f64, y: f64, at_portal: bool, now: f64) {
        let game = self.game.clone();
        self.map_ready
            .store(false, std::sync::atomic::Ordering::SeqCst);
        *self.attack.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *game.map.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if let Some(player) = self.map.as_ref().map(|l| l.player) {
            let leave = |left| lo_world::MapCmd::Leave {
                player,
                left: Some(left),
            };
            let left = self.map_ask(leave).await.unwrap_or_default();
            let msgs = left.into_iter().map(|p| (p.class.to_string(), p.data));
            let _ = self.write(game.encode_msgs(msgs.collect()));
            self.map = None;
        }
        let (old, fac) = {
            let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            (
                p.d["position"]["mapId"].as_i64().unwrap_or(0),
                p.d["pilot"].get("factionId").and_then(Value::as_i64),
            )
        };
        {
            let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            p.d["position"]["mapId"] = json!(dest);
            p.d["position"]["x"] = json!(x as i64);
            p.d["position"]["y"] = json!(y as i64);
            // `change_map`: the entry beacon announces a landing next to the return portal (`at_portal`).
            if at_portal {
                p.d["position"]["at_portal"] = json!(true);
            } else if let Some(pos) = p.d["position"].as_object_mut() {
                pos.shift_remove("at_portal");
            }
            p.mark_dirty();
        }
        game.save_profile();
        // `change_map`: the old map's station and turret objects leave with `JumpToServerCommand`.
        let mut leaving = game.templates.asset_removes(&game.links, old, fac);
        leaving.push(("JumpToServerCommand".to_string(), json!({})));
        let _ = self.write(game.encode_msgs(leaving));
        self.map_pending = true;
        // game.py: `change_map` does not build the new map's world; the client's `ReadyRequest` does
        // (`start_world`), after the entry bundle. game.py: login_batch('entry', first=False), without the popups.
        {
            let seed = game
                .templates
                .entry
                .get("seed")
                .cloned()
                .unwrap_or(Value::Null);
            let w = game.world(&seed, now);
            let mut menu = std::mem::take(&mut self.menu);
            let msgs = {
                let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                bundles::login_batch(&w, &mut p, &mut menu, "entry", false)
            };
            self.menu = menu;
            // game.py: `with_quests(login_batch('entry', first=False))`: the systems' values in place of the
            // recorded ones (quest list, chat address, unread mail, passes, events).
            let msgs = {
                let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                let log = |s: &str| game.log(s);
                let rng = &mut self.rng;
                let menu = &mut self.menu.status_cache;
                let quest = &mut self.quest;
                let mut grant = |p: &mut Profile, loot: &str, n: i64| {
                    game.shop
                        .reward(
                            &game.items,
                            &game.ship_modules,
                            &game.skill_tree,
                            &game.settings,
                            Some(&game.cal),
                            p,
                            rng,
                            menu,
                            loot,
                            n,
                            1,
                            now,
                            &log,
                        )
                        .unwrap_or_default()
                };
                let msgs = bundles::with_systems(&w, &mut p, quest, msgs, &mut grant, &log);
                game.spaceball.replace_login(msgs, &game.cal, &mut p, now)
            };
            let count = msgs.len();
            let bytes = game.encode_msgs(msgs);
            game.log(&format!(
                "-> map change: {} -> {}, login bundle ({} messages, {} bytes)",
                game.links.name(old),
                game.links.name(dest),
                count,
                bytes.len()
            ));
            let _ = self.write(bytes);
        }
        // `change_map`: `at_portal` only feeds the entry beacon; it is not part of the saved profile.
        {
            let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pos) = p.d["position"].as_object_mut() {
                pos.shift_remove("at_portal");
            }
            p.mark_dirty();
        }
    }

    /// `world.check_gates`: on entering or leaving a portal or a safe zone, and when the equipment-ready state
    /// changes, the beacon goes out with the portal's availability and the equipment notice.
    async fn check_gates(&mut self, now: f64) {
        // `world.step`: no gate check while the jump countdown runs, and no world before the client's
        // `ReadyRequest` starts it (OpenOrbit builds the new map's World only then).
        if self.jump.is_some() || self.map_pending || self.map.is_none() {
            return;
        }
        let Some(pos) = self.map_pos().await else {
            return;
        };
        self.ach_tick(pos, now).await;
        let (gid, peace, inside, here, station, old_gate, new_gate, last_combat) = {
            let Some(gc) = self.gate_ctx.as_ref() else {
                return;
            };
            let near = gc.near_gate(pos.x, pos.y);
            let gid = near.and_then(|g| g["gateId"].as_i64());
            let peace = gc.near_gate_peace(pos.x, pos.y, now)
                || gc.near_giver_peace(pos.x, pos.y)
                || gc.in_safe(pos.x, pos.y);
            let inside = gc.station_at(pos.x, pos.y).is_some();
            let station = gc.beacon_station(pos.x, pos.y);
            let old_gate = self.near_gate.and_then(|id| {
                gc.gates
                    .iter()
                    .find(|g| g["gateId"].as_i64() == Some(id))
                    .cloned()
            });
            let new_gate = near.cloned();
            (
                gid,
                peace,
                inside,
                gc.in_station_here(pos.x, pos.y, now),
                station,
                old_gate,
                new_gate,
                *self.combat_at.lock().unwrap_or_else(|e| e.into_inner()),
            )
        };
        let (dead, jumping, attacking, out_of_combat) = {
            let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            (
                p.d["ship"]
                    .get("hitPoints")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0)
                    <= 0.0,
                self.jump.is_some(),
                self.attack
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_some(),
                self.game
                    .items
                    .e
                    .get("out_of_combat_sec")
                    .and_then(Value::as_f64)
                    .unwrap_or(5.0),
            )
        };
        // Radiation outside the map boundary (`world.radiation_tick`).
        let (w, h) = self.map_size;
        let outside = !(0.0 <= pos.x && pos.x <= w as f64 && 0.0 <= pos.y && pos.y <= h as f64)
            || self.mode_visit.as_ref().is_some_and(|v| !v.safe(pos));
        let mut radiation_warning = false;
        if dead {
            self.radiation_since = None;
        } else if outside {
            if self.radiation_since.is_none() {
                self.radiation_since = Some(now);
                self.next_radiation = now + 1.0;
                radiation_warning = true;
                self.game.log(&format!(
                    "   radiation zone ({},{})",
                    pos.x as i64, pos.y as i64
                ));
            } else if now >= self.next_radiation {
                self.next_radiation += 1.0;
                let elapsed = now - self.radiation_since.unwrap_or(now);
                let mult = self.game.settings.multiplier("radiation", None);
                let hit_max = {
                    let p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    p.d["ship"]
                        .get("hitMax")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0) as i64
                };
                let dmg = self.game.radiation.damage(hit_max, elapsed, mult);
                if dmg > 0
                    && let Some(link) = self.map.as_ref()
                {
                    let _ = link.handle.try_send(lo_world::MapCmd::Radiation {
                        player: link.player,
                        amount: dmg,
                    });
                }
            }
        } else if self.radiation_since.take().is_some() {
            self.game.log("   left the radiation zone");
        }
        let radiation = self.radiation_since.is_some();
        let void = !dead && !jumping && (attacking || now < self.attack_until);
        let ready = !dead && !jumping && now - last_combat >= out_of_combat && here;
        self.send_stance(pos, now, void, dead || jumping);
        if gid == self.near_gate
            && peace == self.gate_peace
            && self.station_inside == Some(inside)
            && void == self.peace_void
            && self.equip_ready == Some(ready)
            && radiation == self.beacon_radiation
            && !radiation_warning
            && !std::mem::take(&mut self.hull.beacon)
        {
            return;
        }
        self.hull.beacon = false;
        let was = self.equip_ready;
        let seed = self
            .game
            .templates
            .entry
            .get("seed")
            .cloned()
            .unwrap_or(Value::Null);
        let msgs = {
            let mut p = self.game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let beacon = self.game.markers.beacon(
                &mut p,
                &seed,
                lo_game::login_markers::BeaconState {
                    station,
                    near_gate: gid.is_some(),
                    pos: Some((pos.x, pos.y)),
                    repairing: self.hull.repairing,
                    gate_peace: peace,
                    radiation,
                    void,
                },
            );
            let mut msgs: Vec<Msg> = vec![("BeaconCommand".to_string(), Value::Object(beacon))];
            if radiation_warning {
                msgs.push((
                    "MessageCommand".to_string(),
                    json!({
                        "displayTarget": 2,
                        "displayStyle": 0,
                        "messageModule": {
                            "_": "WildcardMessageModule",
                            "message": {
                                "_": "MessageKeyListWildcardModule",
                                "wildCardReplacements": [],
                                "baseKey": "msg_radiation_warning",
                                "baseKeyType": {"_": "ReplacementTypeModule", "typeValue": 5},
                                "textStyle": 0,
                            },
                        },
                    }),
                ));
            }
            if was != Some(ready) {
                msgs.push(("EquipReadyCommand".to_string(), json!({"ready": ready})));
                let (n, m) = self.game.items.legacy(&format!(
                    "0|n|MSG|3|2|{}|",
                    if ready {
                        "msg_equip_ready"
                    } else {
                        "msg_equip_not_ready"
                    }
                ));
                msgs.push((n.to_string(), m));
            }
            if gid != self.near_gate {
                for (gate, near) in [(&old_gate, false), (&new_gate, true)] {
                    if let Some(Value::Object(fields)) = gate {
                        let (n, m) = self.game.links.gate_available(fields, near);
                        msgs.push((n.to_string(), m));
                    }
                }
                if new_gate.is_some() {
                    let log = |s: &str| self.game.log(s);
                    msgs.extend(lo_game::tips::show(
                        &self.game.settings,
                        &mut p,
                        lo_game::tips::JUMP_GATES,
                        &log,
                    ));
                }
            }
            msgs
        };
        self.near_gate = gid;
        self.gate_peace = peace;
        self.station_inside = Some(inside);
        self.peace_void = void;
        self.equip_ready = Some(ready);
        self.beacon_radiation = radiation;
        let _ = self.write(self.game.encode_msgs(msgs));
    }

    /// The event systems' attach messages (`extra.attach`): Infiltration's score, Capture the Beacon's zones,
    /// score and beacons at rest. The recorded 1-1 tail already carries them, so it is only used on other maps.
    fn world_attach_msgs(&mut self, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let map_id = {
            let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            p.d["position"]["mapId"].as_i64().unwrap_or(0)
        };
        let mut msgs = Vec::new();
        let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
        {
            let inf = self.infiltration.lock().unwrap_or_else(|e| e.into_inner());
            if lo_game::infiltration::Infiltration::active(&game.cal, now) {
                if inf.has_round() {
                    msgs.push(inf.status_cmd(now));
                }
                msgs.push(inf.score_cmd(&game.cal, &mut p, now));
            }
        }
        let company = p.d["pilot"]
            .get("factionId")
            .and_then(Value::as_i64)
            .unwrap_or(1);
        if map_id == game.spaceball.map() && game.spaceball.active(&game.cal, now) {
            game.spaceball.roll_day(&mut p, company, now);
            msgs.push(game.spaceball.init_cmd(&mut p, 0, 0));
        }
        let active = game.ctb.active(&game.cal, now);
        msgs.extend(
            self.ctb
                .attach(&game.ctb, active, &mut p, &mut self.rng, map_id, now),
        );
        msgs
    }

    /// `capture_beacon.CaptureBeacon.tick`: the clicked beacon taken on arrival, the delivery in the zone, the
    /// hourly simulated deliveries and a carrier's death.
    async fn ctb_tick(&mut self, now: f64) {
        if self.map_pending || self.map.is_none() {
            return;
        }
        let Some(pos) = self.map_pos().await else {
            return;
        };
        let game = self.game.clone();
        let map_id = {
            let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            p.d["position"]["mapId"].as_i64().unwrap_or(0)
        };
        let harvest = game.combat.harvest_distance;
        let msgs = {
            let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let dead = p.d["ship"]
                .get("hitPoints")
                .and_then(Value::as_f64)
                .unwrap_or(1.0)
                <= 0.0;
            let jumping = self.jump.is_some();
            let active = game.ctb.active(&game.cal, now);
            let mut msgs = Vec::new();
            if dead && self.ctb.carrying.is_some() {
                msgs.extend(self.ctb.hero_killed(&mut p));
            }
            msgs.extend(self.ctb.tick(
                &game.ctb,
                active,
                &mut p,
                &mut self.rng,
                map_id,
                pos.x,
                pos.y,
                now,
                harvest,
                dead,
                jumping,
            ));
            msgs
        };
        if !msgs.is_empty() {
            let _ = self.write(self.game.encode_msgs(msgs));
        }
    }

    /// `spaceball.tick`: the ball appears one second after the world starts, heads for the company that dealt the
    /// most damage in the last ten seconds, scores in its goal and drops the prize boxes there.
    async fn spaceball_tick(&mut self, now: f64) {
        if self.map_pending || self.map.is_none() {
            return;
        }
        let game = self.game.clone();
        let map_id = {
            let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            p.d["position"]["mapId"].as_i64().unwrap_or(0)
        };
        let active = game.spaceball.active(&game.cal, now);
        let on_map = map_id == game.spaceball.map();
        if !on_map || !active {
            let ball = *self.ball_id.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(id) = ball {
                if let Some(link) = &self.map {
                    let _ = link.handle.try_send(lo_world::MapCmd::RemoveAlien {
                        id: lo_core::EntityId(id),
                    });
                }
                *self.ball_id.lock().unwrap_or_else(|e| e.into_inner()) = None;
                self.spaceball.owner = 0;
                self.spaceball.speed = 0;
                self.spaceball.hits.clear();
                let _ = self.write(self.game.encode_msgs(vec![(
                    "SpaceBallUpdateSpeedCommand".to_string(),
                    json!({"factionId": 0, "speed": 0}),
                )]));
            }
            return;
        }
        let ball = *self.ball_id.lock().unwrap_or_else(|e| e.into_inner());
        let Some(ball) = ball else {
            if now < self.ball_next {
                return;
            }
            let id = 150_400_001u64;
            let model = game.spaceball.model(now);
            let Some(kind) = game.ball_kind(id as i64, &model) else {
                return;
            };
            let (w, h) = game.links.map_size(map_id);
            let (sx, sy) = game.spaceball.start(w, h);
            if let Some(link) = &self.map {
                let _ = link.handle.try_send(lo_world::MapCmd::AddAlien {
                    id: lo_core::EntityId(id),
                    kind,
                    pos: lo_world::Pos::new(sx, sy),
                });
            }
            *self.ball_id.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
            game.log(&format!(
                "   Spaceball: the ball on {}",
                game.links.name(map_id)
            ));
            self.ball_next = now + 1.0;
            self.spaceball = lo_game::spaceball::Spaceball::new();
            return;
        };
        {
            let mut hits = self.ball_hits.lock().unwrap_or_else(|e| e.into_inner());
            while let Some((t, c, d)) = hits.pop_front() {
                self.spaceball.hit(c, d, t);
            }
        }
        let (owner, speed) = self.spaceball.lead(now, game.spaceball.window_sec());
        let mut msgs = Vec::new();
        if (owner, speed) != (self.spaceball.owner, self.spaceball.speed) {
            self.spaceball.owner = owner;
            self.spaceball.speed = speed;
            msgs.push((
                "SpaceBallUpdateSpeedCommand".to_string(),
                json!({"factionId": owner, "speed": speed}),
            ));
        }
        let pos = self
            .map_ask(|reply| lo_world::MapCmd::AlienPos {
                id: lo_core::EntityId(ball),
                reply,
            })
            .await
            .flatten();
        if let Some(pos) = pos {
            if owner != 0 {
                if let Some(&(gx, gy, gid)) = self.ball_goals.get(&owner) {
                    if (pos.x - gx).hypot(pos.y - gy) <= game.spaceball.goal_radius() {
                        msgs.extend(self.spaceball_goal(&game, owner, gx, gy, gid, now));
                    } else {
                        let speed_value = game
                            .spaceball
                            .speeds()
                            .get(speed.max(1) as usize - 1)
                            .copied()
                            .unwrap_or(80.0);
                        if let Some(link) = &self.map {
                            let _ = link.handle.try_send(lo_world::MapCmd::MoveAlien {
                                id: lo_core::EntityId(ball),
                                to: lo_world::Pos::new(gx, gy),
                                speed: speed_value,
                            });
                        }
                    }
                }
            } else if let Some(link) = &self.map {
                let _ = link.handle.try_send(lo_world::MapCmd::StopAlien {
                    id: lo_core::EntityId(ball),
                });
            }
        }
        if !msgs.is_empty() {
            let _ = self.write(self.game.encode_msgs(msgs));
        }
    }

    /// `spaceball.goal`: the score, the announcement, the ball back to the middle and the prize boxes.
    fn spaceball_goal(
        &mut self,
        game: &Arc<Player>,
        owner: i64,
        gx: f64,
        gy: f64,
        gid: i64,
        now: f64,
    ) -> Vec<Msg> {
        let (w, h) = game.links.map_size(game.spaceball.map());
        let (cx, cy) = game.spaceball.start(w, h);
        let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
        let company = p.d["pilot"]
            .get("factionId")
            .and_then(Value::as_i64)
            .unwrap_or(1);
        game.spaceball.roll_day(&mut p, company, now);
        game.spaceball.score(&mut p, owner);
        let mut msgs = vec![game.spaceball.score_cmd(&mut p, owner, gid)];
        msgs.push((
            "SpaceBallUpdateSpeedCommand".to_string(),
            json!({"factionId": 0, "speed": 0}),
        ));
        if let Some(link) = &self.map {
            if let Some(ball) = *self.ball_id.lock().unwrap_or_else(|e| e.into_inner()) {
                let _ = link.handle.try_send(lo_world::MapCmd::TeleportAlien {
                    id: lo_core::EntityId(ball),
                    pos: lo_world::Pos::new(cx, cy),
                });
            }
        }
        msgs.push(game.spaceball.scored_msg(&game.items, owner));
        // One cargo box per prize around the goal (`goal`); the session grants its contents on collection.
        let prizes = game.spaceball.prizes();
        let life = now + game.spaceball.box_life_sec();
        self.spaceball.seq += 1;
        for (i, (loot, amount)) in prizes.iter().enumerate() {
            let a = 2.0 * std::f64::consts::PI * i as f64 / prizes.len() as f64;
            let hash = format!("SB-{}-{i}", self.spaceball.seq);
            if let Some(link) = &self.map {
                let _ = link.handle.try_send(lo_world::MapCmd::AddBox {
                    hash: hash.clone(),
                    tip: game.spaceball.box_type().to_string(),
                    pos: lo_world::Pos::new(gx + a.cos() * 250.0, gy + a.sin() * 250.0),
                    end_time: Some(life),
                });
            }
            self.spaceball
                .boxes
                .insert(hash, vec![(loot.clone(), *amount)]);
        }
        self.spaceball.hits.clear();
        self.spaceball.owner = 0;
        self.spaceball.speed = 0;
        game.log(&format!(
            "   Spaceball: {} scored",
            lo_game::spaceball::NAMES
                .iter()
                .find(|(c, _)| *c == owner)
                .map(|(_, n)| *n)
                .unwrap_or("")
        ));
        msgs
    }

    /// `world.check_assets` at the ship's position: the station objects and the quest giver.
    async fn assets_msgs(&mut self) -> Vec<Msg> {
        let Some(pos) = self.map_pos().await else {
            return Vec::new();
        };
        let game = self.game.clone();
        let Some(assets) = self.station_assets.as_mut() else {
            return Vec::new();
        };
        let now = lo_core::pytime::now();
        let mut msgs = {
            let mut p = game.lock();
            let vouchers = p.d["gates"]["voucher"].as_i64().unwrap_or(0);
            let giver = assets.near_giver();
            let mut msgs = assets.check(pos.x, pos.y, vouchers);
            // the missions on offer come with their giver
            if assets.near_giver().is_some() && assets.near_giver() != giver {
                let ctx = quest::QuestCtx {
                    data: &game.quests,
                    links: &game.links,
                    cal: &game.cal,
                    settings: &game.settings,
                    now,
                };
                msgs.insert(1, self.quest.list_cmd(&ctx, &mut p));
            }
            msgs
        };
        for kind in std::mem::take(&mut assets.arrived) {
            let kw = serde_json::Map::from_iter([("type".to_string(), json!(kind))]);
            msgs.extend(self.progress(vec![("asset".to_string(), kw)], now));
        }
        msgs
    }

    async fn assets_tick(&mut self) {
        let msgs = self.assets_msgs().await;
        if !msgs.is_empty() {
            let _ = self.write(self.game.encode_msgs(msgs));
        }
    }

    /// Builds the map's world, joins its task and sends the entry packets (`game.py`'s login batch entry).
    /// `defer_stats`: hold the ship's recalculated values until the ready notices are sent (OpenOrbit sends them on
    /// the world's first tick, after `check_gates`); the ready handler sends them with the step's messages.
    fn enter_map(
        &mut self,
        game: &Arc<Player>,
        map_id: i64,
        pos: (f64, f64),
        now: f64,
        defer_stats: bool,
    ) {
        let (fac, speed) = {
            let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            (
                p.d["pilot"].get("factionId").and_then(Value::as_i64),
                p.d["ship"]
                    .get("speed")
                    .and_then(Value::as_f64)
                    .unwrap_or(300.0),
            )
        };
        // `world.check_gates`: a new World on every map change, so the portal and station state starts over.
        let station = game.templates.station(&game.links, map_id, fac);
        let mut world_gates =
            lo_game::gate_check::WorldGates::from_template(&game.links, map_id, fac);
        let extras = {
            let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let log = |s: &str| game.log(s);
            let (links, cal) = (&game.links, &game.cal);
            game.event_portals
                .settle(links, &mut p, cal, map_id, now, &log);
            let escort = self.escort_due(map_id, now);
            game.extra_portals(map_id, &p, station.as_ref(), escort, now, &mut self.rng)
        };
        for g in &extras {
            world_gates.add(g.clone());
        }
        self.extra_gates = extras;
        self.gate_ctx = Some(lo_game::gate_check::GateContext::build(
            &game.templates,
            &game.links,
            &game.settings,
            map_id,
            fac,
            world_gates.gates,
            now,
        ));
        self.near_gate = None;
        self.gate_peace = false;
        self.station_inside = None;
        self.peace_void = false;
        self.equip_ready = None;
        *self.combat_at.lock().unwrap_or_else(|e| e.into_inner()) = 0.0;
        self.attack_until = 0.0;
        let c = game.world_ctx();
        let entry = game
            .templates
            .world_msgs(&game.links, map_id, "entry", None);
        self.station_assets = Some(lo_game::assets::StationAssets::build(
            &entry,
            game.links.company(map_id),
            fac,
        ));
        // `spaceball.attach`: a new world; the ball is spawned one second later by the tick.
        self.spaceball = lo_game::spaceball::Spaceball::new();
        *self.ball_id.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.ball_hits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        game.lock().ach("map", json!({"map": map_id}));
        self.labyrinth_enter(map_id, now);
        self.encounter = None;
        self.events_here = Default::default();
        self.travel.last = None;
        self.ball_next = now + 1.0;
        self.ball_goals = if map_id == game.spaceball.map() {
            game.spaceball.goals(&game.links, map_id)
        } else {
            std::collections::BTreeMap::new()
        };
        let mut w = world::MapPlan::new(&c, map_id, fac, station.as_ref(), &entry, now);
        self.map_size = (w.map_w, w.map_h);
        self.radiation_since = None;
        self.next_radiation = 0.0;
        self.beacon_radiation = false;
        w.start(&c, now);
        // Migration step 4: the session joins its map's task; the map owns the other ships and broadcasts moves.
        {
            let (p_name, p_faction, p_hp, p_shield, uid) = {
                let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                (
                    p.d["pilot"]
                        .get("userName")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    p.d["pilot"]
                        .get("factionId")
                        .and_then(Value::as_i64)
                        .unwrap_or(0) as i32,
                    p.d["ship"]
                        .get("hitPoints")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                    p.d["ship"]
                        .get("shield")
                        .and_then(Value::as_i64)
                        .unwrap_or(0),
                    p.user_id().unwrap_or(0).max(0) as u64,
                )
            };
            let player = lo_core::PlayerId(uid);
            let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel();
            let game2 = game.clone();
            let tx2 = self.tx.clone();
            let attack2 = self.attack.clone();
            let selected2 = self.selected.clone();
            let shown2 = self.hits.clone();
            shown2.lock().unwrap_or_else(|e| e.into_inner()).new_map();
            let gates = self.gate_ctx.as_ref().map_or(&[][..], |g| &g.gates);
            let at = |g: &Value| Some((g["x"].as_f64()?, g["y"].as_f64()?));
            let gates: Vec<_> = gates
                .iter()
                .filter_map(at)
                .map(|(x, y)| lo_world::Pos::new(x, y))
                .collect();
            let kill2 = self.kill_screen.clone();
            let death2 = self.death.clone();
            let escorting = self.escorting.clone();
            let boss_fight = self.boss_fight.clone();
            let pet2 = self.pet_active.clone();
            let inf2 = self.infiltration.clone();
            let combat2 = self.combat_at.clone();
            let ready2 = self.map_ready.clone();
            let ball2 = self.ball_id.clone();
            let hits2 = self.ball_hits.clone();
            let hurt2 = self.hurt_at.clone();
            let events2 = self.events_tx.clone();
            tokio::spawn(async move {
                while let Some(m) = out_rx.recv().await {
                    match m {
                        lo_world::SessionMsg::Packets(packets) => {
                            // No map packets before the client's `ReadyRequest`; the map re-announces its state
                            // then (`MapCmd::Resync`).
                            if !ready2.load(std::sync::atomic::Ordering::SeqCst) {
                                continue;
                            }
                            for p in &packets {
                                // a shot at this ship: fighting even when it missed
                                let at = |k: &str| p.data.get(k).and_then(Value::as_u64);
                                let me = Some(player.0);
                                if p.class == "AttackMissedCommand" && at("targetUserId") == me {
                                    *combat2.lock().unwrap_or_else(|e| e.into_inner()) =
                                        lo_core::pytime::now();
                                }
                                if p.class == "AttackHitCommand" && at("victimId") == me {
                                    *hurt2.lock().unwrap_or_else(|e| e.into_inner()) =
                                        lo_core::pytime::now();
                                    let n = p.data.get("damage").and_then(Value::as_i64);
                                    if let Some(n) = n.filter(|n| *n > 0) {
                                        let mut p = game2.lock();
                                        p.ach("damage_taken", json!({"count": n}));
                                        if boss_fight.load(std::sync::atomic::Ordering::SeqCst) {
                                            p.ach("wb_damage", json!({"count": n}));
                                        }
                                    }
                                }
                                if p.class == "AttackHitCommand" {
                                    let victim = p
                                        .data
                                        .get("victimId")
                                        .and_then(Value::as_i64)
                                        .unwrap_or(-1);
                                    if *ball2.lock().unwrap_or_else(|e| e.into_inner())
                                        == Some(victim.max(0) as u64)
                                    {
                                        let damage = p
                                            .data
                                            .get("damage")
                                            .and_then(Value::as_i64)
                                            .unwrap_or(0);
                                        if damage > 0 {
                                            let company = {
                                                let p = game2
                                                    .profile
                                                    .lock()
                                                    .unwrap_or_else(|e| e.into_inner());
                                                p.d["pilot"]
                                                    .get("factionId")
                                                    .and_then(Value::as_i64)
                                                    .unwrap_or(1)
                                            };
                                            hits2
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner())
                                                .push_back((
                                                    lo_core::pytime::now(),
                                                    company,
                                                    damage,
                                                ));
                                        }
                                    }
                                }
                                if p.class == "ShipDestroyedCommand"
                                    && p.data.get("destroyedUserId").and_then(Value::as_i64)
                                        == attack2
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .as_ref()
                                            .map(|t| t.id)
                                {
                                    *attack2.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                }
                            }
                            let msgs = packets
                                .into_iter()
                                .map(|p| (p.class.to_string(), p.data))
                                .collect();
                            let pet = lo_game::pet::uid(&game2.lock());
                            let target = *selected2.lock().unwrap_or_else(|e| e.into_inner());
                            let msgs = shown2.lock().unwrap_or_else(|e| e.into_inner()).pass(
                                msgs,
                                player.0 as i64,
                                pet,
                                target,
                                lo_core::pytime::now(),
                            );
                            if msgs.is_empty() {
                                continue;
                            }
                            if tx2.send(game2.encode_own(msgs)).is_err() {
                                break;
                            }
                        }
                        lo_world::SessionMsg::Damaged { hp, shield } => {
                            *combat2.lock().unwrap_or_else(|e| e.into_inner()) =
                                lo_core::pytime::now();
                            let mut p = game2.profile.lock().unwrap_or_else(|e| e.into_inner());
                            p.d["ship"]["hitPoints"] = json!(hp);
                            p.d["ship"]["shield"] = json!(shield);
                            p.mark_dirty();
                        }
                        lo_world::SessionMsg::PetItem(hash) => {
                            let _ = events2.send(FromMap::PetItem(hash));
                        }
                        lo_world::SessionMsg::Nano(left) => {
                            let mut p = game2.lock();
                            p.d["ship"]["nanoHull"] = json!(left);
                            p.mark_dirty();
                        }
                        lo_world::SessionMsg::Emp { name } => {
                            // alien.emp: the target is lost and the minimap jammed (5 s).
                            *attack2.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            let had_target = selected2
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .take()
                                .is_some();
                            let uid = {
                                let p = game2.profile.lock().unwrap_or_else(|e| e.into_inner());
                                p.user_id().unwrap_or(0).max(0)
                            };
                            let msgs = vec![
                                (
                                    "LegacyModule".to_string(),
                                    json!({"message": format!("0|n|EMP|{uid}")}),
                                ),
                                ("LegacyModule".to_string(), json!({"message": "0|n|EMAL|5"})),
                            ];
                            let mut msgs = msgs;
                            if had_target {
                                msgs.push(("ShipDeselectionCommand".to_string(), json!({})));
                            }
                            game2.log(&format!("   {name} fired an EMP pulse"));
                            if tx2.send(game2.encode_msgs(msgs)).is_err() {
                                break;
                            }
                        }
                        lo_world::SessionMsg::Deselect { id } => {
                            // The targeted alien vanished (`alien.vanish`): drop the selection if it was that one.
                            let selected_now = {
                                let mut sel = selected2.lock().unwrap_or_else(|e| e.into_inner());
                                if *sel == Some(id.0 as i64) {
                                    *sel = None;
                                    true
                                } else {
                                    false
                                }
                            };
                            if selected_now {
                                *attack2.lock().unwrap_or_else(|e| e.into_inner()) = None;
                                let msgs = vec![("ShipDeselectionCommand".to_string(), json!({}))];
                                if tx2.send(game2.encode_msgs(msgs)).is_err() {
                                    break;
                                }
                            }
                        }
                        lo_world::SessionMsg::Selection { id, packet } => {
                            // the client's target follows the alien's values (`world.selection`)
                            if !ready2.load(std::sync::atomic::Ordering::SeqCst) {
                                continue;
                            }
                            let is_target =
                                *selected2.lock().unwrap_or_else(|e| e.into_inner()) == Some(id);
                            if is_target {
                                let msgs = vec![(packet.class.to_string(), packet.data)];
                                if tx2.send(game2.encode_msgs(msgs)).is_err() {
                                    break;
                                }
                            }
                        }
                        lo_world::SessionMsg::Log(line) => game2.log(&line),
                        lo_world::SessionMsg::MapEvent(counts, news) => {
                            let _ = events2.send(FromMap::MapEvent(counts, news));
                        }
                        lo_world::SessionMsg::AlienKilled { id } => {
                            let msgs = {
                                let mut p = game2.profile.lock().unwrap_or_else(|e| e.into_inner());
                                let faction = p.d["pilot"]
                                    .get("factionId")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(2);
                                let mut rng = Random::default();
                                let log = |s: &str| game2.log(s);
                                let mut inf = inf2.lock().unwrap_or_else(|e| e.into_inner());
                                inf.on_killed(
                                    id.0 as i64,
                                    &game2.cal,
                                    &mut p,
                                    faction,
                                    &mut rng,
                                    lo_core::pytime::now(),
                                    &log,
                                )
                            };
                            if !msgs.is_empty() {
                                game2.log(&format!(
                                    "-> event: time ({} messages, at end of step)",
                                    msgs.len()
                                ));
                                if tx2.send(game2.encode_msgs(msgs)).is_err() {
                                    break;
                                }
                            }
                        }
                        lo_world::SessionMsg::Died {
                            killer_name,
                            cause,
                            pos,
                            ..
                        } => {
                            let _ = events2.send(FromMap::Fell);
                            if game2.gates.on_map(map_id).is_some()
                                || game2.event_portals.on_map(map_id).is_some()
                                || game2.arena.on_map(map_id).is_some()
                                || game2.ebl.on_map(map_id)
                                || game2.expedition.on_map(map_id)
                                || game2.astral.on_map(map_id)
                                || escorting.load(std::sync::atomic::Ordering::SeqCst)
                            {
                                let fell = FromMap::GateFell(killer_name, i64::from(cause), pos);
                                let _ = events2.send(fell);
                                continue;
                            }
                            let ctx = death_ctx(&game2, pos, gates.clone(), None, None);
                            let cause = i64::from(cause);
                            let msgs = death_msgs(&game2, &kill2, &pet2, &killer_name, cause, &ctx);
                            *death2.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);
                            if tx2.send(game2.encode_msgs(msgs)).is_err() {
                                break;
                            }
                        }
                        lo_world::SessionMsg::PetDamaged { hp, shield } => {
                            let mut p = game2.profile.lock().unwrap_or_else(|e| e.into_inner());
                            p.d["pet"]["hp"] = json!(hp);
                            p.d["pet"]["shield"] = json!(shield);
                            p.mark_dirty();
                        }
                        lo_world::SessionMsg::PetDestroyed { id } => {
                            // `pet.destroyed`: the unit explodes, the window shows the repair button.
                            let msgs = {
                                let mut p = game2.profile.lock().unwrap_or_else(|e| e.into_inner());
                                p.d["pet"]["destroyed"] = json!(true);
                                p.d["pet"]["hp"] = json!(0);
                                p.d["pet"]["shield"] = json!(0);
                                p.mark_dirty();
                                vec![
                                    (
                                        "ShipDestroyedCommand".to_string(),
                                        json!({"destroyedUserId": id, "explosionTypeId": 0}),
                                    ),
                                    ("ShipRemoveCommand".to_string(), json!({"userId": id})),
                                    (
                                        "PetIsDestroyedCommand".to_string(),
                                        json!({"destroyedType": 0}),
                                    ),
                                    lo_game::pet::init_msg(&p),
                                    lo_game::pet::repair_button(&game2.items, &p, &game2.settings),
                                ]
                            };
                            pet2.store(false, std::sync::atomic::Ordering::SeqCst);
                            game2.log("   P.E.T. destroyed");
                            if tx2.send(game2.encode_msgs(msgs)).is_err() {
                                break;
                            }
                        }
                        lo_world::SessionMsg::Effects(e) => {
                            let _ = events2.send(FromMap::Effects(e));
                        }
                        lo_world::SessionMsg::Infected { sec, source } => {
                            let _ = events2.send(FromMap::Infected(sec, source));
                        }
                        lo_world::SessionMsg::Saved { last_stand } => {
                            let _ = events2.send(FromMap::Saved(last_stand));
                        }
                        lo_world::SessionMsg::Uncloak => {
                            let _ = events2.send(FromMap::Uncloak);
                        }
                        lo_world::SessionMsg::Pvp => {
                            let _ = events2.send(FromMap::Pvp);
                        }
                        lo_world::SessionMsg::PlayerKilled {
                            victim_uid,
                            victim_name,
                            victim_loot,
                            victim_faction,
                            victim_clan,
                        } => {
                            let _ = events2.send(FromMap::Killed(pvp::Victim {
                                uid: victim_uid,
                                name: victim_name,
                                loot: victim_loot,
                                faction: victim_faction,
                                clan: victim_clan,
                            }));
                        }
                        lo_world::SessionMsg::Reward(d) => {
                            if std::env::var_os("LO_DEBUG_NPCS").is_some() {
                                game2.log(&format!("   reward {d:?}"));
                            }
                            if d.alien.is_some() {
                                let _ = events2.send(FromMap::Reward(d));
                                continue;
                            }
                            let mut p = game2.profile.lock().unwrap_or_else(|e| e.into_inner());
                            lo_game::ranks::gain_currency(&mut p, "credits", d.credits, None, "");
                            lo_game::ranks::gain_currency(&mut p, "uridium", d.uridium, None, "");
                            lo_game::ranks::gain_currency(&mut p, "ep", d.experience, None, "");
                            lo_game::ranks::gain_currency(
                                &mut p,
                                "honourPoints",
                                d.honor,
                                None,
                                "",
                            );
                            p.mark_dirty();
                            // `pet.gain_xp`: the P.E.T. in space earns its share of the EP.
                            if d.experience > 0 && pet2.load(std::sync::atomic::Ordering::SeqCst) {
                                let now = lo_core::pytime::now();
                                let mods = lo_game::booster::mods(
                                    &game2.items,
                                    &mut p,
                                    &game2.settings,
                                    now,
                                );
                                let (pet_msgs, leveled) = lo_game::pet::gain_xp(
                                    &game2.items,
                                    &mut p,
                                    d.experience,
                                    true,
                                    &game2.settings,
                                    now,
                                    &mods,
                                );
                                if !pet_msgs.is_empty() {
                                    if let Some(lv) = leveled {
                                        game2.log(&format!("   P.E.T. leveled up: {lv}"));
                                    }
                                    let _ = tx2.send(game2.encode_msgs(pet_msgs));
                                }
                            }
                        }
                        lo_world::SessionMsg::Events(events) => {
                            // The map task owns no profile: hand its events back to the session, which alone
                            // runs the progression systems and their rewards (`game.py`'s ach_event/quest_event).
                            let _ = events2.send(FromMap::Events(events));
                        }
                        _ => {}
                    }
                }
            });
            // the company, battle and Blacklight maps are everyone's; the others are each pilot's own copy
            let handle = if game.links.is_shared(map_id) {
                game.maps.handle(map_id as i32, lo_core::Clock::system())
            } else {
                game.maps
                    .own_handle(map_id as i32, player, lo_core::Clock::system())
            };
            let ship = lo_world::ShipSnapshot {
                player,
                name: p_name,
                map: map_id as i32,
                pos: lo_world::Pos::new(pos.0, pos.1),
                speed,
                hp: p_hp,
                shield: p_shield,
                faction: p_faction,
            };
            let box_sight = game.world_data.cfg["combat"]["box_sight"]
                .as_f64()
                .unwrap_or(1000.0);
            let box_drop = game.world_data.cfg["combat"]["box_drop"]
                .as_f64()
                .unwrap_or(1150.0);
            let _ = handle.try_send(lo_world::MapCmd::Configure {
                sight: game.combat.sight_range,
                harvest: game.combat.harvest_distance,
                box_sight,
                box_drop,
            });
            let (mw, mh) = game.links.map_size(map_id);
            let mut low_hp = game.world_data.low_hp.clone();
            if low_hp.is_object() {
                let special = game.world_data.cfg["combat"]["respawn_special"].as_object();
                low_hp["special"] =
                    json!(special.map_or(Vec::new(), |m| m.keys().collect::<Vec<_>>()));
                low_hp["never"] = json!(
                    game.links.map_class(map_id).starts_with("5-")
                        || game.links.layout.navigates(map_id)
                );
            }
            let _ = handle.try_send(lo_world::MapCmd::Kinds {
                kinds: game.all_alien_kinds(),
                low_hp,
                map_size: (mw as f64, mh as f64),
                capsule_types: game.world_data.capsule_types.clone(),
            });
            // Hexor chooses among `items.json`'s special rockets; a launcher fires ECO-10 (`alien.rocket`).
            let launcher_type = game
                .items
                .e
                .pointer("/combat_items/launcher_ammo/ammunition_rocketlauncher_eco-10/type")
                .and_then(Value::as_i64)
                .unwrap_or(1);
            let _ = handle.try_send(lo_world::MapCmd::Rockets {
                rockets: game.items.e.get("rockets").cloned().unwrap_or(json!({})),
                launcher_type,
            });
            let mut new = lo_world::shared::Population::default();
            // The world's aliens, with their own ids, so the client's targets and the map's agree.
            for n in w.npcs.values() {
                if !n.alive {
                    continue;
                }
                let mut kind = lo_world::AlienKind {
                    name: n
                        .d
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    hp: n.d.get("hp").and_then(Value::as_i64).unwrap_or(100),
                    shield: n.d.get("shield").and_then(Value::as_i64).unwrap_or(0),
                    shield_absorb: n
                        .d
                        .get("shield_absorb")
                        .and_then(Value::as_f64)
                        .unwrap_or(self.game.combat.npc_shield_absorb),
                    speed: n.d.get("speed").and_then(Value::as_f64).unwrap_or(0.0),
                    damage: n.d.get("damage").and_then(Value::as_i64).unwrap_or(0),
                    range: n.d.get("range").and_then(Value::as_f64).unwrap_or_else(|| {
                        if n.d.get("speed").and_then(Value::as_f64).unwrap_or(0.0) <= 0.0 {
                            game.combat.npc_fixed_range
                        } else {
                            game.combat.npc_range
                        }
                    }) * game.settings.multiplier("npc_range", None),
                    period: n
                        .d
                        .get("shot_interval_sec")
                        .and_then(Value::as_f64)
                        .unwrap_or(game.combat.npc_period),
                    reward: lo_world::RewardDelta {
                        credits: n
                            .d
                            .get("reward")
                            .and_then(|r| r.get("credits"))
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                        uridium: n
                            .d
                            .get("reward")
                            .and_then(|r| r.get("uridium"))
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                        experience: n
                            .d
                            .get("reward")
                            .and_then(|r| r.get("ep"))
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                        honor: n
                            .d
                            .get("reward")
                            .and_then(|r| r.get("honor"))
                            .and_then(Value::as_i64)
                            .unwrap_or(0),
                        items: Vec::new(),
                        alien: None,
                        at: None,
                        part: lo_world::Part::default(),
                    },
                    // the packet the map task sends when the alien enters a view
                    create: w.npc_create(&c, n.id, now).unwrap_or(Value::Null),
                    model: n.model.clone(),
                    data: n.d.clone(),
                    friendly: n.d.get("friendly").is_some_and(truthy),
                    aggressive: {
                        let lv = game.settings.level("npc_aggression");
                        if lv == 1 {
                            true
                        } else if lv == 2 {
                            false
                        } else {
                            n.d.get("aggressive").is_some_and(truthy)
                        }
                    },
                    // wave aliens come from the Galaxy Gates and modes, which are not ported in the solo goal
                    hunt: false,
                    passive: false,
                    hidden: false,
                    reward_multiplier: 1.0,
                    notice_distance: n
                        .d
                        .get("notice_distance")
                        .and_then(Value::as_f64)
                        .unwrap_or(game.combat.npc_notice_distance)
                        * game.settings.multiplier("npc_notice", None),
                    keep: self.rng.uniform(90.0, 310.0),
                    follow: None,
                    respawn: self
                        .rng
                        .uniform(game.combat.respawn_sec.0, game.combat.respawn_sec.1)
                        * game.settings.multiplier("npc_respawn", None),
                    managed: n.d.get("managed").is_some_and(truthy),
                    tip: n.tip.clone(),
                    abilities: game.world_data.ability_for(&n.d),
                    gate: false,
                    permanent: false,
                };
                tough(&mut kind, &game.settings, "map");
                let (x, y) = n.mover.pos(now);
                // Test hook: the scenario script reads the aliens' positions from gs.log.
                if std::env::var_os("LO_DEBUG_NPCS").is_some() {
                    game.log(&format!("   npc {} at ({},{}) tip={}", n.id, x, y, n.tip));
                }
                new.aliens.push((
                    lo_core::EntityId(n.id as u64),
                    kind,
                    lo_world::Pos::new(x, y),
                ));
            }
            // The map's boxes, ores and mines: the client's hashes become the map's keys.
            for (hash, item) in &w.items {
                let pos = lo_world::Pos::new(item.x as f64, item.y as f64);
                if item.ore {
                    let type_id = item.tip.as_i64().unwrap_or(0);
                    let loot = game
                        .items
                        .ores
                        .iter()
                        .find(|(_, t)| **t == type_id)
                        .map(|(l, _)| l.clone())
                        .unwrap_or_default();
                    new.ores.push((hash.clone(), type_id, loot, pos));
                } else {
                    let tip = item.tip.as_str().unwrap_or("").to_string();
                    new.boxes.push((hash.clone(), tip, pos, item.end_time));
                }
            }
            for (hash, type_id, x, y) in &w.mines {
                new.mines.push((
                    hash.clone(),
                    *type_id,
                    lo_world::Pos::new(*x as f64, *y as f64),
                ));
            }
            let _ = handle.try_send(lo_world::MapCmd::Populate(Box::new(new)));
            let _ = handle.try_send(game.look(player, now));
            let _ = handle.try_send(lo_world::MapCmd::Join { ship, out: out_tx });
            // the ship's class, for the PvP destroy rewards (`player_combat.destroy_reward`)
            let loot = {
                let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
                p.ship(None)["lootId"].as_str().unwrap_or("").to_string()
            };
            let _ = handle.try_send(lo_world::MapCmd::ShipLoot { player, loot });
            let link = MapLink { player, handle };
            *game.map.lock().unwrap_or_else(|e| e.into_inner()) = Some(link.clone());
            self.map = Some(link);
            self.forget_stance();
            self.carry_infection();
            self.jump_cpu = jumps::JumpCpu::new(now);
            self.tech = tech::Tech::new(game, map_id, now);
            self.abilities = abilities::Abilities::new(game, now);
        }
        self.gate_enter(map_id, now);
        self.mode_enter(map_id, now);
        let race = {
            let mut p = game.lock();
            game.invasion.arrive(&mut p, &game.cal, map_id, now)
        };
        // after the gate's own first messages
        self.gate_todo.push(lo_game::gate_run::Act::Send(race));
        for line in std::mem::take(&mut w.log) {
            game.log(&line);
        }
        // game.py: the world's first step recalculates the ship's values (`stats_msgs`, shop.apply_stats)
        let stats_msgs = {
            let game2 = game.clone();
            let mut p = game2.profile.lock().unwrap_or_else(|e| e.into_inner());
            self.ship_stats(&mut p, now)
        };
        let stats = game.encode_msgs(stats_msgs);
        if defer_stats {
            self.deferred_stats = Some(stats);
        } else {
            let _ = self.write(stats);
        }
        // refraction_zone.attach: a queued pilot sees the Queueing state again when the map opens
        if self.rzone_queued {
            let (n, m) = (
                "RzoneStatusCommand".to_string(),
                json!({"statusType": {"_": "RzoneQueueingStatusModule"}}),
            );
            let _ = self.write(game.encode_msgs(vec![(n, m)]));
        }
        // `w` was only the map's data plan (aliens, boxes, ores, mines); the map task owns them from now on.
    }
    /// The event systems' idle state, sent with the ready bundle (`extra.login_msgs` in OpenOrbit): each system
    /// answers only while its event runs (`infiltration.py`, `spaceball.py`, `capture_beacon.py`), except the
    /// lottery's tab, which is always flushed.
    /// `race`: the old Invasion's scores, then Mimesis Mutiny's state.
    fn event_state_msgs(
        cal: &lo_game::event_calendar::EventCalendar,
        race: Vec<Msg>,
        now: f64,
    ) -> Vec<Msg> {
        let factions: Vec<Value> = [1, 2, 3]
            .iter()
            .map(|f| json!({"_": "EventSummaryScoreCommand", "score": 0, "factionModule": {"_": "FactionModule", "faction": f}}))
            .collect();
        let mut out: Vec<Msg> = vec![(
            "LotteryEventFlushCommand".to_string(),
            json!({"spcId": 0, "state": false}),
        )];
        if cal.is_active(lo_game::infiltration::EVENT, now) {
            out.push((
                "InfiltrationStatusCommand".to_string(),
                json!({"currentNpcs": 0, "maxNpcs": 0, "secondsRemaining": 0}),
            ));
            out.push((
                "UpdateEventSummaryScoreCommand".to_string(),
                json!({"scoreCommandList": factions, "eventEnd": false, "eventType": "Infiltration"}),
            ));
        }
        out.extend(race);
        out.push((
            "LegacyModule".to_string(),
            json!({"message": "0|A|BKAPO|0"}),
        ));
        if cal.is_active(lo_game::spaceball::EVENT, now) {
            out.push((
                "SpaceBallInitializeScoreCommand".to_string(),
                json!({"scoreMars": 0, "scoreEarth": 0, "scoreVenus": 0, "ownerFactionId": 0, "speed": 0}),
            ));
        }
        if cal.is_active(lo_game::ctb::EVENT, now) {
            out.push((
                "CTBScoreUpdateCommand".to_string(),
                json!({"score_MMO": 0, "score_EIC": 0, "score_VRU": 0}),
            ));
            for beacon in [112, 113, 121, 123, 131, 132] {
                out.push((
                    "CTBBeaconPositionCommand".to_string(),
                    json!({"beaconId": beacon, "mapId": 0}),
                ));
            }
        }
        out
    }

    /// `game.py: pass_event`: the Season Pass, the Battle Pass and the Unity reward quests; each module sends its
    /// own bundle, under OpenOrbit's label.
    async fn pass_event(
        &mut self,
        kind: &str,
        value: Option<i64>,
        now: f64,
    ) -> std::io::Result<()> {
        let game = self.game.clone();
        let mut kw = serde_json::Map::new();
        if let Some(v) = value {
            kw.insert("value".into(), json!(v));
        }
        let season = {
            let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let log = |s: &str| game.log(s);
            game.season.event(kind, &kw, &game.cal, &mut p, now, &log)
        };
        if !season.is_empty() {
            self.send_bundle(season, "Season Pass").await?;
        }
        let map_id = {
            let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            p.d["position"]["mapId"].as_i64()
        };
        let battle = {
            let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let log = |s: &str| game.log(s);
            let rng = &mut self.rng;
            let menu = &self.menu.status_cache;
            let mut grant = |p: &mut Profile, loot: &str, n: i64| {
                game.shop
                    .reward(
                        &game.items,
                        &game.ship_modules,
                        &game.skill_tree,
                        &game.settings,
                        Some(&game.cal),
                        p,
                        rng,
                        menu,
                        loot,
                        n,
                        1,
                        now,
                        &log,
                    )
                    .unwrap_or_default()
            };
            game.battle_pass.event(
                kind,
                &kw,
                map_id,
                &game.cal,
                &game.settings,
                &game.items,
                &mut p,
                now,
                &mut grant,
                &log,
            )
        };
        if !battle.is_empty() {
            self.send_bundle(battle, "Battle Pass").await?;
        }
        let daily = {
            let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let log = |s: &str| game.log(s);
            game.daily_rewards
                .unity_event(kind, &kw, &game.cal, &mut p, now, &log)
        };
        if !daily.is_empty() {
            self.send_bundle(daily, "daily reward").await?;
        }
        Ok(())
    }

    /// The map world: aliens, boxes and ores placed and the visible ones sent, then a loop every 0.1 s (`start_world`).
    fn start_world(&mut self) {
        let game = self.game.clone();
        let now = lo_core::pytime::now();
        {
            // particle.Shot.__init__: the particle cannon's and the Singularity Drive's ammo are selected by default
            let mut p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            if !p.d["selected"].is_object() {
                p.d["selected"] = json!({});
            }
            if let Some(sel) = p.d["selected"].as_object_mut() {
                sel.entry("slug")
                    .or_insert(json!("ammunition_slug_ths-d01"));
                sel.entry("gsp").or_insert(json!("ammunition_spool_gsp-30"));
            }
            p.mark_dirty();
            // game.py: the world's tick reads the Skylab state, which starts the production clock
            game.skylab.open(&mut p, now);
        }
        let (map_id, pos) = {
            let p = game.profile.lock().unwrap_or_else(|e| e.into_inner());
            let f = |v: &Value| v.as_f64().unwrap_or(0.0);
            (
                p.d["position"]["mapId"].as_i64().unwrap_or(1),
                (f(&p.d["position"]["x"]), f(&p.d["position"]["y"])),
            )
        };
        self.enter_map(&game, map_id, pos, now, true);
        // game.py's monthly rankings: an ended month's payout every minute
        let month_game = game.clone();
        let month_tx = self.tx.clone();
        let month_alive = self.alive.clone();
        tokio::spawn(async move {
            let mut timer = tokio::time::interval(std::time::Duration::from_secs(60));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut rng = Random::default();
            let menu = serde_json::Map::new();
            while month_alive.load(std::sync::atomic::Ordering::SeqCst) {
                timer.tick().await;
                let now = lo_core::pytime::now();
                let log = |s: &str| month_game.log(s);
                let msgs = {
                    let mut p = month_game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let mut reward = |p: &mut Profile, loot: &str, n: i64| {
                        month_game
                            .shop
                            .reward(
                                &month_game.items,
                                &month_game.ship_modules,
                                &month_game.skill_tree,
                                &month_game.settings,
                                Some(&month_game.cal),
                                p,
                                &mut rng,
                                &menu,
                                loot,
                                n,
                                1,
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    let mut gain = |p: &mut Profile, kind: &str, n: i64| match kind {
                        "uridium" => {
                            ranks::gain_currency(p, "uridium", n, Some("ranking_reward"), "");
                            month_game.bank.accrue(p, n, Some("ranking_reward"));
                        }
                        "credits" => {
                            ranks::gain_currency(p, "credits", n, Some("ranking_reward"), "")
                        }
                        "honor" => {
                            ranks::gain_currency(p, "honourPoints", n, Some("ranking_reward"), "")
                        }
                        "ep" => ranks::gain_currency(p, "ep", n, Some("ranking_reward"), ""),
                        _ => {}
                    };
                    month_game
                        .monthly
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .tick(
                            &mut p,
                            &month_game.rankings,
                            now,
                            &mut reward,
                            &mut gain,
                            &log,
                        )
                };
                if !msgs.is_empty() && month_tx.send(month_game.encode_msgs(msgs)).is_err() {
                    break;
                }
            }
        });
        // game.py's extra.tick: the events' ends (currencies, CPUs, delayed cleanups) every second
        let end_game = game.clone();
        let end_tx = self.tx.clone();
        let end_alive = self.alive.clone();
        tokio::spawn(async move {
            let mut timer = tokio::time::interval(std::time::Duration::from_secs(1));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut rng = Random::default();
            let mut crng = Random::default();
            let mut fever_was: Option<(bool, bool)> = None;
            let mut race = invasion::Clock::default();
            while end_alive.load(std::sync::atomic::Ordering::SeqCst) {
                timer.tick().await;
                let now = lo_core::pytime::now();
                let log = |s: &str| end_game.log(s);
                // the map is open once the client is ready
                let flying = end_game.map.lock().is_ok_and(|m| m.is_some());
                let msgs = {
                    let mut p = end_game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let mut resource = |p: &mut Profile, loot: &str, total: i64, n: i64| {
                        end_game.shop.resource_msgs(
                            &end_game.items,
                            &end_game.ship_modules,
                            p,
                            &mut rng,
                            loot,
                            total,
                            n,
                        )
                    };
                    end_game.shop.stores.tick(&mut p, now);
                    let hidden = end_game.hidden_tick(&p, now);
                    let mut msgs = end_game.shop.chromin.tick(
                        &end_game.shop,
                        &end_game.items,
                        &end_game.ship_modules,
                        &end_game.cal,
                        &mut p,
                        &mut crng,
                        now,
                        &log,
                    );
                    msgs.extend(end_game.fever.tick(
                        &end_game.cal,
                        &end_game.links,
                        &end_game.shop,
                        &end_game.items,
                        &end_game.ship_modules,
                        &end_game.skill_tree,
                        &end_game.settings,
                        &mut p,
                        &mut crng,
                        &mut fever_was,
                        now,
                        &log,
                    ));
                    if end_game.apotheosis.active(&end_game.cal, now) {
                        let keys = end_game.apotheosis.ensure(
                            &mut p,
                            end_game.settings.switch("session_always_open"),
                            now,
                            &log,
                        );
                        for key in keys {
                            let (n, m) = end_game.items.legacy(&format!("0|A|STM|{key}"));
                            msgs.push((n.to_string(), m));
                        }
                    }
                    msgs.extend(hidden);
                    msgs.extend(end_game.event_end.tick(
                        &mut p,
                        &end_game.cal,
                        &end_game.items,
                        &mut resource,
                        now,
                        &log,
                    ));
                    let here = p.d["position"]["mapId"].as_i64().filter(|_| flying);
                    let here = here.unwrap_or(0);
                    let (cal, clock) = (&end_game.cal, &mut race);
                    let (more, prize) = end_game
                        .invasion
                        .tick(&mut p, cal, &mut crng, clock, here, now, &log);
                    msgs.extend(more);
                    if let Some((loot, hours)) = prize {
                        let got = end_game.shop.reward(
                            &end_game.items,
                            &end_game.ship_modules,
                            &end_game.skill_tree,
                            &end_game.settings,
                            Some(&end_game.cal),
                            &mut p,
                            &mut crng,
                            &serde_json::Map::new(),
                            &loot,
                            hours,
                            1,
                            now,
                            &log,
                        );
                        msgs.extend(got.unwrap_or_default());
                    }
                    msgs
                };
                if !msgs.is_empty() && end_tx.send(end_game.encode_msgs(msgs)).is_err() {
                    break;
                }
            }
        });
        // game.py's tick: event points, participation and the ended events' rewards every 5 s
        let tick_game = game.clone();
        let tick_tx = self.tx.clone();
        let tick_alive = self.alive.clone();
        tokio::spawn(async move {
            let mut timer = tokio::time::interval(std::time::Duration::from_secs(5));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut rng = Random::default();
            while tick_alive.load(std::sync::atomic::Ordering::SeqCst) {
                timer.tick().await;
                let now = lo_core::pytime::now();
                let menu = serde_json::Map::new();
                let log = |s: &str| tick_game.log(s);
                let msgs = {
                    let mut p = tick_game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let mut give = |p: &mut Profile, loot: &str, n: i64| {
                        tick_game
                            .shop
                            .prize(
                                &tick_game.items,
                                &tick_game.ship_modules,
                                &tick_game.skill_tree,
                                &tick_game.settings,
                                Some(&tick_game.cal),
                                p,
                                &mut rng,
                                &menu,
                                loot,
                                n,
                                "mod",
                                now,
                                &log,
                            )
                            .unwrap_or_default()
                    };
                    let mut money = |p: &Profile| tick_game.shop.money_msgs(&tick_game.items, p);
                    let mut ep = tick_game
                        .event_points
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    ep.tick(
                        &mut p,
                        &tick_game.cal,
                        &tick_game.rankings,
                        now,
                        &mut give,
                        &mut money,
                        &log,
                    )
                };
                if !msgs.is_empty() && tick_tx.send(tick_game.encode_msgs(msgs)).is_err() {
                    break;
                }
            }
        });
        // skylab.tick: the upgrades, robots and transports that ended every second
        let sky_game = game.clone();
        let sky_tx = self.tx.clone();
        let sky_alive = self.alive.clone();
        tokio::spawn(async move {
            let mut timer = tokio::time::interval(std::time::Duration::from_secs(1));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut rng = Random::default();
            while sky_alive.load(std::sync::atomic::Ordering::SeqCst) {
                timer.tick().await;
                let now = lo_core::pytime::now();
                let log = |s: &str| sky_game.log(s);
                let msgs = {
                    let mut p = sky_game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    sky_game.skylab.tick(
                        &sky_game.shop,
                        &sky_game.items,
                        &sky_game.ship_modules,
                        &sky_game.settings,
                        &mut p,
                        &mut rng,
                        now,
                        &log,
                    )
                };
                if !msgs.is_empty() && sky_tx.send(sky_game.encode_msgs(msgs)).is_err() {
                    break;
                }
            }
        });
        // social.tick: the auction's ended periods, the rivals' answers and the auto bids every 5 s
        let auction_game = game.clone();
        let auction_tx = self.tx.clone();
        let auction_alive = self.alive.clone();
        tokio::spawn(async move {
            let mut timer = tokio::time::interval(std::time::Duration::from_secs(5));
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut rng = Random::default();
            let mut menu = serde_json::Map::new();
            while auction_alive.load(std::sync::atomic::Ordering::SeqCst) {
                timer.tick().await;
                let now = lo_core::pytime::now();
                let msgs = {
                    let mut p = auction_game
                        .profile
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    Session::auction_settle_msgs(
                        &auction_game,
                        &mut p,
                        &mut rng,
                        &mut menu,
                        now,
                        true,
                    )
                };
                if !msgs.is_empty() && auction_tx.send(auction_game.encode_msgs(msgs)).is_err() {
                    break;
                }
            }
        });
        // game.py's tick: the extra events every second (Infiltration's evening rounds).
        let inf = self.infiltration.clone();
        let inf_game = game.clone();
        let inf_player = lo_core::PlayerId(game.uid().max(0) as u64);
        let inf_tx = self.tx.clone();
        let inf_alive = self.alive.clone();
        tokio::spawn(async move {
            let mut timer = tokio::time::interval_at(
                tokio::time::Instant::now() + std::time::Duration::from_millis(250),
                std::time::Duration::from_secs(1),
            );
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut rng = Random::default();
            while inf_alive.load(std::sync::atomic::Ordering::SeqCst) {
                timer.tick().await;
                let now = lo_core::pytime::now();
                let log = |s: &str| inf_game.log(s);
                let running = {
                    let inf = inf.lock().unwrap_or_else(|e| e.into_inner());
                    inf.round.as_ref().map(|r| (r.map, r.ids.clone()))
                };
                let msgs = {
                    let mut p = inf_game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let faction = p.d["pilot"]
                        .get("factionId")
                        .and_then(Value::as_i64)
                        .unwrap_or(2);
                    let mut inf = inf.lock().unwrap_or_else(|e| e.into_inner());
                    inf.tick(
                        now,
                        &inf_game.cal,
                        &inf_game.links,
                        faction,
                        &mut p,
                        &mut rng,
                        &log,
                    )
                };
                if !msgs.is_empty() {
                    inf_game.log(&format!(
                        "-> event: time ({} messages, at end of step)",
                        msgs.len()
                    ));
                    if inf_tx.send(inf_game.encode_msgs(msgs)).is_err() {
                        break;
                    }
                }
                // The round ended (destroyed or escaped): remove the commandos still on its map.
                let ended = {
                    let inf = inf.lock().unwrap_or_else(|e| e.into_inner());
                    inf.round.is_none()
                };
                if ended
                    && let Some((map, ids)) = running
                    && !ids.is_empty()
                    && let Some(handle) = inf_game.maps.find(map as i32, inf_player)
                {
                    for id in ids {
                        let _ = handle.try_send(lo_world::MapCmd::RemoveAlien {
                            id: lo_core::EntityId(id as u64),
                        });
                    }
                }
                // The player is on the team's map: place the remaining commandos.
                let spawn = {
                    let p = inf_game.profile.lock().unwrap_or_else(|e| e.into_inner());
                    let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
                    let inf = inf.lock().unwrap_or_else(|e| e.into_inner());
                    let mult = inf.reward_multiplier();
                    inf.round
                        .as_ref()
                        .filter(|r| !r.spawned && r.map == map_id)
                        .map(|r| (r.map, r.killed, r.kinds.clone(), mult))
                };
                if let Some((map_id, killed, kinds, mult)) = spawn
                    && let Some(handle) = inf_game.maps.find(map_id as i32, inf_player)
                {
                    let (mw, mh) = inf_game.links.map_size(map_id);
                    let mut inf = inf.lock().unwrap_or_else(|e| e.into_inner());
                    for tip in kinds.iter().skip(killed.max(0) as usize) {
                        let id = inf.take_id();
                        if let Some(kind) = inf_game.event_alien_kind(tip, id, mult) {
                            let x = rng.randint(mw * 15 / 100, mw * 85 / 100);
                            let y = rng.randint(mh * 15 / 100, mh * 85 / 100);
                            let _ = handle.try_send(lo_world::MapCmd::AddAlien {
                                id: lo_core::EntityId(id as u64),
                                kind,
                                pos: lo_world::Pos::new(x as f64, y as f64),
                            });
                            if let Some(r) = inf.round.as_mut() {
                                r.ids.push(id);
                            }
                        }
                    }
                    if let Some(r) = inf.round.as_mut() {
                        r.spawned = true;
                    }
                }
            }
        });
    }

    /// If the player left the game with the ship destroyed: repaired at the station (`revive_on_login`).
    fn revive_on_login(&self, p: &mut Profile) {
        let g = &p.d["ship"];
        if g.get("hitPoints").and_then(Value::as_f64).unwrap_or(1.0) > 0.0 {
            return;
        }
        let game = &self.game;
        let fac = p.d["pilot"].get("factionId").and_then(Value::as_i64);
        let mut map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
        let mut st = game.templates.station(&game.links, map_id, fac);
        if st
            .as_ref()
            .is_none_or(|s| s.get("type").and_then(Value::as_i64) != fac)
        {
            let level = p.d["pilot"]
                .get("level")
                .and_then(Value::as_i64)
                .unwrap_or(1);
            map_id = fac
                .and_then(|f| game.links.x8_home(f, level, map_id))
                .unwrap_or(match fac {
                    Some(1) => 1,
                    Some(3) => 9,
                    _ => 5,
                });
            p.d["position"]["mapId"] = map_id.into();
            st = game.templates.station(&game.links, map_id, fac);
        }
        if let Some(st) = st {
            p.d["position"]["x"] = st["posX"].clone();
            p.d["position"]["y"] = st["posY"].clone();
        }
        if let Some(pos) = p.d["position"].as_object_mut() {
            pos.shift_remove("at_portal");
        }
        let ship = p.d["ship"].as_object_mut().expect("ship");
        let clamp = |v: Option<&Value>, max: Option<&Value>| {
            let v = v.and_then(Value::as_f64).unwrap_or(0.0).trunc() as i64;
            let m = max.and_then(Value::as_f64).map_or(v, |m| m as i64);
            0.max(v.min(m))
        };
        let hp = clamp(
            ship.get("hitMax").or(Some(&Value::from(1))),
            ship.get("hitMax"),
        );
        let sh = clamp(
            ship.get("shieldMax").or(Some(&Value::from(0))),
            ship.get("shieldMax"),
        );
        ship.insert("hitPoints".into(), hp.into());
        ship.insert("shield".into(), sh.into());
        p.mark_dirty();
        let name = game.links.name(map_id);
        game.log(&format!(
            "   left with the ship destroyed: repaired at the {name} station"
        ));
    }

    /// `logout_start`: the exit countdown (5 s, Premium), then `0|l` and the connection closes.
    fn logout_start(&mut self) {
        if let Some(t) = self.logout.take() {
            t.abort();
        }
        self.game.log("   exit: in 5.0 s");
        let tx = self.tx.clone();
        let alive = self.alive.clone();
        let game = self.game.clone();
        let done = self.logged_out.clone();
        self.logout = Some(tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs_f64(5.0)).await;
            game.save_profile();
            let msgs = vec![game.items.legacy("0|l")];
            let msgs: Vec<Msg> = msgs.into_iter().map(|(n, m)| (n.to_string(), m)).collect();
            let data = game.encode_msgs(msgs.clone());
            let len = data.len();
            let _ = tx.send(data);
            game.log(&format!("-> logout ({} messages, {len} bytes)", msgs.len()));
            alive.store(false, std::sync::atomic::Ordering::SeqCst);
            done.notify_waiters();
        }));
    }

    fn write(&self, data: Vec<u8>) -> std::io::Result<()> {
        const MAX_QUEUE: usize = 65536;
        let queued = self.pending.load(std::sync::atomic::Ordering::Relaxed);
        if queued >= MAX_QUEUE {
            self.game.log(&format!("   queue full: {queued} frames"));
            self.alive.store(false, std::sync::atomic::Ordering::SeqCst);
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "client too slow",
            ));
        }
        self.tx.send(data).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::BrokenPipe, "connection closed")
        })?;
        self.pending
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// The P.E.T. equipment of the active ship, to see whether a move changed it.
    fn pet_fit(p: &Profile) -> serde_json::Value {
        p.d["ships"][p.ship_id(None).as_str()]["pet_config"].clone()
    }

    /// What follows a change of the active ship's equipment: the shortcut items whose state changed (`menu_changes`) and, when
    /// `pet_changed`, the P.E.T. in space (`pet.refresh`).
    fn after_fitting(&mut self, p: &mut Profile, pet_changed: bool) -> Vec<Msg> {
        let game = self.game.clone();
        let now = lo_core::pytime::now();
        let ctx = templates::Ctx {
            items: &game.items,
            maps: &game.links,
            markers: &game.markers,
            cal: &game.cal,
            settings: &game.settings,
            now,
            hook: &|_| None,
            daily: None,
        };
        let mut msgs = templates::menu_changes(&ctx, p, &mut self.menu);
        if pet_changed && self.pet_active.load(std::sync::atomic::Ordering::SeqCst) {
            msgs.extend(lo_game::pet::refresh_msgs(&game.items, p, now));
        }
        msgs
    }

    /// Sends without a log line (`send(msgs, quiet=True)`).
    fn send_quiet(&mut self, msgs: Vec<Msg>) -> std::io::Result<()> {
        if msgs.is_empty() {
            return Ok(());
        }
        let data = self.game.encode_msgs(msgs);
        self.write(data)
    }

    /// Sends a bundle and logs it as one line (`send(msgs, note)`).
    async fn send_bundle(&mut self, mut msgs: Vec<Msg>, note: &str) -> std::io::Result<()> {
        if self
            .game
            .hangar_closed
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            msgs.retain(|(name, _)| name != "InventoryItemPack"); // `encode_msgs` leaves it out: not counted either
        }
        let n = msgs.len();
        let data = self.game.encode_msgs(msgs);
        let len = data.len();
        self.write(data)?;
        self.game
            .log(&format!("-> {note} ({n} messages, {len} bytes)"));
        Ok(())
    }

    /// Encodes and sends; a message that cannot be encoded is logged and skipped (`encode` in `game.py`).
    async fn send(&mut self, msgs: Vec<Struct>, quiet: bool) -> std::io::Result<()> {
        let mut data = Vec::new();
        for m in &msgs {
            match self
                .game
                .spec
                .encode(m)
                .map_err(|e| e.to_string())
                .and_then(|p| frame(&p).map_err(|e| e.to_string()))
            {
                Ok(f) => data.extend(f),
                Err(e) => self
                    .game
                    .log(&format!("   could not encode, not sent: {}: {e}", m.class)),
            }
        }
        self.write(data)?;
        if !quiet {
            for m in &msgs {
                self.game
                    .log(&format!("-> {} {}", m.class, fmt(m, true, 160)));
            }
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(link) = &self.map {
            *self.game.map.lock().unwrap_or_else(|e| e.into_inner()) = None;
            let _ = link.handle.try_send(lo_world::MapCmd::Leave {
                player: link.player,
                left: None,
            });
        }
    }
}
