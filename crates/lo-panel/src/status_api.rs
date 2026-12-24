//! `panel.py`'s `/api/status`: the processes and ports, the active save, the settings chips, the running yearly events,
//! the warnings and the panel's own state. The panel runs without a process manager: the server states come from the
//! listening ports, and the client is whatever the panel settings point at.

use crate::calendar_api;
use lo_core::Layout;
use lo_core::settings;
use serde_json::{Map, Value, json};

pub(crate) fn listening(port: u16) -> bool {
    let port = format!("{port:04X}");
    for f in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = std::fs::read_to_string(f) else {
            continue;
        };
        for line in text.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() < 4 || cols[3] != "0A" {
                continue;
            }
            if cols[1].rsplit(':').next() == Some(port.as_str()) {
                return true;
            }
        }
    }
    false
}

fn which(bin: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|p| p.join(bin).is_file()))
}

fn proton() -> bool {
    std::env::var_os("HOME").is_some_and(|h| {
        let steam = std::path::PathBuf::from(h).join(".steam/steam/steamapps/common");
        std::fs::read_dir(steam)
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .any(|e| e.file_name().to_string_lossy().starts_with("Proton"))
            })
            .unwrap_or(false)
    })
}

fn client_folder(layout: &Layout) -> Option<String> {
    let cfg = crate::panel_settings_for(&layout.save);
    let f = cfg
        .get("client_folder")
        .and_then(Value::as_str)
        .unwrap_or("");
    (!f.is_empty() && std::path::Path::new(f).is_dir()).then(|| f.to_string())
}

fn settings_summary(layout: &Layout) -> Vec<Value> {
    let vals = settings::Values::clean(&crate::settings_api::game_values(layout));
    settings::summary(&vals)
        .into_iter()
        .map(|(name, value)| json!({"name": name, "value": value}))
        .collect()
}

fn warnings(folder: Option<&str>) -> Vec<Value> {
    let mut out = Vec::new();
    if folder.is_none() {
        out.push(json!({"type": "error",
            "text": "Game client not found: No client folder selected. Choose its folder or download the game on the Client page.",
            "page": "client"}));
    }
    if !which("wine") && !proton() {
        out.push(json!({"type": "error",
            "text": "Neither Wine nor Proton was found: install a Proton version in Steam (Library > Tools) or install Wine (e.g. sudo apt install wine).",
            "page": "client"}));
    }
    if cfg!(target_os = "linux") {
        let free = std::fs::read_to_string("/proc/sys/net/ipv4/ip_unprivileged_port_start")
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok())
            .unwrap_or(1024);
        if free > 80 {
            out.push(json!({"type": "error",
                "text": "Linux opens port 80 only to root, and the game's web login uses it. Run this once in a terminal (it stays set): echo net.ipv4.ip_unprivileged_port_start=80 | sudo tee /etc/sysctl.d/90-openorbit.conf && sudo sysctl --system",
                "page": "server"}));
        }
    }
    out
}

/// `world_info` for the standard world (the editor's worlds come with `/api/world*`).
fn world_info(world: &str) -> Value {
    if world == "standard" {
        return json!({"id": "standard", "name": "Standard world", "cover": "standard",
                      "changes": 0, "standard": true});
    }
    json!({"id": world, "name": world, "cover": world, "changes": 0, "standard": false})
}

/// `MANAGER.status()`: the servers' states from their ports, the client, the open profile and record.
pub(crate) fn processes() -> Value {
    let ports = |list: &[(u16, &str)]| -> Map<String, Value> {
        list.iter()
            .map(|(p, _)| (p.to_string(), json!(listening(*p))))
            .collect()
    };
    let web_ports = ports(&[(8090, "web"), (80, "web")]);
    let game_ports = ports(&[(8081, "game"), (7771, "chat")]);
    json!({
        "servers": {
            "web": {"state": "off", "ports": web_ports},
            "game": {"state": "off", "ports": game_ports},
        },
        "client": {"state": "off", "last": null},
        "profile": null,
        "record": null,
        "control_channel": false,
        "friend": false,
        "multi": false,
        "guest": false,
    })
}

/// `/api/status`.
pub fn status(layout: &Layout, opened: std::time::Instant) -> Result<Value, String> {
    let processes = processes();
    let cfg = crate::panel_settings_for(&layout.save);
    let slot = crate::saves_api::active(layout);
    let mut active = slot.as_deref().and_then(|s| {
        crate::saves_api::list(layout)
            .into_iter()
            .find(|e| e["id"].as_str() == Some(s))
    });
    if let Some(a) = active.as_mut() {
        let world = a
            .get("world")
            .and_then(Value::as_str)
            .unwrap_or("standard")
            .to_string();
        if let Some(m) = a.as_object_mut() {
            m.insert("world_info".into(), world_info(&world));
        }
    }
    let t = chrono::Utc::now().timestamp();
    let events = calendar_api::calendar(layout, &format!("start={t}&bit={}", t + 1))?;
    let names: Vec<Value> = events["events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|e| e["type"].as_str() == Some("yearly") && e["enabled"] == Value::Bool(true))
        .map(|e| e["name"].clone())
        .collect();
    let folder = client_folder(layout);
    let save_count = crate::saves_api::slots(layout).len();
    let multi_setting = cfg
        .get("multi_client")
        .is_some_and(lo_core::settings::truthy);
    let max_count = cfg
        .get("multi_client_max")
        .and_then(Value::as_i64)
        .unwrap_or(3);
    let mut multi_saves = Vec::new();
    if multi_setting && save_count > 1 {
        for e in crate::saves_api::list(layout) {
            multi_saves.push(json!({
                "id": e["id"], "name": e["name"], "pilot": e["pilot"], "level": e["level"],
                "company": e["company"], "corrupt": e["corrupt"], "extra": false, "friend": false,
            }));
        }
    }
    let lang = cfg.get("lang").and_then(Value::as_str).unwrap_or("en");
    let setup_done = cfg.get("setup_done").is_some_and(lo_core::settings::truthy);
    Ok(json!({
        "processes": processes,
        "active": active,
        "save_count": save_count,
        "settings_summary": settings_summary(layout),
        "events": names,
        "warnings": warnings(folder.as_deref()),
        "play": {"running": false, "steps": [], "error": null, "finished": null,
                 "server_only": false, "images": false},
        "client_folder": folder,
        "readiness": {"client": folder.is_some(), "plugin": false, "images": false, "models": false},
        "friend": {"host": false, "guest": "none", "address": null},
        "multi": {"clients": [], "last": {}, "setting": multi_setting, "max_count": max_count,
                  "save_count": save_count, "server": false, "main": null, "saves": multi_saves},
        "panel": {"version": crate::VERSION, "window_closed": false, "lang": lang,
                  "platform": "linux", "setup_done": setup_done, "updated": false,
                  "uptime_sec": opened.elapsed().as_secs()},
    }))
}
