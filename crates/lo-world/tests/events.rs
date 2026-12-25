//! The calendar's events on `MapState` alone (`event_maps.MapEvents`): aliens and boxes, the bosses, summoners, groups, motherships.

use lo_core::{EntityId, PlayerId};
use lo_world::alien::AlienKind;
use lo_world::events::{News, Plan, Rover, base, by_tip};
use lo_world::msg::SessionMsg;
use lo_world::state::MapState;
use lo_world::{Blow, Pos, ShipSnapshot};
use serde_json::{Value, json};
use std::collections::HashMap;
use tokio::sync::mpsc::UnboundedReceiver;

const ME: PlayerId = PlayerId(1);

struct Test {
    m: MapState,
    rx: UnboundedReceiver<SessionMsg>,
}

fn kind(tip: &str, abilities: Value) -> (String, AlienKind) {
    let k = AlienKind {
        name: tip.into(),
        tip: tip.into(),
        hp: 10,
        speed: 100.0,
        abilities,
        ..AlienKind::default()
    };
    (tip.to_string(), k)
}

fn test() -> Test {
    let mut m = MapState::new(1);
    m.configure(1800.0, 250.0, 1000.0, 1150.0);
    let hitac = json!({"summon_on_hit": {"type": "minion", "count": 6, "max_count": 6, "cooldown_sec": 300}});
    let kinds: HashMap<String, AlienKind> = [
        kind("event_a_x2", json!({})),
        kind("event_boss_x2", json!({})),
        kind("minion", json!({})),
        kind("event_hitac", hitac),
    ]
    .into();
    m.set_kinds(kinds, json!({}), (20000.0, 12000.0), Vec::new());
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let ship = ShipSnapshot {
        player: ME,
        name: "me".into(),
        map: 1,
        pos: Pos::new(5000.0, 5000.0),
        speed: 300.0,
        hp: 1000,
        shield: 0,
        faction: 1,
    };
    m.join(ship, tx);
    Test { m, rx }
}

impl Test {
    fn plan(&mut self, section: Value, rovers: Vec<Rover>) {
        let sections = if section.is_null() {
            Vec::new()
        } else {
            vec![("feast".to_string(), section)]
        };
        let spots = vec![Pos::new(5200.0, 5000.0)];
        self.m
            .set_events(ME, Plan { sections, rovers }, spots, (10.0, 10.0));
    }

    fn of(&self, tip: &str) -> Vec<EntityId> {
        let all = self.m.around(ME, 0.0).aliens;
        all.iter().filter(|a| a.tip == tip).map(|a| a.id).collect()
    }

    fn kill(&mut self, id: EntityId, now: f64) {
        let blow = Blow {
            damage: 100,
            attack_type: 0,
            split: Some((0, 100)),
            ..Default::default()
        };
        self.m.strike(ME, id, &blow, now);
        assert!(self.m.alien_pos(id, now).is_none(), "still alive");
    }

    fn news(&mut self) -> Vec<News> {
        let mut out = Vec::new();
        while let Ok(m) = self.rx.try_recv() {
            if let SessionMsg::MapEvent(_, n) = m {
                out.push(n);
            }
        }
        out
    }
}

#[test]
fn names_of_types() {
    assert_eq!(base("event_curcubitor_x5"), "event_curcubitor");
    assert_eq!(base("event_santa_4_5"), "event_santa_4_5");
    assert_eq!(base("event_xmas"), "event_xmas");
    let t = json!({"event_a": 1, "event_a_x5": 2});
    assert_eq!(
        (by_tip(&t, "event_a_x5"), by_tip(&t, "event_a_x4")),
        (&json!(2), &json!(1))
    );
}

#[test]
fn aliens_come_back_while_the_event_runs_and_leave_when_it_ends() {
    let mut t = test();
    let ev = json!({"spawns": [["event_a_x2", 3], ["unknown", 2]], "boxes": [{"type": "GIFT", "count": 2, "renew_sec": [5, 5]}]});
    t.plan(ev.clone(), vec![]);
    t.m.step(0.1);
    assert_eq!(t.of("event_a_x2").len(), 3);
    assert_eq!(t.m.box_count("GIFT"), 2);
    t.plan(ev, vec![]); // the same plan again adds nothing
    t.m.step(0.2);
    assert_eq!((t.of("event_a_x2").len(), t.m.box_count("GIFT")), (3, 2));
    let id = t.of("event_a_x2")[0];
    t.kill(id, 1.0);
    t.m.step(12.0);
    assert_eq!(t.of("event_a_x2").len(), 3);
    let id = t.of("event_a_x2")[0];
    t.kill(id, 13.0);
    t.plan(Value::Null, vec![]);
    t.m.step(30.0);
    assert_eq!((t.of("event_a_x2").len(), t.m.box_count("GIFT")), (0, 0));
}

#[test]
fn no_two_boxes_on_one_place() {
    let mut t = test();
    let ev = json!({"boxes": [{"type": "GIFT", "count": 20, "renew_sec": [5, 5]}]});
    let spots: Vec<Pos> = (0..30)
        .map(|i| Pos::new(4000.0 + 60.0 * f64::from(i), 5000.0))
        .collect();
    let plan = Plan {
        sections: vec![("feast".into(), ev)],
        rovers: vec![],
    };
    t.m.set_events(ME, plan, spots, (10.0, 10.0));
    t.m.step(0.1);
    // the boxes on the client's screen
    let mut at = Vec::new();
    while let Ok(m) = t.rx.try_recv() {
        if let SessionMsg::Packets(all) = m {
            let boxes = all.iter().filter(|p| p.class == "AddBoxCommand");
            at.extend(boxes.map(|p| p.data["x"].as_i64().unwrap()));
        }
    }
    at.sort_unstable();
    at.dedup();
    assert_eq!((at.len(), t.m.box_count("GIFT")), (20, 20));
}

#[test]
fn enough_kills_call_the_bosses_which_flee_in_the_end() {
    let mut t = test();
    let boss = json!({"kinds": ["event_boss_x2"], "count": 2, "duration_sec": 60,
                      "call": {"type": "minion", "count": 2, "max_count": 3, "interval_sec": 10}});
    t.plan(
        json!({"spawns": [["event_a_x2", 3]], "quota": 2, "boss": boss}),
        vec![],
    );
    for i in [0, 1] {
        assert!(t.of("event_boss_x2").is_empty());
        let id = t.of("event_a_x2")[0];
        t.kill(id, 1.0 + i as f64);
    }
    assert_eq!(t.of("event_boss_x2").len(), 2);
    assert_eq!(t.m.event_counts()["feast"], (0, 2));
    assert!(
        t.news()
            .iter()
            .any(|n| matches!(n, News::Boss(k, _) if k == "feast"))
    );
    // a boss that does not fight calls nobody
    t.m.step(3.0);
    t.m.step(20.0);
    assert!(t.of("minion").is_empty());
    t.m.step(63.0);
    assert!(t.of("event_boss_x2").is_empty());
    assert!(t.news().contains(&News::BossFled("feast".into())));
}

#[test]
fn what_comes_out_of_the_dead_and_the_summoners() {
    let mut t = test();
    let ev = json!({"spawns": [["event_a_x2", 1]],
                    "spawn_on_death": {"event_a": [{"type": "minion", "count": [2, 2]}]},
                    "call": {"event_boss": {"type": "minion", "count": 2, "max_count": 3, "interval_sec": 10}},
                    "group": {"kinds": [["event_boss_x2", 2]], "interval_sec": 100}});
    t.plan(ev, vec![]);
    t.m.step(1.0);
    assert_eq!(t.of("event_boss_x2").len(), 2);
    let id = t.of("event_a_x2")[0];
    t.kill(id, 2.0);
    assert_eq!(t.of("minion").len(), 2);
    // each of the two calls 2, then 1 more up to its limit
    t.m.step(12.0);
    assert_eq!(t.of("minion").len(), 6);
    t.m.step(23.0);
    t.m.step(34.0);
    assert_eq!(t.of("minion").len(), 8);
    // the next group: once this one is destroyed and its time has come
    for id in t.of("event_boss_x2") {
        t.kill(id, 35.0);
    }
    t.m.step(50.0);
    assert!(t.of("event_boss_x2").is_empty());
    t.m.step(102.0);
    assert_eq!(t.of("event_boss_x2").len(), 2);
}

#[test]
fn a_mothership_flies_from_portal_to_portal() {
    let mut t = test();
    let mut r = Rover {
        key: "hitac".into(),
        tip: "event_hitac".into(),
        here: true,
        at: "1-3".into(),
        from: Some(Pos::new(1000.0, 1000.0)),
        to: Some(Pos::new(4000.0, 1000.0)),
        until: 101.0,
    };
    t.plan(Value::Null, vec![r.clone()]);
    t.m.step(1.0);
    let ship = t.of("event_hitac")[0];
    assert_eq!(t.of("minion").len(), 6);
    for i in 1..=500 {
        t.m.step(1.0 + f64::from(i) / 5.0);
    }
    let at = t.m.alien_pos(ship, 101.0).unwrap();
    assert!(at.distance(Pos::new(4000.0, 1000.0)) < 400.0, "{at:?}");
    r.here = false;
    r.at = "1-4".into();
    t.plan(Value::Null, vec![r]);
    t.m.step(103.0);
    assert!(t.of("event_hitac").is_empty() && t.of("minion").is_empty());
    let news = t.news();
    assert!(news.contains(&News::Rover("event_hitac".into())));
    assert!(news.contains(&News::RoverLeft("event_hitac".into(), "1-4".into())));
}
