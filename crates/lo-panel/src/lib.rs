//! The admin panel's web server (`panel.py`, first part): it serves the panel's interface from the local copy of
//! OpenOrbit's front (`frontend/openorbit/`) and answers `/api/ping`. The rest of the panel's API (the 148 endpoints)
//! comes next; an unknown `/api/...` path answers 404 so the interface can report it.

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::CONTENT_TYPE;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub use saves_api::hold;

mod assembly_api;
mod calendar_api;
pub mod client_api;
mod editor_api;
mod editor_ops;
mod editor_view;
mod events_api;
mod friend_api;
mod game_api;
mod item_info;
mod live_api;
mod manage_api;
mod ports_api;
pub mod saves_api;
mod seasons_api;
mod settings_api;
mod shop_api;
mod stations_api;
mod status_api;
mod supporters_api;
mod world_patch;
mod worlds_api;

/// The panel's port (`panel.py`'s `PORT`).
pub const PORT: u16 = 8077;
/// The panel's version (`panel.py`'s `VERSION`).
pub const VERSION: &str = "1.0";

#[derive(Clone)]
pub struct Panel {
    front: Arc<PathBuf>,
    /// The save folder (`OO_SAVE_DIR`, otherwise `<root>/save`) and the installation root.
    save: Arc<PathBuf>,
    root: Arc<PathBuf>,
    /// The log folder (`OO_LOG_DIR`, otherwise `<root>/logs`).
    logs: Arc<PathBuf>,
    /// The real port, once bound (`/api/about`).
    port: Arc<std::sync::atomic::AtomicU16>,
    /// The page's token (`panel.py`'s `TOKEN`), put into `index.html` in place of `{{BELIRTEC}}`.
    token: Arc<String>,
    /// When the panel opened (`/api/status` `uptime_sec`).
    opened: std::time::Instant,
}

pub fn mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        _ => "application/octet-stream",
    }
}

/// A request path -> the file under the front folder, or `None` for a path that climbs out of it.
pub fn safe_path(front: &Path, url: &str) -> Option<PathBuf> {
    let rel = url.split('?').next().unwrap_or("").trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    let p = Path::new(rel);
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(front.join(p))
}

impl Panel {
    pub fn new(front: impl Into<PathBuf>) -> Panel {
        let mut bytes = [0u8; 16];
        if getrandom::getrandom(&mut bytes).is_err() {
            // no system randomness: the time and the process id still make a token no other page knows
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            bytes.copy_from_slice(&now.to_le_bytes()[..16]);
        }
        let token = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let front = front.into();
        let root = std::env::var_os("LO_ROOT")
            .map(PathBuf::from)
            .or_else(|| front.parent().and_then(|p| p.parent()).map(PathBuf::from))
            .unwrap_or_else(|| front.clone());
        let save = std::env::var_os("OO_SAVE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("save"));
        let logs = std::env::var_os("OO_LOG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("logs"));
        Panel {
            front: Arc::new(front),
            save: Arc::new(save),
            root: Arc::new(root),
            logs: Arc::new(logs),
            port: Arc::new(std::sync::atomic::AtomicU16::new(0)),
            token: Arc::new(token),
            opened: std::time::Instant::now(),
        }
    }

    /// `open_folder` validates the folder and creates the saves/logs ones; the Rust panel has no native file
    /// manager to open (the browser is the window), so it only answers.
    fn open_folder(
        &self,
        layout: &lo_core::Layout,
        logs: &Path,
        body: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let what = body.get("what").and_then(|v| v.as_str()).unwrap_or("");
        let slot = || -> Result<(), String> {
            let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
            if !crate::saves_api::slots(layout).iter().any(|s| s == id) {
                return Err("Save not found.".into());
            }
            Ok(())
        };
        match what {
            "record" => {
                slot()?;
                if let Some(id) = body.get("id").and_then(|v| v.as_str()) {
                    let _ = std::fs::create_dir_all(layout.slot_dir(id));
                }
            }
            "backup" => {
                slot()?;
                if let Some(id) = body.get("id").and_then(|v| v.as_str()) {
                    let _ = std::fs::create_dir_all(layout.slot_dir(id).join("backups"));
                }
            }
            "project" | "client" | "server" => {
                if !layout.root.is_dir() {
                    return Err("Folder doesn't exist.".into());
                }
            }
            "saves" => {
                let _ = std::fs::create_dir_all(layout.slots());
            }
            "logs" => {
                let _ = std::fs::create_dir_all(logs);
            }
            _ => return Err("Unknown folder.".into()),
        }
        Ok(serde_json::json!({}))
    }

    /// This panel's save layout (`OO_SAVE_DIR` and the installation root), for the settings endpoints.
    fn layout(&self) -> lo_core::Layout {
        let mut layout = lo_core::Layout::at(&*self.root);
        layout.save = (*self.save).clone();
        layout
    }

    async fn handle(&self, req: Request<Incoming>) -> Response<Full<Bytes>> {
        let path = req.uri().path().to_string();
        let reply = |status: StatusCode, ctype: &str, body: Vec<u8>| {
            Response::builder()
                .status(status)
                .header(CONTENT_TYPE, ctype)
                .header("Cache-Control", "no-store")
                .header("Connection", "close")
                .body(Full::new(Bytes::from(body)))
                .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
        };
        if !matches!(*req.method(), Method::GET | Method::HEAD | Method::POST) {
            return reply(StatusCode::METHOD_NOT_ALLOWED, "text/plain", Vec::new());
        }
        if path == "/api/ping" {
            // panel.py: {'panel': 'darkorbit', 'version': VERSION, 'pid': os.getpid()}
            let body = serde_json::json!({
                "panel": "darkorbit",
                "version": VERSION,
                "pid": std::process::id(),
            });
            return reply(
                StatusCode::OK,
                "application/json; charset=utf-8",
                body.to_string().into_bytes(),
            );
        }
        // `panel.py` answers these without a token: `/api/show` opens the window and `/api/closed` records the page
        // closing. The Rust panel has no native window (the browser is the window): both only answer `{}`.
        if (path == "/api/show" || path == "/api/closed") && req.method() == Method::POST {
            if let Some(origin) = req.headers().get("origin").and_then(|v| v.to_str().ok()) {
                let host = req
                    .headers()
                    .get("host")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if origin != format!("http://{host}") {
                    return reply(
                        StatusCode::FORBIDDEN,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": "host"})
                            .to_string()
                            .into_bytes(),
                    );
                }
            }
            return reply(
                StatusCode::OK,
                "application/json; charset=utf-8",
                b"{}".to_vec(),
            );
        }
        if path.starts_with("/api/") {
            // panel.py: every API request carries the page's token
            let token_ok = req
                .headers()
                .get("x-panel-token")
                .and_then(|v| v.to_str().ok())
                == Some(self.token.as_str());
            if !token_ok {
                return reply(
                    StatusCode::FORBIDDEN,
                    "application/json; charset=utf-8",
                    serde_json::json!({"error": "Invalid token: reopen the panel."})
                        .to_string()
                        .into_bytes(),
                );
            }
            if req.method() == Method::POST {
                // another site's page may not use the token-free routes either (`do_POST`'s Origin check)
                if let Some(origin) = req.headers().get("origin").and_then(|v| v.to_str().ok()) {
                    let host = req
                        .headers()
                        .get("host")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if origin != format!("http://{host}") {
                        return reply(
                            StatusCode::FORBIDDEN,
                            "application/json; charset=utf-8",
                            serde_json::json!({"error": "host"})
                                .to_string()
                                .into_bytes(),
                        );
                    }
                }
                let body = req
                    .into_body()
                    .collect()
                    .await
                    .map(|b| b.to_bytes())
                    .unwrap_or_default();
                let b: serde_json::Value = if body.is_empty() {
                    serde_json::json!({})
                } else {
                    match serde_json::from_slice(&body) {
                        Ok(v) => v,
                        Err(_) => {
                            return reply(
                                StatusCode::BAD_REQUEST,
                                "application/json; charset=utf-8",
                                serde_json::json!({"error": "Not JSON"})
                                    .to_string()
                                    .into_bytes(),
                            );
                        }
                    }
                };
                if path == "/api/log/clear" {
                    let name = b.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    return match clear_log(&self.logs, name) {
                        Ok(()) => reply(
                            StatusCode::OK,
                            "application/json; charset=utf-8",
                            b"{}".to_vec(),
                        ),
                        Err(e) => reply(
                            StatusCode::BAD_REQUEST,
                            "application/json; charset=utf-8",
                            serde_json::json!({"error": e}).to_string().into_bytes(),
                        ),
                    };
                }
                let layout = self.layout();
                let result = match path.as_str() {
                    "/api/settings" => Ok(settings_api::save(&layout, &b)),
                    "/api/settings/reset" => Ok(settings_api::reset(&layout, &b)),
                    "/api/settings/presets" => settings_api::preset(&layout, &b),
                    "/api/settings/copy" => settings_api::copy(&layout, &b),
                    "/api/settings/save_template" => settings_api::save_template(&layout, &b),
                    "/api/settings/delete_template" => {
                        Ok(settings_api::delete_template(&layout, &b))
                    }
                    "/api/settings/export_code" => settings_api::export_code(&layout, &b),
                    "/api/settings/import_check" => settings_api::import_check(&layout, &b),
                    "/api/settings/import_template" => settings_api::import_template(&layout, &b),
                    "/api/events" => events_api::set_events(&layout, &b),
                    "/api/saves/world" => worlds_api::set_save_world(&layout, &b),
                    "/api/panel_settings" => client_api::update_settings(
                        &self.save,
                        b.get("values").unwrap_or(&serde_json::Value::Null),
                    )
                    .map(|cfg| client_api::client(&layout, &cfg)),
                    "/api/friend/settings" => friend_api::settings(&layout, &self.save, &b),
                    "/api/friend/public_ip" => friend_api::public_ip(),
                    "/api/friend/kick" => Err("The friend server is not running.".into()),
                    "/api/friend/leave" => Err("You are not on a friend's server.".into()),
                    "/api/client/close" => Ok(client_api::close_client()),
                    // No extra client can be open in the standalone panel (`multi_client.MultiClient`).
                    // `/api/close`: the page closes the panel (the server stops after the answer is written).
                    // No server or client runs in the standalone panel: stopping them answers the status.
                    "/api/editor/apply" => {
                        let id = b.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        editor_view::apply(
                            &layout,
                            id,
                            b.get("ops").unwrap_or(&serde_json::Value::Null),
                        )
                    }
                    "/api/editor/save" => {
                        let id = b.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let id = if id.is_empty() {
                            saves_api::active(&layout).unwrap_or_default()
                        } else {
                            id.to_string()
                        };
                        editor_view::commit(&layout, &id)
                    }
                    "/api/editor/discard" => {
                        let id = b.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let id = if id.is_empty() {
                            crate::saves_api::active(&layout).unwrap_or_default()
                        } else {
                            id.to_string()
                        };
                        if !crate::saves_api::slots(&layout).contains(&id) {
                            Err("Save not found.".into())
                        } else {
                            let dir = layout.slot_dir(&id);
                            let _ = std::fs::remove_file(dir.join("edit_base.json"));
                            let meta = dir.join("slot.json");
                            if let Some(mut m) = std::fs::read_to_string(&meta)
                                .ok()
                                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                                .and_then(|v| v.as_object().cloned())
                            {
                                if m.remove("edit_base").is_some() {
                                    let _ = std::fs::write(
                                        &meta,
                                        serde_json::to_string(&serde_json::Value::Object(m))
                                            .unwrap_or_default(),
                                    );
                                }
                            }
                            Ok(serde_json::json!({}))
                        }
                    }
                    "/api/server/stop" => Ok(status_api::processes()),
                    // `panel.py` has no `/api/goster` route (an older panel's call): it answers Unknown request.
                    "/api/goster" => Err("Unknown request: /api/goster".into()),
                    "/api/close" => {
                        std::thread::spawn(|| {
                            std::thread::sleep(std::time::Duration::from_millis(400));
                            std::process::exit(0);
                        });
                        Ok(serde_json::json!({}))
                    }
                    "/api/multi/open" => {
                        let id = b.get("record").and_then(|v| v.as_str()).unwrap_or("");
                        if !crate::saves_api::slots(&layout).iter().any(|s| s == id) {
                            Err("Save not found.".into())
                        } else if !panel_settings(&self.save)
                            .get("multi_client")
                            .is_some_and(lo_core::settings::truthy)
                        {
                            Err(
                                "Multi-client is off: you can turn it on on the Client page."
                                    .into(),
                            )
                        } else {
                            Err("First start the game (or just the server) with PLAY: extra clients connect to the same server.".into())
                        }
                    }
                    "/api/multi/close" => Err("No extra client is open with this save.".into()),
                    "/api/multi/close_all" => Ok(serde_json::json!({"clients": [], "last": {}})),
                    "/api/client/auto" => {
                        Ok(client_api::client(&layout, &client_api::auto(&self.save)))
                    }
                    "/api/ports/close" => ports_api::close(&b),
                    "/api/open_folder" => self.open_folder(&layout, &self.logs, &b),
                    "/api/donate" | "/api/discord" => Ok(serde_json::json!({})),
                    "/api/world/cbs" => stations_api::change(&layout, &b),
                    "/api/world/patch" => world_patch::patch(
                        &layout,
                        b.get("world")
                            .and_then(|v| v.as_str())
                            .unwrap_or("standard"),
                        b.get("file").and_then(|v| v.as_str()).unwrap_or(""),
                        b.get("route").and_then(|v| v.as_str()).unwrap_or(""),
                        b.get("value").unwrap_or(&serde_json::Value::Null),
                    ),
                    "/api/world/create" => worlds_api::create_world(&layout, &b),
                    "/api/world/update" => worlds_api::update_world(&layout, &b),
                    "/api/world/delete" => worlds_api::delete_world(&layout, &b),
                    "/api/world/copy" => worlds_api::copy_world(&layout, &b),
                    "/api/world/discard_draft" => Ok(worlds_api::discard_draft(&layout)),
                    "/api/world/undo" => worlds_api::undo(&layout, &b),
                    "/api/world/code" => worlds_api::code(&layout, &b),
                    "/api/seasons" => {
                        seasons_api::seasons(&layout, b.get("season").and_then(|v| v.as_str()))
                    }
                    "/api/world/new_quest" => worlds_api::new_quest(&layout, &b),
                    "/api/world/quest" => worlds_api::save_quest(&layout, &b),
                    "/api/backups/buy" => saves_api::buy(&layout, &b),
                    "/api/backups/restore" => saves_api::restore(&layout, &b),
                    "/api/backups/delete" => saves_api::delete_backup(&layout, &b),
                    "/api/backups/note" => saves_api::set_backup_note(&layout, &b),
                    "/api/backups/new_save" => saves_api::backup_as_new(&layout, &b),
                    "/api/saves/new" => saves_api::create(&layout, &b),
                    "/api/saves/admin" => settings_api::save_admin(
                        &layout,
                        b.get("id").and_then(|v| v.as_str()).unwrap_or(""),
                        b.get("values"),
                    ),
                    "/api/saves/active" => saves_api::set_active(&layout, &b),
                    "/api/saves/rename" => saves_api::rename(&layout, &b),
                    "/api/manage/link" => manage_api::link(&layout, &b),
                    "/api/manage/auto" => manage_api::auto(&layout, &b),
                    "/api/saves/note" => saves_api::set_note(&layout, &b),
                    "/api/saves/copy" => saves_api::duplicate(&layout, &b),
                    "/api/saves/delete" => saves_api::delete(&layout, &b),
                    "/api/saves/undo" => saves_api::undelete(&layout, &b),
                    "/api/saves/empty_trash" => saves_api::empty_trash(&layout, &b),
                    p if p.starts_with("/api/game/") => {
                        game_api::post(&self.logs, &p["/api/game/".len()..], &b).await
                    }
                    _ => {
                        return reply(
                            StatusCode::NOT_FOUND,
                            "application/json; charset=utf-8",
                            br#"{"error":"not ported"}"#.to_vec(),
                        );
                    }
                };
                return match result {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/panel_settings" {
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&panel_settings(&self.save)).unwrap_or_default(),
                );
            }
            if path == "/api/about" {
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&about(self)).unwrap_or_default(),
                );
            }
            if path == "/api/log" {
                let q = req.uri().query().unwrap_or("");
                let name = query(q, "name").unwrap_or_else(|| "gs.log".into());
                let row = query(q, "row")
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(400)
                    .clamp(50, 5000);
                match log_cmd(&self.logs, &name, row) {
                    Some(v) => {
                        return reply(
                            StatusCode::OK,
                            "application/json; charset=utf-8",
                            serde_json::to_vec(&v).unwrap_or_default(),
                        );
                    }
                    None => {
                        return reply(
                            StatusCode::BAD_REQUEST,
                            "application/json; charset=utf-8",
                            serde_json::json!({"error": "Unknown log."})
                                .to_string()
                                .into_bytes(),
                        );
                    }
                }
            }
            if path == "/api/languages" {
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&languages(&self.front)).unwrap_or_default(),
                );
            }
            if path == "/api/settings" {
                let layout = self.layout();
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&settings_api::api_settings(&layout)).unwrap_or_default(),
                );
            }
            if path == "/api/worlds" {
                let layout = self.layout();
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&worlds_api::worlds(&layout)).unwrap_or_default(),
                );
            }
            if path == "/api/world/quest" {
                let layout = self.layout();
                return match worlds_api::quest(&layout, req.uri().query().unwrap_or("")) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/world/map" {
                let layout = self.layout();
                return match worlds_api::game_map(&layout, req.uri().query().unwrap_or("")) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/world/cbs" {
                let slot = query(req.uri().query().unwrap_or(""), "slot").unwrap_or_default();
                return match stations_api::page(&self.layout(), &slot) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/world/section" {
                let layout = self.layout();
                return match worlds_api::section(&layout, req.uri().query().unwrap_or("")) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/world/items" {
                let layout = self.layout();
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&worlds_api::items(&layout)).unwrap_or_default(),
                );
            }
            if path == "/api/world" {
                let layout = self.layout();
                return match worlds_api::world(&layout, req.uri().query().unwrap_or("")) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/seasons" {
                let layout = self.layout();
                return match seasons_api::seasons(&layout, None) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/editor" {
                let layout = self.layout();
                let id = query(req.uri().query().unwrap_or(""), "id").unwrap_or_default();
                let id = if id.is_empty() {
                    saves_api::active(&layout).unwrap_or_default()
                } else {
                    id
                };
                return match editor_view::page(&layout, &id) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"ok": false, "error": e})
                            .to_string()
                            .into_bytes(),
                    ),
                };
            }
            if path == "/api/item_info" {
                let layout = self.layout();
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&item_info::item_info(&layout)).unwrap_or_default(),
                );
            }
            if path == "/api/editor/catalog" {
                let layout = self.layout();
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&editor_api::catalog(&layout)).unwrap_or_default(),
                );
            }
            if path == "/api/protocol" {
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&client_api::protocol()).unwrap_or_default(),
                );
            }
            if path == "/api/patch" {
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&client_api::patch()).unwrap_or_default(),
                );
            }
            if path == "/api/engine" {
                let layout = self.layout();
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&client_api::engine(&layout)).unwrap_or_default(),
                );
            }
            if path == "/api/season_banners" {
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    br#"{"banners":{},"loading":false}"#.to_vec(),
                );
            }
            if path == "/api/manage" {
                let layout = self.layout();
                // it asks the gateway: not on this thread
                let v = tokio::task::spawn_blocking(move || manage_api::manage(&layout)).await;
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&v.unwrap_or_default()).unwrap_or_default(),
                );
            }
            if path == "/api/friend" {
                let layout = self.layout();
                return match friend_api::friend(&layout, &self.save) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/live" {
                let layout = self.layout();
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&live_api::live(&layout, &self.logs)).unwrap_or_default(),
                );
            }
            if path == "/api/supporters" {
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&supporters_api::supporters()).unwrap_or_default(),
                );
            }
            if path == "/api/ports" {
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&ports_api::ports()).unwrap_or_default(),
                );
            }
            if path == "/api/client" {
                let layout = self.layout();
                let cfg = panel_settings(&self.save);
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&client_api::client(&layout, &cfg)).unwrap_or_default(),
                );
            }
            if path == "/api/status" {
                let layout = self.layout();
                return match status_api::status(&layout, self.opened) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/events" {
                let layout = self.layout();
                return match events_api::page(&layout) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/calendar" {
                let layout = self.layout();
                return match calendar_api::calendar(&layout, req.uri().query().unwrap_or("")) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/backups" {
                let layout = self.layout();
                let id = query(req.uri().query().unwrap_or(""), "id").unwrap_or_default();
                return match saves_api::backups_page(&layout, &id) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if path == "/api/saves" {
                let layout = self.layout();
                return reply(
                    StatusCode::OK,
                    "application/json; charset=utf-8",
                    serde_json::to_vec(&saves_api::page(&layout)).unwrap_or_default(),
                );
            }
            if path == "/api/saves/admin" {
                let layout = self.layout();
                let id = query(req.uri().query().unwrap_or(""), "id").unwrap_or_default();
                return match settings_api::save_admin(&layout, &id, None) {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            if let Some(sub) = path.strip_prefix("/api/game/") {
                let q = req.uri().query().unwrap_or("");
                return match game_api::get(&self.logs, sub, q).await {
                    Ok(v) => reply(
                        StatusCode::OK,
                        "application/json; charset=utf-8",
                        serde_json::to_vec(&v).unwrap_or_default(),
                    ),
                    Err(e) => reply(
                        StatusCode::BAD_REQUEST,
                        "application/json; charset=utf-8",
                        serde_json::json!({"error": e}).to_string().into_bytes(),
                    ),
                };
            }
            // the endpoint is not ported yet: the interface sees a 404 instead of an empty answer
            return reply(
                StatusCode::NOT_FOUND,
                "application/json; charset=utf-8",
                br#"{"error":"not ported"}"#.to_vec(),
            );
        }
        let Some(file) = safe_path(&self.front, &path) else {
            return reply(StatusCode::NOT_FOUND, "text/plain", Vec::new());
        };
        match std::fs::read(&file) {
            Ok(mut body) => {
                if file.file_name().and_then(|n| n.to_str()) == Some("index.html") {
                    body = replace_token(&body, &self.token);
                }
                reply(StatusCode::OK, mime(&file), body)
            }
            Err(_) => reply(StatusCode::NOT_FOUND, "text/plain", Vec::new()),
        }
    }
}

/// A query parameter (percent-decoded enough for the names and numbers used).
fn query(q: &str, key: &str) -> Option<String> {
    for part in q.split('&') {
        let (k, v) = part.split_once('=').unwrap_or((part, ""));
        if k == key {
            let mut out = Vec::new();
            let b = v.as_bytes();
            let mut i = 0;
            while i < b.len() {
                if b[i] == b'%' && i + 2 < b.len() {
                    if let Ok(x) = u8::from_str_radix(&v[i + 1..i + 3], 16) {
                        out.push(x);
                        i += 3;
                        continue;
                    }
                }
                out.push(if b[i] == b'+' { b' ' } else { b[i] });
                i += 1;
            }
            return Some(String::from_utf8_lossy(&out).to_string());
        }
    }
    None
}

/// `LOGS`: the panel's log names (`wine.log` exists outside Windows).
fn log_names() -> Vec<&'static str> {
    let mut out = vec![
        "gs.log",
        "http.log",
        "client.log",
        "game_console.log",
        "web_console.log",
        "panel.log",
        "errors.log",
        "unknown.log",
    ];
    if !cfg!(windows) {
        out.push("wine.log");
    }
    out
}

fn extra_logs(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|f| {
            let Some(rest) = f.strip_prefix("client_") else {
                return false;
            };
            let Some(stem) = rest.strip_suffix(".log") else {
                return false;
            };
            !stem.is_empty()
                && stem.len() <= 40
                && stem
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        })
        .collect();
    out.sort();
    out
}

/// `processes.tail`: a log's last lines (only the end of a large file is read).
fn tail(path: &Path, lines: usize) -> Vec<String> {
    const MAX_BYTES: usize = 512 * 1024;
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    use std::io::{Read, Seek, SeekFrom};
    let size = f.metadata().map(|m| m.len() as usize).unwrap_or(0);
    if f.seek(SeekFrom::Start(size.saturating_sub(MAX_BYTES) as u64))
        .is_err()
    {
        return Vec::new();
    }
    let mut data = Vec::new();
    if f.read_to_end(&mut data).is_err() {
        return Vec::new();
    }
    let mut rows: Vec<String> = String::from_utf8_lossy(&data)
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect();
    if rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    if size > MAX_BYTES && !rows.is_empty() {
        rows.remove(0);
    }
    let n = rows.len().saturating_sub(lines);
    rows.split_off(n.min(rows.len()))
}

/// `h_post('/api/log/clear')`: empties a log (the server's open file cannot be truncated on Windows).
fn clear_log(dir: &Path, name: &str) -> Result<(), String> {
    if !log_names().contains(&name) && !extra_logs(dir).iter().any(|f| f == name) {
        return Err("Unknown log.".into());
    }
    std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(dir.join(name))
        .map(|_| ())
        .map_err(|_| {
            "The log is open in a server right now; stop the server and try again.".to_string()
        })
}

/// `h_get('/api/log')`: a log's tail and the log list.
fn log_cmd(dir: &Path, name: &str, row: i64) -> Option<serde_json::Value> {
    if !log_names().contains(&name) && !extra_logs(dir).iter().any(|f| f == name) {
        return None;
    }
    let p = dir.join(name);
    let exists = p.is_file();
    let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    let mut entries: Vec<serde_json::Value> = log_names()
        .into_iter()
        .map(|g| {
            let gp = dir.join(g);
            serde_json::json!({"name": g,
                               "size": std::fs::metadata(&gp).ok().map(|m| m.len())})
        })
        .collect();
    entries.extend(extra_logs(dir).into_iter().map(|g| {
        let gp = dir.join(&g);
        serde_json::json!({"name": g, "size": std::fs::metadata(&gp).ok().map(|m| m.len())})
    }));
    Some(serde_json::json!({
        "name": name,
        "exists": exists,
        "size": size,
        "lines": tail(&p, row as usize),
        "entries": entries,
    }))
}

/// `config.DEFAULTS` (`panel.py`'s `config.py`).
fn defaults() -> serde_json::Map<String, serde_json::Value> {
    let v = serde_json::json!({
        "lang": "en", "setup_done": false, "active_save": null, "client_folder": null,
        "window_mode": "windowed", "width": 1440, "height": 900, "monitor": 0,
        "extra_args": "", "backup_on_launch": true, "backup_count": 10,
        "backup_interval_min": 30, "when_client_closes": "close", "rotate_logs": true,
        "auto_login": false, "relaunch_after_crash": true,
        "when_window_closes": "wait", "update": "auto", "fast_download": false,
        "friend_password": "", "friend_max": 4, "friend_world": "",
        "friend_last_address": "", "multi_client": true, "multi_client_max": 3,
        "runner": "auto", "runner_path": "", "wine_prefix": "", "discord_rp": true,
        "rp_pilot": false, "rp_clan": true, "rp_ship": true, "rp_level": true,
        "rp_map": true, "rp_state": true, "rp_company": true, "rp_duration": true,
        "rp_group": true, "rp_buttons": true, "rp_in_panel": true
    });
    let remote = serde_json::json!({
        "remote_access": false, "remote_port": 8443, "remote_password": "", "remote_name": "OpenOrbit",
        "remote_cert": "", "remote_keyfile": "", "remote_url": "", "remote_discord_id": "",
        "remote_discord_secret": "", "remote_save_limit": 1, "remote_secret": ""
    });
    [v, remote]
        .iter()
        .filter_map(serde_json::Value::as_object)
        .flatten()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// `config.clean` with its errors: unknown keys and invalid choices are refused (`panel_settings` POST).
pub(crate) fn panel_clean(key: &str, v: &serde_json::Value) -> Result<serde_json::Value, String> {
    if !defaults().contains_key(key) {
        return Err(format!("Invalid value: {key}"));
    }
    const CHOICES: [(&str, &[&str]); 5] = [
        ("window_mode", &["windowed", "fullscreen", "borderless"]),
        ("when_client_closes", &["close", "on"]),
        ("when_window_closes", &["wait", "close"]),
        ("update", &["auto", "notify", "off"]),
        ("runner", &["auto", "engine", "wine", "proton", "special"]),
    ];
    if let Some((_, list)) = CHOICES.iter().find(|(k, _)| *k == key)
        && !v.as_str().is_some_and(|s| list.contains(&s))
    {
        return Err(format!("Invalid value: {key}"));
    }
    Ok(clean(key, v))
}

/// `config.clean`: a value of the panel settings.
fn clean(key: &str, v: &serde_json::Value) -> serde_json::Value {
    const LANGS: [&str; 8] = ["tr", "en", "de", "es", "fr", "pl", "pt", "ru"];
    const LIMITS: [(&str, i64, i64); 9] = [
        ("width", 640, 7680),
        ("height", 480, 4320),
        ("monitor", 0, 8),
        ("backup_count", 1, 200),
        ("backup_interval_min", 0, 600),
        ("friend_max", 1, 16),
        ("multi_client_max", 1, 8),
        ("remote_port", 1024, 65535),
        ("remote_save_limit", 0, 20),
    ];
    let choices = |k: &str| -> Option<&'static [&'static str]> {
        Some(match k {
            "window_mode" => &["windowed", "fullscreen", "borderless"],
            "when_client_closes" => &["close", "on"],
            "when_window_closes" => &["wait", "close"],
            "update" => &["auto", "notify", "off"],
            "runner" => &["auto", "engine", "wine", "proton", "special"],
            _ => return None,
        })
    };
    if key == "lang" {
        return match v.as_str() {
            Some(s) if LANGS.contains(&s) => v.clone(),
            _ => serde_json::Value::Null,
        };
    }
    if let Some(list) = choices(key) {
        return match v.as_str() {
            Some(s) if list.contains(&s) => v.clone(),
            _ => v.clone(),
        };
    }
    if key == "active_save" || key == "client_folder" {
        return match v.as_str() {
            Some(s) if !s.is_empty() => v.clone(),
            _ => serde_json::Value::Null,
        };
    }
    let default = defaults()
        .get(key)
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    match default {
        serde_json::Value::Bool(_) => serde_json::json!(match v {
            serde_json::Value::Bool(b) => *b,
            serde_json::Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
            serde_json::Value::String(s) => !s.is_empty(),
            _ => false,
        }),
        serde_json::Value::Number(_) => {
            let n = v
                .as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                .unwrap_or_else(|| default.as_i64().unwrap_or(0));
            let (lo, hi) = LIMITS
                .iter()
                .find(|(k, _, _)| *k == key)
                .map(|(_, a, b)| (*a, *b))
                .unwrap_or((n, n));
            serde_json::json!(hi.min(lo.max(n)))
        }
        serde_json::Value::String(_) => serde_json::json!(match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Null => String::new(),
            other => other.to_string(),
        }),
        _ => v.clone(),
    }
}

/// The panel settings of a save folder (used by the status API too).
pub(crate) fn panel_settings_for(save: &Path) -> serde_json::Value {
    panel_settings(save)
}

/// `config.PanelConfig.all`: the defaults and the save's `panel.json`.
pub fn panel_settings(save: &Path) -> serde_json::Value {
    let file = std::fs::read_to_string(save.join("panel.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .unwrap_or(serde_json::Value::Null);
    let file = file.as_object().cloned().unwrap_or_default();
    let out: serde_json::Map<String, serde_json::Value> = defaults()
        .iter()
        .map(|(k, d)| {
            let v = file.get(k).unwrap_or(d);
            (k.clone(), clean(k, v))
        })
        .collect();
    serde_json::Value::Object(out)
}

/// `h_get('/api/about')`: this installation's paths and version.
fn about(p: &Panel) -> serde_json::Value {
    let s = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
    let cfg = panel_settings(&p.save);
    let lang = {
        let l = s(cfg.get("lang").unwrap_or(&serde_json::Value::Null));
        if l.is_empty() { "tr".to_string() } else { l }
    };
    serde_json::json!({
        "version": VERSION,
        "python": format!("rust {}", env!("CARGO_PKG_VERSION")),
        "root": p.root.display().to_string(),
        "server": p.root.display().to_string(),
        "saves": p.save.display().to_string(),
        "logs": std::env::var("OO_LOG_DIR").unwrap_or_else(|_| p.root.join("logs").display().to_string()),
        "settings": p.save.join("settings.json").display().to_string(),
        "panel": p.save.join("panel.json").display().to_string(),
        "port": p.port.load(std::sync::atomic::Ordering::SeqCst),
        "lang": lang,
        "discord": "https://discord.com/invite/openorbit",
        "old_shortcut": false,
    })
}

pub use manage_api::gateway_open;

/// Writes one of the panel's settings.
pub fn keep_setting(layout: &lo_core::Layout, key: &str, value: serde_json::Value) {
    let mut cfg = layout.panel_config();
    cfg.insert(key.into(), value);
    let text = serde_json::to_string(&serde_json::Value::Object(cfg)).unwrap_or_default();
    let _ = std::fs::write(layout.panel_file(), text);
}

/// The page's token in place of `{{BELIRTEC}}`.
fn replace_token(body: &[u8], token: &str) -> Vec<u8> {
    const MARK: &[u8] = b"{{BELIRTEC}}";
    let mut out = Vec::with_capacity(body.len() + token.len());
    let mut i = 0;
    while i < body.len() {
        if body[i..].starts_with(MARK) {
            out.extend_from_slice(token.as_bytes());
            i += MARK.len();
        } else {
            out.push(body[i]);
            i += 1;
        }
    }
    out
}

/// The panel's text in a language of the interface (`lang.mapping`), the text itself when there is no translation.
pub fn translated(front: &Path, lang: &str, text: &str) -> String {
    let known = lang.len() == 2 && lang.bytes().all(|c| c.is_ascii_lowercase());
    known
        .then(|| std::fs::read_to_string(front.join(format!("{lang}.json"))).ok())
        .flatten()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| {
            v[text]
                .as_str()
                .filter(|t| !t.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| text.to_string())
}

/// `lang.entries`: the UI's language choice, with the share of translated texts.
pub fn languages(front: &Path) -> serde_json::Value {
    // LibreOrbit's test order: English first (and the default), French second.
    const LANGS: [(&str, &str, &str); 8] = [
        ("en", "English", "en-US"),
        ("fr", "Français", "fr-FR"),
        ("tr", "Türkçe", "tr-TR"),
        ("de", "Deutsch", "de-DE"),
        ("es", "Español", "es-ES"),
        ("pl", "Polski", "pl-PL"),
        ("pt", "Português (Brasil)", "pt-BR"),
        ("ru", "Русский", "ru-RU"),
    ];
    let count = |code: &str| -> usize {
        std::fs::read_to_string(front.join(format!("{code}.json")))
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| v.as_object().map(serde_json::Map::len))
            .unwrap_or(0)
    };
    let full = count("tr").max(1);
    let rows: Vec<serde_json::Value> = LANGS
        .iter()
        .map(|(code, name, local)| {
            let coverage = if *code == "tr" || *code == "en" {
                100
            } else {
                ((100.0 * count(code) as f64 / full as f64).round_ties_even() as i64).min(100)
            };
            serde_json::json!({"code": code, "name": name, "local": local, "coverage": coverage})
        })
        .collect();
    serde_json::json!({"languages": rows})
}

/// Starts the panel on `127.0.0.1:port` (0 chooses the port) -> the real port.
pub async fn start(front: impl Into<PathBuf>, port: u16) -> Option<u16> {
    use hyper::server::conn::http1;
    use hyper_util::rt::TokioIo as Io;
    let panel = Arc::new(Panel::new(front));
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
        Ok(l) => l,
        Err(_) => return None,
    };
    let real = listener.local_addr().ok().map(|a| a.port()).unwrap_or(port);
    panel.port.store(real, std::sync::atomic::Ordering::SeqCst);
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let p = panel.clone();
            tokio::spawn(async move {
                let svc = service_fn(move |req| {
                    let p = p.clone();
                    async move { Ok::<_, std::convert::Infallible>(p.handle(req).await) }
                });
                let _ = http1::Builder::new()
                    .serve_connection(Io::new(stream), svc)
                    .await;
            });
        }
    });
    Some(real)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_paths_stay_in_the_front_folder() {
        let front = Path::new("front");
        assert_eq!(safe_path(front, "/"), Some(front.join("index.html")));
        assert_eq!(
            safe_path(front, "/images/a.webp"),
            Some(front.join("images/a.webp"))
        );
        assert_eq!(safe_path(front, "/../secret"), None);
        assert_eq!(safe_path(front, "/a/../../b"), None);
    }

    #[test]
    fn mime_types_follow_the_extension() {
        assert_eq!(mime(Path::new("x.js")), "text/javascript; charset=utf-8");
        assert_eq!(mime(Path::new("x.css")), "text/css; charset=utf-8");
        assert_eq!(mime(Path::new("x.json")), "application/json; charset=utf-8");
        assert_eq!(mime(Path::new("x.webp")), "image/webp");
        assert_eq!(mime(Path::new("x.bin")), "application/octet-stream");
    }
    #[test]
    fn the_log_tail_and_its_entries() {
        let dir = std::env::temp_dir().join(format!("lo_panel_log_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("gs.log"), b"one\r\ntwo\r\nthree\r\n").unwrap();
        std::fs::write(dir.join("client_save_1.log"), b"x\n").unwrap();
        let v = log_cmd(&dir, "gs.log", 2).unwrap();
        assert_eq!(v["lines"], serde_json::json!(["two", "three"]));
        assert_eq!(v["exists"], true);
        assert_eq!(v["size"], 17);
        let names: Vec<&str> = v["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.last(), Some(&"client_save_1.log"));
        assert!(log_cmd(&dir, "nope.log", 10).is_none());
    }

    #[test]
    fn clearing_a_log_empties_it_and_refuses_unknown_names() {
        let dir = std::env::temp_dir().join(format!("lo_panel_clear_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("gs.log"), b"keep me\n").unwrap();
        assert_eq!(clear_log(&dir, "nope.log"), Err("Unknown log.".to_string()));
        assert_eq!(
            clear_log(&dir, "../Cargo.toml").err().as_deref(),
            Some("Unknown log.")
        );
        clear_log(&dir, "gs.log").unwrap();
        assert_eq!(std::fs::metadata(dir.join("gs.log")).unwrap().len(), 0);
    }
}
