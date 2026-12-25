//! The Smart Bomb and the EMP on `MapState` alone (`combat_items.mine_npc`, `combat_items.emp`).

use lo_core::PlayerId;
use lo_world::alien::AlienKind;
use lo_world::state::MapState;
use lo_world::{Blow, Pos};
use serde_json::json;

const P: PlayerId = PlayerId(1);

fn map() -> MapState {
    let mut m = MapState::new(1);
    m.configure(1800.0, 250.0, 1000.0, 1150.0);
    let (tx, _) = tokio::sync::mpsc::unbounded_channel();
    let ship = lo_world::ShipSnapshot {
        player: P,
        name: "p".into(),
        map: 1,
        pos: Pos::new(1000.0, 1000.0),
        speed: 300.0,
        hp: 1000,
        shield: 0,
        faction: 0,
    };
    m.join(ship, tx);
    m
}

fn alien(shield: i64) -> AlienKind {
    AlienKind {
        name: "a".into(),
        tip: "a".into(),
        hp: 1000,
        shield,
        speed: 100.0,
        range: 550.0,
        period: 1.0,
        data: json!({"hp": 1000, "shield": 500}),
        ..AlienKind::default()
    }
}

/// `(hull, shield)` after a blow that takes `(0, 0)`: what the map holds.
fn left(m: &MapState, id: lo_core::EntityId) -> (i64, i64) {
    let a = m.alien(id).expect("the alien is alive");
    (a.hp, a.shield)
}

#[test]
fn the_smart_bomb_takes_its_share_of_shield_and_hull() {
    let mut m = map();
    let near = m.spawn_alien(alien(500), Pos::new(1500.0, 1000.0));
    let bare = m.spawn_alien(alien(30), Pos::new(1000.0, 1500.0));
    let far = m.spawn_alien(alien(500), Pos::new(1700.0, 1000.0));
    m.bomb(P, 600.0, 0.2, 0.2, 1.0);
    assert_eq!(left(&m, near), (800, 400));
    // a shield weaker than the share does not add to the hull's
    assert_eq!(left(&m, bare), (800, 0));
    assert_eq!(left(&m, far), (1000, 500));
}

#[test]
fn a_hull_only_rocket_leaves_the_shield() {
    let mut m = map();
    let id = m.spawn_alien(alien(500), Pos::new(1500.0, 1000.0));
    let blow = Blow {
        damage: 300,
        hull_only: true,
        ..Default::default()
    };
    m.strike(P, id, &blow, 1.0);
    assert_eq!(left(&m, id), (700, 500));
}

#[test]
fn the_emp_makes_the_chasing_aliens_let_go() {
    let mut m = map();
    let chasing = m.spawn_alien(alien(0), Pos::new(1500.0, 1000.0));
    m.spawn_alien(alien(0), Pos::new(1000.0, 1500.0));
    m.provoke(P, chasing);
    assert_eq!(m.emp(P, 3.0, 10.0), 1);
    let a = m.alien(chasing).unwrap();
    assert_eq!((a.engaged, a.blocked), (None, 13.0));
    assert!(a.next_shot >= 13.0);
    assert_eq!(m.emp(P, 3.0, 10.0), 0);
}

#[test]
fn one_called_alien_at_a_time_and_it_hunts() {
    let mut m = map();
    let size = (21000.0, 13500.0);
    assert_eq!(m.call_alien(P, alien(0), 0.0, 0, size, 0.0), Ok(()));
    let again = m.call_alien(P, alien(0), 0.0, 9, size, 0.0);
    assert_eq!(again, Err("msg_aliencpu_npc_already_exists"));
    let id = lo_core::EntityId(2);
    assert_eq!(m.alien_pos(id, 0.0), Some(Pos::new(1800.0, 1000.0)));
    assert!(m.alien(id).unwrap().kind.hunt);
}

#[test]
fn an_area_effect_sees_the_living_aliens_around_the_ship() {
    let mut m = map();
    let near = m.spawn_alien(alien(0), Pos::new(1300.0, 1000.0));
    m.spawn_alien(alien(0), Pos::new(1900.0, 1000.0));
    let a = m.around(P, 0.0);
    assert_eq!((a.ship, a.aliens.len()), (Pos::new(1000.0, 1000.0), 2));
    let hit: Vec<_> = a.within(a.ship, 700.0).iter().map(|n| n.id).collect();
    assert_eq!(hit, vec![near]);
    let drain = Blow {
        shield: 10_000,
        attack_type: 5,
        lost: 1.0,
        ..Blow::default()
    };
    // without a shield left, a shield blow takes nothing
    assert_eq!(m.strike(P, near, &drain, 0.0), (0, 0));
    assert_eq!(left(&m, near), (1000, 0));
}
