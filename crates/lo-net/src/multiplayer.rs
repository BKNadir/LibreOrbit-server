//! The friend server (`multiplayer.py`): the guests' accounts and the extra saves of this computer, asked for by HTTP on the game port.
//!
//! The panel starts the game with `--multiplayer` and gives the settings in `OO_MULTIPLAYER` (JSON). A guest's panel sends its save before
//! the client connects (`/misafir/giris`), then takes every new version of it (`/misafir/profil`). The save stays in memory here.

use crate::Game;
use crate::player::{Guest, Kind, LocalPlayer, Player};
use lo_core::pytime::now;
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Read;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// The version of the account upload: must be the same as the guest's panel.
pub const PROTOCOL: i64 = 2;
/// The guests' temporary ids on the server, then those of the extra saves.
const GUEST_IDS: std::ops::Range<i64> = 2_000_000_000..2_100_000_000;
const LOCAL_IDS: std::ops::Range<i64> = 2_100_000_000..2_147_000_000;
const BODY_LIMIT: usize = 8 * 1024 * 1024;
const HEADER_LIMIT: usize = 64 * 1024;
/// Wrong passwords per address before a lock, and its seconds.
const ATTEMPT_LIMIT: u32 = 5;
const LOCK_SEC: f64 = 60.0;
const WAIT_MAX: f64 = 30.0;
/// Not connected and not polling: the save is released after this long.
const IDLE_SEC: f64 = 30.0 * 60.0;
/// The final save of an ended session can still be taken for this long.
const END_SEC: f64 = 120.0;
const LOCAL_MAX: usize = 16;

/// `OO_MULTIPLAYER`.
#[derive(Clone, Debug)]
pub struct Friends {
    pub password: String,
    pub max_count: usize,
    /// The panel's management key.
    pub key: String,
    /// The panel's version, compared by the guest's panel.
    pub code: String,
    pub address: String,
    /// The session key of the server's own player.
    pub local: String,
    pub guests: bool,
}

/// A random secret for a session key.
fn secret() -> String {
    let mut b = [0u8; 24];
    getrandom::getrandom(&mut b).expect("the system's random source");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Comparison of secrets in constant time.
pub(crate) fn equal(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |n, (x, y)| n | (x ^ y)) == 0
}

fn text(v: &Value, key: &str) -> String {
    match &v[key] {
        Value::String(s) => s.clone(),
        Value::Null | Value::Bool(false) => String::new(),
        other => other.to_string(),
    }
}

fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.trim().parse().ok())
}

impl Friends {
    pub fn from_env(raw: Option<String>) -> Friends {
        let d: Value = raw
            .and_then(|r| serde_json::from_str(&r).ok())
            .unwrap_or_default();
        let or =
            |k: &str, other: String| Some(text(&d, k)).filter(|s| !s.is_empty()).unwrap_or(other);
        Friends {
            password: text(&d, "password"),
            max_count: int(&d["max_count"])
                .filter(|n| *n != 0)
                .unwrap_or(4)
                .clamp(1, 16) as usize,
            key: text(&d, "key"),
            code: text(&d, "code"),
            address: or("address", "0.0.0.0".into()),
            local: or("local", secret()),
            guests: d.get("guest").is_none_or(lo_core::settings::truthy),
        }
    }
}

type Reply = (u16, Value);

/// A refusal for the other panel: the English message, plus its template and arguments so that panel can translate it.
fn refused(status: u16, error: &str, template: &str, args: &[Value]) -> Reply {
    let mut message = String::new();
    let mut rest = template;
    for a in args {
        let Some(i) = rest.find('%') else { break };
        message.push_str(&rest[..i]);
        message.push_str(&a.as_str().map_or_else(|| a.to_string(), str::to_string));
        rest = &rest[i + 2..];
    }
    message.push_str(rest);
    (
        status,
        json!({"error": error, "message": message, "text": template, "args": args}),
    )
}

/// Why an uploaded save cannot be played, or `None` (`valid_profile`).
fn save_problem(d: &Value) -> Option<&'static str> {
    if !d.is_object() {
        return Some("the save is not a JSON object");
    }
    if !lo_save::is_current(d)
        || !["pilot", "ship", "position"]
            .iter()
            .all(|k| d[*k].is_object())
    {
        return Some("the save has no pilot, ship or position");
    }
    let name = text(&d["pilot"], "userName");
    if !d["pilot"]["userId"].is_i64() || name.trim().is_empty() {
        return Some("the pilot has no id or name");
    }
    if name.contains('|') {
        return Some("the pilot name contains \"|\"");
    }
    if !["mapId", "x", "y"]
        .iter()
        .all(|k| d["position"][*k].is_number())
    {
        return Some("the position in the save is invalid");
    }
    None
}

fn plain(name: &str) -> String {
    name.trim().to_lowercase()
}

/// Everyone who can play on the server.
pub struct Hub {
    /// The server's own player.
    pub main: Arc<Player>,
    /// The friend server's settings; `None` in single player.
    pub friends: Option<Friends>,
    /// Session key -> guest or extra save.
    others: Mutex<HashMap<String, Arc<Player>>>,
    /// The saves nobody plays, as last read for the Hall of Fame, with their file's time.
    offline: Mutex<HashMap<std::path::PathBuf, (std::time::SystemTime, Profile)>>,
    pub(crate) groups: Mutex<lo_game::group::Groups>,
    /// When each roaming mothership's route began (`event_maps.ROVER`).
    pub(crate) rovers: Mutex<HashMap<String, f64>>,
    /// Address -> (wrong passwords, end of the lock).
    failed: Mutex<HashMap<String, (u32, f64)>>,
    /// The bots' task, when a pack plays.
    pub(crate) bots: Mutex<Option<crate::bots::Orders>>,
    /// The bots' own matches in Team Deathmatch, for the players' lobbies.
    pub(crate) matches: Mutex<lo_game::deathmatch::Rows>,
    /// The same in Sector Control.
    pub(crate) sectors: Mutex<lo_game::deathmatch::Rows>,
    /// The bots of each company that could steal a beacon now; `None` without bots.
    pub(crate) thieves: Mutex<Option<[i64; 3]>>,
    /// The bots as the groups show them, refreshed every second.
    pub(crate) wings: Mutex<Arc<Vec<lo_game::group::Wingman>>>,
    /// What the groups told the bots.
    pub(crate) bot_news: Mutex<Vec<(i64, lo_bots::society::News)>>,
    /// What the players' contact requests mean to the bots, and who made them.
    pub(crate) bot_contacts: Mutex<Vec<(i64, lo_game::contacts::Step, String)>>,
    /// The bots as the clans see them, and what the players' requests changed for them.
    pub(crate) bot_people: Mutex<Arc<Vec<lo_game::clan::Person>>>,
    pub(crate) bot_clans: Mutex<Vec<(String, lo_game::clan::Notice)>>,
    /// The players' letters to bots.
    pub(crate) bot_mail: Mutex<Vec<lo_game::mail::Letter>>,
    /// What bots beside it may talk about: map, place, what.
    pub(crate) sights: Mutex<Vec<(i64, lo_world::Pos, Value)>>,
}

impl Hub {
    pub fn new(main: Arc<Player>, friends: Option<Friends>) -> Hub {
        Hub {
            main,
            friends,
            others: Mutex::default(),
            offline: Mutex::default(),
            groups: Mutex::default(),
            rovers: Mutex::default(),
            failed: Mutex::default(),
            bots: Mutex::default(),
            matches: Mutex::default(),
            sectors: Mutex::default(),
            thieves: Mutex::default(),
            wings: Mutex::default(),
            bot_news: Mutex::default(),
            bot_contacts: Mutex::default(),
            bot_people: Mutex::default(),
            bot_clans: Mutex::default(),
            bot_mail: Mutex::default(),
            sights: Mutex::default(),
        }
    }

    /// The saves nobody plays (`ranks.offline_saves`), read again only when their file changes.
    pub(crate) fn offline_saves(
        &self,
    ) -> MutexGuard<'_, HashMap<std::path::PathBuf, (std::time::SystemTime, Profile)>> {
        let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let mut played: Vec<_> = self
            .players()
            .iter()
            .map(|x| real(&x.lock().path))
            .collect();
        played.push(real(&self.main.lock().path));
        let mut old = self.offline.lock().unwrap_or_else(|e| e.into_inner());
        let mut found = HashMap::new();
        for slot in std::fs::read_dir(self.main.save_dir.join("slots"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let file = slot.path().join("profile.json");
            let Ok(time) = file.metadata().and_then(|m| m.modified()) else {
                continue;
            };
            if played.contains(&real(&file)) {
                continue;
            }
            let kept = old.remove(&file).filter(|k| k.0 == time);
            let read = || {
                let d: Value = serde_json::from_str(&std::fs::read_to_string(&file).ok()?).ok()?;
                d["pilot"]
                    .is_object()
                    .then(|| (time, Profile::from_value(&file, d)))
            };
            if let Some(k) = kept.or_else(read) {
                found.insert(file, k);
            }
        }
        *old = found;
        old
    }

    fn others(&self) -> MutexGuard<'_, HashMap<String, Arc<Player>>> {
        self.others.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The guests and extra saves that can play.
    pub fn players(&self) -> Vec<Arc<Player>> {
        self.others()
            .values()
            .filter(|p| !p.finished())
            .cloned()
            .collect()
    }

    fn guests(&self) -> Vec<Arc<Player>> {
        let mut all = self.players();
        all.retain(|p| matches!(p.kind, Kind::Guest(_)));
        all
    }

    fn named(&self, name: &str) -> bool {
        // an extra save being released keeps its name until its connection closed
        plain(&self.main.name()) == plain(name)
            || self.others().values().any(|p| {
                (!p.finished() || matches!(p.kind, Kind::Local(_)))
                    && plain(&p.name()) == plain(name)
            })
    }

    fn used_ids(&self) -> Vec<i64> {
        std::iter::once(self.main.uid())
            .chain(self.others().values().map(|p| p.uid()))
            .collect()
    }

    /// The player of a `LoginRequest`'s session key (`bind_login`); `None`: refused.
    pub fn find(&self, session: &str, addr: SocketAddr) -> Option<Arc<Player>> {
        let Some(f) = &self.friends else {
            return Some(self.main.clone());
        };
        let here = addr.ip().is_loopback();
        let other = self
            .others()
            .get(session)
            .filter(|p| !p.finished())
            .cloned();
        if let Some(p) = other {
            return (here || matches!(p.kind, Kind::Guest(_))).then_some(p);
        }
        (here && equal(session, &f.local)).then(|| self.main.clone())
    }

    /// `GET /misafir/bilgi`: what a guest's panel shows before joining.
    fn info(&self, f: &Friends) -> Value {
        let guests = self.guests().len();
        let mut names: Vec<String> = std::iter::once(self.main.clone())
            .chain(self.players())
            .filter(|p| p.connected())
            .map(|p| p.name())
            .collect();
        names.sort();
        names.dedup();
        json!({"sunucu": "darkorbit", "protokol": PROTOCOL, "code": f.code, "client": "1.1.120", "pilot": self.main.name(),
               "players": names, "guest": guests, "max_count": f.max_count, "password": !f.password.is_empty(),
               "place": guests < f.max_count})
    }

    fn check_password(&self, f: &Friends, given: &str, ip: &str) -> Option<Reply> {
        if f.password.is_empty() {
            return None;
        }
        let mut failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        let t = now();
        if let Some((_, until)) = failed.get(ip).filter(|x| x.1 > t) {
            let s = json!((until - t + 1.0) as i64);
            return Some(refused(
                429,
                "wait",
                "Too many wrong passwords: try again in %d seconds.",
                &[s],
            ));
        }
        if equal(given, &f.password) {
            failed.remove(ip);
            return None;
        }
        let row = failed.entry(ip.to_string()).or_default();
        row.0 += 1;
        if row.0 >= ATTEMPT_LIMIT {
            *row = (0, t + LOCK_SEC);
            self.main.log(&format!(
                "friends: wrong password limit for {ip}, {LOCK_SEC} s lock"
            ));
        }
        Some(refused(403, "password", "Wrong join password.", &[]))
    }

    /// `POST /misafir/giris`: a guest's save joins the server.
    fn join(&self, f: &Friends, b: &mut Value, ip: &str) -> Reply {
        if int(&b["version"]) != Some(PROTOCOL) {
            return refused(
                409,
                "version",
                "The account upload version differs (server %d): both of you should update the panel.",
                &[json!(PROTOCOL)],
            );
        }
        if let Some(r) = self.check_password(f, &text(b, "password"), ip) {
            return r;
        }
        let key = text(b, "key");
        if key.chars().count() < 16 {
            return refused(400, "key", "The guest key is missing.", &[]);
        }
        let address = text(b, "address");
        for p in self.guests() {
            // logging in again: the latest state on the server continues
            if let Kind::Guest(g) = &p.kind
                && equal(&g.key, &key)
            {
                p.touch();
                *g.ip.lock().unwrap_or_else(|e| e.into_inner()) = ip.to_string();
                if !address.is_empty() {
                    *g.address.lock().unwrap_or_else(|e| e.into_inner()) = address;
                }
                let version = g.published.lock().unwrap_or_else(|e| e.into_inner()).1;
                self.main
                    .log(&format!("guest returned: {} ({ip})", p.name()));
                return (
                    200,
                    json!({"session": g.token, "uid": p.uid(), "version": version, "ongoing": true}),
                );
            }
        }
        let full = || {
            refused(
                503,
                "full",
                "Server full (at most %d guests).",
                &[json!(f.max_count)],
            )
        };
        if self.guests().len() >= f.max_count {
            return full();
        }
        let d = b["profile"].take();
        if let Some(e) = save_problem(&d) {
            return refused(400, "profile", "The save is invalid: %s.", &[json!(e)]);
        }
        let name = text(&d["pilot"], "userName");
        if self.named(&name) {
            return refused(
                409,
                "name",
                "There is already a pilot named \"%s\" on the server: two players with the same name get mixed up in chat, mail, groups \
                 and clans. Change your pilot name and join again.",
                &[json!(name)],
            );
        }
        let used = self.used_ids();
        let uid = loop {
            let mut r = [0u8; 8];
            getrandom::getrandom(&mut r).expect("the system's random source");
            let u = GUEST_IDS.start
                + (u64::from_le_bytes(r) % (GUEST_IDS.end - GUEST_IDS.start) as u64) as i64;
            if !used.contains(&u) {
                break u;
            }
        };
        let mut p = Profile::from_value(self.main.logs.dir().join("guest-not-written.json"), d);
        p.set_temporary_id(uid);
        p.migrate(&self.main.seed(), &self.main.settings);
        let token = secret();
        let guest = Guest {
            token: token.clone(),
            key,
            address: Mutex::new(address),
            ip: Mutex::new(ip.to_string()),
            published: Mutex::new((Value::Null, 0)),
            changed: tokio::sync::Notify::new(),
        };
        let player = Arc::new(Player::new(self.main.shared(), p, Kind::Guest(guest)));
        player.publish(&player.lock());
        {
            // a parallel join of the same pilot may have come first
            let mut all = self.others();
            let guests = all
                .values()
                .filter(|p| !p.finished() && matches!(p.kind, Kind::Guest(_)));
            if guests.clone().count() >= f.max_count
                || guests.clone().any(|p| plain(&p.name()) == plain(&name))
            {
                return refused(
                    409,
                    "busy",
                    "Another join was in progress: join again.",
                    &[],
                );
            }
            all.insert(token.clone(), player);
        }
        self.main.log(&format!(
            "guest joined: {name} ({ip}), id on the server {uid}"
        ));
        (
            200,
            json!({"session": token, "uid": uid, "version": 1, "ongoing": false}),
        )
    }

    fn guest(&self, session: &str, key: &str) -> Option<Arc<Player>> {
        self.others()
            .get(session)
            .filter(|p| matches!(&p.kind, Kind::Guest(g) if equal(&g.key, key)))
            .cloned()
    }

    /// `GET /misafir/profil`: waits until a version newer than the guest's arrives or the time runs out.
    async fn poll(&self, q: &HashMap<String, String>) -> Reply {
        let arg = |k: &str| q.get(k).map_or("", String::as_str);
        let Some(p) = self.guest(arg("session"), arg("key")) else {
            return no_session();
        };
        let Kind::Guest(g) = &p.kind else {
            return no_session();
        };
        let number = |k: &str| {
            Some(arg(k))
                .filter(|s| !s.is_empty())
                .unwrap_or("0")
                .parse::<f64>()
        };
        let (Ok(have), Ok(wait)) = (number("version"), number("wait")) else {
            return (400, json!({"error": "request"}));
        };
        let have = have as i64;
        let end = tokio::time::Instant::now() + Duration::from_secs_f64(wait.clamp(0.0, WAIT_MAX));
        loop {
            let news = g.changed.notified();
            tokio::pin!(news);
            news.as_mut().enable();
            let version = g.published.lock().unwrap_or_else(|e| e.into_inner()).1;
            if version > have || p.finished() || tokio::time::timeout_at(end, news).await.is_err() {
                break;
            }
        }
        p.touch();
        let last = g.published.lock().unwrap_or_else(|e| e.into_inner());
        let mut out =
            json!({"version": last.1, "connected": p.connected(), "finished": p.finished()});
        if last.1 > have {
            out["profile"] = last.0.clone();
        }
        (200, out)
    }

    /// Ends a guest's session or releases an extra save: the connection closes, then the final state is saved.
    async fn finish(&self, p: &Arc<Player>, reason: &str) {
        p.end();
        p.hand_over();
        let closed = tokio::time::timeout(Duration::from_secs(5), p.seat.lock()).await;
        p.lock().mark_dirty();
        p.save_profile();
        if let Kind::Guest(g) = &p.kind {
            g.changed.notify_waiters();
        }
        if let Kind::Local(l) = &p.kind {
            self.others().remove(&l.token);
        }
        drop(closed);
        let what = if matches!(p.kind, Kind::Guest(_)) {
            "guest session ended"
        } else {
            "extra player released"
        };
        self.main.log(&format!("{what} ({reason}): {}", p.name()));
    }

    /// `POST /local/add`: an extra save of this computer.
    fn add_local(&self, b: &Value) -> Reply {
        let (save, route) = (text(b, "record"), text(b, "route"));
        let path = Path::new(&route);
        let named = !save.is_empty()
            && save.len() <= 40
            && save
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_');
        if !named || path.file_name().is_none_or(|n| n != "profile.json") || !path.is_file() {
            return refused(400, "record", "Save not found.", &[]);
        }
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let file = real(path);
        if !file.starts_with(real(&self.main.save_dir.join("slots"))) {
            return refused(400, "record", "The save is not in the saves folder.", &[]);
        }
        if file == real(&self.main.lock().path) {
            return refused(409, "main", "This save is open in the main client.", &[]);
        }
        let same = |p: &&Arc<Player>| matches!(&p.kind, Kind::Local(l) if real(Path::new(&l.route)) == file);
        let old = self.others().values().find(same).cloned();
        if let Some(p) = old {
            if p.finished() {
                return refused(
                    409,
                    "closing",
                    "This save's previous client is closing: try again in a few seconds.",
                    &[],
                );
            }
            p.touch();
            let token = match &p.kind {
                Kind::Local(l) => l.token.clone(),
                _ => String::new(),
            };
            return (
                200,
                json!({"session": token, "uid": p.uid(), "ongoing": true}),
            );
        }
        if self
            .players()
            .iter()
            .filter(|p| matches!(p.kind, Kind::Local(_)))
            .count()
            >= LOCAL_MAX
        {
            return refused(
                503,
                "full",
                "At most %d extra clients can be open on the server.",
                &[json!(LOCAL_MAX)],
            );
        }
        let mut p = match Profile::load(path, &self.main.seed(), &self.main.settings) {
            Ok(p) => p,
            Err(e) => {
                return refused(
                    400,
                    "profile",
                    "The save could not be read: %s",
                    &[json!(e.to_string())],
                );
            }
        };
        if let Some(e) = save_problem(&p.d) {
            return refused(400, "profile", "The save is invalid: %s.", &[json!(e)]);
        }
        let name = text(&p.d["pilot"], "userName");
        if self.named(&name) {
            return refused(
                409,
                "name",
                "There is already a pilot named \"%s\" on the server: two players with the same name get mixed up in chat, mail and \
                 groups. Change this save's pilot name.",
                &[json!(name)],
            );
        }
        let used = self.used_ids();
        if p.user_id().is_some_and(|u| used.contains(&u)) {
            // a stable temporary id per save, in memory only
            let n = LOCAL_IDS.end - LOCAL_IDS.start;
            let mut u = i64::from(crc32fast::hash(save.as_bytes())) % n;
            while used.contains(&(LOCAL_IDS.start + u)) {
                u = (u + 1) % n;
            }
            p.set_temporary_id(LOCAL_IDS.start + u);
        }
        let token = secret();
        let kind = Kind::Local(LocalPlayer {
            token: token.clone(),
            save: save.clone(),
            route,
        });
        let p = Arc::new(Player::new(self.main.shared(), p, kind));
        let uid = p.uid();
        self.others().insert(token.clone(), p);
        self.main.log(&format!(
            "extra player: {name} (save {save}), id on the server {uid}"
        ));
        (200, json!({"session": token, "uid": uid, "ongoing": false}))
    }

    /// Players away for a long time are let go, the saves of ended sessions are dropped (`tick`).
    pub async fn tick(&self) {
        let t = now();
        let last = |p: &Arc<Player>| p.presence.lock().unwrap_or_else(|e| e.into_inner()).last;
        for p in self.players() {
            if !p.connected() && t - last(&p) > IDLE_SEC {
                self.finish(&p, "not connected for a long time").await;
            }
        }
        self.others().retain(|_, p| {
            let ended = p.presence.lock().unwrap_or_else(|e| e.into_inner()).ended;
            ended.is_none_or(|e| t - e <= END_SEC)
        });
    }

    /// The server stops: the last saves are written and given to the panels that wait for them.
    pub async fn shutdown(&self) {
        let mut guests = false;
        for p in self.players() {
            p.lock().mark_dirty();
            p.save_profile();
            p.end();
            if let Kind::Guest(g) = &p.kind {
                g.changed.notify_waiters();
                guests = true;
            }
        }
        if guests {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }

    async fn answer(&self, f: &Friends, r: Request, ip: &str, here: bool) -> Reply {
        let mut b = if r.post {
            let body = if r.body.is_empty() {
                b"{}"
            } else {
                r.body.as_slice()
            };
            match serde_json::from_slice::<Value>(body) {
                Ok(v) if v.is_object() => v,
                _ => return (400, json!({"error": "json"})),
            }
        } else {
            json!({})
        };
        let managed = here && !f.key.is_empty() && equal(&text(&b, "key"), &f.key);
        if r.path.starts_with("/misafir/") && !f.guests {
            return refused(403, "off", "This server does not accept guests.", &[]);
        }
        let session = text(&b, "session");
        match (r.path.as_str(), r.post) {
            ("/local/add", true) if managed => self.add_local(&b),
            ("/local/remove", true) if managed => {
                let p = self.others().get(&session).cloned();
                match p.filter(|p| matches!(p.kind, Kind::Local(_))) {
                    Some(p) => {
                        self.finish(&p, "client closed").await;
                        (200, json!({"done": true}))
                    }
                    None => refused(
                        404,
                        "session",
                        "There is no such extra player on this server.",
                        &[],
                    ),
                }
            }
            ("/local/session", _) if here => {
                let p = r
                    .query
                    .get("session")
                    .and_then(|s| self.others().get(s).cloned());
                match p
                    .as_ref()
                    .filter(|p| !p.finished())
                    .map(|p| (p.uid(), &p.kind))
                {
                    Some((uid, Kind::Local(l))) => {
                        (200, json!({"uid": uid, "route": l.route, "record": l.save}))
                    }
                    _ => (404, json!({"error": "session"})),
                }
            }
            ("/misafir/bilgi", _) => (200, self.info(f)),
            ("/misafir/giris", true) => self.join(f, &mut b, ip),
            ("/misafir/profil", _) => self.poll(&r.query).await,
            ("/misafir/cikis", true) => {
                let Some(p) = self.guest(&session, &text(&b, "key")) else {
                    return no_session();
                };
                if !p.finished() {
                    self.finish(&p, "guest left").await;
                }
                let Kind::Guest(g) = &p.kind else {
                    return no_session();
                };
                let last = g.published.lock().unwrap_or_else(|e| e.into_inner());
                (
                    200,
                    json!({"version": last.1, "profile": last.0, "finished": true}),
                )
            }
            ("/yonetim/kick", true) if managed => {
                // the panel knows the first characters of the session key only
                let p = self.guests().into_iter().find(
                    |p| matches!(&p.kind, Kind::Guest(g) if !session.is_empty() && g.token.starts_with(&session)),
                );
                match p {
                    Some(p) => {
                        self.finish(&p, "removed by the server").await;
                        (200, json!({"done": true}))
                    }
                    None => (404, json!({"error": "session"})),
                }
            }
            _ => (404, json!({"error": "none"})),
        }
    }

    /// An HTTP request on the game port.
    pub async fn http(&self, mut sock: TcpStream, addr: SocketAddr) {
        let Some(f) = &self.friends else { return };
        let limit = Duration::from_secs_f64(WAIT_MAX + 15.0);
        let Ok(Some(r)) = tokio::time::timeout(limit, read_request(&mut sock)).await else {
            return;
        };
        let ip = addr.ip().to_canonical();
        let (post, path, gz) = (r.post, r.path.clone(), r.gzip);
        let (code, out) = self.answer(f, r, &ip.to_string(), ip.is_loopback()).await;
        if path != "/misafir/profil" && path != "/local/session" {
            let method = if post { "POST" } else { "GET" };
            self.main
                .log(&format!("friends: {method} {path} <- {ip} -> {code}"));
        }
        let _ = sock.write_all(&response(code, &out, gz)).await;
        let _ = sock.shutdown().await;
    }
}

fn no_session() -> Reply {
    refused(
        404,
        "session",
        "There is no such guest session on this server.",
        &[],
    )
}

struct Request {
    post: bool,
    path: String,
    query: HashMap<String, String>,
    gzip: bool,
    body: Vec<u8>,
}

/// A request's first line and headers, with the bytes of the body already read.
pub(crate) struct Head {
    pub post: bool,
    pub path: String,
    pub query: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    start: Vec<u8>,
}

pub(crate) async fn read_head(sock: &mut TcpStream) -> Option<Head> {
    let mut buf = Vec::new();
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > HEADER_LIMIT || sock.read_buf(&mut buf).await.ok()? == 0 {
            return None;
        }
    };
    let text = String::from_utf8_lossy(&buf[..end]).into_owned();
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?, first.next()?);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Some(Head {
        post: method == "POST",
        path: path.to_string(),
        query: form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect(),
        headers: lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
            .collect(),
        start: buf.split_off(end + 4),
    })
}

pub(crate) async fn read_body(sock: &mut TcpStream, head: Head) -> Option<Vec<u8>> {
    let n = head
        .headers
        .get("content-length")
        .map_or(Ok(0), |n| n.parse::<usize>())
        .ok()?;
    if n > BODY_LIMIT {
        return None;
    }
    let mut body = head.start;
    while body.len() < n {
        if sock.read_buf(&mut body).await.ok()? == 0 {
            return None;
        }
    }
    Some(body)
}

async fn read_request(sock: &mut TcpStream) -> Option<Request> {
    let mut head = read_head(sock).await?;
    let (post, path) = (head.post, std::mem::take(&mut head.path));
    let query = std::mem::take(&mut head.query);
    let has = |k: &str| head.headers.get(k).cloned().unwrap_or_default();
    let (packed, gzip) = (
        has("content-encoding") == "gzip",
        has("accept-encoding").contains("gzip"),
    );
    let mut body = read_body(sock, head).await?;
    if packed && !body.is_empty() {
        // read with a limit: a small body can hold a huge one
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(body.as_slice())
            .take(BODY_LIMIT as u64 + 1)
            .read_to_end(&mut out)
            .ok()?;
        if out.len() > BODY_LIMIT {
            return None;
        }
        body = out;
    }
    Some(Request {
        post,
        path,
        query,
        gzip,
        body,
    })
}

pub(crate) fn response(code: u16, out: &Value, gz: bool) -> Vec<u8> {
    let mut data = out.to_string().into_bytes();
    let mut extra = "";
    if gz && data.len() > 2048 {
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        if std::io::Write::write_all(&mut z, &data).is_ok()
            && let Ok(small) = z.finish()
        {
            data = small;
            extra = "Content-Encoding: gzip\r\n";
        }
    }
    let status = match code {
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        500 => "Internal Server Error",
        429 => "Too Many Requests",
        503 => "Service Unavailable",
        _ => "OK",
    };
    let mut r = format!(
        "HTTP/1.1 {code} {status}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\
         X-DarkOrbit: arkadas\r\n\r\n",
        data.len()
    )
    .into_bytes();
    r.extend(data);
    r
}

/// Whether a new connection speaks HTTP (a game client's first packet starts with a length).
pub async fn is_http(sock: &TcpStream) -> Option<bool> {
    let mut first = [0u8; 4];
    let end = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        match tokio::time::timeout_at(end, sock.peek(&mut first)).await {
            Ok(Ok(4)) => return Some([b"GET ", b"POST", b"HEAD"].contains(&&first)),
            Ok(Ok(n)) if n > 0 => tokio::time::sleep(Duration::from_millis(50)).await,
            _ => return None,
        }
    }
}

/// TCP keepalive on a game connection: a guest gone without closing (Wi-Fi, sleep) does not leave a ship on the map.
pub fn keepalive(sock: &TcpStream) {
    let k = socket2::TcpKeepalive::new()
        .with_time(Duration::from_secs(60))
        .with_interval(Duration::from_secs(10));
    let _ = socket2::SockRef::from(sock).set_tcp_keepalive(&k);
}

impl Game {
    /// The new-profile seed of the login template.
    pub fn seed(&self) -> Value {
        self.templates
            .entry
            .get("seed")
            .cloned()
            .unwrap_or(Value::Null)
    }
}
