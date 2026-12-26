//! The clan window's requests (`clan.Clan`).

use super::book::{
    COOLDOWN_SEC, income_today, is_member, merge, pay_out, payout_limit, stamp, week,
};
use super::{Book, Cx, Notice, Out, int, is_handled, list, live, pilot, pilot_key, text, texts};
use crate::bundles::Msg;
use crate::inventory;
use lo_save::Profile;
use serde_json::{Value, json};

pub const FOUNDING_COST: i64 = 300_000;
const COMPANY_CHANGE_COST: i64 = 5000;
/// Not returned on acceptance, refunded otherwise.
pub const APPLICATION_FEE: i64 = 1500;
pub const MAX_TAX: i64 = 5;
/// The share of a payout that is lost, in percent.
pub const PAYOUT_FEE: i64 = 10;
/// A war declaration: credits from the treasury, wars at once, days.
pub const WAR_COST: i64 = 500_000;
const MAX_WARS: usize = 20;
const WAR_DAYS: f64 = 10.0;
const RIGHTS: [&str; 13] = [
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
    "battle_station_replace_module",
    "battle_station_deflector",
    "battle_station_build",
];

/// The X-1 map of a company.
fn home(company: i64) -> Option<i64> {
    match company {
        1 => Some(1),
        2 => Some(5),
        3 => Some(9),
        _ => None,
    }
}

/// The right a diplomacy type needs (`DIPLO_RIGHTS`).
fn diplo_right(kind: i64) -> Option<&'static str> {
    match kind {
        0 => Some("diplo_end"),
        1 | 2 => Some("diplo_start"),
        3 => Some("diplo_war"),
        _ => None,
    }
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn res(key: &str) -> String {
    format!(":res:{key}")
}

/// `{:,}`.
pub fn thousands(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

fn cmd(name: &str, data: Value) -> Msg {
    (name.to_string(), data)
}

fn rows<'a>(k: &'a mut Value, field: &str) -> &'a mut Vec<Value> {
    if !k[field].is_array() {
        k[field] = json!([]);
    }
    k[field].as_array_mut().expect("just made")
}

/// The member the client names by id (`member_name`).
pub(super) fn member_by_id(k: &Value, uid: i64) -> Option<String> {
    let m = k["members"].as_object()?;
    m.iter()
        .find(|(_, u)| int(u, "uid") == uid)
        .map(|(a, _)| a.clone())
}

/// `next_id`: the clan's own counter for ranks, news and mail.
fn next_id(k: &mut Value) -> i64 {
    let n = k.get("order").map_or(1, super::num) + 1;
    k["order"] = json!(n);
    n
}

/// `Clan.right`: the leader has all of them.
pub fn right(k: &Value, me: &str, right: &str) -> bool {
    if text(k, "leader") == me {
        return true;
    }
    let rank = int(&k["members"][me], "rank");
    list(k, "ranks")
        .iter()
        .any(|r| int(r, "id") == rank && list(r, "rights").iter().any(|x| x == right))
}

/// The clan mail this pilot sees.
fn mails<'a>(k: &'a Value, me: &str) -> Vec<&'a Value> {
    list(k, "messages")
        .iter()
        .filter(|m| m["recipient"].is_null() || m["recipient"] == *me)
        .filter(|m| !list(m, "deleted_by").iter().any(|x| x == me))
        .collect()
}

fn mail_cmd(m: &Value) -> Value {
    json!({"_": "ClanMessageInfoCommand", "insertDate": m["date"], "subject": m["subject"], "mailText": m["text"], "type": int(m, "type"),
           "sendUserId": m["who"], "textIncName": "", "subjectIncName": "", "sendUserName": m["name"], "messageId": m["id"],
           "textParams": "", "subjectParams": ""})
}

fn nametag(k: &Value) -> Value {
    json!({"_": "ClanNameTagInfoCommand", "tag": k["tag"], "id": k["id"], "name": k["name"]})
}

fn rank_list(k: &Value) -> Vec<Value> {
    list(k, "ranks")
        .iter()
        .map(|r| {
            json!({"_": "ClanRankInfoCommand", "rankId": r["id"], "clanId": k["id"], "rankName": r["name"], "rights": r["rights"]})
        })
        .collect()
}

fn rank_list_cmd(k: &Value) -> Value {
    json!({"_": "ClanRankListCommand", "ranks": rank_list(k)})
}

fn member_cmd(cx: &Cx, u: &Value) -> Value {
    json!({"_": "ClanMemberInfoCommand", "faction": int(u, "company"), "mapName": cx.links.name(u.get("map").map_or(1, super::num)),
           "name": text(u, "name"), "maxPayout": payout_limit(u, cx.now), "insertDate": text(u, "joined"), "ep": int(u, "ep"),
           "userId": int(u, "uid"), "ranksId": int(u, "rank"), "rank": u.get("rank_no").map_or(1, super::num)})
}

fn news_cmd(cx: &Cx, k: &Value, n: &Value) -> Value {
    let kind = text(n, "type");
    let other = n
        .get("clan_name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let clan = other.unwrap_or(text(k, "name"));
    let user = Some(text(n, "name"))
        .filter(|s| !s.is_empty())
        .unwrap_or("?");
    let (kind, context) = match texts::news(kind, cx.lang, user, clan) {
        Some(t) => ("user", t),
        None if matches!(kind, "news" | "user") => ("user", text(n, "text").to_string()),
        None => (kind, text(n, "text").to_string()),
    };
    json!({"_": "ClanNewsInfoCommand", "type": kind, "clanNewsId": n["id"], "userName": n["name"], "clanId": k["id"],
           "context": context, "userId": n["who"], "clanName": clan, "insertDate": n["date"]})
}

fn add_news(
    k: &mut Value,
    kind: &str,
    body: &str,
    who: (&Value, i64),
    other: &str,
    now: f64,
) -> Value {
    let mut n = json!({"id": next_id(k), "type": kind, "name": who.0, "who": who.1, "text": cut(body, 500), "date": stamp(now)});
    if !other.is_empty() {
        n["clan_name"] = json!(other);
    }
    let all = rows(k, "clan_news");
    all.insert(0, n.clone());
    all.truncate(50);
    n
}

fn drop_request(book: &mut Book, r: &Value) {
    for id in [int(r, "from_clan"), int(r, "to")] {
        if let Some(c) = book.get_mut(id) {
            rows(c, "diplomacy_requests").retain(|x| x["id"] != r["id"]);
        }
    }
}

/// The treaty (or war) between two clans; type 0 ends it (`_diplo_set`).
fn set_diplomacy(book: &mut Book, a: i64, b: i64, d: &Value) {
    for (own, other) in [(a, b), (b, a)] {
        let name = book.get(other).map(|o| o["name"].clone());
        let Some(c) = book.get_mut(own) else { continue };
        let all = rows(c, "diplomacy");
        all.retain(|x| int(x, "clan") != other);
        if int(d, "type") != 0 {
            let mut row = json!({"id": d["id"], "clan": other, "name": name, "type": d["type"]});
            merge(
                &mut row,
                &json!({"date": d["date"], "text": d["text"], "from_clan": d["from_clan"]}),
            );
            if let Some(end) = d.get("end_time") {
                row["end_time"] = end.clone();
            }
            all.push(row);
        }
    }
}

fn has_request(k: &Value, from: i64, to: i64) -> bool {
    list(k, "diplomacy_requests")
        .iter()
        .any(|r| int(r, "from_clan") == from && int(r, "to") == to)
}

impl Book {
    /// `valid_tag`: 1-4 letters, digits or `-_.!?*+`, not the chat moderators' tag.
    pub fn valid_tag(tag: &str) -> bool {
        let fine = |c: char| c.is_alphanumeric() || "-_.!?*+".contains(c);
        (1..=4).contains(&tag.chars().count()) && tag.chars().all(fine) && !is_reserved(tag)
    }

    /// Another clan has this name or tag (`taken`) -> the text key.
    pub fn taken(&self, name: &str, tag: &str, skip: i64) -> Option<&'static str> {
        let low = |s: &str| s.trim().to_lowercase();
        self.clans
            .iter()
            .filter(|c| int(c, "id") != skip)
            .find_map(|c| {
                if low(text(c, "name")) == low(name) {
                    Some("clan_errmsg_clanname_exists")
                } else {
                    (low(text(c, "tag")) == low(tag)).then_some("err_clantag_exist")
                }
            })
    }

    fn info(&self, cx: &Cx, k: &Value) -> Value {
        self.info_in(k, &self.ranking(&cx.people))
    }

    fn info_in(&self, k: &Value, order: &[(i64, i64)]) -> Value {
        let at = order.iter().position(|(id, _)| *id == int(k, "id"));
        let lead = &k["members"][text(k, "leader")];
        json!({"_": "ClanInfoCommand", "recruitionInfo": k["recruit_info"], "taxRate": k["tax"], "clanId": k["id"],
               "recruitionStatus": k["purchase"], "clanCredits": k["treasury"], "teamspeakAdd": k["ts"],
               "clanLeaderName": text(lead, "name"), "clanName": k["name"], "clanRank": at.map_or(0, |i| i + 1), "clanIcon": "",
               "clanLeaderId": int(lead, "uid"), "memberCount": k["members"].as_object().map_or(0, serde_json::Map::len),
               "clanTag": k["tag"], "clanDesc": k["description"], "company": k["company"], "insertDate": k["founded"],
               "ranking": at.map_or(0, |i| order[i].1)})
    }

    /// The member list, the leader first.
    fn members(cx: &Cx, k: &Value) -> Vec<Value> {
        let mut all: Vec<_> = k["members"].as_object().into_iter().flatten().collect();
        all.sort_by_key(|(a, u)| (*a != text(k, "leader"), text(u, "joined"), *a));
        all.into_iter().map(|(_, u)| member_cmd(cx, u)).collect()
    }

    fn apply_cmd(&self, cx: &Cx, b: &Value) -> Value {
        let who = text(b, "name");
        let here = cx.people.iter().find(|x| x.key == who).map(|x| &x.live);
        let u = here.or_else(|| self.clans.iter().find_map(|k| k["members"].get(who)));
        let u = u.unwrap_or(&Value::Null);
        json!({"_": "ClanApplyInfoCommand", "userName": b["first_name"], "EP": int(u, "ep"), "applyDesc": b["text"],
               "level": u.get("level").map_or(1, super::num), "clanApplyId": b["id"], "insertDate": b["date"], "company": int(u, "company")})
    }

    fn diplo_req_cmd(&self, r: &Value, own: i64) -> Value {
        let (from, to) = (int(r, "from_clan"), int(r, "to"));
        let other = self.get(if from == own { to } else { from });
        json!({"_": "ClanDiploReqInfoCommand", "desc": r["text"], "fromClanId": from, "insertDate": r["date"], "cdrId": r["id"],
               "clanName": other.map_or("", |o| text(o, "name")), "toClanId": to, "diploType": r["type"]})
    }

    fn diplo_cmd(&self, cx: &Cx, d: &Value) -> Value {
        let name = self
            .get(int(d, "clan"))
            .map_or(text(d, "name"), |o| text(o, "name"));
        let end = d.get("end_time").and_then(Value::as_f64);
        let left = end.map_or(0, |e| (((e - cx.now) / 86400.0).ceil() as i64).max(0));
        json!({"_": "ClanDiploInfoCommand", "clanName": name, "daysLeft": left, "cdiId": d["id"], "diploType": d["type"],
               "fromClanId": d["from_clan"], "insertDate": d["date"], "desc": d["text"]})
    }

    /// The whole clan window (`all_info`).
    pub(super) fn all_info(&self, cx: &Cx, p: &Profile) -> Value {
        let Some(k) = self.of(p) else {
            return Value::Null;
        };
        let (me, id) = (pilot_key(p), int(k, "id"));
        let requests = |field: &str| -> Vec<Value> {
            let mine = list(k, "diplomacy_requests")
                .iter()
                .filter(|r| int(r, field) == id);
            mine.map(|r| self.diplo_req_cmd(r, id)).collect()
        };
        let log = list(k, "treasury_log").iter().take(50).map(|x| {
            let mut row = json!({"_": "ClanTaxLogCommand"});
            merge(&mut row, x);
            row
        });
        json!({
            "_": "ClanAllInfoCommand",
            "clanMemberInfoCommandList": Self::members(cx, k),
            "clanTaxInfoCommand": {"_": "ClanTaxInfoCommand", "income": income_today(k, cx.now), "logList": log.collect::<Vec<_>>()},
            "clanDiploReqInfoCommands": requests("to"),
            "myClanDiploReqInfoCommands": requests("from_clan"),
            "clanApplyInfoListCommand": {"_": "ClanApplyInfoListCommand", "applyClanInfoCommandList": self.applications(cx, k, &me)},
            "clanMessageInfoCommands": mails(k, &me).into_iter().map(mail_cmd).collect::<Vec<_>>(),
            "clanDiploInfoCommands": list(k, "diplomacy").iter().map(|d| self.diplo_cmd(cx, d)).collect::<Vec<_>>(),
            "clanRankInfoCommands": rank_list(k),
            "clanInfoCommand": self.info(cx, k),
            "clanNewsInfoCommands": list(k, "clan_news").iter().map(|n| news_cmd(cx, k, n)).collect::<Vec<_>>(),
            "companyDateInfoCommand": self.company(cx, p),
        })
    }

    /// The applications, for the members who may answer them.
    fn applications(&self, cx: &Cx, k: &Value, me: &str) -> Vec<Value> {
        if !right(k, me, "hiremember") {
            return Vec::new();
        }
        let all = list(k, "applications").iter();
        all.map(|b| self.apply_cmd(cx, b)).collect()
    }

    pub(super) fn tag_cmd(&self, p: &Profile) -> Msg {
        let (tag, id) = (text(&p.d["pilot"], "clanTag"), pilot(p, "clanId"));
        cmd(
            "ClanTagChangedCommand",
            json!({"clanTag": tag, "clanId": id, "userId": p.user_id().unwrap_or(0)}),
        )
    }

    /// The window as it opens: the clan, or without one the applications and refusals (`no_clan`).
    pub(super) fn window(&self, cx: &Cx, p: &Profile) -> Msg {
        if self.of(p).is_some() {
            return cmd(
                "LoginInitClanCommand",
                json!({"clanAllInfoCommand": self.all_info(cx, p)}),
            );
        }
        let me = pilot_key(p);
        let order = self.ranking(&cx.people);
        let applied = self
            .clans
            .iter()
            .filter(|c| list(c, "applications").iter().any(|b| b["name"] == *me));
        let refused = self
            .clans
            .iter()
            .filter(|c| list(c, "rejected").iter().any(|r| *r == *me));
        cmd(
            "LoginInitMyApplyCommand",
            json!({
                "applyClanList": applied.map(|c| self.info_in(c, &order)).collect::<Vec<_>>(),
                "foundCost": FOUNDING_COST,
                "companyDateInfoCommand": self.company(cx, p),
                "rejectApplyClanList": refused.map(|c| c["id"].clone()).collect::<Vec<_>>(),
            }),
        )
    }

    /// After leaving a clan: neither founding nor joining one for a while.
    fn blocked(cx: &Cx, p: &Profile) -> bool {
        let left =
            p.d.get("clan_left_at")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
        cx.settings.switch("clan_cooldown") && cx.now < left + COOLDOWN_SEC
    }

    /// `Clan.handle`.
    pub fn handle(&mut self, cx: &Cx, p: &mut Profile, name: &str, f: &Value) -> Option<Out> {
        if !is_handled(name) {
            return None;
        }
        // a record that went missing comes back from the save's copy, and the other way round
        if p.d.get("clan").is_some_and(|c| !c.is_null()) && self.of(p).is_none() {
            self.bind(p, cx.now, cx.log);
        }
        self.refresh(cx);
        let err = |key: &str| cx.shop.stack_msg(key);
        let own = self.of(p).map(|k| int(k, "id"));
        let one = |n: &str, d: Value| Some(Out::say(vec![cmd(n, d)]));
        let query = text(f, "lookup").trim().to_lowercase();
        let found = |c: &Value| {
            ["tag", "name"]
                .iter()
                .any(|k| text(c, k).to_lowercase().contains(&query))
        };
        match name {
            "CompanyHierarchyRequest" => Some(Out::say(vec![self.hierarchy(cx, p)])),
            "ChangeClanFirmaRequest" => Some(self.switch_company(cx, p, int(f, "firma"))),
            "LoginInitClanRequest" => Some(Out::say(vec![self.window(cx, p)])),
            "ClanFilterSearchRequest" => {
                let faction = int(f, "factionType");
                let order = self.ranking(&cx.people);
                let mut hits: Vec<&Value> = order
                    .iter()
                    .filter_map(|(id, _)| self.get(*id))
                    .filter(|c| query.is_empty() || found(c))
                    .filter(|c| {
                        faction == 0 || matches!(int(c, "company"), x if x == 0 || x == faction)
                    })
                    .collect();
                if f.get("desc").is_some_and(lo_core::settings::truthy) {
                    hits.reverse();
                }
                let start = int(f, "start").max(0) as usize;
                let n = Some(int(f, "range")).filter(|n| *n > 0).unwrap_or(20) as usize;
                let page = hits.iter().skip(start).take(n);
                let page: Vec<_> = page.map(|c| self.info_in(c, &order)).collect();
                one(
                    "ClanFilterSearchInfoCommand",
                    json!({"list": page, "count": hits.len()}),
                )
            }
            "ClanSearchNameTagRequest" => {
                let hits = self.clans.iter().filter(|c| !query.is_empty() && found(c));
                let hits: Vec<_> = hits.take(50).map(nametag).collect();
                one(
                    "ClanSearchNameTagCommand",
                    json!({"lookup": text(f, "lookup"), "infoCommandList": hits}),
                )
            }
            "ClanListRequest" => {
                let order = self.ranking(&cx.people);
                let others = order.iter().filter(|(id, _)| Some(*id) != own);
                let others: Vec<_> = others
                    .filter_map(|(id, _)| self.get(*id))
                    .map(nametag)
                    .collect();
                one(
                    "ClanListCommand",
                    json!({"type": int(f, "type"), "infoCommandList": others}),
                )
            }
            "ShowClanInfoRequest" => {
                let c = self.get(int(f, "clanId"));
                let e = err(if c.is_some() {
                    "empty"
                } else {
                    "err_clan_noClanID"
                });
                let info = c.map(|c| self.info(cx, c));
                one(
                    "ShowClanInfoCommand",
                    json!({"success": c.is_some(), "errorMsg": e, "clanInfoCommand": info}),
                )
            }
            "FoundClanRequest" => Some(self.found(cx, p, f)),
            "ApplyClanRequest" => Some(self.apply(cx, p, f, false)),
            "DeleteClanApplyRequest" => Some(self.withdraw(cx, p, int(f, "applyId"))),
            "ClanApplyInfoListRequest" => {
                let k = own.and_then(|id| self.get(id));
                let all = k.map_or_else(Vec::new, |k| self.applications(cx, k, &pilot_key(p)));
                one(
                    "ClanApplyInfoListCommand",
                    json!({"applyClanInfoCommandList": all}),
                )
            }
            // the stations' part of the window: `cbs.py` without a station
            "ClanBattleStationInfoRequest" => one(
                "ClanBattleStationInfoCommand",
                json!({"battleStationOverviewInfoCommands": [], "stationOwnedLongestTime": "0", "maxStationAtOnce": 0,
                       "destroyedStations": 0, "stations": 0, "allStations": 0}),
            ),
            "BattleStationHistoryListRequest" => one(
                "BattleStationHistoryListCommand",
                json!({"commandList": [], "startIndex": int(f, "startIndex"), "total": 0}),
            ),
            _ => match own {
                Some(id) => Some(self.member_request(cx, p, id, name, f)),
                None => Some(Out::say(Self::no_clan_reply(cx, name, int(f, "applyId")))),
            },
        }
    }

    /// A member's request without a clan: the client's "you are not in a clan" text, or nothing.
    fn no_clan_reply(cx: &Cx, name: &str, apply: i64) -> Vec<Msg> {
        let e = cx.shop.stack_msg("err_clan_user_not_in_clan");
        (cx.log)(&format!("   clan request while clanless: {name}"));
        let (command, mut data) = match name {
            "LeaveClanRequest" => ("LeaveClanCommand", json!({})),
            "DeleteClanRequest" => ("DeleteClanCommand", json!({})),
            "DelClanRequest" => ("DelClanCommand", json!({})),
            "ApplyAcceptRequest" => (
                "ApplyAcceptCommand",
                json!({"command": null, "applyId": apply}),
            ),
            "ApplyDeclineRequest" => ("ApplyDeclineCommand", json!({"applyId": apply})),
            _ => return Vec::new(),
        };
        merge(&mut data, &json!({"errorMsg": e, "success": false}));
        vec![cmd(command, data)]
    }

    /// Why a clan may not have this name and tag, beyond the ones already taken.
    fn name_problem(cx: &Cx, name: &str, tag: &str, changed: bool) -> Option<Value> {
        if tag.is_empty() || name.is_empty() {
            let what = res(if name.is_empty() {
                "clan_name"
            } else {
                "clan_tag"
            });
            return Some(
                cx.shop
                    .stack_msg_args("clan_errmsg_required", &[("_NAME_", &what)]),
            );
        }
        let hidden = |c: char| c.is_control() || (c.is_whitespace() && c != ' ');
        let key = if !Self::valid_tag(tag) {
            "clan_errmsg_clantag_not_allowed"
        } else if name.chars().count() > 50 {
            "clan_errmsg_to_long"
        } else if changed
            && (crate::name_banned(name) || crate::name_banned(tag) || name.chars().any(hidden))
        {
            "clan_name_not_allowed"
        } else {
            return None;
        };
        Some(cx.shop.stack_msg(key))
    }

    fn found(&mut self, cx: &Cx, p: &mut Profile, f: &Value) -> Out {
        let (tag, name) = (text(f, "clanTag").trim(), text(f, "clanName").trim());
        let desc = text(f, "clanDescription");
        let err = |key: &str| cx.shop.stack_msg(key);
        let long = |s: &str, n: usize| s.chars().count() > n;
        let problem = if self.of(p).is_some() {
            Some(err("err_user_in_clan"))
        } else if Self::blocked(cx, p) {
            Some(err("clan_user_2dayblock"))
        } else if !tag.is_empty() && !name.is_empty() && long(name, 50) {
            Some(err("clan_errmsg_to_long"))
        } else if !tag.is_empty() && !name.is_empty() && long(desc, 2000) {
            Some(err("clan_errmsg_desc_to_long"))
        } else {
            Self::name_problem(cx, name, tag, true)
                .or_else(|| self.taken(name, tag, 0).map(|k| cx.shop.stack_res(k, &[])))
        };
        let reply = |ok: bool, id: i64, e: Value| {
            cmd(
                "FoundClanCommand",
                json!({"success": ok, "clanId": id, "errorMsg": e}),
            )
        };
        if let Some(e) = problem {
            return Out::say(vec![reply(false, 0, e)]);
        }
        let cost = [("currency_credits".to_string(), FOUNDING_COST)];
        if inventory::spend(cx.items, p, &cost, "nav_sub1_clan_found_long", "").is_none() {
            return Out::say(vec![reply(
                false,
                0,
                err("clan_errmsg_user_not_enough_money"),
            )]);
        }
        let me = pilot_key(p);
        let (id, key) = (self.new_id(), self.new_key());
        let mut member = live(p);
        merge(&mut member, &json!({"rank": 0, "joined": stamp(cx.now)}));
        let mut k = json!({
            "id": id, "tag": tag, "name": name, "description": desc, "founded": stamp(cx.now), "purchase": 0, "recruit_info": 0, "tax": 0,
            "treasury": 0, "treasury_log": [], "ts": "", "company": pilot(p, "factionId"), "clan_news": [], "messages": [], "ranks": [],
            "order": 1, "leader": me, "key": key, "version": 0, "members": {&me: member}, "applications": [], "rejected": [],
            "diplomacy": [], "diplomacy_requests": [], "income": 0,
        });
        // the pilot's applications to other clans are dropped
        for c in &mut self.clans {
            rows(c, "applications").retain(|b| b["name"] != *me);
        }
        add_news(
            &mut k,
            "found",
            name,
            (&p.d["pilot"]["userName"], p.user_id().unwrap_or(0)),
            "",
            cx.now,
        );
        self.clans.push(k);
        let mut out = Out::default();
        self.changed(id, false, p, &mut out);
        (cx.log)(&format!("   clan founded: [{tag}] {name} ({id})"));
        out.msgs = vec![
            reply(true, id, err("empty")),
            cmd(
                "JoinClanCommand",
                json!({"clanAllInfoCommand": self.all_info(cx, p)}),
            ),
            self.tag_cmd(p),
        ];
        out.msgs.extend(cx.shop.money_msgs(cx.items, p));
        out
    }

    /// `beyond`: even when the clan is full, as the bots do.
    pub fn apply(&mut self, cx: &Cx, p: &mut Profile, f: &Value, beyond: bool) -> Out {
        let (me, id) = (pilot_key(p), int(f, "clanId"));
        let reply = |ok: bool, key: &str, aid: i64| {
            let credits = if ok { APPLICATION_FEE } else { 0 };
            cmd(
                "ApplyClanCommand",
                json!({"applyId": aid, "credits": credits, "errorMsg": cx.shop.stack_msg(key), "clanId": id, "success": ok}),
            )
        };
        let c = self.get(id);
        let company = c.map_or(0, |c| int(c, "company"));
        let problem = if self.of(p).is_some() {
            Some("err_user_in_clan")
        } else if Self::blocked(cx, p) {
            Some("clan_user_2dayblock")
        } else if c.is_none() {
            Some("err_select_clan")
        } else if c.is_some_and(|c| list(c, "applications").iter().any(|b| b["name"] == *me)) {
            Some("err_clan_apply")
        } else if company != 0 && company != pilot(p, "factionId") {
            Some("err_clan_other_fractionID")
        } else if !beyond && c.is_some_and(|c| Self::is_full(c, cx.settings)) {
            Some("err_clan_full")
        } else {
            None
        };
        if let Some(key) = problem {
            return Out::say(vec![reply(false, key, 0)]);
        }
        let cost = [("currency_credits".to_string(), APPLICATION_FEE)];
        if inventory::spend(cx.items, p, &cost, "clan_hl_clan_bewerbung", "").is_none() {
            return Out::say(vec![reply(false, "clan_errmsg_user_not_enough_money", 0)]);
        }
        if !p
            .d
            .get("clan_application_fees")
            .is_some_and(Value::is_object)
        {
            p.d["clan_application_fees"] = json!({});
        }
        p.d["clan_application_fees"][id.to_string()] = json!(APPLICATION_FEE);
        p.mark_dirty();
        let aid = self.number();
        let first = p.d["pilot"]["userName"].clone();
        let b = json!({"id": aid, "name": me, "first_name": first, "text": cut(text(f, "message"), 1000), "date": stamp(cx.now)});
        if let Some(c) = self.get_mut(id) {
            rows(c, "applications").push(b);
            rows(c, "rejected").retain(|r| *r != *me);
            (cx.log)(&format!(
                "   clan application: {} -> [{}] {}",
                first.as_str().unwrap_or(""),
                text(c, "tag"),
                text(c, "name")
            ));
        }
        let mut out = Out::default();
        self.changed(id, true, p, &mut out);
        out.msgs.push(reply(true, "err_clan_apply_send", aid));
        out.msgs.extend(cx.shop.money_msgs(cx.items, p));
        out
    }

    /// `DeleteClanApplyRequest`: the pilot takes the application back.
    fn withdraw(&mut self, cx: &Cx, p: &mut Profile, aid: i64) -> Out {
        let me = pilot_key(p);
        let mut hit = Vec::new();
        for c in &mut self.clans {
            let all = rows(c, "applications");
            let n = all.len();
            all.retain(|b| b["name"] != *me || int(b, "id") != aid);
            if all.len() != n {
                hit.push(int(c, "id"));
            }
        }
        let mut out = Out::default();
        for id in &hit {
            self.changed(*id, true, p, &mut out);
        }
        self.refund_fee(p);
        let e = cx.shop.stack_msg(if hit.is_empty() {
            "err_clan_apply"
        } else {
            "empty"
        });
        out.msgs.push(cmd(
            "DeleteClanApplyCommand",
            json!({"success": !hit.is_empty(), "applyId": aid, "errorMsg": e}),
        ));
        out.msgs.extend(cx.shop.money_msgs(cx.items, p));
        out
    }

    /// `switch_company`: on an X-1 map, without an open quest, for uridium; half of the honor is lost.
    fn switch_company(&mut self, cx: &Cx, p: &mut Profile, firm: i64) -> Out {
        let old = pilot(p, "factionId");
        let map = int(&p.d["position"], "mapId");
        let quests = p.d.get("quests").and_then(|q| q.get("active"));
        let problem = if home(firm).is_none() || firm == old {
            Some("firmChange_notavailable")
        } else if ![1, 5, 9].contains(&map) {
            Some("err_changing_company_tips")
        } else if quests.is_some_and(lo_core::settings::truthy) {
            Some("err_clan_firmchange_closeQuest")
        } else {
            let cost = [("currency_uridium".to_string(), COMPANY_CHANGE_COST)];
            let paid = inventory::spend(cx.items, p, &cost, "changeFirm", "");
            paid.is_none().then_some("not_enough_uridium")
        };
        let reply = |book: &Book, p: &Profile, key: &str| {
            cmd(
                "ChangeClanFirmaCommand",
                json!({"success": key == "firmChange_done", "firm": pilot(p, "factionId"),
                                                 "companyDateInfoCommand": book.company(cx, p), "errorMsg": cx.shop.stack_msg(key)}),
            )
        };
        if let Some(key) = problem {
            return Out::say(vec![reply(self, p, key)]);
        }
        let honor = pilot(p, "honourPoints");
        let left = if honor > 0 { honor / 2 } else { honor };
        p.d["pilot"]["factionId"] = json!(firm);
        p.d["pilot"]["honourPoints"] = json!(left);
        p.mark_dirty();
        let mut out = Out {
            home: home(firm),
            ..Out::default()
        };
        let me = pilot_key(p);
        if let Some(id) = self.of(p).map(|k| int(k, "id"))
            && let Some(k) = self.get_mut(id)
        {
            k["members"][&me]["company"] = json!(firm);
            // a one-pilot clan changes with its leader
            if int(k, "company") == old && k["members"].as_object().is_some_and(|m| m.len() <= 1) {
                k["company"] = json!(firm);
            }
            self.changed(id, true, p, &mut out);
            if let Some(k) = self.get_mut(id) {
                merge(&mut k["members"][&me], &live(p));
            }
        }
        (cx.log)(&format!(
            "   company changed: {old} -> {firm} (honor {honor} -> {left})"
        ));
        out.msgs.push(reply(self, p, "firmChange_done"));
        out
    }

    fn member_request(&mut self, cx: &Cx, p: &mut Profile, id: i64, name: &str, f: &Value) -> Out {
        let me = pilot_key(p);
        let author = (p.d["pilot"]["userName"].clone(), p.user_id().unwrap_or(0));
        let err = |key: &str| cx.shop.stack_msg(key);
        let mut out = Out::default();
        let Some(k) = self.get_mut(id) else {
            return out;
        };
        let leader = text(k, "leader") == me;
        match name {
            "ChangeClanDescriptionRequest" => {
                let desc = text(f, "desc");
                let ok = leader && desc.chars().count() <= 2000;
                let key = match (leader, ok) {
                    (false, _) => "err_clan_no_access",
                    (_, true) => "success_clan_change_descr",
                    _ => "clan_errmsg_desc_to_long",
                };
                if ok {
                    k["description"] = json!(desc);
                }
                let shown = k["description"].clone();
                if ok {
                    self.changed(id, true, p, &mut out);
                }
                let e = err(key);
                out.msgs.push(cmd(
                    "ChangeClanDescriptionCommand",
                    json!({"success": ok, "errorMsg": e, "desc": shown}),
                ));
            }
            "EditClanInfoRequest" => self.edit_info(cx, p, id, f, &mut out),
            "ChangeClanTaxRequest" => {
                let (tax, may) = (int(f, "tax"), right(k, &me, "tax"));
                let ok = may && (0..=MAX_TAX).contains(&tax);
                let key = match (may, ok) {
                    (false, _) => "err_clan_noRights",
                    (_, true) => "clan_changed_tax",
                    _ => "clan_err_wrong_value",
                };
                if ok {
                    k["tax"] = json!(tax);
                }
                let shown = k["tax"].clone();
                if ok {
                    self.changed(id, true, p, &mut out);
                }
                out.msgs.push(cmd(
                    "ChangeClanTaxCommand",
                    json!({"tax": shown, "success": ok, "errorMsg": err(key)}),
                ));
            }
            "ClanAddNewsRequest" => {
                let body = text(f, "newsMessage").trim();
                let (e, info) = if !right(k, &me, "news") {
                    (err("err_clan_noRights"), None)
                } else if body.is_empty() {
                    let what = res("diplo_hl_bewerbungstext");
                    (
                        cx.shop
                            .stack_msg_args("clan_errmsg_required", &[("_NAME_", &what)]),
                        None,
                    )
                } else {
                    let n = add_news(k, "news", body, (&author.0, author.1), "", cx.now);
                    (err("empty"), Some(news_cmd(cx, k, &n)))
                };
                if info.is_some() {
                    self.changed(id, true, p, &mut out);
                }
                let ok = info.is_some();
                out.msgs.push(cmd(
                    "ClanAddNewsCommand",
                    json!({"errorMsg": e, "success": ok, "clanNewsInfoCommand": info}),
                ));
            }
            "ClanNewsListRequest" => {
                let all: Vec<_> = list(k, "clan_news")
                    .iter()
                    .map(|n| news_cmd(cx, k, n))
                    .collect();
                out.msgs
                    .push(cmd("ClanNewsListCommand", json!({"newsList": all})));
            }
            "ClanMemberListRequest" => out.msgs.push(cmd(
                "ClanMemberListCommand",
                json!({"memberList": Self::members(cx, k)}),
            )),
            "ApplyAcceptRequest" => self.answer(cx, p, id, int(f, "applyId"), true, &mut out),
            "ApplyDeclineRequest" => self.answer(cx, p, id, int(f, "applyId"), false, &mut out),
            "ClanRankListRequest"
            | "ClanNewRankRequest"
            | "ClanDeleteRankRequest"
            | "EditClanRanksRequest"
            | "DeleteMyRankRequest"
            | "EditClanMemberRequest" => self.rank_request(cx, p, id, name, f, &mut out),
            "ChangeClanLeaderRequest" => {
                let uid = int(f, "newLeaderId");
                let a = member_by_id(k, uid);
                let key = match &a {
                    _ if !leader => "err_clan_noRights",
                    None => "err_clan_user_not_in_clan",
                    Some(a) if *a == me => "err_clan_you_are_leader",
                    Some(_) => "success_clan_changeLeader",
                };
                let ok = key == "success_clan_changeLeader";
                if let Some(a) = a.filter(|_| ok) {
                    let who = k["members"][&a]["name"].clone();
                    (cx.log)(&format!("   clan leader: {}", who.as_str().unwrap_or("")));
                    k["leader"] = json!(a);
                    add_news(k, "leader", "", (&who, uid), "", cx.now);
                    self.changed(id, true, p, &mut out);
                }
                let info = self.get(id).map(|k| self.info(cx, k));
                out.msgs.push(cmd(
                    "ChangeClanLeaderCommand",
                    json!({"success": ok, "stack": err(key), "command": info, "newLeaderId": uid}),
                ));
            }
            "DeleteClanMemberRequest" => {
                let uid = int(f, "removeUserID");
                let a = member_by_id(k, uid);
                let key = match &a {
                    _ if !right(k, &me, "firemember") => "err_clan_noRights",
                    None => "err_clan_user_not_in_clan",
                    Some(a) if text(k, "leader") == a => "err_clan_you_are_leader",
                    Some(a) if *a == me => "err_clan_noRights",
                    Some(_) => "clan_remove_member",
                };
                let ok = key == "clan_remove_member";
                if let Some(a) = a.filter(|_| ok) {
                    let u = k["members"]
                        .as_object_mut()
                        .and_then(|m| m.shift_remove(&a));
                    (cx.log)(&format!(
                        "   removed from clan: {}",
                        u.as_ref().map_or("", |u| text(u, "name"))
                    ));
                    self.changed(id, true, p, &mut out);
                    out.notices.push((a, Notice::Out));
                }
                let e = err(key);
                out.msgs.push(cmd(
                    "DeleteClanMemberCommand",
                    json!({"removeUserID": uid, "success": ok, "errorMsg": e}),
                ));
            }
            "ClanMessageListRequest"
            | "ClanSendMessageRequest"
            | "ClanSendAllMessageRequest"
            | "ClanDeleteMessageRequest"
            | "ClanDeleteAllMessageRequest" => self.mail_request(cx, p, id, name, f, &mut out),
            "PayoutClanRequest" => self.payout(cx, p, id, f, &mut out),
            "LeaveClanRequest" => {
                let key = if leader {
                    "err_clan_noleave"
                } else {
                    "clan_leave_clan_success"
                };
                let reply = json!({"errorMsg": cx.shop.stack_res(key, &[]), "success": !leader});
                out.msgs.push(cmd("LeaveClanCommand", reply));
                if leader {
                    return out;
                }
                if let Some(m) = k["members"].as_object_mut() {
                    m.shift_remove(&me);
                }
                add_news(k, "left", "", (&author.0, author.1), "", cx.now);
                (cx.log)(&format!("   left clan: [{}]", text(k, "tag")));
                p.d["clan_left_at"] = json!(cx.now);
                self.changed(id, true, p, &mut out);
                out.msgs.extend([self.window(cx, p), self.tag_cmd(p)]);
            }
            "DeleteClanRequest" | "DelClanRequest" => {
                let command = if name == "DeleteClanRequest" {
                    "DeleteClanCommand"
                } else {
                    "DelClanCommand"
                };
                if !leader {
                    let e = err("err_clan_noRights");
                    out.msgs
                        .push(cmd(command, json!({"success": false, "errorMsg": e})));
                    return out;
                }
                let k = k.clone();
                (cx.log)(&format!(
                    "   clan deleted: [{}] {}",
                    text(&k, "tag"),
                    text(&k, "name")
                ));
                self.remove(id, p, &mut out);
                let members = k["members"].as_object().into_iter().flatten();
                for (a, _) in members.filter(|(a, _)| **a != me) {
                    out.notices.push((a.clone(), Notice::Out));
                }
                // the clans it had something with
                let requests = list(&k, "diplomacy_requests").iter();
                let mut peers: Vec<i64> = list(&k, "diplomacy")
                    .iter()
                    .map(|d| int(d, "clan"))
                    .collect();
                peers.extend(requests.flat_map(|r| [int(r, "from_clan"), int(r, "to")]));
                peers.sort_unstable();
                peers.dedup();
                for c in peers.into_iter().filter(|c| *c != id) {
                    if self.get(c).is_some() {
                        self.changed(c, true, p, &mut out);
                    }
                }
                out.msgs = vec![
                    cmd(command, json!({"success": true, "errorMsg": err("empty")})),
                    cmd("ClearClanCommand", json!({"clanId": id})),
                    self.window(cx, p),
                    self.tag_cmd(p),
                ];
            }
            "ClanReportAdminRequest" => {
                let e = err("clan_message_report_to_admin");
                out.msgs.push(cmd(
                    "ClanReportAdminCommand",
                    json!({"success": true, "errorMsg": e}),
                ));
            }
            "ClanNewDiplomacyRequest" => self.diplo_new(cx, p, id, f, &mut out),
            "ClanDeleteOpenDiploRequest" => {
                let did = int(f, "diploId");
                let r = list(k, "diplomacy_requests").iter();
                let r = r
                    .clone()
                    .find(|r| int(r, "id") == did && int(r, "from_clan") == id)
                    .cloned();
                let need = |r: &Value| diplo_right(int(r, "type")).unwrap_or("diplo_start");
                let r = r.filter(|r| right(k, &me, need(r)));
                if let Some(r) = &r {
                    drop_request(self, r);
                    self.changed(id, true, p, &mut out);
                    self.sync(int(r, "to"), p, &mut out);
                }
                let ok = r.is_some();
                let e = err(if ok {
                    "diplo_request_delete"
                } else {
                    "err_diplo_default"
                });
                out.msgs.push(cmd(
                    "ClanDeleteOpenDiploCommand",
                    json!({"diploId": did, "success": ok, "errorMsg": e}),
                ));
            }
            "ClanDeleteDiploRequest" => self.diplo_end(cx, p, id, int(f, "diploId"), &mut out),
            "ClanEditDiploOfferRequest" => self.diplo_answer(cx, p, id, f, &mut out),
            _ => {}
        }
        out
    }

    /// `EditClanInfoRequest`: name, tag, TeamSpeak, recruitment and company (0: all of them).
    fn edit_info(&mut self, cx: &Cx, p: &mut Profile, id: i64, f: &Value, out: &mut Out) {
        let Some(k) = self.get(id) else { return };
        let given = |field: &str, old: &str| {
            f.get(field)
                .and_then(Value::as_str)
                .unwrap_or(text(k, old))
                .to_string()
        };
        let (tag, name) = (given("clanTag", "tag"), given("clanName", "name"));
        let (tag, name) = (tag.trim().to_string(), name.trim().to_string());
        let company = f
            .get("newFraction")
            .map_or_else(|| int(k, "company"), super::num);
        let ts = cut(&given("clanTS", "ts"), 100);
        let renamed = tag != text(k, "tag") || name != text(k, "name");
        let last = k
            .get("name_changed_at")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let waits = renamed && cx.settings.switch("clan_cooldown") && cx.now < last + COOLDOWN_SEC;
        let problem = if text(k, "leader") != pilot_key(p) {
            Some(cx.shop.stack_msg("err_clan_no_access"))
        } else {
            Self::name_problem(cx, &name, &tag, renamed)
                .or_else(|| waits.then(|| cx.shop.stack_msg("err_clannameChange2Days")))
                .or_else(|| {
                    self.taken(&name, &tag, id)
                        .map(|key| cx.shop.stack_res(key, &[]))
                })
        };
        let ok = problem.is_none();
        if ok && let Some(k) = self.get_mut(id) {
            if renamed {
                k["name_changed_at"] = json!(cx.now);
            }
            let company = if (0..=3).contains(&company) {
                company
            } else {
                int(k, "company")
            };
            let new = json!({"tag": tag, "name": name, "ts": ts, "purchase": int(f, "recruitingStatus"),
                             "recruit_info": int(f, "recuritingInfo"), "company": company});
            merge(k, &new);
            self.changed(id, true, p, out);
        }
        let info = self.get(id).map(|k| self.info(cx, k));
        let e = problem.unwrap_or_else(|| cx.shop.stack_msg("empty"));
        out.msgs.push(cmd(
            "EditClanInfoCommand",
            json!({"success": ok, "clanId": id, "clanInfoCommand": info, "errorMsg": e}),
        ));
        if ok {
            out.msgs.push(self.tag_cmd(p));
        }
    }

    /// The answer to an application (`answer`).
    fn answer(&mut self, cx: &Cx, p: &mut Profile, id: i64, aid: i64, accept: bool, out: &mut Out) {
        let me = pilot_key(p);
        let command = if accept {
            "ApplyAcceptCommand"
        } else {
            "ApplyDeclineCommand"
        };
        let reply = |book: &Book, key: &str| {
            let done = matches!(key, "empty" | "err_clan_decline");
            let mut r =
                json!({"errorMsg": cx.shop.stack_msg(key), "success": done, "applyId": aid});
            if accept {
                let members = book.get(id).map(|k| Self::members(cx, k));
                r["command"] = json!({"_": "ClanMemberListCommand", "memberList": members});
            }
            cmd(command, r)
        };
        let Some(k) = self.get(id) else { return };
        if !right(k, &me, "hiremember") {
            return out.msgs.push(reply(self, "err_clan_noRights"));
        }
        let Some(b) = list(k, "applications")
            .iter()
            .find(|b| int(b, "id") == aid)
            .cloned()
        else {
            return out.msgs.push(reply(self, "err_select_clan"));
        };
        let (who, tag) = (text(&b, "name").to_string(), text(k, "tag").to_string());
        let taken = self.clans.iter().any(|c| is_member(c, &who));
        if accept && !taken && Self::is_full(k, cx.settings) {
            return out.msgs.push(reply(self, "err_clan_full"));
        }
        let here = cx
            .people
            .iter()
            .find(|x| x.key == who)
            .map(|x| x.live.clone());
        let Some(k) = self.get_mut(id) else { return };
        rows(k, "applications").retain(|x| int(x, "id") != aid);
        if accept && taken {
            return out.msgs.push(reply(self, "clan_user_in_clan"));
        }
        if accept {
            let mut u = here.unwrap_or_else(|| json!({"name": b["first_name"]}));
            merge(&mut u, &json!({"rank": 0, "joined": stamp(cx.now)}));
            k["members"][&who] = u;
            rows(k, "rejected").retain(|r| *r != *who);
            for c in &mut self.clans {
                rows(c, "applications").retain(|x| x["name"] != *who);
            }
        } else if !list(k, "rejected").iter().any(|r| *r == *who) {
            rows(k, "rejected").push(json!(who));
        }
        self.changed(id, true, p, out);
        (cx.log)(&format!(
            "   clan application {}: {} -> [{tag}]",
            if accept { "accept" } else { "reject" },
            text(&b, "first_name")
        ));
        out.notices.push((
            who,
            if accept {
                Notice::Joined
            } else {
                Notice::Declined
            },
        ));
        out.msgs.push(reply(
            self,
            if accept { "empty" } else { "err_clan_decline" },
        ));
    }

    fn rank_request(
        &mut self,
        cx: &Cx,
        p: &mut Profile,
        id: i64,
        name: &str,
        f: &Value,
        out: &mut Out,
    ) {
        const LIMIT: usize = 10;
        let me = pilot_key(p);
        let own = live(p);
        let err = |key: &str| cx.shop.stack_msg(key);
        let Some(k) = self.get_mut(id) else { return };
        let member = |k: &Value| {
            let mut u = k["members"][&me].clone();
            merge(&mut u, &own);
            member_cmd(cx, &u)
        };
        let may = right(k, &me, "editranks");
        let (mut changed, mut e, mut ok) = (false, err("err_clan_noRights"), false);
        let msg = match name {
            "ClanRankListRequest" => cmd("ClanRankListCommand", json!({"ranks": rank_list(k)})),
            "DeleteMyRankRequest" => {
                k["members"][&me]["rank"] = json!(0);
                changed = true;
                let e = err("clan_delete_my_rank_success");
                cmd(
                    "DeleteMyRankCommand",
                    json!({"command": member(k), "errorMsg": e, "success": true}),
                )
            }
            "ClanNewRankRequest" => {
                let new = cut(text(f, "newRank").trim(), 30);
                let ranks = list(k, "ranks");
                let same = |r: &Value| {
                    text(r, "name").to_lowercase() == text(f, "newRank").trim().to_lowercase()
                };
                if !may {
                } else if new.is_empty() {
                    e = err("err_clan_emptyRankNotAllowed");
                } else if ranks.iter().any(same) {
                    e = err("err_clan_rankExist");
                } else if ranks.len() >= LIMIT {
                    e = cx
                        .shop
                        .stack_msg_args("err_clan_maxRank", &[("XXX", &LIMIT.to_string())]);
                } else {
                    let rank = json!({"id": next_id(k), "name": new, "rights": []});
                    rows(k, "ranks").push(rank);
                    e = cx
                        .shop
                        .stack_msg_args("clan_new_rank_insert", &[("XXX", &new)]);
                    (ok, changed) = (true, true);
                }
                cmd(
                    "ClanNewRankCommand",
                    json!({"command": rank_list_cmd(k), "errorMsg": e, "success": ok}),
                )
            }
            "ClanDeleteRankRequest" => {
                if may {
                    let rid = int(f, "deleteRankId");
                    ok = list(k, "ranks").iter().any(|r| int(r, "id") == rid);
                    rows(k, "ranks").retain(|r| int(r, "id") != rid);
                    let members = k["members"]
                        .as_object_mut()
                        .into_iter()
                        .flat_map(|m| m.values_mut());
                    for u in members.filter(|u| int(u, "rank") == rid) {
                        u["rank"] = json!(0);
                    }
                    e = err(if ok { "empty" } else { "err_clan_no_rank" });
                    changed = true;
                }
                cmd(
                    "ClanDeleteRankCommand",
                    json!({"clanRankListCommand": rank_list_cmd(k), "success": ok, "errorMsg": e}),
                )
            }
            "EditClanRanksRequest" => {
                if may {
                    for r in list(f, "ranks") {
                        let mut all = rows(k, "ranks").iter_mut();
                        let Some(cur) = all.find(|x| int(x, "id") == int(r, "rankId")) else {
                            continue;
                        };
                        let new = cut(text(r, "rankName"), 30);
                        if !new.is_empty() {
                            cur["name"] = json!(new);
                        }
                        let rights = list(r, "rights")
                            .iter()
                            .filter(|x| x.as_str().is_some_and(|x| RIGHTS.contains(&x)));
                        cur["rights"] = json!(rights.collect::<Vec<_>>());
                    }
                    (ok, changed, e) = (true, true, err("success_clan_edit_rank"));
                }
                cmd(
                    "EditClanRanksCommand",
                    json!({"command": rank_list_cmd(k), "errorMsg": e, "success": ok}),
                )
            }
            _ => {
                let (rid, a) = (int(f, "rankId"), member_by_id(k, int(f, "memberId")));
                let mut shown = member(k);
                if may {
                    let exists = rid == 0 || list(k, "ranks").iter().any(|r| int(r, "id") == rid);
                    if let Some(a) = &a {
                        if exists {
                            k["members"][a]["rank"] = json!(rid);
                            (ok, changed) = (true, true);
                        }
                        shown = member_cmd(cx, &k["members"][a]);
                    }
                    e = err(if ok {
                        "success_clan_change_rank"
                    } else {
                        "err_clan_no_change_rank"
                    });
                }
                cmd(
                    "EditClanMemberCommand",
                    json!({"clanId": id, "success": ok, "command": shown, "errorMsg": e}),
                )
            }
        };
        if changed {
            self.changed(id, true, p, out);
        }
        out.msgs.push(msg);
    }

    fn mail_request(
        &mut self,
        cx: &Cx,
        p: &mut Profile,
        id: i64,
        name: &str,
        f: &Value,
        out: &mut Out,
    ) {
        let me = pilot_key(p);
        let err = |key: &str| cx.shop.stack_msg(key);
        let Some(k) = self.get_mut(id) else { return };
        match name {
            "ClanMessageListRequest" => {
                let all: Vec<_> = mails(k, &me).into_iter().map(mail_cmd).collect();
                out.msgs
                    .push(cmd("ClanMessageListCommand", json!({"messageList": all})));
            }
            "ClanSendMessageRequest" | "ClanSendAllMessageRequest" => {
                let one = name == "ClanSendMessageRequest";
                let command = if one {
                    "ClanSendMessageCommand"
                } else {
                    "ClanSendAllMessageCommand"
                };
                let (subject, body) = (text(f, "subject").trim(), text(f, "msgText").trim());
                let uid = int(f, "toUserId");
                let to = match (one, uid) {
                    (false, _) => None,
                    (_, 0) => Some(me.clone()),
                    _ => member_by_id(k, uid),
                };
                let problem = if subject.is_empty() || body.is_empty() {
                    let what = res(if subject.is_empty() {
                        "clan_betreff"
                    } else {
                        "diplo_hl_bewerbungstext"
                    });
                    Some(
                        cx.shop
                            .stack_msg_args("clan_errmsg_required", &[("_NAME_", &what)]),
                    )
                } else if one && to.is_none() {
                    Some(err("err_clan_user_not_in_clan"))
                } else if !one && !right(k, &me, "roundmail") {
                    Some(err("err_clan_noRights"))
                } else {
                    None
                };
                if let Some(e) = problem {
                    let r =
                        json!({"errorMsg": e, "success": false, "clanMessageInfoCommand": null});
                    return out.msgs.push(cmd(command, r));
                }
                let m = json!({"id": next_id(k), "subject": cut(subject, 50), "text": cut(body, 5000), "who": p.user_id().unwrap_or(0),
                               "name": p.d["pilot"]["userName"], "date": stamp(cx.now), "type": i32::from(!one), "recipient": to,
                               "deleted_by": []});
                let all = rows(k, "messages");
                all.insert(0, m.clone());
                all.truncate(200);
                self.changed(id, true, p, out);
                let r = json!({"errorMsg": err("clan_msg_send"), "success": true, "clanMessageInfoCommand": mail_cmd(&m)});
                out.msgs.push(cmd(command, r));
            }
            _ => {
                let all = name == "ClanDeleteAllMessageRequest";
                let mid = int(f, "messageId");
                let gone = mails(k, &me)
                    .into_iter()
                    .map(|m| int(m, "id"))
                    .filter(|m| all || *m == mid);
                let gone: Vec<i64> = gone.collect();
                let members: Vec<String> = k["members"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(a, _)| a.clone())
                    .collect();
                let messages = rows(k, "messages");
                for m in messages.iter_mut().filter(|m| gone.contains(&int(m, "id"))) {
                    rows(m, "deleted_by").push(json!(me));
                }
                // nobody sees it any more
                messages.retain(|m| {
                    let deleted = |a: &str| list(m, "deleted_by").iter().any(|x| x == a);
                    let one = m["recipient"].as_str().is_some_and(deleted);
                    !(one || members.iter().all(|a| deleted(a)))
                });
                self.changed(id, false, p, out);
                out.msgs.push(if all {
                    cmd(
                        "ClanDeleteAllMessageCommand",
                        json!({"errorMsg": err("clan_msg_all_delete"), "success": true}),
                    )
                } else {
                    let e = err(if gone.is_empty() {
                        "empty"
                    } else {
                        "clan_msg_delete"
                    });
                    cmd(
                        "ClanDeleteMessageCommand",
                        json!({"messageId": mid, "errorMsg": e, "success": !gone.is_empty()}),
                    )
                });
            }
        }
    }

    /// From the treasury to a member; a share is lost. An offline member gets it at the next login.
    fn payout(&mut self, cx: &Cx, p: &mut Profile, id: i64, f: &Value, out: &mut Out) {
        let me = pilot_key(p);
        let (amount, uid) = (int(f, "amount"), int(f, "payoutUserId"));
        let Some(k) = self.get(id) else { return };
        let a = if uid == 0 {
            Some(me.clone())
        } else {
            member_by_id(k, uid)
        };
        let left = a
            .as_ref()
            .map_or(0, |a| payout_limit(&k["members"][a], cx.now));
        let err = |key: &str| Some(cx.shop.stack_msg(key));
        let problem = if !right(k, &me, "payout") {
            err("err_clan_noRights")
        } else if a.is_none() {
            err("err_clan_user_not_in_clan")
        } else if amount <= 0 || amount > int(k, "treasury") {
            err("err_clan_no_money")
        } else if amount > left {
            let args = [
                ("_AMOUNT_", &*thousands(left)),
                ("_CURRENCY_", &*res("currency_credits")),
            ];
            Some(
                cx.shop
                    .stack_msg_args("clan_message_error_payout_userMax_reached", &args),
            )
        } else {
            None
        };
        if let Some(e) = problem {
            let r = json!({"success": false, "errorMsg": e, "clanTaxLogCommand": null, "clanInfoCommand": self.info(cx, k)});
            return out.msgs.push(cmd("PayoutClanCommand", r));
        }
        let (a, clan) = (a.unwrap_or_default(), text(k, "name").to_string());
        let net = amount * (100 - PAYOUT_FEE) / 100;
        let here = cx.people.iter().any(|x| x.key == a);
        let u = &k["members"][&a];
        let row = json!({"balanceUserId": int(u, "uid"), "credits": amount, "insertDate": stamp(cx.now), "toName": text(u, "name"),
                         "fromName": p.d["pilot"]["userName"], "moneyType": "payout", "reason": cut(text(f, "reason"), 100)});
        let Some(k) = self.get_mut(id) else { return };
        k["treasury"] = json!(int(k, "treasury") - amount);
        let u = &mut k["members"][&a];
        let (now, paid) = (
            week(cx.now),
            u.get("payment_week").map_or(0, |w| int(w, &week(cx.now))),
        );
        u["payment_week"] = json!({now: paid + amount});
        if a != me && !here {
            u["pending"] = json!(int(u, "pending") + net);
        }
        let log = rows(k, "treasury_log");
        log.insert(0, row.clone());
        log.truncate(200);
        if a == me {
            pay_out(p, net, &clan);
        } else if here {
            out.notices
                .push((a.clone(), Notice::Pay { credits: net, clan }));
        }
        self.changed(id, true, p, out);
        let mut shown = json!({"_": "ClanTaxLogCommand"});
        merge(&mut shown, &row);
        let info = self.get(id).map(|k| self.info(cx, k));
        let e = cx.shop.stack_msg("success_clan_payout");
        out.msgs.push(cmd("PayoutClanCommand", json!({"success": true, "errorMsg": e, "clanTaxLogCommand": shown, "clanInfoCommand": info})));
        if a == me {
            out.msgs.extend(cx.shop.money_msgs(cx.items, p));
        }
    }

    /// `diplo_sync`: the other clan's members see the change.
    fn sync(&mut self, id: i64, p: &mut Profile, out: &mut Out) {
        if self.get(id).is_some() {
            self.changed(id, true, p, out);
        }
    }

    /// `ClanNewDiplomacyRequest`: an offer waits for the other clan; a war starts at once.
    fn diplo_new(&mut self, cx: &Cx, p: &mut Profile, id: i64, f: &Value, out: &mut Out) {
        let me = pilot_key(p);
        let (tid, form) = (int(f, "diploClanID"), int(f, "diploForm"));
        let desc = cut(text(f, "desc"), 500);
        let err = |key: &str| Some(cx.shop.stack_msg(key));
        let Some(k) = self.get(id) else { return };
        let need = diplo_right(form);
        let mut problem = match need {
            None => err("err_diplo_default"),
            Some(r) if !right(k, &me, r) => err("err_clan_noRights"),
            Some(_) if tid == id => err("err_diplo_not_with_own_clan"),
            Some(_) => None,
        };
        if problem.is_none() {
            for c in self.clear_wars(cx.now) {
                self.changed(c, false, p, out);
            }
            let Some(k) = self.get(id) else { return };
            let cur = list(k, "diplomacy")
                .iter()
                .find(|d| int(d, "clan") == tid)
                .map(|d| int(d, "type"));
            let wars = list(k, "diplomacy")
                .iter()
                .filter(|d| int(d, "type") == 3 && int(d, "from_clan") == id);
            problem = match cur {
                _ if self.get(tid).is_none() => err("err_clan_noClanID"),
                Some(3) if form == 3 => err("err_diplo_war_is_running"),
                Some(t) if form != 0 => {
                    let what = res(&format!("diplo_status{t}"));
                    Some(
                        cx.shop
                            .stack_msg_args("err_diplo_isRunning", &[("XXX", &what)]),
                    )
                }
                t if form == 0 && t != Some(3) => err("err_diplo_default"),
                _ if has_request(k, id, tid) => err("err_diplo_applyIsRunning"),
                _ if has_request(k, tid, id) => err("err_clan_diploRequest_exist"),
                _ if form == 3 && wars.count() >= MAX_WARS => err("err_diplo_default"),
                _ if form == 3 && int(k, "treasury") < WAR_COST => {
                    let sums = format!(
                        " ({} / {} Credits)",
                        thousands(int(k, "treasury")),
                        thousands(WAR_COST)
                    );
                    Some(cx.shop.stack_extra("err_clan_no_money", &sums))
                }
                _ => None,
            };
        }
        if let Some(e) = problem {
            let r = json!({"errorMsg": e, "success": false, "clanDiploReqInfoCommand": null});
            return out.msgs.push(cmd("ClanNewDiplomacyCommand", r));
        }
        let r = json!({"id": self.number(), "from_clan": id, "to": tid, "type": form, "date": stamp(cx.now), "text": desc});
        let names = [id, tid].map(|i| {
            self.get(i)
                .map_or(("", ""), |k| (text(k, "tag"), text(k, "name")))
        });
        let names = names.map(|(t, n)| (t.to_string(), n.to_string()));
        if form == 3 {
            let mut war = r.clone();
            war["end_time"] = json!(cx.now + WAR_DAYS * 86400.0);
            set_diplomacy(self, id, tid, &war);
            if let Some(k) = self.get_mut(id) {
                k["treasury"] = json!(int(k, "treasury") - WAR_COST);
            }
            self.diplo_news(cx, p, id, "war2", &names[1].1);
            self.diplo_news(cx, p, tid, "war", &names[0].1);
        } else {
            for c in [id, tid] {
                if let Some(c) = self.get_mut(c) {
                    rows(c, "diplomacy_requests").push(r.clone());
                }
            }
        }
        let shown = self.diplo_req_cmd(&r, id);
        self.changed(id, form == 3, p, out);
        self.sync(tid, p, out);
        (cx.log)(&format!(
            "   diplomacy: [{}] -> [{}] type {form}",
            names[0].0, names[1].0
        ));
        let e = err(if form == 3 {
            "empty"
        } else {
            "clan_newDiploOffer"
        });
        out.msgs.push(cmd(
            "ClanNewDiplomacyCommand",
            json!({"errorMsg": e, "success": true, "clanDiploReqInfoCommand": shown}),
        ));
        if form == 3 {
            // the client adds the answer to the offers: the whole window puts the war among the treaties
            out.msgs.push(self.window(cx, p));
        }
    }

    fn diplo_news(&mut self, cx: &Cx, p: &Profile, id: i64, kind: &str, other: &str) {
        if let Some(k) = self.get_mut(id) {
            add_news(
                k,
                kind,
                "",
                (&p.d["pilot"]["userName"], p.user_id().unwrap_or(0)),
                other,
                cx.now,
            );
        }
    }

    /// `ClanDeleteDiploRequest`: a treaty ends at once; a war only when both clans want it.
    fn diplo_end(&mut self, cx: &Cx, p: &mut Profile, id: i64, did: i64, out: &mut Out) {
        let Some(k) = self.get(id) else { return };
        let d = list(k, "diplomacy")
            .iter()
            .find(|d| int(d, "id") == did)
            .cloned();
        let may = right(k, &pilot_key(p), "diplo_end");
        let other = d.as_ref().map_or(0, |d| int(d, "clan"));
        let mut requests = list(k, "diplomacy_requests").iter();
        let theirs = requests
            .find(|r| int(r, "type") == 0 && int(r, "from_clan") == other && int(r, "to") == id)
            .cloned();
        let war = d.as_ref().is_some_and(|d| int(d, "type") == 3);
        let reply = |key: &str, ok: bool| {
            let e = cx.shop.stack_msg(key);
            cmd(
                "ClanDeleteDiploCommand",
                json!({"diploId": did, "baseStackCommand": e, "success": ok}),
            )
        };
        if d.is_none() {
            return out.msgs.push(reply("err_diplo_default", false));
        }
        if !may {
            return out.msgs.push(reply("err_clan_noRights", false));
        }
        if war && theirs.is_none() {
            if has_request(k, id, other) {
                return out.msgs.push(reply("err_diplo_applyIsRunning", false));
            }
            let asked = json!({"id": self.number(), "from_clan": id, "to": other, "type": 0, "date": stamp(cx.now), "text": ""});
            for c in [id, other] {
                if let Some(c) = self.get_mut(c) {
                    rows(c, "diplomacy_requests").push(asked.clone());
                }
            }
            self.changed(id, false, p, out);
            self.sync(other, p, out);
            let tag = |i: i64| self.get(i).map_or("?", |k| text(k, "tag"));
            (cx.log)(&format!(
                "   diplomacy: [{}] asks [{}] to end the war",
                tag(id),
                tag(other)
            ));
            // the war stays; the offer shows with the whole window
            return out
                .msgs
                .extend([reply("clan_newDiploOffer", false), self.window(cx, p)]);
        }
        if let Some(r) = theirs {
            drop_request(self, &r);
        }
        for c in [id, other] {
            if let Some(c) = self.get_mut(c) {
                rows(c, "diplomacy").retain(|x| int(x, "id") != did);
            }
        }
        if war {
            self.peace_news(cx, p, id, other);
        }
        self.changed(id, true, p, out);
        self.sync(other, p, out);
        out.msgs.push(reply("diplo_end_success", true));
    }

    /// Both clans read that the war ended.
    fn peace_news(&mut self, cx: &Cx, p: &Profile, id: i64, other: i64) {
        let name = |i: i64| self.get(i).map_or("", |k| text(k, "name")).to_string();
        let (own, theirs) = (name(id), name(other));
        self.diplo_news(cx, p, other, "peace", &own);
        self.diplo_news(cx, p, id, "peace2", &theirs);
    }

    /// `ClanEditDiploOfferRequest`: `allow` or `deny` an offer from another clan.
    fn diplo_answer(&mut self, cx: &Cx, p: &mut Profile, id: i64, f: &Value, out: &mut Out) {
        let (did, status) = (int(f, "diploId"), text(f, "status"));
        let allow = status == "allow";
        let me = pilot_key(p);
        let Some(k) = self.get(id) else { return };
        let r = list(k, "diplomacy_requests")
            .iter()
            .find(|r| int(r, "id") == did && int(r, "to") == id)
            .cloned();
        let reply = |ok: bool, stack: Value, info: Option<&Value>, req: Option<Value>| {
            cmd(
                "ClanEditDiploOfferCommand",
                json!({"status": status, "success": ok, "clanDiploInfoCommand": info, "stack": stack,
                                                    "clanDiploReqInfoCommand": req}),
            )
        };
        let Some(r) = r else {
            return out.msgs.push(reply(
                false,
                cx.shop.stack_msg("err_diplo_default"),
                None,
                None,
            ));
        };
        let kind = int(&r, "type");
        if !right(k, &me, diplo_right(kind).unwrap_or("diplo_start")) {
            return out.msgs.push(reply(
                false,
                cx.shop.stack_msg("err_clan_noRights"),
                None,
                None,
            ));
        }
        let from = int(&r, "from_clan");
        let other = self.get(from).map(|o| text(o, "name").to_string());
        let req = self.diplo_req_cmd(&r, id);
        drop_request(self, &r);
        let mut info = None;
        if allow && other.is_some() {
            let mut d = r.clone();
            d["date"] = json!(stamp(cx.now));
            set_diplomacy(self, id, from, &d);
            if kind == 0 {
                self.peace_news(cx, p, id, from);
            } else {
                let all = self.get(id).map_or(&[][..], |k| list(k, "diplomacy"));
                info = all
                    .iter()
                    .find(|d| int(d, "clan") == from)
                    .map(|d| self.diplo_cmd(cx, d));
            }
        }
        self.changed(id, false, p, out);
        self.sync(from, p, out);
        let what = res(&format!("diplo_status{kind}"));
        let mut args = vec![("XXX", other.as_deref().unwrap_or(""))];
        if allow {
            args.push(("YYY", &what));
        }
        let key = if allow {
            "diplo_new_allow"
        } else {
            "diplo_new_deny"
        };
        out.msgs.push(reply(
            true,
            cx.shop.stack_msg_args(key, &args),
            info.as_ref(),
            Some(req),
        ));
        if allow && info.is_none() {
            out.msgs.push(self.window(cx, p));
        }
    }
}

/// `is_reserved`: the chat moderators' `[CM]`, also in full-width, Greek or Cyrillic look-alikes.
fn is_reserved(tag: &str) -> bool {
    let plain = |c: char| match c {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        _ => c,
    };
    let fold = |c: char| match c {
        'ϲ' | 'σ' | 'ς' | 'с' | 'ᴄ' => 'c',
        'μ' | 'м' | 'ᴍ' => 'm',
        c => c,
    };
    let t: String = tag
        .chars()
        .map(plain)
        .filter(|c| c.is_alphanumeric())
        .collect();
    t.to_lowercase().chars().map(fold).eq("cm".chars())
}
