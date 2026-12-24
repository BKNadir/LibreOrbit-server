//! Admin mode (OpenOrbit's `admin_mode.py`). Ported so far: whether the server's player is an admin, the admin ship look
//! and which moderator ships that player may own. The multi-client per-save settings, the spectator rule and the chat role
//! come with the friend server and the world.

use lo_core::settings::Settings;

/// The client's admin rank (the badge).
pub const BADGE: i64 = 6000;
/// The admin ships' looks (`SHIPS`); client 1.1.120 has no model for the two admincloak ships.
pub const SHIPS: [Option<&str>; 3] = [None, Some("ship_admin"), Some("ship_police")];
/// The moderator ships that are real ships on the server (`MOD_SHIPS`).
pub const MOD_SHIPS: [&str; 2] = ["ship_admin", "ship_police"];

/// `is_open`: admin mode is on for the server's player.
/// `CHAT_ROLE`: the role the client draws in the admin colour.
pub const CHAT_ROLE: &str = "admin";

/// `chat_role`: "admin" in the admin mode with the panel's `admin_chat`, otherwise "chatter".
pub fn chat_role(settings: &Settings) -> &'static str {
    if is_open(settings) && settings.switch("admin_chat") {
        CHAT_ROLE
    } else {
        "chatter"
    }
}

pub fn is_open(settings: &Settings) -> bool {
    settings.switch("admin_mode")
}

/// `admin_ship`: the admin ship's look, or `None` for the player's own ship.
pub fn admin_ship(settings: &Settings) -> Option<&'static str> {
    if !is_open(settings) {
        return None;
    }
    SHIPS[settings
        .level("admin_ship")
        .clamp(0, SHIPS.len() as i64 - 1) as usize]
}

/// `ship_allowed`: the moderator ships only for an admin, or for everyone with the setting
/// `mod_ships_players`.
pub fn ship_allowed(settings: &Settings, loot: &str) -> bool {
    if !MOD_SHIPS.contains(&loot) {
        return true;
    }
    is_open(settings) || settings.switch("mod_ships_players")
}

#[cfg(test)]
mod tests {
    use super::*;
    use lo_core::settings::Values;
    use serde_json::json;

    fn settings(v: serde_json::Value) -> Settings {
        Settings::fixed(Values::clean(&v))
    }

    #[test]
    fn admin_ship_and_moderator_ships() {
        let closed = settings(json!({}));
        assert!(!is_open(&closed));
        assert_eq!(admin_ship(&closed), None);
        assert!(!ship_allowed(&closed, "ship_admin"));
        assert!(ship_allowed(&closed, "ship_goliath"));

        let open = settings(json!({"admin_mode": true, "admin_ship": 1}));
        assert!(is_open(&open));
        assert_eq!(admin_ship(&open), Some("ship_admin"));
        assert!(ship_allowed(&open, "ship_police"));
        // a look the client no longer has (the admincloak ships) is read as the UFO
        let high = settings(json!({"admin_mode": true, "admin_ship": 9}));
        assert_eq!(admin_ship(&high), Some("ship_admin"));
    }
}
