//! What the client shows of the Clan Battle Stations: the building and the management window, the structures of the map, the star map, the clan
//! window's page and log.

use super::*;
use crate::cbs_assets::ASTEROID;

const BATTLESTATION: i64 = 36;
const SATELLITE: i64 = 37;
/// `StarmapStationInfo.StationStatus`.
const OWN: i64 = 1;
const NEUTRAL: i64 = 2;
const HOSTILE: i64 = 3;

/// The things a pilot did carry the pilot's name in the log.
const USER_KINDS: [&str; 5] = [
    "BUILD_START",
    "DEFLECTOR_ON",
    "EMERGENCY_REPAIR",
    "MODULE_REPLACED",
    "MODULE_REMOVED",
];

fn hub(aid: i64) -> i64 {
    ASSET_BASE + aid * 100
}

/// `asset_id`.
pub(super) fn asset_id(aid: i64, slot: i64) -> i64 {
    hub(aid) + if slot > DEFLECTOR { slot } else { 0 }
}

fn asset_type(kind: i64) -> Value {
    json!({"_": "AssetTypeModule", "typeValue": kind})
}

fn faction(n: i64) -> Value {
    json!({"_": "FactionModule", "faction": n})
}

/// A module value as a message of its own.
fn alone(name: &str, mut v: Value) -> Msg {
    if let Some(o) = v.as_object_mut() {
        o.shift_remove("_");
    }
    (name.to_string(), v)
}

/// The structure of a slot as the client creates it.
struct Look<'a> {
    asset: i64,
    kind: i64,
    at: (f64, f64),
    name: &'a str,
    design: i64,
    stage: i64,
    clan: (i64, String),
    faction: i64,
    relation: i64,
}

impl Look<'_> {
    fn cmd(&self) -> Msg {
        (
            "AssetCreateCommand".into(),
            json!({
                "designId": self.design, "clanId": self.clan.0, "showBubble": true, "userName": self.name, "assetId": self.asset,
                "expansionStage": self.stage, "modifier": [], "type": asset_type(self.kind), "detectedByWarnRadar": true,
                "invisible": false, "posY": self.at.1 as i64,
                "clanRelation": {"_": "ClanRelationModule", "type": self.relation}, "clanTag": self.clan.1,
                "factionId": self.faction, "posX": self.at.0 as i64, "visibleOnWarnRadar": false,
            }),
        )
    }
}

fn modifier(user: i64, modifier: i64, active: bool, seconds: i64) -> Value {
    json!({"_": "VisualModifierCommand", "userId": user, "modifier": modifier, "attribute": seconds.max(0), "additionalAttribute": "",
           "count": 0, "activated": active})
}

impl Cx<'_> {
    // ---- the windows

    /// `module_cmd`: a module, spare (`at` none) or in a slot.
    fn module_cmd(&self, iid: i64, m: &Value, at: Option<(i64, i64, &Value)>) -> Value {
        let (full, shield) = self.cbs.full(m);
        let e = &self.cbs.d["emergency_repair"];
        let left = |k: &str| at.map_or(0, |(_, _, y)| ((field(y, k) - self.now) as i64).max(0));
        let repair = left("repair_end");
        let owner = at.map_or("", |(_, _, y)| match text(y, "owner_name") {
            "" => text(&self.p.d["pilot"], "userName"),
            n => n,
        });
        json!({
            "_": "StationModuleModule", "asteroidId": at.map_or(-1, |a| a.0), "itemId": iid, "slotId": at.map_or(-1, |a| a.1),
            "type": self.cbs.md(text(m, "loot"))["type"], "currentHitpoints": int(m, "hp"), "maxHitpoints": full,
            "currentShield": int(m, "shield"), "maxShield": shield, "upgradeLevel": int(m, "level"), "ownerName": owner,
            "installationSeconds": at.map_or(0, |(_, _, y)| int(y, "install_sec")),
            "installationSecondsLeft": left("install_end"), "emergencyRepairSecondsLeft": repair,
            "emergencyRepairSecondsTotal": if repair > 0 { int(e, "duration_sec") } else { 0 },
            "emergencyRepairCost": e["charge"],
        })
    }

    fn available_cmd(&self) -> Value {
        let own = self.p.d["cbs"]["modules"].as_object().into_iter().flatten();
        let mut all: Vec<(i64, Value)> = own
            .filter_map(|(i, m)| Some((i.parse().ok()?, m.clone())))
            .filter(|(i, _)| !self.is_fitted(*i))
            .collect();
        all.sort_by_key(|(i, _)| *i);
        let rows: Vec<Value> = all
            .into_iter()
            .map(|(i, mut m)| {
                self.cbs.sync(&mut m);
                self.module_cmd(i, &m, None)
            })
            .collect();
        json!({"_": "AvailableModulesCommand", "modules": rows})
    }

    pub(super) fn available_msg(&self) -> Msg {
        alone("AvailableModulesCommand", self.available_cmd())
    }

    fn equipped(&self, aid: i64, a: &Value) -> Value {
        let mut slots = Self::slots(a);
        slots.sort_by_key(|(s, _)| *s);
        let rows: Vec<Value> = slots
            .iter()
            .filter_map(|(s, y)| {
                let m = self.fitted(a, *s)?;
                Some(self.module_cmd(int(y, "iid"), &m, Some((aid, *s, y))))
            })
            .collect();
        json!({"_": "EquippedModulesModule", "modules": rows})
    }

    /// `own_progress`: the share of the ten modules whose installation is over.
    pub(super) fn own_progress(&self, a: &Value) -> f64 {
        let slots = a["slots"].as_object().into_iter().flatten();
        let done = slots.filter(|(_, y)| field(y, "install_end") <= self.now);
        done.count() as f64 / SLOTS as f64
    }

    fn progress_cmd(&mut self, aid: i64) -> Value {
        let a = self.get(aid);
        let done = self.own_progress(&a);
        let own = if self.mine(&a) { done } else { 0.0 };
        let mut rival = text(&a, "rival").to_string();
        let mut ahead = if rival.is_empty() {
            0.0
        } else {
            field(&a, "rival_progress")
        };
        if let Some((name, p)) = self.race_leader(&a).filter(|r| r.1 > ahead) {
            (rival, ahead) = (name, p);
        }
        let best = if done == 0.0 && rival.is_empty() {
            String::new()
        } else if done >= ahead {
            match self.st_name(&a) {
                n if n.is_empty() => self.clan_name(),
                n => n,
            }
        } else {
            rival
        };
        let ready =
            own >= 1.0 && text(&a, "state") == "vacant" && self.right("battle_station_build");
        json!({"_": "AsteroidProgressCommand", "battleStationId": aid, "ownProgress": own, "bestProgress": done.max(ahead),
               "ownClanName": self.clan_name(), "bestProgressClanName": best, "state": self.equipped(aid, &a),
               "buildButtonActive": ready})
    }

    /// `race_leader`: the first of the bot clans racing for the asteroid.
    fn race_leader(&self, a: &Value) -> Option<(String, f64)> {
        let mut first: Option<(String, f64)> = None;
        for (id, r) in a
            .get("race")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let n = r["modules"].as_array().map_or(0, Vec::len);
            let p = n as f64 / SLOTS as f64;
            if let Some(k) = id.parse().ok().and_then(|id| self.book.get(id))
                && p > first.as_ref().map_or(0.0, |f| f.1)
            {
                first = Some((text(k, "name").to_string(), p));
            }
        }
        first
    }

    fn ratings(&self, a: &Value) -> (i64, i64, i64) {
        let (mut attack, mut defence, mut repair) = (0.0, 0i64, 0.0);
        for (s, _) in Self::slots(a) {
            let Some(m) = self.fitted(a, s) else { continue };
            let md = self.cbs.md(text(&m, "loot"));
            defence += (field(&m, "hp") + field(&m, "shield")) as i64;
            if !text(md, "weapon").is_empty() {
                attack += self.cbs.damage(md, int(&m, "level"));
            }
            if let Some(row) = md.get("repair_sec").filter(|r| lo_save::truthy(r)) {
                repair += level_value(row, int(&m, "level"));
            }
        }
        (
            (attack / 1000.0).floor() as i64,
            defence.div_euclid(1000),
            repair as i64,
        )
    }

    fn status_cmd(&mut self, aid: i64) -> Value {
        let a = self.get(aid);
        let df = &a["deflector"];
        let (attack, defence, repair) = self.ratings(&a);
        let pct = |k: &str| self.booster_pct(&a, k).round_ties_even() as i64;
        json!({
            "_": "BattleStationStatusCommand", "mapAssetId": hub(aid), "battleStationId": aid,
            "battleStationName": self.cbs.name(aid), "deflectorShieldActive": flag(df, "on"),
            "deflectorShieldSeconds": int(df, "sec"), "deflectorShieldSecondsMax": self.cbs.d["deflector_max_sec"],
            "attackRating": attack, "defenceRating": defence, "repairRating": repair, "honorBoosterRating": pct("honor"),
            "experienceBoosterRating": pct("ep"), "damageBoosterRating": pct("damage"),
            "deflectorShieldRate": self.deflector_rate(&a, self.now) as i64,
            "repairPrice": self.cbs.d["emergency_repair"]["charge"], "equipment": self.equipped(aid, &a),
            "isOreTradeAvailable": true,
        })
    }

    /// `progress_msg` of an asteroid, `status_msg` of a station.
    pub(super) fn state_msg(&mut self, aid: i64, vacant: bool) -> Msg {
        if vacant {
            alone("AsteroidProgressCommand", self.progress_cmd(aid))
        } else {
            alone("BattleStationStatusCommand", self.status_cmd(aid))
        }
    }

    pub(super) fn building_ui(&mut self, aid: i64) -> Msg {
        let progress = self.progress_cmd(aid);
        let k = &self.cbs.d["build_min"];
        (
            "BattleStationBuildingUiInitializationCommand".into(),
            json!({"mapAssetId": hub(aid), "battleStationId": aid, "battleStationName": self.cbs.name(aid),
                   "progress": progress, "availableModules": self.available_cmd(), "buildTimeInMinutesMin": k[0],
                   "buildTimeInMinutesMax": k[1], "buildTimeInMinutesIncrement": k[2]}),
        )
    }

    pub(super) fn management_ui(&mut self, aid: i64) -> Msg {
        let a = self.get(aid);
        let state = self.status_cmd(aid);
        let k = &self.cbs.d["deflector_min"];
        (
            "BattleStationManagementUiInitializationCommand".into(),
            json!({"mapAssetId": hub(aid), "battleStationId": aid, "battleStationName": self.cbs.name(aid),
                   "clanName": self.st_name(&a), "faction": faction(self.st_faction(&a)), "state": state,
                   "availableModules": self.available_cmd(), "deflectorShieldMinutesMin": k[0], "deflectorShieldMinutesMax": k[1],
                   "deflectorShieldMinutesIncrement": k[2], "deflectorDeactivationPossible": flag(&a["deflector"], "on")}),
        )
    }

    pub(super) fn building_state(&mut self, aid: i64) -> Msg {
        let a = self.get(aid);
        let left = a.get("build_end").map_or(self.now, f) - self.now;
        (
            "BattleStationBuildingStateCommand".into(),
            json!({"mapAssetId": hub(aid), "battleStationId": aid, "battleStationName": self.cbs.name(aid),
                   "secondsLeft": (left as i64).max(0), "totalSeconds": int(&a, "build_sec"), "ownerClan": self.st_name(&a),
                   "affiliatedFaction": faction(self.st_faction(&a))}),
        )
    }

    /// `ui_msgs`: the window's data on approach; the client opens it itself on a click.
    pub(super) fn ui_msgs(&mut self, aid: i64) -> Vec<Msg> {
        let a = self.get(aid);
        if self.clan().is_none() {
            return vec![(
                "BattleStationNoClanUiInitializationCommand".into(),
                json!({"mapAssetId": hub(aid)}),
            )];
        }
        if text(&a, "owner") == "rival" {
            return Vec::new();
        }
        match text(&a, "state") {
            "building" => vec![self.building_state(aid)],
            "built" if self.mine(&a) => vec![self.management_ui(aid)],
            "built" => Vec::new(),
            _ => vec![self.building_ui(aid)],
        }
    }

    // ---- the structures

    /// `hub_stage`: the Hull's level above bit 16, the Deflector's below.
    fn hub_stage(&self, a: &Value) -> i64 {
        let level = |s: i64| {
            let m = self.fitted(a, s);
            m.map_or(0, |m| int(&m, "level").clamp(0, 15))
        };
        (level(HULL) << 16) | level(DEFLECTOR)
    }

    /// `map_assets`: the asteroid, or the station's centre and satellites: entity, kind, whether it is a wreck, message.
    fn map_assets(&mut self, aid: i64) -> Vec<(i64, i64, bool, Msg)> {
        let cbs = self.cbs;
        let a = self.get(aid);
        let state = text(&a, "state");
        if state != "built" {
            let look = Look {
                asset: hub(aid),
                kind: ASTEROID,
                at: cbs.place(aid, HULL),
                name: cbs.name(aid),
                design: 1,
                stage: 0,
                clan: (0, String::new()),
                faction: 0,
                relation: 0,
            };
            let mut cmd = look.cmd();
            if state == "building" {
                cmd.1["modifier"] = json!([Self::construction_modifier(aid)]);
            }
            return vec![(hub(aid), ASTEROID, false, cmd)];
        }
        let rival = text(&a, "owner") == "rival";
        let clan = if rival {
            let tag: String = text(&a, "rival").chars().take(3).collect();
            (9000 + aid, tag.to_uppercase())
        } else {
            let k = self.st_clan(&a);
            k.map_or((0, String::new()), |k| {
                (int(k, "id"), text(k, "tag").to_string())
            })
        };
        let company = if rival {
            int(&a, "rival_company")
        } else {
            self.st_faction(&a)
        };
        let relation = self.diplomacy(&a);
        let name = if rival {
            text(&a, "rival").to_string()
        } else {
            self.st_name(&a)
        };
        let centre = Look {
            asset: hub(aid),
            kind: BATTLESTATION,
            at: cbs.place(aid, HULL),
            name: &name,
            design: 1,
            stage: self.hub_stage(&a),
            clan: clan.clone(),
            faction: company,
            relation,
        };
        let mut out = vec![(hub(aid), BATTLESTATION, false, centre.cmd())];
        let mut slots = Self::slots(&a);
        slots.sort_by_key(|(s, _)| *s);
        for (s, _) in slots.into_iter().filter(|(s, _)| *s > DEFLECTOR) {
            let Some(m) = self.fitted(&a, s) else {
                continue;
            };
            let md = cbs.md(text(&m, "loot"));
            let wreck = field(&m, "hp") <= 0.0;
            let look = Look {
                asset: asset_id(aid, s),
                kind: SATELLITE,
                at: cbs.place(aid, s),
                name: if wreck { "wreck" } else { text(md, "code") },
                design: if wreck { 0 } else { int(md, "design") },
                stage: int(&m, "level"),
                clan: clan.clone(),
                faction: company,
                relation,
            };
            out.push((look.asset, SATELLITE, look.design == 0, look.cmd()));
        }
        let df = &a["deflector"];
        let shielded = self.shielded(&a);
        let down = (field(df, "closed_until") - self.now).ceil() as i64;
        for (uid, kind, wreck, cmd) in &mut out {
            if *wreck {
                continue;
            }
            if shielded {
                cmd.1["modifier"] = json!([modifier(*uid, 34, true, int(df, "sec"))]);
            } else if *kind == BATTLESTATION && down > 0 {
                cmd.1["modifier"] = json!([modifier(*uid, 35, true, down)]);
            }
        }
        out
    }

    pub(super) fn construction_modifier(aid: i64) -> Value {
        modifier(hub(aid), 37, true, 0)
    }

    /// `deflector_visuals`: the shield or its downtime on what this client shows.
    pub(super) fn deflector_visuals(&mut self, aid: i64) -> Vec<Msg> {
        let a = self.get(aid);
        let shown: Vec<i64> = self.view.shown.iter().map(|s| s.0).collect();
        let assets = self.map_assets(aid);
        let assets = assets
            .iter()
            .filter(|(uid, _, wreck, _)| !wreck && shown.contains(uid));
        let msg = |v: Value| ("VisualModifierCommand".to_string(), v);
        let (df, centre) = (&a["deflector"], hub(aid));
        let here = shown.contains(&centre);
        if self.shielded(&a) {
            // the downtime's timer goes first: it would take the shield's own with it
            let off = here.then(|| msg(modifier(centre, 35, false, 0)));
            let on = assets.map(|(uid, ..)| msg(modifier(*uid, 34, true, int(df, "sec"))));
            return off.into_iter().chain(on).collect();
        }
        let mut msgs: Vec<Msg> = assets
            .map(|(uid, ..)| msg(modifier(*uid, 34, false, 0)))
            .collect();
        let down = ((field(df, "closed_until") - self.now).ceil() as i64).max(0);
        if here {
            msgs.push(msg(modifier(centre, 35, down > 0, down)));
        }
        msgs
    }

    fn removed(uid: i64, kind: i64) -> Msg {
        (
            "AssetRemoveCommand".into(),
            json!({"assetType": asset_type(kind), "uid": uid}),
        )
    }

    /// `attach`: a map begins; the client already dropped the previous one's structures.
    pub fn attach(&mut self, map: i64) -> Vec<Msg> {
        self.view.near = None;
        self.view.shown.clear();
        self.view.seen.clear();
        for aid in self.ids() {
            self.saw(aid);
        }
        let cbs = self.cbs;
        let mut msgs = Vec::new();
        for r in cbs.on(map) {
            msgs.extend(self.show(r.uid));
        }
        msgs
    }

    fn show(&mut self, aid: i64) -> Vec<Msg> {
        let assets = self.map_assets(aid);
        let shown = assets.iter().map(|(uid, kind, ..)| (*uid, *kind));
        self.view.shown.extend(shown);
        assets.into_iter().map(|a| a.3).collect()
    }

    pub(super) fn refresh_assets(&mut self, aid: i64) -> Vec<Msg> {
        let own = |uid: i64| (hub(aid)..hub(aid) + 100).contains(&uid);
        let old = self.view.shown.iter().filter(|s| own(s.0));
        let mut msgs: Vec<Msg> = old.map(|(uid, kind)| Self::removed(*uid, *kind)).collect();
        self.view.shown.retain(|s| !own(s.0));
        msgs.extend(self.show(aid));
        msgs
    }

    /// `info_cmd`: a structure's hull and shield bar.
    pub(super) fn info_cmd(&mut self, aid: i64, slot: i64) -> Option<Msg> {
        let a = self.get(aid);
        let m = self.fitted(&a, slot)?;
        let (full, shield) = self.cbs.full(&m);
        let centre = slot <= DEFLECTOR;
        Some((
            "AssetInfoCommand".into(),
            json!({
                "assetId": asset_id(aid, slot), "type": asset_type(if centre { BATTLESTATION } else { SATELLITE }),
                "designId": if centre { 1 } else { int(self.cbs.md(text(&m, "loot")), "design") },
                "expansionStage": if centre { self.hub_stage(&a) } else { int(&m, "level") }, "hitpoints": int(&m, "hp"),
                "maxHitpoints": full, "shielded": shield > 0, "shieldEnergy": int(&m, "shield"), "maxShieldEnergy": shield,
            }),
        ))
    }

    /// Repairs and raids update a structure without taking the pilot's target away: `AssetInfoCommand` would select it.
    pub fn background(&self, msgs: Vec<Msg>) -> Vec<Msg> {
        let target = self.here.and_then(|h| h.target);
        let quiet = |(n, v): Msg| {
            if n != "AssetInfoCommand" || v["assetId"].as_i64() == target {
                return (n, v);
            }
            let bar = json!({"assetId": v["assetId"], "hitpointsNow": v["hitpoints"], "hitpointsMax": v["maxHitpoints"]});
            ("AttackHitAssetCommand".to_string(), bar)
        };
        msgs.into_iter().map(quiet).collect()
    }

    // ---- the star map

    /// `login_replace`: the star map's stations as they are now.
    pub fn starmap(&mut self, template: &Value) -> Msg {
        self.view.star = Some(template.clone());
        let mut v = template.clone();
        let cbs = self.cbs;
        for s in v["stations"].as_array_mut().into_iter().flatten() {
            let Some(r) = cbs
                .asteroids
                .iter()
                .find(|r| s["asteroidName"] == r.name.as_str())
            else {
                continue;
            };
            let a = self.get(r.uid);
            s["lastChangedTimestamp"] = json!(0);
            if !matches!(text(&a, "state"), "built" | "building") {
                continue;
            }
            let rival = text(&a, "owner") == "rival";
            s["status"] = json!(if self.mine(&a) {
                OWN
            } else if self.diplomacy(&a) == 3 {
                HOSTILE
            } else {
                NEUTRAL
            });
            s["clanName"] = if rival {
                a["rival"].clone()
            } else {
                json!(self.st_name(&a))
            };
            s["owningFaction"] = faction(if rival {
                int(&a, "rival_company")
            } else {
                self.st_faction(&a)
            });
            let since = a.get("founded").map_or(self.now, f);
            s["lastChangedTimestamp"] = json!((since * 1000.0) as i64);
        }
        v["currentServerTimestamp"] = json!((self.now * 1000.0) as i64);
        if let Some(o) = v.as_object_mut() {
            o.shift_remove("_m");
        }
        ("StarmapStationCommand".into(), v)
    }

    pub(super) fn starmap_msgs(&mut self) -> Vec<Msg> {
        match self.view.star.clone() {
            Some(t) if self.here.is_some() => vec![self.starmap(&t)],
            _ => Vec::new(),
        }
    }

    // ---- the clan window

    /// `clan_info`: the stations' page.
    pub fn clan_info(&mut self) -> Msg {
        let now = self.now;
        let id = self.clan().map_or(0, |k| int(k, "id"));
        let stats = self.ledger(Some(id), "cbs_stats", "stats", json!({}));
        let stats = stats.map_or(json!({}), |s| s.clone());
        let mut ids = self.ids();
        ids.sort_unstable();
        let mut rows = Vec::new();
        let mut longest = int(&stats, "longest_sec");
        for aid in ids {
            let a = self.get(aid);
            let built = text(&a, "state") == "built";
            if !self.mine(&a) || !(built || text(&a, "state") == "building") {
                continue;
            }
            if built {
                longest = longest.max((now - a.get("founded").map_or(now, f)) as i64);
            }
            let df = &a["deflector"];
            let left = |v: &Value, k: &str| ((field(v, k) - now) as i64).max(0);
            rows.push(json!({
                "_": "BattleStationOverviewInfoCommand", "stationName": self.cbs.name(aid),
                "xpBonus": self.booster_pct(&a, "ep"), "timerCounter": if built { 0 } else { left(&a, "build_end") },
                "deflectorDownTime": left(df, "closed_until"), "damageBonus": self.booster_pct(&a, "damage"),
                "defStatus": flag(df, "on"), "hasDeflectorModul": a["slots"].get("1").is_some(),
                "deflectorIsActive": flag(df, "on"), "deflectorTime": int(df, "sec"),
                "allModuleCount": a["slots"].as_object().map_or(0, Map::len), "mapName": self.map_name(aid),
                "buildCompleted": built, "maxAmountOfModule": SLOTS, "honourBonus": self.booster_pct(&a, "honor"),
                "stationId": aid,
            }));
        }
        (
            "ClanBattleStationInfoCommand".into(),
            json!({"stationOwnedLongestTime": longest.to_string(), "maxStationAtOnce": int(&stats, "max_count"),
                   "destroyedStations": int(&stats, "demolished"), "stations": rows.len(), "allStations": int(&stats, "all"),
                   "battleStationOverviewInfoCommands": rows}),
        )
    }

    /// `history_row`: every value as a text, the levels from 1.
    fn history_row(&self, e: &Value) -> Value {
        let mut e = e.clone();
        let v: Value = serde_json::from_str(text(&e, "values")).unwrap_or(json!({}));
        let as_text = |k: &str, x: &Value| match x {
            Value::Number(n) if k.ends_with("Level") => {
                ((n.as_f64().unwrap_or(0.0)) as i64 + 1).to_string()
            }
            Value::String(s) => s.clone(),
            x => x.to_string(),
        };
        let values = v.as_object().into_iter().flatten();
        let values: Map<String, Value> = values
            .map(|(k, x)| (k.clone(), json!(as_text(k, x))))
            .collect();
        e["values"] = json!(pyjson::dumps(&Value::Object(values)));
        if USER_KINDS.contains(&text(&e, "type")) && text(&e, "userName").is_empty() {
            e["userName"] = self.p.d["pilot"]["userName"].clone();
        }
        e["_"] = json!("BattleStationHistoryInfoCommand");
        e
    }

    /// `history`: twenty lines of the log.
    pub fn history(&mut self, start: i64) -> Msg {
        let log = self.ledger(None, "cbs_log", "daily", json!([]));
        let log = log.and_then(|l| l.as_array().cloned()).unwrap_or_default();
        let page = log.iter().skip(start.max(0) as usize).take(20);
        let rows: Vec<Value> = page.map(|e| self.history_row(e)).collect();
        (
            "BattleStationHistoryListCommand".into(),
            json!({"commandList": rows, "startIndex": start, "total": log.len()}),
        )
    }
}
