//! What the ships' abilities change in a hit (`ship_ability`, `world.hurt_hero`, `world.hit_npc`), on `MapState` alone.

use lo_core::{EntityId, PlayerId};
use lo_world::alien::AlienKind;
use lo_world::state::MapState;
use lo_world::{Blow, Defense, Pos, SessionMsg};
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;

const P: PlayerId = PlayerId(1);

fn map(hp: i64) -> (MapState, UnboundedReceiver<SessionMsg>) {
    let mut m = MapState::new(1);
    m.configure(1000.0, 250.0, 1000.0, 1150.0);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let ship = lo_world::ShipSnapshot {
        player: P,
        name: "p".into(),
        map: 1,
        pos: Pos::new(1000.0, 1000.0),
        speed: 300.0,
        hp,
        shield: 0,
        faction: 0,
    };
    m.join(ship, tx);
    (m, rx)
}

fn alien(shield: i64) -> AlienKind {
    AlienKind {
        name: "a".into(),
        tip: "a".into(),
        hp: 10_000,
        shield,
        speed: 100.0,
        range: 550.0,
        period: 1.0,
        damage: 100,
        shield_absorb: 0.5,
        ..AlienKind::default()
    }
}

fn protect(m: &mut MapState, d: Defense) {
    let d = Defense {
        max_hp: 1000,
        hp: 1000,
        ..d
    };
    m.set_defense(P, d);
}

fn left(m: &MapState, id: EntityId) -> (i64, i64) {
    let a = m.alien(id).expect("the alien is alive");
    (a.hp, a.shield)
}

fn saved(rx: &mut UnboundedReceiver<SessionMsg>) -> Vec<bool> {
    let mut out = Vec::new();
    while let Ok(m) = rx.try_recv() {
        if let SessionMsg::Saved { last_stand } = m {
            out.push(last_stand);
        }
    }
    out
}

#[test]
fn volt_backup_then_last_stand_keep_the_ship_alive() {
    let (mut m, mut rx) = map(1000);
    protect(
        &mut m,
        Defense {
            undying: 3.0,
            ..Defense::default()
        },
    );
    assert!(!m.damage(P, 5000));
    assert_eq!(saved(&mut rx), vec![false]);
    // no damage for a while
    assert!(!m.damage(P, 5000));

    let (mut m, mut rx) = map(1000);
    protect(
        &mut m,
        Defense {
            last_stand: true,
            ..Defense::default()
        },
    );
    assert!(!m.damage(P, 5000));
    assert_eq!(saved(&mut rx), vec![true]);
    assert!(m.damage(P, 5000), "it works once");
}

#[test]
fn a_marked_alien_takes_more_and_a_weak_shield_melts_faster() {
    let (mut m, _rx) = map(1000);
    let id = m.spawn_alien(alien(4000), Pos::new(1300.0, 1000.0));
    let shot = Blow {
        damage: 1000,
        attack_type: 1,
        ..Blow::default()
    };
    m.strike(P, id, &shot, 0.0);
    assert_eq!(left(&m, id), (9500, 3500));
    m.apply_effect(
        None,
        Some(id),
        "shield_damage_taken",
        60.0,
        json!(1.5),
        Some("d"),
        0.0,
    );
    m.strike(P, id, &shot, 0.0);
    assert_eq!(left(&m, id), (9000, 2750));
    m.cure(id, "d");
    m.apply_effect(
        None,
        Some(id),
        "damage_bonus",
        60.0,
        json!(0.1),
        Some("t"),
        0.0,
    );
    m.strike(P, id, &shot, 0.0);
    assert_eq!(left(&m, id), (8450, 2200));
    // corroded by the pilot's own cannon: 10% more on top
    let corroded = Blow { more: 0.1, ..shot };
    m.strike(P, id, &corroded, 0.0);
    assert_eq!(left(&m, id), (7850, 1600));
}

#[test]
fn half_of_the_shield_goes_and_comes_back() {
    let (mut m, _rx) = map(1000);
    let id = m.spawn_alien(alien(4000), Pos::new(1300.0, 1000.0));
    assert_eq!(m.shield_off(id, 0.5), 2000);
    assert_eq!(left(&m, id), (10_000, 2000));
    m.shield_back(id, 5000);
    assert_eq!(left(&m, id), (10_000, 4000), "never above its own");
}

#[test]
fn venom_eats_the_hull_and_kills_for_its_pilot() {
    let (mut m, _rx) = map(1000);
    let id = m.spawn_alien(alien(4000), Pos::new(1300.0, 1000.0));
    let extra = json!({"increase": 0, "max_count": 6000, "remaining": 50_000, "next": 0});
    let extra = extra.as_object().cloned().unwrap();
    m.afflict(P, id, "poison", 60.0, json!(6000), "v", extra, 0.0);
    m.step(0.1);
    assert_eq!(left(&m, id), (4000, 4000));
    m.step(1.2);
    assert!(m.alien(id).is_none());
}
