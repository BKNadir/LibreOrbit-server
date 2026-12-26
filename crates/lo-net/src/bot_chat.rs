//! The bots at the chat server: it hands them what the players write, they give it their lines (`bot/chat_engine.py`, `bot/society.register`).

use lo_bots::crowd::Crowd;
use lo_bots::talk::chat::{Heard, Place, Said};
use lo_bots::talk::dialog::Voice;
use lo_bots::talk::moderation::{ROLE, TAG, notice};
use lo_core::pytime;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Default)]
struct Ears {
    heard: Vec<Heard>,
    /// The bots online, in lowercase.
    online: HashSet<String>,
    /// Who may not write in the public rooms, and until when.
    muted: HashMap<String, f64>,
}

/// What the chat server and the bots' task share.
#[derive(Clone, Default)]
pub(crate) struct Switchboard(Arc<Mutex<Ears>>);

fn voice(user: &Value) -> Voice {
    let text = |k: &str| user[k].as_str().unwrap_or_default().to_string();
    Voice {
        uid: text("id").parse().unwrap_or(0),
        name: text("userId"),
        company: text("factionId").parse().unwrap_or(0),
        clan_tag: text("clanTag"),
        admin: user["role"] == "admin",
    }
}

impl Switchboard {
    fn ears(&self) -> MutexGuard<'_, Ears> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn put(&self, at: Place, text: &str, user: &Value) {
        self.ears().heard.push(Heard {
            at,
            text: text.to_string(),
            who: voice(user),
        });
    }

    /// The bots read what came, before their tick.
    pub(crate) fn hand_over(&self, crowd: &mut Crowd) {
        for heard in std::mem::take(&mut self.ears().heard) {
            crowd.hear(heard);
        }
    }

    /// After their tick: who is online, who is muted.
    pub(crate) fn refresh(&self, crowd: &Crowd, now: f64) {
        let online = crowd.bots.iter().filter(|b| b.online);
        let online = online.map(|b| b.name().to_lowercase()).collect();
        let muted = crowd.mutes(now);
        let mut ears = self.ears();
        (ears.online, ears.muted) = (online, muted);
    }
}

impl lo_chat::Listener for Switchboard {
    fn room(&self, path: &str, msg: &str, user: &Value) {
        self.put(Place::Room(path.to_string()), msg, user);
    }

    fn whisper(&self, name: &str, msg: &str, user: &Value) -> bool {
        let bot = self.ears().online.contains(name);
        if bot {
            self.put(Place::Whisper(name.to_string()), msg, user);
        }
        bot
    }

    fn muted(&self, user: &Value, path: &str, lang: Option<&str>) -> Option<String> {
        if !path.starts_with("/room/global/") && !path.starts_with("/room/faction/") {
            return None;
        }
        let name = user["userId"].as_str()?.to_lowercase();
        let left = self.ears().muted.get(&name)? - pytime::now();
        (left > 0.0).then(|| notice(lang, left))
    }
}

/// The bot as the chat windows show it: a moderator has its own color and tag.
fn user(crowd: &Crowd, i: usize) -> Value {
    let b = &crowd.bots[i];
    let uid = b.uid().to_string();
    let moderator = crowd.is_moderator(i);
    let role = if moderator { ROLE } else { "chatter" };
    let tag = if moderator { TAG } else { b.clan_tag() };
    json!({"userId": b.name(), "id": uid, "globalId": uid, "role": role, "clanTag": tag,
           "factionId": b.company().to_string(), "instanceId": "1"})
}

/// A line with the one who writes it, ready for the chat server.
pub(crate) struct Sent {
    to: Place,
    text: String,
    from: String,
    user: Value,
}

pub(crate) fn signed(crowd: &Crowd, lines: Vec<Said>) -> Vec<Sent> {
    let sign = |l: Said| Sent {
        user: user(crowd, l.bot),
        from: format!("bot{}", crowd.bots[l.bot].uid()),
        to: l.to,
        text: l.text,
    };
    lines.into_iter().map(sign).collect()
}

pub(crate) async fn deliver(chat: &lo_chat::Chat, lines: Vec<Sent>) {
    for Sent {
        to,
        text,
        from,
        user,
    } in lines
    {
        match to {
            Place::Room(path) => drop(chat.broadcast(&path, &text, &from, &user).await),
            Place::Whisper(name) => drop(chat.bot_whisper(&name, &text, &from, &user).await),
        }
    }
}
