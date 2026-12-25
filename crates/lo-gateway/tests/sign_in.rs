//! The Discord sign-in from end to end, with a stand-in for Discord: the client's start, the browser's return, the token.

use lo_gateway::accounts::Discord;
use lo_gateway::{Config, Gateway};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// Answers each request with the JSON of its path and keeps what was asked.
fn discord(asked: Arc<Mutex<Vec<String>>>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut got = String::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = s.read(&mut buf).unwrap();
                got.push_str(&String::from_utf8_lossy(&buf[..n]));
                let whole = got.split_once("\r\n\r\n").is_some_and(|(h, b)| {
                    let h = h.to_lowercase();
                    let len = h.split("content-length: ").nth(1);
                    let len = len.and_then(|l| l.lines().next()?.trim().parse().ok());
                    b.len() >= len.unwrap_or(0)
                });
                if whole || n == 0 {
                    break;
                }
            }
            let out = if got.starts_with("POST /token") {
                json!({"access_token": "ACCESS"})
            } else {
                json!({"id": "123456", "username": "zoe", "global_name": "Zoé"})
            };
            asked.lock().unwrap().push(got);
            let out = out.to_string();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                out.len()
            );
            s.write_all((head + &out).as_bytes()).unwrap();
        }
    });
    port
}

fn call(port: u16, method: &str, path: &str, head: &str, body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let n = body.len();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {n}\r\n{head}\r\n{body}"
    );
    s.write_all(req.as_bytes()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let (h, b) = out.split_once("\r\n\r\n").unwrap();
    (h[9..12].parse().unwrap(), b.to_string())
}

#[test]
fn a_player_signs_in_with_discord() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let fake = discord(asked.clone());
    let dir = std::env::temp_dir().join(format!("lo_gateway_{}", std::process::id()));
    std::fs::create_dir_all(dir.join("save")).unwrap();
    let mut layout = lo_core::Layout::at(dir.clone());
    layout.save = dir.join("save");
    let args = [
        "--port=0",
        "--address=127.0.0.1",
        "--key=manage",
        "--url=https://play.example/",
        "--discord_id=42",
        "--discord_secret=hidden",
        "--secret=token-key",
    ];
    let mut cfg = Config::read(None, &args.map(String::from)).unwrap();
    cfg.discord = Discord {
        token_url: format!("http://127.0.0.1:{fake}/token"),
        me_url: format!("http://127.0.0.1:{fake}/me"),
    };
    let rt = tokio::runtime::Runtime::new().unwrap();
    let g = Arc::new(Gateway::new(cfg, layout, dir.clone(), dir.clone()));
    let port = rt.block_on(lo_gateway::start(g)).unwrap();
    let json = |(code, b): (u16, String)| (code, serde_json::from_str::<Value>(&b).unwrap());

    let (_, start) = json(call(port, "POST", "/api/auth/start", "", ""));
    let state = start["state"].as_str().unwrap().to_string();
    let back = "redirect_uri=https%3A%2F%2Fplay.example%2Fauth%2Fdiscord%2Fcallback";
    assert!(start["url"].as_str().unwrap().contains(back));
    let ask = json!({"state": state}).to_string();
    let poll = || json(call(port, "POST", "/api/auth/poll", "", &ask));
    assert_eq!(poll(), (200, json!({"pending": true})));

    let path = format!("/auth/discord/callback?state={state}&code=CODE");
    let (code, page) = call(port, "GET", &path, "", "");
    assert_eq!(code, 200);
    assert!(page.contains("Signed in"));
    assert_eq!(call(port, "GET", &path, "", "").0, 400, "it works once");
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 2);
        assert!(asked[0].contains("code=CODE") && asked[0].contains("client_secret=hidden"));
        assert!(asked[1].contains("Bearer ACCESS"));
    }

    let (code, out) = poll();
    assert_eq!((code, &out["user"]["name"]), (200, &json!("Zoé")));
    assert_eq!(poll().0, 404, "the token is given once");
    let head = format!(
        "Authorization: Bearer {}\r\n",
        out["token"].as_str().unwrap()
    );
    let (_, me) = json(call(port, "GET", "/api/me", &head, ""));
    assert_eq!(me["user"]["id"], "123456");
    let recent = json(call(
        port,
        "GET",
        "/api/admin/recent",
        "X-Key: manage\r\n",
        "",
    ))
    .1;
    assert_eq!(recent["recent"][0]["id"], "123456");

    // the player says no on Discord's page
    let (_, start) = json(call(port, "POST", "/api/auth/start", "", ""));
    let state = start["state"].as_str().unwrap();
    let path = format!("/auth/discord/callback?state={state}&error=access_denied");
    assert_eq!(call(port, "GET", &path, "", "").0, 403);
    let ask = json!({"state": state}).to_string();
    let out = json(call(port, "POST", "/api/auth/poll", "", &ask));
    assert_eq!(out, (200, json!({"error": "access_denied"})));
    let _ = std::fs::remove_dir_all(dir);
}
