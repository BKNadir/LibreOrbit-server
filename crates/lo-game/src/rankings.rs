//! Ranking rewards (OpenOrbit's `rankings.py`): `RankRewardRequest {ranking, rankType}` -> `RankRewardCommand` with the
//! range's rewards, from `data/ranking_rewards.json`. In single player only the player is ranked; the tables show in
//! the window.

use crate::bundles::Msg;
use lo_core::pytime;
use lo_data::GameData;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

/// `mimesis.edition`: the Mimesis Mutiny table of the edition of the month (design and titles swapped).
pub(crate) fn mimesis_table(d: &Value, now: f64) -> Value {
    use chrono::Datelike;
    let month = pytime::localtime(now.floor() as i64).map_or(0, |t| t.at.month());
    let ed = d["editions"]
        .get(month.to_string())
        .cloned()
        .unwrap_or(Value::Null);
    let mut swap = Map::new();
    if let Some(design) = ed.get("design").and_then(Value::as_str) {
        if let Some(first) = d["ranking"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|r| r["rewards"].as_array())
            .and_then(|a| a.first())
            .and_then(|p| p.get(0))
            .and_then(Value::as_str)
        {
            swap.insert(first.to_string(), json!(design));
        }
    }
    let titles = ed.get("titles").cloned().unwrap_or_else(|| json!({}));
    let ranges: Vec<Value> = d["ranking"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let items: Vec<Value> = r["rewards"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|p| {
                    let l = p.get(0).cloned().unwrap_or(Value::Null);
                    let l = swap.get(l.as_str().unwrap_or("")).cloned().unwrap_or(l);
                    json!([l, p.get(1).cloned().unwrap_or(Value::Null)])
                })
                .collect();
            let title = r.get("title").cloned().unwrap_or(Value::Null);
            let title = titles
                .get(title.as_str().unwrap_or(""))
                .cloned()
                .unwrap_or(title);
            json!({"from_": r["from_"], "e": r["e"], "items": items, "title": title})
        })
        .collect();
    json!({"ranges": ranges})
}

/// `galactic_strife._table`: the reputation milestones as reward ranges (fixed ones, then every step).
fn strife_table(d: &Value) -> Value {
    let mut fixed: Vec<(i64, Value)> = d["milestones"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.parse::<i64>().is_ok())
        .map(|(k, v)| (k.parse::<i64>().unwrap_or(0), v.clone()))
        .collect();
    fixed.sort_by_key(|(m, _)| *m);
    let step = d
        .get("milestone_step")
        .and_then(Value::as_i64)
        .unwrap_or(250);
    let every = d["milestones"].get("every").cloned().unwrap_or(Value::Null);
    let rows_wanted = d.get("milestone_rows").and_then(Value::as_i64).unwrap_or(8) as usize;
    let mut out: Vec<(i64, Value)> = fixed.clone();
    let mut last = fixed.last().map_or(500, |(m, _)| *m);
    while out.len() < rows_wanted {
        last += step;
        out.push((last, every.clone()));
    }
    let ranges: Vec<Value> = out
        .iter()
        .enumerate()
        .map(|(i, (m, items))| {
            let e = out.get(i + 1).map_or(*m + step - 1, |(next, _)| *next - 1);
            json!({"from_": m, "e": e, "items": items, "title": Value::Null})
        })
        .collect();
    json!({"ranges": ranges})
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

pub struct Rankings {
    /// rankType -> {ranges: [...]}.
    pub tables: Map<String, Value>,
    /// The titles that exist per set (`title_sets`).
    pub titles: HashSet<String>,
}

impl Rankings {
    pub fn load(data: &GameData) -> Result<Rankings, String> {
        let d = data
            .raw("ranking_rewards.json")
            .map_err(|e| format!("ranking_rewards.json: {e}"))?;
        let titles = d["title_sets"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| !k.starts_with('_'))
            .flat_map(|(_, v)| v.as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let mut tables = d["tables"].as_object().cloned().unwrap_or_default();
        // tables registered at import by the event modules (`mimesis.py`, `galactic_strife.py`, `title_hunt.py`)
        let major = data.raw("major_content.json").unwrap_or(Value::Null);
        let extra = data.raw("extra_events.json").unwrap_or(Value::Null);
        if let Some(mim) = major.get("mimesis").filter(|m| {
            m.get("ranking")
                .is_some_and(|r| r.as_array().is_some_and(|a| !a.is_empty()))
        }) {
            tables.insert("5".into(), mimesis_table(mim, pytime::now()));
        }
        if let Some(gs) = extra.get("galactic_strife").filter(|g| g.is_object()) {
            tables.insert("3".into(), strife_table(gs));
        }
        if let Some(th) = extra
            .get("title_hunt")
            .and_then(|t| t.get("table"))
            .filter(|t| t.is_object())
        {
            tables.insert("12".into(), th.clone());
        }
        Ok(Rankings { tables, titles })
    }

    fn range_mod(r: &Value) -> Value {
        json!({"_": "RankRewardRangeModule", "from": r["from_"], "to": r["e"]})
    }

    /// `ranges`: the window's reward ranges of a ranking table (`playerRankRanges`).
    pub fn ranges(&self, rank_type: i64) -> Vec<Value> {
        self.tables
            .get(&rank_type.to_string())
            .and_then(|t| t["ranges"].as_array())
            .into_iter()
            .flatten()
            .map(Self::range_mod)
            .collect()
    }

    /// `set_title`: the title of the set the month shows (`title_<ranking>-<month><year>set<n>`), else the table's.
    pub fn set_title(&self, key: &str, now: f64) -> String {
        let Some(pos) = key.rfind('-') else {
            return key.to_string();
        };
        let (base, seg) = (&key[..pos], &key[pos + 1..]);
        let b = seg.as_bytes();
        let shaped = base.starts_with("title_")
            && base.ends_with("Rankings")
            && b.len() == 12
            && b[..3].iter().all(u8::is_ascii_lowercase)
            && b[3..7].iter().all(u8::is_ascii_digit)
            && &b[7..10] == b"set"
            && b[10].is_ascii_digit()
            && b[11].is_ascii_digit();
        if !shaped {
            return key.to_string();
        }
        let Some(t) = pytime::localtime(now.floor() as i64) else {
            return key.to_string();
        };
        use chrono::Datelike;
        let (mut y, mut mo, day) = (t.at.year(), t.at.month(), t.at.day());
        let mut n = if day < 20 { 1 } else { 2 };
        if day <= 3 {
            if mo > 1 {
                mo -= 1;
                n = 2;
            } else {
                y -= 1;
                mo = 12;
                n = 2;
            }
        }
        let cand = format!("{base}-{}{}set{n}", MONTHS[(mo - 1) as usize], y);
        if self.titles.contains(&cand) {
            cand
        } else {
            key.to_string()
        }
    }

    fn items(&self, r: &Value, now: f64) -> Vec<Value> {
        let mut out: Vec<Value> = r["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| json!({"_": "RewardModule", "lootId": p[0], "amount": p[1]}))
            .collect();
        if let Some(title) = r.get("title").and_then(Value::as_str) {
            out.push(json!({"_": "RewardTitleModule", "titleKey": self.set_title(title, now)}));
        }
        out
    }

    /// `confirmation`: the end-of-event congratulation window (the event gates' last screens).
    pub fn confirmation(&self, rank: i64, reward_type: i64, r: &Value, now: f64) -> Msg {
        (
            "EventRewardConfirmationCommand".to_string(),
            json!({"ranking": rank, "rewardType": reward_type, "reward": self.items(r, now)}),
        )
    }

    /// `reward`: the command, an empty list when the ranking is outside the ranges, None when there is no table.
    pub fn reward(&self, f: &Value, now: f64) -> Option<Vec<Msg>> {
        let rank_type = f.get("rankType").and_then(Value::as_i64).unwrap_or(0);
        let t = self.tables.get(&rank_type.to_string())?;
        let n = f.get("ranking").and_then(Value::as_i64).unwrap_or(0);
        let r = t["ranges"].as_array().into_iter().flatten().find(|r| {
            let from = r["from_"].as_i64().unwrap_or(0);
            let e = r["e"].as_i64().unwrap_or(0);
            from <= n && n <= e
        });
        match r {
            None => Some(Vec::new()),
            Some(r) => Some(vec![(
                "RankRewardCommand".to_string(),
                json!({
                    "rankType": rank_type,
                    "rewardContentModuleList": self.items(r, now),
                    "rewardRange": Self::range_mod(r),
                }),
            )]),
        }
    }
}
