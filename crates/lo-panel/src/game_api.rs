//! The in-game menus while the game runs (`panel.py`'s `/api/game/*`): each request goes to the game server's local channel
//! (`panel_channel.json` in the log folder holds its port and key).

use serde_json::{Map, Value, json};
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const NOT_RUNNING: &str = "The game is not running.";

/// The fields a POST may carry (`h_post`), with the channel's route; `None` for an unknown one.
fn post_route(path: &str) -> Option<(String, &'static [&'static str])> {
    let fields: &[&str] = match path {
        "buy" => {
            return Some((
                "/shop/buy".into(),
                &["lootId", "category", "amount", "level"],
            ));
        }
        "shop/subscribe" => &["lootId", "category"],
        "hangar/move" => &[
            "ship",
            "config",
            "item",
            "direction",
            "target",
            "drone",
            "set",
        ],
        "hangar/action" => &[
            "operation",
            "ship",
            "config",
            "target_ship",
            "favorite",
            "items",
            "drone",
            "name",
            "slot",
            "item",
            "ammunition",
            "lootId",
        ],
        "hangar/design" => &["ship", "lootId"],
        "hangar/activate" => &["ship"],
        "skylab/action" => &["module", "operation", "mod", "amounts"],
        "skylab/robot" => &["module", "tip"],
        "auction/bid" | "auction/all" | "auction/instant" | "auction/auto" | "auction/alarm" => &[
            "type",
            "loot",
            "price",
            "lots",
            "maximum",
            "when_outbid",
            "min",
        ],
        _ => return None,
    };
    Some((format!("/{path}"), fields))
}

/// `POST /api/game/<path>`.
pub async fn post(logs: &Path, path: &str, b: &Value) -> Result<Value, String> {
    let (route, fields) =
        post_route(path).ok_or_else(|| format!("Unknown request: /api/game/{path}"))?;
    let kept: Map<String, Value> = fields
        .iter()
        .map(|k| (k.to_string(), b[*k].clone()))
        .collect();
    channel(logs, &route, Some(Value::Object(kept))).await
}

/// `GET /api/game/<path>`.
pub async fn get(logs: &Path, path: &str, query: &str) -> Result<Value, String> {
    let arg = |k: &str| crate::query(query, k).unwrap_or_default();
    let route = match path {
        "shop" | "auction" | "skylab" => format!("/{path}"),
        "hangar" => {
            let ship: String = arg("ship").chars().filter(char::is_ascii_digit).collect();
            format!("/hangar?ship={ship}")
        }
        "auction/events" => {
            let last = Some(arg("last")).filter(|l| !l.is_empty());
            let last: i64 = last
                .map_or(Ok(0), |l| l.trim().parse())
                .map_err(|_| "Invalid value.")?;
            return channel(logs, &format!("/auction/events?last={last}"), None).await;
        }
        _ => return Err(format!("Unknown request: /api/game/{path}")),
    };
    let mut d = channel(logs, &route, None).await?;
    // the images come from the client's plugin: a dedicated server has no client
    d["visual"] = json!(false);
    Ok(d)
}

/// `game_channel`: the request to the running game, or what to tell the player.
async fn channel(logs: &Path, route: &str, body: Option<Value>) -> Result<Value, String> {
    let info = std::fs::read(logs.join("panel_channel.json")).ok();
    let info: Option<Value> = info.and_then(|t| serde_json::from_slice(&t).ok());
    let at = info.as_ref().and_then(|k| {
        let port = u16::try_from(k["port"].as_u64()?).ok()?;
        Some((port, k["key"].as_str()?))
    });
    let running = crate::status_api::listening(8081) || crate::status_api::listening(7771);
    let (port, key) = at.filter(|_| running).ok_or(NOT_RUNNING)?;
    let sent = exchange(port, key, route, body);
    let sent = tokio::time::timeout(Duration::from_secs(10), sent).await;
    let (code, data) = sent
        .ok()
        .flatten()
        .ok_or("Could not connect to the game server.")?;
    if code == 200 {
        return Ok(data);
    }
    Err(match (data["error"].as_str(), code) {
        (Some("bots are not on"), _) => "The bots are still loading: try again in a moment.".into(),
        (Some("no such bot"), _) => {
            "This bot was added while the game was running: it can be edited once the server restarts.".into()
        }
        (_, 409) => "Opens once you have logged in to the game.".into(),
        _ => format!("The game server refused the request ({code})."),
    })
}

async fn exchange(port: u16, key: &str, route: &str, body: Option<Value>) -> Option<(u16, Value)> {
    let mut sock = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .ok()?;
    let method = if body.is_some() { "POST" } else { "GET" };
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let req = format!(
        "{method} {route} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Anahtar: {key}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    sock.write_all(req.as_bytes()).await.ok()?;
    let mut raw = Vec::new();
    sock.read_to_end(&mut raw).await.ok()?;
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let code = head.split(' ').nth(1)?.parse().ok()?;
    Some((
        code,
        serde_json::from_slice(&raw[end + 4..]).unwrap_or_default(),
    ))
}
