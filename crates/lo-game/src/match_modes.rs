//! Sector Control (`sector_control.py`), the simple answers while the mode runs: an unknown match, a level outside the brackets, and the quiet
//! draft and exit requests.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};

pub struct MatchModes {
    /// `extra_events.json`.
    d: Value,
}

impl MatchModes {
    pub fn load(data: &GameData) -> Result<MatchModes, String> {
        let d = data
            .raw("extra_events.json")
            .map_err(|e| format!("extra_events.json: {e}"))?;
        Ok(MatchModes { d })
    }

    fn bracket(&self, key: &str, level: i64) -> bool {
        self.d[key]["brackets"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|b| {
                b["min_level"].as_i64().unwrap_or(0) <= level
                    && level <= b["max_level"].as_i64().unwrap_or(0)
            })
    }

    /// `bracket(level) or D['brackets'][0]`: the band's rows (`map`, `min_level`, `max_level`).
    fn band(&self, key: &str, level: i64) -> &Value {
        let arr = self.d[key]["brackets"].as_array().expect("brackets");
        arr.iter()
            .find(|b| {
                b["min_level"].as_i64().unwrap_or(0) <= level
                    && level <= b["max_level"].as_i64().unwrap_or(0)
            })
            .unwrap_or(&arr[0])
    }

    fn level(p: &Profile) -> i64 {
        p.d["pilot"]
            .get("level")
            .and_then(Value::as_i64)
            .unwrap_or(1)
    }

    fn company(p: &Profile) -> i64 {
        p.d["pilot"]
            .get("factionId")
            .and_then(Value::as_i64)
            .filter(|c| *c != 0)
            .unwrap_or(1)
    }

    fn ints(v: &Value) -> Vec<i64> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect()
    }

    /// `sector_control.state` + `sim` without bot players: the band's matches' empty standbys.
    fn sc_state(&self, p: &mut Profile) {
        if p.d.get("sc").is_none() {
            p.d["sc"] = json!({});
        }
        if p.d["sc"].get("matches").is_none() {
            p.d["sc"]["matches"] = json!({});
        }
        let map = self.band("sector_control", Self::level(p))["map"]
            .as_i64()
            .unwrap_or(0);
        let n = self.d["sector_control"]["matches"].as_i64().unwrap_or(0);
        for mid in 1..=n {
            let k = format!("{map}_{mid}");
            if p.d["sc"]["matches"].get(k.as_str()).is_none() {
                p.d["sc"]["matches"][k.as_str()] = json!({});
            }
            p.d["sc"]["matches"][k.as_str()]["state"] = json!(0);
            p.d["sc"]["matches"][k.as_str()]["queue"] = json!([0, 0, 0]);
        }
    }

    /// `sector_control.overview`: the lobby's rows (no queue, no match, no bot players).
    fn sc_overview(&self, p: &mut Profile) -> Msg {
        self.sc_state(p);
        let b = self.band("sector_control", Self::level(p));
        let company = Self::company(p);
        let side = (company - 1).max(0) as usize;
        let sc = &self.d["sector_control"];
        let team_max = sc["team_max"].as_i64().unwrap_or(0);
        let tickets = sc["tickets"].as_i64().unwrap_or(0);
        let map = b["map"].as_i64().unwrap_or(0);
        let n = sc["matches"].as_i64().unwrap_or(0);
        let mut rows = Vec::new();
        for mid in 1..=n {
            let m = &p.d["sc"]["matches"][format!("{map}_{mid}")];
            let state = m["state"].as_i64().unwrap_or(0);
            let running = state == 1;
            let queue = Self::ints(&m["queue"]);
            let players = Self::ints(&m["players"]);
            let left = Self::ints(&m["tickets"]);
            let get = |v: &[i64]| v.get(side).copied().unwrap_or(0);
            rows.push(json!({
                "_": "SectorControlMatchOverviewModule", "matchId": mid,
                "matchState": state,
                "playersOfOwnFaction": if running { get(&players) } else { get(&queue) },
                "maxPlayerPerFaction": team_max,
                "remainingTickets": if running { get(&left) } else { tickets },
                "totalTickets": tickets,
                "playersInQueue": if running { 0 } else { queue.iter().sum::<i64>() },
            }));
        }
        (
            "SectorControlMatchOverviewCommand".to_string(),
            json!({"minLevel": b["min_level"], "maxLevel": b["max_level"],
                   "minPlayersPerTeam": sc["team_min"], "queuedForMatch": -1,
                   "overviewModules": rows}),
        )
    }

    pub fn handles(name: &str) -> bool {
        matches!(
            name,
            "SectorControlMatchOverviewRequest"
                | "SectorControlMatchDetailRequest"
                | "SectorControlMatchJoinRequest"
                | "SectorControlMatchLeaveQueueRequest"
                | "SectorControlDraftConfirmationRequest"
                | "SectorControlMatchExitRequest"
        )
    }

    pub fn handle(
        &self,
        name: &str,
        cal: &EventCalendar,
        p: &mut Profile,
        now: f64,
    ) -> Option<Vec<Msg>> {
        let level = p.d["pilot"]
            .get("level")
            .and_then(Value::as_i64)
            .unwrap_or(1);
        if !cal.is_active("sector_control", now) {
            if name == "SectorControlMatchOverviewRequest" {
                return Some(vec![(
                    "SectorControlMatchOverviewCommand".to_string(),
                    json!({"minLevel": 0, "maxLevel": 0, "minPlayersPerTeam": 0,
                           "queuedForMatch": -1, "overviewModules": []}),
                )]);
            }
            return Some(Vec::new());
        }
        match name {
            "SectorControlMatchOverviewRequest" => Some(vec![self.sc_overview(p)]),
            "SectorControlMatchLeaveQueueRequest" => Some(vec![self.sc_overview(p)]),
            // an unknown match: nothing to show
            "SectorControlMatchDetailRequest" => Some(Vec::new()),
            "SectorControlMatchJoinRequest" => {
                if !self.bracket("sector_control", level) {
                    Some(vec![(
                        "SectorControlErrorCommand".to_string(),
                        json!({"errorType": 0}),
                    )])
                } else {
                    None
                }
            }
            "SectorControlDraftConfirmationRequest" | "SectorControlMatchExitRequest" => {
                Some(Vec::new())
            }
            _ => None,
        }
    }
}
