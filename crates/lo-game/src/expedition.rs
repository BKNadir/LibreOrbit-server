//! Deep Space Echoes (`echoes.py`): the portals, the state of the month, the windows. The levels themselves are in `echoes`.

use crate::bundles::Msg;
use crate::items::ItemData;
use crate::shop::Shop;
use chrono::Datelike;
use lo_data::GameData;
use serde_json::{Value, json};

const ECHO_FILE: &str = "new_systems.json";

pub struct Expedition {
    /// `pve_modes.json`'s `echoes`, with `new_systems.json`'s chests by level (`qfc.echo_box`).
    pub(crate) d: Value,
    /// Seconds between two alien shots.
    pub(crate) shot_sec: f64,
}

impl Expedition {
    pub fn load(data: &GameData) -> Result<Expedition, String> {
        let d = data
            .raw("pve_modes.json")
            .map_err(|e| format!("pve_modes.json: {e}"))?;
        let mut d = d["echoes"].clone();
        let systems = data
            .raw(ECHO_FILE)
            .map_err(|e| format!("{ECHO_FILE}: {e}"))?;
        d["echo_level"] = systems["qfc"]["echo_level"].clone();
        let npc = data
            .load("npc.json")
            .map_err(|e| format!("npc.json: {e}"))?;
        let shot = npc["combat"]["npc_attack_interval_sec"].as_f64();
        Ok(Expedition {
            d,
            shot_sec: shot.unwrap_or(1.1),
        })
    }

    pub fn handles(name: &str) -> bool {
        matches!(
            name,
            "ExpeditionSelectShipRequest"
                | "ExpeditionShipListRequest"
                | "ExpeditionInfoRequest"
                | "ExpeditionResetRequest"
                | "ExpeditionBuyTicketRequest"
                | "ExpeditionJumpTargetLevelRequest"
        )
    }

    /// `Echoes.portals`: the entrance in the company's X-1 and the Command Hall's portals.
    pub fn portals(
        &self,
        links: &crate::map_links::MapLinks,
        p: &lo_save::Profile,
        map_id: i64,
    ) -> Vec<Value> {
        let fac = p.d["pilot"].get("factionId").and_then(Value::as_i64);
        let home = crate::extra_portals::home_map(fac);
        let entry = self.d["entry"].as_str().unwrap_or("X-1");
        let mut out = Vec::new();
        if links.map_class(map_id) == entry && map_id == home {
            let (w, h) = links.map_size(map_id);
            out.push(json!({
                "gateId": 155_900_000, "x": w / 2 + 710, "y": h / 2 - 240,
                "target": self.d["hall"], "designId": self.d["portal"], "gate": "echoes",
                "windowed": "echoes_entry", "arrival": [10000, 6300],
            }));
        } else if Some(map_id) == self.d["hall"].as_i64() {
            out.extend([
                json!({"gateId": 155_900_001, "x": 9270, "y": 6480, "target": 0,
                       "designId": 301, "gate": "echoes", "windowed": "echoes_start",
                       "tooltip": "window_dse_title", "in_place": true}),
                json!({"gateId": 155_900_002, "x": 9910, "y": 6840, "target": 0,
                       "gate": "echoes", "windowed": "echoes_ship",
                       "tooltip": "window_dse_choose_ship_info", "in_place": true}),
                json!({"gateId": 155_900_003, "x": 10650, "y": 6220, "target": 0,
                       "designId": 1, "gate": "echoes", "windowed": "echoes_exit",
                       "tooltip": "ttip_jumpgate", "hint_target": home, "in_place": true}),
            ]);
        }
        out
    }

    fn period(now: f64) -> String {
        lo_core::pytime::localtime(now as i64)
            .map(|t| t.at.format("%Y-%m").to_string())
            .unwrap_or_default()
    }

    pub(crate) fn state(&self, p: &mut lo_save::Profile, now: f64) {
        let period = Self::period(now);
        {
            let d = p.d.as_object_mut().expect("profile");
            let pve = d
                .entry("pve")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .expect("pve");
            let s = pve
                .entry("echoes")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .expect("echoes");
            if s.get("period").and_then(Value::as_str) != Some(period.as_str()) {
                let first = s.get("first").cloned().unwrap_or_else(|| json!([]));
                let top = s.get("highest").and_then(Value::as_i64).unwrap_or(0);
                s.clear();
                s.insert("period".into(), json!(period));
                s.insert("level".into(), json!(1));
                s.insert("highest".into(), json!(0));
                s.insert("duration".into(), json!(0));
                s.insert("first".into(), first);
                s.insert("roster".into(), json!([]));
                s.insert("none".into(), json!([]));
                s.insert("order".into(), json!({}));
                s.insert("run".into(), json!(false));
                if top > 0 {
                    s.insert("title_pending".into(), json!(true));
                }
            }
            s.entry("level".to_string()).or_insert(json!(1));
            s.entry("highest".to_string()).or_insert(json!(0));
            s.entry("duration".to_string()).or_insert(json!(0));
            s.entry("first".to_string()).or_insert_with(|| json!([]));
            s.entry("roster".to_string()).or_insert_with(|| json!([]));
            s.entry("none".to_string()).or_insert_with(|| json!([]));
            s.entry("order".to_string()).or_insert_with(|| json!({}));
            s.entry("run".to_string()).or_insert(json!(false));
        }
        p.mark_dirty();
    }

    pub(crate) fn ship_cmd(&self, items: &ItemData, p: &mut lo_save::Profile, sid: &str) -> Value {
        let s = p.d["ships"][sid].clone();
        let loot = s["lootId"].as_str().unwrap_or("").to_string();
        let row = &items.e["ships"][&loot];
        let active = p.d["active_ship"].as_str() == Some(sid);
        let g = if active {
            p.d["ship"].clone()
        } else {
            s.get("hull").cloned().unwrap_or_else(|| json!({}))
        };
        let cfg = p.config(None, Some(sid));
        let hp = row["hp"].as_i64().unwrap_or(0);
        let none = p.d["pve"]["echoes"]["none"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|x| x.as_i64() == s["hangarId"].as_i64());
        json!({
            "_": "ExpeditionShipCommand",
            "hangarId": s["hangarId"],
            "generators": cfg.get("generators").and_then(Value::as_array).map_or(0, Vec::len),
            "maxNano": hp,
            "nano": g.get("nanoHull").and_then(Value::as_i64).unwrap_or(0),
            "maxShield": if active { p.d["ship"].get("shieldMax").and_then(Value::as_i64).unwrap_or(0) } else { 0 },
            "extras": cfg.get("extra").and_then(Value::as_array).map_or(0, Vec::len),
            "hp": g.get("hitPoints").and_then(Value::as_i64).unwrap_or(hp),
            "modules": cfg.get("upgrades").and_then(Value::as_array).map_or(0, Vec::len),
            "destroyed": none,
            "lootId": p.ship_look(Some(sid)),
            "shield": if active { p.d["ship"].get("shield").and_then(Value::as_i64).unwrap_or(0) } else { 0 },
            "maxHp": hp,
            "lasers": cfg.get("laser").and_then(Value::as_array).map_or(0, Vec::len),
            "rockets": cfg.get("rocket").and_then(Value::as_array).map_or(0, Vec::len),
        })
    }

    fn end_of_month(now: f64) -> String {
        let Some(tm) = lo_core::pytime::localtime(now as i64) else {
            return String::new();
        };
        let date = tm.at.date();
        let (y, m) = (
            date.year() + i32::from(date.month() == 12),
            date.month() % 12 + 1,
        );
        let Some(first) = chrono::NaiveDate::from_ymd_opt(y, m, 1) else {
            return String::new();
        };
        let last = first - chrono::Duration::days(1);
        format!("{} 23:59", last.format("%d.%m.%Y"))
    }

    pub(crate) fn level_row(&self, n: i64) -> Value {
        self.d["levels"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["level"].as_i64() == Some(n))
            .cloned()
            .unwrap_or_else(|| json!({}))
    }

    pub(crate) fn info_cmd(&self, p: &mut lo_save::Profile, now: f64) -> Msg {
        self.state(p, now);
        // last month's first place: its title
        let st = p.d["pve"]["echoes"].as_object_mut();
        if st.is_some_and(|s| s.shift_remove("title_pending").is_some_and(|v| v == true)) {
            let mut ranks = self.d["ranking"].as_array().into_iter().flatten();
            let first = ranks.find(|r| r["from_"] == 1);
            if let Some(title) = first.and_then(|r| r["title"].as_str()) {
                crate::ranks::grant_title(p, title);
            }
        }
        let st = p.d["pve"]["echoes"].clone();
        let highest = st["highest"].as_i64().unwrap_or(0);
        let level = st["level"].as_i64().unwrap_or(1);
        let count = self.d["levels"].as_array().map_or(0, Vec::len) as i64;
        let n = level.min(count);
        let lvl = self.level_row(n);
        let pl = &p.d["pilot"];
        let user = pl.get("userName").cloned().unwrap_or(json!(""));
        let uid = pl.get("userId").and_then(Value::as_i64).unwrap_or(0);
        let fac = pl.get("factionId").and_then(Value::as_i64).unwrap_or(1);
        let ranks: Vec<Value> = if highest > 0 {
            vec![json!({
                "_": "ExpeditionRankUserInfoCommand", "rank": 1, "curLevel": highest,
                "clearanceTime": st["duration"].as_i64().unwrap_or(0),
                "userId": uid, "userName": user,
            })]
        } else {
            Vec::new()
        };
        let rewards: Vec<Value> = self.d["ranking"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                json!({
                    "_": "RankRewardCommand", "rankType": 13,
                    "rewardContentModuleList": r["items"].as_array().into_iter().flatten()
                        .map(|x| json!({"_": "RewardModule", "lootId": x[0], "amount": x[1]}))
                        .collect::<Vec<_>>(),
                    "rewardRange": {"_": "RankRewardRangeModule", "from": r["from_"], "to": r["e"]},
                })
            })
            .collect();
        let first_done = st["first"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|x| x.as_i64() == Some(n));
        let firsts: Vec<Value> = if first_done {
            Vec::new()
        } else {
            lvl["first"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| {
                    let amount = x[1]
                        .as_i64()
                        .or_else(|| {
                            x[1].as_array()
                                .and_then(|a| a.first())
                                .and_then(Value::as_i64)
                        })
                        .unwrap_or(0);
                    json!({"_": "ExpeditionRewardCommand", "lootId": x[0], "amount": amount})
                })
                .collect()
        };
        let rep = &self.d["repeat"];
        let uridium = rep["uridium_base"].as_i64().unwrap_or(0)
            + rep["uridium_level"].as_i64().unwrap_or(0) * n;
        let ucb =
            rep["ucb_base"].as_i64().unwrap_or(0) + rep["ucb_level"].as_i64().unwrap_or(0) * n;
        (
            "ExpeditionInfoCommand".to_string(),
            json!({
                "keyCount": p.resource(self.d["ticket"].as_str().unwrap_or("")) as i64,
                "curLevel": n,
                "rankRewards": rewards,
                "ranks": ranks,
                "failureCondition": "window_dse_fail_con1",
                "victoryCondition": "window_dse_vic_con1",
                "conditionNpcId": 0,
                "firstRewards": firsts,
                "expeditionClearanceTimeCommand": {
                    "_": "ExpeditionClearanceTimeCommand",
                    "seconds": st["duration"].as_i64().unwrap_or(0),
                    "faction": {"_": "FactionModule", "faction": fac},
                    "userName": user,
                    "shipLootId": p.ship_look(None),
                    "userId": uid,
                },
                "eventEndTime": Self::end_of_month(now),
                "timeLimit": lvl.get("duration_sec").and_then(Value::as_i64)
                    .unwrap_or_else(|| self.d["duration_sec"].as_i64().unwrap_or(0)),
                "popup": false,
                "myRank": if highest > 0 { 1 } else { -1 },
                "normalRewards": [
                    {"_": "ExpeditionRewardCommand", "lootId": "currency_uridium", "amount": uridium},
                    {"_": "ExpeditionRewardCommand", "lootId": "ammunition_laser_ucb-100", "amount": ucb},
                ],
                "maxLevel": highest,
            }),
        )
    }

    /// `ship_list`: every ship of the hangar.
    pub fn ship_list(&self, items: &ItemData, p: &mut lo_save::Profile, now: f64) -> Msg {
        self.state(p, now);
        let mut sids: Vec<String> = p.d["ships"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, s)| !s.get("on_loan").is_some_and(lo_core::settings::truthy))
            .map(|(k, _)| k.clone())
            .collect();
        sids.sort_by_key(|k| k.parse::<i64>().unwrap_or(0));
        let ships: Vec<Value> = sids
            .iter()
            .map(|sid| self.ship_cmd(items, p, sid))
            .collect();
        (
            "ExpeditionShipListCommand".to_string(),
            json!({"shipCommands": ships}),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &self,
        name: &str,
        shop: &Shop,
        items: &ItemData,
        p: &mut lo_save::Profile,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        if name == "ExpeditionShipListRequest" {
            return vec![self.ship_list(items, p, now)];
        }
        if name == "ExpeditionInfoRequest" {
            return vec![self.info_cmd(p, now)];
        }
        if name == "ExpeditionResetRequest" {
            self.state(p, now);
            if let Some(s) = p.d["pve"]["echoes"].as_object_mut() {
                s.insert("level".into(), json!(1));
                s.insert("roster".into(), json!([]));
                s.insert("none".into(), json!([]));
                s.insert("order".into(), json!({}));
                s.insert("run".into(), json!(false));
            }
            p.mark_dirty();
            log("   Echoes reset");
            return vec![self.info_cmd(p, now)];
        }
        if name == "ExpeditionBuyTicketRequest" {
            self.state(p, now);
            let price = self.d["ticket_price"].as_i64().unwrap_or(0);
            let money = p.d["pilot"]
                .get("uridium")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let ok = money >= price as f64;
            let stack = if ok {
                json!({"_": "BaseStackCommand", "type": 0, "enumBaseKey": 0, "stringBasekey": "", "argsList": []})
            } else {
                shop.stack_msg("eqt_error_generic")
            };
            let mut out = vec![(
                "ExpeditionBuyTicketCommand".to_string(),
                json!({"result": ok, "stack": stack}),
            )];
            if ok {
                crate::ranks::gain_currency(
                    p,
                    "uridium",
                    -price,
                    Some("buy_expedition_ticket"),
                    "",
                );
                let ticket = self.d["ticket"].as_str().unwrap_or("");
                crate::ranks::add_resource(items, p, ticket, 1);
                out.extend(shop.money_msgs(items, p));
            }
            out.push(self.info_cmd(p, now));
            return out;
        }
        if name == "ExpeditionJumpTargetLevelRequest" {
            self.state(p, now);
            let target = f
                .get("jumpTargetLevel")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let top = p.d["pve"]["echoes"]["highest"].as_i64().unwrap_or(0);
            let level = p.d["pve"]["echoes"]["level"].as_i64().unwrap_or(1);
            let targets: Vec<i64> = self.d["jump"]["targets"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
                .collect();
            let cost = self.d["jump"]["cost_block"].as_i64().unwrap_or(0) * ((target - 1) / 5);
            let money = p.d["pilot"]
                .get("uridium")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let mut ok = targets.contains(&target) && level < target && target <= top;
            if ok && money >= cost as f64 {
                crate::ranks::gain_currency(p, "uridium", -cost, Some("expedition_jump"), "");
                if let Some(s) = p.d["pve"]["echoes"].as_object_mut() {
                    s.insert("level".into(), json!(target));
                }
                p.mark_dirty();
                log(&format!("   Echoes: skipped to level {target} ({cost} U)"));
            } else {
                ok = false;
            }
            let stack = if ok {
                json!({"_": "BaseStackCommand", "type": 0, "enumBaseKey": 0, "stringBasekey": "", "argsList": []})
            } else {
                shop.stack_msg("eqt_error_generic")
            };
            let mut out = vec![(
                "ExpeditionJumpTargetLevelCommand".to_string(),
                json!({"result": ok, "stack": stack}),
            )];
            if !ok {
                let (n, f) = items.legacy("0|A|STM|eqt_error_generic");
                out.push((n.to_string(), f));
            }
            if ok {
                out.extend(shop.money_msgs(items, p));
            }
            out.push(self.info_cmd(p, now));
            return out;
        }
        self.select_ships(shop, p, f, now, log)
    }
}
