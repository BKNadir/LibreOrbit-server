//! Achievements and titles (`achievement.py`): the profile's counters, the sync computed from the profile (level,
//! P.E.T. level, 3D view, equipped items), the completion levels and the client's list.
//!
//! Game events (`Profile::ach`) advance the conditions of their class; the completed levels are announced.

use crate::bundles::Msg;
use crate::items::ItemData;
use chrono::Datelike;
use lo_core::settings::truthy;
use lo_data::GameData;
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::sync::RwLock;

/// Condition class -> the events that advance it (`KINDS`).
const KINDS: [(&str, &[&str]); 41] = [
    ("Currency", &["gain"]),
    ("AvatarTypeKill", &["kill"]),
    ("NpcTypeDestroyed", &["kill"]),
    ("Collect", &["box"]),
    ("AssetCollect", &["box_ammo"]),
    ("Quest", &["quest"]),
    ("QuestDeathless", &["quest"]),
    ("QuestSelection", &["quest"]),
    ("DiscoverMaps", &["map"]),
    ("Gatejumps", &["jump"]),
    ("Distance", &["distance"]),
    ("AmmoShots", &["shot"]),
    ("Damage", &["damage"]),
    ("Playtime", &["minute"]),
    ("PlaytimeOnEnemyMap", &["minute"]),
    ("MapTypeCheck", &["minute"]),
    ("DroneFormationChange", &["formation"]),
    ("DroneFormationDroneAmount", &["formation"]),
    ("EquipItem", &["equip"]),
    ("GalaxyGateDone", &["gate"]),
    ("Destruction", &["death"]),
    ("KilledByAvatarType", &["death"]),
    ("Level", &["level", "pet_level"]),
    ("AbilityType", &["ability"]),
    ("LaserTypeUsage", &["laser_types"]),
    ("TutorialFinished", &["tutorial"]),
    ("PlayerCloaked", &["cloak_minute"]),
    ("ChainImpulse", &["chain_kill"]),
    ("LevelAbsolute", &["season_level"]),
    ("Dispatch", &["dispatch"]),
    ("NPCSelectionKill", &["kill"]),
    ("EventScore", &["event_score"]),
    ("BuildRecipe", &["assembly_collect"]),
    ("TriggerMine", &["shot"]),
    ("CollectPackage", &["package"]),
    ("ClearGalaxyGateWave", &["gate_wave"]),
    ("Uses3D", &["display"]),
    ("EggTriggerCount", &["egg"]),
    ("PublicWorldBossCondition", &["wb_heal", "wb_damage"]),
    ("Influence", &["influence"]),
    ("TeamDeathMatchKill", &["tdm_kill"]),
];
/// Event groups always open (`ALWAYS_GROUPS`).
const ALWAYS_GROUPS: [&str; 2] = ["EVENT_ETERNALGATE", "EVENT_SECRET"];
/// The number of `nextAchievements` rows (`NEXT`).
const NEXT: usize = 7;
/// Event titles outside the table: 2000 + crc32 % 30000.
const EVENT_TITLE_BASE: i64 = 2000;

/// Conditions the server decides (`SERVER_SIDE`): achievement -> event.
const SERVER_SIDE: [(&str, &str); 4] = [
    ("achievement_monthlyranking-general", "monthly_general"),
    ("achievement_monthlyranking-pilot", "monthly_pilot"),
    ("achievement_event_eternalgate-champion", "record_ebl"),
    (
        "achievement_event_gauntletofplutus-champion",
        "record_plutus",
    ),
];

/// An event's arguments (`**kw`).
pub type Kw = Map<String, Value>;

/// How an event advances a condition.
enum Step {
    Add(i64),
    Set(i64),
    Max(i64),
    /// An element of the condition's set.
    Item(String),
    /// The set's present state.
    Window(Vec<Value>),
    /// The events of the last seconds.
    Times(f64),
}

pub struct Achievement {
    ach: Map<String, Value>,
    titles: Map<String, Value>,
    /// id -> title key (the inverse of `TITLES`, and the event titles computed at runtime).
    title_keys: Map<String, Value>,
    /// The running events' achievement groups (`ACTIVE_EVENTS`).
    active: RwLock<BTreeSet<String>>,
}

fn int(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_f64().map(|f| f as i64))
        .unwrap_or(0)
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// An event's arguments from a JSON object.
fn kw(v: Value) -> Kw {
    v.as_object().cloned().unwrap_or_default()
}

/// A value's text (`str`).
fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

/// `ship_icons`: the names the client's `ShipIcon` may have for an alien.
pub(crate) fn ship_icons(name: &str) -> Vec<String> {
    let words: Vec<String> = name
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| match w.to_ascii_lowercase().as_str() {
            "boss" => "BOSS".to_string(),
            _ => w.to_string(),
        })
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let exact = words.join("_");
    let upper = exact.to_ascii_uppercase();
    let mut out = vec![exact, upper.clone()];
    if upper == "FRIGHTFUL_CURCUBITOR" {
        out.push("BOSS_FRIGHTFUL_CURCUBITOR".to_string());
    }
    out
}

/// `param(c, k)`: a condition's parameter list.
fn param<'a>(c: &'a Value, k: &str) -> &'a [Value] {
    c.get("parameters")
        .and_then(|p| p.get(k))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn now_text(now: f64) -> String {
    lo_core::pytime::from_timestamp(now)
        .map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

impl Achievement {
    pub fn load(data: &GameData) -> Result<Achievement, String> {
        let d = data
            .raw("achievements.json")
            .map_err(|e| format!("achievements.json: {e}"))?;
        let titles = d["titles"].as_object().cloned().unwrap_or_default();
        let mut title_keys = Map::new();
        for (k, v) in &titles {
            if let Some(id) = v.as_i64() {
                title_keys.insert(id.to_string(), json!(k));
            }
        }
        Ok(Achievement {
            ach: d["achievements"].as_object().cloned().unwrap_or_default(),
            titles,
            title_keys,
            active: RwLock::default(),
        })
    }

    /// `in_season`: event and Season Pass achievements only while their event is open; the calendar-less ones always.
    fn in_season(&self, a: &Value) -> bool {
        let group = a["group"].as_str().unwrap_or("");
        let seasonal = group.starts_with("EVENT_")
            || group.starts_with("SEASONPASS")
            || a.get("event").is_some_and(|e| !e.is_null());
        let active = self.active.read().unwrap_or_else(|e| e.into_inner());
        !seasonal
            || ALWAYS_GROUPS.contains(&group)
            || active.contains(group)
            || a.get("event")
                .and_then(Value::as_str)
                .is_some_and(|e| active.contains(e))
    }

    /// The calendar's active achievement groups (`set_events`).
    pub fn set_events(&self, groups: BTreeSet<String>) {
        *self.active.write().unwrap_or_else(|e| e.into_inner()) = groups;
    }

    fn state(p: &mut Profile) -> &mut Map<String, Value> {
        if p.d.get("achievements").is_none() {
            p.d["achievements"] = json!({"score": {}, "set": {}, "level": {}, "date": {},
                                          "titles": [], "title": -1});
        }
        let st = p.d["achievements"].as_object_mut().expect("achievements");
        for k in ["score", "set", "level", "date"] {
            if st.get(k).and_then(Value::as_object).is_none() {
                st.insert(k.to_string(), json!({}));
            }
        }
        if st.get("titles").and_then(Value::as_array).is_none() {
            st.insert("titles".into(), json!([]));
        }
        if st.get("title").is_none() {
            st.insert("title".into(), json!(-1));
        }
        st
    }

    fn level(p: &Profile, aid: &str) -> i64 {
        p.d["achievements"]["level"].get(aid).map(int).unwrap_or(0)
    }

    fn current<'a>(&'a self, p: &Profile, aid: &str) -> Option<&'a Value> {
        let a = self.ach.get(aid)?;
        let lv = Self::level(p, aid);
        a["levels"].as_array()?.get(lv as usize)
    }

    fn target(c: &Value) -> i64 {
        if let Some(set) = c.get("set").and_then(Value::as_array) {
            return set.len() as i64;
        }
        c.get("value").map(int).unwrap_or(1)
    }

    fn score(&self, p: &Profile, aid: &str, c: Option<&Value>) -> i64 {
        if let Some(c) = c
            && let Some(set) = c.get("set").and_then(Value::as_array)
        {
            let have: Vec<&Value> = p.d["achievements"]["set"]
                .get(aid)
                .and_then(Value::as_array)
                .map(|a| a.iter().collect())
                .unwrap_or_default();
            return set.iter().filter(|v| have.contains(v)).count() as i64;
        }
        p.d["achievements"]["score"].get(aid).map(int).unwrap_or(0)
    }

    fn met(&self, p: &Profile, aid: &str, c: Option<&Value>) -> bool {
        let Some(c) = c else { return false };
        let class = c["class_name"].as_str().unwrap_or("");
        let server_side = SERVER_SIDE.iter().any(|(a, _)| *a == aid);
        if class.is_empty() || (class == "IgnoredCondition" && !server_side) {
            return false;
        }
        let s = self.score(p, aid, Some(c));
        if c.get("operator").and_then(Value::as_str) == Some(">") {
            s > Self::target(c)
        } else {
            s >= Self::target(c)
        }
    }

    /// `measure`: how this event advances the condition.
    fn measure(&self, c: &Value, kind: &str, kw: &Kw, now: f64) -> Option<Step> {
        let n = |k: &str| kw.get(k).and_then(num).unwrap_or(0.0) as i64;
        let text = |k: &str| kw.get(k).and_then(Value::as_str);
        // whether the condition's list `k` holds this text (`str(x) in param(c, k)`)
        let has = |k: &str, x: &str| param(c, k).iter().any(|v| v.as_str() == Some(x));
        let one = |ok: bool| ok.then_some(Step::Add(1));
        let named = |k: &str, arg: &str| one(text(arg).is_some_and(|x| has(k, x)));
        let is = |k: &str| kw.get(k).is_some_and(truthy);
        let avatar = text("avatar").unwrap_or("NPC");
        let npc = kw.get("npc").map(plain).unwrap_or_default();
        let incident = c.get("incident").and_then(Value::as_str);
        let id_ok = param(c, "id").is_empty() || has("id", &npc);
        match c["class_name"].as_str().unwrap_or("") {
            "IgnoredCondition" => one(true),
            "Currency" => {
                let field = match param(c, "currencyType").first().and_then(Value::as_str) {
                    Some("CREDITS") => "credits",
                    Some("URIDIUM") => "uridium",
                    Some("EXPERIENCE") => "ep",
                    Some("HONOUR") => "honor",
                    _ => return None,
                };
                (n(field) > 0).then(|| Step::Add(n(field)))
            }
            "AvatarTypeKill" => {
                let inner = c.get("ic").and_then(Value::as_array);
                let inner_ok = inner
                    .into_iter()
                    .flatten()
                    .all(|i| i["class_name"] == "InRadiation" && is("radiation"));
                one(has("avatar", avatar) && id_ok && inner_ok)
            }
            "NpcTypeDestroyed" => (avatar == "NPC").then_some(Step::Item(npc)),
            "Collect" => one(text("tip").is_some_and(|t| has("boxType", t))
                && (!has("avatar", "PET") || is("pet"))),
            "AssetCollect" => text("weapon")
                .is_some_and(|w| has("assetType", w))
                .then(|| Step::Add(n("count"))),
            "Quest"
            | "QuestDeathless"
            | "Gatejumps"
            | "PlayerCloaked"
            | "ChainImpulse"
            | "DroneFormationChange"
            | "TeamDeathMatchKill" => one(true),
            "QuestSelection" => Some(Step::Item(kw.get("id").map(plain)?)),
            "DiscoverMaps" => Some(Step::Item(kw.get("map").map(plain)?)),
            "Influence" => (n("points") != 0).then(|| Step::Add(n("points"))),
            "Distance" | "Damage" => (n("count") >= 1).then(|| Step::Add(n("count"))),
            "AmmoShots" => text("weapon")
                .is_some_and(|w| has("weaponType", w))
                .then(|| {
                    Step::Add(if kw.contains_key("count") {
                        n("count")
                    } else {
                        1
                    })
                }),
            "Playtime" => one(!has("avatar", "PET") || is("pet")),
            "PlaytimeOnEnemyMap" => one(is("enemy_map")),
            "MapTypeCheck" => one(is("pvp_map") && has("mapType", "PVP")),
            "DroneFormationDroneAmount" => Some(Step::Set(n("drone"))),
            "EquipItem" => {
                let items = kw.get("items").and_then(Value::as_array);
                items
                    .into_iter()
                    .flatten()
                    .any(|i| param(c, "item").contains(i))
                    .then_some(Step::Set(1))
            }
            "LaserTypeUsage" => {
                let items = kw.get("items").and_then(Value::as_array);
                Some(Step::Window(
                    items
                        .into_iter()
                        .flatten()
                        .map(|i| json!(plain(i)))
                        .collect(),
                ))
            }
            "TutorialFinished" => Some(Step::Set(1)),
            "AbilityType" => named("abilityType", "type"),
            "GalaxyGateDone" => named("galaxyGateType", "type"),
            "Destruction" => named("reason", "reason"),
            "KilledByAvatarType" => {
                one(kw.get("npc").is_some_and(|v| !v.is_null()) && has("avatar", "NPC") && id_ok)
            }
            "Level" if incident == Some("LEVEL") => {
                let who = if kind == "level" { "PLAYER" } else { "PET" };
                has("avatar", who).then(|| Step::Set(n("value")))
            }
            "LevelAbsolute" => (incident == text("group")).then(|| Step::Set(n("value"))),
            "Dispatch" => one(incident == text("incident")),
            "NPCSelectionKill" => one(avatar == "NPC"
                && ship_icons(text("name").unwrap_or(""))
                    .iter()
                    .any(|i| has("npcType", i))),
            "EventScore" => (text("event").is_some_and(|e| has("event", e))
                && incident == Some("EVENT_SCORE"))
            .then(|| Step::Set(n("value"))),
            "BuildRecipe" => text("recipe").is_some_and(|r| has("recipeId", r)).then(|| {
                Step::Add(if kw.contains_key("count") {
                    n("count")
                } else {
                    1
                })
            }),
            "TriggerMine" => {
                let limit = param(c, "timeLimit")
                    .iter()
                    .find(|t| t.is_object())
                    .and_then(|t| num(&t["time"]))
                    .unwrap_or(0.0);
                text("weapon")
                    .is_some_and(|w| has("weaponType", w))
                    .then_some(Step::Times(limit))
            }
            "CollectPackage" => named("packageId", "package"),
            "ClearGalaxyGateWave" => text("type")
                .is_some_and(|t| has("galaxyGateType", t))
                .then(|| Step::Max(n("wave"))),
            "Uses3D" => (kw.get("use2d") == Some(&json!(false))).then_some(Step::Set(1)),
            "EggTriggerCount" => named("eggTriggerType", "type"),
            "PublicWorldBossCondition" => {
                let title = c.get("title").and_then(Value::as_str).unwrap_or("");
                let want = if title.contains("recoverhp") {
                    "wb_heal"
                } else {
                    "wb_damage"
                };
                let year = format!("_{}", self.boss_edition(now));
                (kind == want && incident.is_some_and(|i| i.ends_with(&year)) && n("count") > 0)
                    .then(|| Step::Add(n("count")))
            }
            _ => None,
        }
    }

    /// The World Boss edition whose achievements count: this year's, or the newest the client has before it (`wb_edition`).
    fn boss_edition(&self, now: f64) -> i32 {
        let year = lo_core::pytime::from_timestamp(now).map_or(0, |t| t.year());
        self.ach
            .values()
            .flat_map(|a| a["levels"].as_array().into_iter().flatten())
            .filter(|c| c["class_name"] == "PublicWorldBossCondition")
            .filter_map(|c| c["incident"].as_str()?.rsplit('_').next()?.parse().ok())
            .filter(|y| *y <= year)
            .max()
            .unwrap_or(year)
    }

    /// The period of an achievement whose progress is not carried over to the next event (`period_reset`): its counters start again.
    fn reset_period(&self, p: &mut Profile, aid: &str, period: i64) {
        let st = Self::state(p);
        if st.get("period").and_then(Value::as_object).is_none() {
            st.insert("period".into(), json!({}));
        }
        if st["period"].get(aid).and_then(Value::as_i64) != Some(period) {
            st["period"][aid] = json!(period);
            st["score"][aid] = json!(0);
            if let Some(set) = st["set"].as_object_mut() {
                set.shift_remove(aid);
            }
        }
    }

    /// `event`: the counters and the completed levels -> the achievements advanced and their client notices
    /// (`0|A|ACG|<achievement>_<grade>|<count>`). `period`: an event's current start, for the achievements that restart with it.
    #[allow(clippy::too_many_arguments)]
    pub fn event(
        &self,
        kind: &str,
        kw: &Kw,
        p: &mut Profile,
        now: f64,
        period: &dyn Fn(&str) -> i64,
        log: &dyn Fn(&str),
    ) -> (Vec<(String, i64)>, Vec<Msg>) {
        let date = json!(now_text(now));
        if kind == "death" {
            self.reset_on_death(p, &date);
        }
        let mut changed: Vec<String> = Vec::new();
        for (aid, a) in &self.ach {
            let Some(c) = self.current(p, aid) else {
                continue;
            };
            let class = c["class_name"].as_str().unwrap_or("");
            let server_side = SERVER_SIDE.iter().find(|(x, _)| x == aid);
            let wanted = match server_side {
                Some((_, k)) => *k == kind,
                None => KINDS
                    .iter()
                    .any(|(x, kinds)| *x == class && kinds.contains(&kind)),
            };
            if !wanted
                || !a.get("enabled").is_some_and(truthy)
                || (server_side.is_none() && !self.in_season(a))
            {
                continue;
            }
            let Some(step) = self.measure(c, kind, kw, now) else {
                continue;
            };
            if let Some(ev) = a.get("period_reset").and_then(Value::as_str) {
                self.reset_period(p, aid, period(ev));
            }
            if Self::apply(p, aid, c, step, now) {
                Self::state(p)["date"][aid.as_str()] = date.clone();
                changed.push(aid.clone());
            }
        }
        if !changed.is_empty() {
            p.mark_dirty();
        }
        self.advance(&changed, p, now, log)
    }

    /// Applies one step to the counters -> whether they changed.
    fn apply(p: &mut Profile, aid: &str, c: &Value, step: Step, now: f64) -> bool {
        let st = Self::state(p);
        let old = st["score"].get(aid).map(int);
        match step {
            Step::Add(v) => st["score"][aid] = json!(old.unwrap_or(0) + v),
            Step::Set(v) if old == Some(v) => return false,
            Step::Max(v) if v <= old.unwrap_or(0) => return false,
            Step::Set(v) | Step::Max(v) => st["score"][aid] = json!(v),
            Step::Times(limit) => {
                if st.get("time").and_then(Value::as_object).is_none() {
                    st.insert("time".into(), json!({}));
                }
                let mut times: Vec<f64> = st["time"][aid]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(num)
                    .filter(|x| now - x < limit)
                    .collect();
                times.push(now);
                st["time"][aid] = json!(times);
                st["score"][aid] = json!(times.len());
            }
            Step::Window(v) => {
                let set = c.get("set").and_then(Value::as_array);
                let mut cur: Vec<Value> = set
                    .into_iter()
                    .flatten()
                    .filter(|x| v.contains(x))
                    .cloned()
                    .collect();
                cur.sort_by_key(plain);
                if st["set"].get(aid) == Some(&json!(cur)) {
                    return false;
                }
                st["set"][aid] = json!(cur);
            }
            Step::Item(v) => {
                let v = json!(v);
                let set = c.get("set").and_then(Value::as_array);
                if !set.is_some_and(|s| s.contains(&v)) {
                    return false;
                }
                if st["set"].get(aid).and_then(Value::as_array).is_none() {
                    st["set"][aid] = json!([]);
                }
                let have = st["set"][aid].as_array_mut().expect("set");
                if have.contains(&v) {
                    return false;
                }
                have.push(v);
            }
        }
        true
    }

    /// The conditions to meet without dying start over.
    fn reset_on_death(&self, p: &mut Profile, date: &Value) {
        for aid in self.ach.keys() {
            let Some(c) = self.current(p, aid) else {
                continue;
            };
            if !c.get("reset_on_death").is_some_and(truthy) {
                continue;
            }
            let st = Self::state(p);
            let begun = st["score"].get(aid).is_some_and(truthy)
                || st.get("time").and_then(|t| t.get(aid)).is_some_and(truthy);
            if begun {
                st["score"][aid.as_str()] = json!(0);
                if let Some(t) = st.get_mut("time").and_then(Value::as_object_mut) {
                    t.shift_remove(aid);
                }
                st["date"][aid.as_str()] = date.clone();
                p.mark_dirty();
            }
        }
    }

    /// `advance`: the levels whose condition holds and their titles (`legacy` notices are held while the map is not
    /// loaded; the completion logs are written). Returns the completed levels and their `0|A|ACG` notices.
    fn advance(
        &self,
        aids: &[String],
        p: &mut Profile,
        now: f64,
        log: &dyn Fn(&str),
    ) -> (Vec<(String, i64)>, Vec<Msg>) {
        let mut done = Vec::new();
        let mut msgs = Vec::new();
        let mut todo: Vec<String> = aids.to_vec();
        while !todo.is_empty() {
            let aid = todo.remove(0);
            loop {
                let c = self.current(p, &aid).cloned();
                if !self.met(p, &aid, c.as_ref()) {
                    break;
                }
                let Some(c) = c else { break };
                let lv = Self::level(p, &aid) + 1;
                let date = now_text(now);
                {
                    let st = Self::state(p);
                    st["level"][aid.as_str()] = json!(lv);
                    st["date"][aid.as_str()] = json!(date);
                    if let Some(title) = c.get("title").and_then(Value::as_str) {
                        let titles = st["titles"].as_array_mut().expect("titles");
                        if !titles.iter().any(|t| t.as_str() == Some(title)) {
                            titles.push(json!(title));
                        }
                    }
                }
                p.mark_dirty();
                let points = c.get("points").map(int).unwrap_or(0);
                let title = c
                    .get("title")
                    .and_then(Value::as_str)
                    .map(|t| format!(", unvan {t}"))
                    .unwrap_or_default();
                log(&format!(
                    "   achievement: {aid} level {lv} (+{points} points{title})"
                ));
                // the client looks the text and icon up by the XML's grade (`advance` in achievement.py)
                let grade = c.get("grade").map(int).unwrap_or(lv);
                msgs.push((
                    "LegacyModule".to_string(),
                    json!({"message": format!("0|A|ACG|{aid}_{grade}|{}", Self::target(&c))}),
                ));
                done.push((aid.clone(), lv));
                for meta in self.metas(&aid) {
                    Self::state(p)["score"][meta.as_str()] = json!(lv);
                    todo.push(meta);
                }
            }
        }
        (done, msgs)
    }

    /// The achievements that count this one's level (`METAS`).
    fn metas(&self, aid: &str) -> Vec<String> {
        let refers = |c: &Value| {
            c["class_name"] == "MetaAchievement"
                && param(c, "achievementId")
                    .iter()
                    .any(|r| r.as_str() == Some(aid))
        };
        self.ach
            .iter()
            .filter(|(_, a)| a.get("enabled").is_some_and(truthy))
            .filter(|(_, a)| a["levels"].as_array().into_iter().flatten().any(refers))
            .map(|(k, _)| k.clone())
            .collect()
    }

    fn info(&self, p: &Profile, aid: &str, level: i64, score: i64) -> Value {
        json!({"_": "AchievementInfoCommand",
               "lastUpdate": p.d["achievements"]["date"].get(aid).cloned().unwrap_or(json!("")),
               "achievementId": aid, "level": level, "score": score})
    }

    /// `list_cmd`: completed, running, the seven next and the titles.
    fn list_cmd(&self, p: &Profile) -> Msg {
        let mut done = Vec::new();
        let mut running: Vec<(f64, Value)> = Vec::new();
        for (aid, a) in &self.ach {
            if !a.get("enabled").is_some_and(lo_core::settings::truthy) {
                continue;
            }
            let lv = Self::level(p, aid);
            if lv > 0
                && let Some(c) = a["levels"].as_array().and_then(|l| l.get(lv as usize - 1))
            {
                done.push(self.info(p, aid, lv, Self::target(c)));
            }
            if let Some(c) = self.current(p, aid)
                && c["class_name"].as_str().is_some_and(|s| !s.is_empty())
            {
                let s = self.score(p, aid, Some(c));
                if s > 0 {
                    let ratio = s as f64 / Self::target(c).max(1) as f64;
                    running.push((ratio, self.info(p, aid, lv + 1, s)));
                }
            }
        }
        running.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let next: Vec<Value> = running.iter().take(NEXT).map(|(_, v)| v.clone()).collect();
        let titles: Vec<Value> = p.d["achievements"]["titles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|k| {
                self.titles
                    .get(k)
                    .and_then(Value::as_i64)
                    .map(|id| json!({"_": "AchievementTitleCommand", "key": k, "id": id}))
            })
            .collect();
        (
            "AchievementListCommand".to_string(),
            json!({"unlockAchievements2": [], "nextAchievements": next,
                   "displayTitleId": p.d["achievements"]["title"],
                   "titleCommandList": titles, "list": done,
                   "unlockAchievements1": running.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>()}),
        )
    }

    /// `title_id`: the title's id (the table's, or 2000 + crc32 for an event title, stable across starts).
    pub fn title_id(&self, key: &str) -> i64 {
        if let Some(id) = self.titles.get(key).and_then(Value::as_i64) {
            return id;
        }
        EVENT_TITLE_BASE + i64::from(lo_save::mutate::pycrc::crc32(key.as_bytes())) % 30000
    }

    /// `TITLE_KEYS.get(id)`: the table's title, or an event title the player owns (`titles`).
    fn key_of(&self, p: &Profile, id: i64) -> Option<String> {
        if let Some(k) = self.title_keys.get(&id.to_string()).and_then(Value::as_str) {
            return Some(k.to_string());
        }
        p.d["achievements"]["titles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find(|k| self.title_id(k) == id)
            .map(str::to_string)
    }

    /// The player's title command (`achievement.title_msgs`).
    pub fn title_msgs(&self, p: &Profile, items: &ItemData) -> Vec<Msg> {
        let title = int(&p.d["achievements"]["title"]);
        let Some(key) = self.key_of(p, title) else {
            return Vec::new();
        };
        let uid = p.user_id().unwrap_or(0);
        let (n, m) = items.legacy(&format!("0|n|t|{uid}|{title}|{key}"));
        vec![(n.to_string(), m)]
    }

    /// `AchievementListRequest`: the title change, then the sync and the list.
    pub fn request(
        &self,
        f: &Value,
        p: &mut Profile,
        items: &ItemData,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        Self::state(p);
        let t = int(f.get("displayTitleId").unwrap_or(&Value::Null));
        let mut msgs = Vec::new();
        if t != 0 && t != int(&p.d["achievements"]["title"]) {
            let owned = self.key_of(p, t).is_some_and(|key| {
                p.d["achievements"]["titles"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|v| v.as_str() == Some(key.as_str()))
            });
            if t == -1 || owned {
                Self::state(p).insert("title".into(), json!(t));
                p.mark_dirty();
                msgs = self.title_msgs(p, items);
                if msgs.is_empty() {
                    let uid = p.user_id().unwrap_or(0);
                    let (n, m) = items.legacy(&format!("0|n|trm|{uid}"));
                    msgs.push((n.to_string(), m));
                }
                let key = self.key_of(p, t).unwrap_or_else(|| "none".to_string());
                log(&format!("   unvan: {key}"));
            } else {
                log(&format!("   title not selected: {t} is not owned"));
            }
        }
        msgs.extend(self.sync(p, now, log));
        let mut out = vec![self.list_cmd(p)];
        out.append(&mut msgs);
        out
    }

    /// `sync`: player and P.E.T. level, 3D view, equipped items (and the drones' designs) -> the client notices.
    pub fn sync(&self, p: &mut Profile, now: f64, log: &dyn Fn(&str)) -> Vec<Msg> {
        let mut msgs = Vec::new();
        let level = p.d["pilot"].get("level").map(int).unwrap_or(1);
        let (_, m) = self.event("level", &kw(json!({"value": level})), p, now, &|_| 0, log);
        msgs.extend(m);
        if p.d.get("pet").is_some_and(lo_core::settings::truthy) {
            let lv = p.d["pet"].get("level").map(int).unwrap_or(0);
            let (_, m) = self.event("pet_level", &kw(json!({"value": lv})), p, now, &|_| 0, log);
            msgs.extend(m);
        }
        let mut items: Vec<String> =
            p.d.get("equipment")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .flat_map(|(_, v)| strings(Some(v)))
                .collect();
        for d in
            p.d.get("drones")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        {
            for k in ["design", "visual"] {
                if let Some(loot) = d.get(k).and_then(Value::as_str)
                    && !loot.is_empty()
                {
                    items.push(loot.to_string());
                }
            }
        }
        let use2d =
            p.d.get("settings")
                .and_then(|s| s.get("displaySettingsModule"))
                .and_then(|d| d.get("displayUse2d"))
                .and_then(Value::as_bool);
        let (_, m) = self.event("display", &kw(json!({"use2d": use2d})), p, now, &|_| 0, log);
        msgs.extend(m);
        let (_, m) = self.event("equip", &kw(json!({"items": items})), p, now, &|_| 0, log);
        msgs.extend(m);
        msgs
    }
}
