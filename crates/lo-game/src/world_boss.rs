//! World Boss: the Dreadfyre Fortress in Treacherous Domain (`world_boss.WorldBoss`): its windows, the event's tiers and their rewards, the
//! progress and rank lists, what the save keeps. The battle itself is `world_boss_run`.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::gate_run::Point;
use crate::mode_run::Act;
use crate::shop::Shop;
use crate::world_boss_run::Battle;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::sync::Arc;

pub const FORTRESS: &str = "wb_fortress";
pub const GUARDIAN: &str = "wb_guardian";
pub const HARBINGER: &str = "wb_harbinger";
const BOSS_NAME: &str = "Dreadfyre Fortress";
/// The official FAQ: UCB-100 x6, RSB-75 x7 during the event.
const AMMO_BONUS: [(&str, i64); 2] = [
    ("ammunition_laser_ucb-100", 6),
    ("ammunition_laser_rsb-75", 7),
];
const WINDOW: f64 = 30.0 * 60.0;

pub(crate) fn i(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

pub(crate) fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

pub(crate) fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

pub(crate) fn rewards(rows: &Value) -> Value {
    let row = |r: &Value| json!({"_": "RewardModule", "lootId": r[0], "amount": i(&r[1])});
    list(rows).iter().map(row).collect()
}

fn title(key: &Value) -> Value {
    match key.as_str() {
        Some(key) => json!({"_": "RewardTitleModule", "titleKey": key}),
        None => Value::Null,
    }
}

fn day(now: f64, back: i64) -> String {
    lo_core::pytime::localtime(now as i64)
        .map(|t| (t.at.date() - chrono::Duration::days(back)).to_string())
        .unwrap_or_default()
}

/// `shop.prize` for each row.
pub(crate) fn prizes(rows: &Value) -> impl Iterator<Item = Act> {
    let row = |r: &Value| Act::Prize(r[0].as_str().unwrap_or("").into(), i(&r[1]));
    list(rows).iter().map(row).collect::<Vec<_>>().into_iter()
}

/// The end of the event: the fragments that were left.
pub struct Ended {
    pub fragments: i64,
    pub honor: i64,
}

pub struct WorldBoss {
    /// `major_content.json`'s `world_boss`.
    pub(crate) d: Value,
}

impl WorldBoss {
    pub fn load(data: &GameData) -> Result<WorldBoss, String> {
        let all = data
            .raw("major_content.json")
            .map_err(|e| format!("major_content.json: {e}"))?;
        Ok(WorldBoss {
            d: all["world_boss"].clone(),
        })
    }

    /// `_register`: the battle's aliens among the types.
    pub fn register(&self, types: &mut Map<String, Value>) {
        let names = [
            ("dreadfyre_fortress", FORTRESS),
            ("dreadfyre_guardian", GUARDIAN),
            ("dreadfyre_harbinger", HARBINGER),
        ];
        for (key, tip) in names {
            let Some(mut d) = self.d["npcs"][key].as_object().cloned() else {
                continue;
            };
            d.remove("orbit_radius");
            let bonus: Map<String, Value> = AMMO_BONUS
                .iter()
                .map(|(a, k)| (a.to_string(), json!(k)))
                .collect();
            d.insert("ammo_multiplier".into(), bonus.into());
            if tip == FORTRESS {
                let laser = &self.d["fortress_laser"];
                d.insert("range".into(), laser["range"].clone());
                d.insert("damage".into(), laser["damage"].clone());
            }
            types.insert(tip.into(), d.into());
        }
    }

    pub fn map(&self) -> i64 {
        self.d["map"].as_i64().unwrap_or(482)
    }

    fn event(&self) -> &str {
        self.d["event"].as_str().unwrap_or("world_boss")
    }

    pub fn active(&self, cal: &EventCalendar, now: f64) -> bool {
        cal.active(now).contains(self.event())
    }

    /// (open, start, end, next start).
    fn window(&self, set: &Settings, now: f64) -> (bool, f64, f64, f64) {
        crate::event_portals::boss_window(&self.d, set, now)
    }

    pub(crate) fn fragment(&self) -> &str {
        self.d["part"]
            .as_str()
            .unwrap_or("resource_collectable_infiltrator-fragment")
    }

    /// The save's part of the event; the rewards of the day begin anew.
    pub(crate) fn state<'a>(&self, p: &'a mut Profile, now: f64) -> &'a mut Map<String, Value> {
        let today = day(now, 0);
        if !p.d["world_boss"].is_object() {
            p.d["world_boss"] = json!({});
        }
        let st = p.d["world_boss"].as_object_mut().expect("an object");
        if st.get("day").and_then(Value::as_str) != Some(today.as_str()) {
            st.insert("day".into(), today.into());
            st.insert("claimed".into(), json!({}));
        }
        for (k, v) in [
            ("total", json!(0)),
            ("tier", json!(0)),
            ("h_ref", json!(0)),
            ("claimed", json!({})),
            ("input", json!(false)),
        ] {
            st.entry(k).or_insert(v);
        }
        st
    }

    /// The unit of the tiers: the hull and shield of the last battle's Fortress.
    pub(crate) fn h_ref(&self, p: &mut Profile, now: f64) -> i64 {
        let last = i(&self.state(p, now)["h_ref"]);
        let full = &self.d["npcs"]["dreadfyre_fortress"];
        if last != 0 {
            last
        } else {
            i(&full["hp"]) + i(&full["shield"])
        }
    }

    fn tier_need(&self, p: &mut Profile, k: usize, now: f64) -> i64 {
        (f(&self.d["tier"][k - 1]["multiplier"]) * self.h_ref(p, now) as f64) as i64
    }

    // ------------------------------------------------------------ the window
    fn info_cmd(&self, p: &mut Profile, cal: &EventCalendar, set: &Settings, now: f64) -> Msg {
        let (open, _, _, next) = self.window(set, now);
        let (tier, total) = {
            let st = self.state(p, now);
            (i(&st["tier"]) as usize, i(&st["total"]))
        };
        let rows = list(&self.d["tier"]);
        let need = self.tier_need(p, (tier + 1).min(rows.len()), now);
        let have = if tier >= rows.len() { need } else { total };
        let tiers: Vec<Value> = rows
            .iter()
            .map(|r| {
                json!({"_": "PublicWorldBossTier", "rewardModuleList": rewards(&r["rewards"]), "tierName": format!("Tier {}", r["tier"]),
                       "to": r["tier"], "rewardTitleModule": title(&r["title"]), "from": r["tier"]})
            })
            .collect();
        let on = self.active(cal, now);
        let left = if on {
            cal.time_left(self.event(), now)
        } else {
            0
        };
        (
            "PublicWorldBossInfoCommand".into(),
            json!({"publicWorldBossTierList": tiers, "timeToNextRaidSeconds": if open { 0 } else { ((next - now) as i64).max(0) },
                   "raiding": open && on, "timeToEventEndSeconds": left, "currHealth": have.min(need), "maxHealth": need.max(1),
                   "currTier": tier}),
        )
    }

    /// `battle`: the damage dealt in the one under way, and its Fortress' hull and shield once it came.
    fn raid_cmd(&self, p: &mut Profile, battle: Option<(i64, Option<i64>)>, now: f64) -> Msg {
        let full = battle.and_then(|b| b.1);
        let hp = full.unwrap_or_else(|| self.h_ref(p, now));
        let claimed = self.state(p, now)["claimed"].clone();
        let rows: Vec<Value> = list(&self.d["progress"])
            .iter()
            .map(|r| {
                json!({"_": "PublicWorldBossRaidIntensity", "currDamage": battle.map_or(0, |b| b.0),
                       "maxDamage": (hp as f64 * f(&r["ratio"])) as i64, "intensity": r["tier"],
                       "claim": i(&claimed[r["tier"].to_string()]), "rewards": rewards(&r["rewards"]), "claimLimit": r["daily"]})
            })
            .collect();
        (
            "PublicWorldBossRaidCommand".into(),
            json!({"raidlist": rows}),
        )
    }

    fn rank_cmd(&self) -> Msg {
        let rows: Vec<Value> = list(&self.d["ranking"])
            .iter()
            .map(|r| {
                json!({"_": "PublicWorldBossRankReward", "rewardTitleModule": title(&r["titles"][0]), "to": r["e"],
                       "rewards": rewards(&r["rewards"]), "from": r["from_"]})
            })
            .collect();
        (
            "PublicWorldBossRankCommand".into(),
            json!({"ranklist": rows}),
        )
    }

    /// `PublicWorldBossRequest`: the window, then what must come half a second later (the client drops it before).
    pub fn handle(
        &self,
        p: &mut Profile,
        cal: &EventCalendar,
        set: &Settings,
        battle: Option<(i64, Option<i64>)>,
        now: f64,
    ) -> (Vec<Msg>, Vec<Msg>) {
        let later = vec![self.raid_cmd(p, battle, now), self.rank_cmd()];
        (vec![self.info_cmd(p, cal, set, now)], later)
    }

    /// For the rankings and the Hall of Fame: today's and the event's damage, the time in battle, the best rank.
    pub(crate) fn tally(&self, p: &mut Profile, damage: i64, rank: Option<i64>, now: f64) {
        let (today, before) = (day(now, 0), day(now, 1));
        let st = self.state(p, now);
        let last = st.get("last").map_or(0.0, f);
        let days = st.entry("days").or_insert_with(|| json!({}));
        if let Some(days) = days.as_object_mut() {
            days.retain(|k, _| *k >= before);
            days.entry(today.clone()).or_insert_with(|| json!({}));
        }
        st.entry("event").or_insert_with(|| json!({}));
        for of_day in [true, false] {
            let row = if of_day {
                &mut st["days"][&today]
            } else {
                &mut st["event"]
            };
            row["damage"] = json!(i(&row["damage"]) + damage);
            if damage != 0 && now - last < 60.0 {
                row["sec"] = json!(f(&row["sec"]) + now - last);
            }
            if let Some(rank) = rank {
                let best = row["order"].as_i64().filter(|r| *r != 0);
                row["order"] = json!(best.unwrap_or(rank).min(rank));
            }
        }
        if damage != 0 {
            st.insert("last".into(), json!(now));
        }
        p.mark_dirty();
    }

    /// The damage over the whole event: a tier passed gives its rewards at once.
    pub(crate) fn add_damage(&self, p: &mut Profile, damage: i64, now: f64) -> Vec<Act> {
        let total = i(&self.state(p, now)["total"]) + damage;
        self.state(p, now)["total"] = json!(total);
        self.tally(p, damage, None, now);
        let mut acts = Vec::new();
        loop {
            let k = i(&self.state(p, now)["tier"]) as usize + 1;
            let Some(row) = self.d["tier"].get(k - 1) else {
                break;
            };
            let need = self.tier_need(p, k, now);
            let st = self.state(p, now);
            let total = i(&st["total"]);
            if total < need {
                break;
            }
            st["total"] = json!(total - need);
            st["tier"] = json!(k);
            p.mark_dirty();
            acts.extend(prizes(&row["rewards"]));
            for r in list(&row["rewards"]) {
                if r[0] == self.fragment() {
                    p.ach("loot", json!({"loot": r[0], "amount": r[1]}));
                }
            }
            if let Some(t) = row["title"].as_str() {
                crate::ranks::grant_title(p, t);
            }
            acts.push(Act::Line(format!(
                "log_msg_worldboss_tier_increase|%BOSSNAME%|{BOSS_NAME}|%TIER%|{k}"
            )));
            acts.push(Act::Log(format!("   World Boss kademe {k}")));
        }
        acts
    }

    // ------------------------------------------------------------ the portal and the map
    /// `portal_window`: where the portal leads, or why it does not.
    pub fn enter(
        &self,
        cal: &EventCalendar,
        set: &Settings,
        rng: &mut Random,
        now: f64,
    ) -> Result<Point, Msg> {
        if !self.active(cal, now) || !self.window(set, now).0 {
            return Err(Shop::screen("Treacherous Domain is closed."));
        }
        let (w, h) = (crate::extra_portals::MAP_W, crate::extra_portals::MAP_H);
        let x = (w / 2 + rng.randint(-600, 600)) as f64;
        Ok((x, (h / 2 + 1500) as f64))
    }

    /// `attach` on the event's map: the battle begins, or goes on from `saved` (this session's) or the save's copy. No battle: the pilot goes
    /// home, with what to tell them. `power`: their strength.
    #[allow(clippy::too_many_arguments)]
    pub fn arrive(
        self: &Arc<Self>,
        p: &mut Profile,
        rng: &mut Random,
        cal: &EventCalendar,
        set: &Settings,
        size: Point,
        saved: Option<Value>,
        power: f64,
        now: f64,
    ) -> (Vec<Act>, Option<Battle>) {
        let (open, mut start, mut end, _) = self.window(set, now);
        if !open || !self.active(cal, now) {
            return (Vec::new(), None);
        }
        let st = self.state(p, now);
        if now < st.get("done_end").map_or(0.0, f) {
            let text = "The battle in Treacherous Domain is over for this window.";
            return (vec![Act::Send(vec![Shop::screen(text)])], None);
        }
        let left = saved.or_else(|| st.get("resume").cloned());
        let left = left.filter(|s| now < f(&s["end"]));
        st.shift_remove("resume");
        if let Some(s) = &left {
            (start, end) = (f(&s["start"]), f(&s["end"]));
        } else if set.switch("session_always_open") {
            // the battle starts when the pilot comes
            (start, end) = (now, now + WINDOW);
        }
        st.insert("input".into(), true.into());
        p.mark_dirty();
        let (acts, run) = Battle::arrive(
            self.clone(),
            p,
            rng,
            set,
            (start, end),
            size,
            left,
            power,
            now,
        );
        (acts, Some(run))
    }

    /// `mark_done`: no second fight in this window.
    pub(crate) fn mark_done(&self, p: &mut Profile, end: f64, now: f64) {
        let st = self.state(p, now);
        st.insert("done_end".into(), json!(end));
        st.shift_remove("resume");
        p.mark_dirty();
    }

    /// `tick`: when the event is over the fragments left become honor; a battle that began before ends under its rules (`running`).
    pub fn tick(
        &self,
        p: &mut Profile,
        cal: &EventCalendar,
        running: bool,
        now: f64,
    ) -> Option<Ended> {
        let none = |v: Option<&Value>| v.is_none_or(Value::is_null);
        if self.active(cal, now) {
            if none(self.state(p, now).get("period")) {
                let since = cal.period(self.event(), now).map_or(now, |p| p.0);
                self.state(p, now).insert("period".into(), json!(since));
                p.mark_dirty();
            }
            return None;
        }
        if running || none(p.d["world_boss"].get("period")) {
            return None;
        }
        let n = p.resource(self.fragment()) as i64;
        if n > 0 {
            p.add_resource(self.fragment(), -n);
        }
        p.d["world_boss"] = json!({});
        p.mark_dirty();
        (n > 0).then(|| Ended {
            fragments: n,
            honor: n * self.d["fragment_honor"].as_i64().unwrap_or(1),
        })
    }
}
