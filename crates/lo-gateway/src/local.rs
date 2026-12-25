//! Requests to this computer's own servers: the web login passed through, the game server's management API and panel channel.

use crate::{Body, Gateway, Reply, answer_json, body_of, refused};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{HeaderName, HeaderValue};
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use std::time::Duration;

/// The headers of one connection only, and those written again here.
const HOP: [&str; 11] = [
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailers",
    "transfer-encoding",
    "upgrade",
    "host",
    "content-length",
    "accept-encoding",
];

fn passes(name: &HeaderName) -> bool {
    !HOP.contains(&name.as_str())
}

/// One request on its own connection; redirects are not followed.
async fn send(to: &str, req: Request<Body>, sec: u64) -> Result<Response<Bytes>, String> {
    let work = async {
        let tcp = tokio::net::TcpStream::connect(to)
            .await
            .map_err(|e| e.to_string())?;
        let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tcp))
            .await
            .map_err(|e| e.to_string())?;
        let conn = tokio::spawn(conn);
        let r = tx.send_request(req).await.map_err(|e| e.to_string())?;
        let (head, body) = r.into_parts();
        let data = body.collect().await.map_err(|e| e.to_string())?.to_bytes();
        conn.abort();
        Ok(Response::from_parts(head, data))
    };
    let limit = Duration::from_secs(sec);
    tokio::time::timeout(limit, work)
        .await
        .unwrap_or_else(|_| Err("timed out".into()))
}

fn json_request(to: &str, path: &str, body: Option<&Value>) -> hyper::http::request::Builder {
    let method = if body.is_some() {
        Method::POST
    } else {
        Method::GET
    };
    Request::builder()
        .method(method)
        .uri(path)
        .header("Host", to)
        .header("Connection", "close")
        .header("Content-Type", "application/json")
}

impl Gateway {
    /// The web login on this computer: method, headers (cookies included) and body as they came.
    pub(crate) async fn forward(
        &self,
        req: Request<Incoming>,
        to: &str,
        path: &str,
    ) -> Response<Body> {
        let method = req.method().clone();
        let q = req.uri().query().map_or(String::new(), |q| format!("?{q}"));
        let mut out = Request::builder()
            .method(method.clone())
            .uri(format!("/{path}{q}"))
            .header("Host", to)
            .header("Connection", "close");
        for (k, v) in req.headers().iter().filter(|(k, _)| passes(k)) {
            out = out.header(k, v);
        }
        let data = if method == Method::POST || method == Method::PUT {
            match body_of(req).await {
                Ok(b) => b,
                Err(e) => return answer_json(e),
            }
        } else {
            Bytes::new()
        };
        let sent = match out.body(Full::new(data)) {
            Ok(r) => send(to, r, 30).await,
            Err(e) => Err(e.to_string()),
        };
        match sent {
            Ok(r) => {
                let (head, data) = r.into_parts();
                let mut back = Response::builder().status(head.status);
                for (k, v) in head.headers.iter().filter(|(k, _)| passes(k)) {
                    back = back.header(k, v);
                }
                back.body(Full::new(data)).expect("a valid response")
            }
            Err(e) => answer_json(refused(
                502,
                "web",
                &format!("The web login can't be reached ({e})."),
            )),
        }
    }

    /// POST to the game server's management API, with its key.
    pub(crate) async fn game_request(&self, path: &str, mut body: Value) -> Reply {
        body["key"] = Value::from(self.cfg.key.clone());
        let to = &self.cfg.game;
        let req = json_request(to, path, Some(&body)).body(Full::new(body.to_string().into()));
        let sent = send(to, req.expect("a valid request"), 15).await;
        let read = sent.and_then(|r| {
            let status = r.status().as_u16();
            match serde_json::from_slice(r.body()) {
                Ok(v) => Ok((status, v)),
                Err(_) if status != 200 => Ok((status, Value::Object(Default::default()))),
                Err(e) => Err(e.to_string()),
            }
        });
        read.unwrap_or_else(|e| {
            refused(
                502,
                "game",
                &format!("The game server can't be reached ({e})."),
            )
        })
    }

    /// A request to the game server's panel channel (`{port, key}` in its file) -> nothing when it cannot be reached.
    pub(crate) async fn channel_request(
        &self,
        at: &Value,
        path: &str,
        body: Option<&Value>,
    ) -> Option<(u16, Bytes)> {
        let to = format!("127.0.0.1:{}", at["port"].as_u64()?);
        let key = HeaderValue::from_str(at["key"].as_str()?).ok()?;
        let data = body.map_or(Bytes::new(), |b| b.to_string().into());
        let req = json_request(&to, path, body)
            .header("X-Anahtar", key)
            .body(Full::new(data))
            .ok()?;
        let r = send(&to, req, 15).await.ok()?;
        Some((r.status().as_u16(), r.into_body()))
    }
}
