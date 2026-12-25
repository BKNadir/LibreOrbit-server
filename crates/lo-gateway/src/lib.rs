//! The remote gateway (`remote_gateway.py`): one HTTP(S) port through which the OpenOrbit client plays on this server from another computer.
//!
//! The web login's pages go through `/web8090/` and `/web80/`, the game and chat streams through WebSockets (`/ws/game`, `/ws/chat`).
//! Connections reach the game server from 127.0.0.1, like an extra client of this computer (`POST /local/add`): the saves stay here.
//! With the Discord sign-in ([`accounts`]) a player sees, plays, renames and deletes only the saves linked to their account.
//! HTTPS: a reverse proxy in front, or a certificate (`cert`, `keyfile`).
//!
//! Settings: the `OO_GATEWAY` environment variable (JSON) or the same names as `--arguments`.
//!
//! Not there yet: the menus' game requests answer "not running" until the game server has its panel channel (`panel_channel.py`), and
//! Auto Mode is not offered until the bots are ported.

pub mod accounts;
mod images;
mod local;
mod menus;
mod saves;
mod stream;

use accounts::{Accounts, Discord, User};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::header::HeaderMap;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use lo_core::Layout;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Version of this API: the client checks it.
const PROTOCOL: i64 = 1;
const BODY_LIMIT: usize = 4 * 1024 * 1024;
const JSON: &str = "application/json; charset=utf-8";

#[derive(Clone, Debug)]
pub struct Config {
    pub port: u16,
    pub address: String,
    /// The game server's management key.
    pub key: String,
    pub password: String,
    pub name: String,
    pub cert: String,
    pub keyfile: String,
    /// The save played on the server's own computer.
    pub main: String,
    /// The address players reach (`https://…`).
    pub url: String,
    pub discord_id: String,
    pub discord_secret: String,
    /// The key of the players' tokens.
    pub secret: String,
    /// Saves a signed-in player may create (0: none).
    pub save_limit: i64,
    pub game: String,
    pub chat: String,
    pub web80: String,
    pub web8090: String,
    pub discord: Discord,
}

impl Default for Config {
    fn default() -> Config {
        let s = String::new;
        Config {
            port: 8443,
            address: "0.0.0.0".into(),
            key: s(),
            password: s(),
            name: "OpenOrbit".into(),
            cert: s(),
            keyfile: s(),
            main: s(),
            url: s(),
            discord_id: s(),
            discord_secret: s(),
            secret: s(),
            save_limit: 1,
            game: "127.0.0.1:8081".into(),
            chat: "127.0.0.1:7771".into(),
            web80: "127.0.0.1:80".into(),
            web8090: "127.0.0.1:8090".into(),
            discord: Discord::default(),
        }
    }
}

impl Config {
    /// `configure`: the `OO_GATEWAY` JSON, then the arguments.
    pub fn read(env: Option<&str>, args: &[String]) -> Result<Config, String> {
        let d: Value = env
            .and_then(|e| serde_json::from_str(e).ok())
            .unwrap_or_default();
        let mut d = d.as_object().cloned().unwrap_or_default();
        for a in args {
            if let Some((k, v)) = a.strip_prefix("--").and_then(|a| a.split_once('=')) {
                d.insert(k.to_string(), json!(v));
            }
        }
        let mut c = Config::default();
        for (k, v) in &d {
            let text = match v {
                Value::Null => continue,
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let bad = || format!("invalid {k}: {text:?}");
            match k.as_str() {
                "port" => c.port = text.parse().map_err(|_| bad())?,
                "save_limit" => c.save_limit = text.parse().map_err(|_| bad())?,
                "address" => c.address = text,
                "key" => c.key = text,
                "password" => c.password = text,
                "name" => c.name = text,
                "cert" => c.cert = text,
                "keyfile" => c.keyfile = text,
                "main" => c.main = text,
                "url" => c.url = text,
                "discord_id" => c.discord_id = text,
                "discord_secret" => c.discord_secret = text,
                "secret" => c.secret = text,
                "game" => c.game = text,
                "chat" => c.chat = text,
                "web80" => c.web80 = text,
                "web8090" => c.web8090 = text,
                _ => {}
            }
        }
        Ok(c)
    }

    /// Is the Discord sign-in on?
    pub fn discord_on(&self) -> bool {
        [
            &self.discord_id,
            &self.discord_secret,
            &self.url,
            &self.secret,
        ]
        .iter()
        .all(|s| !s.is_empty())
    }

    fn redirect_uri(&self) -> String {
        format!("{}/auth/discord/callback", self.url.trim_end_matches('/'))
    }
}

pub struct Gateway {
    pub cfg: Config,
    layout: Layout,
    front: PathBuf,
    logs: PathBuf,
    accounts: Accounts,
    /// Session -> save, joined through this gateway.
    sessions: Mutex<HashMap<String, String>>,
    /// One change of the saves at a time.
    writes: Mutex<()>,
    /// One upload of the images at a time.
    upload: tokio::sync::Mutex<()>,
}

type Body = Full<Bytes>;
/// A status and its JSON.
pub(crate) type Reply = (u16, Value);

/// A refusal the client shows.
pub(crate) fn refused(status: u16, error: &str, message: &str) -> Reply {
    (status, json!({"error": error, "message": message}))
}

fn sign_in_first() -> Reply {
    refused(401, "login", "Sign in with Discord first.")
}

fn not_found() -> Reply {
    refused(404, "path", "Not found.")
}

fn answer(status: u16, kind: &str, data: impl Into<Bytes>) -> Response<Body> {
    Response::builder()
        .status(StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR))
        .header("Content-Type", kind)
        .body(Full::new(data.into()))
        .expect("a valid response")
}

fn answer_json((status, v): Reply) -> Response<Body> {
    answer(status, JSON, v.to_string())
}

fn header<'a>(h: &'a HeaderMap, name: &str) -> &'a str {
    h.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
}

pub(crate) fn text(v: &Value, key: &str) -> String {
    match &v[key] {
        Value::String(s) => s.clone(),
        Value::Null | Value::Bool(false) => String::new(),
        other => other.to_string(),
    }
}

/// Comparison of secrets in constant time.
fn equal(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |n, (x, y)| n | (x ^ y)) == 0
}

pub(crate) fn log(s: &str) {
    println!("{s}");
}

/// The page the browser shows after Discord, in French and English: it is not the client.
fn callback_page(title: &str, body: &str) -> String {
    format!(
        "<!doctype html><meta charset=\"utf-8\"><title>OpenOrbit</title>\n\
         <body style=\"background:#0e1320;color:#e6ebf5;font:16px system-ui,sans-serif;display:grid;place-items:center;height:90vh;text-align:center\">\n\
         <div><h2>{title}</h2><p>{body}</p></div>"
    )
}

async fn body_of(req: Request<Incoming>) -> Result<Bytes, Reply> {
    match Limited::new(req.into_body(), BODY_LIMIT).collect().await {
        Ok(b) => Ok(b.to_bytes()),
        Err(_) => Err(refused(400, "request", "body too large")),
    }
}

/// A request's JSON object (an empty body is an empty object).
async fn json_of(req: Request<Incoming>) -> Result<Value, Reply> {
    let b = body_of(req).await?;
    if b.is_empty() {
        return Ok(json!({}));
    }
    let v: Value =
        serde_json::from_slice(&b).map_err(|e| refused(400, "request", &e.to_string()))?;
    Ok(if v.is_object() { v } else { json!({}) })
}

impl Gateway {
    /// `front`: the panel's interface, whose menus the client shows; `logs`: where the game server writes its channel's key.
    pub fn new(cfg: Config, layout: Layout, front: PathBuf, logs: PathBuf) -> Gateway {
        Gateway {
            cfg,
            layout,
            front,
            logs,
            accounts: Accounts::default(),
            sessions: Mutex::default(),
            writes: Mutex::default(),
            upload: Default::default(),
        }
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The signed-in player (`Authorization: Bearer <token>`).
    fn user(&self, h: &HeaderMap) -> Option<User> {
        let token = header(h, "authorization").strip_prefix("Bearer ")?;
        if !self.cfg.discord_on() {
            return None;
        }
        let now = lo_core::pytime::now();
        let u = accounts::verify(&self.cfg.secret, token, now)?;
        self.accounts.seen(&u, now);
        Some(u)
    }

    fn info(&self) -> Reply {
        let discord = self.cfg.discord_on();
        let v = json!({
            "name": self.cfg.name, "client_version": lo_panel::client_api::SUPPORTED, "protocol": PROTOCOL,
            "password": !self.cfg.password.is_empty(), "plugin": self.plugin_sha(),
            "login": discord.then_some("discord"), "create": if discord { self.cfg.save_limit } else { 0 },
            "images": images::ready(&self.layout.save),
        });
        (200, v)
    }

    fn plugin(&self) -> Option<Vec<u8>> {
        std::fs::read(self.layout.root.join("plugin").join("OpenOrbitPatch.dll")).ok()
    }

    fn plugin_sha(&self) -> String {
        use sha2::Digest;
        self.plugin().map_or(String::new(), |d| {
            let h = sha2::Sha256::digest(d);
            h.iter().map(|b| format!("{b:02x}")).collect()
        })
    }

    /// Discord sent the browser back.
    async fn callback(self: &Arc<Self>, q: &HashMap<String, String>) -> (u16, String) {
        let get = |k: &str| q.get(k).cloned().unwrap_or_default();
        let (state, code) = (get("state"), get("code"));
        if !self.cfg.discord_on() {
            let off = "Discord sign-in is off on this server.";
            return (404, callback_page("OpenOrbit", off));
        }
        let expired = || {
            let t = "Cette connexion a expiré : recommencez depuis le client OpenOrbit.<br>\
                     This sign-in expired: start again from the OpenOrbit client.";
            (400, callback_page("OpenOrbit", t))
        };
        // before asking Discord: a stale or forged state costs nothing
        if !self.accounts.pending(&state, lo_core::pytime::now()) {
            return expired();
        }
        let out = if code.is_empty() {
            Err(Some(get("error"))
                .filter(|e| !e.is_empty())
                .unwrap_or("refused".into()))
        } else {
            let g = self.clone();
            let asked = tokio::task::spawn_blocking(move || {
                let c = &g.cfg;
                accounts::discord_user(
                    &c.discord,
                    &c.discord_id,
                    &c.discord_secret,
                    &c.redirect_uri(),
                    &code,
                )
            });
            asked
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
                .map_err(|e| {
                    log(&format!("remote gateway: Discord sign-in failed: {e}"));
                    "discord".to_string()
                })
        };
        let user = out.clone().ok();
        let now = lo_core::pytime::now();
        if !self.accounts.finish(&state, out, &self.cfg.secret, now) {
            return expired();
        }
        match user {
            Some(u) => {
                log(&format!(
                    "remote gateway: {} signed in with Discord ({})",
                    u.name, u.id
                ));
                let t = "Vous pouvez fermer cette page et revenir au client OpenOrbit.<br>\
                         You can close this page and go back to the OpenOrbit client.";
                (200, callback_page("Connecté / Signed in", t))
            }
            None => {
                let t = "Connexion refusée par Discord. / Discord refused the sign-in.";
                (403, callback_page("OpenOrbit", t))
            }
        }
    }

    /// `POST /api/images`: a player's client sends the game images while the server has none.
    async fn images(self: &Arc<Self>, req: Request<Incoming>) -> Reply {
        let there = || refused(409, "images", "The server already has the game images.");
        if images::ready(&self.layout.save) {
            return there();
        }
        if self.cfg.discord_on() && self.user(req.headers()).is_none() {
            return sign_in_first();
        }
        let size: u64 = header(req.headers(), "content-length").parse().unwrap_or(0);
        if size == 0 || size > images::MAX_UPLOAD {
            let why = if size == 0 {
                "Not a zip file."
            } else {
                "The zip is too large."
            };
            return refused(400, "images", why);
        }
        let _one = self.upload.lock().await;
        if images::ready(&self.layout.save) {
            return there();
        }
        let not_saved = |e: std::io::Error| {
            log(&format!("remote gateway: game images not saved: {e}"));
            refused(500, "images", "The game images could not be saved.")
        };
        let key = accounts::random_key(6);
        let path = self.layout.save.join(format!(".game_images_{key}.zip"));
        let received = receive(req, &path, size).await;
        let out = match received {
            Ok(true) => {
                let (zip, save) = (path.clone(), self.layout.save.clone());
                match tokio::task::spawn_blocking(move || images::install(&zip, &save)).await {
                    Ok(Ok(n)) => {
                        log(&format!(
                            "remote gateway: game images received from a player ({n} files)"
                        ));
                        (200, json!({"ok": true, "files": n}))
                    }
                    Ok(Err(images::Problem::Zip(why))) => refused(400, "images", why),
                    Ok(Err(images::Problem::Disk(e))) => not_saved(e),
                    Err(e) => not_saved(std::io::Error::other(e)),
                }
            }
            Ok(false) => refused(400, "images", "The upload stopped."),
            Err(e) => not_saved(e),
        };
        let _ = tokio::fs::remove_file(&path).await;
        out
    }

    async fn api(self: &Arc<Self>, req: Request<Incoming>, path: &str) -> Result<Reply, Reply> {
        let get = req.method() == Method::GET;
        let post = req.method() == Method::POST;
        let user = self.user(req.headers());
        Ok(match path {
            "/api/info" if get => self.info(),
            "/api/auth/start" if post => {
                if !self.cfg.discord_on() {
                    return Err(refused(
                        404,
                        "login",
                        "Discord sign-in is off on this server.",
                    ));
                }
                let now = lo_core::pytime::now();
                let c = &self.cfg;
                let v = self.accounts.start(&c.discord_id, &c.redirect_uri(), now);
                (200, v)
            }
            "/api/auth/poll" if post => {
                let b = json_of(req).await?;
                match self.accounts.poll(&text(&b, "state")) {
                    Some(v) => (200, v),
                    None => refused(404, "state", "This sign-in expired: start again."),
                }
            }
            "/api/me" if get => match user {
                Some(u) => (200, json!({"user": u.json()})),
                None => sign_in_first(),
            },
            "/api/save/rename" if post => self.rename(&json_of(req).await?, user.as_ref()),
            "/api/save/delete" if post => self.delete(&json_of(req).await?, user.as_ref()),
            "/api/save/create" if post => self.create(&json_of(req).await?, user.as_ref()),
            "/api/images" if post => self.images(req).await,
            "/api/admin/recent" if get => {
                let key = header(req.headers(), "x-key");
                if self.cfg.key.is_empty() || !equal(key, &self.cfg.key) {
                    return Err(refused(403, "key", "Forbidden."));
                }
                let v = json!({"recent": self.accounts.recent(), "discord": self.cfg.discord_on()});
                (200, v)
            }
            "/api/saves" if get => {
                if self.cfg.discord_on() && user.is_none() {
                    return Err(sign_in_first());
                }
                let list = self.saves(user.as_ref());
                (200, json!({"saves": list, "user": user.map(|u| u.json())}))
            }
            "/api/profile" if get => self.profile(&query(&req)),
            "/api/join" if post => self.join(&json_of(req).await?, user.as_ref()).await,
            "/api/leave" if post => self.leave(&json_of(req).await?).await,
            _ => not_found(),
        })
    }

    /// Answers one request.
    async fn handle(self: Arc<Self>, req: Request<Incoming>) -> Response<Body> {
        let path = req.uri().path().to_string();
        let first = path.trim_start_matches('/');
        let (head, rest) = first.split_once('/').unwrap_or((first, ""));
        let web = match head {
            "web8090" => Some(&self.cfg.web8090),
            "web80" => Some(&self.cfg.web80),
            _ => None,
        };
        if let Some(to) = web {
            return self.forward(req, to, rest).await;
        }
        match path.as_str() {
            "/ws/game" => return stream::open(req, &self.cfg.game).await,
            "/ws/chat" => return stream::open(req, &self.cfg.chat).await,
            _ => {}
        }
        if path == "/menus" || path.starts_with("/menus/") {
            return self.menus(req, &path).await;
        }
        if path == "/auth/discord/callback" && req.method() == Method::GET {
            let (status, page) = self.callback(&query(&req)).await;
            return answer(status, "text/html; charset=utf-8", page);
        }
        if path == "/api/plugin" && req.method() == Method::GET {
            return match self.plugin() {
                Some(d) => answer(200, "application/octet-stream", d),
                None => answer_json(refused(404, "plugin", "This server has no client plugin.")),
            };
        }
        answer_json(self.api(req, &path).await.unwrap_or_else(|e| e))
    }
}

/// A request's query, the first value of each name.
pub(crate) fn query<B>(req: &Request<B>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let q = req.uri().query().unwrap_or("");
    for (k, v) in form_urlencoded::parse(q.as_bytes()) {
        out.entry(k.into_owned()).or_insert(v.into_owned());
    }
    out
}

/// An upload to a file -> whether all of it came.
async fn receive(
    req: Request<Incoming>,
    path: &std::path::Path,
    size: u64,
) -> std::io::Result<bool> {
    use tokio::io::AsyncWriteExt;
    let mut out = tokio::fs::File::create(path).await?;
    let mut body = req.into_body();
    let mut got = 0u64;
    while let Some(Ok(frame)) = body.frame().await {
        if let Ok(data) = frame.into_data() {
            got += data.len() as u64;
            if got > size {
                return Ok(false);
            }
            out.write_all(&data).await?;
        }
    }
    out.flush().await?;
    Ok(got == size)
}

/// The certificate the gateway speaks HTTPS with, when it has one.
fn tls(cfg: &Config) -> Result<Option<tokio_rustls::TlsAcceptor>, String> {
    use tokio_rustls::rustls::ServerConfig;
    use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
    if cfg.cert.is_empty() {
        return Ok(None);
    }
    let key = if cfg.keyfile.is_empty() {
        &cfg.cert
    } else {
        &cfg.keyfile
    };
    let bad = |what: &str, e: String| format!("{what}: {e}");
    let certs = CertificateDer::pem_file_iter(&cfg.cert)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|e| bad(&cfg.cert, e.to_string()))?;
    let private = PrivateKeyDer::from_pem_file(key).map_err(|e| bad(key, e.to_string()))?;
    let c = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, private)
        .map_err(|e| e.to_string())?;
    Ok(Some(tokio_rustls::TlsAcceptor::from(Arc::new(c))))
}

async fn connection<S>(g: Arc<Gateway>, sock: S)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let svc = service_fn(move |req| {
        let g = g.clone();
        async move { Ok::<_, std::convert::Infallible>(g.handle(req).await) }
    });
    let _ = hyper::server::conn::http1::Builder::new()
        .serve_connection(TokioIo::new(sock), svc)
        .with_upgrades()
        .await;
}

/// Listens and serves in the background -> the real port.
pub async fn start(g: Arc<Gateway>) -> Result<u16, String> {
    if g.cfg.key.is_empty() {
        return Err("the game server management key is missing (OO_GATEWAY key)".into());
    }
    let tls = tls(&g.cfg)?;
    let listener = tokio::net::TcpListener::bind((g.cfg.address.as_str(), g.cfg.port))
        .await
        .map_err(|e| format!("port {}: {e}", g.cfg.port))?;
    let port = listener.local_addr().map_or(g.cfg.port, |a| a.port());
    log(&format!(
        "remote gateway: {}://{}:{port}",
        if tls.is_some() { "https" } else { "http" },
        g.cfg.address
    ));
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                // out of file descriptors: let some close
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                continue;
            };
            let _ = sock.set_nodelay(true);
            let (g, tls) = (g.clone(), tls.clone());
            tokio::spawn(async move {
                match tls {
                    Some(t) => {
                        let limit = std::time::Duration::from_secs(15);
                        if let Ok(Ok(s)) = tokio::time::timeout(limit, t.accept(sock)).await {
                            connection(g, s).await;
                        }
                    }
                    None => connection(g, sock).await,
                }
            });
        }
    });
    Ok(port)
}
