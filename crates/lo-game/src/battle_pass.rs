//! Battle Pass (`battle_pass.py`): the save's pass for the event of the moment, the Objectives window, the quest
//! rewards, the key exchange and the filter. The pass lasts as long as its event (the save-specific duration from the
//! panel); a bought Battle Pass applies to the running period, and an uncollected pass is paid out when it ends.
//!
//! Not ported yet: the quest progress events (`BattlePass.event`: the world's kills, boxes, gates …) and the Season
//! Pass's "N Battle Pass quests" condition; the requests and the login windows are done.

use crate::bundles::Msg;
use crate::event_appearances::Appearances;
use crate::event_calendar::EventCalendar;
use crate::items::ItemData;
use crate::quest_tracker::Measure;
use chrono::Datelike;
use lo_core::settings::{EventState, Settings, truthy};
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::sync::Mutex;

/// The Battle Pass key, the shop item and the event quests' states (`KEY`, `PASS_ITEM`, `RUNNING`, `DONE`).
pub const KEY: &str = "resource_battle-pass-key";
pub const PASS_ITEM: &str = "resource_battle-pass";
const RUNNING: i64 = 2;
const DONE: i64 = 3;
/// The Cloak CPU: its variants (-m, -xl, -xs) count as one id in the Pass quests (`CLOAK`).
const CLOAK: &str = "equipment_extra_cpu_cl04k";

pub struct BattlePass {
    /// `tickets.json`'s `battle_pass.passes`, as it is (quest and reward order kept).
    passes: Map<String, Value>,
    /// `exchanges()` per pass: the event's key exchange rows by `exchangeReward` (`PASS_EXCHANGE` / `EXCHANGE`).
    pass_exchange: Map<String, Value>,
    /// The default item filters (`battle_pass.settings.battlePassItemFilters`).
    filters: Value,
    /// The key count each player's client knows (`keys_sent`): the login bundle sends it, an event sends the update when it moves.
    keys_sent: Mutex<std::collections::HashMap<i64, i64>>,
}

fn int(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_f64().map(|f| f as i64))
        .unwrap_or(0)
}

/// The profile's `battle_pass` section (`BattlePass.st`).
fn st(p: &Profile) -> Option<&Map<String, Value>> {
    p.d.get("battle_pass").and_then(Value::as_object)
}

/// The profile's `battle_pass` section, created like `setdefault` (`BattlePass.st`).
fn st_mut(p: &mut Profile) -> &mut Map<String, Value> {
    p.d.as_object_mut()
        .expect("profile")
        .entry("battle_pass")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("battle_pass")
}

/// `p.d.get('battle_pass')` as Python tests it: missing or empty is false.
fn has(p: &Profile) -> bool {
    st(p).is_some_and(|s| !s.is_empty())
}

fn reward_id(r: &Value) -> String {
    r["exchangeReward"].as_str().unwrap_or("").to_string()
}

fn loot_of(r: &Value) -> String {
    r["listOfloot"]
        .as_array()
        .and_then(|a| a.first())
        .and_then(|x| x["lootId"].as_str())
        .unwrap_or("")
        .to_string()
}

fn ints(v: Option<&Value>) -> Vec<i64> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(int)
        .collect()
}

/// `battle_pass.measure`: `quest_tracker.measure` with the Pass mappings — "take damage" (type 7, view 9) counts damage
/// taken, spending ammo counts like "spend", and the Cloak CPU variants are a single id.
fn measure(c: &Value, kind: &str, kw: &Map<String, Value>, map_id: Option<i64>) -> Measure {
    let mut c = c.clone();
    if c["type"].as_i64() == Some(7) && c.get("displayType").and_then(Value::as_i64) == Some(9) {
        if let Some(o) = c.as_object_mut() {
            o.insert("type".into(), json!(9));
        }
    }
    let mut kind = kind.to_string();
    if c["type"].as_i64() == Some(89) && kind == "ammo" {
        kind = "spend".into();
    }
    let mut kw = kw.clone();
    if kind == "spend"
        && kw
            .get("loot")
            .and_then(Value::as_str)
            .is_some_and(|loot| loot.starts_with(CLOAK))
    {
        kw.insert("loot".into(), json!(format!("{CLOAK}-xs")));
    }
    crate::quest_tracker::measure(&c, &kind, &kw, map_id)
}

impl BattlePass {
    pub fn load(data: &GameData) -> Result<BattlePass, String> {
        let d = data
            .raw("tickets.json")
            .map_err(|e| format!("tickets.json: {e}"))?;
        let bp = d["battle_pass"].clone();
        let passes = bp["passes"].as_object().cloned().unwrap_or_default();
        // `EXCHANGE`: the global key exchange, by exchangeReward.
        let mut global = Map::new();
        for r in bp["key_exchange"].as_array().into_iter().flatten() {
            global.insert(reward_id(r), r.clone());
        }
        // `EVENT_EXCHANGE` and `PASS_EXCHANGE`: the event's designs, then its own table (or the global one).
        let app = Appearances::load(data)?;
        let mut pass_exchange = Map::new();
        for (k, p) in &passes {
            if truthy(p.get("keyless").unwrap_or(&Value::Null)) {
                continue;
            }
            let event_rows: Vec<Value> = app
                .exchange_rows(k)
                .into_iter()
                .map(|s| s.to_json(false))
                .collect();
            let mut rows = Map::new();
            if p.get("key_exchange").is_some_and(truthy) {
                for r in p["key_exchange"].as_array().into_iter().flatten() {
                    rows.insert(reward_id(r), r.clone());
                }
                let have: HashSet<String> = rows
                    .values()
                    .filter_map(|r| {
                        r["listOfloot"]
                            .as_array()
                            .and_then(|a| a.first())
                            .and_then(|x| x["lootId"].as_str())
                            .map(str::to_string)
                    })
                    .collect();
                let mut top = rows
                    .values()
                    .filter(|r| truthy(r.get("isSpecial").unwrap_or(&Value::Null)))
                    .map(|r| int(&r["priority"]))
                    .max()
                    .unwrap_or(0);
                for mut r in event_rows {
                    if have.contains(&loot_of(&r)) {
                        continue;
                    }
                    top += 1;
                    if let Some(o) = r.as_object_mut() {
                        o.insert("priority".into(), json!(top));
                    }
                    rows.insert(reward_id(&r), r);
                }
            } else {
                for r in event_rows {
                    rows.insert(reward_id(&r), r);
                }
                for (rk, rv) in &global {
                    rows.insert(rk.clone(), rv.clone());
                }
            }
            pass_exchange.insert(k.clone(), Value::Object(rows));
        }
        Ok(BattlePass {
            passes,
            pass_exchange,
            filters: bp["settings"]["battlePassItemFilters"].clone(),
            keys_sent: Mutex::default(),
        })
    }

    /// `event_key`: the open event that has a pass, with its period's year (`'halloween-2026'`).
    pub fn event_key(&self, cal: &EventCalendar, now: f64) -> Option<String> {
        for k in cal.active(now) {
            let has_pass = self.passes.get(&k).is_some();
            let kind = cal
                .event(&k)
                .is_some_and(|e| e.kinds().iter().any(|x| x == "BattlePass"));
            if !has_pass || !kind {
                continue;
            }
            let year = cal
                .period(&k, now)
                .and_then(|(a, _)| lo_core::pytime::from_timestamp(a))
                .map_or_else(
                    || lo_core::pytime::from_timestamp(now).map(|d| d.year()),
                    |d| Some(d.year()),
                );
            return Some(match year {
                Some(y) => format!("{k}-{y}"),
                None => k,
            });
        }
        None
    }

    /// `duration`: the panel's `battle_pass_duration` days, at least one.
    fn duration(&self, settings: &Settings) -> f64 {
        1.max(int(&settings.get("battle_pass_duration"))) as f64 * 86400.0
    }

    /// `kept`: whether the running pass keeps running (its event on, in its period or forced).
    fn kept(
        &self,
        ev: &str,
        start: f64,
        now: f64,
        cal: &EventCalendar,
        settings: &Settings,
    ) -> bool {
        if settings.event_state(ev) == Some(EventState::Off) {
            return false;
        }
        cal.period(ev, start).is_some() || cal.forced(ev) || cal.period(ev, now).is_some()
    }

    /// Whether a pass runs, or would start now (`ensure() is not None`, without starting it): the Objectives window is in the menu.
    pub fn running(&self, cal: &EventCalendar, settings: &Settings, p: &Profile, now: f64) -> bool {
        let period = st(p).and_then(|s| s.get("period")).and_then(Value::as_str);
        let start = st(p)
            .and_then(|s| s.get("start"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let event = period.map(|x| x.rsplit_once('-').map_or(x, |(a, _)| a));
        let next = self.event_key(cal, now);
        if start == 0.0 && period.is_some() && next.as_deref() == period {
            return true; // an old save with no start: its pass starts today
        }
        if event.is_some_and(|ev| {
            now < start + self.duration(settings) && self.kept(ev, start, now, cal, settings)
        }) {
            return true;
        }
        next.is_some() && next.as_deref() != period
    }

    /// `ensure`: the save's running pass (period name), starting the open event's pass from day 1; `None` without one.
    #[allow(clippy::too_many_arguments)]
    fn ensure(
        &self,
        cal: &EventCalendar,
        settings: &Settings,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Option<String> {
        // `BattlePass.st`: the login creates the section even when no pass starts (`setdefault`)
        let _ = st_mut(p);
        let period = st(p)
            .and_then(|s| s.get("period"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let start = st(p)
            .and_then(|s| s.get("start"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if let Some(per) = &period
            && start == 0.0
        {
            // an old save with no end: its event running, the pass starts from today
            let v = if self.event_key(cal, now).as_deref() == Some(per.as_str()) {
                now
            } else {
                1.0
            };
            st_mut(p).insert("start".into(), json!(v));
            p.mark_dirty();
        }
        let start = st(p)
            .and_then(|s| s.get("start"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let end = start + self.duration(settings);
        let ev = period.as_deref().map(|x| {
            x.rsplit_once('-')
                .map_or_else(|| x.to_string(), |(a, _)| a.to_string())
        });
        if let (Some(per), Some(ev)) = (&period, &ev)
            && now < end
            && self.kept(ev, start, now, cal, settings)
        {
            cal.set_pass_run(ev, Some((start, end)));
            return Some(per.clone());
        }
        if let Some(ev) = &ev {
            cal.set_pass_run(ev, None);
        }
        let to_collect = st(p)
            .and_then(|s| s.get("to_collect"))
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        if to_collect && ev.as_deref().is_some_and(|e| self.passes.contains_key(e)) {
            // the pass ended with rewards not collected: they are given
            self.payout(p, items, grant);
            log("   Battle Pass over: the uncollected quest rewards were given");
        }
        let extra = self.event_key(cal, now);
        if extra.is_none() || extra == period {
            return None;
        }
        let extra = extra?;
        {
            let s = st_mut(p);
            s.clear();
            s.insert("period".into(), json!(extra));
            s.insert("start".into(), json!(now));
            s.insert("purchased".into(), json!(false));
            s.insert("value".into(), json!({}));
            s.insert("done".into(), json!([]));
            s.insert("to_collect".into(), json!([]));
            s.insert("collected".into(), json!([]));
            s.insert("exchange".into(), json!({}));
            s.insert("filters".into(), self.filters.clone());
        }
        p.mark_dirty();
        if p.resource(PASS_ITEM) > 0.0 {
            // a Battle Pass bought earlier applies to this period
            crate::ranks::add_resource(items, p, PASS_ITEM, -1);
            st_mut(p).insert("purchased".into(), json!(true));
        }
        let key = extra
            .rsplit_once('-')
            .map_or_else(|| extra.clone(), |(a, _)| a.to_string());
        cal.set_pass_run(&key, Some((now, now + self.duration(settings))));
        log(&format!(
            "   Battle Pass started: {extra} ({} days)",
            (self.duration(settings) / 86400.0) as i64
        ));
        Some(extra)
    }

    /// `exchanges`: the period's key exchange rows (`{}` for a keyless pass).
    fn exchanges(&self, period: &str) -> Map<String, Value> {
        let key = period.rsplit_once('-').map_or(period, |(a, _)| a);
        if self
            .passes
            .get(key)
            .is_some_and(|p| truthy(p.get("keyless").unwrap_or(&Value::Null)))
        {
            return Map::new();
        }
        self.pass_exchange
            .get(key)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    /// `status_cmd`: the collected-quests state of the Objectives window.
    fn status_cmd(&self, p: &Profile) -> Value {
        let to_collect = st(p).and_then(|s| s.get("to_collect")).cloned();
        let purchased = st(p).and_then(|s| s.get("purchased")).is_some_and(truthy);
        json!({"_": "BattlePassUpdateStatusCommand",
               "questsToCollectReward": to_collect.unwrap_or_else(|| json!([])),
               "purchased": purchased})
    }

    /// `info_cmd`: the Objectives window.
    fn info_cmd(&self, p: &Profile) -> Option<Msg> {
        let period = st(p)?.get("period")?.as_str()?.to_string();
        let key = period.rsplit_once('-').map_or(period.as_str(), |(a, _)| a);
        let bp = self.passes.get(key)?;
        let done = ints(st(p).and_then(|s| s.get("done")));
        let value = st(p)
            .and_then(|s| s.get("value"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut rows = Vec::new();
        for (qs, def) in bp["quests"].as_object().into_iter().flatten() {
            let Ok(q) = qs.parse::<i64>() else {
                continue;
            };
            let completed = done.contains(&q);
            let vals = value
                .get(qs)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            rows.push(json!({
                "_": "BattlePassQuestModule",
                "acceptabilityStatus": {"_": "QuestAcceptabilityStatusModule",
                                        "type": if completed { DONE } else { RUNNING }},
                "questDefinition": crate::quest::with_state(def, &vals, completed),
            }));
        }
        Some((
            "BattlePassInfoCommand".to_string(),
            json!({
                "filename": bp["file"],
                "statusCommand": self.status_cmd(p),
                "battlePassQuestModuleList": rows,
            }),
        ))
    }

    /// `exchange_cmd`: the key exchange rows with their claim counts.
    fn exchange_cmd(&self, p: &Profile) -> Option<Msg> {
        let period = st(p)?.get("period")?.as_str()?.to_string();
        let exchange = st(p)
            .and_then(|s| s.get("exchange"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut rows = Vec::new();
        for (k, r) in &self.exchanges(&period) {
            let mut r = r.clone();
            if let Some(o) = r.as_object_mut() {
                o.insert(
                    "claimCount".into(),
                    json!(exchange.get(k).map(int).unwrap_or(0)),
                );
            }
            rows.push(r);
        }
        Some((
            "BattlePassKeyExchangeInfoCommand".to_string(),
            json!({"rewardList": rows, "numOfKeys": p.resource(KEY) as i64, "exchangeType": 0}),
        ))
    }

    fn know_keys(&self, p: &Profile) {
        let mut sent = self.keys_sent.lock().unwrap_or_else(|e| e.into_inner());
        sent.insert(p.user_id().unwrap_or(0), p.resource(KEY) as i64);
    }

    fn known_keys(&self, p: &Profile) -> i64 {
        let sent = self.keys_sent.lock().unwrap_or_else(|e| e.into_inner());
        sent.get(&p.user_id().unwrap_or(0)).copied().unwrap_or(0)
    }

    /// `key_update`: the key count the client knows.
    fn key_update(&self, p: &Profile, reward: &str, count: i64) -> Msg {
        self.know_keys(p);
        (
            "BattlePassKeyExchangeUpdateCommand".to_string(),
            json!({"spcId": 0, "numOfKeys": p.resource(KEY) as i64, "claimCount": count,
                   "exchangeReward": reward, "lootId": KEY}),
        )
    }

    /// `login_msgs`: the Objectives window, the key exchange and the filter while a pass runs; otherwise none.
    #[allow(clippy::too_many_arguments)]
    pub fn login_msgs(
        &self,
        cal: &EventCalendar,
        settings: &Settings,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        if self
            .ensure(cal, settings, items, p, now, grant, log)
            .is_none()
        {
            return Vec::new();
        }
        self.know_keys(p);
        let mut out = Vec::new();
        if let Some(i) = self.info_cmd(p) {
            out.push(i);
        }
        if let Some(e) = self.exchange_cmd(p) {
            out.push(e);
        }
        let filters = st(p)
            .and_then(|s| s.get("filters"))
            .cloned()
            .unwrap_or_else(|| json!([]));
        out.push((
            "BattlePassWindowSettingsModule".to_string(),
            json!({"battlePassItemFilters": filters}),
        ));
        out
    }

    /// `event`: advances the Pass quests with a game event -> the messages (the caller sends them).
    /// Not ported: the Season Pass's "N Battle Pass quests" recursion (`objective`).
    #[allow(clippy::too_many_arguments)]
    pub fn event(
        &self,
        kind: &str,
        kw: &Map<String, Value>,
        map_id: Option<i64>,
        cal: &EventCalendar,
        settings: &Settings,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        if !has(p)
            || self
                .ensure(cal, settings, items, p, now, grant, log)
                .is_none()
        {
            return Vec::new();
        }
        let Some(period) = st(p)
            .and_then(|s| s.get("period"))
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return Vec::new();
        };
        let key = period.rsplit_once('-').map_or(period.as_str(), |(a, _)| a);
        let Some(bp) = self.passes.get(key) else {
            return Vec::new();
        };
        let quests: Vec<(i64, Value)> = bp["quests"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.parse::<i64>().ok()?, v.clone())))
            .collect();
        let done_before = ints(st(p).and_then(|s| s.get("done")));
        let mut msgs = Vec::new();
        let mut done = Vec::new();
        for (q, def) in quests {
            if done_before.contains(&q) {
                continue;
            }
            let mut vals = st_mut(p)
                .entry("value")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .expect("value")
                .entry(q.to_string())
                .or_insert_with(|| json!({}))
                .as_object()
                .cloned()
                .unwrap_or_default();
            let mut root = def["rootCase"].clone();
            let (m, fin) = crate::quest_tracker::advance_with(
                p, &mut root, &mut vals, kind, kw, map_id, true, cal, now, None, &measure,
            );
            {
                let mut value = st_mut(p)["value"].clone();
                value[q.to_string()] = json!(vals);
                st_mut(p).insert("value".into(), value);
            }
            msgs.extend(m);
            if fin {
                done.push(q);
            }
        }
        for q in &done {
            p.ach("quest", json!({"id": q}));
            {
                let s = st_mut(p);
                if !s["done"].is_array() {
                    s["done"] = json!([]);
                }
                s["done"].as_array_mut().expect("done").push(json!(q));
                if !s["to_collect"].is_array() {
                    s["to_collect"] = json!([]);
                }
                s["to_collect"]
                    .as_array_mut()
                    .expect("to_collect")
                    .push(json!(q));
            }
            p.mark_dirty();
            msgs.push((
                "QuestCompletedCommand".to_string(),
                json!({"id": q, "rating": 0}),
            ));
            log(&format!("   Battle Pass quest done: {q}"));
        }
        if !done.is_empty()
            && let Some(i) = self.info_cmd(p)
        {
            msgs.push(i);
        }
        if kind == "objective" {
            return msgs;
        }
        if p.resource(KEY) as i64 != self.known_keys(p) {
            msgs.push(self.key_update(p, "", 0));
        }
        msgs
    }

    /// `payout`: the finished quests' rewards waiting to be collected (with the pass bought, their keys and ticket
    /// rewards) -> (messages, keys).
    fn payout(
        &self,
        p: &mut Profile,
        items: &ItemData,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
    ) -> (Vec<Msg>, i64) {
        let Some(period) = st(p)
            .and_then(|s| s.get("period"))
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return (Vec::new(), 0);
        };
        let key = period.rsplit_once('-').map_or(period.as_str(), |(a, _)| a);
        let Some(bp) = self.passes.get(key) else {
            return (Vec::new(), 0);
        };
        let rewards = bp["rewards"].as_object().cloned().unwrap_or_default();
        let purchased = st(p).and_then(|s| s.get("purchased")).is_some_and(truthy);
        let to_collect = ints(st(p).and_then(|s| s.get("to_collect")));
        let mut msgs = Vec::new();
        let mut keys = 0;
        for q in &to_collect {
            let Some(r) = rewards.get(&q.to_string()) else {
                continue;
            };
            for row in r["reward"].as_array().into_iter().flatten() {
                if let Some(loot) = row
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(Value::as_str)
                {
                    msgs.extend(grant(p, loot, int(row.get(1).unwrap_or(&Value::Null))));
                }
            }
            if purchased {
                keys += int(&r["key"]);
                for row in r["ticket_reward"].as_array().into_iter().flatten() {
                    if let Some(loot) = row
                        .as_array()
                        .and_then(|a| a.first())
                        .and_then(Value::as_str)
                    {
                        msgs.extend(grant(p, loot, int(row.get(1).unwrap_or(&Value::Null))));
                    }
                }
            }
        }
        {
            let s = st_mut(p);
            let mut collected = ints(s.get("collected"));
            collected.extend(&to_collect);
            s.insert("collected".into(), json!(collected));
            s.insert("to_collect".into(), json!([]));
        }
        p.mark_dirty();
        if keys != 0 {
            crate::ranks::add_resource(items, p, KEY, keys);
        }
        (msgs, keys)
    }

    /// `collect`: the finished quests' rewards.
    #[allow(clippy::too_many_arguments)]
    pub fn collect(
        &self,
        cal: &EventCalendar,
        settings: &Settings,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let ensured = self.ensure(cal, settings, items, p, now, grant, log);
        let to_collect = st(p)
            .and_then(|s| s.get("to_collect"))
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        if ensured.is_none() || !to_collect {
            return if has(p) {
                self.info_cmd(p).into_iter().collect()
            } else {
                Vec::new()
            };
        }
        let (mut msgs, keys) = self.payout(p, items, grant);
        log(&format!(
            "   Battle Pass rewards collected{}",
            if keys != 0 {
                format!(" (+{keys} keys)")
            } else {
                String::new()
            }
        ));
        if let Some(i) = self.info_cmd(p) {
            msgs.push(i);
        }
        msgs.push(self.key_update(p, "", 0));
        msgs
    }

    /// `exchange`: a key for the period's exchange row.
    #[allow(clippy::too_many_arguments)]
    pub fn exchange(
        &self,
        f: &Value,
        cal: &EventCalendar,
        settings: &Settings,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let name = f
            .get("exchangeReward")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if self
            .ensure(cal, settings, items, p, now, grant, log)
            .is_none()
        {
            return Vec::new();
        }
        let Some(period) = st(p)
            .and_then(|s| s.get("period"))
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return Vec::new();
        };
        let Some(r) = self.exchanges(&period).get(&name).cloned() else {
            return Vec::new();
        };
        let count = st(p)
            .and_then(|s| s.get("exchange"))
            .and_then(|e| e.get(&name))
            .map(int)
            .unwrap_or(0);
        let limit = int(&r["limit"]);
        let cost = int(&r["cost"]);
        let mut spent = Some(Vec::new());
        if count < limit {
            spent = crate::inventory::spend(
                items,
                p,
                &[(KEY.to_string(), cost)],
                "buy_SPECIAL",
                &format!("battle_pass_{name}"),
            );
        }
        if count >= limit || spent.is_none() {
            log(&format!(
                "   no key exchange: {name} ({count}/{limit}, {} keys)",
                p.resource(KEY) as i64
            ));
            return vec![self.key_update(p, &name, count)];
        }
        {
            let s = st_mut(p);
            let ex = s
                .entry("exchange")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .expect("exchange");
            ex.insert(name.clone(), json!(count + 1));
        }
        p.mark_dirty();
        let mut msgs = Vec::new();
        for x in r["listOfloot"].as_array().into_iter().flatten() {
            if let Some(loot) = x["lootId"].as_str() {
                msgs.extend(grant(p, loot, int(&x["amount"])));
            }
        }
        log(&format!("   key exchange: {name} ({cost} keys)"));
        msgs.push(self.key_update(p, &name, count + 1));
        msgs
    }

    /// `set_filter`: the window's item filters, kept only when a pass exists.
    pub fn set_filter(&self, f: &Value, p: &mut Profile) -> Vec<Msg> {
        let mods = f
            .get("battlePassWindowSettingsModule")
            .and_then(|m| m.get("battlePassItemFilters"))
            .filter(|v| !v.is_null())
            .cloned();
        if let Some(mods) = mods
            && has(p)
        {
            let list = mods.as_array().cloned().unwrap_or_default();
            st_mut(p).insert("filters".into(), json!(list));
            p.mark_dirty();
        }
        Vec::new()
    }

    /// `handle`: `BattlePassCollectRequest`, `BattlePassKeyExchangeRequest`, `BattlePassSetFilterRequest`.
    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &self,
        name: &str,
        f: &Value,
        cal: &EventCalendar,
        settings: &Settings,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        match name {
            "BattlePassCollectRequest" => {
                Some(self.collect(cal, settings, items, p, now, grant, log))
            }
            "BattlePassKeyExchangeRequest" => {
                Some(self.exchange(f, cal, settings, items, p, now, grant, log))
            }
            "BattlePassSetFilterRequest" => Some(self.set_filter(f, p)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(n: i64) -> Map<String, Value> {
        let mut kw = Map::new();
        kw.insert("count".into(), json!(n));
        kw
    }

    fn loot(l: &str, n: i64) -> Map<String, Value> {
        let mut kw = count(n);
        kw.insert("loot".into(), json!(l));
        kw
    }

    #[test]
    fn the_pass_measures_match_the_fork() {
        // values printed by battle_pass.measure on the fork's side
        let c = json!({"type": 7, "displayType": 9, "matches": [], "subConditions": []});
        assert_eq!(
            measure(&c, "damage_taken", &count(5), None),
            Measure::Add(5.0)
        );
        assert_eq!(measure(&c, "damage", &count(5), None), Measure::Zero);
        let c = json!({"type": 89, "matches": [], "subConditions": []});
        assert_eq!(
            measure(&c, "ammo", &loot("ammunition_laser_lcb-10", 3), None),
            Measure::Add(3.0)
        );
        let c = json!({"type": 89, "matches": ["equipment_extra_cpu_cl04k-xs"],
                       "subConditions": []});
        assert_eq!(
            measure(&c, "spend", &loot("equipment_extra_cpu_cl04k-xl", 1), None),
            Measure::Add(1.0)
        );
    }
}
