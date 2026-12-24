//! The map aliens' abilities: summons (on hit, at an HP threshold, on death), the threshold kamikaze and the
//! low-HP flight, on `MapState` alone.

use lo_core::{EntityId, PlayerId};
use lo_world::alien::AlienKind;
use lo_world::msg::SessionMsg;
use lo_world::state::MapState;
use lo_world::{Pos, Weapon};
use serde_json::json;

fn ship(player: PlayerId, x: f64) -> lo_world::ShipSnapshot {
    lo_world::ShipSnapshot {
        player,
        name: "p".into(),
        map: 1,
        pos: Pos::new(x, 0.0),
        speed: 300.0,
        hp: 1000,
        shield: 0,
        faction: 0,
    }
}

fn kind(tip: &str, hp: i64, abilities: serde_json::Value) -> AlienKind {
    AlienKind {
        name: tip.to_string(),
        hp,
        speed: 100.0,
        damage: 0,
        range: 550.0,
        period: 1.0,
        abilities,
        tip: tip.to_string(),
        ..AlienKind::default()
    }
}

fn state(kinds: Vec<(&str, AlienKind)>, low_hp: serde_json::Value) -> MapState {
    let mut m = MapState::new(1);
    m.configure(1800.0, 250.0, 1000.0, 1150.0);
    m.set_kinds(
        kinds.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        low_hp,
        (21000.0, 13100.0),
        vec!["hp".into(), "shield".into(), "damage".into()],
    );
    m
}

fn weapon(damage: i64) -> Weapon {
    Weapon {
        damage,
        range: 2000.0,
        cooldown: 0.0,
        attack_type: 1,
    }
}

fn packets(rx: &mut tokio::sync::mpsc::UnboundedReceiver<SessionMsg>) -> Vec<String> {
    let mut out = Vec::new();
    while let Ok(m) = rx.try_recv() {
        if let SessionMsg::Packets(ps) = m {
            out.extend(ps.into_iter().map(|p| p.class.to_string()));
        }
    }
    out
}

#[test]
fn a_hit_summons_the_helpers() {
    let helper = kind("helper", 10, json!({}));
    let summoner = kind(
        "summoner",
        1000,
        json!({"summon_on_hit": {"type": "helper", "count": 2, "max_count": 4, "cooldown_sec": 10}}),
    );
    let mut m = state(vec![("helper", helper), ("summoner", summoner)], json!({}));
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(
        kind(
            "summoner",
            1000,
            json!({"summon_on_hit": {"type": "helper", "count": 2, "max_count": 4, "cooldown_sec": 10}}),
        ),
        Pos::new(500.0, 0.0),
    );
    assert!(matches!(
        m.attack(PlayerId(1), id, &weapon(10), 1.0),
        lo_world::AttackResult::Hit { .. }
    ));
    m.step(1.1);
    // The summoner plus its two helpers (the third hit would be capped by max_count).
    assert_eq!(m.alien_count(), 3);
}

#[test]
fn the_hp_threshold_summons_once() {
    let helper = kind("helper", 10, json!({}));
    let summoner = kind(
        "threshold",
        100,
        json!({"summon_at_hp_threshold": [{"ratio": 0.5, "type": "helper", "count": 2}]}),
    );
    let mut m = state(vec![("helper", helper), ("summoner", summoner)], json!({}));
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(
        kind(
            "threshold",
            100,
            json!({"summon_at_hp_threshold": [{"ratio": 0.5, "type": "helper", "count": 2}]}),
        ),
        Pos::new(500.0, 0.0),
    );
    // Above the ratio: nothing.
    m.attack(PlayerId(1), id, &weapon(10), 1.0);
    m.step(1.1);
    assert_eq!(m.alien_count(), 1);
    // Below it: two helpers, only once.
    assert_eq!(m.alien_hp(id), Some(90));
    m.attack(PlayerId(1), id, &weapon(40), 2.0);
    m.step(2.1);
    assert_eq!(m.alien_count(), 3);
    m.attack(PlayerId(1), id, &weapon(1), 3.0);
    m.step(3.1);
    assert_eq!(m.alien_count(), 3);
}

#[test]
fn death_spawns_its_helpers() {
    let helper = kind("helper", 10, json!({}));
    let boss = kind(
        "boss",
        100,
        json!({"spawn_on_death": [{"type": "helper", "count": 2}]}),
    );
    let mut m = state(vec![("helper", helper), ("boss", boss)], json!({}));
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(
        kind(
            "boss",
            100,
            json!({"spawn_on_death": [{"type": "helper", "count": 2}]}),
        ),
        Pos::new(500.0, 0.0),
    );
    assert!(matches!(
        m.attack(PlayerId(1), id, &weapon(200), 1.0),
        lo_world::AttackResult::Killed { .. }
    ));
    assert_eq!(m.alien_count(), 2);
}

#[test]
fn the_kamikaze_explodes_at_the_threshold() {
    let barracuda = kind(
        "barracuda",
        100,
        json!({"kamikaze_threshold": {"ratio": 0.5, "wait_sec": 0.0, "approach_sec": 5.0, "radius": 500.0, "damage_hp_ratio": 0.1}}),
    );
    let mut m = state(vec![("barracuda", barracuda)], json!({}));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(
        kind(
            "barracuda",
            100,
            json!({"kamikaze_threshold": {"ratio": 0.5, "wait_sec": 0.0, "approach_sec": 5.0, "radius": 500.0, "damage_hp_ratio": 0.1}}),
        ),
        Pos::new(100.0, 0.0),
    );
    let _ = m.attack(PlayerId(1), id, &weapon(60), 1.0);
    m.step(2.0);
    let classes = packets(&mut rx);
    assert!(
        classes.contains(&"AttackHitCommand".to_string()),
        "{classes:?}"
    );
    assert!(classes.iter().any(|c| c == "ShipDestroyedCommand"));
    assert_eq!(m.alien_count(), 0);
}

#[test]
fn a_low_hp_alien_flees_and_repairs() {
    let low = json!({"ratio": 0.5, "return_ratio": 0.9,
                     "regeneration": {"hp_ratio_per_sec": 0.1, "cooldown_sec": 0.0}});
    let strauner = kind("streuner", 100, json!({}));
    let mut m = state(vec![("streuner", strauner)], low);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(kind("streuner", 100, json!({})), Pos::new(500.0, 0.0));
    let _ = m.attack(PlayerId(1), id, &weapon(60), 1.0);
    m.step(1.5);
    let classes = packets(&mut rx);
    assert!(classes.contains(&"MoveCommand".to_string()), "{classes:?}");
    // It runs to the corner; once it parks it repairs.
    m.step(200.0);
    m.step(201.0);
    assert!(m.alien_hp(id).unwrap_or(0) >= 40);
    assert_eq!(m.alien_count(), 1);
    let _ = EntityId(0);
}

fn emperor() -> AlienKind {
    kind(
        "emperor",
        1000,
        json!({
            "disappear": {"damage": 100, "fake": 2, "distance": 1500, "explosion": 500,
                          "explosion_radius": 500, "fake_lifetime_sec": 90,
                          "hp_sec": 100, "shield_per_sec": 100},
        }),
    )
}

#[test]
fn a_disappearing_emperor_vanishes_and_leaves_fakes() {
    let mut m = state(vec![("emperor", emperor())], json!({}));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 1000.0), tx);
    let id = m.spawn_alien(emperor(), Pos::new(1500.0, 1000.0));
    let _ = m.attack(PlayerId(1), id, &weapon(100), 1.0);
    // It teleported (a ring spot around the player) and left two fakes.
    let pos = m.alien_pos(id, 1.0).expect("the emperor");
    assert_ne!(pos, Pos::new(1500.0, 1000.0), "{pos:?}");
    assert_eq!(m.alien_count(), 3);
    let mut deselected = false;
    while let Ok(msg) = rx.try_recv() {
        if matches!(msg, SessionMsg::Deselect { id: d } if d == id) {
            deselected = true;
        }
    }
    assert!(deselected);
    // The fakes leave after their lifetime; the real one stays.
    m.step(100.0);
    assert_eq!(m.alien_count(), 1);
}

#[test]
fn a_hidden_emperor_refills() {
    let mut m = state(vec![("emperor", emperor())], json!({}));
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 1000.0), tx);
    let id = m.spawn_alien(emperor(), Pos::new(1500.0, 1000.0));
    let _ = m.attack(PlayerId(1), id, &weapon(100), 2.0);
    assert_eq!(m.alien_hp(id), Some(900));
    m.step(3.0);
    assert_eq!(m.alien_hp(id), Some(1000));
}

#[test]
fn a_killed_emperor_fake_explodes_on_the_player() {
    let fake = kind(
        "fake",
        1,
        json!({"explode_on_death": {"damage": 300, "radius": 500.0}}),
    );
    let mut m = state(vec![("fake", fake)], json!({}));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(
        kind(
            "fake",
            1,
            json!({"explode_on_death": {"damage": 300, "radius": 500.0}}),
        ),
        Pos::new(100.0, 0.0),
    );
    assert!(matches!(
        m.attack(PlayerId(1), id, &weapon(10), 1.0),
        lo_world::AttackResult::Killed { .. }
    ));
    let classes = packets(&mut rx);
    assert!(
        classes.contains(&"AttackHitCommand".to_string()),
        "{classes:?}"
    );
    // The blast hit the player: 300 off the hull.
    assert_eq!(m.ship(PlayerId(1)).map(|s| s.hp), Some(700));
}

#[test]
fn a_weak_player_deals_less_damage() {
    let target = kind("pirate", 1000, json!({}));
    let mut m = state(vec![("pirate", target)], json!({}));
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(kind("pirate", 1000, json!({})), Pos::new(500.0, 0.0));
    m.apply_effect(
        Some(PlayerId(1)),
        None,
        "weakness",
        60.0,
        json!(0.1),
        Some("kapsul_1"),
        1.0,
    );
    assert!(matches!(
        m.attack(PlayerId(1), id, &weapon(100), 1.0),
        lo_world::AttackResult::Hit { damage: 90, .. }
    ));
}

#[test]
fn a_summoner_is_invulnerable_while_its_helpers_live() {
    let abilities = json!({
        "summon_on_hit": {"type": "interceptor", "count": 1, "max_count": 2, "cooldown_sec": 10},
        "invulnerable_while_summons_live": true,
    });
    let interceptor = kind("interceptor", 10, json!({}));
    let mut m = state(
        vec![
            ("interceptor", interceptor),
            ("battleray", kind("battleray", 100, abilities.clone())),
        ],
        json!({}),
    );
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(kind("battleray", 100, abilities), Pos::new(500.0, 0.0));
    // The first hit lands (no helper yet) and summons one.
    let first = m.attack(PlayerId(1), id, &weapon(50), 1.0);
    m.step(1.1);
    assert_eq!(m.alien_count(), 2);
    assert_eq!(m.alien_hp(id), Some(50));
    assert!(matches!(
        first,
        lo_world::AttackResult::Hit { damage: 50, .. }
    ));
    // While the helper lives, the hits do nothing.
    let second = m.attack(PlayerId(1), id, &weapon(50), 2.0);
    assert!(matches!(
        second,
        lo_world::AttackResult::Hit { damage: 0, .. }
    ));
    assert_eq!(m.alien_hp(id), Some(50));
    // Once the helper is gone, the hits land again.
    let helper = m
        .aliens_in_view(PlayerId(1), 2.0)
        .iter()
        .map(|(id, _, _)| *id)
        .find(|a| *a != id)
        .expect("the helper");
    let _ = m.attack(PlayerId(1), helper, &weapon(50), 2.0);
    let third = m.attack(PlayerId(1), id, &weapon(30), 3.0);
    assert!(matches!(
        third,
        lo_world::AttackResult::Hit { damage: 30, .. }
    ));
}

#[test]
fn reverse_controls_below_the_ratio() {
    let kind_ = kind(
        "boss",
        100,
        json!({"reverse_controls": {"hp_ratio": 0.5, "sec": 5}}),
    );
    let mut m = state(vec![("boss", kind_.clone())], json!({}));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(kind_, Pos::new(500.0, 0.0));
    let _ = m.attack(PlayerId(1), id, &weapon(60), 1.0);
    let mut on = None;
    let mut logged = false;
    while let Ok(msg) = rx.try_recv() {
        match msg {
            SessionMsg::Packets(ps) => {
                for p in ps {
                    if p.class == "VisualModifierCommand" {
                        on = p.data["activated"].as_bool();
                    }
                }
            }
            SessionMsg::Log(line) => {
                logged |= line.contains("reversed the controls (5 s)");
            }
            _ => {}
        }
    }
    assert_eq!(on, Some(true), "the controls were not reversed");
    assert!(logged);
    m.step(7.0);
    let mut off = None;
    while let Ok(msg) = rx.try_recv() {
        if let SessionMsg::Packets(ps) = msg {
            for p in ps {
                if p.class == "VisualModifierCommand" {
                    off = p.data["activated"].as_bool();
                }
            }
        }
    }
    assert_eq!(off, Some(false), "the visual did not close");
}

#[test]
fn reverse_shot_and_slowing_shots_on_a_laser_hit() {
    let mut k = kind(
        "turret",
        100,
        json!({"reverse_shot": {"sec": 4, "cooldown_sec": 8},
               "slowing_shots": {"speed": 120, "sec": 5, "range": 300, "visual": "SAB_SHOT"}}),
    );
    k.damage = 10;
    k.data = json!({"hit": 1.0});
    k.damage = 50;
    let mut m = state(vec![("turret", k.clone())], json!({}));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(k, Pos::new(200.0, 0.0));
    let _ = m.attack(PlayerId(1), id, &weapon(1), 1.0);
    m.step(2.0);
    let mut visual = false;
    let mut sab = false;
    while let Ok(msg) = rx.try_recv() {
        if let SessionMsg::Packets(ps) = msg {
            for p in ps {
                if p.class == "VisualModifierCommand" && p.data["activated"] == json!(true) {
                    visual = true;
                }
                if p.class == "LegacyModule"
                    && p.data["message"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("0|n|SAB_SHOT|"))
                {
                    sab = true;
                }
            }
        }
    }
    assert!(visual, "reverse_shot did not reverse the controls");
    assert!(sab, "slowing_shots did not send its visual");
    assert!(
        m.player_effects(PlayerId(1))
            .is_some_and(|e| e.slow(2.0) > 0.0 || !e.get("speed_limit", 2.0).is_empty()),
        "the slowing effect is missing"
    );
}

#[test]
fn a_dying_summoner_scatters_its_children() {
    let abilities = json!({
        "summon_on_hit": {"type": "protegit", "count": 2, "max_count": 4, "cooldown_sec": 10},
        "summons_scatter_on_death": {"lifetime_sec": [10, 20]},
    });
    let protegit = kind("protegit", 10, json!({}));
    let mut m = state(
        vec![
            ("protegit", protegit),
            ("cubikon", kind("cubikon", 100, abilities.clone())),
        ],
        json!({}),
    );
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(kind("cubikon", 100, abilities), Pos::new(500.0, 0.0));
    let _ = m.attack(PlayerId(1), id, &weapon(10), 1.0);
    m.step(1.1);
    assert_eq!(m.alien_count(), 3);
    // The death scatters the two helpers: no chase, a lifetime, then gone.
    assert!(matches!(
        m.attack(PlayerId(1), id, &weapon(200), 2.0),
        lo_world::AttackResult::Killed { .. }
    ));
    assert_eq!(m.alien_count(), 2);
    m.step(30.0);
    assert_eq!(m.alien_count(), 0);
}

#[test]
fn a_launcher_fires_a_whole_salvo() {
    let launcher = kind(
        "annihilator",
        1000,
        json!({"rocket": {"damage": 1000, "cooldown_sec": 5, "launcher": true, "count": 3}}),
    );
    let mut m = state(vec![("annihilator", launcher)], json!({}));
    m.set_rockets(json!({}), 23);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(
        kind(
            "annihilator",
            1000,
            json!({"rocket": {"damage": 1000, "cooldown_sec": 5, "launcher": true, "count": 3}}),
        ),
        Pos::new(500.0, 0.0),
    );
    let _ = m.attack(PlayerId(1), id, &weapon(1), 1.0);
    m.step(2.0);
    let mut salvo = None;
    while let Ok(msg) = rx.try_recv() {
        if let SessionMsg::Packets(ps) = msg {
            for p in ps {
                if p.class == "HellstormAttackCommand" {
                    salvo = Some(p.data);
                }
            }
        }
    }
    let salvo = salvo.expect("a HellstormAttackCommand");
    assert_eq!(salvo["currentLoad"], serde_json::json!(3));
    assert_eq!(
        salvo["rocketType"]["typeValue"],
        serde_json::json!(23),
        "{salvo:?}"
    );
    // The last rocket arrives after `salvo_time` (1.633 s here) and hits.
    // (a rocket may miss: the next salvos follow every 5 s)
    let mut classes = Vec::new();
    for t in 4..60 {
        m.step(t as f64);
        classes.extend(packets(&mut rx));
    }
    assert!(
        classes.contains(&"AttackHitCommand".to_string()),
        "{classes:?}"
    );
}

#[test]
fn a_special_rocket_applies_its_effect() {
    let hexor = kind(
        "hexor",
        1000,
        json!({"rocket": {"rockets": ["ammunition_specialammo_r-ic3"], "cooldown_sec": 15}}),
    );
    let mut m = state(vec![("hexor", hexor)], json!({}));
    m.set_rockets(
        json!({"ammunition_specialammo_r-ic3": {"uid": 18, "damage": 0, "effect": {"frozen": [1, 2]}}}),
        23,
    );
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 0.0), tx);
    let id = m.spawn_alien(
        kind(
            "hexor",
            1000,
            json!({"rocket": {"rockets": ["ammunition_specialammo_r-ic3"], "cooldown_sec": 15}}),
        ),
        Pos::new(300.0, 0.0),
    );
    let _ = m.attack(PlayerId(1), id, &weapon(1), 1.0);
    m.step(2.0);
    // The legacy rocket line carries the special rocket's uid.
    let mut legacy = None;
    while let Ok(msg) = rx.try_recv() {
        if let SessionMsg::Packets(ps) = msg {
            for p in ps {
                if p.class == "LegacyModule" {
                    legacy = p.data["message"].as_str().map(str::to_string);
                }
            }
        }
    }
    let line = legacy.expect("the rocket's legacy line");
    assert!(line.ends_with("|18|0|0"), "{line}");
    m.step(3.0);
    assert!(
        m.player_effects(PlayerId(1)).is_some_and(|e| e.frozen(3.0)),
        "the R-IC3's freeze did not land"
    );
}

#[test]
fn an_emperor_spawns_and_collects_capsules() {
    let emperor = kind(
        "emperor",
        1000,
        json!({
            "speed_skill": {"speed": 380, "shield_ratio": 0.1},
            "capsules": {"count": 1, "interval_sec": 60, "collect_ms": 1000,
                         "harvest_distance": 150, "hp": 0.1, "shield": 0.1, "damage": 0.1},
        }),
    );
    let mut m = state(vec![("emperor", emperor)], json!({}));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    m.join(ship(PlayerId(1), 1000.0), tx);
    let id = m.spawn_alien(
        kind(
            "emperor",
            1000,
            json!({
                "speed_skill": {"speed": 380, "shield_ratio": 0.1},
                "capsules": {"count": 1, "interval_sec": 60, "collect_ms": 1000,
                             "harvest_distance": 150, "hp": 0.1, "shield": 0.1, "damage": 0.1},
            }),
        ),
        Pos::new(1500.0, 1000.0),
    );
    // The first step speeds it up (shield 0) and drops a capsule.
    let mut classes = Vec::new();
    let mut collected = false;
    let mut t = 2.0;
    for _ in 0..120 {
        m.step(t);
        t += 0.5;
        classes.extend(packets(&mut rx));
        if m.capsule_count() == 0 {
            collected = true;
            break;
        }
    }
    assert!(
        classes.contains(&"AssetCreateCommand".to_string()),
        "{classes:?}"
    );
    assert!(collected, "the emperor never collected its capsule");
    assert!(
        classes.contains(&"EmperorSibelonBuffRingCommand".to_string()),
        "{classes:?}"
    );
    assert!(m.alien_hp(id).is_some());
}
