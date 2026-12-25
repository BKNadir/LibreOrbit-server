//! The game and chat streams carried by WebSockets (`websocket.bridge`): binary messages one way, the TCP bytes the other.

use crate::{Body, answer_json, header, refused};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

/// Larger frames are refused (the game's packets are a few KB).
const MAX_FRAME: usize = 16 * 1024 * 1024;

pub(crate) async fn open(mut req: Request<Incoming>, target: &str) -> Response<Body> {
    let key = header(req.headers(), "sec-websocket-key").to_string();
    if !header(req.headers(), "upgrade").eq_ignore_ascii_case("websocket") || key.is_empty() {
        return answer_json(refused(400, "websocket", "WebSocket expected."));
    }
    let tcp = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(target)).await;
    let Ok(Ok(tcp)) = tcp else {
        return answer_json(refused(502, "game", "The game server is not open."));
    };
    let _ = tcp.set_nodelay(true);
    let upgrade = hyper::upgrade::on(&mut req);
    tokio::spawn(async move {
        if let Ok(io) = upgrade.await {
            bridge(io, tcp).await;
        }
    });
    Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header("Upgrade", "websocket")
        .header("Connection", "Upgrade")
        .header("Sec-WebSocket-Accept", derive_accept_key(key.as_bytes()))
        .body(Full::new(Bytes::new()))
        .expect("a valid response")
}

/// Copies both ways until one side closes; both are closed then.
async fn bridge(io: hyper::upgrade::Upgraded, tcp: TcpStream) {
    let limits = WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME))
        .max_frame_size(Some(MAX_FRAME));
    let ws = WebSocketStream::from_raw_socket(TokioIo::new(io), Role::Server, Some(limits)).await;
    let (mut out, mut incoming) = ws.split();
    let (mut read, mut write) = tcp.into_split();
    let up = async {
        let mut buf = vec![0u8; 65536];
        while let Ok(n) = read.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let data = Bytes::copy_from_slice(&buf[..n]);
            if out.send(Message::Binary(data)).await.is_err() {
                break;
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(5), out.close()).await;
    };
    let down = async {
        while let Some(Ok(m)) = incoming.next().await {
            let data = match m {
                Message::Binary(b) => b,
                Message::Text(t) => Bytes::from(t),
                Message::Close(_) => break,
                _ => continue,
            };
            if write.write_all(&data).await.is_err() {
                break;
            }
        }
    };
    tokio::select! {
        _ = up => {}
        _ = down => {}
    }
}
