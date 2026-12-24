//! Two players on one map: what each client is told of the other (`shared_maps.py`).

use lo_core::PlayerId;
use lo_world::msg::OutPacket;
use lo_world::shared::{Population, mirrored_ids, packet};
use lo_world::{MapState, Pos, SessionMsg, ShipSnapshot};
use serde_json::json;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

fn join(m: &mut MapState, id: u64, x: f64) -> UnboundedReceiver<SessionMsg> {
    let (tx, rx) = unbounded_channel();
    let look = vec![packet(
        "ShipCreateCommand",
        json!({"userId": id, "typeId": "ship_a", "x": 0, "y": 0}),
    )];
    m.set_look(PlayerId(id), look, false, 0.0);
    let ship = ShipSnapshot {
        player: PlayerId(id),
        name: format!("p{id}"),
        map: 1,
        pos: Pos::new(x, 1000.0),
        speed: 300.0,
        hp: 1000,
        shield: 0,
        faction: 1,
    };
    m.join(ship, tx);
    rx
}

fn got(rx: &mut UnboundedReceiver<SessionMsg>) -> Vec<OutPacket> {
    let mut out = Vec::new();
    while let Ok(m) = rx.try_recv() {
        if let SessionMsg::Packets(p) = m {
            out.extend(p);
        }
    }
    out
}

fn classes(p: &[OutPacket]) -> Vec<&str> {
    p.iter().map(|p| p.class).collect()
}

fn map() -> MapState {
    let mut m = MapState::new(1);
    m.configure(1800.0, 250.0, 1000.0, 1150.0);
    m
}

#[test]
fn a_ship_appears_with_its_look_and_a_new_look_rebuilds_it() {
    let mut m = map();
    let mut a = join(&mut m, 1, 1000.0);
    let mut b = join(&mut m, 2, 1500.0);
    m.refresh_visibility(0.0);
    let seen = got(&mut a);
    let create = seen
        .iter()
        .find(|p| p.class == "ShipCreateCommand")
        .unwrap();
    assert_eq!(
        create.data,
        json!({"userId": 2, "typeId": "ship_a", "x": 1500, "y": 1000})
    );
    assert!(classes(&got(&mut b)).contains(&"ShipCreateCommand"));

    let new = vec![packet(
        "ShipCreateCommand",
        json!({"userId": 2, "typeId": "ship_b", "x": 0, "y": 0}),
    )];
    m.set_look(PlayerId(2), new.clone(), false, 0.0);
    assert_eq!(
        classes(&got(&mut a)),
        ["ShipRemoveCommand", "ShipCreateCommand"]
    );
    m.set_look(PlayerId(2), new.clone(), false, 0.0);
    assert!(got(&mut a).is_empty(), "the same look sends nothing");

    // cloaked: gone for the other, who stays visible
    m.set_look(PlayerId(2), new, true, 0.0);
    assert_eq!(classes(&got(&mut a)), ["ShipRemoveCommand"]);
    assert!(got(&mut b).is_empty());
}

#[test]
fn only_a_client_that_knows_every_ship_gets_a_mirrored_message() {
    let mut m = map();
    let mut a = join(&mut m, 1, 1000.0);
    let mut b = join(&mut m, 2, 1500.0);
    let mut far = join(&mut m, 3, 9000.0);
    m.refresh_visibility(0.0);
    for rx in [&mut a, &mut b, &mut far] {
        got(rx);
    }
    let shield = packet("LegacyModule", json!({"message": "0|n|ISH|1"}));
    let own = packet("LegacyModule", json!({"message": "0|A|STD|hello"}));
    m.mirror(&[PlayerId(1)], &[shield.clone(), own]);
    assert_eq!(got(&mut b), [shield]);
    assert!(got(&mut a).is_empty());
    assert!(got(&mut far).is_empty());
}

#[test]
fn a_map_is_filled_once_and_kept_ten_minutes() {
    let mut m = map();
    let pop = |hash: &str| Population {
        boxes: vec![(
            hash.into(),
            "BONUS_BOX".into(),
            Pos::new(1000.0, 1000.0),
            None,
        )],
        ..Population::default()
    };
    let hashes = |m: &mut MapState, id| {
        let mut rx = join(m, id, 1000.0);
        m.resync(PlayerId(id), 0.0);
        got(&mut rx)
            .iter()
            .filter(|p| p.class == "AddBoxCommand")
            .map(|p| p.data["hash"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    m.populate(pop("one"), 0.0);
    assert_eq!(hashes(&mut m, 1), ["one"]);
    m.populate(pop("two"), 1.0);
    assert_eq!(
        hashes(&mut m, 2),
        ["one"],
        "the second player finds the first one's boxes"
    );
}

#[test]
fn mirrored_ids_follow_the_message() {
    let text = |s: &str| mirrored_ids("LegacyModule", &json!({"message": s}));
    assert_eq!(text("0|v|5|6|H|1|0|0"), Some(vec![5, 6]));
    assert_eq!(text("0|n|SD|A|R|1|7|8|9"), Some(vec![7, 8, 9]));
    assert_eq!(text("0|n|MIN|Mabc"), Some(vec![]));
    assert_eq!(text("0|n|MIN|zabc"), None);
    assert_eq!(text("0|A|STD|x"), None);
    let vis = |m| {
        mirrored_ids(
            "VisualModifierCommand",
            &json!({"userId": 4, "modifier": m}),
        )
    };
    assert_eq!((vis(1), vis(62)), (Some(vec![4]), None));
}
