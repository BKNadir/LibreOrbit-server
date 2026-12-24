//! The reference solo scenario (architecture note): connection → move → kill an alien → collect its box → mine →
//! portal → map change → die → repair → back to the station.
//!
//! It runs on the map simulation directly (a fixed clock, no sockets), so it exercises the same `MapState`/`MapRegistry`
//! the game server uses. `cargo test -p lo-testkit --test scenario -- --nocapture` prints each step.

use lo_core::{OreKind, PlayerId};
use lo_world::{
    AlienKind, AttackResult, MapState, Pos, RewardDelta, SessionMsg, ShipSnapshot, Weapon,
};

fn ship(player: u64, map: i32, x: f64, y: f64) -> ShipSnapshot {
    ShipSnapshot {
        player: PlayerId(player),
        name: "Tester".to_string(),
        map,
        pos: Pos::new(x, y),
        speed: 100.0,
        hp: 1000,
        shield: 500,
        faction: 1,
    }
}

fn step(n: &mut usize, what: &str) {
    println!("{n:>2}. {what}");
    *n += 1;
}

#[tokio::test]
async fn solo_scenario() {
    let mut n = 1;
    let mut state = MapState::new(1);
    state.configure(1800.0, 250.0, 1000.0, 1150.0);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    // 1. Connection: the ship enters map 1-1.
    state.join(ship(1, 1, 1000.0, 1000.0), tx);
    step(&mut n, "connexion : vaisseau en carte 1-1");
    assert_eq!(state.len(), 1);

    // 2. Movement.
    let ms = state
        .move_ship(PlayerId(1), Pos::new(1500.0, 1000.0), None, 1_000.0)
        .unwrap();
    state.step(1_000.0);
    step(
        &mut n,
        &format!("déplacement : 500 unités, {ms} ms (Mover comme world.py)"),
    );
    assert!(ms > 0);

    // 3. Kill an alien in two shots.
    let reward = RewardDelta {
        credits: 250,
        experience: 10,
        ..RewardDelta::default()
    };
    let alien = state.spawn_alien(
        AlienKind {
            name: "Streuner".to_string(),
            hp: 100,
            speed: 100.0,
            damage: 50,
            range: 550.0,
            period: 1.0,
            reward: reward.clone(),
            ..AlienKind::default()
        },
        Pos::new(1550.0, 1000.0),
    );
    let weapon = Weapon {
        damage: 60,
        range: 700.0,
        cooldown: 0.5,
        attack_type: 1,
    };
    let first = state.attack(PlayerId(1), alien, &weapon, 1_000.0);
    let second = state.attack(PlayerId(1), alien, &weapon, 1_001.0);
    step(&mut n, &format!("combat : {first:?} puis {second:?}"));
    assert_eq!(
        first,
        AttackResult::Hit {
            damage: 60,
            hp_left: 40
        }
    );
    assert_eq!(second, AttackResult::Killed { damage: 60 });
    // The first shot's hit packet and the selected alien's values, then the death packets, then the reward.
    assert!(matches!(rx.try_recv(), Ok(SessionMsg::Packets(_))));
    assert!(matches!(rx.try_recv(), Ok(SessionMsg::Selection { .. })));
    assert!(matches!(rx.try_recv(), Ok(SessionMsg::Packets(_))));
    assert!(matches!(rx.try_recv(), Ok(SessionMsg::Reward(r))
            if r.credits == reward.credits && r.experience == reward.experience
                && r.alien.as_ref().is_some_and(|(name, _)| name == "Streuner")));
    assert!(
        state
            .events
            .iter()
            .any(|e| matches!(e, lo_core::GameEvent::Kill { .. }))
    );

    // 4. Collect the box the alien left.
    let boxed = RewardDelta {
        uridium: 10,
        ..RewardDelta::default()
    };
    let b = state.spawn_box(Pos::new(1200.0, 1000.0), boxed.clone());
    let got = state.collect_box(PlayerId(1), b, 1_000.0).unwrap();
    step(&mut n, &format!("butin : boîte ramassée ({got:?})"));
    assert_eq!(got, boxed);

    // 5. Mine an ore field.
    let ore = state.spawn_ore(Pos::new(1150.0, 1000.0), OreKind::Palladium, 50);
    let mined = state.collect_ore(PlayerId(1), ore, 1_000.0).unwrap();
    step(&mut n, &format!("minerai : {mined} unités récoltées"));
    assert_eq!(mined, 50);

    // 6. Use a portal.
    let portal = state.spawn_portal(2, Pos::new(1000.0, 1000.0));
    let (to, at) = state.use_portal(PlayerId(1), portal, 1_000.0).unwrap();
    step(
        &mut n,
        &format!("portail : vers la carte {to} en ({}, {})", at.x, at.y),
    );
    assert_eq!(to, 2);

    // 7. Map change: the registry leaves map 1 and joins map 2.
    let registry = lo_world::MapRegistry::new();
    let (out_tx, _out_rx) = tokio::sync::mpsc::unbounded_channel();
    let next = registry
        .transfer(
            lo_core::Clock::fixed(1_000.0),
            ship(1, 2, at.x, at.y),
            1,
            2,
            out_tx,
        )
        .await;
    assert!(!next.is_closed());
    step(
        &mut n,
        "changement de carte : quitte 1-1, rejoint la carte 2",
    );
    assert!(registry.get(2).is_some());

    // 8. Die.
    state.damage(PlayerId(1), 10_000);
    step(&mut n, "mort : PV et bouclier à zéro");
    assert!(matches!(
        state.events.last(),
        Some(lo_core::GameEvent::Died { .. })
    ));

    // 9. Repair.
    state.repair(PlayerId(1));
    step(&mut n, "réparation : PV et bouclier restaurés");
    assert_eq!(state.ship(PlayerId(1)).unwrap().hp, 1000);

    // 10. Back to the station (map 1).
    let back = registry.handle(1, lo_core::Clock::fixed(1_000.0));
    let (stx, _srx) = tokio::sync::mpsc::unbounded_channel();
    let _ = back.try_send(lo_world::MapCmd::Join {
        ship: ship(1, 1, 1000.0, 1000.0),
        out: stx,
    });
    step(
        &mut n,
        "retour en station : vaisseau de nouveau en carte 1-1",
    );
    assert!(registry.get(1).is_some());

    println!("scénario solo : 10 / 10 étapes");
}
