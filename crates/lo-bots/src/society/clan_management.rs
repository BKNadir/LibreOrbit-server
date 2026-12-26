//! A bot clan led like a real one (`bot/clan_management.py`): ranks and roles, description, news, tax, budget, payouts, money requests, removals and
//! the change of leader, all with the clan window's requests.

use super::Channel;
use super::clans::{ALLIANCE, Office, TRUCE, WAR, mean_level, members, size, whole};
use crate::catalog::Currency;
use crate::crowd::Crowd;
use crate::gear::list;
use crate::personality::Emotion;
use crate::{number, round_to};
use lo_core::pytime;
use lo_game::clan::{self, Book, MAX_TAX, PAYOUT_FEE, thousands};
use lo_save::truthy;
use serde_json::{Value, json};
use std::collections::HashSet;

const DAY: f64 = 86400.0;
/// The rights of each step of the ladder, from the co-leader to the recruit.
const TIERS: [&[&str]; 5] = [
    &[
        "hiremember",
        "firemember",
        "editranks",
        "news",
        "roundmail",
        "tax",
        "payout",
        "diplo_start",
        "diplo_end",
        "diplo_war",
        "battle_station_build",
        "battle_station_replace_module",
        "battle_station_deflector",
    ],
    &[
        "hiremember",
        "firemember",
        "news",
        "roundmail",
        "diplo_start",
        "battle_station_build",
        "battle_station_replace_module",
        "battle_station_deflector",
    ],
    &[
        "hiremember",
        "news",
        "battle_station_replace_module",
        "battle_station_deflector",
    ],
    &["battle_station_replace_module"],
    &[],
];
const CO_LEADER: i64 = 0;
const OFFICER: i64 = 1;
const VETERAN: i64 = 2;
const MEMBER: i64 = 3;
const RECRUIT: i64 = 4;
const MAX_RANKS: usize = 10;

/// A member asks for money at most this often.
const ASK_SEC: f64 = DAY;
const ASK_MIN: i64 = 10_000;
/// The most of the treasury for one request.
const ASK_SHARE: f64 = 0.25;
const ANSWER_SEC: (f64, f64) = (60.0, 900.0);

/// The clan's own notes.
fn desk(k: &mut Value) -> &mut Value {
    if !k["management"].is_object() {
        k["management"] = json!({});
    }
    &mut k["management"]
}

pub(super) fn is_due(o: &mut Office, id: i64, job: &str, every: f64, now: f64) -> bool {
    let mut due = false;
    o.edit(id, |k| {
        let y = desk(k);
        due = now - number(&y[job]) >= every;
        if due {
            y[job] = json!(now);
        }
    });
    due
}

pub(super) fn seniority_days(u: &Value, now: f64) -> f64 {
    let joined = u["joined"].as_str().unwrap_or_default();
    let joined = chrono::NaiveDateTime::parse_from_str(joined, "%Y-%m-%d %H:%M:%S");
    joined.map_or(0.0, |t| (now - pytime::timestamp(t)) / DAY)
}

fn at_war(k: &Value) -> bool {
    list(&k["diplomacy"])
        .iter()
        .any(|d| whole(&d["type"]) == WAR)
}

/// The ranks of the ladder: id, step.
fn tiers(k: &mut Value) -> Vec<(i64, i64)> {
    let y = desk(k);
    // four steps before the co-leader
    let old = truthy(&y["rank_tier"]) && y.get("rank_version").map_or(1, whole) < 2;
    if old {
        for v in y["rank_tier"]
            .as_object_mut()
            .into_iter()
            .flat_map(|m| m.values_mut())
        {
            *v = json!(whole(v) + 1);
        }
    }
    y["rank_version"] = json!(2);
    let all = y["rank_tier"].as_object().into_iter().flatten();
    let all: Vec<(i64, i64)> = all
        .filter_map(|(i, v)| Some((i.parse().ok()?, whole(v))))
        .collect();
    let ranks = list(&k["ranks"]);
    let there = |i: i64| ranks.iter().any(|r| whole(&r["id"]) == i);
    all.into_iter().filter(|t| there(t.0)).collect()
}

/// The rank of this step, or the closest one below, then above.
fn tier_rank(k: &mut Value, tier: i64) -> i64 {
    let all = tiers(k);
    let order = (tier..5).chain((0..tier).rev());
    let of = |t: i64| all.iter().find(|x| x.1 == t).map(|x| x.0);
    order.filter_map(of).next().unwrap_or(0)
}

/// The rank with the fewest rights, the last one among equals.
fn lowest_rank(k: &Value) -> i64 {
    let all = list(&k["ranks"]).iter().rev();
    let low = all.min_by_key(|r| list(&r["rights"]).len());
    low.map_or(0, |r| whole(&r["id"]))
}

impl Crowd {
    fn rank_names(&mut self, i: usize, k: &Value) -> Vec<String> {
        const USUAL: [&str; 4] = ["Officer", "Veteran", "Member", "Recruit"];
        let b = &mut self.bots[i];
        let own = b
            .raw_phrase("clan_ranks")
            .unwrap_or_else(|| USUAL.join("|"));
        let own = own.split('|').map(str::trim).filter(|a| !a.is_empty());
        let mut four: Vec<String> = own.take(4).map(str::to_string).collect();
        four.extend(USUAL[four.len()..].iter().map(ToString::to_string));
        let first = b.raw_phrase("clan_rank_coleader");
        let first = first.unwrap_or_else(|| "Co-Leader".to_string());
        let ranks = list(&k["ranks"]).iter();
        let mut taken: Vec<String> = ranks
            .map(|r| r["name"].as_str().unwrap_or_default().to_lowercase())
            .collect();
        let mut out = Vec::new();
        for n in std::iter::once(first).chain(four) {
            let (mut m, mut i) = (n.clone(), 2);
            while taken.contains(&m.to_lowercase()) {
                m = format!("{n} {i}");
                i += 1;
            }
            let m: String = m.chars().take(30).collect();
            taken.push(m.to_lowercase());
            out.push(m);
        }
        out
    }

    /// The ladder of five ranks: what is missing is made, the rights put back.
    fn set_up_ranks(&mut self, i: usize, id: i64, o: &mut Office) {
        let mut ladder = Vec::new();
        o.edit(id, |k| ladder = tiers(k));
        let names = self.rank_names(i, o.clan(id));
        let mut made = Vec::new();
        let have: HashSet<i64> = ladder.iter().map(|t| t.1).collect();
        for (t, name) in (0..).zip(&names) {
            let ids = |k: &Value| -> Vec<i64> {
                list(&k["ranks"]).iter().map(|r| whole(&r["id"])).collect()
            };
            let before = ids(o.clan(id));
            if have.contains(&t) || before.len() >= MAX_RANKS {
                continue;
            }
            if self.clan_does(i, o, "ClanNewRankRequest", &json!({"newRank": name}))
                && let Some(new) = ids(o.clan(id)).iter().find(|r| !before.contains(r))
            {
                ladder.push((*new, t));
                made.push(name.clone());
            }
        }
        let saved: serde_json::Map<String, Value> = ladder
            .iter()
            .map(|(r, t)| (r.to_string(), json!(t)))
            .collect();
        o.edit(id, |k| desk(k)["rank_tier"] = saved.into());
        ladder.sort_by_key(|t| t.1);
        let k = o.clan(id);
        let rank = |r: i64| list(&k["ranks"]).iter().find(|x| whole(&x["id"]) == r);
        let mut layout = Vec::new();
        for (r, t) in &ladder {
            let Some(own) = rank(*r) else { continue };
            let rights = TIERS[(*t).clamp(0, 4) as usize];
            let has = list(&own["rights"]);
            let has: HashSet<&str> = has.iter().filter_map(Value::as_str).collect();
            if has != rights.iter().copied().collect() {
                layout.push(json!({"rankId": r, "rankName": own["name"], "rights": rights}));
            }
        }
        if !layout.is_empty() {
            self.clan_ask(i, o, "EditClanRanksRequest", &json!({"ranks": layout}));
        }
        // the window lists them from the top
        let place = |r: &Value| ladder.iter().position(|t| t.0 == whole(&r["id"]));
        let now: Vec<usize> = list(&o.clan(id)["ranks"])
            .iter()
            .filter_map(place)
            .collect();
        if !now.is_sorted() {
            o.edit(id, |k| {
                if let Some(all) = k["ranks"].as_array_mut() {
                    all.sort_by_key(|r| place(r).unwrap_or(usize::MAX));
                }
            });
            self.clan_changed(i, id, o);
        }
        if !made.is_empty() {
            self.bots[i].event("clan_rank", json!({"name": made.join(", ")}));
        }
    }

    fn give_rank(&mut self, i: usize, o: &mut Office, uid: i64, rank: i64) -> bool {
        let f = json!({"rankId": rank, "memberId": uid});
        self.clan_does(i, o, "EditClanMemberRequest", &f)
    }

    /// Members without a rank get this one.
    fn newcomers(&mut self, i: usize, id: i64, rank: i64, o: &mut Office) {
        let k = o.clan(id);
        let has = |u: &Value| {
            let own = whole(&u["rank"]);
            list(&k["ranks"]).iter().any(|r| whole(&r["id"]) == own)
        };
        let new = members(k).filter(|(a, u)| k["leader"] != a.as_str() && !has(u));
        let new: Vec<i64> = new.map(|(_, u)| whole(&u["uid"])).collect();
        for uid in new.into_iter().filter(|_| rank != 0) {
            self.give_rank(i, o, uid, rank);
        }
    }

    /// Who is what: trust, time in the clan, level and tax; three changes at a time.
    fn assign_members(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        let mut ladder = Vec::new();
        let mut recruit = 0;
        o.edit(id, |k| {
            ladder = tiers(k);
            recruit = tier_rank(k, RECRUIT);
        });
        if ladder.is_empty() {
            return;
        }
        self.newcomers(i, id, recruit, o);
        let k = o.clan(id);
        let mean = mean_level(k);
        let mut all = Vec::new();
        for (a, u) in members(k).filter(|(a, _)| k["leader"] != a.as_str()) {
            let days = seniority_days(u, now);
            let known = self.bots[i]
                .memory
                .relation(u["name"].as_str().unwrap_or(a), now);
            let level = u.get("level").map_or(1.0, number);
            let ahead = ((level - mean) / 6.0).clamp(-1.0, 1.0);
            let paid = if truthy(&u["contrib_period"]) {
                0.1
            } else {
                0.0
            };
            let p = 0.45 * (days / 14.0).min(1.0) + 0.35 * known + 0.2 * ahead + paid;
            all.push((p, days, known, level, whole(&u["uid"]), whole(&u["rank"])));
        }
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        let officers = (all.len() / 8).max(1);
        let second = all.len() >= 5;
        let mut moves = 0;
        for (n, (p, days, known, level, uid, own)) in all.into_iter().enumerate() {
            let tier = if second && n == 0 && days >= 7.0 && known >= 0.3 {
                CO_LEADER
            } else if n < officers + usize::from(second) && days >= 2.0 && known >= 0.1 {
                OFFICER
            } else if days >= 5.0 && p >= 0.35 || days >= 2.0 && level >= mean + 3.0 {
                VETERAN
            } else if days >= 1.0 {
                MEMBER
            } else {
                RECRUIT
            };
            let mut rank = 0;
            o.edit(id, |k| rank = tier_rank(k, tier));
            if rank != 0 && own != rank && self.give_rank(i, o, uid, rank) {
                moves += 1;
                if moves >= 3 {
                    break;
                }
            }
        }
    }

    /// What the clan is about; written again when that changes, and now and then.
    fn write_description(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        let k = o.clan(id).clone();
        let b = &mut self.bots[i];
        let pvp = b.trait_of("aggression") > 0.6 || at_war(&k);
        let built = o.stations(id);
        let full = Book::nearly_full(&k, o.cx.settings, 2);
        let about = json!([pvp, !built.is_empty(), full]);
        let notes = &k["management"];
        if notes["description_signature"] == about
            && now - number(&notes["description_time"]) < b.r.uniform(4.0, 9.0) * DAY
        {
            return;
        }
        let of = |f: &str| k[f].as_str().unwrap_or_default();
        let focus = if pvp { "pvp" } else { "pve" };
        let focus = format!("clan_description_focus_{focus}");
        let mut parts = vec![b.phrase(&focus, &[("clan", of("name")), ("tag", of("tag"))])];
        if let Some(s) = built.first() {
            parts.push(b.phrase("clan_description_focus_cbs", &[("station", s)]));
        }
        if b.r.random() < 0.8 {
            parts.push(b.phrase("clan_description_rules", &[]));
        }
        let level = ((mean_level(&k) * 0.6) as i64).max(1).to_string();
        parts.push(if full {
            b.phrase("clan_description_full", &[])
        } else {
            b.phrase("clan_description_recruiting", &[("level", &level)])
        });
        let parts: Vec<String> = parts
            .into_iter()
            .flatten()
            .filter(|p| !p.is_empty())
            .collect();
        let text: String = parts.join("\n").chars().take(2000).collect();
        let f = json!({"desc": text});
        if text.is_empty() || !self.clan_does(i, o, "ChangeClanDescriptionRequest", &f) {
            return;
        }
        o.edit(id, |k| {
            let y = desk(k);
            y["description_signature"] = about;
            y["description_time"] = json!(now);
        });
        self.bots[i].event_at("clan_description", now, json!({}));
    }

    /// A piece of clan news -> was it written?
    pub(super) fn announce(
        &mut self,
        i: usize,
        o: &mut Office,
        state: &str,
        fields: &[(&str, &str)],
    ) -> bool {
        let text = self.bots[i].phrase(state, fields);
        text.filter(|t| !t.is_empty())
            .is_some_and(|t| self.clan_does(i, o, "ClanAddNewsRequest", &json!({"newsMessage": t})))
    }

    pub(super) fn mail_all(
        &mut self,
        i: usize,
        o: &mut Office,
        state: &str,
        fields: &[(&str, &str)],
    ) {
        let b = &mut self.bots[i];
        let subject = b.phrase(&format!("{state}_subject"), fields);
        let text = b.phrase(state, fields);
        let both = subject
            .zip(text)
            .filter(|(s, t)| !s.is_empty() && !t.is_empty());
        if let Some((subject, text)) = both {
            let subject: String = subject.chars().take(50).collect();
            let f = json!({"subject": subject, "msgText": text});
            self.clan_does(i, o, "ClanSendAllMessageRequest", &f);
        }
    }

    /// New wars and treaties, and the end of a war.
    fn announce_events(&mut self, i: usize, id: i64, o: &mut Office) {
        let k = o.clan(id).clone();
        let notes = &k["management"];
        let seen = notes["diplo_seen"].as_object().cloned().unwrap_or_default();
        let first = seen.is_empty() && notes.get("diplo_first").is_none();
        let own = |d: &Value| d["name"].as_str().unwrap_or("?").to_string();
        let mut current = serde_json::Map::new();
        for d in list(&k["diplomacy"]) {
            let name = o
                .name(whole(&d["clan"]))
                .map_or_else(|| own(d), str::to_string);
            let key = whole(&d["id"]).to_string();
            let kind = whole(&d["type"]);
            let state = match kind {
                ALLIANCE => "clan_announce_alliance",
                TRUCE => "clan_announce_non_aggression",
                _ => "clan_announce_war",
            };
            let fields = [("clan", &*name)];
            if !first
                && !seen.contains_key(&key)
                && self.announce(i, o, state, &fields)
                && kind == WAR
                && clan::right(o.clan(id), &self.bots[i].key(), "roundmail")
            {
                self.mail_all(i, o, "clan_mail_war", &fields);
            }
            current.insert(key, json!({"type": kind, "name": name}));
        }
        for (key, d) in &seen {
            if !current.contains_key(key) && whole(&d["type"]) == WAR {
                self.announce(i, o, "clan_announce_peace", &[("clan", &own(d))]);
            }
        }
        o.edit(id, |k| {
            let y = desk(k);
            y["diplo_first"] = json!(true);
            y["diplo_seen"] = current.into();
        });
    }

    /// The shares of the treasury; what is left is the reserve.
    fn set_budget(&mut self, i: usize, id: i64, o: &mut Office) {
        let b = &self.bots[i];
        let war = at_war(o.clan(id));
        let combat = match () {
            () if war => 0.25,
            () if b.trait_of("aggression") > 0.6 => 0.12,
            () => 0.04,
        };
        let payment = 0.06 + 0.2 * b.trait_of("sociability") * (1.0 - 0.6 * b.trait_of("ambition"));
        let first = if o.stations(id).is_empty() { 0.55 } else { 0.3 };
        let cbs = if self.builds_stations() {
            first * (0.7 + 0.6 * b.trait_of("ambition"))
        } else {
            0.0
        };
        let sum = cbs + payment + combat;
        let share = |v: f64| round_to(if sum > 0.9 { v * 0.9 / sum } else { v }, 3);
        let budget = json!({"cbs": share(cbs), "payment": share(payment), "combat": share(combat)});
        o.edit(id, |k| k["budget"] = budget);
    }

    fn set_tax(&mut self, i: usize, id: i64, o: &mut Office) {
        let k = o.clan(id);
        let mut tax = 1 + (3.0 * self.bots[i].trait_of("ambition")).round_ties_even() as i64;
        if self.builds_stations() && o.station_need(id) > whole(&k["treasury"]) {
            tax += 1;
        }
        if whole(&k["treasury"]) > 50_000_000 {
            tax -= 2;
        }
        let tax = tax.clamp(0, MAX_TAX);
        if whole(&k["tax"]) != tax {
            self.clan_ask(i, o, "ChangeClanTaxRequest", &json!({"tax": tax}));
        }
    }

    /// Once a week to those who paid the most tax.
    fn pay_out(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        let k = o.clan(id);
        let share = number(&k["budget"]["payment"]);
        let pool = (whole(&k["treasury"]) as f64 * share) as i64;
        let paid = members(k).map(|(a, u)| (whole(&u["contrib_period"]), a.clone()));
        let mut paid: Vec<(i64, String)> = paid.filter(|p| p.0 != 0).collect();
        paid.sort_by_key(|p| -p.0);
        paid.truncate(3);
        let sum: i64 = paid.iter().map(|p| p.0).sum();
        let mut names = Vec::new();
        for (n, a) in paid.into_iter().filter(|_| pool >= 100_000) {
            let u = &o.clan(id)["members"][&a];
            let name = u["name"].as_str().unwrap_or(&a).to_string();
            let due = (pool * n) as f64 / sum as f64;
            let amount = (due as i64).min(clan::payout_limit(u, now));
            let f =
                json!({"amount": amount, "payoutUserId": u["uid"], "reason": "top contributor"});
            if amount >= 10_000 && self.clan_does(i, o, "PayoutClanRequest", &f) {
                names.push(name);
            }
        }
        o.edit(id, |k| {
            for u in k["members"]
                .as_object_mut()
                .into_iter()
                .flat_map(|m| m.values_mut())
            {
                let idle = !truthy(&u["contrib_period"]);
                u["no_contribution"] = json!(if idle {
                    whole(&u["no_contribution"]) + 1
                } else {
                    0
                });
                u["contrib_period"] = json!(0);
            }
        });
        if !names.is_empty() {
            self.announce(
                i,
                o,
                "clan_announce_payout",
                &[("names", &names.join(", "))],
            );
            self.bots[i].event_at("clan_payout", now, json!({"names": names}));
        }
    }

    /// Short of credits for what it saves for, a member asks the clan.
    pub(super) fn ask_money(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        let b = &mut self.bots[i];
        let (me, k) = (b.key(), o.clan(id));
        if k["leader"] == me.as_str() || now - number(&b.k["clan_ask_t"]) < ASK_SEC {
            return;
        }
        let chance = 0.08 * (0.5 + b.trait_of("sociability")) * (1.3 - b.trait_of("frugality"));
        if seniority_days(&k["members"][&me], now) < 1.0 || b.r.random() > chance {
            return;
        }
        let goal = b.choose_purchase().goal;
        let Some(goal) = goal.filter(|g| g.currency == Currency::Credits) else {
            return;
        };
        let need = (goal.price - b.credits() as f64) as i64;
        if need < ASK_MIN || need as f64 > whole(&k["treasury"]) as f64 * ASK_SHARE {
            return;
        }
        b.k["clan_ask_t"] = json!(now);
        let item = goal
            .loot
            .rsplit('_')
            .next()
            .unwrap_or_default()
            .to_uppercase();
        let at = now + b.r.uniform(ANSWER_SEC.0, ANSWER_SEC.1);
        let ask =
            json!({"name": b.name(), "amount": need, "item": item, "t": now, "answer_at": at});
        let text = b.phrase(
            "clan_money_ask",
            &[("amount", &thousands(need)), ("item", &item)],
        );
        o.edit(id, |k| {
            let all = list(&desk(k)["money"]).iter();
            let not_me = |x: &&Value| x["name"].as_str().is_none_or(|n| n.to_lowercase() != me);
            let mut all: Vec<Value> = all.filter(not_me).cloned().collect();
            all.drain(..all.len().saturating_sub(9));
            all.push(ask);
            desk(k)["money"] = all.into();
        });
        self.speak(i, Channel::Clan, text, now);
        let e = json!({"amount": need, "item": item});
        self.bots[i].event_at("clan_money_ask", now, e);
    }

    /// Whoever may pay answers the requests, some time later.
    fn answer_money(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        if !clan::right(o.clan(id), &self.bots[i].key(), "payout") {
            return;
        }
        for ask in list(&o.clan(id)["management"]["money"]).to_vec() {
            if now < number(&ask["answer_at"]) {
                continue;
            }
            o.edit(id, |k| {
                if let Some(all) = desk(k)["money"].as_array_mut()
                    && let Some(at) = all.iter().position(|x| *x == ask)
                {
                    all.remove(at);
                }
            });
            if now - number(&ask["t"]) > 2.0 * DAY {
                continue;
            }
            let k = o.clan(id);
            let who = ask["name"].as_str().unwrap_or_default().to_lowercase();
            let named = |u: &Value| u["name"].as_str().is_some_and(|n| n.to_lowercase() == who);
            let Some((a, u)) = members(k).find(|(a, u)| **a == who || named(u)) else {
                continue;
            };
            let name = u["name"].as_str().unwrap_or(a).to_string();
            let amount = whole(&ask["amount"]);
            let gross = (amount as f64 / (1.0 - PAYOUT_FEE as f64 / 100.0)) as i64 + 1;
            let b = &mut self.bots[i];
            let known = b.memory.relation(&name, now);
            let pays = truthy(&u["contrib_period"]);
            let trusted = known > -0.1 && (pays || seniority_days(u, now) >= 3.0 || known >= 0.3);
            let p = 0.35 + 0.4 * b.trait_of("helpfulness") + 0.3 * known
                - 0.3 * b.trait_of("frugality")
                + if pays { 0.15 } else { 0.0 };
            let reason = format!("request: {}", ask["item"].as_str().unwrap_or_default());
            let f = json!({"amount": gross, "payoutUserId": u["uid"], "reason": reason});
            let ok = trusted
                && gross as f64 <= whole(&k["treasury"]) as f64 * ASK_SHARE * 1.2
                && gross <= clan::payout_limit(u, now)
                && b.r.random() < p
                && self.clan_does(i, o, "PayoutClanRequest", &f);
            let state = if ok {
                "clan_money_yes"
            } else {
                "clan_money_no"
            };
            let fields = [("name", &*name), ("amount", &*thousands(amount))];
            let text = self.bots[i].phrase(state, &fields);
            self.speak(i, Channel::Clan, text, now);
            let event = if ok {
                "clan_money_paid"
            } else {
                "clan_money_refused"
            };
            let b = &mut self.bots[i];
            b.event_at(event, now, json!({"name": name, "amount": amount}));
            if ok {
                b.memory.event(&name, "i_helped", now, 1.0);
            }
        }
    }

    /// Somebody the leader cannot stand, or a bot that has not contributed for weeks.
    fn remove_member(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        let k = o.clan(id);
        let unwanted = members(k)
            .filter(|(a, _)| k["leader"] != a.as_str())
            .find(|(a, u)| {
                let known = self.bots[i]
                    .memory
                    .relation(u["name"].as_str().unwrap_or(a), now);
                let idle = whole(&u["no_contribution"]) >= 3 && self.find(a).is_some();
                known <= -0.45 || idle && seniority_days(u, now) > 21.0
            });
        let Some((a, u)) = unwanted else { return };
        let (a, name, uid) = (a.clone(), u["name"].clone(), u["uid"].clone());
        if self.bots[i].r.random() > 0.5
            || !self.clan_does(
                i,
                o,
                "DeleteClanMemberRequest",
                &json!({"removeUserID": uid}),
            )
        {
            return;
        }
        if let Some(x) = self.find(&a) {
            self.bots[x].k["clan"] = Value::Null;
        }
        self.bots[i].event_at("kicked_from_clan", now, json!({"name": name}));
    }

    /// A leader who lost interest leaves the clan to the most trusted officer.
    fn hand_over(&mut self, i: usize, id: i64, now: f64, o: &mut Office) -> bool {
        let b = &mut self.bots[i];
        let tired = 0.5 + b.mood.get(Emotion::Fatigue);
        let chance = 0.02 * (1.2 - b.trait_of("ambition")) * tired;
        if size(o.clan(id)) < 3 || b.r.random() > chance {
            return false;
        }
        let mut ladder = Vec::new();
        o.edit(id, |k| ladder = tiers(k));
        let k = o.clan(id);
        let others = members(k).filter(|(a, _)| k["leader"] != a.as_str());
        let worth = |(a, u): (&String, &Value)| {
            let officer = ladder
                .iter()
                .any(|t| t.1 <= OFFICER && t.0 == whole(&u["rank"]));
            let name = u["name"].as_str().unwrap_or(a).to_string();
            let known = b.memory.relation(&name, now);
            (
                officer,
                known,
                seniority_days(u, now),
                a.clone(),
                whole(&u["uid"]),
                name,
            )
        };
        let next = others.map(worth).max_by(|x, y| {
            let by = x.0.cmp(&y.0).then(x.1.total_cmp(&y.1));
            by.then(x.2.total_cmp(&y.2)).then(x.3.cmp(&y.3))
        });
        let Some((.., uid, name)) = next else {
            return false;
        };
        let done = self.clan_does(
            i,
            o,
            "ChangeClanLeaderRequest",
            &json!({"newLeaderId": uid}),
        );
        if done {
            self.bots[i].event_at("resigned_leadership", now, json!({"name": name}));
        }
        done
    }

    /// Alone for a week, it ends the clan.
    fn disband(&mut self, i: usize, id: i64, now: f64, o: &mut Office) -> bool {
        let k = o.clan(id);
        let me = &k["members"][self.bots[i].key()];
        let (alone, days, name) = (size(k) <= 1, seniority_days(me, now), k["name"].clone());
        if !alone || days < 7.0 || self.bots[i].r.random() > 0.1 {
            return false;
        }
        if !self.clan_does(i, o, "DeleteClanRequest", &json!({})) {
            return false;
        }
        if let Some(y) = &mut o.yard {
            y.clean_up(o.book, o.cx);
        }
        let b = &mut self.bots[i];
        b.k["clan"] = Value::Null;
        b.event_at("disbanded_clan", now, json!({"clan": name}));
        true
    }

    /// A logo no other clan has.
    fn pick_logo(&mut self, i: usize, id: i64, o: &mut Office) {
        if truthy(&o.clan(id)["logo"]) {
            return;
        }
        let used: HashSet<&str> = o
            .book
            .all()
            .iter()
            .filter_map(|c| c["logo"].as_str())
            .collect();
        let free = self.logos.iter().filter(|l| !used.contains(l.as_str()));
        let free: Vec<String> = free.cloned().collect();
        if !free.is_empty() {
            let logo = self.r.choice(&free).clone();
            o.edit(id, |k| k["logo"] = json!(logo));
            self.clan_changed(i, id, o);
        }
    }

    /// Each job at its own pace: the leader does them all, the others what their rank allows.
    pub(super) fn manage_clan(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        let me = self.bots[i].key();
        let leader = o.clan(id)["leader"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let leads = leader == me;
        let may = |o: &Office, right: &str| clan::right(o.clan(id), &me, right);
        let ranks = may(o, "editranks");
        if !leads && self.find(&leader).is_none() {
            // a player's clan stays the player's: newcomers get its lowest rank
            if ranks && is_due(o, id, "newcomers", 600.0, now) {
                self.newcomers(i, id, lowest_rank(o.clan(id)), o);
            }
            return self.answer_money(i, id, now, o);
        }
        if ranks {
            if is_due(o, id, "rank", 600.0, now) {
                self.set_up_ranks(i, id, o);
                let mut recruit = 0;
                o.edit(id, |k| recruit = tier_rank(k, RECRUIT));
                self.newcomers(i, id, recruit, o);
            }
            if is_due(o, id, "rol", 3.0 * 3600.0, now) {
                self.assign_members(i, id, now, o);
            }
        }
        if !leads {
            self.answer_money(i, id, now, o);
            if !may(o, "news") {
                return;
            }
        }
        if leads {
            self.pick_logo(i, id, o);
            if is_due(o, id, "description", 3600.0, now) {
                self.write_description(i, id, now, o);
            }
            if is_due(o, id, "budget", 6.0 * 3600.0, now) || !truthy(&o.clan(id)["budget"]) {
                self.set_budget(i, id, o);
            }
            if is_due(o, id, "tax", 6.0 * 3600.0, now) {
                self.set_tax(i, id, o);
            }
            let since = |o: &Office| seniority_days(&o.clan(id)["members"][&me], now);
            if is_due(o, id, "payment", 7.0 * DAY, now) && since(o) >= 6.0 {
                self.pay_out(i, id, now, o);
            }
            if is_due(o, id, "kick", 12.0 * 3600.0, now) {
                self.remove_member(i, id, now, o);
            }
            self.answer_money(i, id, now, o);
            if is_due(o, id, "handover", 12.0 * 3600.0, now)
                && (self.hand_over(i, id, now, o) || self.disband(i, id, now, o))
            {
                return;
            }
        }
        self.stations_round(i, id, now, o);
        if is_due(o, id, "announcement", 900.0, now) {
            self.announce_events(i, id, o);
        }
        let every = 5.0 * DAY * self.bots[i].r.uniform(0.8, 1.4);
        if is_due(o, id, "target", every, now) {
            let budget = &o.clan(id)["budget"];
            let (cbs, combat) = (number(&budget["cbs"]), number(&budget["combat"]));
            let station = self.builds_stations() && cbs >= combat.max(0.3);
            let state = if station && o.stations(id).is_empty() {
                "clan_announce_target_cbs"
            } else if combat >= 0.2 {
                "clan_announce_target_pvp"
            } else {
                "clan_announce_target_farm"
            };
            self.announce(i, o, state, &[]);
        }
    }
}
