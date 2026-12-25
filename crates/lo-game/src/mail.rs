//! Mail (OpenOrbit's `mail.py`, profile `mailer`): the client's messaging window.
//!
//! Ported so far: the record set up when a session starts (with the welcome message) and the unread count; the
//! window's requests come with the social stage.

use lo_core::pytime;
use lo_save::Profile;
use serde_json::{Map, Value, json};

pub const BOX_LIMIT: usize = 500;
pub const PAGE: usize = 15;
pub const NOTE_LIMIT: i64 = 10;
pub const NOTE_LIMIT_PREMIUM: i64 = 50;
pub const UNREAD: i64 = 1;
pub const READ: i64 = 3;
pub const USER: i64 = 10;
pub const CLAN: i64 = 20;
pub const SYSTEM: i64 = 50;
pub const AUCTION: i64 = 60;
pub const INFO: i64 = 70;

/// `time.strftime('%Y-%m-%d %H:%M:%S', time.localtime(t))`.
pub fn stamp(t: f64) -> String {
    pytime::from_timestamp(t.floor())
        .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

fn d(p: &mut Profile) -> &mut Map<String, Value> {
    p.d["mailer"].as_object_mut().expect("mailer")
}

/// The record when the session starts (`Mail.__init__`): missing boxes, the old greeting removed, the welcome message.
pub fn open(p: &mut Profile, now: f64) {
    let m =
        p.d.as_object_mut()
            .expect("profile")
            .entry("mailer")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("mailer");
    for (k, v) in [
        ("order", json!(1)),
        ("incoming", json!([])),
        ("outgoing", json!([])),
        ("notes", json!([])),
        ("blacklist", json!([])),
    ] {
        m.entry(k).or_insert(v);
    }
    // the Turkish "Yerel sunucu" greeting in old records
    let keep: Vec<Value> = m["incoming"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| {
            !(r.get("sender") == Some(&json!("DarkOrbit"))
                && r.get("subject") == Some(&json!("Yerel sunucu")))
        })
        .cloned()
        .collect();
    m.insert("incoming".into(), Value::Array(keep));
    if !m.get("welcome").is_some_and(lo_core::settings::truthy) {
        m.insert("welcome".into(), json!(true));
        add(
            p,
            now,
            INFO,
            "messaging_systemMessage_1_subject",
            "messaging_systemMessage_1_body",
        );
    }
}

/// A new message without attachments in the inbox (`Mail.add`).
pub fn add(p: &mut Profile, now: f64, kind: i64, subject: &str, body: &str) -> Value {
    let m = d(p);
    let mid = m["order"].clone();
    m["order"] = match mid.as_i64() {
        Some(i) => json!(i + 1),
        None => json!(lo_save::hangar::num(&mid).unwrap_or(0.0) + 1.0),
    };
    let rec = json!({
        "id": mid, "type": kind, "state": UNREAD, "date": stamp(now), "subject": subject, "text": body,
        "sender": "", "sender_id": 0, "attachments": [], "attachment_claimed": true,
    });
    let bx = m["incoming"].as_array_mut().expect("incoming");
    bx.insert(0, rec.clone());
    if bx.len() > BOX_LIMIT {
        let tail: Vec<Value> = bx
            .split_off(BOX_LIMIT)
            .into_iter()
            .filter(|r| {
                !r.get("attachment_claimed")
                    .is_none_or(lo_core::settings::truthy)
            })
            .collect();
        bx.extend(tail);
    }
    p.mark_dirty();
    rec
}

/// The message as the client's window shows it (`Mail.info`).
pub fn info(p: &Profile, r: &Value, inbox: bool) -> Value {
    let attachments: Vec<Value> = r["attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| {
            json!({
                "_": "LootModule", "lootId": a.get(0).cloned().unwrap_or(Value::Null),
                "amount": a.get(1).cloned().unwrap_or(Value::Null), "modifier": "",
            })
        })
        .collect();
    let claimed = r
        .get("attachment_claimed")
        .is_none_or(lo_core::settings::truthy);
    let received = if inbox && !attachments.is_empty() {
        if claimed { 2 } else { 1 }
    } else {
        0
    };
    let int = |k: &str, d: i64| r.get(k).and_then(Value::as_i64).unwrap_or(d);
    let mut base = Map::new();
    base.insert("_".into(), json!("UserMessageInfoCommand"));
    base.insert("senderId".into(), json!(int("sender_id", 0)));
    base.insert(
        "replacements".into(),
        r.get("replacements").cloned().unwrap_or(json!("")),
    );
    base.insert("insertDate".into(), r["date"].clone());
    base.insert("boxId".into(), r["id"].clone());
    base.insert("parent".into(), json!(false));
    base.insert("isReceived".into(), json!(received));
    base.insert("messageId".into(), r["id"].clone());
    base.insert("type".into(), r["type"].clone());
    base.insert("subject".into(), r["subject"].clone());
    base.insert("body".into(), r["text"].clone());
    base.insert("status".into(), r["state"].clone());
    base.insert("attachments".into(), Value::Array(attachments));
    match r["type"].as_i64().unwrap_or(0) {
        AUCTION => {
            base.insert("_".into(), json!("UserMessageAuctionInfoCommand"));
            base.insert(
                "lootId".into(),
                r.get("lootId").cloned().unwrap_or(json!("")),
            );
            base.insert(
                "auctionType".into(),
                r.get("auctionType").cloned().unwrap_or(json!("")),
            );
            base.insert("amount".into(), json!(int("amount", 0)));
            base.insert("msgType".into(), json!(int("msgType", 0)));
            base.insert("auctionId".into(), json!(int("auctionId", 0)));
        }
        CLAN => {
            base.insert("_".into(), json!("UserMessageClanInfoCommand"));
            base.insert(
                "clanTag".into(),
                r.get("clanTag").cloned().unwrap_or(json!("")),
            );
            base.insert("parentMessage".into(), Value::Null);
            base.insert(
                "senderName".into(),
                r.get("sender").cloned().unwrap_or(json!("")),
            );
        }
        SYSTEM => {
            base.insert("_".into(), json!("UserMessageSystemInfoCommand"));
            base.insert(
                "strs".into(),
                r.get("strs").cloned().unwrap_or_else(|| json!([])),
            );
        }
        INFO => {
            base.insert("_".into(), json!("UserMessageInfoInfoCommand"));
        }
        _ => {
            let name = p.d["pilot"].get("userName").cloned().unwrap_or(json!(""));
            base.insert(
                "recipients".into(),
                r.get("recipients")
                    .cloned()
                    .or_else(|| if inbox { Some(json!([name])) } else { None })
                    .unwrap_or_else(|| json!([])),
            );
            base.insert(
                "recipientIds".into(),
                r.get("recipient_ids").cloned().unwrap_or_else(|| json!([])),
            );
            base.insert("bodyParams".into(), json!(""));
            base.insert("title".into(), json!(""));
            base.insert("bodyInc".into(), json!(""));
            base.insert("parentMessage".into(), Value::Null);
            base.insert("senderAvatar".into(), json!(""));
            base.insert("versionType".into(), json!(0));
            base.insert("subjectInc".into(), json!(""));
            base.insert("subjectParams".into(), json!(""));
            base.insert(
                "senderName".into(),
                r.get("sender").cloned().unwrap_or(json!("")),
            );
        }
    }
    Value::Object(base)
}

/// `Mail.init_cmd`: the window's counters.
pub fn init_cmd(p: &Profile) -> crate::bundles::Msg {
    let inbox = p.d["mailer"]["incoming"].as_array().map_or(0, Vec::len);
    let outbox = p.d["mailer"]["outgoing"].as_array().map_or(0, Vec::len);
    (
        "UserMessageInitCommand".to_string(),
        json!({"unreadCount": unread(p), "outboxCount": outbox, "inboxCount": inbox,
               "noteLimit": NOTE_LIMIT_PREMIUM}),
    )
}

/// `Mail.box`: one page of a box.
pub fn box_cmd(p: &Profile, inbox: bool, start: Option<&Value>) -> crate::bundles::Msg {
    let start = start.and_then(lo_save::hangar::num).unwrap_or(0.0).max(0.0) as usize;
    let key = if inbox { "incoming" } else { "outgoing" };
    let rows: Vec<Value> = p.d["mailer"][key]
        .as_array()
        .into_iter()
        .flatten()
        .skip(start)
        .take(PAGE)
        .map(|r| info(p, r, inbox))
        .collect();
    let name = if inbox {
        "UserMessageInboxListCommand"
    } else {
        "UserMessageOutboxListCommand"
    };
    (
        name.to_string(),
        json!({"userMessageInfoCommandList": rows, "startIndex": start}),
    )
}

/// `Mail.find`: the ids of the box that the request names, in the box's order.
fn find(p: &Profile, inbox: bool, ids: &[i64]) -> Vec<i64> {
    let key = if inbox { "incoming" } else { "outgoing" };
    p.d["mailer"][key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["id"].as_i64())
        .filter(|i| ids.contains(i))
        .collect()
}

/// `Mail.delete`: the messages go, and the box's first page comes back so the client rebuilds its list.
pub fn delete(
    p: &mut Profile,
    shop: &crate::shop::Shop,
    inbox: bool,
    ids: &Value,
) -> Vec<crate::bundles::Msg> {
    let want = ids
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| lo_save::hangar::num(v).map(|n| n as i64))
        .collect::<Vec<_>>();
    let drop: Vec<i64> = find(p, inbox, &want);
    let key = if inbox { "incoming" } else { "outgoing" };
    let bx = p.d["mailer"][key].as_array_mut().expect("box");
    bx.retain(|r| !r["id"].as_i64().is_some_and(|i| drop.contains(&i)));
    p.mark_dirty();
    let mut sorted = drop.clone();
    sorted.sort_unstable();
    let page = box_cmd(p, inbox, Some(&json!(0)));
    let count = p.d["mailer"][key].as_array().map_or(0, Vec::len);
    vec![(
        "UserMessageDeleteCommand".to_string(),
        json!({
            "inbox": inbox, "count": count, "textCommand": shop.stack_msg("empty"),
            "titleCommand": shop.stack_msg("empty"), "deleteIds": sorted,
            "unreadCount": unread(p), "success": !drop.is_empty(),
            "messageInfoCommands": page.1["userMessageInfoCommandList"].clone(),
        }),
    )]
}

/// `Mail.status`: messages read (3) or unread (1).
pub fn status(
    p: &mut Profile,
    shop: &crate::shop::Shop,
    inbox: bool,
    st: i64,
    ids: &Value,
) -> Vec<crate::bundles::Msg> {
    let want = ids
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| lo_save::hangar::num(v).map(|n| n as i64))
        .collect::<Vec<_>>();
    let rows = find(p, inbox, &want);
    let key = if inbox { "incoming" } else { "outgoing" };
    for r in p.d["mailer"][key].as_array_mut().into_iter().flatten() {
        if r["id"].as_i64().is_some_and(|i| rows.contains(&i)) {
            r["state"] = json!(st);
        }
    }
    p.mark_dirty();
    vec![(
        "UserMessageUpdateStatusCommand".to_string(),
        json!({
            "unreadCount": unread(p), "textCommand": shop.stack_msg("empty"), "status": st,
            "ids": rows, "inbox": inbox, "success": !rows.is_empty(),
            "titleCommand": shop.stack_msg("empty"), "count": rows.len(),
        }),
    )]
}

fn note_cmd(n: &Value) -> Value {
    json!({
        "_": "UserMessageNoteInfoCommand", "insertDate": n["date"], "noteId": n["id"],
        "body": n["text"], "subject": n["subject"],
    })
}

fn note_list(p: &Profile) -> Vec<Value> {
    p.d["mailer"]["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(note_cmd)
        .collect()
}

/// `Mail.notes`: the notes list, add, update and delete.
pub fn notes(
    p: &mut Profile,
    shop: &crate::shop::Shop,
    name: &str,
    f: &Value,
    now: f64,
) -> Vec<crate::bundles::Msg> {
    if name == "UserMessageNoteListRequest" {
        return vec![(
            "UserMessageNoteListCommand".to_string(),
            json!({"noteInfoCommandList": note_list(p)}),
        )];
    }
    if name == "UserMessageNoteAddRequest" {
        let limit = NOTE_LIMIT_PREMIUM;
        let len = p.d["mailer"]["notes"].as_array().map_or(0, Vec::len) as i64;
        if len >= limit {
            return vec![(
                "UserMessageNoteAddCommand".to_string(),
                json!({
                    "commandList": note_list(p),
                    "titleCommand": shop.stack_msg("messaging_errorLayer_notesLimitReached_title"),
                    "success": false,
                    "textCommand": shop.stack_msg_args(
                        "messaging_errorLayer_notesLimitReached_text",
                        &[("_notesLimit_", &limit.to_string())],
                    ),
                }),
            )];
        }
        let subject: String = f
            .get("subject")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(50)
            .collect();
        let body: String = f
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .chars()
            .take(5000)
            .collect();
        let nid = p.d["mailer"]["order"].as_i64().unwrap_or(1);
        p.d["mailer"]["order"] = json!(nid + 1);
        let rec = json!({"id": nid, "date": stamp(now), "subject": subject, "text": body});
        if let Some(a) = p.d["mailer"]["notes"].as_array_mut() {
            a.insert(0, rec);
        }
        p.mark_dirty();
        return vec![(
            "UserMessageNoteAddCommand".to_string(),
            json!({"commandList": note_list(p), "titleCommand": shop.stack_msg("empty"),
                   "success": true, "textCommand": shop.stack_msg("empty")}),
        )];
    }
    let nid = f
        .get("noteId")
        .and_then(lo_save::hangar::num)
        .unwrap_or(0.0) as i64;
    let exists = p.d["mailer"]["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|n| n["id"].as_i64() == Some(nid));
    if name == "UserMessageNoteUpdateRequest" {
        if exists {
            let subject: String = f
                .get("subject")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(50)
                .collect();
            let body: String = f
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(5000)
                .collect();
            for n in p.d["mailer"]["notes"].as_array_mut().into_iter().flatten() {
                if n["id"].as_i64() == Some(nid) {
                    n["subject"] = json!(subject);
                    n["text"] = json!(body);
                    n["date"] = json!(stamp(now));
                }
            }
            p.mark_dirty();
        }
        return vec![(
            "UserMessageNoteUpdateCommand".to_string(),
            json!({"textCommand": shop.stack_msg("empty"), "titleCommand": shop.stack_msg("empty"),
                   "noteInfoCommandList": note_list(p), "success": exists}),
        )];
    }
    if name == "UserMessageNoteDeleteRequest" {
        if exists && let Some(a) = p.d["mailer"]["notes"].as_array_mut() {
            a.retain(|n| n["id"].as_i64() != Some(nid));
            p.mark_dirty();
        }
        return vec![(
            "UserMessageNoteDeleteCommand".to_string(),
            json!({"noteId": nid, "commandList": note_list(p), "success": exists,
                   "textCommand": shop.stack_msg("empty"), "titleCommand": shop.stack_msg("empty")}),
        )];
    }
    Vec::new()
}

/// `Mail.blacklist`: the list, add and delete.
pub fn blacklist(
    p: &mut Profile,
    shop: &crate::shop::Shop,
    name: &str,
    f: &Value,
) -> Vec<crate::bundles::Msg> {
    let uid = f
        .get("blackUserId")
        .and_then(lo_save::hangar::num)
        .unwrap_or(0.0) as i64;
    let me = p.d["pilot"]["userId"].as_i64().unwrap_or(0);
    let has = |p: &Profile, uid: i64| {
        p.d["mailer"]["blacklist"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|x| x["id"].as_i64() == Some(uid))
    };
    let mut ok = false;
    if name == "BlackListAddRequest" && uid != 0 && uid != me && !has(p, uid) {
        if let Some(a) = p.d["mailer"]["blacklist"].as_array_mut() {
            a.push(json!({"id": uid, "name": uid.to_string()}));
            ok = true;
        }
    } else if name == "BlackListDeleteRequest" && has(p, uid) {
        if let Some(a) = p.d["mailer"]["blacklist"].as_array_mut() {
            a.retain(|x| x["id"].as_i64() != Some(uid));
            ok = true;
        }
    }
    p.mark_dirty();
    let bl = p.d["mailer"]["blacklist"]
        .as_array()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let ids: Vec<Value> = bl.iter().map(|x| x["id"].clone()).collect();
    let names: Vec<Value> = bl.iter().map(|x| x["name"].clone()).collect();
    let cmd = if name == "BlackListAddRequest" {
        "BlackListAddCommand"
    } else {
        "BlackListDeleteCommand"
    };
    vec![(
        cmd.to_string(),
        json!({"textCommand": shop.stack_msg("empty"), "titleCommand": shop.stack_msg("empty"),
               "success": ok, "blackList": ids, "blackNameList": names, "blackUserId": uid}),
    )]
}

/// `Mail.add` with the sender, the type-specific fields and the box choice.
#[allow(clippy::too_many_arguments)]
pub fn add_record(
    p: &mut Profile,
    now: f64,
    kind: i64,
    subject: &str,
    body: &str,
    sender: &str,
    sender_id: i64,
    extra: &Map<String, Value>,
    inbox: bool,
) -> Value {
    let m = d(p);
    let mid = m["order"].clone();
    m["order"] = match mid.as_i64() {
        Some(i) => json!(i + 1),
        None => json!(lo_save::hangar::num(&mid).unwrap_or(0.0) + 1.0),
    };
    let mut rec = json!({
        "id": mid, "type": kind, "state": if inbox { UNREAD } else { READ }, "date": stamp(now),
        "subject": subject, "text": body, "sender": sender, "sender_id": sender_id,
        "attachments": [], "attachment_claimed": true,
    });
    if let Some(o) = rec.as_object_mut() {
        for (k, v) in extra {
            o.insert(k.clone(), v.clone());
        }
    }
    let key = if inbox { "incoming" } else { "outgoing" };
    let bx = m[key].as_array_mut().expect("box");
    bx.insert(0, rec.clone());
    if bx.len() > BOX_LIMIT {
        let tail: Vec<Value> = bx
            .split_off(BOX_LIMIT)
            .into_iter()
            .filter(|r| {
                !r.get("attachment_claimed")
                    .is_none_or(lo_core::settings::truthy)
            })
            .collect();
        bx.extend(tail);
    }
    p.mark_dirty();
    rec
}

fn stack(shop: &crate::shop::Shop, key: &str) -> Value {
    shop.stack_msg(key)
}

/// The names as Python's log writes a list.
fn quoted(names: &[impl AsRef<str>]) -> String {
    let names: Vec<String> = names.iter().map(|n| format!("'{}'", n.as_ref())).collect();
    format!("[{}]", names.join(", "))
}

/// `Mail.send` -> the answer, and the letter for the other pilots. `others`: the recipients on the server apart from the sender.
pub fn send(
    p: &mut Profile,
    shop: &crate::shop::Shop,
    f: &Value,
    now: f64,
    others: &[Addressee],
    log: &dyn Fn(&str),
) -> (Vec<crate::bundles::Msg>, Option<Letter>) {
    let reply = |_p: &Profile, ok: bool, key: &str, info: Option<Value>| {
        let msgs = vec![(
            "UserMessageSendCommand".to_string(),
            json!({
                "textCommand": stack(shop, &format!("{key}_text")), "success": ok,
                "messageInfoCommand": info, "titleCommand": stack(shop, &format!("{key}_title")),
                "captchaStatus": 0,
            }),
        )];
        (msgs, None)
    };
    let own = p.d["pilot"]["userName"].as_str().unwrap_or("").to_string();
    let clan = f.get("recipientType").and_then(Value::as_str) == Some("clan");
    let mut names: Vec<String> = f
        .get("recipients")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if clan {
        // the clan's members on the server
        let mine = p.d.get("clan").and_then(|k| k["members"].as_object());
        let me = own.trim().to_lowercase();
        names = mine
            .into_iter()
            .flat_map(Map::keys)
            .filter(|a| **a == me || others.iter().any(|o| o.is(a)))
            .cloned()
            .collect();
    }
    if names.is_empty() {
        return reply(p, false, "messaging_errorLayer_noRecipient", None);
    }
    if !clan && names.len() > 5 {
        return reply(p, false, "messaging_errorLayer_tooManyRecipients", None);
    }
    let subject = f
        .get("subject")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let body = f
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if subject.chars().count() < 3 {
        return reply(p, false, "messaging_errorLayer_subjectTooShort", None);
    }
    if subject.chars().count() > 50 {
        return reply(p, false, "messaging_errorLayer_subjectTooLong", None);
    }
    if body.trim().chars().count() < 5 {
        return reply(p, false, "messaging_errorLayer_bodyTooShort", None);
    }
    if body.chars().count() > 5000 {
        return reply(p, false, "messaging_errorLayer_bodyTooLong", None);
    }
    let me = own.to_lowercase();
    // `None`: the sender
    let mut to: Vec<Option<&Addressee>> = Vec::new();
    for n in &names {
        let other = others.iter().find(|o| o.is(n));
        if n.to_lowercase() != me && other.is_none() {
            log(&format!("   mail: no recipient: {}", quoted(&names)));
            return reply(p, false, "messaging_errorLayer_noRecipient", None);
        }
        to.push(other);
    }
    for o in to.iter().flatten() {
        if o.blacklisted {
            return reply(p, false, "messaging_errorLayer_blacklisted", None);
        }
        if o.blocked {
            return reply(p, false, "messaging_errorLayer_blocked", None);
        }
    }
    let uid = p.user_id().unwrap_or(0);
    let mut extra = Map::new();
    let shown: Vec<&str> = to.iter().map(|o| o.map_or(&*own, |o| &o.name)).collect();
    let ids: Vec<i64> = to.iter().map(|o| o.map_or(uid, |o| o.uid)).collect();
    log(&format!("   mail sent: {subject} -> {}", quoted(&shown)));
    extra.insert("recipients".into(), json!(shown));
    extra.insert("recipient_ids".into(), json!(ids));
    if clan {
        extra.insert(
            "clanTag".into(),
            p.d["pilot"].get("clanTag").cloned().unwrap_or(json!("")),
        );
    }
    let subject = subject.chars().take(50).collect::<String>();
    let body = body.chars().take(5000).collect::<String>();
    let kind = if clan { CLAN } else { USER };
    let sent = add_record(p, now, kind, &subject, &body, &own, uid, &extra, false);
    let (mut out, _) = reply(
        p,
        true,
        "messaging_successLayer_messageSent",
        Some(info(p, &sent, false)),
    );
    let mut letter = Letter {
        kind,
        subject,
        body,
        sender: own,
        sender_id: uid,
        extra,
        to: to.iter().flatten().map(|o| o.name.clone()).collect(),
    };
    letter.to.sort();
    letter.to.dedup();
    if to.contains(&None) {
        out.push(letter.put(p, now));
    }
    (out, Some(letter))
}

/// Another pilot on the server, as a mail's recipient.
#[derive(Clone, Debug, PartialEq)]
pub struct Addressee {
    pub name: String,
    pub uid: i64,
    /// The sender is on their mail blacklist, or blocked in their contacts.
    pub blacklisted: bool,
    pub blocked: bool,
}

impl Addressee {
    /// `sender` by id or name: a guest gets a new id on every join.
    pub fn new(p: &Profile, sender: &str, sender_id: i64) -> Addressee {
        let sender = sender.to_lowercase();
        let rows = |a: &str, b: &str| {
            let v = p.d.get(a).and_then(|m| m.get(b));
            v.and_then(Value::as_array).cloned().unwrap_or_default()
        };
        let id = |x: &Value| x.get("id").and_then(lo_save::hangar::num).unwrap_or(0.0) as i64;
        let named = |x: &Value| {
            let n = x.get("name").unwrap_or(x).as_str().unwrap_or("");
            !n.is_empty() && n.to_lowercase() == sender
        };
        Addressee {
            name: p.d["pilot"]["userName"].as_str().unwrap_or("").to_string(),
            uid: p.user_id().unwrap_or(0),
            blacklisted: rows("mailer", "blacklist")
                .iter()
                .any(|x| id(x) == sender_id || named(x)),
            blocked: rows("contacts", "blocked").iter().any(named),
        }
    }

    fn is(&self, name: &str) -> bool {
        self.name.trim().to_lowercase() == name.trim().to_lowercase()
    }
}

/// A mail on its way to other pilots.
#[derive(Clone, Debug)]
pub struct Letter {
    pub kind: i64,
    pub subject: String,
    pub body: String,
    pub sender: String,
    pub sender_id: i64,
    pub extra: Map<String, Value>,
    /// The names of the pilots that get it.
    pub to: Vec<String>,
}

impl Letter {
    /// Into a mailbox -> the mail icon's message.
    pub fn put(&self, p: &mut Profile, now: f64) -> crate::bundles::Msg {
        open(p, now);
        let got = add_record(
            p,
            now,
            self.kind,
            &self.subject,
            &self.body,
            &self.sender,
            self.sender_id,
            &self.extra,
            true,
        );
        (
            "UserMessageNewCommand".to_string(),
            json!({"userMessageInfoCommand": info(p, &got, true), "unreadCount": unread(p)}),
        )
    }
}

/// `Mail.loot`: the attachments of the messages, claimed through the shop's reward path.
pub fn loot(
    p: &mut Profile,
    ids: &Value,
    reward: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<crate::bundles::Msg>,
    log: &dyn Fn(&str),
) -> Vec<crate::bundles::Msg> {
    let want = ids
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| lo_save::hangar::num(v).map(|n| n as i64))
        .collect::<Vec<_>>();
    // (message id, subject, attachments)
    type Attachment = (String, i64);
    type Claim = (i64, String, Vec<Attachment>);
    let mut rows: Vec<Claim> = Vec::new();
    for r in p.d["mailer"]["incoming"].as_array().into_iter().flatten() {
        let id = r["id"].as_i64().unwrap_or(0);
        let claimed = r
            .get("attachment_claimed")
            .is_none_or(lo_core::settings::truthy);
        if !want.contains(&id) || claimed {
            continue;
        }
        let atts: Vec<(String, i64)> = r["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                Some((
                    a.get(0)?.as_str()?.to_string(),
                    lo_save::hangar::num(a.get(1)?)? as i64,
                ))
            })
            .collect();
        rows.push((id, r["subject"].as_str().unwrap_or("").to_string(), atts));
    }
    let mut msgs = Vec::new();
    let mut done: Vec<i64> = Vec::new();
    for (id, subject, atts) in rows {
        for r in p.d["mailer"]["incoming"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            if r["id"].as_i64() == Some(id) {
                r["attachment_claimed"] = json!(true);
            }
        }
        p.mark_dirty();
        for (loot, n) in &atts {
            msgs.extend(reward(p, loot, *n));
        }
        done.push(id);
        let shown = atts
            .iter()
            .map(|(l, n)| format!("['{l}', {n}]"))
            .collect::<Vec<_>>()
            .join(", ");
        log(&format!("   mail attachments claimed: {subject} [{shown}]"));
    }
    let mut out: Vec<crate::bundles::Msg> =
        vec![("UserMessageLootCommand".to_string(), json!({"ids": done}))];
    out.extend(msgs);
    if let Some(first) = done.first() {
        let pos = p.d["mailer"]["incoming"]
            .as_array()
            .into_iter()
            .flatten()
            .position(|r| r["id"].as_i64() == Some(*first))
            .unwrap_or(0);
        let start = pos / PAGE * PAGE;
        out.push(box_cmd(p, true, Some(&json!(start))));
    }
    out
}

/// `UserMessageGetTargetCommand`: the sending conditions.
pub fn targets() -> crate::bundles::Msg {
    let list: Vec<Value> = [
        (3, "condition_level-seven-gap"),
        (4, "condition_no-pay-user"),
        (5, "condition_no-galaxy-gate"),
        (6, "condition_premium-extension"),
    ]
    .into_iter()
    .map(|(id, m)| json!({"_": "UserMessageTargetInfoCommand", "id": id, "message": m, "used": true}))
    .collect();
    (
        "UserMessageGetTargetCommand".to_string(),
        json!({"commandList": list}),
    )
}

/// `BlackListGetCommand`: the ids and names of the blacklist.
pub fn blacklist_get(p: &Profile) -> crate::bundles::Msg {
    let bl = p.d["mailer"]["blacklist"]
        .as_array()
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let ids: Vec<Value> = bl.iter().map(|x| x["id"].clone()).collect();
    let names: Vec<Value> = bl.iter().map(|x| x["name"].clone()).collect();
    (
        "BlackListGetCommand".to_string(),
        json!({"blackList": ids, "blackNameList": names}),
    )
}

/// Unread messages in the inbox (`unread`).
pub fn unread(p: &Profile) -> usize {
    p.d["mailer"]["incoming"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| lo_save::hangar::num(&r["state"]) == Some(UNREAD as f64))
        .count()
}
