//! Contacts (OpenOrbit's `contacts.py`): the contacts window's list, filters, "block all invitations" and the
//! friend requests, which also change the other pilot's list (`Step`).

use crate::bundles::Msg;
use crate::items::ItemData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub const FRIEND: i64 = 0;
pub const CLAN: i64 = 1;
pub const INCOMING: i64 = 2;
pub const OUTGOING: i64 = 3;
pub const REJECTED: i64 = 4;
pub const BLOCKED: i64 = 5;

pub const CREATE: i64 = 0;
pub const ACCEPT: i64 = 1;
pub const REJECT: i64 = 2;
pub const DELETE_REQUEST: i64 = 3;
pub const REMOVE_FRIEND: i64 = 4;
pub const BLOCK: i64 = 5;
pub const UNBLOCK: i64 = 6;

const LISTS: [(&str, i64); 5] = [
    ("friend", FRIEND),
    ("incoming", INCOMING),
    ("outgoing", OUTGOING),
    ("declined", REJECTED),
    ("blocked", BLOCKED),
];

pub const FILTER: [(&str, bool); 4] = [
    ("showClanMembers", true),
    ("showRequests", true),
    ("showFriends", true),
    ("showBlacklistPlayers", false),
];

/// The client's list: row id, name, `ContactListEntryModule`.
pub type Rows = Vec<(i64, String, Value)>;

/// A pilot of the server, as the player sees them.
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub uid: i64,
    pub name: String,
    pub online: bool,
    pub map: i64,
    pub level: i64,
    pub clan: i64,
    pub tag: String,
    /// Between the clans, from the player's point of view.
    pub relation: i64,
}

/// Who the player's contacts are: those on the server, and the names of their clan's other members.
#[derive(Default)]
pub struct People {
    pub known: Vec<Known>,
    pub clan: Vec<String>,
}

/// What a request means to the other pilot's own list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Asked,
    Accepted,
    Declined,
    Withdrawn,
    Removed,
    Blocked,
}

/// `fake_id`: the row id of a person not on the server.
pub fn fake_id(name: &str) -> i64 {
    1_900_000_000
        + i64::from(lo_save::mutate::pycrc::crc32(
            name.to_lowercase().as_bytes(),
        )) % 100_000_000
}

/// The lists of a profile's `contacts`, completed.
fn registry(contacts: &mut Value) -> &mut Map<String, Value> {
    if !contacts.is_object() {
        *contacts = json!({});
    }
    let r = contacts.as_object_mut().expect("contacts");
    for (k, _) in LISTS {
        r.entry(k.to_string()).or_insert_with(|| json!([]));
    }
    r.entry("invite_block".to_string()).or_insert(json!(false));
    if !r.get("filters").is_some_and(Value::is_object) {
        let filters = FILTER.iter().map(|(k, v)| (k.to_string(), json!(v)));
        r.insert("filters".into(), Value::Object(filters.collect()));
    }
    r
}

fn same(x: &Value, name: &str) -> bool {
    let name = name.to_lowercase();
    x.as_str().is_some_and(|s| s.to_lowercase() == name)
}

/// Is this pilot in one of the lists?
pub fn holds(contacts: &Value, list: &str, name: &str) -> bool {
    let all = contacts[list].as_array().into_iter().flatten();
    all.into_iter().any(|x| same(x, name))
}

/// The names of one of the lists.
pub fn names(contacts: &Value, list: &str) -> Vec<String> {
    let all = contacts[list].as_array().into_iter().flatten();
    all.filter_map(|x| x.as_str().map(str::to_string)).collect()
}

fn add(contacts: &mut Value, list: &str, name: &str) -> bool {
    let r = registry(contacts);
    let Some(all) = r.get_mut(list).and_then(Value::as_array_mut) else {
        return false;
    };
    let new = !all.iter().any(|x| same(x, name));
    if new {
        all.push(json!(name));
    }
    new
}

fn remove(contacts: &mut Value, list: &str, name: &str) -> bool {
    let r = registry(contacts);
    let Some(all) = r.get_mut(list).and_then(Value::as_array_mut) else {
        return false;
    };
    let before = all.len();
    all.retain(|x| !same(x, name));
    all.len() != before
}

fn drop(contacts: &mut Value, lists: &[&str], name: &str) -> bool {
    let gone = lists.iter().filter(|list| remove(contacts, list, name));
    gone.count() > 0
}

/// The names whose rows the list shows: to look for among the pilots of the server.
pub fn wanted(contacts: &Value) -> HashSet<String> {
    let all = LISTS.iter().flat_map(|(list, _)| names(contacts, list));
    all.map(|n| n.to_lowercase()).collect()
}

/// `lines`: the contacts' rows.
pub fn lines(p: &mut Profile, people: &People) -> Rows {
    let r = registry(&mut p.d["contacts"]);
    let mut rows: Vec<(String, String, Vec<i64>)> = Vec::new();
    let mut put = |name: &str, kind: i64| {
        let low = name.to_lowercase();
        match rows.iter_mut().find(|r| r.0 == low) {
            Some(row) => row.2.push(kind),
            None => rows.push((low, name.to_string(), vec![kind])),
        }
    };
    for (list, kind) in LISTS {
        for name in r[list].as_array().into_iter().flatten() {
            if let Some(name) = name.as_str() {
                put(name, kind);
            }
        }
    }
    for name in &people.clan {
        put(name, CLAN);
    }
    let mut out = Rows::new();
    for (low, name, mut kinds) in rows {
        kinds.sort_unstable();
        let known = people.known.iter().find(|k| k.name.to_lowercase() == low);
        let uid = known.map_or_else(|| fake_id(&name), |k| k.uid);
        let kinds = kinds.iter();
        let types: Vec<Value> = kinds
            .map(|t| json!({"_": "ContactListEntryTypeModule", "entryType": t}))
            .collect();
        let shown = known.map_or(&name, |k| &k.name);
        let mut attrs = vec![
            json!({"_": "ContactListEntryAttributeNameModule", "userName": shown}),
            json!({"_": "ContactListEntryAttributeOnlineModule", "online": known.is_some_and(|k| k.online)}),
        ];
        if let Some(k) = known {
            let relation = json!({"_": "ClanRelationModule", "type": k.relation});
            attrs.extend([
                json!({"_": "ContactListEntryAttributeMapModule", "currentMap": k.map}),
                json!({"_": "ContactListEntryAttributeLevelModule", "level": k.level}),
                json!({"_": "ContactListEntryAttributeClanTagModule", "clanTag": k.tag}),
                json!({"_": "ContactListEntryAttributeClanModule", "clanId": k.clan}),
                json!({"_": "ContactListEntryAttributeClanRelationModule", "clanRelation": relation}),
            ]);
        }
        let entry = json!({
            "_": "ContactListEntryModule",
            "typeCommand": {"_": "ContactListEntryTypeCommand", "userId": uid, "contactEntryTypes": types},
            "attributeCommand": {"_": "ContactListEntryAttributeCommand", "userId": uid, "attributes": attrs},
        });
        out.push((uid, name, entry));
    }
    out
}

/// `login_cmd`: `ContactListInitializationCommand` from the profile (in place of the recorded empty list).
pub fn login_cmd(p: &mut Profile, cur: &Rows) -> Msg {
    let (block, filters) = {
        let r = registry(&mut p.d["contacts"]);
        let mut f = Map::new();
        for (k, v) in FILTER {
            f.insert(
                k.to_string(),
                r["filters"]
                    .get(k)
                    .and_then(Value::as_bool)
                    .map_or(json!(v), |b| json!(b)),
            );
        }
        (
            r.get("invite_block").is_some_and(lo_core::settings::truthy),
            Value::Object(f),
        )
    };
    let mut filter = filters;
    filter["_"] = json!("ContactListSettingsModule");
    (
        "ContactListInitializationCommand".to_string(),
        json!({
            "blockInvitations": {"_": "ContactListBlockInvitationsModule", "blockAllInvitations": block},
            "filterSettings": filter,
            "contactsCommand": {
                "_": "ContactListUpdateContactsCommand",
                "contacts": cur.iter().map(|r| &r.2).collect::<Vec<_>>(),
            },
        }),
    )
}

/// `refresh`: the messages that bring the client's list to the profile's (empty when nothing changed, or before the login's list).
pub fn refresh(last: &mut Option<Rows>, cur: Rows) -> Vec<Msg> {
    let Some(old) = last else { return Vec::new() };
    let mut msgs = Vec::new();
    let gone = old.iter().filter(|r| !cur.iter().any(|c| c.0 == r.0));
    let mut gone: Vec<i64> = gone.map(|r| r.0).collect();
    gone.sort_unstable();
    if !gone.is_empty() {
        let f = json!({"contactUserIds": gone});
        msgs.push(("ContactListRemoveContactsCommand".to_string(), f));
    }
    let known = |r: &(i64, String, Value)| old.iter().any(|o| o.0 == r.0 && o.2 == r.2);
    let changed: Vec<&Value> = cur.iter().filter(|r| !known(r)).map(|r| &r.2).collect();
    if !changed.is_empty() {
        let f = json!({"contacts": changed});
        msgs.push(("ContactListUpdateContactsCommand".to_string(), f));
    }
    *last = Some(cur);
    msgs
}

/// `ContactListRequest`: the mail window's contacts tab (pending requests and friends).
pub fn list_cmd(p: &mut Profile, people: &People, f: &Value, last: Option<&Rows>) -> Msg {
    // `LAST.get(uid) or lines(p)`: an empty seen-list falls back to the profile's rows
    let mut rows = match last {
        Some(r) if !r.is_empty() => r.clone(),
        _ => lines(p, people),
    };
    rows.sort_by_key(|r| r.1.to_lowercase());
    let has = |e: &Value, t: i64| {
        e["typeCommand"]["contactEntryTypes"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|x| x["entryType"].as_i64() == Some(t))
    };
    let mut lst = Vec::new();
    for (uid, name, e) in &rows {
        if has(e, INCOMING) {
            lst.push(json!({
                "_": "ContactInvitationInfoCommand", "type": 1, "userId": uid, "userName": name,
                "avatarURL": "",
            }));
        }
    }
    for (uid, name, e) in &rows {
        if has(e, FRIEND) {
            lst.push(json!({
                "_": "ContactFriendInfoCommand", "type": 0, "userId": uid, "userName": name,
                "avatarURL": "",
            }));
        }
    }
    let start = f
        .get("startIndex")
        .and_then(lo_save::hangar::num)
        .unwrap_or(0.0)
        .max(0.0) as usize;
    let total = lst.len();
    let page: Vec<Value> = lst.into_iter().skip(start).take(15).collect();
    (
        "ContactListCommand".to_string(),
        json!({"contactList": page, "total": total, "startIndex": start}),
    )
}

fn stm(items: &ItemData, key: &str, name: Option<&str>) -> Msg {
    let text = match name {
        Some(n) => format!("0|A|STM|{key}|%NAME%|{n}"),
        None => format!("0|A|STM|{key}"),
    };
    let (n, m) = items.legacy(&text);
    (n.to_string(), m)
}

/// The pilot a `ContactRequest` is about: by name, or by their row in the list the client saw last.
pub fn target(f: &Value, last: Option<&Rows>) -> String {
    let name = f["userName"].as_str().unwrap_or("").trim();
    if !name.is_empty() {
        return name.to_string();
    }
    let uid = f.get("userId").and_then(lo_save::hangar::num);
    let mut rows = last.into_iter().flatten();
    let row = rows.find(|r| Some(r.0 as f64) == uid);
    row.map_or_else(String::new, |r| r.1.clone())
}

/// What a request changed in the list of who made it.
#[derive(Default)]
pub struct Done {
    /// The log line, and whether it names the other pilot.
    pub line: Option<&'static str>,
    pub accepted: bool,
    pub changed: bool,
    /// What the other pilot learns.
    pub step: Option<Step>,
}

pub const NOBODY: &str = "msg_grp_inv_err_candidate_nonexistant";

/// A request on the list of the pilot `own`, about `target`; `there`: they are on the server.
pub fn act(c: &mut Value, own: &str, kind: i64, target: &str, there: bool) -> Done {
    registry(c);
    let own = own.to_lowercase() == target.to_lowercase();
    let incoming = holds(c, "incoming", target);
    let mut kind = kind;
    if kind == CREATE {
        let refused = if !there || own {
            Some(NOBODY)
        } else if holds(c, "friend", target) {
            Some("log_msg_err_already_contact")
        } else if holds(c, "outgoing", target) {
            Some("log_msg_err_already_requested")
        } else {
            None
        };
        if refused.is_some() {
            return Done {
                line: refused,
                ..Done::default()
            };
        }
        if incoming {
            // they asked too: it counts as accepted
            kind = ACCEPT;
        }
    }
    let (gone, new, line, step): (&[&str], _, _, _) = match kind {
        CREATE => (
            &["declined"],
            Some("outgoing"),
            Some("log_msg_contact_invite_sent"),
            Some(Step::Asked),
        ),
        ACCEPT if incoming => (
            &["incoming"],
            Some("friend"),
            Some("log_msg_contact_added"),
            Some(Step::Accepted),
        ),
        REJECT if incoming => (&["incoming"], None, None, Some(Step::Declined)),
        DELETE_REQUEST => (&["outgoing", "declined"], None, None, Some(Step::Withdrawn)),
        REMOVE_FRIEND if holds(c, "friend", target) => (
            &["friend"],
            None,
            Some("log_msg_contact_removed"),
            Some(Step::Removed),
        ),
        BLOCK if !target.is_empty() && !own => (
            &["friend", "incoming", "outgoing", "declined"],
            Some("blocked"),
            Some("log_msg_contact_blocked"),
            Some(Step::Blocked),
        ),
        UNBLOCK if holds(c, "blocked", target) => {
            (&["blocked"], None, Some("log_msg_contact_unblocked"), None)
        }
        _ => return Done::default(),
    };
    let mut changed = drop(c, gone, target);
    changed |= new.is_some_and(|list| add(c, list, target));
    Done {
        line,
        accepted: kind == ACCEPT,
        changed,
        step: step.filter(|_| there && !own),
    }
}

/// `ContactRequest` of a player -> the messages before the list's, and what the other pilot learns.
pub fn request(
    items: &ItemData,
    p: &mut Profile,
    f: &Value,
    target: &str,
    there: bool,
) -> (Vec<Msg>, Option<Step>) {
    let own = p.d["pilot"]["userName"].as_str().unwrap_or("").to_string();
    let kind = f.get("contactRequestType").and_then(lo_save::hangar::num);
    let kind = kind.unwrap_or(-1.0) as i64;
    let done = act(&mut p.d["contacts"], &own, kind, target, there);
    if done.changed {
        p.mark_dirty();
    }
    let named = |key: &str| (key != NOBODY).then_some(target);
    let mut out: Vec<Msg> = Vec::new();
    out.extend(done.line.map(|key| stm(items, key, named(key))));
    if done.accepted {
        out.push(("ContactFriendAcceptTipsCommand".to_string(), json!({})));
    }
    (out, done.step)
}

/// The other side of a request, in the list of who it was about; `from`: who made it -> whether the list changed, and the line they read.
pub fn told(contacts: &mut Value, step: Step, from: &str) -> (bool, Option<&'static str>) {
    registry(contacts);
    let mut drop = |lists: &[&str]| drop(contacts, lists, from);
    match step {
        Step::Asked => {
            let deaf = lo_core::settings::truthy(&contacts["invite_block"]);
            let deaf = deaf || holds(contacts, "blocked", from);
            (!deaf && add(contacts, "incoming", from), None)
        }
        Step::Accepted => {
            let changed = drop(&["outgoing", "declined"]);
            let new = add(contacts, "friend", from);
            (changed || new, Some("log_msg_contact_added"))
        }
        Step::Declined => {
            if !drop(&["outgoing"]) {
                return (false, None);
            }
            add(contacts, "declined", from);
            (true, Some("log_msg_contact_declined"))
        }
        Step::Withdrawn => (drop(&["incoming"]), None),
        Step::Removed => (drop(&["friend"]), None),
        Step::Blocked => (drop(&["friend", "incoming", "outgoing"]), None),
    }
}

/// The line another pilot's request writes in the player's log.
pub fn line(items: &ItemData, key: &str, name: &str) -> Msg {
    stm(items, key, Some(name))
}
