//! `libreorbit serve`: one process with the panel, the web login, the game and its chat (`libreorbit serve`).

use std::process::ExitCode;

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
    let game_cfg = match lo_net::Config::from_args(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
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
    let web_cfg = match lo_web::Config::from_args(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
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
        std::future::pending::<()>().await;
    });
    ExitCode::SUCCESS
}
