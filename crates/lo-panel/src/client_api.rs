//! `panel.py`'s client page: `/api/client` and the POST of `/api/panel_settings`. The client and its runtime are
//! looked up here for the no-client/no-Wine case; the download, patch, protocol and screen detection come next.

use lo_core::Layout;
use serde_json::{Value, json};
use std::path::Path;

const LOGIN_URL: &str = "http://127.0.0.1:8090/#darkorbit://";
/// The game client the protocol tables (`data/protocol*.json`) were extracted from.
pub const SUPPORTED: &str = "1.1.120";
const PATCH_TOTAL: i64 = 33_338_491;
const PATCH_NAME: &str = "BepInEx 6.0.0-be.788";

/// The Unity launch arguments (`client.args`).
fn launch_args(cfg: &Value) -> Vec<Value> {
    let mut a = vec![json!(LOGIN_URL)];
    match cfg
        .get("window_mode")
        .and_then(Value::as_str)
        .unwrap_or("windowed")
    {
        "fullscreen" => a.extend([
            json!("-screen-fullscreen"),
            json!("1"),
            json!("-window-mode"),
            json!("exclusive"),
        ]),
        "borderless" => a.extend([
            json!("-screen-fullscreen"),
            json!("1"),
            json!("-window-mode"),
            json!("borderless"),
        ]),
        _ => a.extend([json!("-screen-fullscreen"), json!("0")]),
    }
    a.extend([
        json!("-screen-width"),
        json!(
            cfg.get("width")
                .and_then(Value::as_i64)
                .unwrap_or(1440)
                .to_string()
        ),
        json!("-screen-height"),
        json!(
            cfg.get("height")
                .and_then(Value::as_i64)
                .unwrap_or(900)
                .to_string()
        ),
    ]);
    let monitor = cfg.get("monitor").and_then(Value::as_i64).unwrap_or(0);
    if monitor != 0 {
        a.extend([json!("-monitor"), json!(monitor.to_string())]);
    }
    let extra = cfg.get("extra_args").and_then(Value::as_str).unwrap_or("");
    for word in extra.split_whitespace() {
        a.push(json!(word));
    }
    a.extend([json!("-logFile"), json!("logs/client.log")]);
    a
}

/// `/api/client`.
pub fn client(layout: &Layout, cfg: &Value) -> Value {
    let mut command = vec![json!("DarkOrbit.exe")];
    command.extend(launch_args(cfg));
    let wine = layout.save.join("wine");
    let proton = layout.save.join("proton");
    json!({
        "selected": Value::Null,
        "used": Value::Null,
        "control": {
            "route": "",
            "valid": false,
            "exe": false,
            "data": false,
            "version": Value::Null,
            "compatible": false,
            "old": false,
            "issues": ["No client folder selected."],
        },
        "candidates": [],
        "resolutions": [[1280, 720], [1366, 768], [1440, 900], [1600, 900], [1680, 1050],
                        [1920, 1080], [2560, 1440], [3840, 2160]],
        "screen": Value::Null,
        "settings": cfg,
        "command": command,
        "runner": {
            "type": "wine",
            "route": Value::Null,
            "name": Value::Null,
            "prefix": wine,
            "umu": Value::Null,
            "steam": Value::Null,
            "error": "Neither Wine nor Proton was found: install a Proton version in Steam (Library > Tools) or install Wine (e.g. sudo apt install wine).",
            "platform": "linux",
            "protons": [],
            "wines": [],
            "default_prefix": {"wine": wine, "proton": proton, "engine": wine},
            "engine": Value::Null,
        },
        "supported": SUPPORTED,
        "protokol": {"running": false, "lines": [], "summary": Value::Null, "error": Value::Null,
                     "start": Value::Null, "end_time": Value::Null, "is": Value::Null},
        "download": {"state": "vacant", "running": false, "claimed": 0, "total": 0,
                     "unpacked_size": 0, "file": "", "done_files": 0, "file_count": 0,
                     "speed": 0, "time_left_sec": Value::Null, "error": Value::Null,
                     "target": Value::Null, "start": Value::Null, "end_time": Value::Null,
                     "url": "https://alicdn-oss-prod.darkorbit.com/release/archive/DarkOrbit_Version1.1.120.zip",
                     "partial": false},
        "patch": {"state": "none", "running": false, "claimed": 0, "total": PATCH_TOTAL,
                  "error": Value::Null, "folder": Value::Null, "required": true, "name": PATCH_NAME},
    })
}

/// `/api/protocol`: the protocol analysis state (idle) and the supported version.
pub fn protocol() -> Value {
    json!({"running": false, "lines": [], "summary": Value::Null, "error": Value::Null,
           "start": Value::Null, "end_time": Value::Null, "is": Value::Null,
           "enabled": SUPPORTED})
}

/// `/api/patch`: the BepInEx patch state.
pub fn patch() -> Value {
    json!({"state": "none", "running": false, "claimed": 0, "total": PATCH_TOTAL,
           "error": Value::Null, "folder": Value::Null, "required": true, "name": PATCH_NAME})
}

/// `/api/engine`: the Wine/Proton engine state (none installed).
pub fn engine(layout: &Layout) -> Value {
    json!({
        "state": "none", "running": false, "claimed": 0, "total": 0, "speed": 0,
        "time_left_sec": Value::Null, "error": Value::Null, "part": Value::Null,
        "route": Value::Null, "name": "Wine 11.16 (winecx) + DXMT 0.80", "size": 500_030_344,
        "folder": layout.save.join("wine_engine/whisky-4.6.4-beta.1"),
        "rosetta": {"state": "vacant", "error": Value::Null, "required": false, "exists": true},
        "macos": Value::Null, "macos_old": false,
    })
}

/// `/api/client/close`: stops the client (none here) and returns the process status.
pub fn close_client() -> Value {
    crate::status_api::processes()
}

/// `/api/client/auto`: forgets the chosen client folder and returns the client page.
pub fn auto(save: &Path) -> Value {
    let file = save.join("panel.json");
    let mut cfg = std::fs::read_to_string(&file)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    cfg.insert("client_folder".into(), Value::Null);
    let _ = std::fs::write(
        &file,
        serde_json::to_string(&Value::Object(cfg)).unwrap_or_default(),
    );
    crate::panel_settings_for(save)
}

/// The panel settings file (`panel.json`) updated with the given values (`config.PanelConfig.update`).
pub fn update_settings(save: &Path, values: &Value) -> Result<Value, String> {
    let file = save.join("panel.json");
    let mut cfg = std::fs::read_to_string(&file)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for (k, v) in values.as_object().into_iter().flatten() {
        if k == "active_save" {
            continue;
        }
        let cleaned = crate::panel_clean(k, v)?;
        cfg.insert(k.clone(), cleaned);
    }
    let _ = std::fs::write(
        &file,
        serde_json::to_string(&Value::Object(cfg)).unwrap_or_default(),
    );
    Ok(crate::panel_settings_for(save))
}
