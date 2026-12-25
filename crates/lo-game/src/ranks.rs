//! Rank, counters and rank points (OpenOrbit's `ranks.py`, data `ranks.json` with the World Editor's patches).
//!
//! Ported so far: the counters, the rank points formula, the rank by thresholds, the daily rank written at login and on a
//! map change (`daily_rank`), the rank recomputed when the points change (`live_rank`) and the monthly ranking reward.
//! The company ranking with bot players, the Hall of Fame, the logbook and the account history come later; without bots
//! OpenOrbit also uses the thresholds alone.

use crate::bundles::Msg;
use crate::items::ItemData;
use crate::login_markers::{Player, admin_open};
use lo_core::pytime;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Map, Value, json};

/// The monthly ranking reward: Champion Tokens.
pub const CHAMPION: &str = "resource_collectable_champion-token";
/// Monthly tiers: (at most how many ranks below the top, tokens, title, achievement event).
pub const MONTHLY: [(i64, i64, &str, &str); 5] = [
    (0, 100, "title_monthlyranking-general", "monthly_general"),
    (3, 80, "title_monthlyranking-pilot", "monthly_pilot"),
    (6, 60, "title_monthlyranking-pilot", "monthly_pilot"),
    (10, 40, "title_monthlyranking-pilot", "monthly_pilot"),
    (15, 20, "title_monthlyranking-pilot", "monthly_pilot"),
];

/// The rank data.
pub struct Ranks {
    pub r: Value,
}

/// `time.strftime('%Y-%m-%d', time.localtime(t))`.
pub fn today(t: f64) -> String {
    pytime::localtime(t.floor() as i64)
        .map_or_else(String::new, |x| x.at.format("%Y-%m-%d").to_string())
}

fn obj(v: &mut Value) -> &mut Map<String, Value> {
    if !v.is_object() {
        *v = json!({});
    }
    v.as_object_mut().unwrap()
}

/// `int(v)` of a number kept in the profile.
fn int(v: Option<&Value>) -> i64 {
    v.and_then(num).map_or(0, |f| f.trunc() as i64)
}

/// The profile's counters, completed with their defaults (`counters`).
pub fn counters(p: &mut Profile) -> &mut Map<String, Value> {
    let done =
        p.d.get("quests")
            .filter(|q| lo_core::settings::truthy(q))
            .and_then(|q| q.get("done"))
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
    let c = obj(p
        .d
        .as_object_mut()
        .expect("profile")
        .entry("counters")
        .or_insert_with(|| json!({})));
    for (k, v) in [
        ("npc", json!({})),
        ("player", json!({})),
        ("death_by_enemy", json!(0)),
        ("death_by_radiation", json!(0)),
        ("death_other", json!(0)),
        ("quest", json!(done)),
        ("friendly", json!(0)),
        ("phoenix", json!(0)),
    ] {
        c.entry(k).or_insert(v);
    }
    c
}

/// A game event counted (`event`): `kill` (an alien or a player ship), `death`, `quest`.
pub fn event(p: &mut Profile, kind: &str, kw: &Map<String, Value>) {
    if !["kill", "death", "quest"].contains(&kind) {
        return;
    }
    let avatar = kw.get("avatar").and_then(Value::as_str).unwrap_or("NPC");
    let c = counters(p);
    let bump = |v: &mut Value| *v = json!(v.as_i64().unwrap_or(0) + 1);
    match kind {
        "kill" if avatar == "NPC" && kw.get("npc").is_some_and(|n| !n.is_null()) => {
            let k = lo_save::hangar::py_str(&kw["npc"]);
            bump(obj(c.get_mut("npc").unwrap()).entry(k).or_insert(json!(0)));
        }
        "kill" if avatar == "PLAYER" => {
            let k = kw
                .get("ship")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            bump(
                obj(c.get_mut("player").unwrap())
                    .entry(k)
                    .or_insert(json!(0)),
            );
        }
        "death" => {
            let k = match kw.get("reason").and_then(Value::as_str) {
                Some("RADIATION") => "death_by_radiation",
                Some("NPC") | Some("PLAYER") => "death_by_enemy",
                _ => "death_other",
            };
            bump(c.get_mut(k).unwrap());
        }
        "quest" => bump(c.get_mut("quest").unwrap()),
        _ => return,
    }
    p.mark_dirty();
}

impl Ranks {
    pub fn load(data: &GameData) -> Result<Ranks, String> {
        Ok(Ranks {
            r: data
                .load("ranks.json")
                .map_err(|e| format!("ranks.json: {e}"))?,
        })
    }

    fn f(&self, k: &str) -> f64 {
        num(&self.r["formula"][k]).unwrap_or(0.0)
    }

    /// Whole days since the profile was created (`days_registered`).
    pub fn days_registered(p: &Profile, now: f64) -> i64 {
        let Some(created) = p.d.get("created").and_then(Value::as_str) else {
            return 0;
        };
        let Ok(t) = chrono::NaiveDateTime::parse_from_str(created, "%Y-%m-%d %H:%M:%S") else {
            return 0;
        };
        0i64.max(((now - pytime::timestamp(t)) / 86400.0).floor() as i64)
    }

    fn ship_type(&self, p: &Profile) -> f64 {
        let loot = p.ship(None)["lootId"].as_str().unwrap_or_default();
        num(&self.r["ship_type"][loot]).unwrap_or(0.0)
    }

    fn points_of(&self, table: &str, counts: &Value) -> f64 {
        counts
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, n)| num(&self.r[table][k]["points"]).unwrap_or(0.0) * num(n).unwrap_or(0.0))
            .sum()
    }

    /// The parts of the rank points formula and the rank points (`breakdown`), in OpenOrbit's order.
    pub fn breakdown(&self, p: &mut Profile, now: f64) -> Map<String, Value> {
        let c = counters(p).clone();
        let pl = p.d["pilot"].clone();
        let player = self.points_of("ship_points", &c["player"]);
        let npc = self.points_of("npc_points", &c["npc"]);
        let num_json = |f: f64| {
            if f.fract() == 0.0 {
                json!(f as i64)
            } else {
                json!(f)
            }
        };
        let parts: Vec<(&str, Value)> = vec![
            ("ExperiencePoints", json!(int(pl.get("ep")))),
            ("honorPoints", json!(int(pl.get("honourPoints")))),
            ("playerShotPoints", num_json(player)),
            (
                "yourLevel",
                json!(pl.get("level").map_or(1, |v| int(Some(v)))),
            ),
            (
                "daysSinceRegistration",
                json!(Self::days_registered(p, now)),
            ),
            ("yourShipType", num_json(self.ship_type(p))),
            ("npcShotPoints", num_json(npc)),
            ("missionsCompleted", c["quest"].clone()),
            ("friendlyPlayersDestroyed", c["friendly"].clone()),
            ("DestroyedByEnemies", c["death_by_enemy"].clone()),
            ("DestroyedByRadiationZone", c["death_by_radiation"].clone()),
            ("phoenixDestroyed", c["phoenix"].clone()),
        ];
        let g = |k: &str| num(&parts.iter().find(|(x, _)| *x == k).unwrap().1).unwrap_or(0.0);
        let pts = g("ExperiencePoints") * self.f("ep")
            + g("honorPoints") * self.f("honor")
            + g("playerShotPoints") * self.f("player")
            + g("yourLevel") * self.f("level")
            + g("daysSinceRegistration") * self.f("day")
            + g("yourShipType") * self.f("ship")
            + g("npcShotPoints") * self.f("npc")
            + g("missionsCompleted") * self.f("quest")
            + g("friendlyPlayersDestroyed") * self.f("friendly")
            + g("DestroyedByEnemies") * self.f("death_by_enemy")
            + g("DestroyedByRadiationZone") * self.f("death_by_radiation")
            + g("phoenixDestroyed") * self.f("phoenix");
        let mut out: Map<String, Value> =
            parts.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        out.insert("rankPoints".into(), json!(0i64.max(pts.trunc() as i64)));
        out
    }

    /// The rank (1-21) from rank points by the thresholds (`rank_for`).
    pub fn rank_for(&self, points: i64) -> i64 {
        self.r["thresholds"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, t)| num(t).is_some_and(|t| points as f64 >= t))
            .map(|(i, _)| i as i64 + 1)
            .max()
            .unwrap_or(1)
    }

    /// The player's rank: without bot players, by the thresholds (`rank_of`).
    pub fn rank_of(&self, points: i64) -> i64 {
        self.rank_for(points)
    }

    /// The rank icon: the rank, or the outlaw icon at -500 honor or below (`rank_icon`).
    pub fn rank_icon(&self, p: &Profile, rank: i64) -> i64 {
        let honor = p.d["pilot"]
            .get("honourPoints")
            .and_then(num)
            .unwrap_or(0.0);
        if honor <= num(&self.r["outlaw"]["honor"]).unwrap_or(-500.0) {
            self.r["outlaw"]["icon"].as_i64().unwrap_or(5000)
        } else {
            rank
        }
    }

    /// Once a day (at login and on a map change): the rank written to `pilot.dailyRank`, the daily record kept and the
    /// monthly reward given -> the new rank icon, or `None` (`daily_rank`). `achievement`: the achievement event of a
    /// monthly reward, for the session.
    #[allow(clippy::too_many_arguments)] // mirrors `ranks.daily_rank`
    pub fn daily_rank(
        &self,
        items: &ItemData,
        p: &mut Profile,
        settings: &Settings,
        who: Player,
        now: f64,
        force: bool,
        achievement: &mut dyn FnMut(&str),
    ) -> Option<i64> {
        if admin_open(settings, who) {
            return None;
        }
        let day = today(now);
        let st =
            p.d.as_object_mut()
                .expect("profile")
                .entry("rank")
                .or_insert_with(|| json!({}));
        if st.get("day").and_then(Value::as_str) == Some(day.as_str()) && !force {
            return None;
        }
        let b = self.breakdown(p, now);
        let points = b["rankPoints"].as_i64().unwrap_or(0);
        let rank = self.rank_of(points);
        let icon = self.rank_icon(p, rank);
        let st = obj(p.d.get_mut("rank").unwrap()).clone();
        let prev = st
            .get("ay")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let prev_rank = st
            .get("rank")
            .filter(|v| lo_core::settings::truthy(v))
            .map_or(1, |v| int(Some(v)));
        let month = &day[..7.min(day.len())];
        // only a month that is over pays (`prev < day[:7]`).
        let monthly = prev.as_ref().is_some_and(|pr| {
            pr.as_str() < month && active_month(st.get("history").unwrap_or(&json!({})), pr)
        });
        let ep = int(p.d["pilot"].get("ep"));
        let honor = int(p.d["pilot"].get("honourPoints"));
        let st = obj(p.d.get_mut("rank").unwrap());
        st.insert("day".into(), json!(day));
        st.insert("points".into(), json!(points));
        st.insert("rank".into(), json!(rank));
        // `ay = max(prev or '', day[:7])`: a clock set back to an earlier month keeps the later one.
        let ay = match &prev {
            Some(p) if p.as_str() > month => p.clone(),
            _ => month.to_string(),
        };
        st.insert("ay".into(), json!(ay));
        let hist = obj(st.entry("history").or_insert_with(|| json!({})));
        hist.insert(
            day.clone(),
            json!({"points": points, "ep": ep, "honor": honor}),
        );
        let mut days: Vec<String> = hist.keys().cloned().collect();
        days.sort();
        if days.len() > 40 {
            for old in &days[..days.len() - 40] {
                hist.shift_remove(old);
            }
        }
        p.d["pilot"]["dailyRank"] = json!(icon);
        p.mark_dirty();
        let n = self.r["thresholds"].as_array().map_or(0, Vec::len) as i64;
        let tier = monthly
            .then(|| MONTHLY.iter().find(|t| n - prev_rank <= t.0))
            .flatten();
        if let Some(&(_, tokens, title, kind)) = tier {
            achievement(kind);
            add_resource(items, p, CHAMPION, tokens);
            grant_title(p, title);
        }
        Some(icon)
    }

    /// When the rank points change: the new rank at once -> (old, new) or `None` (`live_rank`).
    pub fn live_rank(
        &self,
        p: &mut Profile,
        settings: &Settings,
        who: Player,
        now: f64,
    ) -> Option<(Value, i64)> {
        if admin_open(settings, who) {
            return None;
        }
        let points = self.breakdown(p, now)["rankPoints"].as_i64().unwrap_or(0);
        let rank = self.rank_of(points);
        let icon = self.rank_icon(p, rank);
        let old = p.d["pilot"].get("dailyRank").cloned().unwrap_or(json!(1));
        if num(&old) == Some(icon as f64) {
            return None;
        }
        p.d["pilot"]["dailyRank"] = json!(icon);
        obj(p
            .d
            .as_object_mut()
            .unwrap()
            .entry("rank")
            .or_insert_with(|| json!({})))
        .insert("rank".into(), json!(rank));
        p.mark_dirty();
        Some((old, icon))
    }
}

/// Whether the rank points rose within the month (`active_month`).
pub fn active_month(hist: &Value, month: &str) -> bool {
    let Some(h) = hist.as_object() else {
        return false;
    };
    let mut days: Vec<&String> = h.keys().collect();
    days.sort();
    let pts = |d: &String| num(&h[d.as_str()]["points"]).unwrap_or(0.0);
    let inside: Vec<f64> = days
        .iter()
        .filter(|d| d.starts_with(month))
        .map(|d| pts(d))
        .collect();
    let before: Vec<f64> = days
        .iter()
        .filter(|d| d.as_str() < month)
        .map(|d| pts(d))
        .collect();
    !inside.is_empty()
        && inside.iter().cloned().fold(f64::MIN, f64::max) > before.last().copied().unwrap_or(0.0)
}

/// The achievement state, completed (`achievement.state`).
pub fn achievement_state(p: &mut Profile) -> &mut Map<String, Value> {
    obj(p
        .d
        .as_object_mut()
        .expect("profile")
        .entry("achievements")
        .or_insert_with(
            || json!({"score": {}, "set": {}, "level": {}, "date": {}, "titles": [], "title": -1}),
        ))
}

/// A title earned (`grant_title`).
pub fn grant_title(p: &mut Profile, key: &str) {
    let st = achievement_state(p);
    let titles = st.entry("titles").or_insert_with(|| json!([]));
    if let Some(t) = titles.as_array_mut()
        && !t.iter().any(|x| x == key)
    {
        t.push(json!(key));
        p.mark_dirty();
    }
}

/// Adds to storage; below zero is not possible and what goes over the client's stack limit is lost -> the new count
/// (`add_resource`).
pub fn add_resource(items: &ItemData, p: &mut Profile, loot: &str, n: i64) -> i64 {
    let cap = items.stack_cap(loot);
    let d = obj(p
        .d
        .as_object_mut()
        .expect("profile")
        .entry("other_items")
        .or_insert_with(|| json!({})));
    let cur = d.get(loot).and_then(num).map_or(0, |f| f as i64);
    let mut v = 0i64.max(cur + n);
    if n > 0
        && let Some(c) = cap
        && v > c
    {
        v = c.max(v - n);
    }
    if v == 0 {
        d.shift_remove(loot);
    } else {
        d.insert(loot.to_string(), json!(v));
    }
    p.mark_dirty();
    v
}

/// Account history entries kept in the profile (`LOG_LIMIT`).
pub const LOG_LIMIT: usize = 500;

/// `user_score`: Hall of Fame "Top user" points (EP / 1000 + Honor / 100).
pub fn user_score(p: &Profile) -> i64 {
    let pl = &p.d["pilot"];
    let ep = pl.get("ep").and_then(num).unwrap_or(0.0);
    let honor = pl.get("honourPoints").and_then(num).unwrap_or(0.0);
    (ep / 1000.0 + honor / 100.0) as i64
}

/// `user_score_since`: the user points gained over the last `days` days.
pub fn user_score_since(r: &Ranks, p: &mut Profile, days: i64, now: f64) -> i64 {
    let (ep, honor) = (
        since(r, p, "ep", days, now),
        since(r, p, "honor", days, now),
    );
    (ep as f64 / 1000.0 + honor as f64 / 100.0) as i64
}

/// `_since`: the gain of the last `days` days from the daily records (or from the oldest one).
pub fn since(r: &Ranks, p: &mut Profile, field: &str, days: i64, now: f64) -> i64 {
    let hist = p.d["rank"]["history"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let cur = if field == "points" {
        r.breakdown(p, now)["rankPoints"].as_i64().unwrap_or(0)
    } else {
        let key = if field == "ep" { "ep" } else { "honourPoints" };
        p.d["pilot"].get(key).and_then(num).unwrap_or(0.0) as i64
    };
    let limit = today(now - days as f64 * 86400.0);
    let mut days_sorted: Vec<String> = hist.keys().cloned().collect();
    days_sorted.sort();
    let olds: Vec<String> = days_sorted
        .iter()
        .filter(|d| **d <= limit)
        .cloned()
        .collect();
    let olds = if olds.is_empty() {
        days_sorted.into_iter().take(1).collect::<Vec<_>>()
    } else {
        olds
    };
    match olds.last() {
        Some(d) => {
            let old = hist[d][field].as_i64().unwrap_or(0);
            0.max(cur - old)
        }
        None => cur,
    }
}

pub fn zero_points() -> Value {
    let mut m = Map::new();
    m.insert("_".into(), json!("HallOfFameRankingPoints"));
    for k in [
        "honorPoints",
        "belowRanking",
        "belowPoints",
        "missionsCompleted",
        "friendlyPlayersDestroyed",
        "ExperiencePoints",
        "aboveRanking",
        "DestroyedByEnemies",
        "npcShotPoints",
        "DestroyedByRadiationZone",
        "yourRanking",
        "yourLevel",
        "daysSinceRegistration",
        "yourShipType",
        "rankPoints",
        "playerShotPoints",
        "abovePoints",
        "phoenixDestroyed",
    ] {
        m.insert(k.into(), json!(0));
    }
    m.insert("shipsCategoryName".into(), json!(""));
    Value::Object(m)
}

/// One row of the Hall of Fame (`_row`).
fn hof_row(p: &Profile, rank: i64, points: i64, value: i64) -> Value {
    json!({"_": "HallOfFameDataCommand", "userId": p.user_id().unwrap_or(0), "rank": rank,
           "time": "", "points": points, "value": value,
           "userName": p.d["pilot"].get("userName").cloned().unwrap_or(json!(""))})
}

/// The player's row and its rank (`_ranked` with a single player).
fn hof_mine(p: &Profile, points: i64, value: i64) -> Value {
    hof_row(p, 1, points, value)
}

/// Python's `str.title()` for the ship's category name.
pub(crate) fn title(s: &str) -> String {
    let mut out = String::new();
    let mut start = true;
    for c in s.chars() {
        if c.is_alphabetic() {
            if start {
                out.extend(c.to_uppercase());
            } else {
                out.extend(c.to_lowercase());
            }
            start = false;
        } else {
            out.push(c);
            start = true;
        }
    }
    out
}

/// `_page`: one page of the Hall of Fame.
fn page(page_type: &str, rows: Vec<Value>, total: i64, cur: i64) -> Value {
    json!({"_": "HallOfFamePages", "pageType": page_type, "myList": [], "dataList": rows,
           "type": 0, "pageSize": 250, "currentPage": cur, "totalPage": total})
}

/// `ranking_points`: the "Your rank" page's formula parts and thresholds.
fn ranking_points(r: &Ranks, p: &mut Profile, now: f64) -> Value {
    let b = r.breakdown(p, now);
    let pts = b["rankPoints"].as_i64().unwrap_or(0);
    let rank = r.rank_of(pts);
    let thresholds = r.r["thresholds"].as_array().cloned().unwrap_or_default();
    let nxt = thresholds
        .get(rank as usize)
        .and_then(Value::as_i64)
        .unwrap_or(pts);
    let below = if rank > 1 {
        thresholds
            .get((rank - 2) as usize)
            .and_then(Value::as_i64)
            .unwrap_or(0)
    } else {
        0
    };
    let loot = p.ship(None)["lootId"].as_str().unwrap_or("").to_string();
    let name = r.r["ship_points"][&loot]["name"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| title(&loot.replace("ship_", "")));
    let mut out = zero_points().as_object().cloned().unwrap_or_default();
    for (k, v) in b {
        out.insert(k, v);
    }
    out.insert("yourRanking".into(), json!(rank));
    out.insert("aboveRanking".into(), json!((rank + 1).min(21)));
    out.insert("abovePoints".into(), json!(0.max(nxt - pts)));
    out.insert("belowRanking".into(), json!((rank - 1).max(1)));
    out.insert("belowPoints".into(), json!(below));
    out.insert("shipsCategoryName".into(), json!(name));
    Value::Object(out)
}

/// `hof_top`: `HallOfFameTopRequest`.
pub fn hof_top(r: &Ranks, p: &mut Profile, f: &Value, now: f64) -> Option<Msg> {
    let t = f.get("type").and_then(num).unwrap_or(0.0) as i64;
    if matches!(t, 12..=15 | 19) {
        return None; // the clans: `Session::hall_of_clans`
    }
    if t == 17 {
        // the NPC/monster pages: counters from the profile, points from ranks.json
        let c = counters(p).clone();
        let mut npc_rows: Vec<Value> = Vec::new();
        let mut npc: Vec<(i64, String, Value)> = r.r["npc_points"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.parse::<i64>().ok()?, k.clone(), v.clone())))
            .collect();
        npc.sort_by_key(|(n, _, _)| *n);
        for (k, key, v) in npc {
            npc_rows.push(json!({"_": "HallOfFameDataCommand", "userId": k, "rank": 0, "time": "",
                                 "points": v["points"], "value": c["npc"].get(&key).cloned().unwrap_or(json!(0)),
                                 "userName": v["name"]}));
        }
        let mut pages: Vec<Value> = Vec::new();
        let chunks: Vec<Vec<Value>> = npc_rows.chunks(250).map(<[Value]>::to_vec).collect();
        let total = chunks.len() as i64;
        for (i, chunk) in chunks.into_iter().enumerate() {
            pages.push(page("npcPointsDetails", chunk, total, i as i64 + 1));
        }
        let mut ships: Vec<Value> = Vec::new();
        for (key, v) in r.r["ship_points"].as_object().into_iter().flatten() {
            ships.push(json!({"_": "HallOfFameDataCommand", "userId": 0, "rank": 0, "time": "",
                              "points": v["points"], "value": c["player"].get(key).cloned().unwrap_or(json!(0)),
                              "userName": v["name"]}));
        }
        pages.push(page("playerPointsDetails", ships, 1, 1));
        let rp = ranking_points(r, p, now);
        return Some((
            "HallOfFameTopDataListCommand".to_string(),
            json!({"myRankingPoints": rp, "type": 17, "allRankList": [],
                   "pages": pages, "myRankList": []}),
        ));
    }
    let mine: Value = if t == 18 {
        let value = p.d["pilot"].get("factionId").and_then(num).unwrap_or(0.0) as i64;
        let points = user_score(p);
        hof_mine(p, points, value)
    } else {
        let field = if matches!(t, 4..=7) {
            "ep"
        } else if matches!(t, 8..=11) {
            "honor"
        } else {
            "points"
        };
        let days = if matches!(t, 2 | 6 | 10) {
            Some(7)
        } else if t == 16 {
            Some(30)
        } else {
            None
        };
        let value = if field == "points" {
            match days {
                Some(d) => user_score_since(r, p, d, now),
                None => user_score(p),
            }
        } else {
            match days {
                Some(d) => since(r, p, field, d, now),
                None => {
                    let key = if field == "ep" { "ep" } else { "honourPoints" };
                    p.d["pilot"].get(key).and_then(num).unwrap_or(0.0) as i64
                }
            }
        };
        hof_mine(p, value, value)
    };
    let rows = vec![mine.clone()];
    Some((
        "HallOfFameTopDataListCommand".to_string(),
        json!({
            "myRankingPoints": zero_points(), "type": t,
            "allRankList": rows, "pages": [], "myRankList": [mine],
        }),
    ))
}

/// `hof_pages`: `HallOfFamePagesRequest`.
pub fn hof_pages(p: &mut Profile, f: &Value) -> Msg {
    let t = f.get("type").and_then(num).unwrap_or(1.0) as i64;
    let value = match t {
        2 => p.d["pilot"].get("ep").and_then(num).unwrap_or(0.0) as i64,
        3 => p.d["pilot"]
            .get("honourPoints")
            .and_then(num)
            .unwrap_or(0.0) as i64,
        _ => user_score(p),
    };
    let daily = p.d["pilot"].get("dailyRank").and_then(num).unwrap_or(1.0) as i64;
    let row = hof_row(p, 1, value, daily);
    let page = f.get("page").and_then(num).unwrap_or(1.0).max(1.0) as i64;
    let page = page.min(1);
    (
        "HallOfFamePages".to_string(),
        json!({"pageType": "", "myList": [row.clone()], "dataList": [row], "type": t,
               "pageSize": 50, "currentPage": page, "totalPage": 1}),
    )
}

/// `hof_events`: `HallOfFameDataListRequest`.
pub fn hof_events(p: &mut Profile, f: &Value) -> Msg {
    let t = f.get("requested").and_then(num).unwrap_or(0.0) as i64;
    let v = match t {
        2 => p.d["labyrinth"].get("hunts").and_then(num).unwrap_or(0.0) as i64,
        3 => p.d["pve"]["ebl"].get("best").and_then(num).unwrap_or(0.0) as i64,
        4 | 5 => {
            let trips = p.d["mimesis"]["trips"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let mut vals: Vec<i64> = trips.iter().filter_map(num).map(|x| x as i64).collect();
            vals.sort_unstable_by(|a, b| b.cmp(a));
            vals.iter().take(if t == 4 { 10 } else { 1 }).sum()
        }
        6 => (p.d["world_boss"]["event"]
            .get("damage")
            .and_then(num)
            .unwrap_or(0.0) as i64)
            .min(i32::MAX as i64),
        _ => 0,
    };
    let mut rows: Vec<Value> = Vec::new();
    let mut mine: Vec<Value> = Vec::new();
    if v != 0 {
        let time = if t == 3 {
            p.d["pve"]["ebl"]
                .get("best_at")
                .and_then(num)
                .and_then(|ms| {
                    pytime::localtime((ms / 1000.0) as i64)
                        .map(|x| x.at.format("%Y-%m-%d %H:%M").to_string())
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut row = hof_row(p, 1, v, v);
        row["time"] = json!(time);
        mine.push(row.clone());
        rows.push(row);
    }
    (
        "HallOfFameDataListCommand".to_string(),
        json!({"dataList": rows, "type": t, "pages": [], "myList": mine}),
    )
}

/// One list from the same page of every player (`_ranked`): largest value first, then by name. `all[mine]` is the asking player's.
pub fn hof_shared(mut all: Vec<Msg>, mine: usize, page: i64) -> Option<Msg> {
    let mut out = (mine < all.len()).then(|| all[mine].clone())?;
    let list = if out.0 == "HallOfFameTopDataListCommand" {
        ["allRankList", "myRankList"]
    } else {
        ["dataList", "myList"]
    };
    if out.1["type"] == 17 && out.0 == "HallOfFameTopDataListCommand" {
        return Some(out);
    }
    let mut rows: Vec<(bool, Value)> = Vec::new();
    for (i, (_, f)) in all.iter_mut().enumerate() {
        let own = f[list[0]].as_array_mut().map(std::mem::take);
        rows.extend(own.into_iter().flatten().map(|r| (i == mine, r)));
    }
    rows.sort_by_cached_key(|(_, r)| {
        let name = r["userName"].as_str().unwrap_or("").to_lowercase();
        (std::cmp::Reverse(r["points"].as_i64().unwrap_or(0)), name)
    });
    for (i, (_, r)) in rows.iter_mut().enumerate() {
        r["rank"] = json!(i + 1);
    }
    let own: Vec<Value> = rows.iter().filter(|r| r.0).map(|r| r.1.clone()).collect();
    let total = rows.len().div_ceil(50).max(1);
    let page = page.clamp(1, total as i64);
    let shown = rows.into_iter().skip((page as usize - 1) * 50).take(50);
    out.1[list[0]] = shown.map(|r| r.1).collect();
    out.1[list[1]] = json!(own);
    if out.0 == "HallOfFamePages" {
        out.1["currentPage"] = json!(page);
        out.1["totalPage"] = json!(total);
    }
    Some(out)
}

/// `stamp(t)`: Python's `%Y-%m-%d %H:%M:%S` in local time, with the trailing `.0`.
pub fn stamp(t: Option<f64>) -> String {
    let u = t.unwrap_or_else(pytime::now);
    pytime::localtime(u.floor() as i64).map_or_else(String::new, |tm| {
        format!("{}.0", tm.at.format("%Y-%m-%d %H:%M:%S"))
    })
}

const CUR: [(&str, &str); 2] = [("credits", "GOLD"), ("uridium", "PEARL")];

/// `buy_desc`: a purchase's description in the account history (the client's `buy_*` keys).
pub fn buy_desc(loot: &str) -> &'static str {
    if loot.starts_with("ammunition_laser_") {
        return "buy_BATTERY";
    }
    if loot.starts_with("ammunition_mine_") {
        return "buy_MINES";
    }
    if loot.starts_with("ammunition_specialammo_emp") {
        return "buy_EMP";
    }
    if loot.starts_with("ammunition_rocket") || loot.starts_with("ammunition_specialammo_") {
        return "buy_ROCKET";
    }
    if loot.starts_with("equipment_weapon_laser_") {
        return "buy_LASER";
    }
    if loot.starts_with("equipment_weapon_rocketlauncher_") {
        return "buy_ROCKETLAUNCHER";
    }
    if loot.starts_with("equipment_generator_") {
        return "buy_GENERATOR";
    }
    if loot.starts_with("equipment_extra_repbot") {
        return "buy_ROBOT";
    }
    if loot.starts_with("equipment_extra_cpu_") {
        return "buy_CPU";
    }
    if loot.starts_with("drone_formation_") {
        return "buy_SPECIAL";
    }
    if loot.starts_with("drone_") {
        return "buy_DRONE";
    }
    if loot.starts_with("booster_") {
        return "buy_BOOSTER";
    }
    if loot.starts_with("resource_ore_") {
        return "buy_ORE";
    }
    if loot.contains("_design_") {
        return "buy_SHIPMODEL";
    }
    if loot.starts_with("ship_") {
        return "buy_SHIP";
    }
    "buy_SPECIAL"
}

/// `note`: a record in the logbook (newest on top; the list keeps `LOGBOOK_LIMIT` entries, like the client's window).
pub const LOGBOOK_PAGE: usize = 12;
pub const ACCOUNT_PAGE: usize = 50;

/// `logbook(p, f)`: `LogbookDataListRequest {startIndex}` -> `LogbookDataListCommand` (12 per page).
pub fn logbook(p: &Profile, f: &Value) -> crate::bundles::Msg {
    let page = f.get("startIndex").and_then(num).unwrap_or(0.0).max(0.0) as usize;
    let empty = Vec::new();
    let lst =
        p.d.get("logbook")
            .and_then(Value::as_array)
            .unwrap_or(&empty);
    let rows: Vec<Value> = lst
        .iter()
        .skip(page * LOGBOOK_PAGE)
        .take(LOGBOOK_PAGE)
        .map(|e| {
            let mut o = e.as_object().cloned().unwrap_or_default();
            o.insert("_".into(), json!("LogbookDataCommand"));
            Value::Object(o)
        })
        .collect();
    (
        "LogbookDataListCommand".to_string(),
        json!({"startIndex": page, "total": lst.len(), "list": rows}),
    )
}

/// `balance(p, f)`: `BalanceInfoListRequest {page}` -> `BalanceInfoListCommand` (50 rows per page).
pub fn balance(p: &Profile, f: &Value) -> crate::bundles::Msg {
    let empty = Vec::new();
    let lst =
        p.d.get("account_history")
            .and_then(Value::as_array)
            .unwrap_or(&empty);
    let pages = lst.len().div_ceil(ACCOUNT_PAGE).max(1);
    let page = (f.get("page").and_then(num).unwrap_or(1.0) as i64).clamp(1, pages as i64) as usize;
    let fix = [
        ("buy_BATTERY_id", "buy_BATTERY"),
        ("buy_MINES_id", "buy_MINES"),
        ("buy_EMP_id", "buy_EMP"),
        ("buy_ROCKET_id", "buy_ROCKET"),
        ("buy_LASER_id", "buy_LASER"),
        ("buy_ROCKETLAUNCHER_id", "buy_ROCKETLAUNCHER"),
        ("buy_ROBOT_id", "buy_ROBOT"),
        ("buy_CPU_id", "buy_CPU"),
        ("log_purchased_drone_formation_id", "buy_SPECIAL"),
        ("buy_DRONE_id", "buy_DRONE"),
        ("buy_BOOSTER_id", "buy_BOOSTER"),
        ("buy_ORE_id", "buy_ORE"),
        ("buy_SPECIAL_id", "buy_SPECIAL"),
        ("auction_book_back_money", "auction_bookMoneyBack"),
        ("uridium_bank", "title_uridium_bank"),
        ("payout", "clan_hl_auszahlungen"),
        ("gg_reward", "galaxy_gate_done"),
        ("captain_roster_full", "aktion_system_back"),
    ];
    let rows: Vec<Value> = lst
        .iter()
        .skip((page - 1) * ACCOUNT_PAGE)
        .take(ACCOUNT_PAGE)
        .map(|e| {
            let mut o = e.as_object().cloned().unwrap_or_default();
            o.insert("_".into(), json!("BalanceInfoCommand"));
            if let Some(desc) = o["description"].as_str().map(str::to_string)
                && let Some((_, to)) = fix.iter().find(|(from, _)| *from == desc)
            {
                o.insert("description".into(), json!(to));
            }
            Value::Object(o)
        })
        .collect();
    (
        "BalanceInfoListCommand".to_string(),
        json!({"page": page, "pageCount": pages, "list": rows}),
    )
}

pub fn note(p: &mut Profile, info_text: &str, info: &str, count: i64, t: Option<f64>) {
    let entry = json!({
        "quest": 0,
        "info": info,
        "args": "{}",
        "count": count,
        "insertDate": stamp(t),
        "questDone": 0,
        "infoText": info_text,
    });
    let d = p.d.as_object_mut().expect("profile");
    let lst = d
        .entry("logbook")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .expect("logbook");
    lst.insert(0, entry);
    lst.truncate(LOGBOOK_LIMIT);
    p.mark_dirty();
}

/// `note(..., quest=qid, done=1)`: a finished quest's logbook row (`quest.py`'s `complete`).
pub fn note_quest(p: &mut Profile, qid: i64, t: Option<f64>) {
    let entry = json!({
        "quest": qid,
        "info": "",
        "args": "{}",
        "count": 0,
        "insertDate": stamp(t),
        "questDone": 1,
        "infoText": format!("quest_success_{qid}"),
    });
    let d = p.d.as_object_mut().expect("profile");
    let lst = d
        .entry("logbook")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .expect("logbook");
    lst.insert(0, entry);
    lst.truncate(LOGBOOK_LIMIT);
    p.mark_dirty();
}

/// Logbook entries kept in the profile (`LOGBOOK_PAGE` is the window's page; the list is capped like the client's).
pub const LOGBOOK_LIMIT: usize = 500;

/// `sell_desc`: a sale's description in the account history (`sell_*` keys).
pub fn sell_desc(loot: &str) -> String {
    if loot.starts_with("ammunition_laser_") {
        return "sell_batteries".into();
    }
    if loot.starts_with("ammunition_rocket")
        || loot.starts_with("ammunition_mine_")
        || loot.starts_with("ammunition_specialammo_")
    {
        return "sell_rockets".into();
    }
    if loot.starts_with("equipment_weapon_laser_") {
        return "sell_laser".into();
    }
    if loot.starts_with("equipment_weapon_rocketlauncher_") {
        return "sell_rocketlauncher".into();
    }
    if loot.starts_with("equipment_generator_") {
        return "sell_generator".into();
    }
    if loot.starts_with("equipment_extra_repbot") {
        return "sell_robot".into();
    }
    if loot.starts_with("drone_designs_") {
        return format!(
            "sell_drone_designs_{}",
            loot.rsplit('_').next().unwrap_or("")
        );
    }
    if loot.starts_with("drone_") {
        return "sell_drone".into();
    }
    "sell_special".into()
}

/// `money`: a movement in the account history (spending when negative).
pub fn money(
    p: &mut Profile,
    cur: &str,
    amount: i64,
    description: &str,
    internal: &str,
    qty: i64,
    t: Option<f64>,
) {
    if amount == 0 {
        return;
    }
    let Some(kind) = CUR.iter().find(|(c, _)| *c == cur).map(|(_, k)| *k) else {
        return;
    };
    let entry = json!({
        "internalInfo": internal,
        "insertDate": stamp(t),
        "amountType": format!("{kind}_{}", if amount > 0 { "PLUS" } else { "MINUS" }),
        "amount": amount.abs(),
        "infoText": qty,
        "description": description,
        "userId": p.d["pilot"].get("userId").cloned().unwrap_or(json!(0)),
    });
    let d = p.d.as_object_mut().expect("profile");
    let list = d
        .entry("account_history")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .expect("account_history");
    list.insert(0, entry);
    list.truncate(LOG_LIMIT);
    p.mark_dirty();
    if amount < 0 && cur == "uridium" {
        p.uridium_spent = true;
    }
}

/// The part of `gain` a purchase spends (`inventory.spend`): credits/uridium and the history entry.
pub fn gain_currency(p: &mut Profile, field: &str, n: i64, reason: Option<&str>, detail: &str) {
    if let Some(pilot) = p.d["pilot"].as_object_mut() {
        let cur = pilot.get(field).and_then(num).unwrap_or(0.0) as i64;
        pilot.insert(field.to_string(), json!(cur + n));
        pilot.entry("ep").or_insert(json!(0));
        pilot.entry("honourPoints").or_insert(json!(0));
        pilot.entry("level").or_insert(json!(1));
    }
    p.mark_dirty();
    if let Some(reason) = reason {
        money(p, field, n, reason, detail, 0, None);
    }
    let key = if field == "honourPoints" {
        "honor"
    } else {
        field
    };
    if n > 0 && reason != Some("auction_bookMoneyBack") {
        p.ach("gain", json!({key: n}));
    }
}
