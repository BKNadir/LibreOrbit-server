//! The clans' main records and their copies in the saves.

use super::{Cx, Notice, Out, People, int, list, num, pilot, text};
use crate::bundles::Msg;
use crate::ranks;
use lo_core::pyjson;
use lo_core::pyrandom::Random;
use lo_core::pytime;
use lo_core::settings::Settings;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

const MAX_MEMBERS: usize = 50;
/// After leaving a clan: no other one; between two changes of a clan's name or tag.
pub const COOLDOWN_SEC: f64 = 48.0 * 3600.0;
/// The weekly limit from the treasury to a member: the first week, more each week, at most.
const PAYOUT: (i64, i64, i64) = (5_000_000, 10_000_000, 250_000_000);
/// Company hierarchy points per hour with and without a built Clan Battle Station.
const COMPANY_POINTS: (i64, i64) = (10, -1);
/// The newest deleted clans that are remembered.
const DELETED_MAX: usize = 2000;
/// Credits from these are taxed, and an ore sale (`sellOre_*`).
const TAXED: [&str; 6] = [
    "bonus_abschussAlien",
    "bonus_abschussPlayer",
    "quest_won",
    "galaxy_gate_done",
    "collect_bonusbox",
    "sell_ore",
];

pub fn stamp(t: f64) -> String {
    local(t, "%Y-%m-%d %H:%M:%S")
}

fn local(t: f64, format: &str) -> String {
    pytime::localtime(t.floor() as i64)
        .map_or_else(String::new, |tm| tm.at.format(format).to_string())
}

/// The ISO week the payouts are counted by.
pub fn week(t: f64) -> String {
    local(t, "%G-%V")
}

fn day(t: f64) -> String {
    local(t, "%Y-%m-%d")
}

/// The name a pilot is kept by (`clan.name`).
pub fn pilot_key(p: &Profile) -> String {
    text(&p.d["pilot"], "userName").trim().to_lowercase()
}

/// A pilot's numbers in the member list (`live`).
pub fn live(p: &Profile) -> Value {
    let pl = &p.d["pilot"];
    let or_one = |v: &Value, k: &str| v.get(k).map_or(1, num);
    let sum = |k: &str| -> i64 {
        let c = p.d.get("counters").and_then(|c| c.get(k));
        c.and_then(Value::as_object)
            .into_iter()
            .flat_map(Map::values)
            .map(num)
            .sum()
    };
    json!({
        "name": text(pl, "userName"), "uid": p.user_id().unwrap_or(0), "company": int(pl, "factionId"), "ep": int(pl, "ep"),
        "honor": int(pl, "honourPoints"), "level": or_one(pl, "level"), "rank_no": or_one(pl, "dailyRank").max(1),
        "points": ranks::user_score(p), "map": or_one(&p.d["position"], "mapId"), "ship": sum("player"), "alien": sum("npc"),
    })
}

/// A pilot on the server as the clans see them.
#[derive(Clone, Debug)]
pub struct Person {
    pub key: String,
    pub clan: i64,
    pub live: Value,
}

pub fn person(p: &Profile) -> Person {
    Person {
        key: pilot_key(p),
        clan: pilot(p, "clanId"),
        live: live(p),
    }
}

/// `is_war_over`.
fn war_over(d: &Value, now: f64) -> bool {
    let end = d.get("end_time").and_then(Value::as_f64).unwrap_or(0.0);
    int(d, "type") == 3 && end > 0.0 && now >= end
}

/// What can still be paid to a member this week (`payout_limit`).
pub fn payout_limit(u: &Value, now: f64) -> i64 {
    let joined = chrono::NaiveDateTime::parse_from_str(text(u, "joined"), "%Y-%m-%d %H:%M:%S").ok();
    let start = joined.map_or(now, pytime::timestamp);
    let weeks = (((now - start) / (7.0 * 86400.0)).floor() as i64).max(0);
    let paid = u.get("payment_week").map_or(0, |w| int(w, &week(now)));
    let (first, more, cap) = PAYOUT;
    (cap.min(first + more * weeks) - paid).max(0)
}

/// The tax income of today (`income_today`).
pub fn income_today(k: &Value, now: f64) -> i64 {
    if text(k, "income_day") == day(now) {
        int(k, "income")
    } else {
        0
    }
}

pub fn is_member(k: &Value, who: &str) -> bool {
    k["members"].get(who).is_some()
}

/// The main records (`clan.CLANS`).
#[derive(Default)]
pub struct Book {
    pub(super) clans: Vec<Value>,
    /// Deleted clans (id, key), so that a member's old copy does not come back.
    deleted: Vec<(i64, String)>,
    /// How far OpenOrbit's bot name register was applied; kept as it is.
    bot_name_log: i64,
    /// `clans.json`, on a multiplayer server.
    file: Option<PathBuf>,
    unsaved: bool,
    pub(super) rng: Random,
}

impl Book {
    /// `configure`: the multiplayer server's records, from the file and to it.
    pub fn open(file: PathBuf) -> Book {
        let d: Value = std::fs::read_to_string(&file)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let entries = |k: &str| d.get(k).and_then(Value::as_object).into_iter().flatten();
        Book {
            clans: entries("clans")
                .map(|(_, k)| k.clone())
                .filter(|k| k.get("members").is_some_and(Value::is_object))
                .collect(),
            deleted: entries("deleted")
                .filter_map(|(i, a)| Some((i.parse().ok()?, a.as_str()?.to_string())))
                .collect(),
            bot_name_log: int(&d, "bot_name_log"),
            file: Some(file),
            ..Book::default()
        }
    }

    /// Without a file yet, this one from now on; the clans already known stay.
    pub fn keep_in(&mut self, file: PathBuf) {
        if self.file.is_some() {
            return;
        }
        let mut kept = Book::open(file);
        for k in std::mem::take(&mut self.clans) {
            kept.clans.retain(|c| int(c, "id") != int(&k, "id"));
            kept.clans.push(k);
        }
        kept.deleted.append(&mut self.deleted);
        *self = kept;
    }

    /// Draws with this one: the same ids for the same seed.
    pub fn seeded(rng: Random) -> Book {
        Book {
            rng,
            ..Book::default()
        }
    }

    /// These clans instead of its own.
    pub fn restore(&mut self, clans: Vec<Value>) {
        self.clans = clans;
    }

    pub fn all(&self) -> &[Value] {
        &self.clans
    }

    /// The clan this pilot is a member of, whatever their save says.
    pub fn clan_with(&self, member: &str) -> Option<&Value> {
        self.clans.iter().find(|k| is_member(k, member))
    }

    /// `add_income`: a member's tax goes to the treasury.
    pub fn collect(&mut self, id: i64, member: &str, credits: i64, now: f64) {
        let today = day(now);
        let Some(k) = self.get_mut(id) else { return };
        k["treasury"] = json!(int(k, "treasury") + credits);
        if text(k, "income_day") != today {
            k["income"] = json!(0);
            k["income_day"] = json!(today);
        }
        k["income"] = json!(int(k, "income") + credits);
        if let Some(u) = k["members"].get_mut(member) {
            u["contrib_period"] = json!(int(u, "contrib_period") + credits);
        }
    }

    pub(crate) fn save(&mut self) {
        let old = self.deleted.len().saturating_sub(DELETED_MAX);
        self.deleted.drain(..old);
        self.unsaved = self.file.is_some();
    }

    /// `flush`: what has to be written now, if something changed: the file and its text.
    pub fn take_unsaved(&mut self) -> Option<(PathBuf, String)> {
        if !std::mem::take(&mut self.unsaved) {
            return None;
        }
        let by_id = |rows: Vec<(i64, Value)>| -> Map<String, Value> {
            rows.into_iter().map(|(i, v)| (i.to_string(), v)).collect()
        };
        let clans = self.clans.iter().map(|k| (int(k, "id"), k.clone()));
        let deleted = self.deleted.iter().map(|(i, a)| (*i, json!(a)));
        let d = json!({"clans": by_id(clans.collect()), "deleted": by_id(deleted.collect()), "bot_name_log": self.bot_name_log});
        Some((self.file.clone()?, pyjson::dumps_with(&d, false, None)))
    }

    /// The file could not be written: tried again at the next round.
    pub fn retry(&mut self) {
        self.unsaved = true;
    }

    pub fn has_member(&self, id: i64, member: &str) -> bool {
        self.get(id)
            .is_some_and(|k| k["members"].get(member).is_some())
    }

    pub fn member_by_id(&self, id: i64, uid: i64) -> Option<String> {
        super::requests::member_by_id(self.get(id)?, uid)
    }

    pub fn ids(&self) -> Vec<i64> {
        self.clans.iter().map(|k| int(k, "id")).collect()
    }

    pub fn get(&self, id: i64) -> Option<&Value> {
        self.clans.iter().find(|k| int(k, "id") == id)
    }

    pub fn get_mut(&mut self, id: i64) -> Option<&mut Value> {
        self.clans.iter_mut().find(|k| int(k, "id") == id)
    }

    pub(super) fn new_id(&mut self) -> i64 {
        loop {
            let id = self.rng.randint(100_000, 999_999);
            if self.get(id).is_none() && !self.deleted.iter().any(|d| d.0 == id) {
                return id;
            }
        }
    }

    pub(super) fn number(&mut self) -> i64 {
        self.rng.randint(1, i64::from(i32::MAX))
    }

    pub(super) fn new_key(&mut self) -> String {
        format!("{:016x}", self.rng.getrandbits(64))
    }

    /// The pilot's clan (`clan_of`).
    pub fn of(&self, p: &Profile) -> Option<&Value> {
        self.of_person(pilot(p, "clanId"), &pilot_key(p))
    }

    /// `right`: the pilot's right in the clan; the leader has them all.
    pub fn right(&self, p: &Profile, right: &str) -> bool {
        let me = pilot_key(p);
        let Some(k) = self.of(p) else { return false };
        if text(k, "leader") == me {
            return true;
        }
        let rank = int(&k["members"][&me], "rank");
        let mine = list(k, "ranks").iter().find(|r| int(r, "id") == rank);
        mine.is_some_and(|r| list(r, "rights").iter().any(|x| x == right))
    }

    fn of_person(&self, clan: i64, key: &str) -> Option<&Value> {
        self.get(clan).filter(|k| is_member(k, key))
    }

    /// `clan_relation`: clan `b` from clan `a`'s point of view: 1 alliance, 2 non-aggression, 3 war, 0 none.
    pub fn relation(&self, a: i64, b: i64, now: f64) -> i64 {
        if a == 0 || b == 0 || a == b {
            return 0;
        }
        self.relations(a, now)
            .into_iter()
            .find(|(c, _)| *c == b)
            .map_or(0, |(_, t)| t)
    }

    /// The clans this one has a treaty or a war with.
    pub fn relations(&self, clan: i64, now: f64) -> Vec<(i64, i64)> {
        self.get(clan)
            .map_or(&[][..], |k| list(k, "diplomacy"))
            .iter()
            .filter(|d| !war_over(d, now))
            .map(|d| (int(d, "clan"), int(d, "type")))
            .collect()
    }

    /// `is_member_name`: another pilot, maybe offline, is in a clan under this name.
    pub fn is_member_name(&self, name: &str, own: &str) -> bool {
        let (name, own) = (name.trim().to_lowercase(), own.trim().to_lowercase());
        name != own && self.clans.iter().any(|k| is_member(k, &name))
    }

    /// `is_full`; `clan_unlimited` lifts the limit.
    pub(super) fn is_full(k: &Value, settings: &Settings) -> bool {
        Self::nearly_full(k, settings, 0)
    }

    /// `margin`: that many places before the limit.
    pub fn nearly_full(k: &Value, settings: &Settings, margin: usize) -> bool {
        let n = k["members"].as_object().map_or(0, Map::len);
        !settings.switch("clan_unlimited") && n >= MAX_MEMBERS - margin
    }

    /// The clan's tax from earned credits (`gain`, `tax`) -> what goes to the treasury.
    pub fn tax(&mut self, p: &mut Profile, credits: i64, reason: &str) -> i64 {
        let earned = TAXED.contains(&reason) || reason.starts_with("sellOre_");
        let id = pilot(p, "clanId");
        if credits <= 0 || id == 0 || !earned || self.of(p).is_none() {
            return 0;
        }
        let today = day(pytime::now());
        let Some(k) = self.get_mut(id) else { return 0 };
        let tax = credits.saturating_mul(int(k, "tax")) / 100;
        if tax <= 0 {
            return 0;
        }
        k["treasury"] = json!(int(k, "treasury") + tax);
        if text(k, "income_day") != today {
            k["income"] = json!(0);
            k["income_day"] = json!(today);
        }
        k["income"] = json!(int(k, "income") + tax);
        if let Some(c) = p.d.get_mut("clan").filter(|c| int(c, "id") == id) {
            c["treasury"] = k["treasury"].clone();
            c["income"] = k["income"].clone();
        }
        tax
    }

    /// `_copy`: the copy in the save, the clan's id and tag -> whether the id or the tag changed.
    fn copy(k: Option<&Value>, p: &mut Profile) -> bool {
        let tag = |v: &Value| (int(v, "clanId"), text(v, "clanTag").to_string());
        let old = tag(&p.d["pilot"]);
        p.d["clan"] = k.cloned().unwrap_or(Value::Null);
        p.d["pilot"]["clanId"] = json!(k.map_or(0, |k| int(k, "id")));
        p.d["pilot"]["clanTag"] = json!(k.map_or("", |k| text(k, "tag")));
        p.mark_dirty();
        old != tag(&p.d["pilot"])
    }

    /// `bind`: at login the save's copy is merged with the main record.
    pub fn bind(&mut self, p: &mut Profile, now: f64, log: &dyn Fn(&str)) {
        let me = pilot_key(p);
        let mut id = None;
        if p.d.get("clan").is_some_and(lo_core::settings::truthy) {
            if p.d["clan"].get("members").is_none() {
                self.upgrade(p, &me, now);
            }
            let s = p.d["clan"].clone();
            let (cid, key) = (int(&s, "id"), text(&s, "key"));
            let main = self.clans.iter().position(|c| text(c, "key") == key);
            if let Some(i) = main {
                let mid = self.clans[i]["id"].clone();
                id = Some(num(&mid));
                // the main record is older when there was no file
                if int(&s, "version") > int(&self.clans[i], "version") {
                    self.clans[i] = s;
                    self.clans[i]["id"] = mid;
                }
            } else if !self.deleted.iter().any(|d| d.1 == key) {
                let mut k = s;
                if self.get(cid).is_some() {
                    // another clan with the same id: saves from the same seed
                    let new = self.new_id();
                    log(&format!(
                        "   clan id conflict: [{}] {} {cid} -> {new}",
                        text(&k, "tag"),
                        text(&k, "name")
                    ));
                    k["id"] = json!(new);
                }
                id = Some(int(&k, "id"));
                self.clans.push(k);
            }
            id = id.filter(|i| self.get(*i).is_some_and(|k| is_member(k, &me)));
        } else {
            // an application accepted while offline
            let k = self.clans.iter().find(|k| is_member(k, &me));
            id = k.map(|k| int(k, "id"));
        }
        let mut pay = 0;
        if let Some(k) = id.and_then(|i| self.get_mut(i)) {
            let u = &mut k["members"][&me];
            merge(u, &live(p));
            if let Some(u) = u.as_object_mut() {
                pay = u.shift_remove("pending").as_ref().map_or(0, num);
            }
        }
        let k = id.and_then(|i| self.get(i));
        Self::copy(k, p);
        if let Some(k) = k {
            if pay > 0 {
                pay_out(p, pay, text(k, "name"));
            }
            self.save();
        }
        self.refund_fee(p);
    }

    /// The record of a one-pilot clan from an older version becomes one with members (`_move`).
    fn upgrade(&mut self, p: &mut Profile, me: &str, now: f64) {
        let (company, uid) = (pilot(p, "factionId"), p.user_id().unwrap_or(0));
        let name = p.d["pilot"]["userName"].clone();
        let key = self.new_key();
        let Some(k) = p.d["clan"].as_object_mut() else {
            return;
        };
        let fields = json!({
            "tag": "", "name": "", "description": "", "founded": stamp(now), "purchase": 0, "recruit_info": 0, "tax": 0, "treasury": 0,
            "treasury_log": [], "ts": "", "company": company, "clan_news": [], "messages": [], "ranks": [], "order": 1,
        });
        for (f, v) in fields.as_object().into_iter().flatten() {
            k.entry(f.clone()).or_insert_with(|| v.clone());
        }
        let rank = k.shift_remove("my_rank").unwrap_or(json!(0));
        let founded = k["founded"].clone();
        let member = json!({"name": name, "uid": uid, "rank": rank, "joined": founded});
        let more = json!({
            "members": {me: member}, "leader": me, "key": key, "version": 1, "applications": [], "rejected": [], "diplomacy": [],
            "diplomacy_requests": [], "income": 0,
        });
        k.extend(more.as_object().cloned().unwrap_or_default());
    }

    /// Application fees stay while the clan has not answered and when it accepted; otherwise they come back (`refund_fee`).
    pub fn refund_fee(&self, p: &mut Profile) {
        let me = pilot_key(p);
        let fees = p.d.get("clan_application_fees").cloned();
        let mut back = 0;
        for (id, n) in fees
            .as_ref()
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let c = id.parse().ok().and_then(|i| self.get(i));
            if c.is_some_and(|c| list(c, "applications").iter().any(|b| b["name"] == *me)) {
                continue;
            }
            if let Some(f) = p.d["clan_application_fees"].as_object_mut() {
                f.shift_remove(id);
            }
            p.mark_dirty();
            if !c.is_some_and(|c| is_member(c, &me)) {
                back += num(n);
            }
        }
        if back > 0 {
            ranks::gain_currency(p, "credits", back, Some("clan_hl_clan_bewerbung"), "");
        }
    }

    /// The connected members' numbers go into the records (`players`).
    pub fn refresh(&mut self, cx: &Cx) {
        for x in &cx.people.players {
            if self.of_person(x.clan, &x.key).is_some()
                && let Some(k) = self.get_mut(x.clan)
            {
                merge(&mut k["members"][&x.key], &x.live);
            }
        }
        // a bot has no save: the records alone say where it is a member
        let bots = cx.people.bots.iter().map(|x| (x.key.as_str(), &x.live));
        let bots: HashMap<&str, &Value> = bots.collect();
        let members = self.clans.iter_mut();
        let members = members.filter_map(|k| k["members"].as_object_mut());
        for (a, u) in members.flatten() {
            if let Some(live) = bots.get(a.as_str()) {
                merge(u, live);
            }
        }
    }

    /// `changed`: the record's version increases and the asking pilot's copy follows; the other members get a notice.
    pub fn changed(&mut self, id: i64, push: bool, p: &mut Profile, out: &mut Out) {
        let me = pilot_key(p);
        let own = p.d.get("clan").map_or(0, |c| int(c, "id")) == id;
        if let Some(k) = self.get_mut(id) {
            k["version"] = json!(int(k, "version") + 1);
        }
        let k = self.get(id);
        if own || k.is_some_and(|k| is_member(k, &me)) {
            out.moved |= Self::copy(k.filter(|k| is_member(k, &me)), p);
        }
        let members = k.and_then(|k| k["members"].as_object());
        for a in members
            .into_iter()
            .flat_map(Map::keys)
            .filter(|a| **a != me)
        {
            out.notices
                .push((a.clone(), Notice::Copy { clan: id, push }));
        }
        self.save();
    }

    /// Removes the clan and everything the others had with it.
    pub(super) fn remove(&mut self, id: i64, p: &mut Profile, out: &mut Out) {
        let Some(i) = self.clans.iter().position(|k| int(k, "id") == id) else {
            return;
        };
        let k = self.clans.remove(i);
        self.deleted.push((id, text(&k, "key").to_string()));
        for c in &mut self.clans {
            if let Some(d) = c["diplomacy"].as_array_mut() {
                d.retain(|d| int(d, "clan") != id);
            }
            if let Some(r) = c["diplomacy_requests"].as_array_mut() {
                r.retain(|r| int(r, "from_clan") != id && int(r, "to") != id);
            }
        }
        out.moved |= Self::copy(None, p);
        self.save();
    }

    /// Wars that ran out of time are removed from both clans -> the changed clans (`clear_wars`).
    pub(super) fn clear_wars(&mut self, now: f64) -> Vec<i64> {
        let mut out = Vec::new();
        for k in &mut self.clans {
            let Some(d) = k["diplomacy"].as_array_mut() else {
                continue;
            };
            let n = d.len();
            d.retain(|d| !war_over(d, now));
            if d.len() != n {
                out.push(int(k, "id"));
            }
        }
        out
    }

    /// A pilot's name changed: membership, leadership and applications follow (`name_changed`) -> the members to tell.
    pub fn renamed(&mut self, old: &str, name: &str, p: &mut Profile) -> Out {
        let (old, new) = (old.trim().to_lowercase(), name.trim().to_lowercase());
        let mut out = Out::default();
        if old == new {
            return out;
        }
        let mut mine = Vec::new();
        for k in &mut self.clans {
            if let Some(mut u) = k["members"]
                .as_object_mut()
                .and_then(|m| m.shift_remove(&old))
            {
                u["name"] = json!(name);
                k["members"][&new] = u;
                if text(k, "leader") == old {
                    k["leader"] = json!(new);
                }
            }
            for b in k["applications"].as_array_mut().into_iter().flatten() {
                if b["name"] == *old {
                    b["name"] = json!(new);
                    b["first_name"] = json!(name);
                }
            }
            for r in k["rejected"].as_array_mut().into_iter().flatten() {
                if *r == *old {
                    *r = json!(new);
                }
            }
            if is_member(k, &new) {
                mine.push(int(k, "id"));
            }
        }
        for id in mine {
            self.changed(id, false, p, &mut out);
        }
        self.save();
        out
    }

    /// The clans by score, the members' user points together (`ranking`).
    pub fn ranking(&self, people: &People) -> Vec<(i64, i64)> {
        let online: HashMap<&str, i64> = people
            .iter()
            .map(|x| (x.key.as_str(), int(&x.live, "points")))
            .collect();
        self.ordered(|k| {
            k["members"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(a, u)| {
                    let here = online.get(a.as_str());
                    here.copied().unwrap_or_else(|| int(u, "points"))
                })
                .sum()
        })
    }

    /// The clans by their connected members' points of the last days (Hall of Fame).
    pub fn ranking_by(&self, points: &HashMap<String, i64>) -> Vec<(i64, i64)> {
        self.ordered(|k| {
            k["members"]
                .as_object()
                .into_iter()
                .flat_map(Map::keys)
                .filter_map(|a| points.get(a))
                .sum()
        })
    }

    fn ordered(&self, score: impl Fn(&Value) -> i64) -> Vec<(i64, i64)> {
        let mut out: Vec<_> = self
            .clans
            .iter()
            .map(|k| (int(k, "id"), score(k)))
            .collect();
        out.sort_by_key(|(id, points)| (-points, *id));
        out
    }

    /// The built Clan Battle Stations of a clan: `Name (map)`.
    fn stations(cx: &Cx, clan: i64, p: &Profile) -> Vec<String> {
        if cx.multiplayer {
            return cx.built.get(&clan).cloned().unwrap_or_default();
        }
        if pilot(p, "clanId") != clan {
            return Vec::new();
        }
        let all = p.d.get("cbs").and_then(|c| c.get("asteroids"));
        let mut rows: Vec<_> = all
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .collect();
        rows.sort_by_key(|(id, _)| *id);
        rows.into_iter()
            .filter(|(_, a)| text(a, "state") == "built" && text(a, "owner") != "rival")
            .map(|(id, _)| {
                let found = id.parse().ok().and_then(|i| cx.cbs.asteroid(i));
                let (name, map) = found.unwrap_or((id.as_str(), 0));
                format!("{name} ({})", cx.links.name(map))
            })
            .collect()
    }

    /// `company_points`: for each full hour since the last time, more with a built station, fewer without.
    fn company_points(k: &mut Value, stations: bool, now: f64) -> i64 {
        let last = k.get("company_time").and_then(Value::as_f64).unwrap_or(now);
        let hours = ((now - last) / 3600.0).floor() as i64;
        k["company_time"] = json!(last);
        if hours > 0 {
            let each = if stations {
                COMPANY_POINTS.0
            } else {
                COMPANY_POINTS.1
            };
            k["company_points"] = json!((int(k, "company_points") + hours * each).max(0));
            k["company_time"] = json!(last + hours as f64 * 3600.0);
        }
        int(k, "company_points")
    }

    /// `hierarchy`: the companies' clan ranking, the first 9 of each and the pilot's own.
    pub(super) fn hierarchy(&mut self, cx: &Cx, p: &Profile) -> Msg {
        let row = |id: i64, rank: usize, name: &str, leader: &str, stations: &str, points: i64| {
            json!({"_": "CompanyHierarchyRankingModule", "clanId": id, "rank": rank, "clanName": name, "leaderName": leader,
                   "cbsNamesAndLocations": stations, "rankingPoints": points})
        };
        let mine = self.of(p).map(|k| int(k, "id"));
        let mut own = row(-1, 0, "", "", "", 0);
        let mut order = Vec::new();
        for k in &mut self.clans {
            let stations = Self::stations(cx, int(k, "id"), p);
            let points = Self::company_points(k, !stations.is_empty(), cx.now);
            order.push((-points, int(k, "id"), stations.join(", ")));
        }
        order.sort();
        let mut lists: [Vec<Value>; 3] = Default::default();
        for (points, id, stations) in order {
            let Some(k) = self.get(id) else { continue };
            let leader = &k["members"][text(k, "leader")];
            // open to all companies: the leader's
            let company = Some(int(k, "company")).filter(|c| *c != 0);
            let company = company.unwrap_or_else(|| int(leader, "company"));
            let Some(rows) = usize::try_from(company - 1)
                .ok()
                .and_then(|i| lists.get_mut(i))
            else {
                continue;
            };
            let r = row(
                id,
                rows.len() + 1,
                text(k, "name"),
                text(leader, "name"),
                &stations,
                -points,
            );
            if mine == Some(id) {
                own = r.clone();
            }
            rows.push(r);
        }
        lists.iter_mut().for_each(|l| l.truncate(9));
        let [mmo, eic, vru] = lists;
        (
            "CompanyHierarchyInitializationCommand".into(),
            json!({"mmoRanking": mmo, "eicRanking": eic, "vruRanking": vru, "ownRanking": own,
                   "ownFaction": {"_": "FactionModule", "faction": pilot(p, "factionId")}}),
        )
    }

    /// `company`: the pilot's company, over the pilots on the server and the clans' offline members.
    pub(super) fn company(&self, cx: &Cx, p: &Profile) -> Value {
        let (me, own) = (pilot_key(p), live(p));
        let mut seen: HashSet<&str> = HashSet::from([me.as_str()]);
        let mut all: Vec<&Value> = vec![&own];
        for x in cx.people.iter() {
            if seen.insert(&x.key) {
                all.push(&x.live);
            }
        }
        for k in &self.clans {
            for (a, u) in k["members"].as_object().into_iter().flatten() {
                if seen.insert(a) {
                    all.push(u);
                }
            }
        }
        all.retain(|u| int(u, "company") == pilot(p, "factionId"));
        let sum = |k: &str| all.iter().map(|u| int(u, k)).sum::<i64>();
        json!({"_": "CompanyDateInfoCommand", "members": all.len(), "ships": sum("ship"), "EP": sum("ep"), "aliens": sum("alien"),
               "hounr": sum("honor"), "ranking": sum("points")})
    }

    /// What a clan change means for this pilot, applied by their own session -> the messages, and whether the chat rooms change.
    pub fn notice(&mut self, cx: &Cx, p: &mut Profile, n: &Notice) -> (Vec<Msg>, bool) {
        self.refresh(cx);
        let mut msgs = Vec::new();
        let moved = match n {
            Notice::Copy { clan, push } => {
                let me = pilot_key(p);
                let k = self.get(*clan).filter(|k| is_member(k, &me));
                if k.is_none() && p.d.get("clan").map_or(0, |c| int(c, "id")) != *clan {
                    return (msgs, false);
                }
                let moved = Self::copy(k, p);
                if moved {
                    msgs.push(self.tag_cmd(p));
                }
                if *push && k.is_some() {
                    msgs.push(self.window(cx, p));
                }
                moved
            }
            Notice::Out => {
                let me = pilot_key(p);
                let moved = Self::copy(self.clans.iter().find(|k| is_member(k, &me)), p);
                msgs.extend([self.window(cx, p), self.tag_cmd(p)]);
                moved
            }
            Notice::Joined => {
                self.refund_fee(p);
                if self.of(p).is_some() {
                    let info = self.all_info(cx, p);
                    msgs.push((
                        "JoinClanCommand".into(),
                        json!({"clanAllInfoCommand": info}),
                    ));
                    msgs.push(self.tag_cmd(p));
                }
                false
            }
            Notice::Declined => {
                self.refund_fee(p);
                msgs.push(self.window(cx, p));
                msgs.extend(cx.shop.money_msgs(cx.items, p));
                false
            }
            Notice::Pay { credits, clan } => {
                pay_out(p, *credits, clan);
                msgs.extend(cx.shop.money_msgs(cx.items, p));
                false
            }
        };
        (msgs, moved)
    }
}

/// A payout from the treasury reaches the member.
pub(super) fn pay_out(p: &mut Profile, credits: i64, clan: &str) {
    ranks::gain_currency(p, "credits", credits, Some("clan_hl_auszahlungen"), clan);
}

/// Python's `dict.update`.
pub(super) fn merge(a: &mut Value, b: &Value) {
    if let (Some(a), Some(b)) = (a.as_object_mut(), b.as_object()) {
        for (k, v) in b {
            a.insert(k.clone(), v.clone());
        }
    }
}
