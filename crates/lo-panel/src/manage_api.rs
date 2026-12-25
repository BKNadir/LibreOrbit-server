//! The Manage page (`api_manage`): each save and the Discord account it belongs to, for the players who come through the remote gateway.

use crate::saves_api as store;
use lo_core::Layout;
use lo_core::settings::truthy;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::sync::OnceLock;
use std::time::Duration;

/// The gateway of this process: its port and the management key.
static GATEWAY: OnceLock<(u16, String)> = OnceLock::new();

/// The remote gateway opens next to this panel (`libreorbit serve`).
pub fn gateway_open(port: u16, key: &str) {
    let _ = GATEWAY.set((port, key.to_string()));
}

/// The players who signed in since the gateway started: it keeps them in memory only.
fn recent() -> Option<Value> {
    let (port, key) = GATEWAY.get()?;
    let limit = Duration::from_secs(3);
    let to = std::net::SocketAddr::from(([127, 0, 0, 1], *port));
    let mut s = std::net::TcpStream::connect_timeout(&to, limit).ok()?;
    s.set_read_timeout(Some(limit)).ok()?;
    let ask = format!(
        "GET /api/admin/recent HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Key: {key}\r\nConnection: close\r\n\r\n"
    );
    s.write_all(ask.as_bytes()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    let body = out.split_once("\r\n\r\n")?.1;
    let v: Value = serde_json::from_str(body).ok()?;
    v.get("recent").cloned()
}

pub fn manage(layout: &Layout) -> Value {
    let cfg = crate::panel_settings(&layout.save);
    let s = |k: &str| cfg[k].as_str().unwrap_or("").to_string();
    let url = s("remote_url").trim_end_matches('/').to_string();
    let remote = truthy(&cfg["remote_access"]);
    let on = remote
        && !url.is_empty()
        && !s("remote_discord_id").is_empty()
        && !s("remote_discord_secret").is_empty();
    let mut saves = Vec::new();
    for e in store::list(layout) {
        let m = Value::Object(store::meta(layout, e["id"].as_str().unwrap_or("")));
        if truthy(&m["host"]) {
            // the dedicated server's own save: never a player's
            continue;
        }
        let d = &m["discord"];
        let id = match &d["id"] {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        let linked = json!({"id": id, "name": d["name"].as_str().unwrap_or("")});
        saves.push(json!({
            "id": e["id"], "name": e["name"], "pilot": e["pilot"], "level": e["level"], "company": e["company"],
            "auto": truthy(&m["auto_mode"]), "discord": if id.is_empty() { Value::Null } else { linked },
        }));
    }
    // the gateway answers on this same runtime
    let players = if GATEWAY.get().is_some() {
        tokio::task::block_in_place(recent).unwrap_or(json!([]))
    } else {
        json!([])
    };
    let callback = if url.is_empty() {
        url
    } else {
        format!("{url}/auth/discord/callback")
    };
    json!({"saves": saves, "recent": players, "discord": on, "remote": remote, "callback": callback})
}

fn slot(layout: &Layout, b: &Value) -> Result<String, String> {
    let id = b["id"].as_str().unwrap_or("");
    let known = store::slots(layout).into_iter().find(|s| s == id);
    known.ok_or_else(|| "Save not found.".into())
}

/// Links a save to a Discord account (empty: unlinks it).
pub fn link(layout: &Layout, b: &Value) -> Result<Value, String> {
    let sid = slot(layout, b)?;
    let id = match &b["discord"] {
        Value::String(s) => s.split_whitespace().collect(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let account = if id.is_empty() {
        Value::Null
    } else if (5..=25).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_digit()) {
        let name = b["name"].as_str().unwrap_or("");
        json!({"id": id, "name": name.chars().take(64).collect::<String>()})
    } else {
        return Err("A Discord user ID is a number (Discord: Settings > Advanced > Developer mode, then right-click the user > Copy User ID).".into());
    };
    store::set_meta(layout, &sid, &[("discord", account)]);
    Ok(manage(layout))
}

/// May this save's player use Auto Mode from the client?
pub fn auto(layout: &Layout, b: &Value) -> Result<Value, String> {
    let sid = slot(layout, b)?;
    store::set_meta(layout, &sid, &[("auto_mode", json!(truthy(&b["on"])))]);
    Ok(manage(layout))
}
