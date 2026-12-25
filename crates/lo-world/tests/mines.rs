//! The pilots' mines and the ships' status effects on `MapState` alone (`combat_items.place_mine`, `mine_tick`, `mine_hero`).

use lo_core::PlayerId;
use lo_world::alien::AlienKind;
use lo_world::mines::MineOrder;
use lo_world::msg::SessionMsg;
use lo_world::state::MapState;
use lo_world::{Pos, ShipSnapshot};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

const OWNER: PlayerId = PlayerId(1);
const OTHER: PlayerId = PlayerId(2);

fn join(m: &mut MapState, player: PlayerId, x: f64) -> UnboundedReceiver<SessionMsg> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let ship = ShipSnapshot {
        player,
        name: format!("p{}", player.0),
        map: 1,
        pos: Pos::new(x, 1000.0),
        speed: 300.0,
        hp: 1000,
        shield: 0,
        faction: 0,
    };
    m.join(ship, tx);
    rx
}

fn map() -> MapState {
    let mut m = MapState::new(1);
    m.configure(1800.0, 250.0, 1000.0, 1150.0);
    m
}

fn order(hash: &str, loot: &str, cfg: Value) -> MineOrder {
    MineOrder {
        player: OWNER,
        hash: hash.into(),
        loot: loot.into(),
        cfg,
        rule: json!({"arm_sec": 5, "lifetime_sec": 120, "trigger": 125, "explosion": 275, "stack_distance": 60, "map_limit": 2}),
        damage: 1.0,
        radius: 275.0,
        own: false,
        looks: (false, false),
    }
}

fn said(rx: &mut UnboundedReceiver<SessionMsg>) -> String {
    let mut out = String::new();
    while let Ok(m) = rx.try_recv() {
        out += &format!("{m:?}\n");
    }
    out
}

#[test]
fn two_mines_of_a_type_do_not_stack_and_the_map_has_a_limit() {
    let mut m = map();
    let _rx = join(&mut m, OWNER, 1000.0);
    let slow = json!({"slow": [0.5, 5]});
    assert!(m.lay_mine(order("a", "x", slow.clone()), 0.0).is_ok());
    let again = m.lay_mine(order("b", "x", slow.clone()), 0.0);
    assert_eq!(again.err(), Some("msg_no_mine_stacking"));
    assert!(m.lay_mine(order("c", "y", slow.clone()), 0.0).is_ok());
    let third = m.lay_mine(order("d", "z", slow), 0.0);
    assert_eq!(third.err(), Some("msg_map_too_many_mine"));
}

#[test]
fn a_mine_waits_until_armed_then_slows_the_other_pilot_only() {
    let mut m = map();
    let mut own = join(&mut m, OWNER, 1000.0);
    let mut other = join(&mut m, OTHER, 1100.0);
    m.lay_mine(order("a", "x", json!({"slow": [0.5, 5]})), 0.0)
        .unwrap();
    m.step(4.9);
    assert!(!said(&mut other).contains("|MIN|a"));
    m.step(5.1);
    let (own, other) = (said(&mut own), said(&mut other));
    assert!(own.contains("|MIN|a") && other.contains("|MIN|a"));
    assert!(other.contains("Effects(") && !own.contains("Effects("));
}

#[test]
fn a_mine_nobody_meets_is_taken_away() {
    let mut m = map();
    let mut own = join(&mut m, OWNER, 1000.0);
    m.lay_mine(order("a", "x", json!({"hp": 0.2})), 0.0)
        .unwrap();
    m.step(119.0);
    assert!(!said(&mut own).contains("RemoveMineCommand"));
    m.step(120.0);
    assert!(said(&mut own).contains("RemoveMineCommand"));
}

#[test]
fn a_ship_held_in_place_goes_on_when_let_go() {
    let mut m = map();
    let mut own = join(&mut m, OWNER, 1000.0);
    m.move_ship(OWNER, Pos::new(4000.0, 1000.0), None, 0.0);
    said(&mut own);
    m.set_speed(OWNER, 0.0, 1.0);
    let held = said(&mut own);
    assert!(held.contains("\"timeToTarget\": Number(0)"), "{held}");
    m.set_speed(OWNER, 300.0, 3.0);
    assert!(said(&mut own).contains("Number(4000)"));
}

#[test]
fn a_bait_calls_only_its_own_aliens() {
    let mut m = map();
    let _rx = join(&mut m, OWNER, 1000.0);
    let kind = |name: &str| AlienKind {
        name: name.into(),
        hp: 1000,
        speed: 100.0,
        ..AlienKind::default()
    };
    let liked = m.spawn_alien(kind("-=[ Agatus ]=-"), Pos::new(1000.0, 2500.0));
    let far = m.spawn_alien(kind("-=[ Agatus ]=-"), Pos::new(1000.0, 9000.0));
    let bait = json!({"bait": ["Agatus", "Spinel"], "radius": 2000});
    m.lay_mine(order("a", "x", bait), 0.0).unwrap();
    m.lure_step(4.0);
    assert_eq!(m.alien_pos(liked, 5.0), Some(Pos::new(1000.0, 2500.0)));
    m.lure_step(6.0);
    let near = m.alien_pos(liked, 11.0).unwrap();
    // 5 s at 100, 5% slower as every flight
    assert!((near.y - 2500.0 + 500.0 / 1.05).abs() < 1.0, "{near:?}");
    assert_eq!(m.alien_pos(far, 11.0), Some(Pos::new(1000.0, 9000.0)));
}

#[test]
fn an_aliens_mine_hits_the_pilot_and_no_more_than_its_limit_lie_at_once() {
    let mut m = map();
    let mut rx = join(&mut m, OTHER, 1000.0);
    let hull = lo_world::Defense {
        max_hp: 1000,
        base_hp: 1000,
        hp: 1000,
        ..Default::default()
    };
    m.set_defense(OTHER, hull);
    let ice = || {
        let mut o = order(
            "",
            "ice",
            json!({"damage_type": "direct", "hp": 0.95, "tip": 21, "arm_sec": 2}),
        );
        o.player = PlayerId(500);
        Box::new(o)
    };
    let at = Pos::new(1050.0, 1000.0);
    m.lay_alien_mine(*ice(), at, 1, 0.0);
    m.lay_alien_mine(*ice(), at, 1, 0.0);
    assert_eq!(said(&mut rx).matches("AddMineCommand").count(), 1);
    m.step(1.0);
    assert!(!said(&mut rx).contains("0|n|MIN|"));
    m.step(2.1);
    let seen = said(&mut rx);
    assert!(seen.contains("0|n|MIN|U500_1"), "{seen}");
    assert!(seen.contains("\"attackerId\": Number(500)"), "{seen}");
}
