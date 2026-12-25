//! `libreorbit <service> …`: one executable for every LibreOrbit service.
//!
//! ```text
//! libreorbit web <log_folder> [--profile=<path>] [--session=<key>] [--address=<ip>] [--chat=<host:port>]
//!                             [--uid=<id>] [--remote=<host:port>]       the web login (web.py's arguments)
//! libreorbit game <log_folder> [--profile=<path>] [--settings=<path>] [--stop-file=<file>] …
//!                                                                       the game server (game.py's arguments; in progress)
//! libreorbit panel [--port=8077] [--frontend=<folder>]                  the panel (panel.py; the interface served from
//!                                                                       frontend/openorbit, /api/ping only so far)
//! libreorbit gateway [<log_folder>] [--port=8443] …                     the remote gateway (remote_gateway.py; OO_GATEWAY)
//! libreorbit serve <log_folder> [--port=8077]                           one process: panel, web login, game and chat, and the
//!                                                                       gateway when Remote access is on in the panel
//! ```
//!
//! Environment: `LO_ROOT` (installation folder: data/, cdn/), `OO_SAVE_DIR` (saves), `OO_WORLD` (World Editor world).

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((service, rest)) = args.split_first() else {
        eprintln!("usage: libreorbit web|game <log_folder> [options]");
        return ExitCode::from(2);
    };
    match service.as_str() {
        "web" => {
            let cfg = match lo_web::Config::from_args(rest) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(2);
                }
            };
            let web = match lo_web::Web::new(cfg, lo_core::Layout::from_env()) {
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
            match rt.block_on(lo_web::run(web)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        "game" => {
            let cfg = match lo_net::Config::from_args(rest) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::from(2);
                }
            };
            let layout = lo_core::Layout::from_env();
            let spec = match lo_protocol::Spec::load(layout.data.join("protocol_read.json")) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("protocol: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let game = match lo_net::Game::load(cfg, spec, &layout, rest) {
                Ok(g) => g,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            };
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            match rt.block_on(lo_net::run(game)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        "serve" => {
            // libreorbit serve <log_folder> [--port=8077] [the game's, web's and panel's options]
            // one process: the panel, the web login, the game and its chat (lo-server)
            lo_server::serve(rest)
        }
        "gateway" => lo_server::gateway(rest),
        "panel" => {
            // libreorbit panel [--port=8077] [--frontend=<folder>]
            let opt = |k: &str| {
                rest.iter()
                    .find_map(|a| a.strip_prefix(&format!("--{k}=")).map(str::to_string))
            };
            let port = opt("port")
                .and_then(|p| p.parse().ok())
                .unwrap_or(lo_panel::PORT);
            let root = lo_core::Layout::from_env().root;
            let front = opt("frontend")
                .map(std::path::PathBuf::from)
                // OpenOrbit's interface adapted for LibreOrbit (docs/frontend.md)
                .unwrap_or_else(|| root.join("frontend").join("openorbit"));
            if !front.join("index.html").is_file() {
                eprintln!("panel front: {} has no index.html", front.display());
                return ExitCode::FAILURE;
            }
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            let started = rt.block_on(lo_panel::start(front.clone(), port));
            match started {
                Some(real) => {
                    println!("panel opened: http://127.0.0.1:{real}/");
                    // the interface stays up until the process is stopped (the panel watches it)
                    rt.block_on(std::future::pending::<()>());
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("panel: {port} could not listen");
                    ExitCode::FAILURE
                }
            }
        }
        "--version" | "version" => {
            println!("libreorbit {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("unknown service {other:?} (available: web, game, panel, gateway, serve)");
            ExitCode::from(2)
        }
    }
}
