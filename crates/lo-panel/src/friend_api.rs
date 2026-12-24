//! `panel.py`'s `/api/friend` and `/api/friend/settings`: the Play with Friends page when no friend server runs
//! (`friends.py`): the host's addresses and settings, the guest state and the world choice.

use lo_core::Layout;
use serde_json::{Map, Value, json};
use std::path::Path;

fn general() -> &'static std::sync::Mutex<Option<String>> {
    static G: std::sync::OnceLock<std::sync::Mutex<Option<String>>> = std::sync::OnceLock::new();
    G.get_or_init(|| std::sync::Mutex::new(None))
}

fn ip_kind(ip: &str) -> &'static str {
    let a: Vec<u32> = ip.split('.').filter_map(|x| x.parse().ok()).collect();
    if a.len() != 4 {
        return "general";
    }
    if a[0] == 26 {
        "radmin"
    } else if a[0] == 100 && (64..128).contains(&a[1]) {
        "tailscale"
    } else if a[0] == 10
        || (a[0] == 172 && (16..32).contains(&a[1]))
        || (a[0] == 192 && a[1] == 168)
    {
        "local"
    } else if a[0] == 169 && a[1] == 254 {
        "connection"
    } else {
        "general"
    }
}

/// `local_ips`: this computer's IPv4 addresses (the default route's first, loopback left out), with their kind.
fn local_ips() -> Vec<Value> {
    use std::net::{IpAddr, ToSocketAddrs, UdpSocket};
    // UDP: no packet is sent, only the local address is chosen
    let route = UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| s.connect("192.0.2.1:9").and_then(|()| s.local_addr()))
        .map(|a| a.ip());
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .unwrap_or_default();
    let named = (host.trim(), 0u16).to_socket_addrs();
    let mut seen: Vec<String> = Vec::new();
    for ip in route
        .into_iter()
        .chain(named.into_iter().flatten().map(|a| a.ip()))
        .filter(IpAddr::is_ipv4)
    {
        let ip = ip.to_string();
        if !ip.starts_with("127.") && !ip.starts_with("0.") && !seen.contains(&ip) {
            seen.push(ip);
        }
    }
    seen.into_iter()
        .map(|ip| json!({"ip": ip, "type": ip_kind(&ip)}))
        .collect()
}

/// `world_info`: the Play page's world chip `{id, name, cover, changes, standard}` (a deleted world counts as the
/// standard one; the standard world has no changes).
fn world_info(layout: &Layout, did: Option<&str>) -> Result<Value, String> {
    let valid = did.is_some_and(|d| {
        d == "standard"
            || ((!d.is_empty() && d.len() <= 40)
                && layout
                    .save
                    .join("worlds")
                    .join(format!("{d}.json"))
                    .is_file())
    });
    let id = if valid {
        did.unwrap_or("standard")
    } else {
        "standard"
    };
    let w = crate::worlds_api::world(layout, &format!("world={id}"))?;
    let standard = w["standard"] == Value::Bool(true);
    Ok(
        json!({"id": w["id"], "name": w["name"], "cover": w["cover"],
               "changes": if standard { json!(0) } else { w["changes"].clone() },
               "standard": w["standard"]}),
    )
}

fn entries(layout: &Layout) -> Vec<Value> {
    crate::worlds_api::worlds(layout)["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            json!({"id": e["id"], "name": e["name"], "cover": e["cover"], "standard": e["standard"]})
        })
        .collect()
}

/// `/api/friend`.
pub fn friend(layout: &Layout, save: &Path) -> Result<Value, String> {
    let cfg = crate::panel_settings_for(save);
    let active = crate::saves_api::active(layout);
    let saves = crate::saves_api::list(layout);
    let slot_world = active
        .as_deref()
        .map(|s| crate::saves_api::world_of(layout, s))
        .unwrap_or_else(|| "standard".to_string());
    let save_world = world_info(layout, Some(&slot_world))?;
    let configured = cfg
        .get("friend_world")
        .and_then(Value::as_str)
        .unwrap_or("");
    let world_valid = configured == "standard"
        || (!configured.is_empty()
            && layout
                .save
                .join("worlds")
                .join(format!("{configured}.json"))
                .is_file());
    let choice = if world_valid {
        configured.to_string()
    } else {
        String::new()
    };
    let valid = world_info(
        layout,
        Some(if world_valid { configured } else { &slot_world }),
    )?;
    let mut world = Map::new();
    world.insert("choice".into(), json!(choice));
    world.insert("save_world".into(), save_world);
    world.insert("valid".into(), valid);
    world.insert("entries".into(), Value::Array(entries(layout)));
    Ok(json!({
        "host": {
            "on": false,
            "ips": local_ips(),
            "public_ip": general()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .map_or(Value::Null, Value::from),
            "game_port": 8081,
            "chat_port": 7771,
            "password": cfg.get("friend_password").cloned().unwrap_or_else(|| json!("")),
            "max_count": cfg.get("friend_max").cloned().unwrap_or(json!(4)),
            "guests": [],
        },
        "guest": {
            "state": "none", "steps": [], "error": Value::Null, "address": Value::Null,
            "record": Value::Null, "server": Value::Null, "session": Value::Null,
            "uid": Value::Null, "version": 0, "last_sync": Value::Null, "connection": true,
            "not": Value::Null, "end_time": Value::Null,
            "last_address": cfg.get("friend_last_address").cloned().unwrap_or_else(|| json!("")),
        },
        "saves": saves,
        "active": active,
        "client_version": crate::client_api::SUPPORTED,
        "world": world,
    }))
}

/// `public_ip`: the address on the internet (api.ipify.org), or the fork's error.
pub fn public_ip() -> Result<Value, String> {
    let out = std::process::Command::new("curl")
        .args(["-sS", "--max-time", "6", "https://api.ipify.org"])
        .output();
    let ip = out
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let valid = {
        let parts: Vec<&str> = ip.split('.').collect();
        parts.len() == 4
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.len() <= 3 && p.chars().all(|c| c.is_ascii_digit()))
    };
    if !valid {
        return Err(
            "Public IP not found: no internet connection or the service did not reply.".into(),
        );
    }
    *general().lock().unwrap_or_else(|e| e.into_inner()) = Some(ip.clone());
    Ok(json!({"ip": ip}))
}

/// `/api/friend/settings`: the friend password, the guest limit and the Host's world.
pub fn settings(layout: &Layout, save: &Path, body: &Value) -> Result<Value, String> {
    let world = body
        .get("world")
        .and_then(Value::as_str)
        .filter(|w| !w.is_empty());
    if let Some(w) = world
        && w != "standard"
        && !(w.len() <= 40
            && layout
                .save
                .join("worlds")
                .join(format!("{w}.json"))
                .is_file())
    {
        return Err("World not found.".into());
    }
    let mut values = Map::new();
    if let Some(p) = body.get("password").and_then(Value::as_str) {
        values.insert(
            "friend_password".into(),
            json!(p.chars().take(64).collect::<String>()),
        );
    }
    if let Some(n) = body.get("max_count") {
        values.insert("friend_max".into(), n.clone());
    }
    values.insert("friend_world".into(), json!(world.unwrap_or("")));
    let _ = crate::client_api::update_settings(save, &Value::Object(values))?;
    friend(layout, save)
}
