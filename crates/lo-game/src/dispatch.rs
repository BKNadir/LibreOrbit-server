//! Dispatch (`dispatch.py`), first part: the slot line, the retrievers' lists, the gates' list and a retriever's
//! reward package. Sending, instant completion, collecting and gate dispatch come next.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};

/// The inventory updates a Dispatch action needs (`inventory.update_msgs`, bound by the session).
pub type Updates<'a> =
    dyn Fn(&mut Profile, &mut lo_core::pyrandom::Random, &[String], &[i64]) -> Vec<Msg> + 'a;

const AVAILABLE: i64 = 0;
const IN_PROGRESS: i64 = 1;
const READY: i64 = 2;

/// Dispatch's own gate ids (`DISPATCH_ID`), different from the Galaxy Gates' uids.
pub const DISPATCH_ID: [(&str, i64); 10] = [
    ("alpha", 1),
    ("beta", 2),
    ("gamma", 3),
    ("delta", 5),
    ("epsilon", 8),
    ("zeta", 9),
    ("kappa", 10),
    ("lambda", 11),
    ("kronos", 12),
    ("streuner", 19),
];

pub struct Dispatch {
    /// `dispatch.json`.
    pub d: Value,
}

impl Dispatch {
    pub fn load(data: &GameData) -> Result<Dispatch, String> {
        let d = data
            .raw("dispatch.json")
            .map_err(|e| format!("dispatch.json: {e}"))?;
        Ok(Dispatch { d })
    }

    /// `st`: the profile's dispatch section.
    fn ensure<'a>(&self, p: &'a mut Profile) -> &'a mut Map<String, Value> {
        let d = p.d.as_object_mut().expect("profile");
        let st = d
            .entry("dispatch")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("dispatch");
        st.entry("slot")
            .or_insert_with(|| self.d["slots"]["start"].clone());
        st.entry("sent").or_insert_with(|| json!({}));
        st.entry("gates").or_insert_with(|| json!({}));
        st
    }

    fn slot(p: &Profile) -> i64 {
        p.d["dispatch"]["slot"].as_i64().unwrap_or(2)
    }

    /// `slot_info`: `DispatchSlotInfoCommand`.
    pub fn slot_info(&self, p: &mut Profile) -> Msg {
        self.ensure(p);
        let busy = p.d["dispatch"]["sent"].as_object().map_or(0, Map::len) as i64;
        let slot = Self::slot(p);
        (
            "DispatchSlotInfoCommand".to_string(),
            json!({"currentMaxSlotCount": slot, "availableSlotCount": slot - busy}),
        )
    }

    /// `event`: `DispatchActiveEventCommand`.
    fn event(&self, cal: &EventCalendar, now: f64) -> Msg {
        let kind = if cal.is_active("dispatch_day", now) {
            1
        } else if cal.is_active("gg_double_reward", now) {
            2
        } else {
            0
        };
        (
            "DispatchActiveEventCommand".to_string(),
            json!({"activeEvent": kind}),
        )
    }

    /// `retriever_list`: `DispatchGetRetrieverListCommand` for the sendable or in-progress retrievers.
    pub fn retriever_list(
        &self,
        p: &mut Profile,
        settings: &Settings,
        cal: &EventCalendar,
        status: i64,
        now: f64,
    ) -> Vec<Msg> {
        self.ensure(p);
        let lst: Vec<Value> = if status == AVAILABLE {
            let mut rows: Vec<(i64, &Value)> = self.d["collectors"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, r)| Some((k.parse::<i64>().ok()?, r)))
                .collect();
            rows.sort_by_key(|(i, _)| *i);
            rows.into_iter()
                .map(|(i, r)| {
                    json!({
                        "_": "DispatchModule",
                        "duration": settings.duration(
                            r["duration_sec"].as_i64().unwrap_or(0), Some("dispatch")),
                        "id": i,
                        "slotId": 0,
                    })
                })
                .collect()
        } else {
            let mut rows: Vec<(i64, String, Value)> = p.d["dispatch"]["sent"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(s, g)| Some((s.parse::<i64>().ok()?, s.clone(), g.clone())))
                .collect();
            rows.sort_by_key(|(i, _, _)| *i);
            rows.into_iter()
                .map(|(i, _, g)| {
                    let left = g["end_time"].as_f64().unwrap_or(0.0) - now;
                    json!({
                        "_": "DispatchModule",
                        "duration": left.max(0.0) as i64,
                        "id": g["id"],
                        "slotId": i,
                    })
                })
                .collect()
        };
        vec![
            (
                "DispatchGetRetrieverListCommand".to_string(),
                json!({"statusType": status, "retrieverList": lst}),
            ),
            self.event(cal, now),
        ]
    }

    /// `fixed`: the series' items on each run (the tier table or the old fixed x linear tier).
    fn fixed(&self, r: &Value) -> Vec<(String, i64)> {
        let series = r["series"].as_str().unwrap_or("");
        let tier = r["tier"].as_i64().unwrap_or(1);
        if let Some(tab) = self.d["fixed_tier"].get(series).and_then(Value::as_object) {
            return tab
                .iter()
                .filter_map(|(l, v)| {
                    let n = v
                        .get((tier - 1) as usize)
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    (n > 0).then(|| (l.clone(), n))
                })
                .collect();
        }
        let f = 1.0 + self.d["tier_increase"].as_f64().unwrap_or(0.0) * (tier - 1) as f64;
        self.d["fixed"][series]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(l, n)| {
                (
                    l.clone(),
                    1.max(crate::upgrades::round_half_even(
                        n.as_f64().unwrap_or(0.0) * f,
                    )),
                )
            })
            .collect()
    }

    /// `amount`: a random item's amount at the tier.
    fn amount(&self, x: &str, r: &Value) -> i64 {
        let tier = r["tier"].as_i64().unwrap_or(1);
        if let Some(tab) = self.d["tier_count"].get(x).and_then(Value::as_array)
            && tier > 1
        {
            return tab
                .get((tier - 1) as usize)
                .and_then(Value::as_i64)
                .unwrap_or(1);
        }
        let single = self.d["single"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(x)));
        if single {
            return 1;
        }
        let base = self.d["base_count"]
            .get(x)
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        1.max(crate::upgrades::round_half_even(
            base * (1.0 + self.d["tier_increase"].as_f64().unwrap_or(0.0) * (tier - 1) as f64),
        ))
    }

    /// The active events' rewards for a retriever (`event_ranges`).
    fn event_ranges(&self, code: &str, cal: &EventCalendar, now: f64) -> Vec<(String, [i64; 2])> {
        let mut out: Vec<(String, [i64; 2])> = Vec::new();
        for (ev, items) in self.d["event_rewards"].as_object().into_iter().flatten() {
            if !cal.is_active(ev, now) {
                continue;
            }
            for (l, rngs) in items.as_object().into_iter().flatten() {
                let Some(r) = rngs.get(code).and_then(Value::as_array) else {
                    continue;
                };
                let lo = r.first().and_then(Value::as_i64).unwrap_or(0);
                let hi = r.get(1).and_then(Value::as_i64).unwrap_or(lo);
                out.push((l.clone(), [lo, hi]));
            }
        }
        out
    }

    /// `reward_package`: `DispatchGetRewardPackageCommand`.
    pub fn reward_package(&self, f: &Value, cal: &EventCalendar, now: f64) -> Option<Vec<Msg>> {
        let rid = f.get("dispatchId").map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })?;
        let r = self.d["collectors"].get(&rid)?;
        let code = r["code"].as_str().unwrap_or("");
        let fixed = self.fixed(r);
        let pool: Vec<String> = self.d["rewards"][code]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .filter(|x| !fixed.iter().any(|(l, _)| l == x))
            .collect();
        let total: f64 = pool
            .iter()
            .map(|x| {
                self.d["sparse"]
                    .get(x)
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0)
            })
            .sum();
        let mut lst: Vec<Value> = fixed
            .iter()
            .map(|(l, n)| {
                json!({"_": "DispatchRewardModule", "lootId": l, "amount": n, "chance": 100})
            })
            .collect();
        let count = self.d["reward_count"].as_f64().unwrap_or(0.0);
        for x in &pool {
            let w = self.d["sparse"]
                .get(x)
                .and_then(Value::as_f64)
                .unwrap_or(1.0);
            let chance = 1.max(crate::upgrades::round_half_even(
                100.0 * count * w / if total == 0.0 { 1.0 } else { total },
            ));
            lst.push(json!({
                "_": "DispatchRewardModule",
                "lootId": x,
                "amount": self.amount(x, r),
                "chance": chance,
            }));
        }
        for (l, rng) in self.event_ranges(code, cal, now) {
            lst.push(json!({
                "_": "DispatchRewardModule", "lootId": l, "amount": rng[0], "chance": 100,
            }));
        }
        Some(vec![(
            "DispatchGetRewardPackageCommand".to_string(),
            json!({"name": r["name"], "rewards": lst}),
        )])
    }

    /// The dispatchable gate keys, in the gates' order (`gate_keys`).
    fn gate_keys(&self, gates: &crate::gates::Gates) -> Vec<String> {
        gates.d["gates"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .filter(|k| DISPATCH_ID.iter().any(|(x, _)| x == k))
            .collect()
    }

    fn dispatch_gate_id(key: &str) -> i64 {
        DISPATCH_ID
            .iter()
            .find(|(k, _)| *k == key)
            .map_or(0, |(_, i)| *i)
    }

    /// `gate_list`: `DispatchGetGateListCommand` (every dispatchable gate).
    pub fn gate_list(
        &self,
        p: &mut Profile,
        gates: &crate::gates::Gates,
        settings: &Settings,
        now: f64,
    ) -> Vec<Msg> {
        self.ensure(p);
        let duration = settings.duration(
            self.d["gate"]["duration_sec"].as_i64().unwrap_or(0),
            Some("dispatch"),
        );
        let out: Vec<Value> = self
            .gate_keys(gates)
            .iter()
            .map(|key| {
                let gid = Self::dispatch_gate_id(key);
                if let Some(end) = p.d["dispatch"]["gates"].get(key).and_then(Value::as_f64) {
                    let left = end - now;
                    json!({
                        "_": "DispatchGateModule",
                        "gateId": gid,
                        "status": if left > 0.0 { IN_PROGRESS } else { READY },
                        "timeLeft": left.max(0.0) as i64,
                    })
                } else {
                    json!({
                        "_": "DispatchGateModule",
                        "gateId": gid,
                        "status": AVAILABLE,
                        "timeLeft": duration,
                    })
                }
            })
            .collect();
        vec![(
            "DispatchGetGateListCommand".to_string(),
            json!({"gateList": out}),
        )]
    }

    fn loot(l: &str, n: i64) -> Value {
        json!({"_": "LootModule", "lootId": l, "amount": n, "modifier": ""})
    }

    fn pairs(v: &Value) -> Vec<(String, i64)> {
        v.as_object()
            .into_iter()
            .flatten()
            .filter_map(|(l, n)| Some((l.clone(), n.as_i64()?)))
            .collect()
    }

    fn free_slot(p: &Profile) -> Option<i64> {
        (1..=Self::slot(p)).find(|s| p.d["dispatch"]["sent"].get(s.to_string()).is_none())
    }

    /// `send`: `DispatchSendRetrieverRequest` (fee, free slot, the dispatch record).
    #[allow(clippy::too_many_arguments)]
    pub fn send(
        &self,
        items: &crate::items::ItemData,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        updates: &Updates<'_>,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        self.ensure(p);
        let rid = f
            .get("dispatchId")
            .map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        let Some(r) = self.d["collectors"].get(&rid) else {
            return vec![(
                "DispatchMessageCommand".to_string(),
                json!({"messageType": 8}),
            )];
        };
        let Some(slot) = Self::free_slot(p) else {
            return vec![(
                "DispatchMessageCommand".to_string(),
                json!({"messageType": 4}),
            )];
        };
        let code = r["code"].as_str().unwrap_or("");
        let fee = Self::pairs(&r["fee"]);
        let mut miss: Vec<(String, i64)> = Vec::new();
        for (l, n) in &fee {
            let have = crate::inventory::count(items, p, l);
            if have < *n {
                miss.push((l.clone(), n - have));
            }
        }
        if !miss.is_empty() {
            let text = miss
                .iter()
                .map(|(l, n)| format!("'{l}': {n}"))
                .collect::<Vec<_>>()
                .join(", ");
            log(&format!("   Dispatch: not enough for {code} {{{text}}}"));
            return vec![(
                "DispatchLootMessageCommand".to_string(),
                json!({
                    "messageType": 0,
                    "loots": miss.iter().map(|(l, n)| Self::loot(l, *n)).collect::<Vec<_>>(),
                }),
            )];
        }
        let removed =
            crate::inventory::spend(items, p, &fee, "buy_SPECIAL", code).unwrap_or_default();
        let duration = settings.duration(r["duration_sec"].as_i64().unwrap_or(0), Some("dispatch"));
        let end = now + duration as f64;
        p.d["dispatch"]["sent"][slot.to_string()] = json!({"id": rid.parse::<i64>().unwrap_or(0),
                                                           "end_time": end});
        p.mark_dirty();
        p.ach("dispatch_send", json!({"code": code}));
        log(&format!(
            "   Dispatch: {code} sent (slot {slot}, {} s)",
            r["duration_sec"].as_i64().unwrap_or(0)
        ));
        let loots: Vec<String> = fee.iter().map(|(l, _)| l.clone()).collect();
        let mut msgs = updates(p, rng, &loots, &removed);
        msgs.push((
            "DispatchMessageCommand".to_string(),
            json!({"messageType": 0}),
        ));
        msgs.push(self.slot_info(p));
        msgs
    }

    /// `instant`: `DispatchInstantCompleteRequest` (the retriever's coupon).
    #[allow(clippy::too_many_arguments)]
    pub fn instant(
        &self,
        items: &crate::items::ItemData,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        updates: &Updates<'_>,
        cal: &EventCalendar,
        f: &Value,
        now: f64,
    ) -> Vec<Msg> {
        self.ensure(p);
        let slot = f
            .get("slotId")
            .map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        let Some(g) = p.d["dispatch"]["sent"].get(&slot).cloned() else {
            return vec![(
                "DispatchMessageCommand".to_string(),
                json!({"messageType": 7}),
            )];
        };
        if now >= g["end_time"].as_f64().unwrap_or(0.0) {
            return self
                .retriever_list(p, settings, cal, IN_PROGRESS, now)
                .into_iter()
                .take(1)
                .collect();
        }
        let rid = g["id"].as_i64().unwrap_or(0).to_string();
        let cost = self.d["collectors"]
            .get(&rid)
            .map(|r| Self::pairs(&r["instant"]))
            .unwrap_or_default();
        let mut miss: Vec<(String, i64)> = Vec::new();
        for (l, n) in &cost {
            let have = crate::inventory::count(items, p, l);
            if have < *n {
                miss.push((l.clone(), n - have));
            }
        }
        if !miss.is_empty() {
            return vec![(
                "DispatchLootMessageCommand".to_string(),
                json!({
                    "messageType": 0,
                    "loots": miss.iter().map(|(l, n)| Self::loot(l, *n)).collect::<Vec<_>>(),
                }),
            )];
        }
        let removed =
            crate::inventory::spend(items, p, &cost, "buy_SPECIAL", "").unwrap_or_default();
        p.d["dispatch"]["sent"][&slot]["end_time"] = json!(now);
        p.mark_dirty();
        let loots: Vec<String> = cost.iter().map(|(l, _)| l.clone()).collect();
        let mut msgs = updates(p, rng, &loots, &removed);
        msgs.extend(
            self.retriever_list(p, settings, cal, IN_PROGRESS, now)
                .into_iter()
                .take(1),
        );
        msgs
    }

    /// `buy_slot`: `DispatchBuySlotRequest`.
    pub fn buy_slot(
        &self,
        items: &crate::items::ItemData,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        updates: &Updates<'_>,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        self.ensure(p);
        let nxt = Self::slot(p) + 1;
        let max = self.d["slots"]["maximum"].as_i64().unwrap_or(5);
        if nxt > max {
            return vec![(
                "DispatchMessageCommand".to_string(),
                json!({"messageType": 11}),
            )];
        }
        let cost = Self::pairs(&self.d["slots"]["prices"][nxt.to_string()]);
        let mut miss: Vec<(String, i64)> = Vec::new();
        for (l, n) in &cost {
            let have = crate::inventory::count(items, p, l);
            if have < *n {
                miss.push((l.clone(), n - have));
            }
        }
        if !miss.is_empty() {
            return vec![(
                "DispatchLootMessageCommand".to_string(),
                json!({
                    "messageType": 0,
                    "loots": miss.iter().map(|(l, n)| Self::loot(l, *n)).collect::<Vec<_>>(),
                }),
            )];
        }
        let removed = crate::inventory::spend(items, p, &cost, "buy_SPECIAL", "dispatch_slot")
            .unwrap_or_default();
        p.d["dispatch"]["slot"] = json!(nxt);
        p.mark_dirty();
        log(&format!("   Dispatch: slot {nxt} opened"));
        let loots: Vec<String> = cost.iter().map(|(l, _)| l.clone()).collect();
        let mut msgs = updates(p, rng, &loots, &removed);
        msgs.push((
            "DispatchMessageCommand".to_string(),
            json!({"messageType": 2}),
        ));
        msgs.push(self.slot_info(p));
        let _ = now;
        msgs
    }

    /// `rewards`: one run's items (the series' fixed ones and different random ones, Dispatch Day x1.5, the
    /// event's item).
    fn rewards(
        &self,
        rid: &str,
        cal: &EventCalendar,
        rng: &mut lo_core::pyrandom::Random,
        now: f64,
    ) -> Vec<(String, i64)> {
        let r = &self.d["collectors"][rid];
        let f = if self.dispatch_day(cal, now) {
            self.d["dispatch_day_multiplier"].as_f64().unwrap_or(1.0)
        } else {
            1.0
        };
        let mut out: Vec<(String, i64)> = self
            .fixed(r)
            .into_iter()
            .map(|(l, n)| (l, 1.max(crate::upgrades::round_half_even(n as f64 * f))))
            .collect();
        let code = r["code"].as_str().unwrap_or("");
        let mut pool: Vec<String> = self.d["rewards"][code]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .filter(|x| !out.iter().any(|(l, _)| l == x))
            .collect();
        let extra = out
            .iter()
            .filter(|(l, _)| l != "currency_experience" && l != "resource_collectable_solidus")
            .count() as i64;
        let take = (self.d["reward_count"].as_i64().unwrap_or(0) - extra)
            .max(0)
            .min(pool.len() as i64);
        for _ in 0..take {
            if pool.is_empty() {
                break;
            }
            let weights: Vec<f64> = pool
                .iter()
                .map(|x| {
                    self.d["sparse"]
                        .get(x)
                        .and_then(Value::as_f64)
                        .unwrap_or(1.0)
                })
                .collect();
            let pick = rng.choices(&pool, &weights, 1)[0].clone();
            if let Some(i) = pool.iter().position(|x| *x == pick) {
                pool.remove(i);
            }
            let amount = 1.max(crate::upgrades::round_half_even(
                self.amount(&pick, r) as f64 * f,
            ));
            out.push((pick, amount));
        }
        for (l, rngs) in self.event_ranges(code, cal, now) {
            out.push((l, rng.randint(rngs[0], rngs[1])));
        }
        out
    }

    /// `collect`: `DispatchCollectRetrieverRequest` (the rewards through the shop's prize multipliers).
    #[allow(clippy::too_many_arguments)]
    pub fn collect(
        &self,
        shop: &crate::shop::Shop,
        items: &crate::items::ItemData,
        modules: &crate::ship_module::ShipModules,
        skills: &crate::skill_tree::SkillTree,
        settings: &Settings,
        cal: &EventCalendar,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        menu: &Map<String, Value>,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        self.ensure(p);
        let slot = f
            .get("slotId")
            .map(|v| match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .unwrap_or_default();
        let Some(g) = p.d["dispatch"]["sent"].get(&slot).cloned() else {
            return vec![(
                "DispatchMessageCommand".to_string(),
                json!({"messageType": 7}),
            )];
        };
        if now < g["end_time"].as_f64().unwrap_or(0.0) {
            return vec![(
                "DispatchMessageCommand".to_string(),
                json!({"messageType": 6}),
            )];
        }
        let rid = g["id"].as_i64().unwrap_or(0).to_string();
        let got = self.rewards(&rid, cal, rng, now);
        p.d["dispatch"]["sent"]
            .as_object_mut()
            .map(|o| o.shift_remove(&slot));
        p.mark_dirty();
        let code = self.d["collectors"][&rid]["code"].clone();
        p.ach("dispatch_collect", json!({"code": code}));
        p.ach("dispatch", json!({"incident": "DISPATCH_RETRIEVER"}));
        let text = got
            .iter()
            .map(|(l, n)| format!("'{l}': {n}"))
            .collect::<Vec<_>>()
            .join(", ");
        log(&format!(
            "   Dispatch: {} collected {{{text}}}",
            self.d["collectors"][&rid]["code"].as_str().unwrap_or("")
        ));
        let mut msgs: Vec<Msg> = Vec::new();
        for (l, n) in &got {
            msgs.extend(
                shop.prize(
                    items,
                    modules,
                    skills,
                    settings,
                    Some(cal),
                    p,
                    rng,
                    menu,
                    l,
                    *n,
                    "mod",
                    now,
                    log,
                )
                .unwrap_or_default(),
            );
        }
        msgs.push((
            "DispatchLootMessageCommand".to_string(),
            json!({
                "messageType": 1,
                "loots": got.iter().map(|(l, n)| Self::loot(l, *n)).collect::<Vec<_>>(),
            }),
        ));
        msgs.push(self.slot_info(p));
        msgs.extend(
            self.retriever_list(p, settings, cal, IN_PROGRESS, now)
                .into_iter()
                .take(1),
        );
        msgs
    }

    /// `dispatch_day`: Monday and Friday (the Dispatch Day multiplier).
    fn dispatch_day(&self, cal: &EventCalendar, now: f64) -> bool {
        cal.is_active("dispatch_day", now)
    }

    fn by_dispatch_id(v: i64) -> Option<String> {
        DISPATCH_ID
            .iter()
            .find(|(_, i)| *i == v)
            .map(|(k, _)| k.to_string())
    }

    /// `send_gate`: `DispatchSendGateRequest` (a built gate at wave 1, completed once, against one GGEU).
    #[allow(clippy::too_many_arguments)]
    pub fn send_gate(
        &self,
        items: &crate::items::ItemData,
        gates: &crate::gates::Gates,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        updates: &Updates<'_>,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        self.ensure(p);
        let gid = f.get("gateId").and_then(Value::as_i64).unwrap_or(0);
        let key = Self::by_dispatch_id(gid);
        let error = |code: i64| {
            vec![(
                "DispatchMessageCommand".to_string(),
                json!({"messageType": code}),
            )]
        };
        let Some(key) = key.filter(|k| self.gate_keys(gates).iter().any(|x| x == k)) else {
            return error(3);
        };
        if p.d["dispatch"]["gates"].get(&key).is_some() {
            return error(3);
        }
        let prof = &p.d["gates"]["gates"][&key];
        if !gates.built(p, &key) || prof["wave"].as_i64().unwrap_or(0) != 0 {
            return error(3);
        }
        if prof.get("done").and_then(Value::as_i64).unwrap_or(0) == 0 {
            return error(10);
        }
        let ggeu = self.d["gate"]["ggeu"].as_str().unwrap_or("").to_string();
        let cost = vec![(ggeu.clone(), 1)];
        let have = crate::inventory::count(items, p, &ggeu);
        if have < 1 {
            return vec![(
                "DispatchLootMessageCommand".to_string(),
                json!({"messageType": 0, "loots": [Self::loot(&ggeu, 1 - have)]}),
            )];
        }
        let removed =
            crate::inventory::spend(items, p, &cost, "buy_SPECIAL", "").unwrap_or_default();
        let duration = settings.duration(
            self.d["gate"]["duration_sec"].as_i64().unwrap_or(0),
            Some("dispatch"),
        );
        p.d["dispatch"]["gates"][&key] = json!(now + duration as f64);
        let mut rec = gates.fresh(&key, p.d["gates"]["gates"].get(&key));
        rec["dispatched"] = json!(true);
        p.d["gates"]["gates"][&key] = rec;
        p.mark_dirty();
        log(&format!(
            "   Dispatch: gate {} sent",
            gates.d["gates"][&key]["name"].as_str().unwrap_or(&key)
        ));
        let mut msgs = updates(p, rng, &[ggeu], &removed);
        msgs.push((
            "DispatchMessageCommand".to_string(),
            json!({"messageType": 1}),
        ));
        msgs.extend(self.gate_list(p, gates, settings, now));
        msgs
    }

    /// `collect_gate`: `DispatchCollectGateRewardRequest` -> the refusal, or the gate that is back (no longer sent).
    pub fn collect_gate(&self, p: &mut Profile, f: &Value, now: f64) -> Result<String, Vec<Msg>> {
        self.ensure(p);
        let gid = f.get("gateId").and_then(Value::as_i64).unwrap_or(0);
        let key = Self::by_dispatch_id(gid);
        let Some(key) = key.filter(|k| p.d["dispatch"]["gates"].get(k).is_some()) else {
            return Err(vec![(
                "DispatchMessageCommand".to_string(),
                json!({"messageType": 7}),
            )]);
        };
        if now < p.d["dispatch"]["gates"][&key].as_f64().unwrap_or(0.0) {
            return Err(vec![(
                "DispatchMessageCommand".to_string(),
                json!({"messageType": 6}),
            )]);
        }
        if let Some(sent) = p.d["dispatch"]["gates"].as_object_mut() {
            sent.shift_remove(&key);
        }
        p.mark_dirty();
        p.ach("dispatch", json!({"incident": "DISPATCH_GATE"}));
        Ok(key)
    }

    /// Dispatch Day's multiplier, and what the running events add to a gate that came back.
    pub fn gate_extras(
        &self,
        cal: &EventCalendar,
        rng: &mut lo_core::pyrandom::Random,
        now: f64,
    ) -> (f64, Vec<(String, i64)>) {
        let day = self.dispatch_day(cal, now);
        let k = self.d["dispatch_day_multiplier"].as_f64().unwrap_or(1.0);
        let extra = self.event_ranges("gate", cal, now).into_iter();
        let extra = extra.map(|(l, r)| (l, rng.randint(r[0], r[1]))).collect();
        (if day { k } else { 1.0 }, extra)
    }

    /// `handle`: the requests ported so far.
    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &self,
        name: &str,
        f: &Value,
        p: &mut Profile,
        gates: &crate::gates::Gates,
        settings: &Settings,
        cal: &EventCalendar,
        now: f64,
    ) -> Option<Vec<Msg>> {
        match name {
            "DispatchGetRetrieverListRequest" => Some(self.retriever_list(
                p,
                settings,
                cal,
                f.get("statusType").and_then(Value::as_i64).unwrap_or(0),
                now,
            )),
            "DispatchGetGateListRequest" => Some(self.gate_list(p, gates, settings, now)),
            "DispatchGetRewardPackageRequest" => self.reward_package(f, cal, now),
            _ => None,
        }
    }
}
