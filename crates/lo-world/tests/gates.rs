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
    let id = m.wave_alien(wave(), Pos::new(12000.0, 5000.0), 2.0, None);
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
    let id = m.wave_alien(wave(), Pos::new(5300.0, 5000.0), 100.0, None);
    let hull = |m: &MapState| m.living(0.0).first().map(|a| a.hp);
    m.tune_alien(id, Tune::Guard(true), 1.0);
    hit(&mut m, id, 400, 0.1);
    assert_eq!(hull(&m), Some(1000));
    m.tune_alien(id, Tune::Guard(false), 1.0);
    m.tune_alien(id, Tune::Floor(700), 1.0);
    hit(&mut m, id, 900, 0.2);
    assert_eq!(hull(&m), Some(700));
    m.tune_alien(id, Tune::Floor(0), 1.0);
    hit(&mut m, id, 900, 0.3);
    assert_eq!(hull(&m), None);
}

#[test]
fn guardians_take_their_share_of_the_damage() {
    let (mut m, _rx) = map();
    let id = m.wave_alien(wave(), Pos::new(5300.0, 5000.0), 100.0, None);
    let foe = |m: &MapState| m.living(0.0).first().map(|a| (a.hp, a.shield, a.taken));
    // a mine's damage, already shared between shield and hull, is not lowered
    let shot = |m: &mut MapState, now| {
        let blow = Blow {
            damage: 400,
            ..Default::default()
        };
        m.strike(ME, id, &blow, now);
    };
    m.tune_alien(id, Tune::Reduce(0.75), 0.0);
    shot(&mut m, 0.1);
    assert_eq!(foe(&m), Some((900, 0, 100)));
    m.tune_alien(id, Tune::Reduce(1.0), 0.0);
    shot(&mut m, 0.2);
    assert_eq!(foe(&m), Some((900, 0, 100)));
    m.tune_alien(id, Tune::Reduce(0.0), 0.0);
    m.tune_alien(id, Tune::Hull(1000, 50), 0.0);
    assert_eq!(foe(&m), Some((1000, 50, 100)));
}

#[test]
fn the_shield_is_shown() {
    let (mut m, mut rx) = map();
    let id = m.wave_alien(wave(), Pos::new(5300.0, 5000.0), 100.0, None);
    m.step(0.1);
    m.tune_alien(id, Tune::Shield(true), 1.0);
    m.tune_alien(id, Tune::Shield(false), 1.0);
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
    m.wave_alien(wave(), Pos::new(5300.0, 5000.0), 100.0, None);
    m.open_gate(true);
    assert!(m.living(0.0).is_empty());
}

#[test]
fn half_of_the_shots_hit_the_friendly_ship() {
    let (mut m, mut rx) = map();
    let friend = AlienKind {
        hp: 5000,
        shield: 2000,
        friendly: true,
        ..AlienKind::default()
    };
    let ally = m.wave_alien(friend, Pos::new(5200.0, 5000.0), 0.0, None);
    m.set_ally(Some(ally));
    let kind = AlienKind {
        damage: 100,
        period: 1.0,
        ..wave()
    };
    m.wave_alien(kind, Pos::new(5300.0, 5000.0), 0.0, None);
    let (mut now, mut on_ally, mut on_me, mut destroyed) = (0.0, 0, 0, 0);
    let (mut hull, mut shield) = (5000, 2000);
    while now < 400.0 {
        now += 0.1;
        m.step(now);
        while let Ok(msg) = rx.try_recv() {
            let SessionMsg::Packets(all) = msg else {
                continue;
            };
            for p in all {
                match p.class {
                    "AttackLaserRunCommand" if p.data["targetId"] == json!(ally.0) => on_ally += 1,
                    "AttackLaserRunCommand" => on_me += 1,
                    "AttackHitCommand" if p.data["victimId"] == json!(ally.0) => {
                        let of = |k: &str| p.data[k].as_i64().unwrap();
                        let (damage, h, s) =
                            (of("damage"), of("victimHitpoints"), of("victimShield"));
                        assert!((80..=100).contains(&damage));
                        // the shield refills a little between two shots, as every alien's
                        let absorbed = damage - (hull - h);
                        assert!(h == 0 || (0..=damage * 7 / 10).contains(&absorbed));
                        assert!(h == 0 || s >= shield - absorbed && s < shield + 100);
                        (hull, shield) = (h, s);
                    }
                    "ShipDestroyedCommand" => destroyed += 1,
                    _ => {}
                }
            }
        }
        if destroyed > 0 {
            break;
        }
    }
    assert_eq!((hull, destroyed), (0, 1));
    assert!(m.living(now).iter().all(|a| a.id != ally));
    assert!(
        on_ally > 60 && on_me > on_ally / 2 && on_me < on_ally * 2,
        "{on_ally} {on_me}"
    );
}

#[test]
fn an_ambush_waits_and_wakes_together() {
    let far = AlienKind {
        hunt: false,
        ..wave()
    };
    let spots = [
        (7500.0, 5000.0, 1),
        (9500.0, 5000.0, 1),
        (15000.0, 5000.0, 2),
    ];
    let moved = |m: &MapState, now: f64| -> Vec<bool> {
        let mut all = m.living(now);
        all.sort_by_key(|a| a.id.0);
        let from = |(a, s): (&lo_world::msg::Living, &(f64, f64, u64))| a.at.x != s.0;
        all.iter().zip(&spots).map(from).collect()
    };
    for (radius, struck) in [(1500.0, false), (3000.0, false), (1500.0, true)] {
        let (mut m, _rx) = map();
        let ids: Vec<_> = spots
            .iter()
            .map(|(x, y, group)| {
                let lair = Some((radius, *group));
                m.wave_alien(far.clone(), Pos::new(*x, *y), 0.0, lair)
            })
            .collect();
        let mut now = 0.0;
        while now < 5.0 {
            now += 0.1;
            m.step(now);
            if struck && now > 2.0 && now < 2.15 {
                hit(&mut m, ids[1], 10, now);
            }
        }
        let woken = struck || radius > 2500.0;
        assert_eq!(moved(&m, now), [woken, woken, false], "{radius} {struck}");
    }
}
