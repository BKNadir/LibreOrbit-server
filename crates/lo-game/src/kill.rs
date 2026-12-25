//! What a destroyed alien gives its killer (`world.npc_reward`): the reward with its bonuses, the level, the log lines, the drones'
//! points, a booster and the kill streak.

use crate::bank::Bank;
use crate::booster::{self, Gain};
use crate::bundles::Msg;
use crate::items::ItemData;
use crate::map_links::MapLinks;
use crate::ranks;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Map, Value, json};

/// At most one report of the reward lines per this many seconds (`NOTICE_GAP_SEC`).
pub const NOTICE_GAP_SEC: f64 = 1.0;
/// The most between two kills of a streak (`STREAK_GAP_SEC`).
const STREAK_GAP_SEC: f64 = 10.0;
const STREAKS: [(i64, &str); 4] = [
    (3, "epic_msg_killstreak_triplekill"),
    (6, "epic_msg_killstreak_unstoppable"),
    (10, "epic_msg_killstreak_godlike"),
    (15, "epic_msg_killstreak_likeaboss"),
];
/// The reward lines' kinds, in the order they are shown (`REWARD_LINES`).
const LINES: [&str; 4] = ["EP", "HON", "CRE", "URI"];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Amounts {
    pub ep: i64,
    pub honor: i64,
    pub credits: i64,
    pub uridium: i64,
}

impl Amounts {
    /// A pilot's part of a shared kill, rounded up.
    pub fn part(self, share: i64, ratio: f64) -> Amounts {
        if share <= 1 && ratio >= 1.0 {
            return self;
        }
        let share = share.max(1);
        self.map(|v| ((v + share - 1).div_euclid(share) as f64 * ratio.min(1.0)).ceil() as i64)
    }

    fn map(self, mut f: impl FnMut(i64) -> i64) -> Amounts {
        Amounts {
            ep: f(self.ep),
            honor: f(self.honor),
            credits: f(self.credits),
            uridium: f(self.uridium),
        }
    }
}

/// The new totals after a gain (`Profile.gain`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    pub now: Amounts,
    pub level: i64,
    pub leveled_up: bool,
}

/// The level table (`levels.json`) and the X-1 maps' reduced reward (`npc.json`).
pub struct Rules {
    levels: Vec<(i64, i64)>,
    x1_reward: Vec<(i64, f64)>,
    /// The clans, which tax what their members earn.
    pub clans: std::sync::Mutex<crate::clan::Book>,
}

fn pilot(p: &Profile, k: &str) -> i64 {
    p.d["pilot"].get(k).and_then(num).unwrap_or(0.0) as i64
}

impl Rules {
    pub fn load(data: &GameData, npc: &Value) -> Result<Rules, String> {
        let d = data
            .raw("levels.json")
            .map_err(|e| format!("levels.json: {e}"))?;
        let rows = |v: &Value| -> Vec<(i64, f64)> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| Some((num(&r[0])? as i64, num(&r[1])?)))
                .collect()
        };
        Ok(Rules {
            levels: rows(&d["levels"])
                .into_iter()
                .map(|(l, n)| (l, n as i64))
                .collect(),
            x1_reward: rows(&npc["combat"]["x1_reward"]),
            clans: Default::default(),
        })
    }

    /// `level_for`.
    pub fn level_for(&self, ep: i64) -> i64 {
        self.levels
            .iter()
            .rfind(|(_, need)| ep >= *need)
            .map_or(1, |(l, _)| *l)
    }

    /// Raises the level the EP allow -> the new level if it went up.
    pub fn level_up(&self, p: &mut Profile) -> Option<i64> {
        let new = self.level_for(pilot(p, "ep"));
        if new <= pilot(p, "level").max(1) {
            return None;
        }
        p.d["pilot"]["level"] = json!(new);
        p.mark_dirty();
        p.ach("level", json!({"value": new}));
        Some(new)
    }

    /// `Profile.gain`: adds the rewards; the account history, the Uridium Bank and the counters follow.
    pub fn gain(
        &self,
        p: &mut Profile,
        bank: &Bank,
        g: Amounts,
        reason: Option<&str>,
        detail: &str,
    ) -> Totals {
        self.gain_counted(p, bank, g, reason, detail, 0)
    }

    /// `gain` with the number of things sold, for the account history.
    pub fn gain_counted(
        &self,
        p: &mut Profile,
        bank: &Bank,
        g: Amounts,
        reason: Option<&str>,
        detail: &str,
        count: i64,
    ) -> Totals {
        let mut g = g;
        if let Some(r) = reason {
            let mut clans = self.clans.lock().unwrap_or_else(|e| e.into_inner());
            g.credits -= clans.tax(p, g.credits, r);
        }
        for (field, n) in [
            ("ep", g.ep),
            ("honourPoints", g.honor),
            ("credits", g.credits),
            ("uridium", g.uridium),
        ] {
            let v = pilot(p, field) + n;
            p.d["pilot"][field] = json!(v);
        }
        p.mark_dirty();
        if let Some(r) = reason {
            ranks::money(p, "credits", g.credits, r, detail, count, None);
            ranks::money(p, "uridium", g.uridium, r, detail, count, None);
        }
        if g.uridium > 0 {
            bank.accrue(p, g.uridium, reason);
        }
        if reason != Some("auction_bookMoneyBack") {
            p.ach(
                "gain",
                json!({"ep": g.ep, "honor": g.honor, "credits": g.credits, "uridium": g.uridium}),
            );
        }
        let up = self.level_up(p);
        Totals {
            now: Amounts {
                ep: pilot(p, "ep"),
                honor: pilot(p, "honourPoints"),
                credits: pilot(p, "credits"),
                uridium: pilot(p, "uridium"),
            },
            level: pilot(p, "level").max(1),
            leveled_up: up.is_some(),
        }
    }

    /// `kill_reward`: the type's reward with the ship's bonuses, the X-1 reduction and the panel's multipliers.
    #[allow(clippy::too_many_arguments)]
    pub fn reward(
        &self,
        base: Amounts,
        mods: &Map<String, Value>,
        links: &MapLinks,
        map_id: i64,
        settings: &Settings,
        p: &Profile,
        rng: &mut Random,
    ) -> Amounts {
        let m = |k: &str| mods.get(k).and_then(num).unwrap_or(0.0);
        let more = |v: i64, k: &str| (v as f64 * (1.0 + m(k))) as i64;
        let mut o = Amounts {
            ep: more(base.ep, "ep"),
            honor: more(base.honor, "honor"),
            credits: more(base.credits, "credits"),
            uridium: base.uridium,
        };
        if o.uridium != 0 && rng.random() < m("double_uridium") {
            o.uridium *= 2;
        }
        let own_x1 = links.name(map_id).ends_with("-1")
            && links.company(map_id).is_some()
            && links.company(map_id) == p.d["pilot"].get("factionId").and_then(Value::as_i64);
        if own_x1 && settings.switch("x1_cargo") {
            let lv = pilot(p, "level").max(1);
            if let Some((_, f)) = self.x1_reward.iter().rfind(|(l, _)| lv >= *l) {
                o = o.map(|v| (v as f64 * f) as i64);
            }
        }
        Amounts {
            ep: settings.amount("ep", o.ep, Some("npc"), rng),
            honor: settings.amount("honor", o.honor, Some("npc"), rng),
            credits: settings.amount("credits", o.credits, Some("npc"), rng),
            uridium: settings.amount("uridium", o.uridium, Some("npc"), rng),
        }
    }
}

/// `reward_msgs`: the log lines, the level-up effect and the currency counters.
pub fn reward_msgs(items: &ItemData, uid: i64, tot: &Totals, g: &Amounts) -> Vec<Msg> {
    let mut msgs = Vec::new();
    let line = |s: String| {
        let (n, f) = items.legacy(&s);
        (n.to_string(), f)
    };
    let currency = |loot: &str, id: i64, n: i64| {
        (
            "InventoryItemUpdatedCommand".to_string(),
            json!({"item": {"_": "InventoryItemModule", "upgradeLevel": 0, "lootId": loot, "amount": n, "itemId": id, "star": 0,
                            "isNew": false, "hangarId": 0, "extAttributes": [], "inventoryItemAttributes": []}}),
        )
    };
    let t = &tot.now;
    if g.ep != 0 {
        msgs.push(line(format!("0|LM|ST|EP|{}|{}|{}", g.ep, t.ep, tot.level)));
    }
    if tot.leveled_up {
        msgs.push((
            "LevelUpCommand".to_string(),
            json!({"uid": uid, "newLevel": tot.level}),
        ));
    }
    if g.honor != 0 {
        msgs.push(line(format!("0|LM|ST|HON|{}|{}", g.honor, t.honor)));
    }
    if g.credits != 0 {
        msgs.push(line(format!("0|LM|ST|CRE|{}|{}", g.credits, t.credits)));
        msgs.push(currency("currency_credits", -1908845164, t.credits));
    }
    if g.uridium != 0 {
        msgs.push(line(format!("0|LM|ST|URI|{}|{}", g.uridium, t.uridium)));
        msgs.push(currency("currency_uridium", -707736347, t.uridium));
    }
    msgs
}

/// The kinds of a reward line's text (`EP`, `HON`, `CRE`, `URI`).
fn line_kind(m: &Msg) -> Option<&'static str> {
    let text = m.1.get("message")?.as_str()?;
    let kind = text.strip_prefix("0|LM|ST|")?.split('|').next()?;
    LINES
        .into_iter()
        .find(|k| *k == kind && m.0 == "LegacyModule")
}

/// The reward lines of kills close together, shown as one report (`kill_notice`).
#[derive(Default)]
pub struct Notice {
    lines: Vec<Msg>,
    due: Option<f64>,
    last: f64,
}

impl Notice {
    /// Keeps the reward lines for the next report -> the other messages, to send at once.
    pub fn hold(&mut self, msgs: Vec<Msg>, now: f64) -> Vec<Msg> {
        let (lines, out): (Vec<Msg>, Vec<Msg>) =
            msgs.into_iter().partition(|m| line_kind(m).is_some());
        if !lines.is_empty() {
            self.lines.extend(lines);
            self.due
                .get_or_insert(now + NOTICE_GAP_SEC.max(self.last + NOTICE_GAP_SEC - now));
        }
        out
    }

    /// The report when its time has come.
    pub fn flush(&mut self, now: f64) -> Vec<Msg> {
        if self.due.is_none_or(|t| now < t) {
            return Vec::new();
        }
        self.due = None;
        self.last = now;
        merge_lines(&std::mem::take(&mut self.lines))
    }
}

/// `merge_reward_lines`: one line per kind, the gains added up, the latest total and level.
fn merge_lines(lines: &[Msg]) -> Vec<Msg> {
    LINES
        .into_iter()
        .filter_map(|kind| {
            let mut row: Option<Vec<String>> = None;
            for m in lines.iter().filter(|m| line_kind(m) == Some(kind)) {
                let mut p: Vec<String> = m.1["message"]
                    .as_str()?
                    .split('|')
                    .map(str::to_string)
                    .collect();
                if let Some(old) = &row {
                    let sum = old[4].parse::<i64>().ok()? + p[4].parse::<i64>().ok()?;
                    p[4] = sum.to_string();
                }
                row = Some(p);
            }
            let mut m = lines.iter().rfind(|m| line_kind(m) == Some(kind))?.clone();
            m.1["message"] = json!(row?.join("|"));
            Some(m)
        })
        .collect()
}

/// Kills in a row (`kill_streak`); it resets on death.
#[derive(Default)]
pub struct Streak {
    count: i64,
    last: f64,
}

impl Streak {
    pub fn reset(&mut self) {
        *self = Streak::default();
    }

    /// One more kill -> the streak's length and its text key when one is reached.
    pub fn kill(&mut self, now: f64) -> Option<(i64, &'static str)> {
        self.count = if now - self.last <= STREAK_GAP_SEC {
            self.count + 1
        } else {
            1
        };
        self.last = now;
        let (top, boss) = STREAKS[STREAKS.len() - 1];
        STREAKS
            .iter()
            .find(|(c, _)| *c == self.count)
            .map(|(_, k)| *k)
            .or((self.count > top && (self.count - top) % 5 == 0).then_some(boss))
            .map(|k| (self.count, k))
    }
}

/// `note_kill`: the logbook's lines.
pub fn note_kill(p: &mut Profile, npc_id: &Value, g: &Amounts, now: f64) {
    if g.honor != 0 {
        let key = format!("honour_points_{}", g.honor);
        ranks::note(p, &key, "", 0, Some(now));
    }
    if g.ep != 0 {
        let key = format!("experience_points_{}", g.ep);
        ranks::note(p, &key, "", 0, Some(now));
    }
    let id = npc_id.as_i64().unwrap_or(0);
    ranks::note(p, &format!("kill_npcID_{id}"), "", 0, Some(now));
}

/// The alien's name in the drone points table: without its decoration and rank.
fn plain_name(name: &str) -> &str {
    let mut n = name.trim_matches(|c: char| !c.is_ascii_alphabetic());
    for pre in ["Boss ", "Uber ", "Über ", "Uber"] {
        n = n.strip_prefix(pre).unwrap_or(n);
    }
    n
}

/// `drone_points`: the points the drones get for this alien, by the ship flown.
pub fn drone_points(
    items: &ItemData,
    p: &Profile,
    name: &str,
    settings: &Settings,
    rng: &mut Random,
) -> i64 {
    let table = &items.e["drone_points"];
    let order = table["_ship_order"].as_array();
    let ship = p.ship(None)["lootId"].as_str().unwrap_or("");
    let n = order.map_or(0, Vec::len);
    let col = order
        .and_then(|o| o.iter().position(|x| x == ship))
        .unwrap_or(n.saturating_sub(1));
    let pts = table[plain_name(name)][col].as_i64().unwrap_or(0);
    settings.amount("drone_xp", pts, None, rng)
}

/// `pvp_drone_points`: by the ship destroyed (an unknown one counts as a Goliath) and the ship flown.
pub fn pvp_drone_points(
    items: &ItemData,
    p: &Profile,
    victim: &str,
    settings: &Settings,
    rng: &mut Random,
) -> i64 {
    let table = &items.e["drone_points"]["player"];
    let order = table["_ship_order"].as_array();
    let ship = p.ship(None)["lootId"].as_str().unwrap_or("");
    let n = order.map_or(0, Vec::len);
    let col = order
        .and_then(|o| o.iter().position(|x| x == ship))
        .unwrap_or(n.saturating_sub(1));
    let row = match &table[victim] {
        r if r.is_array() => r,
        _ => &table["ship_goliath"],
    };
    settings.amount("drone_xp", row[col].as_i64().unwrap_or(0), None, rng)
}

/// `add_drone_points` -> the drones that went up a level.
pub fn add_drone_points(items: &ItemData, p: &mut Profile, pts: i64) -> Vec<Value> {
    let need: Vec<i64> = items.e["drone_levels"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|l| l["points"].as_i64().unwrap_or(0))
        .collect();
    let mut up = Vec::new();
    if pts == 0 {
        return up;
    }
    for x in p.d["drones"].as_array_mut().into_iter().flatten() {
        let points = x["points"].as_i64().unwrap_or(0) + pts;
        x["points"] = json!(points);
        let old = x["level"].as_i64().unwrap_or(1).max(0) as usize;
        let mut lv = old;
        while lv < need.len() && points >= need[lv] {
            lv += 1;
        }
        if lv > old {
            x["level"] = json!(lv);
            up.push(x.clone());
        }
    }
    p.mark_dirty();
    if !up.is_empty() {
        p.sync_equipment();
    }
    up
}

/// `booster_drop`: a booster from a Boss or Uber alien -> its type and the hours shown.
pub fn booster_drop(
    items: &ItemData,
    p: &mut Profile,
    name: &str,
    settings: &Settings,
    rng: &mut Random,
    now: f64,
) -> Option<(String, i64, i64)> {
    let kind = if name.starts_with("..::{") {
        "boss"
    } else if name.starts_with("( Uber") {
        "uber"
    } else {
        return None;
    };
    let d = &items.e["boosters"]["drop"];
    let chance = d["probability"][kind].as_f64().unwrap_or(0.0);
    if rng.random() >= settings.chance("drop", chance, Some("booster")) {
        return None;
    }
    let of = |k: &str, h: Option<i64>| -> Vec<(String, Option<i64>)> {
        let list = d[k].as_array().into_iter().flatten();
        list.filter_map(Value::as_str)
            .map(|l| (l.to_string(), h))
            .collect()
    };
    let mut all = of("kinds", None);
    all.extend(of("kinds_1h", Some(1)));
    if all.is_empty() {
        return None;
    }
    let (loot, hours) = rng.choice(&all).clone();
    let bound = |i: usize| d["hour"][i].as_i64().unwrap_or(1);
    let hours = hours.unwrap_or_else(|| rng.randint(bound(0), bound(1)));
    let seconds = hours as f64 * 3600.0;
    booster::add(items, p, settings, &loot, Gain::Dropped { seconds }, now);
    let shown = (hours as f64 * settings.multiplier("booster_duration", None)).round() as i64;
    Some((loot, hours, shown.max(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(s: &str) -> Msg {
        ("LegacyModule".to_string(), json!({"message": s}))
    }

    #[test]
    fn lines_of_close_kills_become_one_report() {
        let mut n = Notice::default();
        let other = line("0|A|STM|x");
        let out = n.hold(vec![line("0|LM|ST|URI|1|11"), other.clone()], 100.0);
        assert_eq!(out, [other]);
        n.hold(
            vec![line("0|LM|ST|URI|1|12"), line("0|LM|ST|EP|400|800|1")],
            100.4,
        );
        assert!(n.flush(100.9).is_empty());
        assert_eq!(
            n.flush(101.0),
            [line("0|LM|ST|EP|400|800|1"), line("0|LM|ST|URI|2|12")]
        );
        assert!(n.flush(105.0).is_empty());
    }

    #[test]
    fn a_streak_counts_kills_close_in_time() {
        let mut s = Streak::default();
        let hits: Vec<i64> = (0..26)
            .filter_map(|i| s.kill(f64::from(i)))
            .map(|(n, _)| n)
            .collect();
        assert_eq!(hits, [3, 6, 10, 15, 20, 25]);
        assert_eq!(s.kill(100.0), None);
        assert_eq!(s.count, 1);
    }

    #[test]
    fn names_lose_their_decoration() {
        assert_eq!(plain_name("..::{ Boss Lordakia }::.."), "Lordakia");
        assert_eq!(plain_name("( UberStreuner )"), "Streuner");
        assert_eq!(plain_name("-=[ Saimon ]=-"), "Saimon");
    }
}
