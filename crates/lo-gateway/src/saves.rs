//! The server's saves as the players see them: list, join, leave, and with the Discord sign-in create, rename and delete.

use crate::{Gateway, Reply, User, equal, log, refused, sign_in_first, text};
use lo_core::settings::truthy;
use lo_panel::saves_api as store;
use serde_json::{Value, json};
use std::collections::HashMap;

/// What the client's save card shows (`profile_summary`).
const CARD: [&str; 7] = [
    "map", "credits", "uridium", "honor", "ep", "clan", "play_sec",
];

impl Gateway {
    fn read(&self, save: &str) -> Value {
        let path = self.layout.slot_dir(save).join("profile.json");
        let d = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        d.filter(Value::is_object).unwrap_or(json!({}))
    }

    /// Every save; with the Discord sign-in only the user's.
    pub(crate) fn saves(&self, user: Option<&User>) -> Vec<Value> {
        let mut out = Vec::new();
        for s in store::slots(&self.layout) {
            let meta = Value::Object(store::meta(&self.layout, &s));
            if self.cfg.discord_on() {
                let owner = text(&meta["discord"], "id");
                if user.is_none_or(|u| u.id != owner) {
                    continue;
                }
            }
            let d = self.read(&s);
            let sm = store::summary_of(&self.layout, &s);
            let open = self.sessions().values().any(|v| *v == s);
            let name = Some(text(&meta, "name")).filter(|n| !n.is_empty());
            let mut e = json!({
                "id": s, "name": name.unwrap_or(s.clone()), "pilot": sm["pilot"],
                "level": d["pilot"].get("level").cloned().unwrap_or(json!(1)),
                "company": sm.get("company").cloned().unwrap_or(json!("?")), "ship": d["ship"]["typeId"],
                "main": s == self.cfg.main, "open": open, "auto": truthy(&meta["auto_mode"]),
                "ship_name": sm["ship"],
            });
            for k in CARD {
                e[k] = sm[k].clone();
            }
            out.push(e);
        }
        out
    }

    fn find(&self, user: Option<&User>, id: &str) -> Option<Value> {
        self.saves(user).into_iter().find(|s| s["id"] == id)
    }

    pub(crate) async fn join(&self, body: &Value, user: Option<&User>) -> Reply {
        let c = &self.cfg;
        if c.discord_on() && user.is_none() {
            return sign_in_first();
        }
        if !c.password.is_empty() && !equal(&text(body, "password"), &c.password) {
            return refused(403, "password", "Wrong server password.");
        }
        let save = text(body, "save");
        if self.find(user, &save).is_none() {
            return refused(404, "save", "Save not found.");
        }
        if save == c.main {
            return refused(
                409,
                "main",
                "This save is played on the server's own computer.",
            );
        }
        if let Some(auto) = body.get("auto_login").map(truthy) {
            // the client's "Log in automatically"
            let _one = self.writes.lock().unwrap_or_else(|e| e.into_inner());
            let meta = store::meta(&self.layout, &save);
            if meta.get("auto_login").is_some_and(truthy) != auto {
                store::set_meta(&self.layout, &save, &[("auto_login", json!(auto))]);
            }
        }
        let route = self.layout.slot_dir(&save).join("profile.json");
        let b = json!({"record": save, "route": route.display().to_string()});
        let (code, out) = self.game_request("/local/add", b).await;
        if let Some(session) = out["session"].as_str().filter(|_| code == 200) {
            self.sessions().insert(session.to_string(), save.clone());
            log(&format!(
                "remote player joined: save {save}, id on the server {}",
                out["uid"]
            ));
        }
        (code, out)
    }

    pub(crate) async fn leave(&self, body: &Value) -> Reply {
        let session = text(body, "session");
        let save = self.sessions().remove(&session);
        let Some(save) = save else {
            return refused(404, "session", "Unknown session.");
        };
        let b = json!({"session": session});
        let (code, out) = self.game_request("/local/remove", b).await;
        log(&format!("remote player left: save {save} ({code})"));
        (code, out)
    }

    pub(crate) fn profile(&self, q: &HashMap<String, String>) -> Reply {
        let save = q
            .get("session")
            .and_then(|s| self.sessions().get(s).cloned());
        match save {
            Some(s) => (200, json!({"save": s, "profile": self.read(&s)})),
            None => refused(404, "session", "Unknown session."),
        }
    }

    /// The signed-in player who may manage saves.
    fn manager<'a>(&self, user: Option<&'a User>) -> Result<&'a User, Reply> {
        if !self.cfg.discord_on() {
            let why = "Saves can only be managed with the Discord sign-in.";
            return Err(refused(403, "login", why));
        }
        user.ok_or_else(sign_in_first)
    }

    /// A save the player may rename or delete.
    fn own_save(&self, user: &User, id: &str) -> Result<String, Reply> {
        let Some(s) = self.find(Some(user), id) else {
            return Err(refused(404, "save", "Save not found."));
        };
        if s["main"] == true || s["open"] == true {
            let why = "This save is being played: close the game first.";
            return Err(refused(409, "busy", why));
        }
        Ok(id.to_string())
    }

    pub(crate) fn rename(&self, body: &Value, user: Option<&User>) -> Reply {
        let _one = self.writes.lock().unwrap_or_else(|e| e.into_inner());
        let own = self.manager(user).and_then(|u| {
            let s = self.own_save(u, &text(body, "save"))?;
            Ok((u, s))
        });
        let (u, save) = match own {
            Ok(v) => v,
            Err(e) => return e,
        };
        let name = text(body, "name");
        let name: String = name.trim().chars().take(60).collect();
        if name.is_empty() {
            return refused(400, "name", "The name cannot be empty.");
        }
        store::set_meta(&self.layout, &save, &[("name", json!(name))]);
        log(&format!("remote player {} renamed save {save}", u.id));
        (200, json!({"ok": true}))
    }

    /// To the trash: recoverable on the panel.
    pub(crate) fn delete(&self, body: &Value, user: Option<&User>) -> Reply {
        let _one = self.writes.lock().unwrap_or_else(|e| e.into_inner());
        let own = self.manager(user).and_then(|u| {
            let s = self.own_save(u, &text(body, "save"))?;
            Ok((u, s))
        });
        let (u, save) = match own {
            Ok(v) => v,
            Err(e) => return e,
        };
        match store::delete(&self.layout, &json!({"id": save})) {
            Ok(v) => {
                let file = text(&v, "file");
                log(&format!(
                    "remote player {} deleted save {save} (in the trash: {file})",
                    u.id
                ));
                (200, json!({"ok": true}))
            }
            Err(_) => refused(409, "busy", "The save folder is in use; try again later."),
        }
    }

    /// Is this pilot name used by a save of the server (any account, case ignored)?
    fn pilot_taken(&self, name: &str) -> bool {
        let n = name.trim().to_lowercase();
        store::slots(&self.layout).iter().any(|s| {
            let d = self.read(s);
            text(&d["pilot"], "userName").trim().to_lowercase() == n
        })
    }

    /// A new save for the signed-in player, linked to their account.
    pub(crate) fn create(&self, body: &Value, user: Option<&User>) -> Reply {
        let user = match self.manager(user) {
            Ok(u) => u,
            Err(e) => return e,
        };
        let limit = self.cfg.save_limit;
        if limit <= 0 {
            let why = "This server does not let players create saves: ask its admin.";
            return refused(403, "create", why);
        }
        // one at a time: the checks and the creation together
        let _one = self.writes.lock().unwrap_or_else(|e| e.into_inner());
        let with = |mut r: Reply, arg: Value| {
            r.1["args"] = json!([arg]);
            r
        };
        if self.saves(Some(user)).len() as i64 >= limit {
            let why = "You already have %s save(s) on this server, the most it allows.";
            return with(refused(409, "limit", why), json!(limit));
        }
        let pilot = text(body, "pilot").trim().to_string();
        if lo_game::name_problem(&pilot).is_some() {
            let why = "The pilot name must be 3-20 characters, without %s.";
            return with(refused(400, "name", why), json!(lo_game::NAME_SHOWN));
        }
        let company = text(body, "company").trim().parse::<i64>().unwrap_or(0);
        if !(1..=3).contains(&company) {
            return refused(400, "company", "Choose a company (MMO, EIC or VRU).");
        }
        if self.pilot_taken(&pilot) {
            let why = "This pilot name is already taken on this server.";
            return refused(409, "name", why);
        }
        let new = json!({
            "name": pilot, "pilot": pilot, "company": company, "set_active": false,
            "settings_source": Some(&self.cfg.main).filter(|m| !m.is_empty()),
        });
        let made = store::create(&self.layout, &new);
        let id = match made {
            Ok(v) => text(&v, "id"),
            Err(e) => {
                log(&format!("remote player {}: save not created: {e}", user.id));
                return refused(400, "create", "The save could not be created.");
            }
        };
        store::set_meta(&self.layout, &id, &[("discord", user.json())]);
        log(&format!(
            "remote player {} created save {id} ({pilot})",
            user.id
        ));
        (200, json!({"ok": true, "save": id}))
    }
}
