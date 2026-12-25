//! Vortex of Greed (`vortex.py`): the sessions, the window and its exchange shop, the portal, what an evacuation credits. The session on the
//! map is `vortex_run`.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::gate_run::Point;
use crate::mode_run::Act;
use crate::shop::Shop;
use crate::vortex_run::Raid;
use chrono::Datelike;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::sync::Arc;

const SESSION_WINDOW: i64 = 15 * 60;
/// The invisible ship an evacuation zone is drawn on.
pub const ZONE_TYPE: &str = "vog_evacuation";

/// `fmt`: `h:mm:ss`, or `m:ss` under an hour.
fn clock(sec: i64) -> String {
    let (h, m, s) = (sec / 3600, sec / 60 % 60, sec % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// What a purchase gives, for the session to hand out.
pub struct Bought {
    pub loot: String,
    pub count: i64,
    pub price: i64,
}

pub struct Vortex {
    /// `major_content.json`'s `vortex`.
    pub(crate) d: Value,
}

impl Vortex {
    pub fn load(data: &GameData) -> Result<Vortex, String> {
        let d = data
            .raw("major_content.json")
            .map_err(|e| format!("major_content.json: {e}"))?["vortex"]
            .clone();
        Ok(Vortex { d })
    }

    /// `_register`: the aliens, the Deadly Battleray and the zones' ship.
    pub fn register(&self, types: &mut Map<String, Value>) {
        let mut add = |tip: &str, kind: &Value, not: [&str; 3]| {
            let mut t = kind.clone();
            if let Some(t) = t.as_object_mut() {
                t.retain(|k, _| !not.contains(&k.as_str()));
            }
            types.insert(tip.into(), t);
        };
        for (tip, k) in self.d["alien_spawns"].as_object().into_iter().flatten() {
            add(tip, k, ["count", "sc", "box"]);
        }
        add(self.boss(), &self.d["boss"], ["type", "time_sec", "drops"]);
        let zone = json!({"name": "", "model": "84", "npc_id": 0, "hp": 1, "shield": 0, "damage": 0, "speed": 0, "aggressive": false,
                          "friendly": true, "reward": {}, "cargo": {}});
        add(ZONE_TYPE, &zone, [""; 3]);
    }

    pub(crate) fn boss(&self) -> &str {
        self.d["boss"]["type"].as_str().unwrap_or("vog_battleray")
    }

    /// The waves' aliens, in the window's order.
    pub(crate) fn kinds(&self) -> Vec<(&str, &Value)> {
        let all = self.d["alien_spawns"].as_object().into_iter().flatten();
        let mut all: Vec<(&str, &Value)> = all.map(|(k, v)| (k.as_str(), v)).collect();
        all.sort_by_key(|(_, v)| v["npc_id"].as_i64());
        all
    }

    pub fn coin(&self) -> &str {
        self.d["currency"]
            .as_str()
            .unwrap_or("resource_collectable_stellar-coin")
    }

    pub fn zone_radius(&self) -> &Value {
        &self.d["evacuation"]["radius"]
    }

    pub fn has_shop(&self, event: &str) -> bool {
        self.d["store"].get(event).is_some()
    }

    pub fn map(&self) -> i64 {
        self.d["map"].as_i64().unwrap_or(483)
    }

    fn event(&self) -> &str {
        self.d["event"].as_str().unwrap_or("vortex_of_greed")
    }

    /// `vortex.active`: the Trial of Terrors window is open.
    pub fn active(&self, cal: &EventCalendar, now: f64) -> bool {
        cal.active(now).contains(self.event())
    }

    /// `Vortex.portals`: the windowed X-1 portal while the event runs.
    pub fn portals(
        &self,
        links: &crate::map_links::MapLinks,
        cal: &EventCalendar,
        p: &Profile,
        map_id: i64,
        station: Option<&Value>,
        now: f64,
    ) -> Vec<Value> {
        let Some(station) = station else {
            return Vec::new();
        };
        let fac = p.d["pilot"].get("factionId").and_then(Value::as_i64);
        if !self.active(cal, now)
            || links.map_class(map_id) != self.d["entry"].as_str().unwrap_or("X-1")
            || links.company(map_id) != fac
        {
            return Vec::new();
        }
        let (sx, sy) = (
            station["posX"].as_f64().unwrap_or(0.0),
            station["posY"].as_f64().unwrap_or(0.0),
        );
        let (cx, cy) = (
            (crate::extra_portals::MAP_W / 2) as f64,
            (crate::extra_portals::MAP_H / 2) as f64,
        );
        let x = (sx + (cx - sx) * 0.45) as i64;
        let y = (sy + (cy - sy) * 0.45 - 900.0) as i64;
        vec![json!({
            "gateId": 151_900_092, "x": x, "y": y, "target": 0,
            "designId": self.d["portal_design"].as_i64().unwrap_or(1),
            "windowed": "vortex",
            "tooltip": self.d["tooltip"].as_str().unwrap_or("ttip_jumpgate_sae"),
        })]
    }

    /// `session`: (open, start, end, double, next start).
    fn session(
        &self,
        settings: &Settings,
        now: f64,
    ) -> (bool, Option<f64>, Option<f64>, bool, f64) {
        let sec = self.d["session_sec"].as_f64().unwrap_or(900.0);
        if settings.switch("session_always_open") {
            let start = now - now.rem_euclid(SESSION_WINDOW as f64);
            return (
                true,
                Some(start),
                Some(start + sec),
                false,
                start + SESSION_WINDOW as f64,
            );
        }
        let Some(tm) = lo_core::pytime::localtime(now as i64) else {
            return (false, None, None, false, now + 86400.0);
        };
        let day = tm.at.date();
        let times: Vec<(i64, i64)> = self.d["sessions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| {
                let s = s.as_str()?;
                let (h, m) = s.split_once(':')?;
                Some((h.parse().ok()?, m.parse().ok()?))
            })
            .collect();
        let mut starts: Vec<(f64, i64, i64)> = Vec::new();
        for delta in [-1i64, 0, 1] {
            let d = day + chrono::Duration::days(delta);
            for (h, m) in &times {
                let dt = d.and_hms_opt(*h as u32, *m as u32, 0).unwrap_or_default();
                starts.push((lo_core::pytime::timestamp(dt), *h, *m));
            }
        }
        starts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let double_days: Vec<i64> = self.d["double_days"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect();
        let double_hour = self.d["double_hour"].as_str().unwrap_or("");
        for (a, h, m) in &starts {
            if *a <= now && now < a + sec {
                let double = lo_core::pytime::localtime(*a as i64)
                    .map(|t| t.at.date().weekday().number_from_monday() as i64)
                    .is_some_and(|wd| double_days.contains(&wd))
                    && format!("{h:02}:{m:02}") == double_hour;
                let next = starts
                    .iter()
                    .find(|(x, _, _)| *x > *a)
                    .map(|(x, _, _)| *x)
                    .unwrap_or(a + 86400.0);
                return (true, Some(*a), Some(a + sec), double, next);
            }
        }
        let next = starts
            .iter()
            .find(|(x, _, _)| *x > now)
            .map(|(x, _, _)| *x)
            .unwrap_or(now + 86400.0);
        (false, None, None, false, next)
    }

    fn week_key(now: f64) -> String {
        lo_core::pytime::localtime(now as i64)
            .map(|t| {
                let iso = t.at.date().iso_week();
                format!("{}-W{:02}", iso.year(), iso.week())
            })
            .unwrap_or_default()
    }

    pub(crate) fn state<'a>(&self, p: &'a mut Profile, now: f64) -> &'a mut Value {
        self.ensure(p, now);
        &mut p.d["vortex"]
    }

    fn ensure(&self, p: &mut Profile, now: f64) {
        let week = Self::week_key(now);
        let d = p.d.as_object_mut().expect("profile");
        let st = d
            .entry("vortex")
            .or_insert_with(|| json!({"week": week, "earnings": 0, "claimed": {}}))
            .as_object_mut()
            .expect("vortex");
        if st.get("week").and_then(Value::as_str) != Some(week.as_str()) {
            st.insert("week".into(), json!(week));
            st.insert("earnings".into(), json!(0));
        }
        st.entry("earnings").or_insert(json!(0));
        st.entry("claimed").or_insert_with(|| json!({}));
        p.mark_dirty();
    }

    pub(crate) fn vip(&self, p: &Profile) -> bool {
        p.resource(self.vanguard()) > 0.0
    }

    pub(crate) fn limit(&self, p: &Profile) -> i64 {
        if self.vip(p) {
            self.d["vip_limit"].as_i64().unwrap_or(0)
        } else {
            self.d["weekly_limit"].as_i64().unwrap_or(0)
        }
    }

    /// `info_cmd`: `StrikeAndExitInfoCommand`.
    pub fn info_cmd(
        &self,
        settings: &Settings,
        cal: &EventCalendar,
        p: &mut Profile,
        now: f64,
    ) -> Msg {
        self.ensure(p, now);
        let earnings = p.d["vortex"]
            .get("earnings")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let (open, _, _, double, nxt) = self.session(settings, now);
        let active = cal.is_active(self.event(), now);
        (
            "StrikeAndExitInfoCommand".to_string(),
            json!({
                "currentGetStellarCoin": earnings,
                "vip": self.vip(p),
                "nextOpenSeconds": if open { 0 } else { (nxt - now).max(0.0) as i64 },
                "inDouble": open && double,
                "StellarCoinLimit": self.limit(p),
                "inSession": open && active,
            }),
        )
    }

    fn period_key(&self, kind: i64, cal: &EventCalendar, now: f64) -> String {
        let t = lo_core::pytime::localtime(now as i64);
        let date = t.as_ref().map(|x| x.at.date());
        match kind {
            1 => date.map(|d| d.to_string()).unwrap_or_default(),
            2 => Self::week_key(now),
            3 => date
                .map(|d| d.format("%Y-%m").to_string())
                .unwrap_or_default(),
            4 => cal
                .period(self.event(), now)
                // as Python writes a float: the saves keep it
                .map(|p| format!("{:?}", p.0))
                .unwrap_or_else(|| "0".to_string()),
            _ => "always".to_string(),
        }
    }

    /// `shop_cmd`: `ExchangeShopCommand` for one of the shop's events.
    pub fn shop_cmd(
        &self,
        event: &str,
        cal: &EventCalendar,
        p: &mut Profile,
        now: f64,
    ) -> Option<Msg> {
        let sh = self.d["store"].get(event)?;
        self.ensure(p, now);
        let bought = p.d["vortex"]["claimed"]
            .get(event)
            .and_then(Value::as_object);
        let rows: Vec<Value> = sh["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|it| {
                let eid = it["eid"].as_i64().unwrap_or(0);
                let (per, n) = bought
                    .and_then(|b| b.get(&eid.to_string()))
                    .and_then(Value::as_array)
                    .map(|a| {
                        (
                            a.first().and_then(Value::as_str).unwrap_or("").to_string(),
                            a.get(1).and_then(Value::as_i64).unwrap_or(0),
                        )
                    })
                    .unwrap_or((String::new(), 0));
                let used =
                    if per == self.period_key(it["limit_type"].as_i64().unwrap_or(0), cal, now) {
                        n
                    } else {
                        0
                    };
                json!({
                    "_": "ExchangesShopItem",
                    "isSpecial": false,
                    "costs": [{"_": "RewardModule",
                               "lootId": self.d["currency"].as_str().unwrap_or(""),
                               "amount": it["price"]}],
                    "limitType": it["limit_type"],
                    "reward": {"_": "RewardModule", "lootId": it["reward"], "amount": it["count"]},
                    "maxLimit": it["cap"],
                    "limit": used,
                    "eid": eid,
                })
            })
            .collect();
        let vip = self.vip(p);
        let left = if cal.is_active(self.event(), now) {
            cal.time_left(self.event(), now)
        } else {
            0
        };
        let coin = self.d["currency"].as_str().unwrap_or("");
        Some((
            "ExchangeShopCommand".to_string(),
            json!({
                "items": rows,
                "assets": [{
                    "_": "InventoryItemModule", "upgradeLevel": 0, "lootId": coin,
                    "amount": p.resource(coin) as i64, "itemId": 0, "star": 0,
                    "isNew": false, "hangarId": 0, "extAttributes": [],
                    "inventoryItemAttributes": [],
                }],
                "isVIPShop": sh["vip"],
                "vipEndSeconds": if vip { left.max(0) } else { 0 },
                "isVIP": vip,
                "shopId": sh["store_id"],
                "eventName": event,
            }),
        ))
    }

    fn vanguard(&self) -> &str {
        self.d["vip_item"]
            .as_str()
            .unwrap_or("resource_vog-vanguard")
    }

    // ------------------------------------------------------------ the portal and the map
    /// `portal_window`: where the portal leads, or why it does not.
    pub fn enter(
        &self,
        p: &Profile,
        set: &Settings,
        size: (i64, i64),
        rng: &mut lo_core::pyrandom::Random,
        now: f64,
    ) -> Result<Point, Box<Act>> {
        let level = self.d["level"].as_i64().unwrap_or(13);
        if p.d["pilot"]["level"].as_i64().unwrap_or(1) < level {
            let text = format!("You need to reach level {level} to enter the Vortex of Greed.");
            return Err(Box::new(Act::Send(vec![Shop::screen(&text)])));
        }
        let (open, _, _, _, next) = self.session(set, now);
        if !open {
            let left = clock((next - now).max(0.0) as i64);
            let text = format!("strikeandexit_overview_gate_close|%TIME%|{left}");
            return Err(Box::new(Act::Line(text)));
        }
        let x = rng.randint(1500, size.0 - 1500) as f64;
        Ok((x, rng.randint(1500, size.1 - 1500) as f64))
    }

    /// `attach` on the event's map: the session begins there; `None`: none is open.
    pub fn arrive(
        self: &Arc<Self>,
        p: &mut Profile,
        cal: &EventCalendar,
        set: &Settings,
        size: Point,
        now: f64,
    ) -> Option<(Vec<Act>, Raid)> {
        if !self.active(cal, now) {
            return None;
        }
        let (open, start, end, double, _) = self.session(set, now);
        let mut when = (start?, end?, double);
        if !open {
            return None;
        }
        if set.switch("session_always_open") {
            // the session starts when the pilot comes
            when = (
                now,
                now + self.d["session_sec"].as_f64().unwrap_or(900.0),
                double,
            );
        }
        let run = Raid::new(self.clone(), p, when, size, now);
        let first = run.first(p, now);
        Some((vec![Act::Send(first)], run))
    }

    /// `credit`: the coins of an evacuation, up to the week's limit, and the treasure holder's reward.
    pub(crate) fn credit(&self, p: &mut Profile, coins: i64, bounty: bool, now: f64) -> Vec<Act> {
        let limit = self.limit(p);
        let had = self.state(p, now)["earnings"].as_i64().unwrap_or(0);
        let treasure = &self.d["treasure"];
        let extra = if bounty {
            treasure["sc"].as_i64().unwrap_or(0)
        } else {
            0
        };
        let got = (coins + extra).min((limit - had).max(0));
        let mut acts = Vec::new();
        if got < coins + extra {
            acts.push(Act::Line("strikeandexit_message_coin_limit".into()));
        }
        if got != 0 {
            p.add_resource(self.coin(), got);
            p.d["vortex"]["earnings"] = json!(had + got);
            p.mark_dirty();
            acts.push(Act::Resource(self.coin().into(), got));
        }
        if bounty {
            for r in treasure["items"].as_array().into_iter().flatten() {
                let (loot, n) = (r[0].as_str().unwrap_or(""), r[1].as_i64().unwrap_or(0));
                acts.push(Act::Grant(loot.into(), n));
            }
            if let Some(title) = treasure["title"].as_str() {
                crate::ranks::grant_title(p, title);
            }
        }
        let holder = if bounty { ", hazine" } else { "" };
        acts.push(Act::Log(format!(
            "   Vortex evacuation: {got} SC credited (this week {}/{limit}){holder}",
            had + got
        )));
        acts.push(Act::Money);
        acts
    }

    /// `tick`: Vanguard is for the event period; a session that began while it was on ends under its rules (`running`).
    pub fn tick(
        &self,
        p: &mut Profile,
        cal: &EventCalendar,
        running: bool,
        now: f64,
    ) -> Option<String> {
        let have = p.resource(self.vanguard());
        if running || have <= 0.0 || self.active(cal, now) {
            return None;
        }
        p.add_resource(self.vanguard(), -(have as i64));
        Some("   Vortex of Greed ended: Vanguard dropped".into())
    }

    // ------------------------------------------------------------ the requests
    /// `buy`: what the coins paid for, or the answer when they did not.
    pub fn buy(
        &self,
        event: &str,
        eid: i64,
        cal: &EventCalendar,
        p: &mut Profile,
        now: f64,
    ) -> Result<Bought, Vec<Msg>> {
        let sh = &self.d["store"][event];
        let mut rows = sh["items"].as_array().into_iter().flatten();
        let Some(it) = rows.find(|x| x["eid"] == eid) else {
            return Err(Vec::new());
        };
        if sh["vip"] == true && !self.vip(p) {
            return Err(vec![Shop::screen("VoG Vanguard required.")]);
        }
        let period = self.period_key(it["limit_type"].as_i64().unwrap_or(0), cal, now);
        let key = eid.to_string();
        let bought = &mut self.state(p, now)["claimed"][event];
        if !bought.is_object() {
            *bought = json!({});
        }
        let row = bought.get(&key).cloned().unwrap_or(Value::Null);
        let n = if row[0] == period.as_str() {
            row[1].as_i64().unwrap_or(0)
        } else {
            0
        };
        let price = it["price"].as_i64().unwrap_or(0);
        if n >= it["cap"].as_i64().unwrap_or(0) || p.resource(self.coin()) < price as f64 {
            return Err(self.shop_cmd(event, cal, p, now).into_iter().collect());
        }
        p.add_resource(self.coin(), -price);
        p.d["vortex"]["claimed"][event][&key] = json!([period, n + 1]);
        p.mark_dirty();
        Ok(Bought {
            loot: it["reward"].as_str().unwrap_or("").into(),
            count: it["count"].as_i64().unwrap_or(0),
            price,
        })
    }

    /// `handle`: the info and the shop's list; a purchase is `buy`.
    pub fn handle(
        &self,
        name: &str,
        f: &Value,
        settings: &Settings,
        cal: &EventCalendar,
        p: &mut Profile,
        now: f64,
    ) -> Option<Vec<Msg>> {
        if name == "StrikeAndExitInfoRequest" {
            return Some(vec![self.info_cmd(settings, cal, p, now)]);
        }
        if name == "ExchangeShopRequest" {
            let ev = f.get("eventName").and_then(Value::as_str).unwrap_or("");
            if self.d["store"].get(ev).is_none() {
                return Some(Vec::new());
            }
            return self.shop_cmd(ev, cal, p, now).map(|m| vec![m]);
        }
        None
    }
}
