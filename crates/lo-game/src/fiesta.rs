//! Fiesta Gate (Birthday; `fiesta.py`): the points window and its 50 levels, the entry window, the coupons, the points at the end of a gate.
//! The gates themselves are the event gate engine's (`event_gates`, `gate_run`).
//!
//! Editions: the January / August runs are the Electro edition (the base data); the December 2026 run (`editions`) is the
//! Aurum one, with its own AP, drop tables and track. A new edition starts the track and its claims over.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::event_portals::EventPortals;
use crate::items::ItemData;
use crate::shop::Shop;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};

/// "Epoch Lit": the Tranquil level completed.
const TITLE_TRANQUIL: &str = "title_fiestagate_dec2025";

/// The answer to an entry request.
pub enum Entry {
    Window(Vec<Msg>),
    /// Into the gate, its price in coupons if this is a new run.
    Go {
        gate: String,
        price: Option<i64>,
    },
}

pub struct Fiesta {
    /// `extra_events.json`'s `fiesta`.
    d: Value,
}

impl Fiesta {
    pub fn load(data: &GameData) -> Result<Fiesta, String> {
        let d = data
            .raw("extra_events.json")
            .map_err(|e| format!("extra_events.json: {e}"))?["fiesta"]
            .clone();
        Ok(Fiesta { d })
    }

    /// `edition`: the running edition's data (December: Aurum), or `None` for the base (Electro) edition.
    fn edition(&self, now: f64) -> Option<&Value> {
        let day = crate::ranks::today(now);
        let day = day.get(5..)?;
        self.d["editions"].as_array()?.iter().find(|e| {
            let periods = e["periods"].as_array().into_iter().flatten();
            periods
                .filter_map(|w| Some((w[0].as_str()?, w[1].as_str()?)))
                .any(|(a, b)| a <= day && day <= b)
        })
    }

    fn track(&self, now: f64) -> &[Value] {
        let rows = match self.edition(now) {
            Some(e) => &e["track"],
            None => &self.d["track"],
        };
        rows.as_array().map_or(&[], Vec::as_slice)
    }

    fn reward(&self, gate: &str, now: f64) -> &Value {
        match self.edition(now) {
            Some(e) => &e["rewards"][gate],
            None => &self.d["gates"][gate]["reward"],
        }
    }

    fn ensure<'a>(&self, p: &'a mut Profile, now: f64) -> &'a mut serde_json::Map<String, Value> {
        let mut other = false;
        let d = p.d.as_object_mut().expect("profile");
        let st = d
            .entry("fiesta")
            .or_insert_with(|| json!({"ap": 0, "claimed": [], "on": 1}))
            .as_object_mut()
            .expect("fiesta");
        st.entry("ap").or_insert(json!(0));
        st.entry("claimed").or_insert_with(|| json!([]));
        st.entry("on").or_insert(json!(1));
        let key = self
            .edition(now)
            .map_or(json!("electro"), |e| e["key"].clone());
        if *st.entry("edition").or_insert_with(|| key.clone()) != key {
            // another edition: its own track
            other = true;
            st.insert("edition".into(), key);
            st.insert("ap".into(), json!(0));
            st.insert("claimed".into(), json!([]));
        }
        if other {
            p.mark_dirty();
        }
        p.d["fiesta"].as_object_mut().expect("fiesta")
    }

    /// `level`: (level reached, points in the next level, the next level's points).
    fn level(&self, ap: i64, now: f64) -> (i64, i64, i64) {
        let mut ap = ap;
        let mut lv = 0;
        for row in self.track(now) {
            let need = row["ap"].as_i64().unwrap_or(0);
            if ap < need {
                return (lv, ap, need);
            }
            ap -= need;
            lv += 1;
        }
        let last = self
            .track(now)
            .last()
            .and_then(|r| r["ap"].as_i64())
            .unwrap_or(1);
        (lv, last, last)
    }

    /// `point_cmd`: `Birthday2025PointRewardCommand`.
    fn point_cmd(&self, p: &mut Profile, open: bool, now: f64) -> Msg {
        let ap = self
            .ensure(p, now)
            .get("ap")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let claimed: Vec<Value> = p.d["fiesta"]["claimed"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let (lv, cur, need) = self.level(ap, now);
        let shows: Vec<Value> = self
            .track(now)
            .iter()
            .map(|r| {
                let (loot, amount) = r["items"]
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(Value::as_array)
                    .map(|x| {
                        (
                            x.first().cloned().unwrap_or(json!("")),
                            x.get(1).cloned().unwrap_or(json!(0)),
                        )
                    })
                    .unwrap_or((json!(""), json!(0)));
                json!({"_": "EventLootShowCommand", "lootId": loot, "bg": "", "lootAmount": amount})
            })
            .collect();
        let mut claimed = claimed;
        claimed.sort_by_key(|v| v.as_i64().unwrap_or(0));
        (
            "Birthday2025PointRewardCommand".to_string(),
            json!({"openWindow": open, "curRewardLevel": lv, "curPoints": cur,
                   "curLevelPoints": need, "lootShowCommandList": shows,
                   "claimedIndexes": claimed}),
        )
    }

    /// `gate_cmd`: the entry window's list (`Birthday2025GateWindowCommand`).
    pub fn gate_cmd(&self, p: &mut Profile, now: f64) -> Msg {
        let on = self
            .ensure(p, now)
            .get("on")
            .and_then(Value::as_i64)
            .unwrap_or(1);
        let coupon = self.d["voucher"].as_str().unwrap_or("");
        let cmds: Vec<Value> = self.d["difficulties"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|z| {
                let o = self.reward(z["gate"].as_str().unwrap_or(""), now);
                let probs: Vec<Value> = o["chance"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        json!({
                            "_": "LootProbabilityModule", "lootId": r[0],
                            "minLootAmount": r[1], "maxLootAmount": r[1],
                            "probabilityPercentage": (r[2].as_f64().unwrap_or(0.0) * 100000.0).round_ties_even() / 1000.0,
                        })
                    })
                    .collect();
                let mut shows: Vec<Value> = o["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|r| {
                        json!({"_": "EventLootShowCommand", "lootId": r[0], "lootAmount": r[1], "bg": ""})
                    })
                    .collect();
                if let Some(ep) = o.get("ep").and_then(Value::as_i64).filter(|e| *e > 0) {
                    shows.insert(0, json!({"_": "EventLootShowCommand", "lootId": "currency_experience",
                                           "lootAmount": ep, "bg": ""}));
                }
                json!({
                    "_": "Birthday2025GateRewardCommand", "level": z["level"],
                    "costAmount": z["voucher"], "costLootId": coupon,
                    "lootProbabilityModuleList": probs, "lootShowCommandList": shows,
                })
            })
            .collect();
        (
            "Birthday2025GateWindowCommand".to_string(),
            json!({"curLevel": on, "curLootAmount": p.resource(coupon) as i64, "commandList": cmds}),
        )
    }

    /// `claim`: a reached level's reward (0: every reached level), then the window and the money.
    fn claim(
        &self,
        p: &mut Profile,
        level: i64,
        now: f64,
        give: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let ap = self.ensure(p, now)["ap"].as_i64().unwrap_or(0);
        let reached = self.level(ap, now).0;
        let claimed = p.d["fiesta"]["claimed"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let todo: Vec<i64> = (1..=reached)
            .filter(|l| (level == 0 || *l == level) && !claimed.contains(&json!(l)))
            .collect();
        let mut msgs = Vec::new();
        for &l in &todo {
            p.mark_dirty();
            if let Some(a) = p.d["fiesta"]["claimed"].as_array_mut() {
                a.push(json!(l));
            }
            let row = &self.track(now)[l as usize - 1];
            for it in row["items"].as_array().into_iter().flatten() {
                if let (Some(loot), Some(n)) = (it[0].as_str(), it[1].as_i64()) {
                    msgs.extend(give(p, loot, n));
                }
            }
        }
        if !todo.is_empty() {
            log(&format!("   Fiesta Gate reward line: {todo:?}"));
        }
        msgs.insert(0, self.point_cmd(p, false, now));
        msgs
    }

    fn active(&self, cal: &EventCalendar, now: f64) -> bool {
        cal.is_active("fiesta", now)
    }

    fn difficulty(&self, key: &str, want: &Value) -> Option<&Value> {
        let all = self.d["difficulties"].as_array()?;
        all.iter().find(|z| z[key] == *want)
    }

    /// The running edition's drop table of a Fiesta gate.
    pub fn table(&self, gate: &str, now: f64) -> Option<&Value> {
        self.difficulty("gate", &json!(gate))?;
        Some(self.reward(gate, now))
    }

    /// `enter`: a difficulty chosen in the window. A gate still running (left between waves) goes on without a second payment.
    pub fn enter(
        &self,
        f: &Value,
        gates: &EventPortals,
        cal: &EventCalendar,
        p: &mut Profile,
        now: f64,
    ) -> Entry {
        let level = f.get("level").and_then(Value::as_i64).unwrap_or(0);
        let known = self.difficulty("level", &json!(level));
        let Some(z) = known.filter(|_| self.active(cal, now)) else {
            return Entry::Window(vec![self.gate_cmd(p, now)]);
        };
        if level > self.ensure(p, now)["on"].as_i64().unwrap_or(1) {
            let no = Shop::screen("Clear the previous difficulty first.");
            return Entry::Window(vec![self.gate_cmd(p, now), no]);
        }
        let gate = z["gate"].as_str().unwrap_or("").to_string();
        if gates.running(&gate, p, cal, now) {
            return Entry::Go { gate, price: None };
        }
        let price = z["voucher"].as_i64().unwrap_or(0);
        if (p.resource(self.coupon()) as i64) < price {
            let no = Shop::screen_key("bday2025_entry_info", false, &[]);
            return Entry::Window(vec![self.gate_cmd(p, now), no]);
        }
        let price = Some(price);
        Entry::Go { gate, price }
    }

    pub fn coupon(&self) -> &str {
        self.d["voucher"].as_str().unwrap_or("")
    }

    /// The log line of a paid entry.
    pub fn paid(&self, gate: &str) -> String {
        let z = self.difficulty("gate", &json!(gate));
        z.map_or(String::new(), |z| {
            let name = z["name"].as_str().unwrap_or("");
            format!("   Fiesta Gate {name}: {} coupons", z["voucher"])
        })
    }

    /// `on_finish`: the gate is over; the points, and the next difficulty opens.
    pub fn finish(&self, gate: &str, p: &mut Profile, now: f64, log: &dyn Fn(&str)) -> Vec<Msg> {
        let Some(z) = self.difficulty("gate", &json!(gate)) else {
            return Vec::new();
        };
        let order = z["order"].as_i64().unwrap_or(1);
        let more = match self.edition(now) {
            Some(e) => &e["ap"][order as usize - 1],
            None => &z["ap"],
        };
        let got = more.as_i64().unwrap_or(0);
        let next = z["level"].as_i64().unwrap_or(0) * 2;
        let known = self.difficulty("level", &json!(next)).is_some();
        let st = self.ensure(p, now);
        let before = st["ap"].as_i64().unwrap_or(0);
        let ap = before + got;
        st.insert("ap".into(), json!(ap));
        if known && st["on"].as_i64().unwrap_or(1) < next {
            st.insert("on".into(), json!(next));
        }
        p.mark_dirty();
        let lv = self.level(ap, now).0;
        let name = z["name"].as_str().unwrap_or("");
        log(&format!(
            "   Fiesta Gate {name} ended: +{got} AP (total {ap}, level {lv})"
        ));
        let mut msgs = vec![Shop::screen_big(&format!("+{got} Activity Points"))];
        if order == 1 {
            crate::ranks::grant_title(p, TITLE_TRANQUIL);
        }
        if lv > self.level(before, now).0 {
            msgs.push(self.point_cmd(p, false, now));
        }
        msgs
    }

    /// `handle`: the points window and a claim. `None`: another request.
    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &self,
        name: &str,
        f: &Value,
        shop: &Shop,
        items: &ItemData,
        cal: &EventCalendar,
        p: &mut Profile,
        now: f64,
        give: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        let open = self.active(cal, now);
        match name {
            "Birthday2025PointRewardRequest" => {
                let window = f.get("openWindow").is_some_and(lo_core::settings::truthy);
                if !open && !window {
                    return Some(Vec::new());
                }
                Some(vec![self.point_cmd(p, window, now)])
            }
            "Birthday2025ClaimRequest" => {
                let level = f.get("rewardLevel").and_then(Value::as_i64).unwrap_or(0);
                let mut out = self.claim(p, level, now, give, log);
                out.extend(shop.money_msgs(items, p));
                Some(out)
            }
            _ => None,
        }
    }
}
