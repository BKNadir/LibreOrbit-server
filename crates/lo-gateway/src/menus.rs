//! The panel's in-game menus (Shop, Hangar, Skylab, Auction) for the client: the panel's page in its remote mode, and its requests for the
//! save of a joined session, through the game server's panel channel.

use crate::{Body, Gateway, answer, answer_json, body_of, header, not_found, query};
use hyper::body::Incoming;
use hyper::{Method, Request, Response};
use serde_json::{Value, json};
use std::collections::HashMap;

const NOT_RUNNING: &str = "The game is not running.";

/// The menus' GET requests -> the channel's routes.
fn get_route(sub: &str) -> Option<String> {
    let known = ["shop", "hangar", "skylab", "auction", "auction/events"];
    known.contains(&sub).then(|| format!("/{sub}"))
}

/// The menus' POST requests -> the channel's route and the fields passed on.
fn post_route(sub: &str) -> Option<(String, &'static [&'static str])> {
    let fields: &[&str] = match sub {
        "buy" => {
            let f = &["lootId", "category", "amount", "level"];
            return Some(("/shop/buy".into(), f));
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
    Some((format!("/{sub}"), fields))
}

impl Gateway {
    pub(crate) async fn menus(&self, req: Request<Incoming>, path: &str) -> Response<Body> {
        let sub = path["/menus".len()..].trim_start_matches('/').to_string();
        if let Some(sub) = sub.strip_prefix("api/") {
            let (code, mut v) = match self.menu_request(req, sub).await {
                Ok(v) => (200, v),
                Err((code, text, arg, lang)) => {
                    // the panel's text in the client's language
                    let t = lo_panel::translated(&self.front, &lang, text);
                    (code, json!({"error": t.replacen("%s", &arg, 1)}))
                }
            };
            if v.is_null() {
                v = json!({});
            }
            return answer_json((code, v));
        }
        let name = if sub.is_empty() { "index.html" } else { &sub };
        let read = matches!(*req.method(), Method::GET | Method::HEAD);
        let file = lo_panel::safe_path(&self.front, &format!("/{name}")).filter(|_| read);
        let Some((file, data)) = file.and_then(|p| std::fs::read(&p).ok().map(|d| (p, d))) else {
            return answer_json(not_found());
        };
        // the panel's page in its remote mode: no panel token, the menus only
        let data = if name == "index.html" {
            String::from_utf8_lossy(&data)
                .replace("{{BELIRTEC}}", "")
                .replace(
                    "<meta charset=\"utf-8\">",
                    "<meta charset=\"utf-8\">\n<meta name=\"remote-menus\" content=\"1\">",
                )
                .into_bytes()
        } else {
            data
        };
        let mut r = answer(200, lo_panel::mime(&file), data);
        let keep = hyper::header::HeaderValue::from_static("no-cache");
        r.headers_mut().insert("Cache-Control", keep);
        r
    }

    /// A request of the menus; an error is its code, its English text, the text's argument and the client's language.
    async fn menu_request(
        &self,
        req: Request<Incoming>,
        sub: &str,
    ) -> Result<Value, (u16, &'static str, String, String)> {
        if sub == "languages" {
            return Ok(lo_panel::languages(&self.front));
        }
        let lang = header(req.headers(), "x-lang").to_string();
        let no = |code: u16, text: &'static str| (code, text, String::new(), lang.clone());
        let unknown = || (404, "Unknown request: %s", sub.to_string(), lang.clone());
        let session = header(req.headers(), "x-session").to_string();
        let save = self.sessions().get(&session).cloned();
        // 401: the panel's page loads again on a 403
        let save = save.ok_or(no(401, "Play the save from the OpenOrbit client first."))?;
        if sub == "remote" {
            // Auto Mode waits for the bots' port
            return Ok(json!({"pilot": false}));
        }
        let sub = sub.strip_prefix("game/").ok_or_else(unknown)?;
        let unknown = || (404, "Unknown request: %s", sub.to_string(), lang.clone());
        let post = req.method() == Method::POST;
        let q = query(&req);
        let (route, q, body) = if post {
            let (route, fields) = post_route(sub).ok_or_else(unknown)?;
            let raw = body_of(req).await.map_err(|_| no(400, "Invalid value."))?;
            let b: Value = serde_json::from_slice(&raw).unwrap_or_default();
            let kept = fields.iter().map(|k| (k.to_string(), b[*k].clone()));
            (route, HashMap::new(), Some(Value::Object(kept.collect())))
        } else {
            let route = get_route(sub).ok_or_else(unknown)?;
            let kept = q.into_iter().filter(|(k, _)| k == "ship" || k == "last");
            (route, kept.collect(), None)
        };
        let at = self.channel_key().ok_or(no(503, NOT_RUNNING))?;
        let path = {
            let mut qs = form_urlencoded::Serializer::new(String::new());
            qs.extend_pairs(q).append_pair("record", &save);
            format!("{route}?{}", qs.finish())
        };
        let sent = self.channel_request(&at, &path, body.as_ref()).await;
        match sent {
            Some((200, data)) => serde_json::from_slice(&data)
                .map_err(|_| no(502, "Could not connect to the game server.")),
            Some((409, _)) => Err(no(409, "Opens once you have logged in to the game.")),
            Some((code, _)) => {
                let text = "The game server refused the request (%s).";
                Err((code, text, code.to_string(), lang.clone()))
            }
            None => Err(no(502, "Could not connect to the game server.")),
        }
    }

    /// `{port, key}`, written by the game server when it starts.
    fn channel_key(&self) -> Option<Value> {
        let t = std::fs::read(self.logs.join("panel_channel.json")).ok()?;
        serde_json::from_slice::<Value>(&t)
            .ok()
            .filter(Value::is_object)
    }
}
