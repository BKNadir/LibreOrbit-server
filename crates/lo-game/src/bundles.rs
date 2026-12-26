//! The login bundles (OpenOrbit's `game.py`: `Templates`, `login_batch`, `no_popups`, the replacements of
//! `Session.with_quests`): the recorded login template (`login.json`) and map worlds (`maps.json`), with the markers
//! produced from the save, every other message adapted to the profile (`patch_template`), the map's world and the event
//! calendar's messages.
//!
//! Systems not ported yet (quests, passes, daily rewards, shop, P.E.T., new systems, social…) still leave their recorded
//! messages as they are; `tools/game_diff` shows what remains.

use crate::contacts;
use crate::event_calendar::EventCalendar;
use crate::items::ItemData;
use crate::login_calendar;
use crate::login_markers::{LoginMarkers, Player, Station};
use crate::map_links::{self, MapLinks, TUTORIAL_GATE, TUTORIAL_MAX_LEVEL};
use crate::quest::{QuestCtx, QuestData, Quests};
use crate::social;
use crate::templates::{Ctx, MenuState, patch_template};
use lo_core::settings::{Settings, truthy};
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

/// Template messages that are never sent (`DEAD_TEMPLATE`, `DEAD_LEGACY`).
pub const DEAD_TEMPLATE: [&str; 1] = ["CTBMatchStateCommand"];
pub const DEAD_LEGACY: [&str; 2] = ["0|TR", "0|8"];
/// The mode portals in the record that the server places itself (`SERVER_GATE_DESIGNS`).
pub const SERVER_GATE_DESIGNS: [i64; 2] = [300, 304];
/// Windows that open on their own at login (`POPUP_MSGS`).
pub const POPUP_MSGS: [&str; 9] = [
    "DisplayOfferCommand",
    "HintWindowAddComand",
    "HintWindowListInitCommand",
    "DailyLoginRewardDayCommand",
    "MonthlyDeluxeInfoCommand",
    "CommandCenterDontShowInfoCommand",
    "SeasonPassStatusCommand",
    "SeasonPassMissionInfoCommand",
    "SeasonPassRewardInfoCommand",
];
/// Windows opened from the layout at login, sent closed without pop-ups (`POPUP_WINDOWS`).
pub const POPUP_WINDOWS: [&str; 1] = ["miniclient_reward"];
/// Real-money shopping windows, never sent (`PAYMENT_POPUPS`).
pub const PAYMENT_POPUPS: [&str; 2] = ["EventPaymentActorCommand", "DisplayOfferCommand"];

/// A message: its name and fields.
pub type Msg = (String, Value);

/// Read-only requests whose recorded replies the server uses (`USED_RESPONSES`).
const USED_RESPONSES: [&str; 8] = [
    "CommandCenterGetDontShowRequest",
    "CommandCenterNewsInfoRequest",
    "InternalPilotBioRequest",
    "ShopItemListRequest",
    "HangarShipEquipmentRequest",
    "HangarListRequest",
    "HangarShipDetailRequest",
    "GalaxyGateBuilderInfoRequest",
];
/// Request fields that may differ between a record and the request (`LOOSE_FIELDS`).
const LOOSE_FIELDS: [&str; 4] = ["startIndex", "page", "start", "newsInfo"];

/// The recorded templates.
pub struct Templates {
    /// `login.json`: `entry`, `ready`, `seed`, `source`.
    pub entry: Value,
    /// `maps.json`: map id -> `{entry, ready}`.
    pub maps: Map<String, Value>,
    /// `responses.json`: the recorded replies to read-only requests (`TEMPLATE.replies`).
    pub replies: Map<String, Value>,
    produced: Mutex<HashMap<(i64, Option<i64>), Value>>,
}

impl Templates {
    /// From the two templates (`{}` when missing), the portals cleaned like OpenOrbit.
    pub fn new(entry: Value, maps: Value, responses: Value, links: &MapLinks) -> Templates {
        let mut maps = maps.as_object().cloned().unwrap_or_default();
        for (map_id, w) in maps.iter_mut() {
            let mid: i64 = map_id.parse().unwrap_or(0);
            let ready = w
                .get("ready")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut out = Vec::new();
            let mut seen = BTreeSet::new();
            for mut m in ready {
                if m["_m"] == "JumpgateCreateCommand" {
                    if m["designId"]
                        .as_i64()
                        .is_some_and(|d| SERVER_GATE_DESIGNS.contains(&d))
                    {
                        continue;
                    }
                    let gid = m["gateId"].as_i64().unwrap_or(0);
                    if !seen.insert(gid) {
                        continue;
                    }
                    if let Some((x, y)) = links.layout.gate_pos(mid, gid - map_links::GATE_ID_BASE)
                    {
                        m["x"] = x;
                        m["y"] = y;
                    }
                }
                out.push(m);
            }
            if let Some(o) = w.as_object_mut() {
                o.insert("ready".into(), Value::Array(out));
            }
        }
        let replies: Map<String, Value> = responses
            .as_object()
            .map(|o| {
                o.iter()
                    .filter(|(k, _)| USED_RESPONSES.contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default();
        Templates {
            entry,
            maps,
            replies,
            produced: Mutex::new(HashMap::new()),
        }
    }

    /// `TEMPLATE.response`: the recorded reply closest to the request, unless the fields that differ are not just
    /// paging ones. None when nothing was recorded (or the closest record is another kind of list).
    pub fn response(&self, name: &str, fields: &Value) -> Option<Vec<Msg>> {
        let entries = self.replies.get(name)?.as_array()?;
        let mut best: Option<(&Value, usize, Vec<String>)> = None;
        for e in entries {
            let req = e.get("request").unwrap_or(&Value::Null);
            let mut diff = Vec::new();
            if let Some(o) = fields.as_object() {
                for (k, v) in o {
                    if k != "_" && req.get(k) != Some(v) {
                        diff.push(k.clone());
                    }
                }
            }
            if best.as_ref().is_none_or(|(_, n, _)| diff.len() < *n) {
                best = Some((e, diff.len(), diff));
            }
        }
        let (e, _, diff) = best?;
        if diff.iter().any(|k| !LOOSE_FIELDS.contains(&k.as_str())) {
            return None;
        }
        let resp = e.get("response")?.as_array()?;
        Some(
            resp.iter()
                .filter_map(|m| {
                    let n = m.get("_m")?.as_str()?.to_string();
                    Some((n, m.clone()))
                })
                .collect(),
        )
    }

    /// The map's world `{entry, ready}`: the recorded one, otherwise produced from the client's data (`map_world`).
    pub fn map_world(&self, links: &MapLinks, map_id: i64, faction: Option<i64>) -> Value {
        if let Some(w) = self.maps.get(&map_id.to_string()) {
            return w.clone();
        }
        let mut p = self.produced.lock().unwrap_or_else(|e| e.into_inner());
        p.entry((map_id, faction))
            .or_insert_with(|| links.map_world(map_id, self.maps.get("5"), faction))
            .clone()
    }

    /// The map's station (decorative ones excluded) (`station`).
    pub fn station(&self, links: &MapLinks, map_id: i64, faction: Option<i64>) -> Option<Value> {
        let decor: Vec<i64> = map_links::STRUCTURE_STATION
            .iter()
            .chain(map_links::LOW_STATION.iter())
            .map(|(_, t)| *t)
            .collect();
        self.map_world(links, map_id, faction)["ready"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| {
                m["_m"] == "SpaceStationCommand"
                    && !m["type"].as_i64().is_some_and(|t| decor.contains(&t))
            })
            .cloned()
    }

    /// The map's world messages of one kind (`world_msgs`).
    pub fn world_msgs(
        &self,
        links: &MapLinks,
        map_id: i64,
        kind: &str,
        faction: Option<i64>,
    ) -> Vec<Msg> {
        self.map_world(links, map_id, faction)[kind]
            .as_array()
            .into_iter()
            .flatten()
            .map(|w| {
                let mut f = w.as_object().cloned().unwrap_or_default();
                let name = f
                    .shift_remove("_m")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                (name, Value::Object(f))
            })
            .collect()
    }

    /// The old map's station objects removed on a map change (`asset_removes`).
    pub fn asset_removes(&self, links: &MapLinks, map_id: i64, faction: Option<i64>) -> Vec<Msg> {
        self.map_world(links, map_id, faction)["entry"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w["_m"] == "AssetCreateCommand")
            .map(|w| {
                (
                    "AssetRemoveCommand".to_string(),
                    json!({"assetType": w["type"], "uid": w["assetId"]}),
                )
            })
            .collect()
    }
}

/// Everything a bundle reads.
pub struct World<'a> {
    pub templates: &'a Templates,
    pub links: &'a MapLinks,
    pub items: &'a ItemData,
    pub markers: &'a LoginMarkers,
    pub cal: &'a EventCalendar,
    pub settings: &'a Settings,
    pub bank: &'a crate::bank::Bank,
    pub quests: &'a QuestData,
    pub assembly: &'a crate::assembly::Assembly,
    pub dispatch: &'a crate::dispatch::Dispatch,
    pub battle_pass: &'a crate::battle_pass::BattlePass,
    pub daily_rewards: &'a crate::daily_rewards::DailyRewards,
    pub season: &'a crate::season::Season,
    pub rankings: &'a crate::rankings::Rankings,
    pub ebl: &'a crate::ebl::Ebl,
    pub astral: &'a crate::astral::Astral,
    pub shop: &'a crate::shop::Shop,
    pub seed: &'a Value,
    pub now: f64,
    /// `--no-popups`.
    pub no_popups: bool,
    /// Whose bundle it is: the server's own player or a guest.
    pub who: Player,
    /// A guest's chat address on the friend server.
    pub chat_host: Option<String>,
}

fn faction(p: &Profile) -> Option<i64> {
    p.d["pilot"].get("factionId").and_then(Value::as_i64)
}

/// `@gemi` alone (`Profile.generate('@gemi')`): the ship reload after a repair (`world.reload_msgs`).
pub fn gemi(w: &World, p: &mut Profile) -> Option<Msg> {
    generate(w, p, "@gemi", None)
}

/// A login marker (`Profile.generate`) -> (message name, fields).
fn generate(w: &World, p: &mut Profile, marker: &str, station: Option<Station>) -> Option<Msg> {
    // the session's window hooks (game.py): no match and no urgent quest on this server
    let returnee = w.shop.stores.returnee_active(p, w.now);
    let pass = w.battle_pass.running(w.cal, w.settings, p, w.now);
    let (duel, sectors) = (p.team_match, p.sector_match);
    let hook = |id: &str| match id {
        "tdm" => Some(duel),
        "returnee_login" => Some(returnee),
        "battle_pass" => Some(pass),
        "sectorcontrol" => Some(sectors),
        "diminish_quests" => Some(false),
        _ => None,
    };
    let (name, f) = match marker {
        "@gemi" => (
            "ShipInitializationCommand",
            Value::Object(w.markers.ship_init(
                p,
                w.seed,
                w.settings,
                w.who,
                None,
                crate::ship_ability::cloaked(w.items, p, w.now),
            )),
        ),
        "@arayuz" => (
            "UILayoutCommand",
            w.markers.ui_layout(
                p,
                w.cal,
                w.now,
                &hook,
                &crate::login_markers::hidden_buttons(w.settings, p),
            ),
        ),
        "@isaret" => (
            "BeaconCommand",
            Value::Object(w.markers.login_beacon(p, w.seed, station)),
        ),
        other => {
            let (n, f) = p.generate(other)?;
            (n, f)
        }
    };
    Some((name.to_string(), f))
}

/// The template's bundle of one kind (`entry` or `ready`) for the profile (`Templates.batch`).
pub fn batch(w: &World, p: &mut Profile, menu: &mut MenuState, kind: &str) -> Vec<Msg> {
    let tpl = &w.templates.entry;
    if !truthy(tpl) {
        if kind == "entry" {
            return ["@gemi", "@giris_yaniti"]
                .iter()
                .filter_map(|m| generate(w, p, m, None))
                .collect();
        }
        return Vec::new();
    }
    let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
    let fac = faction(p);
    let hook = |_: &str| None;
    let ctx = Ctx {
        items: w.items,
        maps: w.links,
        markers: w.markers,
        cal: w.cal,
        settings: w.settings,
        now: w.now,
        hook: &hook,
        // the session binds the daily login calendar (`profile.daily_fields = daily.fields`)
        daily: Some(login_calendar::fields(p, w.now)),
    };
    let mut out = Vec::new();
    let mut windows: BTreeSet<String> = BTreeSet::new();
    for m in tpl[kind].as_array().into_iter().flatten() {
        let mk = m["_m"].as_str().unwrap_or_default();
        let message = m.get("message").and_then(Value::as_str);
        if DEAD_TEMPLATE.contains(&mk) || message.is_some_and(|s| DEAD_LEGACY.contains(&s)) {
            continue;
        }
        if mk == "WindowItemCommand" {
            let id = lo_save::hangar::py_str(m.get("itemId").unwrap_or(&Value::Null));
            if kind == "ready" || windows.contains(&id) {
                continue;
            }
            windows.insert(id);
        }
        if mk == "@harita_giris" || mk == "@harita_hazir" {
            let lv = p.d["pilot"]
                .get("level")
                .and_then(Value::as_i64)
                .unwrap_or(1);
            let k = if mk == "@harita_giris" {
                "entry"
            } else {
                "ready"
            };
            out.extend(
                w.templates
                    .world_msgs(w.links, map_id, k, fac)
                    .into_iter()
                    .filter(|(n, f)| {
                        !(n == "JumpgateCreateCommand"
                            && f["gateId"].as_i64() == Some(TUTORIAL_GATE)
                            && lv >= TUTORIAL_MAX_LEVEL)
                    }),
            );
        } else if kind == "ready"
            && (mk == "EquipReadyCommand"
                || message.is_some_and(|s| s.starts_with("0|n|MSG|3|2|msg_equip_")))
        {
            continue;
        } else if mk.starts_with('@') {
            let st = w
                .templates
                .station(w.links, map_id, fac)
                .filter(|s| s.get("type").and_then(Value::as_i64) == fac)
                .and_then(|s| Station::from_value(&s));
            if let Some(g) = generate(w, p, mk, st) {
                out.push(g);
            }
        } else {
            out.push((mk.to_string(), patch_template(&ctx, p, menu, mk, m)));
            if mk == "EventActivationStateCommand" {
                let active = w.cal.active(w.now);
                out.extend(
                    w.cal
                        .mood_cmds(&active, None)
                        .into_iter()
                        .map(|s| (s.class.clone(), s.to_json(true))),
                );
            }
        }
    }

    out
}

/// Drops the windows that open on their own at login (`no_popups`).
pub fn no_popups(w: &World, msgs: Vec<Msg>) -> Vec<Msg> {
    let popups = w.no_popups || w.settings.switch("no_ads");
    let mut out = Vec::new();
    for (n, mut f) in msgs {
        let drop =
            PAYMENT_POPUPS.contains(&n.as_str()) || (popups && POPUP_MSGS.contains(&n.as_str()));
        if drop && n != "CommandCenterDontShowInfoCommand" {
            continue;
        }
        if n == "UILayoutCommand" && popups {
            for bar in f["featureBars"].as_array_mut().into_iter().flatten() {
                for it in bar["featureBarItems"].as_array_mut().into_iter().flatten() {
                    if it
                        .get("itemId")
                        .and_then(Value::as_str)
                        .is_some_and(|i| POPUP_WINDOWS.contains(&i))
                    {
                        it["maximized"] = json!(false);
                    }
                }
            }
        }
        if n == "CommandCenterDontShowInfoCommand" {
            f["inspected"] = json!(true);
        }
        out.push((n, f));
    }
    out
}

/// The login bundle of one kind; `first = false` on a map change (`login_batch`).
pub fn login_batch(
    w: &World,
    p: &mut Profile,
    menu: &mut MenuState,
    kind: &str,
    first: bool,
) -> Vec<Msg> {
    let msgs = no_popups(w, batch(w, p, menu, kind));
    if first {
        return msgs;
    }
    msgs.into_iter()
        .filter(|(n, _)| {
            (!POPUP_MSGS.contains(&n.as_str()) || n == "CommandCenterDontShowInfoCommand")
                && n != "WindowItemCommand"
        })
        .collect()
}

/// The systems' replacements in the login bundle (`with_quests`), for the systems ported so far: the event calendar.
pub fn with_systems(
    w: &World,
    p: &mut Profile,
    quest: &mut Quests,
    msgs: Vec<Msg>,
    grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
    log: &dyn Fn(&str),
) -> Vec<Msg> {
    let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
    quest.set_map(
        map_id,
        &w.templates.world_msgs(w.links, map_id, "entry", None),
    );
    let qc = QuestCtx {
        data: w.quests,
        links: w.links,
        cal: w.cal,
        settings: w.settings,
        now: w.now,
    };
    let mut quests_done = false;
    let mut assembly_done = false;
    let mut battle_pass_done = false;
    // game.py `PASS_LOGIN`: the Battle Pass windows come from the profile (none while no event with a pass is open);
    // `None` when the pass runs and its windows are not ported yet: the recorded ones stay
    let ticket_group = msgs.iter().any(|(n, _)| {
        matches!(
            n.as_str(),
            "BattlePassInfoCommand"
                | "BattlePassKeyExchangeInfoCommand"
                | "BattlePassWindowSettingsModule"
        )
    });
    let ticket = if ticket_group {
        Some(
            w.battle_pass
                .login_msgs(w.cal, w.settings, w.items, p, w.now, &mut *grant, log),
        )
    } else {
        Some(Vec::new())
    };
    // game.py `PASS_LOGIN`, the daily reward group: the Monthly Deluxe, Unity and Mini Client windows
    let reward_group = msgs.iter().any(|(n, _)| {
        matches!(
            n.as_str(),
            "MonthlyDeluxeInfoCommand"
                | "MiniClientRewardInfoCommand"
                | "EventUnityClientRewardQuestCommand"
        )
    });
    let reward = if reward_group {
        Some(w.daily_rewards.login_msgs(w.cal, p, w.now))
    } else {
        None
    };
    let mut reward_done = false;
    // game.py `PASS_LOGIN`, the Season Pass group: the status, mission, points and reward windows
    let season_group = msgs.iter().any(|(n, _)| {
        matches!(
            n.as_str(),
            "SeasonPassStatusCommand"
                | "SeasonPassMissionInfoCommand"
                | "SeasonPointsInfoCommand"
                | "SeasonPassRewardInfoCommand"
        )
    });
    let season = if season_group {
        Some(
            w.season
                .login_msgs(w.settings, w.items, p, w.now, grant, log),
        )
    } else {
        None
    };
    let mut season_done = false;
    let present: std::collections::BTreeSet<String> = msgs.iter().map(|(n, _)| n.clone()).collect();
    let mut out = Vec::with_capacity(msgs.len());
    for (n, f) in msgs {
        match n.as_str() {
            "SeasonPassStatusCommand"
            | "SeasonPassMissionInfoCommand"
            | "SeasonPointsInfoCommand"
            | "SeasonPassRewardInfoCommand" => match &season {
                Some(live) => {
                    if !season_done {
                        out.extend(
                            live.iter()
                                .filter(|(name, _)| present.contains(name))
                                .cloned(),
                        );
                        season_done = true;
                    }
                }
                None => out.push((n, f)),
            },
            "MonthlyDeluxeInfoCommand"
            | "MiniClientRewardInfoCommand"
            | "EventUnityClientRewardQuestCommand" => match &reward {
                Some(live) => {
                    if !reward_done {
                        out.extend(
                            live.iter()
                                .filter(|(name, _)| present.contains(name))
                                .cloned(),
                        );
                        reward_done = true;
                    }
                }
                None => out.push((n, f)),
            },
            "BattlePassInfoCommand"
            | "BattlePassKeyExchangeInfoCommand"
            | "BattlePassWindowSettingsModule" => match &ticket {
                Some(live) => {
                    if !battle_pass_done {
                        out.extend(
                            live.iter()
                                .filter(|(name, _)| present.contains(name))
                                .cloned(),
                        );
                        battle_pass_done = true;
                    }
                }
                None => out.push((n, f)),
            },
            "QuestInitializationCommand" | "QuestListCommand" => {
                if !quests_done {
                    out.extend(quest.login_msgs(&qc, p));
                    quests_done = true;
                }
            }
            "EventUpdateCommand" => {
                let c = w.cal.event_cmd(w.now);
                out.push((c.class.clone(), c.to_json(true)));
            }
            // the Halloween indicator in the record: the map event sends it
            "NpcEventInfoCommand" | "NpcEventBossInfoCommand" => {}
            // cbs.login_replace: the star map's stations are ownerless (no clan asteroid state) and its stamp is now
            "StarmapStationCommand" => {
                let mut v = f;
                if let Some(o) = v.as_object_mut() {
                    o.shift_remove("_m");
                    o.insert(
                        "currentServerTimestamp".into(),
                        json!((w.now * 1000.0) as i64),
                    );
                    if let Some(stations) = o.get_mut("stations").and_then(Value::as_array_mut) {
                        for s in stations {
                            if let Some(so) = s.as_object_mut() {
                                so.insert("lastChangedTimestamp".into(), json!(0));
                            }
                        }
                    }
                }
                out.push((n, v));
            }
            // today's reward was claimed: the calendar does not open at login
            "DailyLoginRewardDayCommand" if login_calendar::claimed_today(p, w.now) => {}
            // the Assembly's recipe list, two empty lists and the filters (assembly.py)
            "AssemblyRecipeContentModule" => {
                if !assembly_done {
                    out.extend(
                        w.assembly
                            .login_msgs(w.shop, w.items, w.settings, p, w.cal, w.now),
                    );
                    assembly_done = true;
                }
            }
            // the modes' indicators (pve_modes.login_replace): Eternal Black Light and Astral Ascension
            "EternalBlacklightInfoCommand" => {
                out.push(w.ebl.info_cmd(p));
                out.push(w.ebl.rank_cmd(p, w.rankings, w.now));
            }
            "RogueLiteInfoCommand" => out.push(w.astral.info_cmd(p, false)),
            "RogueLiteRankEventInfoCommand" => out.push(w.astral.rank_cmd(p, w.rankings, w.now)),
            // the contacts window's list from the profile (contacts.py)
            "ContactListInitializationCommand" => out.push(contacts::login_cmd(p)),
            // N.O.V.A.: the roster, the chips, the hint and the energy (`new_systems.login_replace`)
            "CaptainRosterListCommand" => out.push(w.shop.nova.roster_cmd(p, w.now)),
            "CaptainGetResourcesBackCommand" => out.push(w.shop.nova.chips_cmd(w.items, p)),
            "ActivePerkUpdateCommand" => out.push(w.shop.nova.perk_update_cmd(p, w.now)),
            "EnergyUpdateCommand" => out.push(w.shop.nova.energy_cmd(p, w.now)),
            // Dispatch's slots from the profile (`dispatch.slot_info`)
            "DispatchSlotInfoCommand" => out.push(w.dispatch.slot_info(p)),
            // the bank's accumulated uridium (bank.py)
            "UridiumBankInfoCommand" => out.push(w.bank.info_cmd(p)),
            _ => {
                match social::login_replace(&n, &f, p, social::CHAT_PORT, w.chat_host.as_deref()) {
                    Some(rep) => out.extend(rep),
                    None => out.push((n, f)),
                }
            }
        }
    }
    out
}
