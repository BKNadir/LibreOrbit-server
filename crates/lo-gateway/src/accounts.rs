//! The players' accounts (`remote_accounts.py`): they sign in with Discord and nothing about them is stored.
//!
//! The client asks for a sign-in (a random state) and opens Discord's page in the player's browser; Discord sends the browser back with a
//! code, exchanged for the Discord user (scope `identify`: id and name). The client then collects a signed token, valid 30 days: the
//! token is the account. Players who signed in recently are kept in memory only, for the panel's Manage page.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

const AUTHORIZE: &str = "https://discord.com/oauth2/authorize";
const TOKEN_SEC: f64 = 30.0 * 86400.0;
/// A sign-in must be finished within this long.
const STATE_SEC: f64 = 600.0;
const RECENT_MAX: usize = 50;
/// Sign-ins waiting at once: the oldest are dropped above (anybody may start one).
const STATES_MAX: usize = 10_000;
const AGENT: &str = "LibreOrbit (gateway, 1)";

#[derive(Clone, Debug, PartialEq)]
pub struct User {
    pub id: String,
    pub name: String,
}

impl User {
    pub fn json(&self) -> Value {
        json!({"id": self.id, "name": self.name})
    }
}

/// The addresses asked for the token and the user.
#[derive(Clone, Debug)]
pub struct Discord {
    pub token_url: String,
    pub me_url: String,
}

impl Default for Discord {
    fn default() -> Discord {
        Discord {
            token_url: "https://discord.com/api/oauth2/token".into(),
            me_url: "https://discord.com/api/users/@me".into(),
        }
    }
}

enum State {
    Pending,
    Done(User, String),
    Failed(String),
}

#[derive(Default)]
pub struct Accounts {
    states: Mutex<HashMap<String, (f64, State)>>,
    recent: Mutex<HashMap<String, (String, f64)>>,
}

fn mac(secret: &str, body: &str) -> Hmac<Sha256> {
    let mut m = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any key length");
    m.update(body.as_bytes());
    m
}

/// The token of a user.
pub fn sign(secret: &str, user: &User, now: f64) -> String {
    let d = json!({"id": user.id, "name": user.name, "exp": (now + TOKEN_SEC) as i64});
    let body = B64.encode(d.to_string());
    let sig = B64.encode(mac(secret, &body).finalize().into_bytes());
    format!("{body}.{sig}")
}

/// The user of a token, unless it is forged, broken or expired.
pub fn verify(secret: &str, token: &str, now: f64) -> Option<User> {
    let (body, sig) = token.split_once('.')?;
    if secret.is_empty() {
        return None;
    }
    mac(secret, body)
        .verify_slice(&B64.decode(sig).ok()?)
        .ok()?;
    let d: Value = serde_json::from_slice(&B64.decode(body).ok()?).ok()?;
    let id = d["id"].as_str().filter(|s| !s.is_empty())?;
    if d["exp"].as_f64().unwrap_or(0.0) < now {
        return None;
    }
    Some(User {
        id: id.to_string(),
        name: d["name"].as_str().unwrap_or("").to_string(),
    })
}

/// A random key (`secrets.token_urlsafe`).
pub fn random_key(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    getrandom::getrandom(&mut b).expect("the system's random source");
    B64.encode(b)
}

impl Accounts {
    /// A new sign-in: the client opens `url` in the browser.
    pub fn start(&self, client_id: &str, redirect: &str, now: f64) -> Value {
        let state = random_key(24);
        let mut states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        states.retain(|_, (t, _)| now - *t <= STATE_SEC);
        if states.len() >= STATES_MAX {
            let old = states.iter().min_by(|a, b| a.1.0.total_cmp(&b.1.0));
            if let Some(k) = old.map(|(k, _)| k.clone()) {
                states.remove(&k);
            }
        }
        states.insert(state.clone(), (now, State::Pending));
        let q = form_urlencoded::Serializer::new(String::new())
            .append_pair("client_id", client_id)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", redirect)
            .append_pair("scope", "identify")
            .append_pair("state", &state)
            .append_pair("prompt", "none")
            .finish();
        json!({"state": state, "url": format!("{AUTHORIZE}?{q}")})
    }

    /// Is this sign-in still waiting for Discord's answer?
    pub fn pending(&self, state: &str, now: f64) -> bool {
        let states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        matches!(states.get(state), Some((t, State::Pending)) if now - t <= STATE_SEC)
    }

    /// The callback's outcome -> false if the state is unknown or too old.
    pub fn finish(&self, state: &str, out: Result<User, String>, secret: &str, now: f64) -> bool {
        let user = {
            let mut states = self.states.lock().unwrap_or_else(|e| e.into_inner());
            let Some((_, st)) = states.get_mut(state).filter(|(t, _)| now - *t <= STATE_SEC) else {
                return false;
            };
            match out {
                Ok(u) => {
                    *st = State::Done(u.clone(), sign(secret, &u, now));
                    Some(u)
                }
                Err(e) => {
                    *st = State::Failed(e);
                    None
                }
            }
        };
        if let Some(u) = user {
            self.seen(&u, now);
        }
        true
    }

    /// `{pending}`, `{token, user}` (once) or `{error}`; nothing for an unknown state.
    pub fn poll(&self, state: &str) -> Option<Value> {
        let mut states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        let out = match &states.get(state)?.1 {
            State::Pending => return Some(json!({"pending": true})),
            State::Done(u, token) => json!({"token": token, "user": u.json()}),
            State::Failed(e) => json!({"error": e}),
        };
        states.remove(state);
        Some(out)
    }

    /// A player signed in or used the gateway.
    pub fn seen(&self, user: &User, now: f64) {
        let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        recent.insert(user.id.clone(), (user.name.clone(), now));
        while recent.len() > RECENT_MAX {
            let old = recent.iter().min_by(|a, b| a.1.1.total_cmp(&b.1.1));
            let Some(k) = old.map(|(k, _)| k.clone()) else {
                break;
            };
            recent.remove(&k);
        }
    }

    pub fn recent(&self) -> Vec<Value> {
        let recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        let mut rows: Vec<_> = recent.iter().collect();
        rows.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
        rows.into_iter()
            .map(|(id, (name, t))| json!({"id": id, "name": name, "t": *t as i64}))
            .collect()
    }
}

/// The code Discord gave the browser -> the user (two requests; blocking).
pub fn discord_user(
    urls: &Discord,
    client_id: &str,
    client_secret: &str,
    redirect: &str,
    code: &str,
) -> Result<User, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .user_agent(AGENT)
        .build();
    // the error's text could show the request: only its kind is kept
    let short = |e: ureq::Error| match e {
        ureq::Error::Status(code, _) => format!("HTTP {code}"),
        ureq::Error::Transport(t) => t.kind().to_string(),
    };
    let read = |r: ureq::Response| -> Result<Value, String> {
        let t = r.into_string().map_err(|e| e.to_string())?;
        serde_json::from_str(&t).map_err(|e| e.to_string())
    };
    let tok = agent
        .post(&urls.token_url)
        .send_form(&[
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect),
        ])
        .map_err(short)?;
    let tok = read(tok)?;
    let access = tok["access_token"].as_str().ok_or("no access token")?;
    let me = agent
        .get(&urls.me_url)
        .set("Authorization", &format!("Bearer {access}"))
        .call()
        .map_err(short)?;
    let me = read(me)?;
    let id = match &me["id"] {
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return Err("no user id".into()),
    };
    let named = |k: &str| me[k].as_str().filter(|s| !s.is_empty());
    let name = named("global_name")
        .or(named("username"))
        .unwrap_or(&id)
        .to_string();
    Ok(User { id, name })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user() -> User {
        User {
            id: "123456".into(),
            name: "Zoé".into(),
        }
    }

    #[test]
    fn a_token_is_refused_once_changed_or_old() {
        let t = sign("key", &user(), 1000.0);
        assert_eq!(verify("key", &t, 1001.0), Some(user()));
        assert_eq!(verify("other", &t, 1001.0), None);
        assert_eq!(verify("", &t, 1001.0), None);
        assert_eq!(verify("key", &t, 1002.0 + TOKEN_SEC), None);
        let (body, sig) = t.split_once('.').unwrap();
        assert_eq!(verify("key", &format!("{body}x.{sig}"), 1001.0), None);
        assert_eq!(verify("key", body, 1001.0), None);
    }

    #[test]
    fn a_token_made_by_the_python_gateway_is_accepted() {
        // remote_accounts.sign('key', {'id': '123456', 'name': 'Zoé'}, now=1000)
        let t = "eyJpZCI6IjEyMzQ1NiIsIm5hbWUiOiJab1x1MDBlOSIsImV4cCI6MjU5MzAwMH0.JHUMFTPYwKOHvUZWLmNr1sJA3K-Fi3hKrN_NpgsW35I";
        assert_eq!(verify("key", t, 1001.0), Some(user()));
    }

    #[test]
    fn a_sign_in_gives_its_token_once() {
        let a = Accounts::default();
        let s = a.start("42", "https://x.example/cb", 0.0);
        let state = s["state"].as_str().unwrap();
        assert!(s["url"].as_str().unwrap().contains("client_id=42&"));
        assert_eq!(a.poll(state), Some(json!({"pending": true})));
        assert!(a.finish(state, Ok(user()), "key", 5.0));
        assert!(!a.pending(state, 5.0));
        assert_eq!(a.poll(state).unwrap()["user"], user().json());
        assert_eq!(a.poll(state), None);
        assert_eq!(a.recent()[0]["id"], "123456");
        let late = a.start("42", "https://x.example/cb", 0.0);
        let late = late["state"].as_str().unwrap();
        assert!(!a.finish(late, Ok(user()), "key", STATE_SEC + 1.0));
    }
}
