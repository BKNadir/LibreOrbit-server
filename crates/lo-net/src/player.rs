//! One player of the server: the save, what is kept for them between two connections, and who they are (the server's own player, a guest
//! of the friend server or an extra save of this computer). The data and the systems all players share are in [`Game`].

use crate::Game;
use lo_save::Profile;
use serde_json::Value;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};

/// A guest of the friend server (`multiplayer.Guest`): the save came from their panel, which takes back every new version.
pub struct Guest {
    pub token: String,
    pub key: String,
    /// The address the guest uses to reach this server, and the one it comes from.
    pub address: Mutex<String>,
    pub ip: Mutex<String>,
    /// The last published save (with the guest's own player id) and its version.
    pub published: Mutex<(Value, i64)>,
    /// A new version was published, or the session ended.
    pub changed: tokio::sync::Notify,
}

/// An extra save of this computer (`multiplayer.LocalPlayer`), opened by the panel's multi-client.
pub struct LocalPlayer {
    pub token: String,
    pub save: String,
    pub route: String,
}

pub enum Kind {
    /// The server's own player.
    Main,
    Guest(Guest),
    Local(LocalPlayer),
}

/// How long the player has been away, and whether the server let go of them.
#[derive(Default)]
pub struct Presence {
    /// The last connection or poll.
    pub last: f64,
    pub entry: f64,
    /// When the session ended for good (`finished`): no entry any more, a guest can still take the last save.
    pub ended: Option<f64>,
}

/// A player of the server.
pub struct Player {
    game: Arc<Game>,
    pub profile: Mutex<Profile>,
    pub kind: Kind,
    pub presence: Mutex<Presence>,
    /// Held by the connection that plays: the next one waits for it, so one player is never on a map twice.
    pub seat: Arc<tokio::sync::Mutex<()>>,
    /// Ends the connection that plays (`hand_over`, `close`).
    pub kick: Mutex<Arc<tokio::sync::Notify>>,
    /// The menu buttons hidden on the panel (`settings.hidden_buttons`), as last sent.
    pub(crate) hidden_buttons: Mutex<std::collections::HashSet<String>>,
    /// The client's hangar window is closed (`shop.window_closed('hangar')`).
    pub(crate) hangar_closed: AtomicBool,
    /// The map the player flies on, for what the others there see.
    pub(crate) map: Mutex<Option<crate::MapLink>>,
    /// The group (`group.py`), 0 without one.
    pub(crate) group: std::sync::atomic::AtomicI64,
    /// The target and the last hit, of the session that plays.
    pub(crate) fight: Mutex<crate::groups::Fight>,
    /// The messages sent to the client while the panel's request is handled (`panel_channel.handle`).
    pub(crate) captured: Mutex<Option<Vec<crate::Msg>>>,
    /// The way to the session that plays, for what other players do to this one.
    pub(crate) inbox: Mutex<Option<tokio::sync::mpsc::UnboundedSender<crate::FromMap>>>,
    /// Event points and their end-of-event rewards (`event_points.py`), with this player's clock.
    pub(crate) event_points: Mutex<lo_game::event_points::EventPoints>,
    /// The monthly rankings' payout (`monthly_rankings.py`).
    pub(crate) monthly: Mutex<lo_game::monthly_rankings::MonthlyRankings>,
}

impl std::ops::Deref for Player {
    type Target = Game;
    fn deref(&self) -> &Game {
        &self.game
    }
}

impl Player {
    pub fn new(game: Arc<Game>, mut profile: Profile, kind: Kind) -> Player {
        // new_systems: QFCs that arrived without a record (attached ship, first attribute)
        {
            let mut rng = lo_core::pyrandom::Random::default();
            let log = |s: &str| game.log(s);
            game.shop.qfc.heal(&mut profile, &mut rng, &log);
        }
        // nova.resume: the equipped captain does not spend during the server's downtime
        profile.shared = game.cfg.multiplayer;
        let now = lo_core::pytime::now();
        game.shop.nova.resume(&mut profile, now);
        let event_points = Mutex::new(game.event_points.clone());
        Player {
            game,
            profile: Mutex::new(profile),
            kind,
            presence: Mutex::new(Presence {
                last: now,
                entry: now,
                ended: None,
            }),
            seat: Arc::default(),
            kick: Mutex::default(),
            hidden_buttons: Mutex::default(),
            hangar_closed: AtomicBool::new(false),
            map: Mutex::default(),
            group: Default::default(),
            fight: Mutex::default(),
            captured: Mutex::default(),
            inbox: Mutex::default(),
            event_points,
            monthly: Mutex::default(),
        }
    }

    /// The data and systems every player shares.
    pub fn shared(&self) -> Arc<Game> {
        self.game.clone()
    }

    pub fn lock(&self) -> MutexGuard<'_, Profile> {
        self.profile.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn presence(&self) -> MutexGuard<'_, Presence> {
        self.presence.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A connection plays with this player.
    pub fn connected(&self) -> bool {
        self.seat.try_lock().is_err()
    }

    pub fn finished(&self) -> bool {
        self.presence().ended.is_some()
    }

    pub fn touch(&self) {
        self.presence().last = lo_core::pytime::now();
    }

    pub fn end(&self) {
        self.presence().ended.get_or_insert(lo_core::pytime::now());
    }

    pub fn uid(&self) -> i64 {
        self.lock().user_id().unwrap_or(0)
    }

    pub(crate) fn uid_of(&self, p: &lo_save::Profile) -> i64 {
        p.user_id().unwrap_or(0)
    }

    /// Has a session that plays.
    pub(crate) fn playing(&self) -> bool {
        self.inbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    pub fn name(&self) -> String {
        self.lock().d["pilot"]["userName"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }

    /// Hands something to the session that plays; without one it comes back.
    pub(crate) fn tell(&self, m: crate::FromMap) -> Result<(), Box<crate::FromMap>> {
        let inbox = self.inbox.lock().unwrap_or_else(|e| e.into_inner());
        match &*inbox {
            Some(tx) => tx.send(m).map_err(|e| Box::new(e.0)),
            None => Err(Box::new(m)),
        }
    }

    /// Guest or the server's own player, for the GM console and admin mode.
    pub fn who(&self) -> lo_game::login_markers::Player {
        lo_game::login_markers::Player {
            guest: matches!(self.kind, Kind::Guest(_)),
            host: matches!(self.kind, Kind::Main),
        }
    }

    /// The chat's address for a guest: the one they reach this server with.
    pub(crate) fn chat_host(&self) -> Option<String> {
        let Kind::Guest(g) = &self.kind else {
            return None;
        };
        let text = |m: &Mutex<String>| m.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let host = Some(text(&g.address))
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| text(&g.ip));
        Some(format!("{host}:{}", lo_chat::PORT))
    }

    /// Ends the connection that plays, if there is one.
    pub fn hand_over(&self) {
        self.kick
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .notify_one();
    }

    /// The last save version goes to the guest's panel (`Guest.publish`).
    pub(crate) fn publish(&self, p: &Profile) {
        if let Kind::Guest(g) = &self.kind {
            let mut out = g.published.lock().unwrap_or_else(|e| e.into_inner());
            *out = (p.export().into_owned(), out.1 + 1);
            drop(out);
            g.changed.notify_waiters();
        }
    }
}
