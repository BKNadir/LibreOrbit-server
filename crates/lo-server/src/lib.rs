//! `libreorbit serve`: one process with the panel, the web login, the game and its chat (`libreorbit serve`).

use serde_json::{Value, json};
use std::process::ExitCode;
use std::sync::Arc;

/// `libreorbit gateway [<log_folder>] [--port=8443] …`: the remote gateway alone, next to a game server in multi-session mode. Its settings
/// come from `OO_GATEWAY` (JSON) or the arguments.
pub fn gateway(rest: &[String]) -> ExitCode {
    let env = std::env::var("OO_GATEWAY").ok();
    let cfg = match lo_gateway::Config::read(env.as_deref(), rest) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let layout = lo_core::Layout::from_env();
    let front = rest
        .iter()
        .find_map(|a| a.strip_prefix("--frontend="))
        .map_or_else(
            || layout.root.join("frontend").join("openorbit"),
            Into::into,
        );
    let logs = rest.iter().find(|a| !a.starts_with("--"));
    let logs = logs.map_or_else(|| layout.root.join("logs"), Into::into);
    let g = Arc::new(lo_gateway::Gateway::new(cfg, layout, front, logs));
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(async move {
        match lo_gateway::start(g).await {
            Ok(_) => std::future::pending().await,
            Err(e) => {
                eprintln!("remote gateway: {e}");
                ExitCode::FAILURE
            }
        }
    })
}

/// The remote gateway's settings when Remote access is on in the panel; the game server is then opened in multi-session mode.
fn remote_access(
    layout: &lo_core::Layout,
    game: &mut lo_net::Config,
    web: &mut lo_web::Config,
) -> Result<Option<lo_gateway::Config>, String> {
    let mut s = lo_panel::panel_settings(&layout.save);
    if s["remote_access"] != true {
        return Ok(None);
    }
    if s["remote_secret"].as_str().is_none_or(str::is_empty) {
        // the key of the players' tokens, made once
        s["remote_secret"] = json!(lo_gateway::accounts::random_key(32));
        lo_panel::keep_setting(layout, "remote_secret", s["remote_secret"].clone());
    }
    let given = std::env::var("OO_MULTIPLAYER")
        .ok()
        .filter(|_| game.multiplayer);
    let given: Option<Value> = given.and_then(|e| serde_json::from_str(&e).ok());
    let key = match given.as_ref().and_then(|v| v["key"].as_str()) {
        Some(k) if !k.is_empty() => k.to_string(),
        _ => {
            // this computer only, no guests
            let key = lo_gateway::accounts::random_key(24);
            let local = lo_gateway::accounts::random_key(24);
            let friends =
                json!({"address": "127.0.0.1", "guest": false, "key": key, "local": local});
            game.multiplayer = true;
            game.friends = Some(friends.to_string());
            web.session = local;
            key
        }
    };
    let mut d =
        json!({"key": key, "address": "0.0.0.0", "main": lo_panel::saves_api::active(layout)});
    let names = "port password name cert keyfile url discord_id discord_secret save_limit secret";
    for k in names.split(' ') {
        d[k] = s[format!("remote_{k}")].clone();
    }
    lo_gateway::Config::read(Some(&d.to_string()), &[]).map(Some)
}

/// `libreorbit serve <log_folder> [--port=8077] [the game's, web's and panel's options]`.
pub fn serve(rest: &[String]) -> ExitCode {
    let log_dir = rest
        .iter()
        .find(|a| !a.starts_with("--"))
        .cloned()
        .unwrap_or_else(|| "logs".into());
    let opt = |k: &str| {
        rest.iter()
            .find_map(|a| a.strip_prefix(&format!("--{k}=")).map(str::to_string))
    };
    let panel_port = opt("port")
        .and_then(|p| p.parse().ok())
        .unwrap_or(lo_panel::PORT);
    let passthrough: Vec<String> = rest
        .iter()
        .filter(|a| {
            a.starts_with("--") && !a.starts_with("--port=") && !a.starts_with("--frontend=")
        })
        .cloned()
        .collect();
    let mut args = vec![log_dir.clone()];
    args.extend(passthrough);
    let layout = lo_core::Layout::from_env();
    let front = opt("frontend")
        .map(std::path::PathBuf::from)
        // OpenOrbit's interface adapted for LibreOrbit (docs/frontend.md)
        .unwrap_or_else(|| layout.root.join("frontend").join("openorbit"));
    if !front.join("index.html").is_file() {
        eprintln!("panel front: {} has no index.html", front.display());
        return ExitCode::FAILURE;
    }
    let spec = match lo_protocol::Spec::load(layout.data.join("protocol_read.json")) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("protocol: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut game_cfg = match lo_net::Config::from_args(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let mut web_cfg = match lo_web::Config::from_args(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    let remote = match remote_access(&layout, &mut game_cfg, &mut web_cfg) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("remote gateway: {e}");
            None
        }
    };
    let game = match lo_net::Game::load(game_cfg, spec, &layout, &args) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    lo_panel::hold(&game.profile.lock().unwrap_or_else(|e| e.into_inner()).path);
    let gateway = remote.map(|c| {
        lo_panel::gateway_open(c.port, &c.key);
        let logs = std::path::PathBuf::from(&log_dir);
        Arc::new(lo_gateway::Gateway::new(c, layout, front.clone(), logs))
    });
    let web = match lo_web::Web::new(web_cfg, lo_core::Layout::from_env()) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("log folder: {e}");
            return ExitCode::FAILURE;
        }
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    rt.block_on(async move {
        match lo_panel::start(front, panel_port).await {
            Some(real) => println!("panel opened: http://127.0.0.1:{real}/"),
            None => eprintln!("panel: {panel_port} could not listen"),
        }
        tokio::spawn(lo_web::run(web));
        tokio::spawn(lo_net::run(game));
        if let Some(g) = gateway
            && let Err(e) = lo_gateway::start(g).await
        {
            eprintln!("remote gateway: {e}");
        }
        std::future::pending::<()>().await;
    });
    ExitCode::SUCCESS
}
