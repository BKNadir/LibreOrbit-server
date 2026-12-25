//! Mode passes (`mode_passes.py`, `VoyagersPassCommand`/`TrinityTrialsPassCommand`): the scored monthly tracks and
//! their windows. Ported so far: the list commands (the claimed rewards come next).

use crate::bundles::Msg;
use chrono::Datelike;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};

const CLAIMED: i64 = 1;
const CLAIMABLE: i64 = 2;
const BELOW_LEVEL: i64 = 3;

pub struct ModePasses {
    /// `pve_modes.json`.
    d: Value,
}

impl ModePasses {
    pub fn load(data: &GameData) -> Result<ModePasses, String> {
        let d = data
            .raw("pve_modes.json")
            .map_err(|e| format!("pve_modes.json: {e}"))?;
        Ok(ModePasses { d })
    }

    fn period(now: f64) -> String {
        lo_core::pytime::localtime(now as i64)
            .map(|t| t.at.format("%Y-%m").to_string())
            .unwrap_or_default()
    }

    fn seconds_left(now: f64) -> i64 {
        let Some(t) = lo_core::pytime::localtime(now as i64) else {
            return 0;
        };
        let date = t.at.date();
        let (y, m) = (
            date.year() + i32::from(date.month() == 12),
            date.month() % 12 + 1,
        );
        let Some(next) =
            chrono::NaiveDate::from_ymd_opt(y, m, 1).and_then(|d| d.and_hms_opt(0, 0, 0))
        else {
            return 0;
        };
        (lo_core::pytime::timestamp(next) - now).max(0.0) as i64
    }

    fn state<'a>(
        &self,
        p: &'a mut Profile,
        name: &str,
        now: f64,
    ) -> &'a mut serde_json::Map<String, Value> {
        let period = Self::period(now);
        let old = p.d.get("passes").and_then(|g| g.get(name)).cloned();
        let stale = old
            .as_ref()
            .and_then(|s| s.get("period"))
            .and_then(Value::as_str)
            != Some(period.as_str());
        let mut carry: Vec<Value> = old
            .as_ref()
            .and_then(|s| s.get("carry"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if stale && let Some(old) = &old {
            carry.extend(self.unclaimed(p, name, old));
        }
        let d = p.d.as_object_mut().expect("profile");
        let passes = d
            .entry("passes")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("passes");
        let s = passes
            .entry(name.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("pass");
        if stale {
            s.clear();
            s.insert("period".into(), json!(period));
            s.insert("points".into(), json!(0));
            s.insert("vip".into(), json!(false));
            s.insert("claimed".into(), json!({"n": [], "v": []}));
            s.insert("carry".into(), Value::Array(carry));
        }
        s
    }

    /// `unclaimed`: a month's rewards reached but not taken (carried to the next month).
    fn unclaimed(&self, p: &Profile, name: &str, s: &Value) -> Vec<Value> {
        let points = s.get("points").and_then(Value::as_i64).unwrap_or(0);
        let lv = self.d[name]["reward_pass"]["levels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t.as_i64().is_some_and(|t| points >= t))
            .count() as i64;
        let vip = s.get("vip").and_then(Value::as_bool).unwrap_or(false)
            || p.resource(self.d[name]["vip"].as_str().unwrap_or("")) > 0.0;
        let claimed = |key: &str| -> Vec<i64> {
            s.get("claimed")
                .and_then(|c| c.get(key))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
                .collect()
        };
        let (cn, cv) = (claimed("n"), claimed("v"));
        let mut out = Vec::new();
        for (v, list, done) in [
            (false, &self.d[name]["reward_pass"]["free"], &cn),
            (true, &self.d[name]["reward_pass"]["vip"], &cv),
        ] {
            if v && !vip {
                continue;
            }
            for r in list.as_array().into_iter().flatten() {
                let l = r[0].as_i64().unwrap_or(0);
                if l <= lv && !done.contains(&l) {
                    out.push(json!([r[1], r[2]]));
                }
            }
        }
        out
    }

    /// `Trinity.reward`: a pass's package gives its contents.
    fn give(
        &self,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        p: &mut Profile,
        loot: &str,
        n: i64,
    ) -> Vec<Msg> {
        let Some(rows) = self.d["trinity"]["packages"][loot].as_array() else {
            return grant(p, loot, n);
        };
        let mut msgs = Vec::new();
        for r in rows {
            let k = r[1].as_i64().unwrap_or(0);
            msgs.extend(grant(p, r[0].as_str().unwrap_or(""), k * n));
        }
        msgs
    }

    /// `pay_carry`: last month's unclaimed rewards -> messages.
    fn pay_carry(
        &self,
        p: &mut Profile,
        name: &str,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        now: f64,
    ) -> Vec<Msg> {
        let rows: Vec<Value> = {
            let s = self.state(p, name, now);
            let rows = s
                .get("carry")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if rows.is_empty() {
                return Vec::new();
            }
            s.insert("carry".into(), json!([]));
            p.mark_dirty();
            rows
        };
        let mut msgs = Vec::new();
        for row in rows {
            let Some(pair) = row.as_array() else { continue };
            msgs.extend(self.give(
                grant,
                p,
                pair.first().and_then(Value::as_str).unwrap_or(""),
                pair.get(1).and_then(Value::as_i64).unwrap_or(0),
            ));
        }
        msgs
    }

    /// `buy_vip`: the VIP track opened (bought in the shop).
    pub fn buy_vip(&self, p: &mut Profile, name: &str, now: f64) {
        let s = self.state(p, name, now);
        s.insert("vip".into(), json!(true));
        p.mark_dirty();
    }

    /// `add`: points to the pass (with the VIP ratio) -> the amount added.
    pub fn add(&self, p: &mut Profile, name: &str, points: i64, now: f64) -> i64 {
        let vip = self.vip(p, name);
        let ratio = if vip {
            self.d[name]["reward_pass"]["vip_points"]
                .as_f64()
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let n = (points as f64 * (1.0 + ratio)) as i64;
        let s = self.state(p, name, now);
        let cur = s.get("points").and_then(Value::as_i64).unwrap_or(0);
        s.insert("points".into(), json!(cur + n));
        p.mark_dirty();
        n
    }

    fn vip(&self, p: &Profile, name: &str) -> bool {
        let s = p.d.get("passes").and_then(|g| g.get(name));
        let bought = s.and_then(|s| s.get("vip")).and_then(Value::as_bool);
        if bought.unwrap_or(false) {
            return true;
        }
        let badge = self.d[name]["vip"].as_str().unwrap_or("");
        p.resource(badge) > 0.0
    }

    fn level(&self, p: &Profile, name: &str) -> i64 {
        let points = p.d["passes"][name]["points"].as_i64().unwrap_or(0);
        self.d[name]["reward_pass"]["levels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t.as_i64().is_some_and(|t| points >= t))
            .count() as i64
    }

    fn status(&self, p: &Profile, name: &str, lvl: i64, vip: bool) -> i64 {
        let claimed = if vip { "v" } else { "n" };
        let list = p.d["passes"][name]["claimed"][claimed]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if list.iter().any(|x| x.as_i64() == Some(lvl)) {
            return CLAIMED;
        }
        if lvl > self.level(p, name) {
            return BELOW_LEVEL;
        }
        if vip && !self.vip(p, name) {
            return 0;
        }
        CLAIMABLE
    }

    /// `cmd`: the pass window (`VoyagersPassCommand`/`TrinityTrialsPassCommand`).
    pub fn cmd(&self, p: &mut Profile, name: &str, cmd: &str, now: f64) -> Msg {
        self.state(p, name, now);
        let rp = &self.d[name]["reward_pass"];
        let levels = rp["levels"].as_array().cloned().unwrap_or_default();
        let cur = self.level(p, name);
        let prev = if cur > 0 {
            levels
                .get((cur - 1) as usize)
                .and_then(Value::as_i64)
                .unwrap_or(0)
        } else {
            0
        };
        let nxt = if (cur as usize) < levels.len() {
            levels[cur as usize].as_i64().unwrap_or(0) - prev
        } else {
            0
        };
        let points = p.d["passes"][name]["points"].as_i64().unwrap_or(0);
        let items = |rows: &Value, vip: bool| -> Vec<Value> {
            rows.as_array()
                .into_iter()
                .flatten()
                .map(|r| {
                    let lvl = r[0].as_i64().unwrap_or(0);
                    json!({
                        "_": "PassItemModule", "level": lvl, "lootId": r[1], "amount": r[2],
                        "statusType": self.status(p, name, lvl, vip),
                    })
                })
                .collect()
        };
        (
            cmd.to_string(),
            json!({
                "isVip": self.vip(p, name),
                "normalItemList": items(&rp["free"], false),
                "vipItemList": items(&rp["vip"], true),
                "currentLevel": cur,
                "vipParams": rp["vip_params"],
                "remainSeconds": Self::seconds_left(now),
                "nextLevelExp": nxt,
                "currentExp": points - prev,
            }),
        )
    }

    fn claim_inner(
        &self,
        p: &mut Profile,
        name: &str,
        lvl: i64,
        vip: bool,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        now: f64,
    ) -> Option<Vec<Msg>> {
        self.state(p, name, now);
        if lvl == 0 {
            let rp = &self.d[name]["reward_pass"];
            let rows: Vec<(i64, String, i64, bool)> = {
                let mut out = Vec::new();
                for (v, list) in [(false, &rp["free"]), (true, &rp["vip"])] {
                    for r in list.as_array().into_iter().flatten() {
                        let l = r[0].as_i64().unwrap_or(0);
                        if self.status(p, name, l, v) == CLAIMABLE {
                            out.push((
                                l,
                                r[1].as_str().unwrap_or("").to_string(),
                                r[2].as_i64().unwrap_or(0),
                                v,
                            ));
                        }
                    }
                }
                out
            };
            if rows.is_empty() {
                return None;
            }
            let mut msgs = Vec::new();
            for (l, loot, n, v) in rows {
                if let Some(a) =
                    p.d["passes"][name]["claimed"][if v { "v" } else { "n" }].as_array_mut()
                {
                    a.push(json!(l));
                }
                p.mark_dirty();
                msgs.extend(self.give(grant, p, &loot, n));
            }
            return Some(msgs);
        }
        if self.status(p, name, lvl, vip) != CLAIMABLE {
            return None;
        }
        let key = if vip { "vip" } else { "free" };
        let loot = self.d[name]["reward_pass"][key]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r[0].as_i64() == Some(lvl))
            .map(|r| {
                (
                    r[1].as_str().unwrap_or("").to_string(),
                    r[2].as_i64().unwrap_or(0),
                )
            })?;
        if let Some(a) = p.d["passes"][name]["claimed"][if vip { "v" } else { "n" }].as_array_mut()
        {
            a.push(json!(lvl));
        }
        p.mark_dirty();
        Some(self.give(grant, p, &loot.0, loot.1))
    }

    /// `PveModes.bought`: the passes whose VIP badge was in the purchase, refreshed.
    pub fn bought(&self, got: &[(String, i64)], p: &mut Profile, now: f64) -> Vec<Msg> {
        [
            ("voyagers", "VoyagersPassCommand"),
            ("trinity", "TrinityTrialsPassCommand"),
        ]
        .into_iter()
        .filter(|(name, _)| {
            let badge = self.d[*name]["vip"].as_str();
            got.iter().any(|(g, _)| Some(g.as_str()) == badge)
        })
        .map(|(name, cmd)| self.cmd(p, name, cmd, now))
        .collect()
    }

    /// `pass_claim`: the reward (or its refusal, logged) and the window.
    #[allow(clippy::too_many_arguments)]
    pub fn claim(
        &self,
        name: &str,
        f: &Value,
        p: &mut Profile,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let (mode, cmd, label) = if name == "VoyagersClaimPassRewardRequest" {
            ("voyagers", "VoyagersPassCommand", "Voyagers' Ascent")
        } else {
            ("trinity", "TrinityTrialsPassCommand", "Trinity Trials")
        };
        let lvl = f.get("rewardLevel").and_then(Value::as_i64).unwrap_or(0);
        let vip = f.get("isVip").is_some_and(lo_core::settings::truthy);
        let mut carry = self.pay_carry(p, mode, grant, now);
        let mut out = match self.claim_inner(p, mode, lvl, vip, grant, now) {
            Some(msgs) => msgs,
            None => {
                log(&format!("   {label} pass: cannot be taken (level {lvl})"));
                Vec::new()
            }
        };
        out.push(self.cmd(p, mode, cmd, now));
        carry.extend(out);
        carry
    }

    /// `os_state`: the Trinity OS module (an upgrade that ran out is completed) -> (level, end time).
    fn os_state(
        &self,
        p: &mut Profile,
        now: f64,
        log: Option<&dyn Fn(&str)>,
    ) -> (i64, Option<f64>) {
        let d = p.d.as_object_mut().expect("profile");
        let pve = d
            .entry("pve")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("pve");
        let o = pve
            .entry("trinity_os")
            .or_insert_with(|| json!({"level": 1}))
            .as_object_mut()
            .expect("trinity_os");
        let end = o.get("end_time").and_then(Value::as_f64);
        if end.is_some_and(|e| now >= e) {
            let lv = o
                .get("target")
                .and_then(Value::as_i64)
                .unwrap_or_else(|| o.get("level").and_then(Value::as_i64).unwrap_or(1) + 1);
            o.insert("level".into(), json!(lv));
            o.shift_remove("end_time");
            o.shift_remove("target");
            p.mark_dirty();
            if let Some(log) = log {
                log(&format!("   Trinity OS module: level {lv}"));
            }
            return (lv, None);
        }
        let lv = o.get("level").and_then(Value::as_i64).unwrap_or(1);
        (lv, end)
    }

    /// The OS module's level, an upgrade that ran out completed first.
    pub fn os_level(&self, p: &mut Profile, now: f64, log: &dyn Fn(&str)) -> i64 {
        self.os_state(p, now, Some(log)).0
    }

    /// `skip_cost`: the Xyralith for the time left.
    fn skip_cost(&self, left: f64) -> i64 {
        let per = self.d["trinity"]["skip_per_minute"].as_i64().unwrap_or(1);
        (left / 1000.0).ceil() as i64 * per
    }

    /// `drop_level_cmd`: the OS window (`TrinityTrialsDropLevelCommand`).
    fn drop_level_cmd(&self, p: &mut Profile, now: f64) -> Msg {
        let (lv, end) = self.os_state(p, now, None);
        let levels = self.d["trinity"]["os"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mx = lv as usize >= levels.len();
        let idx = (lv as usize).min(levels.len().saturating_sub(1));
        let nxt = levels.get(idx).cloned().unwrap_or_else(|| json!({}));
        let cur = levels
            .get((lv - 1).max(0) as usize)
            .cloned()
            .unwrap_or_else(|| json!({}));
        let left = end.map_or(0, |e| (e - now).max(0.0) as i64);
        let building = end.is_some();
        let qp = self.d["trinity"]["qp"].as_str().unwrap_or("");
        let xy = self.d["trinity"]["xy"].as_str().unwrap_or("");
        let skip = self.skip_cost(left as f64);
        let cost_id = if building { xy } else { qp };
        let q = |r: &Value| -> Vec<Value> {
            r["rarity"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(i, v)| {
                    json!({"_": "TupleTwoModule", "param0": (i + 1).to_string(),
                           "param1": format!("{:.1}", v.as_f64().unwrap_or(0.0))})
                })
                .collect()
        };
        (
            "TrinityTrialsDropLevelCommand".to_string(),
            json!({
                "costLootAmount": if building { skip } else if mx { 0 } else { nxt["cost"].as_i64().unwrap_or(0) },
                "currentLevel": lv,
                "nextLevel": (lv + 1).min(levels.len() as i64),
                "building": building,
                "max": mx,
                "skipConsume": skip,
                "currentLevelQualityRandomList": q(&cur),
                "totalBuildSeconds": if mx { 0 } else { nxt["duration_sec"].as_i64().unwrap_or(0) },
                "lootAmount": p.resource(cost_id) as i64,
                "nextLevelQualityRandomList": q(&nxt),
                "buildSeconds": left,
                "costLootId": cost_id,
            }),
        )
    }

    /// `ui`: `TrinityTrialsUIRequest` (INIT, PASS, DROP_LEVEL).
    fn trinity_ui(&self, p: &mut Profile, f: &Value, now: f64) -> Vec<Msg> {
        let t = f.get("optionalType").and_then(Value::as_i64).unwrap_or(0);
        if t == 1 {
            return vec![self.cmd(p, "trinity", "TrinityTrialsPassCommand", now)];
        }
        if t == 2 {
            return vec![self.drop_level_cmd(p, now)];
        }
        let desc: Vec<Value> = self.d["trinity"]["reward_description"]
            .as_array()
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        vec![
            self.cmd(p, "trinity", "TrinityTrialsPassCommand", now),
            (
                "TrinityTrialsRewardDescriptionCommand".to_string(),
                json!({"rewardDescriptionList": desc}),
            ),
            self.drop_level_cmd(p, now),
        ]
    }

    /// `drop_level_optional`: upgrading with Quantum Prism or skipping with Xyralith.
    pub fn drop_level(
        &self,
        shop: &crate::shop::Shop,
        name: &str,
        f: &Value,
        p: &mut Profile,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let _ = (name, f);
        let levels = self.d["trinity"]["os"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let ok = {
            let (lv, end) = self.os_state(p, now, Some(log));
            let mut ok = false;
            if end.is_none() && (lv as usize) < levels.len() {
                let row = &levels[lv as usize];
                let qp = self.d["trinity"]["qp"].as_str().unwrap_or("");
                let cost = row["cost"].as_i64().unwrap_or(0);
                if p.resource(qp) as i64 >= cost {
                    p.add_resource(qp, -cost);
                    if let Some(o) = p.d["pve"]["trinity_os"].as_object_mut() {
                        o.insert("target".into(), json!(lv + 1));
                        o.insert(
                            "end_time".into(),
                            json!(now + row["duration_sec"].as_f64().unwrap_or(0.0)),
                        );
                    }
                    p.mark_dirty();
                    ok = true;
                    log(&format!(
                        "   Trinity OS: {lv} -> {} started ({} s)",
                        lv + 1,
                        row["duration_sec"].as_i64().unwrap_or(0)
                    ));
                }
            } else if let Some(end) = end {
                // an upgrade is running: its time is skipped with Xyralith
                let xy = self.d["trinity"]["xy"].as_str().unwrap_or("");
                let cost = self.skip_cost(end - now);
                if p.resource(xy) as i64 >= cost {
                    p.add_resource(xy, -cost);
                    p.d["pve"]["trinity_os"]["end_time"] = json!(now);
                    p.mark_dirty();
                    self.os_state(p, now, Some(log));
                    ok = true;
                    log(&format!("   Trinity OS: {cost} skipped with Xyralith"));
                }
            }
            ok
        };
        let stack = if ok {
            json!({"_": "BaseStackCommand", "type": 0, "enumBaseKey": 0, "stringBasekey": "", "argsList": []})
        } else {
            shop.stack_msg("eqt_error_generic")
        };
        vec![
            (
                "TrinityTrialsDropLevelOptionalCommand".to_string(),
                json!({"success": ok, "stack": stack}),
            ),
            self.drop_level_cmd(p, now),
        ]
    }

    pub fn handle(
        &self,
        name: &str,
        f: &Value,
        p: &mut Profile,
        grant: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        now: f64,
    ) -> Option<Vec<Msg>> {
        match name {
            "VoyagersUIRequest" => {
                self.pay_carry(p, "voyagers", grant, now);
                Some(vec![self.cmd(p, "voyagers", "VoyagersPassCommand", now)])
            }
            "TrinityTrialsUIRequest" => {
                self.pay_carry(p, "trinity", grant, now);
                Some(self.trinity_ui(p, f, now))
            }
            _ => None,
        }
    }
}
