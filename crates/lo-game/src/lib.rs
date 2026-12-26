//! The game server (OpenOrbit's `game.py`, TCP 8081).
//!
//! Port status: the connection, the framing, the logs, `VersionRequest`, `KeepAlive`, and the login bundles of
//! `LoginRequest` and `ReadyRequest` (`bundles`) with the systems ported so far; the map simulation and the other systems
//! come next (see `docs/portage-jeu.md`). A request the server does not handle yet is logged as such and left unanswered.

pub mod achievement;
pub mod admin_mode;
pub mod apotheosis;
pub mod apotheosis_run;
pub mod appearance;
pub mod arena;
pub mod armory;
pub mod assembly;
pub mod assets;
pub mod astral;
pub mod auction;
pub mod autopilot;
pub mod bank;
pub mod battle_pass;
pub mod booster;
pub mod bundles;
pub mod cargo;
pub mod cbs;
pub mod cbs_assets;
pub mod chromin;
pub mod clan;
pub mod combat;
pub mod combat_items;
pub mod contacts;
pub mod ctb;
pub mod daily_rewards;
pub mod deathmatch;
pub mod dispatch;
pub mod ebl;
pub mod echoes;
pub mod editor;
pub mod event_appearances;
pub mod event_calendar;
pub mod event_end;
pub mod event_gates;
pub mod event_maps;
pub mod event_points;
pub mod event_portals;
pub mod event_rankings;
pub mod event_requests;
pub mod event_schedule;
pub mod event_systems;
pub mod expedition;
pub mod experiment;
pub mod extra_portals;
pub mod extras;
pub mod fever;
pub mod fiesta;
pub mod galactic_strife;
pub mod gate_check;
pub mod gate_run;
pub mod gates;
pub mod gm_console;
pub mod group;
pub mod infiltration;
pub mod invasion;
pub mod inventory;
pub mod items;
pub mod kill;
pub mod labyrinth;
pub mod lasers;
pub mod login_calendar;
pub mod login_markers;
pub mod loot;
pub mod mail;
pub mod map_layout;
pub mod map_links;
pub mod mimesis;
pub mod mode_passes;
pub mod mode_run;
pub mod monthly_rankings;
pub mod nova;
pub mod panel_view;
pub mod particle;
pub mod pet;
pub mod progression;
pub mod qfc;
pub mod quest;
pub mod quest_tracker;
pub mod radiation;
pub mod rankings;
pub mod ranks;
pub mod ready_tail;
pub mod resonator;
pub mod return_pass;
pub mod reward_renewal;
pub mod season;
pub mod sector_control;
pub mod settings_requests;
pub mod ship_ability;
pub mod ship_module;
pub mod shop;
pub mod shop_catalog;
pub mod shot;
pub mod skill_tree;
pub mod skylab;
pub mod social;
pub mod spaceball;
pub mod stats;
pub use lo_core::status_effects;
pub mod stores;
pub mod synthesis;
pub mod team_match;
pub mod technology;
pub mod templates;
pub mod tips;
pub mod upgrades;
pub mod vortex;
pub mod vortex_run;
pub mod world;
pub mod world_boss;
pub mod world_boss_run;

/// Characters a pilot name rejects (`names.ILLEGAL`), and how messages show them.
pub const NAME_ILLEGAL: &str = "<>@+'\"&%;/\\?|";
pub const NAME_SHOWN: &str = "< > @ + ' \" & % ; / \\ ? |";

/// `names.problem`: why a (trimmed) pilot name is refused, the same rule in the game and in the panel.
pub fn name_problem(name: &str) -> Option<&'static str> {
    if !(3..=20).contains(&name.chars().count()) {
        return Some("length");
    }
    // Python's `isprintable`: no control character, no separator but the space
    let hidden = |c: char| c.is_control() || (c.is_whitespace() && c != ' ');
    name.chars()
        .any(|c| NAME_ILLEGAL.contains(c) || hidden(c))
        .then_some("illegal")
}

/// Python's `repr()` of a string (single quotes unless it holds one).
pub fn py_repr(s: &str) -> String {
    let esc = s.replace('\\', "\\\\").replace('\'', "\\'");
    if s.contains('\'') && !s.contains('"') {
        format!("\"{s}\"")
    } else {
        format!("'{esc}'")
    }
}

/// `clan.is_banned`: staff names, racist or obscene words after folding look-alike digits.
pub fn name_banned(name: &str) -> bool {
    const BANNED: [&str; 15] = [
        "admin",
        "moderator",
        "gamemaster",
        "support",
        "bigpoint",
        "darkorbit",
        "communitymanager",
        "nazi",
        "hitler",
        "nigger",
        "orospu",
        "sikis",
        "amcik",
        "fuck",
        "porn",
    ];
    let folded: String = name
        .to_lowercase()
        .chars()
        .map(|c| match c {
            '0' => 'o',
            '1' => 'l',
            '3' => 'e',
            '4' => 'a',
            '5' => 's',
            '7' => 't',
            c => c,
        })
        .filter(|c| c.is_alphanumeric())
        .collect();
    BANNED.iter().any(|w| folded.contains(w)) || folded == "gm" || folded == "mod" || folded == "cm"
}
