//! The chat server (`chat.py`): the client's "AChat" over TCP 7771 — the APlay frame, the binary JSON, the
//! introduction, the Infinicast handshake (`InitConnector`), handler registration and the responses the client waits
//! for. The rooms, whispers and the authentication from the game server come next: until then a connection is
//! answered as if it were not logged in.

use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

pub const PORT: u16 = 7771;
pub const P_JSON: u8 = 0x50;
pub const P_BIN: u8 = 0x53;
pub const P_INTRO: u8 = 0x10;
pub const P_PING: u8 = 0x11;
pub const P_PONG: u8 = 0x12;
pub const T_REQUEST: i64 = 1;
pub const T_RESPONSE: i64 = 2;
pub const T_INIT: i64 = 3;
pub const T_MESSAGE: i64 = 8;
pub const T_REMOVE: i64 = 14;
pub const T_REGISTER: i64 = 15;
pub const T_LISTENING_LIST: i64 = 30;
pub const T_LISTEN_TERMINATE: i64 = 43;
/// At most this many private rooms per player (`ROOM_LIMIT`).
pub const ROOM_LIMIT: usize = 3;
pub const PING_SEC: u64 = 15;
/// The client's bytes at the start of a connection (protocol marker + version).
pub const HANDSHAKE: [u8; 2] = [b'*', 0x01];

// ---------------------------------------------------------------- binary JSON

fn put_text(out: &mut Vec<u8>, s: &str) {
    out.extend((s.len() as i32).to_be_bytes());
    out.extend(s.as_bytes());
}

fn value_bytes(v: &Value, out: &mut Vec<u8>) {
    match v {
        Value::Null => out.push(0),
        Value::Bool(b) => {
            out.push(1);
            out.push(if *b { 2 } else { 1 });
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64()
                && i32::try_from(i).is_ok()
            {
                out.push(3);
                out.extend((i as i32).to_be_bytes());
            } else {
                out.push(8);
                out.extend((n.as_f64().unwrap_or(0.0) as f32).to_be_bytes());
            }
        }
        Value::String(s) => {
            out.push(5);
            put_text(out, s);
        }
        Value::Array(a) => {
            out.push(2);
            out.extend((a.len() as i32).to_be_bytes());
            for x in a {
                value_bytes(x, out);
            }
        }
        Value::Object(o) => {
            out.push(4);
            object_bytes(o, out);
        }
    }
}

fn object_bytes(o: &Map<String, Value>, out: &mut Vec<u8>) {
    out.extend((o.len() as i32).to_be_bytes());
    for (k, v) in o {
        put_text(out, k);
        value_bytes(v, out);
    }
}

/// `write_object`: the client's binary JSON (`'S'` frames).
pub fn write_object(o: &Map<String, Value>) -> Vec<u8> {
    let mut out = Vec::new();
    object_bytes(o, &mut out);
    out
}

fn take_text(b: &[u8], i: &mut usize) -> Option<String> {
    let n = i32::from_be_bytes(b.get(*i..*i + 4)?.try_into().ok()?) as usize;
    *i += 4;
    let s = std::str::from_utf8(b.get(*i..*i + n)?).ok()?.to_string();
    *i += n;
    Some(s)
}

fn read_value(b: &[u8], i: &mut usize) -> Option<Value> {
    let t = *b.get(*i)?;
    *i += 1;
    Some(match t {
        0 => Value::Null,
        1 => {
            let v = *b.get(*i)? == 2;
            *i += 1;
            Value::Bool(v)
        }
        2 => {
            let n = i32::from_be_bytes(b.get(*i..*i + 4)?.try_into().ok()?) as usize;
            *i += 4;
            let mut a = Vec::with_capacity(n);
            for _ in 0..n {
                a.push(read_value(b, i)?);
            }
            Value::Array(a)
        }
        3 => {
            let v = i32::from_be_bytes(b.get(*i..*i + 4)?.try_into().ok()?);
            *i += 4;
            json!(v)
        }
        4 => read_object(b, i)?,
        5 => Value::String(take_text(b, i)?),
        6 => {
            let v = *b.get(*i)?;
            *i += 1;
            json!(v)
        }
        7 => {
            let v = i64::from_be_bytes(b.get(*i..*i + 8)?.try_into().ok()?);
            *i += 8;
            json!(v)
        }
        8 => {
            let v = f32::from_be_bytes(b.get(*i..*i + 4)?.try_into().ok()?);
            *i += 4;
            json!(v)
        }
        _ => return None,
    })
}

/// `read_object`.
pub fn read_object(b: &[u8], i: &mut usize) -> Option<Value> {
    let n = i32::from_be_bytes(b.get(*i..*i + 4)?.try_into().ok()?) as usize;
    *i += 4;
    let mut o = Map::new();
    for _ in 0..n {
        let k = take_text(b, i)?;
        let v = read_value(b, i)?;
        o.insert(k, v);
    }
    Some(Value::Object(o))
}

/// `frame`: a server → client JSON frame.
pub fn frame(obj: &Value) -> Vec<u8> {
    let data = serde_json::to_string(obj).unwrap_or_default();
    let mut out = vec![P_JSON];
    out.extend((data.len() as i32).to_be_bytes());
    out.extend(data.as_bytes());
    out
}

/// `client_frame`: a client → server frame (`'S'` + binary JSON).
pub fn client_frame(o: &Map<String, Value>) -> Vec<u8> {
    let data = write_object(o);
    let mut out = vec![P_BIN];
    out.extend((data.len() as i32).to_be_bytes());
    out.extend(data);
    out
}

/// `intro_frame`: the introduction the client waits for before `InitConnector`.
pub fn intro_frame(address: &str) -> Vec<u8> {
    let mut out = vec![P_INTRO];
    out.extend((address.len() as i32).to_be_bytes());
    out.extend(address.as_bytes());
    out
}

/// `ping_frame`.
pub fn ping_frame(ms: i64) -> Vec<u8> {
    let mut out = vec![P_PING];
    out.extend(12i32.to_be_bytes());
    out.extend(ms.to_be_bytes());
    out.extend(0i32.to_be_bytes());
    out
}

/// The frames read from the stream (`FrameDecoder`): `(type, payload)`.
pub struct FrameDecoder {
    buf: Vec<u8>,
    wait_handshake: bool,
}

impl FrameDecoder {
    pub fn new(handshake: bool) -> FrameDecoder {
        FrameDecoder {
            buf: Vec::new(),
            wait_handshake: handshake,
        }
    }

    pub fn feed(&mut self, data: &[u8]) -> Vec<(u8, Value)> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        if self.wait_handshake {
            if self.buf.len() < HANDSHAKE.len() {
                return out;
            }
            if self.buf.starts_with(&HANDSHAKE) {
                self.buf.drain(..HANDSHAKE.len());
            }
            self.wait_handshake = false;
        }
        while self.buf.len() >= 5 {
            let kind = self.buf[0];
            let n = i32::from_be_bytes(self.buf[1..5].try_into().unwrap());
            if n < 0 || self.buf.len() < 5 + n as usize {
                break;
            }
            let body: Vec<u8> = self.buf[5..5 + n as usize].to_vec();
            self.buf.drain(..5 + n as usize);
            let v = match kind {
                P_BIN => {
                    let mut i = 0;
                    read_object(&body, &mut i).unwrap_or(Value::Null)
                }
                P_JSON => serde_json::from_slice(&body).unwrap_or(Value::Null),
                _ => Value::Null,
            };
            out.push((kind, v));
        }
        out
    }
}

// ---------------------------------------------------------------- server

struct Conn {
    tx: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    handlers: std::collections::HashSet<String>,
    joined: std::collections::HashSet<String>,
    user: Option<Value>,
    lang: Option<String>,
    history: Vec<f64>,
    /// System messages that wait for their room: its type, the text.
    pending: Vec<(String, String)>,
}

type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// Those who read what the players write: the bots.
pub trait Listener: Send + Sync {
    /// A message that went to a room.
    fn room(&self, path: &str, msg: &str, user: &Value);
    /// -> is the recipient, in lowercase, one of them?
    fn whisper(&self, name: &str, msg: &str, user: &Value) -> bool;
    /// What a player who may not write there reads instead.
    fn muted(&self, user: &Value, path: &str, lang: Option<&str>) -> Option<String>;
}

/// The chat server (`Chat` in `chat.py`): the connections, the rooms and the messages.
pub struct Chat {
    conns: Mutex<std::collections::HashMap<String, Conn>>,
    seq: AtomicI64,
    log: Log,
    /// Private rooms: 'private_<name>' -> creator, members and invited players (`rooms`).
    rooms: Mutex<std::collections::HashMap<String, Room>>,
    /// Where the reports go (`chat_reports.jsonl`), when the server binds one.
    report: Option<std::path::PathBuf>,
    listener: std::sync::OnceLock<Arc<dyn Listener>>,
}

struct Room {
    creator: String,
    members: std::collections::HashSet<String>,
    invited: std::collections::HashSet<String>,
}

impl Chat {
    /// From now on it reads the messages; there is only one.
    pub fn listen(&self, listener: Arc<dyn Listener>) {
        let _ = self.listener.set(listener);
    }

    fn log(&self, text: &str) {
        (self.log)(text);
    }

    fn path(ep: &str) -> String {
        format!("/endpoint/{ep}/")
    }

    async fn send(&self, ep: &str, obj: &Value) {
        let conns = self.conns.lock().await;
        if let Some(c) = conns.get(ep) {
            let _ = c.tx.send(frame(obj));
        }
    }

    /// `authenticate`: this player owns the endpoint -> `loggedIn` and the rooms.
    pub async fn authenticate(
        &self,
        ep: &str,
        user: &Value,
        rooms: &[(String, String, String)],
        lang: Option<&str>,
    ) -> bool {
        {
            let mut conns = self.conns.lock().await;
            let Some(c) = conns.get_mut(ep) else {
                self.log(&format!("chat: unknown endpoint {ep}"));
                return false;
            };
            if let Some(u) = &c.user
                && u["id"] != user["id"]
            {
                self.log(&format!(
                    "chat: endpoint {ep} belongs to {}, refused for {}",
                    u["userId"], user["userId"]
                ));
                return false;
            }
            c.user = Some(user.clone());
            c.lang = lang.map(str::to_string);
        }
        let path = Chat::path(ep);
        self.send(
            ep,
            &json!({
                "t": T_MESSAGE,
                "path": format!("{path}serverStatus/"),
                "data": {"type": "loggedIn", "wordFilter": []},
                "endpointObject": {"path": path, "endpoint": ep, "data": {}},
            }),
        )
        .await;
        for (rt, rc, name) in rooms {
            self.join(ep, rt, rc, name).await;
        }
        let list: Vec<&String> = rooms.iter().map(|r| &r.0).collect();
        self.log(&format!(
            "chat: login {} ({ep}), rooms {list:?}",
            user["userId"]
        ));
        true
    }

    /// `join`: the room to the client (`changePredefinedRoom`).
    pub async fn join(&self, ep: &str, room_type: &str, room_class: &str, name: &str) {
        let path = format!("/room/{room_class}/{name}/");
        {
            let mut conns = self.conns.lock().await;
            if let Some(c) = conns.get_mut(ep) {
                c.joined.insert(path.clone());
            }
        }
        let epaths = Chat::path(ep);
        self.send(
            ep,
            &json!({
                "t": T_MESSAGE,
                "path": format!("{epaths}changePredefinedRoom/"),
                "data": {"roomType": room_type, "roomClass": room_class, "newRoomName": name},
                "endpointObject": {"path": epaths, "endpoint": ep, "data": {}},
            }),
        )
        .await;
    }

    /// `broadcast`: the message to those listening to the room (the sender included).
    /// A line from a pilot (or a bot) to everyone in the room.
    pub async fn broadcast(&self, path: &str, msg: &str, ep: &str, user: &Value) -> usize {
        let out = json!({
            "t": T_MESSAGE,
            "path": path,
            "data": {"msg": msg, "sentAt": format!("{}", (lo_core::pytime::now() * 1000.0) as i64)},
            "endpointObject": {"path": Chat::path(ep), "endpoint": ep, "data": user},
        });
        let conns = self.conns.lock().await;
        let mut n = 0;
        for c in conns
            .values()
            .filter(|c| c.user.is_some() && c.handlers.contains(path))
        {
            let _ = c.tx.send(frame(&out));
            n += 1;
        }
        n
    }

    /// `relay`: a player's room message.
    pub async fn relay(&self, ep: &str, path: &str, data: &Value) {
        let (user, lang, member, flood) = {
            let mut conns = self.conns.lock().await;
            let Some(c) = conns.get_mut(ep) else {
                return;
            };
            let member = c.joined.iter().any(|p| path.starts_with(p.as_str()));
            let now = lo_core::pytime::now();
            c.history.retain(|t| now - t < 10.0);
            c.history.push(now);
            (c.user.clone(), c.lang.clone(), member, c.history.len() > 8)
        };
        let Some(user) = user else {
            return;
        };
        if !path.starts_with("/room/") || !member {
            return;
        }
        let msg: String = data["msg"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(500)
            .collect();
        if msg.is_empty() {
            return;
        }
        let start: String = msg.chars().take(60).collect();
        if flood {
            self.log(&format!("chat: flood, dropped {}: {start}", user["userId"]));
            return;
        }
        let listener = self.listener.get();
        if let Some(notice) = listener.and_then(|l| l.muted(&user, path, lang.as_deref())) {
            self.log(&format!("chat: muted, dropped {}: {start}", user["userId"]));
            let room = path.split('/').nth(2).unwrap_or_default();
            self.announcement(&notice, room, user["id"].as_str()).await;
            return;
        }
        self.log(&format!("chat: {path}: {msg}"));
        let n = self.broadcast(path, &msg, ep, &user).await;
        self.log(&format!("chat: relayed to {n}"));
        if let Some(l) = listener {
            l.room(path, &msg, &user);
        }
    }

    /// `whisper`: to the recipient's own `/whisper/<instance>_<name>/` path (case-insensitive).
    pub async fn whisper(&self, ep: &str, path: &str, data: &Value, rid: Option<Value>) {
        let msg: String = data["msg"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(500)
            .collect();
        let want = path.to_lowercase();
        let conns = self.conns.lock().await;
        let mut hits: Vec<(String, String)> = Vec::new();
        for (sep, c) in &*conns {
            if c.user.is_none() || sep == ep {
                continue;
            }
            for p in &c.handlers {
                if p.to_lowercase() == want {
                    hits.push((sep.clone(), p.clone()));
                }
            }
        }
        if hits.is_empty() {
            let room = want
                .trim_start_matches("/whisper/")
                .split_once('_')
                .map_or("", |x| x.1);
            for (sep, c) in &*conns {
                if c.user.is_none() || sep == ep {
                    continue;
                }
                for p in &c.handlers {
                    if p.starts_with("/whisper/")
                        && p.to_lowercase()
                            .trim_start_matches("/whisper/")
                            .split_once('_')
                            .map_or("", |x| x.1)
                            == room
                    {
                        hits.push((sep.clone(), p.clone()));
                    }
                }
            }
        }
        let user = conns.get(ep).and_then(|c| c.user.clone());
        drop(conns);
        let Some(user) = user else {
            self.log(&format!(
                "chat: whisper did not reach its destination {path}"
            ));
            if let Some(rid) = rid {
                self.send(
                    ep,
                    &json!({"t": T_RESPONSE, "requestId": rid, "errorReason": "notFound", "errorMsg": "no listener", "errorPath": path}),
                )
                .await;
            }
            return;
        };
        let name = want.trim_start_matches("/whisper/");
        let name = name.split_once('_').map_or(name, |x| x.1);
        let name = name.trim_end_matches('/');
        let heard = |l: &Arc<dyn Listener>| l.whisper(name, &msg, &user);
        if !msg.is_empty() && hits.is_empty() && self.listener.get().is_some_and(heard) {
            self.log(&format!("chat: whisper -> bot {path}: {msg}"));
            if let Some(rid) = rid {
                self.send(ep, &json!({"t": T_RESPONSE, "requestId": rid}))
                    .await;
            }
            return;
        }
        if msg.is_empty() || hits.is_empty() {
            self.log(&format!(
                "chat: whisper did not reach its destination {path}"
            ));
            if let Some(rid) = rid {
                self.send(
                    ep,
                    &json!({"t": T_RESPONSE, "requestId": rid, "errorReason": "notFound", "errorMsg": "no listener", "errorPath": path}),
                )
                .await;
            }
            return;
        }
        self.log(&format!(
            "chat: whisper {} -> {path}: {msg}",
            user["userId"]
        ));
        let out = json!({
            "t": T_MESSAGE,
            "path": path,
            "data": {"msg": msg, "sentAt": format!("{}", (lo_core::pytime::now() * 1000.0) as i64)},
            "endpointObject": {"path": Chat::path(ep), "endpoint": ep, "data": user},
        });
        for (sep, p) in &hits {
            let mut o = out.clone();
            o["path"] = json!(p);
            let _ = sep;
            self.send(sep, &o).await;
        }
        if let Some(rid) = rid {
            self.send(ep, &json!({"t": T_RESPONSE, "requestId": rid}))
                .await;
        }
    }

    /// A bot whispers to a player -> did it arrive?
    pub async fn bot_whisper(&self, recipient: &str, msg: &str, ep: &str, user: &Value) -> bool {
        let name = format!("{}/", recipient.to_lowercase());
        let msg: String = msg.chars().take(500).collect();
        let conns = self.conns.lock().await;
        let mut arrived = false;
        for c in conns.values().filter(|c| c.user.is_some()) {
            for path in &c.handlers {
                let low = path.to_lowercase();
                let to = low.strip_prefix("/whisper/");
                let to = to.map(|p| p.split_once('_').map_or(p, |x| x.1));
                if to != Some(name.as_str()) {
                    continue;
                }
                let out = json!({
                    "t": T_MESSAGE,
                    "path": path,
                    "data": {"msg": msg, "sentAt": format!("{}", (lo_core::pytime::now() * 1000.0) as i64)},
                    "endpointObject": {"path": Chat::path(ep), "endpoint": ep, "data": user},
                });
                let _ = c.tx.send(frame(&out));
                arrived = true;
            }
        }
        arrived
    }

    // ---------------------------------------------------------------- private rooms and reports

    async fn user_of(&self, ep: &str) -> Option<Value> {
        self.conns.lock().await.get(ep).and_then(|c| c.user.clone())
    }

    async fn logged(&self, ep: &str) -> bool {
        self.conns
            .lock()
            .await
            .get(ep)
            .and_then(|c| c.user.as_ref())
            .is_some()
    }

    /// `request`: the room service (`/roomSvc/usr/...`) and the reports (`<room>/reportUser`).
    pub async fn request(&self, ep: &str, m: &Value) {
        let path = m["path"].as_str().unwrap_or("").to_string();
        let d = m["data"].clone();
        let rid = m.get("requestId").cloned().unwrap_or(json!(0));
        let err: Option<String> = if !self.logged(ep).await {
            Some("user no longer logged in".into())
        } else if path.trim_end_matches('/').ends_with("/reportUser") {
            self.report(ep, &path, &d).await;
            None
        } else {
            let name = d["roomName"].as_str().unwrap_or("").to_string();
            self.log(&format!(
                "chat: request {path} {}",
                &d.to_string()[..d.to_string().len().min(200)]
            ));
            match path.as_str() {
                "/roomSvc/usr/createRoom/" => self.room_create(ep, &name).await,
                "/roomSvc/usr/inviteUser/" => self.room_invite(ep, &name, &d).await,
                "/roomSvc/usr/acceptInvite/" => self.room_join(ep, &name).await,
                "/roomSvc/usr/close/" => self.room_close(ep, &name).await,
                "/roomSvc/usr/removeUser/" => self.room_leave(ep, &name).await,
                _ => Some("unknown request".into()),
            }
        };
        let out = match err {
            Some(e) => json!({
                "t": T_RESPONSE, "requestId": rid, "errorReason": "invalid",
                "errorMsg": e, "errorPath": path,
            }),
            None => json!({"t": T_RESPONSE, "requestId": rid, "data": {"success": true}}),
        };
        self.send(ep, &out).await;
    }

    fn room_path(name: &str) -> String {
        format!("/room/usr/{name}/")
    }

    async fn room_create(&self, ep: &str, name: &str) -> Option<String> {
        let me = self.user_of(ep).await?.get("id")?.as_str()?.to_string();
        if !name.starts_with("private_")
            || name.len() <= "private_".len()
            || name.contains('/')
            || name.contains('<')
            || name.contains('>')
        {
            return Some("invalid room name".into());
        }
        {
            let mut rooms = self.rooms.lock().await;
            if rooms.contains_key(name) {
                return Some("room already exists".into());
            }
            if rooms.values().filter(|r| r.creator == me).count() >= ROOM_LIMIT {
                return Some("no more private rooms allowed".into());
            }
            rooms.insert(
                name.to_string(),
                Room {
                    creator: me.clone(),
                    members: [me].into_iter().collect(),
                    invited: Default::default(),
                },
            );
        }
        self.join(ep, name, "usr", name).await;
        None
    }

    /// Those listening to a path (case-insensitive), with the path they registered.
    async fn listeners_of(&self, ep: &str, want: &str) -> Vec<(String, String)> {
        let conns = self.conns.lock().await;
        let mut hits = Vec::new();
        for (sep, c) in conns.iter() {
            if c.user.is_none() || sep == ep {
                continue;
            }
            for p in &c.handlers {
                if p.eq_ignore_ascii_case(want) {
                    hits.push((sep.clone(), p.clone()));
                }
            }
        }
        if hits.is_empty() {
            // listening under another instance id: the name itself
            let name = want.rsplit_once('_').map_or(want, |x| x.1);
            for (sep, c) in conns.iter() {
                if c.user.is_none() || sep == ep {
                    continue;
                }
                for p in &c.handlers {
                    if p.to_lowercase().starts_with("/userroominvite/")
                        && p.to_lowercase().rsplit_once('_').map_or("", |x| x.1) == name
                    {
                        hits.push((sep.clone(), p.clone()));
                    }
                }
            }
        }
        hits
    }

    async fn room_invite(&self, ep: &str, name: &str, d: &Value) -> Option<String> {
        let me = self.user_of(ep).await?.get("id")?.as_str()?.to_string();
        {
            let rooms = self.rooms.lock().await;
            match rooms.get(name) {
                Some(r) if r.creator == me => {}
                _ => return Some("Not creator of this channel".into()),
            }
        }
        let want = format!(
            "/userroominvite/{}/",
            d["whisperId"].as_str().unwrap_or("").to_lowercase()
        );
        let hits = self.listeners_of(ep, &want).await;
        if hits.is_empty() {
            return Some("user no longer logged in".into());
        }
        let sender = self.user_of(ep).await?;
        for (sep, p) in hits {
            if let Some(uid) = self
                .user_of(&sep)
                .await
                .and_then(|u| u["id"].as_str().map(str::to_string))
                && let Some(r) = self.rooms.lock().await.get_mut(name)
            {
                r.invited.insert(uid);
            }
            let out = json!({
                "t": T_MESSAGE,
                "path": p,
                "data": {"roomName": name, "invitingUserData": sender},
                "endpointObject": {"path": Chat::path(ep), "endpoint": ep, "data": sender},
            });
            self.send(&sep, &out).await;
        }
        None
    }

    async fn room_join(&self, ep: &str, name: &str) -> Option<String> {
        let me = self.user_of(ep).await?.get("id")?.as_str()?.to_string();
        {
            let mut rooms = self.rooms.lock().await;
            let Some(r) = rooms.get_mut(name) else {
                return Some("no playerId found".into());
            };
            if !r.members.contains(&me) && !r.invited.contains(&me) {
                return Some("no playerId found".into());
            }
            r.members.insert(me);
        }
        self.join(ep, name, "usr", name).await;
        None
    }

    async fn room_close(&self, ep: &str, name: &str) -> Option<String> {
        let me = self.user_of(ep).await?.get("id")?.as_str()?.to_string();
        {
            let mut rooms = self.rooms.lock().await;
            match rooms.get(name) {
                Some(r) if r.creator == me => {}
                _ => return Some("Not creator of this channel".into()),
            }
            rooms.remove(name);
        }
        let path = Chat::room_path(name);
        let targets: Vec<String> = {
            let mut conns = self.conns.lock().await;
            let mut t = Vec::new();
            for (sep, c) in conns.iter_mut() {
                if c.handlers.contains(&path) || c.joined.contains(&path) {
                    t.push(sep.clone());
                }
                c.handlers.remove(&path);
                c.joined.remove(&path);
            }
            t
        };
        for sep in targets {
            self.terminate(&sep, &path, "PathDeleted").await;
        }
        None
    }

    async fn room_leave(&self, ep: &str, name: &str) -> Option<String> {
        let me = self.user_of(ep).await?.get("id")?.as_str()?.to_string();
        if let Some(r) = self.rooms.lock().await.get_mut(name) {
            r.members.remove(&me);
        }
        let path = Chat::room_path(name);
        let listening = {
            let mut conns = self.conns.lock().await;
            let listening = conns.get(ep).is_some_and(|c| c.handlers.contains(&path));
            if let Some(c) = conns.get_mut(ep) {
                c.handlers.remove(&path);
                c.joined.remove(&path);
            }
            listening
        };
        if listening {
            self.terminate(ep, &path, "UserRemoved").await;
        }
        None
    }

    /// `terminate`: the room's listening ends (`ListenTerminate`, 43).
    async fn terminate(&self, ep: &str, path: &str, reason: &str) {
        let out = json!({
            "t": T_LISTEN_TERMINATE,
            "data": {"paths": [path], "handlerType": "Message", "reason": reason},
        });
        self.send(ep, &out).await;
    }

    /// `report`: one line in `chat_reports.jsonl`.
    async fn report(&self, ep: &str, path: &str, d: &Value) {
        let Some(file) = &self.report else {
            return;
        };
        let reporter = self
            .user_of(ep)
            .await
            .and_then(|u| u["userId"].as_str().map(str::to_string))
            .unwrap_or_default();
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let row = json!({
            "time": lo_core::pytime::localtime(lo_core::pytime::now() as i64)
                .map_or_else(String::new, |t| t.at.format("%Y-%m-%d %H:%M:%S").to_string()),
            "reporter": reporter,
            "room": path.rsplit_once("/reportUser").map_or(path, |x| x.0),
            "targetUserId": d["targetUserId"].clone(),
            "targetGlobalId": d["targetGlobalId"].clone(),
            "reason": d["reason"].clone(),
            "reasonKey": d["reasonKey"].clone(),
            "message": d["message"].clone(),
        });
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            && std::io::Write::write_all(&mut f, format!("{row}\n").as_bytes()).is_ok()
        {
            self.log(&format!(
                "chat: report {} -> {} ({})",
                d["targetUserId"], d["reasonKey"], d["reason"]
            ));
        }
    }

    /// `update_rooms`: a player joined a clan or group: its rooms to their connections.
    pub async fn update_rooms(&self, rooms: &[(String, String, String)], who: &str) {
        let of = |c: &Conn| c.user.as_ref().is_some_and(|u| u["id"] == *who);
        let conns = self.conns.lock().await;
        let eps: Vec<String> = conns
            .iter()
            .filter(|(_, c)| of(c))
            .map(|(ep, _)| ep.clone())
            .collect();
        drop(conns);
        for ep in eps {
            for (rt, rc, name) in rooms {
                self.join(&ep, rt, rc, name).await;
            }
        }
    }

    /// `room_drop`: a player left a clan or group: no message of its room any more.
    pub async fn room_drop(&self, who: &str, room_class: &str, name: &str) {
        let prefix = format!("/room/{room_class}/{name}/");
        for c in self.conns.lock().await.values_mut() {
            if c.user.as_ref().is_some_and(|u| u["id"] == *who) {
                c.handlers.retain(|p| !p.starts_with(&prefix));
                c.joined.remove(&prefix);
            }
        }
    }

    /// `update_user`: the fields of a logged-in connection (`Chat.update_user`).
    pub async fn update_user(
        &self,
        who: Option<&str>,
        user_id: Option<&str>,
        clan_tag: Option<&str>,
    ) {
        let mut conns = self.conns.lock().await;
        for c in conns.values_mut() {
            let Some(serde_json::Value::Object(u)) = c.user.as_mut() else {
                continue;
            };
            c_user_update(u, who, user_id, clan_tag);
        }
    }

    /// `announcement`: a system message to the rooms of a type (`who`: the player's id, or everyone logged in). To a room whose
    /// handler is not registered yet, right after the login, it goes out once it is.
    pub async fn announcement(&self, text: &str, room_type: &str, who: Option<&str>) {
        let text = text.replace('|', "/");
        for c in self.conns.lock().await.values_mut() {
            let Some(user) = &c.user else { continue };
            if who.is_none_or(|w| user["id"] == w) {
                c.pending.push((room_type.to_string(), text.clone()));
                c.flush();
            }
        }
    }
}

impl Conn {
    /// The system messages whose room listens.
    fn flush(&mut self) {
        let mut later = Vec::new();
        for (room_type, text) in std::mem::take(&mut self.pending) {
            let start = format!("/room/{room_type}/");
            let mut paths = self.handlers.iter().filter(|p| p.starts_with(&start));
            let first = paths.next();
            if first.is_none() {
                later.push((room_type, text));
                continue;
            }
            for path in first.into_iter().chain(paths) {
                let _ = self.tx.send(frame(&json!({
                    "t": T_MESSAGE,
                    "path": path,
                    "data": {
                        "msg": system_message(&text, self.lang.as_deref()),
                        "sentAt": format!("{}", (lo_core::pytime::now() * 1000.0) as i64),
                    },
                    "endpointObject": {
                        "path": "/endpoint/sistem/", "endpoint": "system",
                        "data": {"userId": "System", "id": "0", "globalId": "0", "role": "system"},
                    },
                })));
            }
        }
        let old = later.len().saturating_sub(20);
        self.pending = later.split_off(old);
    }
}

/// The system message's text: the client translates the "dochat.chat.system" key, so the text is put where the key's
/// translation is ("key|old|new|..."); in another language than these two, both are tried.
fn system_message(text: &str, lang: Option<&str>) -> String {
    let words = match lang {
        Some("en") => format!("System|{text}"),
        Some("tr") => format!("Sistem|{text}"),
        _ => format!("System|{text}|Sistem|{text}"),
    };
    format!("dochat.chat.system|{words}")
}

/// The connection's user fields a rename or a clan change updates.
fn c_user_update(
    u: &mut serde_json::Map<String, serde_json::Value>,
    who: Option<&str>,
    user_id: Option<&str>,
    clan_tag: Option<&str>,
) {
    if who.is_some() && who != u.get("id").and_then(serde_json::Value::as_str) {
        return;
    }
    if let Some(n) = user_id {
        u.insert("userId".into(), serde_json::json!(n));
    }
    if let Some(t) = clan_tag {
        u.insert("clanTag".into(), serde_json::json!(t));
    }
}

/// Starts the chat server on `address:port` (0 chooses the port) -> the port and the server, or `None`.
pub async fn start(
    address: &str,
    port: u16,
    log: Log,
    report: Option<std::path::PathBuf>,
) -> Option<(u16, Arc<Chat>)> {
    let listener = match TcpListener::bind((address, port)).await {
        Ok(l) => l,
        Err(e) => {
            log(&format!("chat: {port} could not listen ({e})"));
            return None;
        }
    };
    let real = listener.local_addr().ok().map(|a| a.port()).unwrap_or(port);
    let chat = Arc::new(Chat {
        conns: Mutex::new(std::collections::HashMap::new()),
        seq: AtomicI64::new(0),
        log: log.clone(),
        rooms: Mutex::new(std::collections::HashMap::new()),
        report,
        listener: std::sync::OnceLock::new(),
    });
    log(&format!("chat listening {real}"));
    let pinger = chat.clone();
    tokio::spawn(async move {
        // chat.py's ping_loop sleeps first (the interval's first tick is immediate)
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(PING_SEC)).await;
            let ms = lo_core::pytime::now() as i64 * 1000;
            let conns = pinger.conns.lock().await;
            for c in conns.values() {
                let _ = c.tx.send(ping_frame(ms));
            }
        }
    });
    let s = chat.clone();
    tokio::spawn(async move {
        loop {
            let Ok((sock, addr)) = listener.accept().await else {
                break;
            };
            let seq = s.seq.fetch_add(1, Ordering::SeqCst) + 1;
            let ep = format!(
                "yerel_sohbet_{}_{seq}",
                lo_core::pytime::now() as i64 % 100_000
            );
            s.log(&format!("chat: connection {ep}"));
            let (rd, wr) = sock.into_split();
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
            {
                let mut conns = s.conns.lock().await;
                conns.insert(
                    ep.clone(),
                    Conn {
                        tx: tx.clone(),
                        handlers: std::collections::HashSet::new(),
                        joined: std::collections::HashSet::new(),
                        user: None,
                        lang: None,
                        history: Vec::new(),
                        pending: Vec::new(),
                    },
                );
            }
            let _ = tx.send(intro_frame(&addr.to_string()));
            tokio::spawn(writer(wr, rx));
            let s2 = s.clone();
            tokio::spawn(reader(s2, rd, ep, tx));
        }
    });
    Some((real, chat))
}

async fn writer(
    mut wr: tokio::net::tcp::OwnedWriteHalf,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
) {
    while let Some(data) = rx.recv().await {
        if wr.write_all(&data).await.is_err() {
            break;
        }
    }
}

async fn reader(
    s: Arc<Chat>,
    mut rd: tokio::net::tcp::OwnedReadHalf,
    ep: String,
    tx: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
) {
    let mut dec = FrameDecoder::new(true);
    let mut buf = vec![0u8; 65536];
    loop {
        let n = match rd.read(&mut buf).await {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        for (kind, m) in dec.feed(&buf[..n]) {
            if kind == P_BIN || kind == P_JSON {
                on_message(&s, &ep, &tx, m).await;
            } else if kind != P_PONG {
                s.log(&format!("chat: unknown frame 0x{kind:02x}"));
            }
        }
    }
    s.conns.lock().await.remove(&ep);
    s.log(&format!("chat: connection closed {ep}"));
}

async fn on_message(
    s: &Arc<Chat>,
    ep: &str,
    tx: &tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    m: Value,
) {
    let t = m["t"].as_i64().unwrap_or(0);
    let mut rid = m.get("requestId").cloned();
    let path = m["path"].as_str().unwrap_or("").to_string();
    match t {
        T_INIT => {
            let _ = tx.send(frame(&json!({
                "t": T_INIT,
                "endpointObject": {"path": Chat::path(ep), "endpoint": ep},
                "requestId": rid.unwrap_or(json!(0)),
            })));
            return;
        }
        T_REGISTER => {
            let member = {
                let conns = s.conns.lock().await;
                conns
                    .get(ep)
                    .is_some_and(|c| c.joined.iter().any(|p| path.starts_with(p.as_str())))
            };
            let room = path.starts_with("/room/");
            if m.get("handlerType")
                .and_then(Value::as_str)
                .unwrap_or("Message")
                == "Message"
                && !path.is_empty()
            {
                if room && !member {
                    s.log(&format!(
                        "chat: room not joined, registration ignored {path}"
                    ));
                } else {
                    let mut conns = s.conns.lock().await;
                    if let Some(c) = conns.get_mut(ep) {
                        c.handlers.insert(path.clone());
                    }
                    s.log(&format!("chat: handler {path} on {ep}"));
                }
            }
            if room && rid.is_some() {
                let _ = tx.send(frame(&json!({"t": T_RESPONSE, "requestId": rid.clone()})));
                rid = None;
                if let Some(c) = s.conns.lock().await.get_mut(ep) {
                    c.flush();
                }
            }
        }
        T_REMOVE => {
            let mut conns = s.conns.lock().await;
            if let Some(c) = conns.get_mut(ep) {
                c.handlers.remove(&path);
            }
        }
        T_MESSAGE => {
            if path.starts_with("/whisper/") {
                s.whisper(ep, &path, &m["data"], rid).await;
                return;
            }
            s.relay(ep, &path, &m["data"]).await;
        }
        T_REQUEST => {
            s.request(ep, &m).await;
            return;
        }
        T_LISTENING_LIST if rid.is_some() => {
            let conns = s.conns.lock().await;
            let list: Vec<Value> = conns
                .values()
                .filter(|c| c.user.is_some() && c.handlers.contains(&path))
                .map(|c| json!({"path": path, "endpoint": "", "data": c.user}))
                .collect();
            drop(conns);
            let _ = tx.send(frame(&json!({
                "t": T_RESPONSE, "requestId": rid, "data": {"list": list},
            })));
            return;
        }
        _ => {}
    }
    if let Some(rid) = rid {
        let _ = tx.send(frame(&json!({"t": T_RESPONSE, "requestId": rid})));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_json_matches_python() {
        let o: Map<String, Value> =
            serde_json::from_str(r#"{"t":15,"requestId":7,"path":"/endpoint/a/"}"#).unwrap();
        assert_eq!(
            hex(&write_object(&o)),
            "000000030000000174030000000f0000000972657175657374496403000000070000000470617468050000000c2f656e64706f696e742f612f"
        );
        let o: Map<String, Value> =
            serde_json::from_str(r#"{"a":1,"b":true,"c":null,"d":[1,"x",false],"e":2.5}"#).unwrap();
        assert_eq!(
            hex(&write_object(&o)),
            "000000050000000161030000000100000001620102000000016300000000016402000000030300000001050000000178010100000001650840200000"
        );
    }

    #[test]
    fn frames_match_python() {
        assert_eq!(
            hex(&frame(&json!({"t":3,"requestId":0}))),
            "50000000157b2274223a332c22726571756573744964223a307d"
        );
        assert_eq!(
            hex(&intro_frame("127.0.0.1:1")),
            "100000000b3132372e302e302e313a31"
        );
        assert_eq!(
            hex(&ping_frame(123456)),
            "110000000c000000000001e24000000000"
        );
    }

    #[test]
    fn decoder_reads_the_handshake_and_a_client_frame() {
        let mut o = Map::new();
        o.insert("t".into(), json!(T_INIT));
        o.insert("requestId".into(), json!(1));
        let mut data = HANDSHAKE.to_vec();
        data.extend(client_frame(&o));
        let mut dec = FrameDecoder::new(true);
        let out = dec.feed(&data);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, P_BIN);
        assert_eq!(out[0].1["t"], 3);
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }
}
