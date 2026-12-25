//! A gate map's aliens on `MapState` alone: always after the pilot, on a circle, and what the run asks of them.

use lo_core::PlayerId;
use lo_world::alien::AlienKind;
use lo_world::msg::SessionMsg;
use lo_world::state::MapState;
use lo_world::{Blow, Pos, ShipSnapshot, Tune};
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;

const ME: PlayerId = PlayerId(1);

fn map() -> (MapState, UnboundedReceiver<SessionMsg>) {
    let mut m = MapState::new(51);
    m.configure(1800.0, 250.0, 1000.0, 1150.0);
    m.set_kinds(
        Default::default(),
        json!({}),
        (20000.0, 12000.0),
        Vec::new(),
    );
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let ship = ShipSnapshot {
        player: ME,
        name: "me".into(),
        map: 51,
        pos: Pos::new(5000.0, 5000.0),
        speed: 300.0,
        hp: 100_000,
        shield: 0,
        faction: 1,
    };
    m.join(ship, tx);
    m.open_gate(true);
    (m, rx)
}

fn wave() -> AlienKind {
    AlienKind {
        name: "wave".into(),
        tip: "gg_alpha_0_0".into(),
        hp: 1000,
        speed: 600.0,
        range: 450.0,
        hunt: true,
        gate: true,
        keep: 200.0,
        ..AlienKind::default()
    }
}

fn hit(m: &mut MapState, id: lo_core::EntityId, damage: i64, now: f64) {
    let blow = Blow {
        damage,
        attack_type: 0,
        split: Some((0, damage)),
        ..Default::default()
    };
    m.strike(ME, id, &blow, now);
}

#[test]
fn a_far_alien_waits_then_comes_to_its_circle() {
    let (mut m, _rx) = map();
    let id = m.wave_alien(wave(), Pos::new(12000.0, 5000.0), 2.0);
    m.step(1.0);
    assert_eq!(m.living(1.0)[0].at, Pos::new(12000.0, 5000.0));
    let mut now = 1.0;
    while now < 40.0 {
        now += 0.1;
        m.step(now);
    }
    let a = m.living(now)[0];
    assert_eq!((a.id, a.hp, a.helper), (id, 1000, false));
    let d = a.at.distance(Pos::new(5000.0, 5000.0));
    assert!((120.0..=280.0).contains(&d), "{d} from the ship");
}

#[test]
fn protection_and_the_hull_floor() {
    let (mut m, _rx) = map();
    let id = m.wave_alien(wave(), Pos::new(5300.0, 5000.0), 100.0);
    let hull = |m: &MapState| m.living(0.0).first().map(|a| a.hp);
    m.tune_alien(id, Tune::Guard(true));
    hit(&mut m, id, 400, 0.1);
    assert_eq!(hull(&m), Some(1000));
    m.tune_alien(id, Tune::Guard(false));
    m.tune_alien(id, Tune::Floor(700));
    hit(&mut m, id, 900, 0.2);
    assert_eq!(hull(&m), Some(700));
    m.tune_alien(id, Tune::Floor(0));
    hit(&mut m, id, 900, 0.3);
    assert_eq!(hull(&m), None);
}

#[test]
fn the_shield_is_shown() {
    let (mut m, mut rx) = map();
    let id = m.wave_alien(wave(), Pos::new(5300.0, 5000.0), 100.0);
    m.step(0.1);
    m.tune_alien(id, Tune::Shield(true));
    m.tune_alien(id, Tune::Shield(false));
    let mut shown: Vec<Value> = Vec::new();
    while let Ok(msg) = rx.try_recv() {
        if let SessionMsg::Packets(all) = msg {
            let look = all
                .into_iter()
                .filter(|p| p.class == "VisualModifierCommand");
            shown.extend(look.map(|p| p.data["activated"].clone()));
        }
    }
    assert_eq!(shown, [json!(true), json!(false)]);
}

#[test]
fn a_gate_map_opens_empty() {
    let (mut m, _rx) = map();
    m.wave_alien(wave(), Pos::new(5300.0, 5000.0), 100.0);
    m.open_gate(true);
    assert!(m.living(0.0).is_empty());
}
