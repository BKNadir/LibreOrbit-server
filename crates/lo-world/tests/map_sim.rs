//! The map skeleton: two sessions on one map, movement broadcast and visibility (migration step 4).

use lo_core::{Clock, PlayerId};
use lo_world::{MapCmd, MapRegistry, Pos, SessionMsg, ShipSnapshot};
use tokio::sync::mpsc::UnboundedSender;

fn ship(player: u64, x: f64) -> ShipSnapshot {
    ShipSnapshot {
        player: PlayerId(player),
        name: format!("pilot{player}"),
        map: 1,
        pos: Pos::new(x, 0.0),
        speed: 100.0,
        hp: 1000,
        shield: 1000,
        faction: 0,
    }
}

fn join(
    registry: &MapRegistry,
    player: u64,
    x: f64,
) -> tokio::sync::mpsc::UnboundedReceiver<SessionMsg> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let handle = registry.handle(1, Clock::fixed(0.0));
    let tx2: UnboundedSender<SessionMsg> = tx.clone();
    tokio::spawn(async move {
        handle
            .send(MapCmd::Configure {
                sight: 1800.0,
                harvest: 250.0,
                box_sight: 1000.0,
                box_drop: 1150.0,
            })
            .await;
        handle
            .send(MapCmd::Join {
                ship: ship(player, x),
                out: tx2,
            })
            .await;
    });
    rx
}

async fn next_packet(rx: &mut tokio::sync::mpsc::UnboundedReceiver<SessionMsg>) -> Option<String> {
    let msg = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv())
        .await
        .ok()??;
    match msg {
        SessionMsg::Packets(p) => p.first().map(|p| p.class.to_string()),
        _ => None,
    }
}

fn packet_classes(rx: &mut tokio::sync::mpsc::UnboundedReceiver<SessionMsg>) -> Vec<String> {
    let mut out = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(SessionMsg::Packets(packets)) => {
                out.extend(packets.into_iter().map(|p| p.class.to_string()));
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    out
}

#[test]
fn an_aggressive_alien_chases_and_fires() {
    use lo_world::{AlienKind, MapState};
    let mut state = MapState::new(1);
    state.configure(1800.0, 250.0, 1000.0, 1150.0);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    state.join(ship(1, 0.0), tx);
    let alien = state.spawn_alien(
        AlienKind {
            name: "Raider".to_string(),
            hp: 1000,
            speed: 100.0,
            damage: 10,
            range: 550.0,
            period: 1.0,
            aggressive: true,
            notice_distance: 1000.0,
            keep: 200.0,
            data: serde_json::json!({"hit": 1.0}),
            ..AlienKind::default()
        },
        Pos::new(500.0, 0.0),
    );
    state.step(1.0);
    // the damage of a second's shots goes out as one hit at its end
    state.step(2.0);
    let classes = packet_classes(&mut rx);
    assert!(
        classes.contains(&"ShipCreateCommand".to_string()),
        "{classes:?}"
    );
    assert!(classes.contains(&"MoveCommand".to_string()), "{classes:?}");
    assert!(
        classes.contains(&"AttackHitCommand".to_string()),
        "{classes:?}"
    );
    // It closed in towards its firing distance.
    let pos = state
        .aliens_in_view(PlayerId(1), 2.0)
        .into_iter()
        .find(|(id, _, _)| *id == alien)
        .map(|(_, p, _)| p);
    assert!(pos.is_some_and(|p| p.x < 500.0), "{pos:?}");
}

#[test]
fn a_non_aggressive_alien_only_answers_when_hit() {
    use lo_world::{AlienKind, AttackResult, MapState, Weapon};
    let mut state = MapState::new(1);
    state.configure(1800.0, 250.0, 1000.0, 1150.0);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    state.join(ship(1, 0.0), tx);
    let alien = state.spawn_alien(
        AlienKind {
            name: "Streuner".to_string(),
            hp: 100,
            speed: 100.0,
            damage: 10,
            range: 550.0,
            period: 1.0,
            data: serde_json::json!({"hit": 1.0}),
            ..AlienKind::default()
        },
        Pos::new(500.0, 0.0),
    );
    state.step(1.0);
    let classes = packet_classes(&mut rx);
    assert!(classes.contains(&"ShipCreateCommand".to_string()));
    assert!(
        !classes.contains(&"AttackHitCommand".to_string()),
        "{classes:?}"
    );
    let weapon = Weapon {
        damage: 10,
        range: 700.0,
        cooldown: 0.1,
        attack_type: 1,
    };
    assert!(matches!(
        state.attack(PlayerId(1), alien, &weapon, 1.0),
        AttackResult::Hit { .. }
    ));
    packet_classes(&mut rx);
    state.step(1.0);
    state.step(2.0);
    let classes = packet_classes(&mut rx);
    assert!(
        classes.contains(&"AttackHitCommand".to_string()),
        "{classes:?}"
    );
}

#[test]
fn a_wave_alien_chases_from_any_distance() {
    use lo_world::{AlienKind, MapState};
    let mut state = MapState::new(1);
    state.configure(1800.0, 250.0, 1000.0, 1150.0);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    state.join(ship(1, 0.0), tx);
    let alien = state.spawn_alien(
        AlienKind {
            name: "Wave".to_string(),
            hp: 1000,
            speed: 100.0,
            damage: 10,
            range: 550.0,
            period: 1.0,
            hunt: true,
            keep: 200.0,
            ..AlienKind::default()
        },
        Pos::new(3000.0, 0.0),
    );
    state.step(1.0);
    packet_classes(&mut rx);
    state.step(20.0);
    let classes = packet_classes(&mut rx);
    assert!(
        classes.contains(&"ShipCreateCommand".to_string()),
        "{classes:?}"
    );
    let pos = state
        .aliens_in_view(PlayerId(1), 20.0)
        .into_iter()
        .find(|(id, _, _)| *id == alien)
        .map(|(_, p, _)| p);
    assert!(pos.is_some_and(|p| p.x < 3000.0), "{pos:?}");
}

#[test]
fn a_hidden_passive_alien_is_revealed_and_pays_double() {
    use lo_world::{AlienKind, AttackResult, MapState, RewardDelta, Weapon};
    let mut state = MapState::new(1);
    state.configure(1800.0, 250.0, 1000.0, 1150.0);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    state.join(ship(1, 0.0), tx);
    let reward = RewardDelta {
        credits: 100,
        ..RewardDelta::default()
    };
    let alien = state.spawn_alien(
        AlienKind {
            name: "Commando".to_string(),
            hp: 1000,
            speed: 0.0,
            damage: 50,
            range: 550.0,
            period: 1.0,
            reward,
            passive: true,
            hidden: true,
            reward_multiplier: 2.0,
            ..AlienKind::default()
        },
        Pos::new(100.0, 0.0),
    );
    state.step(1.0);
    let classes = packet_classes(&mut rx);
    assert!(
        classes.contains(&"ShipCreateCommand".to_string()),
        "{classes:?}"
    );
    assert!(
        !classes.contains(&"AttackHitCommand".to_string()),
        "a passive alien fired"
    );
    let weapon = Weapon {
        damage: 10,
        range: 700.0,
        cooldown: 0.1,
        attack_type: 1,
    };
    assert!(matches!(
        state.attack(PlayerId(1), alien, &weapon, 1.0),
        AttackResult::Hit { .. }
    ));
    let classes = packet_classes(&mut rx);
    assert!(
        classes.contains(&"LegacyModule".to_string()),
        "no reveal: {classes:?}"
    );
    state.step(1.0);
    let classes = packet_classes(&mut rx);
    assert!(
        !classes.contains(&"AttackHitCommand".to_string()),
        "a passive alien fired"
    );
    let weapon = Weapon {
        damage: 1000,
        range: 700.0,
        cooldown: 0.1,
        attack_type: 1,
    };
    assert_eq!(
        state.attack(PlayerId(1), alien, &weapon, 2.0),
        AttackResult::Killed { damage: 1000 }
    );
    let mut got = None;
    while let Ok(msg) = rx.try_recv() {
        if let SessionMsg::Reward(r) = msg {
            got = Some(r.credits);
        }
    }
    assert_eq!(got, Some(200), "the commando pays double");
}

#[test]
fn a_dead_alien_comes_back() {
    use lo_world::{AlienKind, AttackResult, MapState, Weapon};
    let mut state = MapState::new(1);
    state.configure(1800.0, 250.0, 1000.0, 1150.0);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    state.join(ship(1, 0.0), tx);
    let alien = state.spawn_alien(
        AlienKind {
            name: "Streuner".to_string(),
            hp: 10,
            range: 0.0,
            period: 1.0,
            respawn: 5.0,
            ..AlienKind::default()
        },
        Pos::new(100.0, 0.0),
    );
    state.step(0.0);
    packet_classes(&mut rx);
    let weapon = Weapon {
        damage: 100,
        range: 700.0,
        cooldown: 0.1,
        attack_type: 1,
    };
    assert_eq!(
        state.attack(PlayerId(1), alien, &weapon, 0.0),
        AttackResult::Killed { damage: 100 }
    );
    packet_classes(&mut rx);
    assert!(state.aliens_in_view(PlayerId(1), 0.0).is_empty());
    state.step(5.0);
    let classes = packet_classes(&mut rx);
    assert!(
        classes.contains(&"ShipCreateCommand".to_string()),
        "{classes:?}"
    );
    assert_eq!(state.aliens_in_view(PlayerId(1), 5.0).len(), 1);
}

#[tokio::test]
async fn two_players_see_each_other_and_moves_are_relayed() {
    let registry = MapRegistry::new();
    let mut a = join(&registry, 1, 0.0);
    let mut b = join(&registry, 2, 100.0);

    // Each one receives the other's ShipCreateCommand.
    assert_eq!(
        next_packet(&mut a).await.as_deref(),
        Some("ShipCreateCommand")
    );
    assert_eq!(
        next_packet(&mut b).await.as_deref(),
        Some("ShipCreateCommand")
    );

    // A moves; B, who sees A, receives the MoveCommand.
    registry
        .handle(1, Clock::fixed(0.0))
        .send(MapCmd::Move {
            player: PlayerId(1),
            to: Pos::new(500.0, 0.0),
            from: None,
        })
        .await;
    assert_eq!(next_packet(&mut b).await.as_deref(), Some("MoveCommand"));
    // A does not receive its own movement (the client already moved).
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(100), a.recv())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_player_can_hit_another_player() {
    let registry = MapRegistry::new();
    let mut a = join(&registry, 1, 0.0);
    let mut b = join(&registry, 2, 100.0);
    let _ = next_packet(&mut a).await;
    let _ = next_packet(&mut b).await;
    let handle = registry.handle(1, Clock::fixed(0.0));
    handle
        .send(MapCmd::Attack {
            player: PlayerId(1),
            target: lo_core::EntityId(2),
            weapon: lo_world::Weapon {
                damage: 2500,
                range: 1000.0,
                cooldown: 0.0,
                attack_type: 1,
            },
        })
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    // The victim gets the hit and the death screen; the attacker gets the hit and the explosion.
    let mut b_classes = Vec::new();
    let mut died: Option<(Option<lo_core::EntityId>, String, i32)> = None;
    while let Ok(msg) = b.try_recv() {
        match msg {
            SessionMsg::Packets(ps) => {
                b_classes.extend(ps.into_iter().map(|p| p.class.to_string()));
            }
            SessionMsg::Died {
                killer,
                killer_name,
                cause,
                ..
            } => died = Some((killer, killer_name, cause)),
            _ => {}
        }
    }
    assert!(
        b_classes.contains(&"AttackHitCommand".to_string()),
        "{b_classes:?}"
    );
    assert!(
        b_classes.contains(&"ShipDestroyedCommand".to_string()),
        "{b_classes:?}"
    );
    assert_eq!(
        died,
        Some((Some(lo_core::EntityId(1)), "pilot1".to_string(), 0)),
        "the victim did not die from its attacker"
    );
    let a_classes = packet_classes(&mut a);
    assert!(
        a_classes.contains(&"AttackHitCommand".to_string()),
        "{a_classes:?}"
    );
    assert!(
        a_classes.contains(&"ShipDestroyedCommand".to_string()),
        "{a_classes:?}"
    );
}

#[tokio::test]
async fn leaving_tells_the_others() {
    let registry = MapRegistry::new();
    let mut a = join(&registry, 1, 0.0);
    let mut b = join(&registry, 2, 10.0);
    assert_eq!(
        next_packet(&mut a).await.as_deref(),
        Some("ShipCreateCommand")
    );
    assert_eq!(
        next_packet(&mut b).await.as_deref(),
        Some("ShipCreateCommand")
    );

    let (left, behind) = tokio::sync::oneshot::channel();
    registry
        .handle(1, Clock::fixed(0.0))
        .send(MapCmd::Leave {
            player: PlayerId(2),
            left: Some(left),
        })
        .await;
    // the one who stays connected clears its own screen too
    let gone = behind.await.unwrap();
    assert_eq!(gone.len(), 1);
    assert_eq!(gone[0].class, "ShipRemoveCommand");
    assert_eq!(
        next_packet(&mut a).await.as_deref(),
        Some("ShipRemoveCommand")
    );
}

#[tokio::test]
async fn killing_an_alien_rewards_the_killer() {
    use lo_core::VictimKind;
    use lo_world::{AlienKind, AttackResult, RewardDelta, Weapon};

    let registry = MapRegistry::new();
    let mut a = join(&registry, 1, 0.0);
    let handle = registry.handle(1, Clock::fixed(0.0));
    assert!(a.try_recv().is_err());

    let mut state = lo_world::MapState::new(1);
    state.configure(1800.0, 250.0, 1000.0, 1150.0);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    state.join(ship(1, 0.0), tx);
    let reward = RewardDelta {
        credits: 250,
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
        Pos::new(100.0, 0.0),
    );
    let weapon = Weapon {
        damage: 60,
        range: 700.0,
        cooldown: 0.5,
        attack_type: 1,
    };

    assert_eq!(
        state.attack(PlayerId(1), alien, &weapon, 0.0),
        AttackResult::Hit {
            damage: 60,
            hp_left: 40
        }
    );
    // The shot is reported with the protocol's fields.
    match rx.try_recv() {
        Ok(SessionMsg::Packets(p)) => {
            assert_eq!(p.len(), 1);
            assert_eq!(p[0].class, "AttackHitCommand");
            assert_eq!(p[0].data["victimHitpoints"], serde_json::json!(40));
            assert_eq!(
                p[0].data["attackType"]["attackTypeValue"],
                serde_json::json!(1)
            );
        }
        other => panic!("expected the hit packet, got {other:?}"),
    }
    // The live values of a targeted alien follow the hit (`world.hit_npc`: `self.selection(n)`).
    match rx.try_recv() {
        Ok(SessionMsg::Selection { id, packet }) => {
            assert_eq!(id, alien.0 as i64);
            assert_eq!(packet.class, "ShipSelectionCommand");
            assert_eq!(packet.data["hitpoints"], serde_json::json!(40));
        }
        other => panic!("expected the selection, got {other:?}"),
    }
    assert_eq!(
        state.attack(PlayerId(1), alien, &weapon, 0.0),
        AttackResult::CoolingDown
    );
    assert_eq!(
        state.attack(PlayerId(1), alien, &weapon, 1.0),
        AttackResult::Killed { damage: 60 }
    );
    assert!(
        matches!(state.events.last(), Some(lo_core::GameEvent::Kill { victim: VictimKind::Alien { name, .. }, .. }) if name == "Streuner")
    );
    // The kill sends the death packets, then the reward.
    match rx.try_recv() {
        Ok(SessionMsg::Packets(p)) => {
            let classes: Vec<&str> = p.iter().map(|x| x.class).collect();
            assert_eq!(
                classes,
                vec![
                    "AttackHitCommand",
                    "ShipDestroyedCommand",
                    "ShipRemoveCommand",
                    "ShipDeselectionCommand"
                ]
            );
        }
        other => panic!("expected the death packets, got {other:?}"),
    }
    assert!(matches!(rx.try_recv(), Ok(SessionMsg::Reward(r))
            if r.credits == reward.credits && r.alien.is_some()));
    assert!(state.aliens_in_view(PlayerId(1), 1.0).is_empty());
    let _ = handle;
}

#[test]
fn collecting_a_box_and_an_ore() {
    use lo_core::{OreKind, PlayerId};
    use lo_world::{MapState, ShipSnapshot};

    let mut state = MapState::new(1);
    state.configure(1800.0, 250.0, 1000.0, 1150.0);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    state.join(ship(1, 0.0), tx);
    let reward = lo_world::RewardDelta {
        uridium: 10,
        ..lo_world::RewardDelta::default()
    };
    let b = state.spawn_box(Pos::new(50.0, 0.0), reward.clone());
    let got = state.collect_box(PlayerId(1), b, 0.0).unwrap();
    assert_eq!(got, reward);
    // The box's `RemoveCollectableCommand`, then the skeleton's reward.
    let mut rewarded = false;
    while let Ok(msg) = rx.try_recv() {
        if let SessionMsg::Reward(r) = msg {
            assert_eq!(r, reward);
            rewarded = true;
        }
    }
    assert!(rewarded);

    let o = state.spawn_ore(Pos::new(20.0, 0.0), OreKind::Palladium, 50);
    assert_eq!(state.collect_ore(PlayerId(1), o, 0.0), Some(50));
    let _ = ShipSnapshot { ..ship(1, 0.0) };
}

#[tokio::test]
async fn a_portal_asks_for_a_map_change_and_a_dead_ship_can_be_repaired() {
    use lo_world::SessionMsg;

    let mut state = lo_world::MapState::new(1);
    state.configure(1800.0, 250.0, 1000.0, 1150.0);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    state.join(ship(1, 0.0), tx);
    let portal = state.spawn_portal(2, Pos::new(50.0, 0.0));
    let (to, at) = state.use_portal(PlayerId(1), portal, 0.0).unwrap();
    assert_eq!((to, at), (2, Pos::new(50.0, 0.0)));
    assert!(matches!(
        rx.try_recv(),
        Ok(SessionMsg::ChangeMap { to: 2, .. })
    ));

    assert!(!state.damage(PlayerId(1), 500));
    assert!(matches!(rx.try_recv(), Ok(SessionMsg::Damaged { .. })));
    assert!(state.damage(PlayerId(1), 10_000));
    assert!(matches!(
        rx.try_recv(),
        Ok(SessionMsg::Damaged { hp: 0, .. })
    ));
    assert!(matches!(rx.try_recv(), Ok(SessionMsg::Died { .. })));
    assert!(matches!(
        state.events.last(),
        Some(lo_core::GameEvent::Died { .. })
    ));
    state.repair(PlayerId(1));
    assert_eq!(state.pos_of(PlayerId(1), 0.0).map(|p| p.x), Some(0.0));
}

#[tokio::test]
async fn the_registry_transfers_a_ship_between_maps() {
    let registry = MapRegistry::new();
    let mut on_two = join(&registry, 2, 0.0);
    // A second player already on map 1 so the transfer is observable.
    let _ = join(&registry, 3, 0.0);
    let _ = on_two.try_recv();

    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    registry
        .transfer(Clock::fixed(0.0), ship(1, 0.0), 1, 2, tx)
        .await;
    // The ship on map 2 sees the newcomer arrive.
    let mut seen = None;
    for _ in 0..4 {
        if let Some(p) = next_packet(&mut on_two).await {
            seen = Some(p);
            break;
        }
    }
    assert_eq!(seen.as_deref(), Some("ShipCreateCommand"));
    assert!(registry.get(1).is_some() && registry.get(2).is_some());
}
