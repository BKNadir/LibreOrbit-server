//! A bot's ship on a map: what its pilot does of what it sees (`ship.rs`).

mod common;

use common::World;
use lo_bots::catalog::Catalog;
use lo_bots::crowd::{Alone, Crowd, Society};
use lo_bots::goals::Goal;
use lo_bots::ship::fight::Rival;
use lo_bots::ship::{Act, Exit, Ground, Haul, View, Watcher};
use lo_core::pyrandom::Random;
use lo_core::{EntityId, PlayerId};
use lo_world::Pos;
use lo_world::scene::{Scene, SeenAlien, SeenBox, SeenShip};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;

const SIZE: (f64, f64) = (21000.0, 13100.0);
const MAP: i64 = 16;
const PLAYER: i64 = 77;

/// One player whom everybody can beat.
struct Weakling;

impl Society for Weakling {
    fn rival(&self, uid: i64) -> Option<Rival> {
        (uid == PLAYER).then_some(Rival {
            power: 0.1,
            company: 3,
            untouchable: false,
        })
    }
}

/// The veterans of the crowd test, one of them on the map, in session.
fn crowd(catalog: Arc<Catalog>, society: Box<dyn Society>, now: f64) -> (Crowd, usize) {
    let all: Value = serde_json::from_str(include_str!("data/crowd.json")).unwrap();
    let all = all.as_array().unwrap();
    let pack = all.iter().find(|p| p["name"] == "veterans").unwrap();
    let mut bots = json!({});
    for k in pack["end"].as_array().unwrap() {
        let mut k = k.clone();
        k["map"] = json!(MAP);
        k["target"] = Value::Null;
        let no = k["no"].to_string();
        bots[no] = k;
    }
    let saved = json!({"version": 1, "t": now, "name_log": 0, "bots": bots});
    let r = Random::new(5);
    let mut crowd = Crowd::load(catalog, &pack["package"], &saved, society, r, now);
    let armed = |b: &lo_bots::bot::Bot| b.pick_launcher_rocket().is_some() && b.company() == 2;
    let i = crowd.bots.iter().position(armed).expect("an armed bot");
    let b = &mut crowd.bots[i];
    b.online = true;
    b.session_end = now + 1e6;
    b.dead_until = 0.0;
    b.en_route.clear();
    b.goal = Some(Goal::Grinding);
    (crowd, i)
}

struct Stage {
    crowd: Crowd,
    i: usize,
    grounds: [Ground; 3],
    scene: Scene,
    now: f64,
}

impl Stage {
    fn new(society: Box<dyn Society>) -> Stage {
        let now = 1_790_000_000.0;
        let (mut crowd, i) = crowd(World::load().catalog, society, now);
        let portal = Exit {
            at: Pos::new(3000.0, 6000.0),
            to: 17,
            fee: false,
        };
        let ground = Ground {
            zones: vec![(3000.0, 6000.0, 1000.0)],
            exits: vec![portal],
            ..Ground::default()
        };
        let grounds = [1, 2, 3].map(|_| ground.clone());
        crowd.bots[i].k["x"] = json!(10000);
        crowd.bots[i].k["y"] = json!(6000);
        let watcher = Watcher {
            uid: PLAYER,
            name: "watcher".into(),
            at: Pos::new(10000.0, 6000.0),
        };
        let come = crowd.sync(MAP, &grounds, SIZE, &[watcher], now);
        let e = come.iter().find(|e| e.bot == i).expect("its ship");
        assert_eq!((e.at.x, e.at.y), (10000.0, 6000.0));
        let own = ship(e.uid, "itself", e.at, 2, (e.max_hp, e.max_shield));
        let scene = Scene {
            size: SIZE,
            ships: vec![own],
            ..Scene::default()
        };
        Stage {
            crowd,
            i,
            grounds,
            scene,
            now,
        }
    }

    /// `seconds` of looks at the same scene; its ship goes where it wants -> its acts.
    fn play(&mut self, seconds: f64) -> Vec<Act> {
        let mut out = Vec::new();
        for _ in 0..(seconds / 0.2) as usize {
            self.now += 0.2;
            let view = View {
                map: MAP,
                now: self.now,
                scene: &self.scene,
                grounds: &self.grounds,
                lairs: &HashMap::new(),
            };
            let acts = self.crowd.look(&view);
            for (_, acts) in acts.into_iter().filter(|a| a.0 == self.i) {
                for a in acts {
                    if let Act::Fly(to) = &a {
                        self.scene.ships[0].at = *to;
                    }
                    out.push(a);
                }
            }
        }
        out
    }
}

fn ship(uid: i64, name: &str, at: Pos, faction: i64, (hp, shield): (i64, i64)) -> SeenShip {
    SeenShip {
        player: PlayerId(uid as u64),
        name: name.into(),
        at,
        moving: false,
        faction,
        clan: 0,
        hp,
        shield,
        max_hp: hp,
        max_shield: shield,
        alive: true,
        gone: false,
        cloaked: false,
        protected: false,
        immune: false,
        frozen: false,
        pace: 1.0,
        laser_taken: 0.0,
        evasion: 0.0,
        effects: Default::default(),
    }
}

fn alien(id: u64, tip: &str, at: Pos, hp: i64) -> SeenAlien {
    SeenAlien {
        id: EntityId(id),
        tip: tip.into(),
        name: tip.into(),
        at,
        hp,
        shield: 0,
        max_hp: hp,
        max_shield: 0,
        damage: 10,
        ep: 400,
        boss: false,
        friendly: false,
        hidden: false,
        engaged: None,
        tag: None,
    }
}

fn shots(acts: &[Act]) -> (usize, usize, usize) {
    let lasers = acts.iter().filter(|a| matches!(a, Act::Laser { .. }));
    let salvo = |a: &&Act| matches!(a, Act::Rocket { delay, .. } if *delay > 0.0);
    let single = |a: &&Act| matches!(a, Act::Rocket { delay, .. } if *delay == 0.0);
    let rockets = acts.iter().filter(single).count();
    (lasers.count(), rockets, acts.iter().filter(salvo).count())
}

#[test]
fn it_hunts_the_alien_it_can_kill() {
    let mut s = Stage::new(Box::new(Alone));
    let at = Pos::new(10900.0, 6000.0);
    s.scene.aliens = vec![alien(9001, "somebody_new", at, 4000)];
    let acts = s.play(20.0);
    let (lasers, rockets, salvo) = shots(&acts);
    assert!(lasers > 5, "{acts:?}");
    assert!(rockets > 0);
    assert_eq!(salvo, 0, "no launcher for a weak alien");
    // tagged by someone else: nothing to win
    let mut s = Stage::new(Box::new(Alone));
    s.scene.aliens = vec![alien(9001, "somebody_new", at, 4000)];
    s.scene.aliens[0].tag = Some(PlayerId(PLAYER as u64));
    assert_eq!(shots(&s.play(20.0)).0, 0);
}

#[test]
fn it_answers_a_pilot_with_everything_it_has() {
    let mut s = Stage::new(Box::new(Weakling));
    let at = Pos::new(10400.0, 6000.0);
    let foe = ship(PLAYER, "watcher", at, 3, (9000, 0));
    s.scene.ships.push(foe);
    s.crowd.bot_hit(s.i, PLAYER as u64, s.now);
    let acts = s.play(12.0);
    let (lasers, _, salvo) = shots(&acts);
    assert!(lasers > 5, "{acts:?}");
    assert!(salvo > 0, "{acts:?}");
    let aimed = acts.iter().all(|a| match a {
        Act::Laser { target, .. } | Act::Rocket { target, .. } => *target == PLAYER as u64,
        _ => true,
    });
    assert!(aimed);
    // under a protection it is left alone, and the laser stops
    s.scene.ships[1].immune = true;
    let acts = s.play(12.0);
    assert_eq!(shots(&acts), (0, 0, 0));
    assert!(acts.contains(&Act::Cease));
}

#[test]
fn it_flees_to_the_portal_and_leaves_when_it_is_hit_there() {
    let mut s = Stage::new(Box::new(Alone));
    s.scene.ships[0].hp = 1;
    s.scene.ships[0].shield = 0;
    s.scene.aliens = vec![alien(9001, "somebody_new", Pos::new(10900.0, 6000.0), 4000)];
    let mut acts = Vec::new();
    for _ in 0..20 {
        s.crowd.bot_hit(s.i, 9001, s.now);
        acts.extend(s.play(1.0));
    }
    assert_eq!(shots(&acts).0, 0, "{acts:?}");
    assert!(s.scene.ships[0].at.x < 4000.0);
    assert!(acts.contains(&Act::Leave));
    s.crowd.left(s.i, &s.grounds, s.now);
    assert_eq!(s.crowd.bots[s.i].k["map"], json!(17));
    assert!(!s.crowd.bots[s.i].embodied);
}

#[test]
fn it_takes_the_boxes_and_leaves_what_does_not_fit() {
    let mut s = Stage::new(Box::new(Alone));
    let own = s.scene.ships[0].player;
    let chest = |hash: &str, tip: &str, x: f64, load: Value| SeenBox {
        hash: hash.into(),
        tip: tip.into(),
        at: Pos::new(x, 6000.0),
        load,
        tag: Some(own),
        only: None,
    };
    s.crowd.bots[s.i].sell_cargo();
    s.scene.boxes = vec![
        chest("bonus", "BONUS_BOX", 10100.0, Value::Null),
        chest(
            "ores",
            "FROM_SHIP",
            10300.0,
            json!({"cargo": {"1": 10_000_000}}),
        ),
        chest("mine", "SOMETHING", 10050.0, Value::Null),
    ];
    s.scene.boxes[1].tag = Some(own);
    let acts = s.play(4.0);
    let taken = |acts: &[Act], h: &str| {
        acts.iter().find_map(|a| match a {
            Act::Take {
                hash, haul, left, ..
            } if hash == h => Some((haul.clone(), left.clone())),
            _ => None,
        })
    };
    assert_eq!(taken(&acts, "bonus"), Some((Haul::Bonus, None)));
    s.scene.boxes.remove(0);
    let acts = s.play(6.0);
    let (haul, left) = taken(&acts, "ores").expect("the ores");
    assert_eq!(haul, Haul::Cargo);
    assert!(left.unwrap()["cargo"]["1"].as_i64().unwrap() < 10_000_000);
    assert!(s.crowd.bots[s.i].cargo_fill() >= 1.0);
    assert_eq!(taken(&acts, "mine"), None);
}

#[test]
fn a_hunter_attacks_the_pilots_of_the_other_companies() {
    let mut s = Stage::new(Box::new(Alone));
    let i = s.i;
    let enemy = |b: &&lo_bots::bot::Bot| b.company() != 2;
    let foe = s.crowd.bots.iter().find(enemy).unwrap();
    let (uid, company) = (foe.uid(), foe.company());
    let at = Pos::new(10400.0, 6000.0);
    s.scene.ships.push(ship(uid, "foe", at, company, (9000, 0)));
    s.crowd.bots[i].goal = Some(Goal::Pvp);
    assert!(shots(&s.play(120.0)).0 > 0);
    // one of its own company is left alone
    s.scene.ships[1].faction = 2;
    s.play(1.0);
    assert_eq!(shots(&s.play(120.0)).0, 0);
}

impl Stage {
    /// The bot flies another ship, all its abilities ready.
    fn board(&mut self, ship: &str) {
        let b = &mut self.crowd.bots[self.i];
        b.k["gear"]["ship"] = json!(ship);
        b.k["gear"]["design"] = Value::Null;
        b.loadout_changed();
        let e = self.crowd.outfitted(self.i);
        let own = &mut self.scene.ships[0];
        (own.hp, own.shield) = (e.max_hp, e.max_shield);
        (own.max_hp, own.max_shield) = (e.max_hp, e.max_shield);
    }

    fn shown(acts: &[Act], class: &str) -> usize {
        let of = |a: &&Act| matches!(a, Act::Show(name, _) if name == class);
        acts.iter().filter(of).count()
    }
}

#[test]
fn it_repairs_itself_once_until_its_ability_is_ready_again() {
    let mut s = Stage::new(Box::new(Alone));
    s.board("ship_solace");
    let whole = s.scene.ships[0].max_hp;
    s.scene.aliens = vec![alien(9001, "somebody_new", Pos::new(10900.0, 6000.0), 4000)];
    s.scene.ships[0].hp = whole / 10;
    let mut acts = Vec::new();
    for _ in 0..20 {
        s.crowd.bot_hit(s.i, 9001, s.now);
        acts.extend(s.play(1.0));
    }
    let big = |a: &&Act| matches!(a, Act::Heal { hp, .. } if *hp > whole / 4);
    assert_eq!(acts.iter().filter(big).count(), 1, "{acts:?}");
    let drawn = acts
        .iter()
        .any(|a| matches!(a, Act::Show(_, Value::String(t)) if t.starts_with("0|n|SD|A|1|0|")));
    assert!(drawn);
}

#[test]
fn an_effect_changes_the_ship_while_it_runs() {
    let mut s = Stage::new(Box::new(Weakling));
    s.board("ship_spectrum");
    let (hp, shield) = (s.scene.ships[0].max_hp, s.scene.ships[0].max_shield);
    (s.scene.ships[0].hp, s.scene.ships[0].shield) = (hp * 6 / 10, shield * 6 / 10);
    let at = Pos::new(10400.0, 6000.0);
    s.scene
        .ships
        .push(ship(PLAYER, "watcher", at, 3, (9000, 0)));
    let mut least: f64 = 0.0;
    for _ in 0..40 {
        s.crowd.bot_hit(s.i, PLAYER as u64, s.now);
        s.play(1.0);
        least = least.min(s.crowd.outfitted(s.i).guard.laser_taken);
    }
    assert_eq!(least, -0.9);
    assert_eq!(s.crowd.outfitted(s.i).guard.laser_taken, 0.0, "it is over");
}

#[test]
fn the_poison_goes_past_the_shield() {
    let mut s = Stage::new(Box::new(Weakling));
    s.board("ship_venom");
    let at = Pos::new(10400.0, 6000.0);
    s.scene
        .ships
        .push(ship(PLAYER, "watcher", at, 3, (90_000, 90_000)));
    let mut acts = Vec::new();
    for _ in 0..30 {
        s.crowd.bot_hit(s.i, PLAYER as u64, s.now);
        acts.extend(s.play(1.0));
    }
    let hits: Vec<i64> = acts
        .iter()
        .filter_map(|a| match a {
            Act::Blast { damage, hull, .. } => {
                assert!(hull);
                Some(*damage)
            }
            _ => None,
        })
        .collect();
    assert!(hits.len() > 5, "{acts:?}");
    assert_eq!(hits[..3], [1500, 1700, 1900]);
}

#[test]
fn a_mirror_answers_the_pilot_who_fires() {
    let mut s = Stage::new(Box::new(Weakling));
    s.board("ship_berserker");
    let (hp, shield) = (s.scene.ships[0].max_hp, s.scene.ships[0].max_shield);
    (s.scene.ships[0].hp, s.scene.ships[0].shield) = (hp / 2, shield / 2);
    let at = Pos::new(10400.0, 6000.0);
    s.scene
        .ships
        .push(ship(PLAYER, "watcher", at, 3, (9000, 0)));
    for _ in 0..120 {
        s.crowd.bot_hit(s.i, PLAYER as u64, s.now);
        let acts = s.play(0.2);
        if s.crowd.outfitted(s.i).guard.mirror > 0.0 {
            assert!(Stage::shown(&acts, "VisualModifierCommand") > 0);
            s.crowd.bot_wounded(s.i, PLAYER as u64, 50, true);
            let acts = s.play(0.2);
            // 5% got through: the whole hit goes back
            let back = acts.iter().any(|a| {
                matches!(
                    a,
                    Act::Blast {
                        damage: 999..=1000,
                        ..
                    }
                )
            });
            assert!(back, "{acts:?}");
            return;
        }
    }
    panic!("Revenge was never used");
}

#[test]
fn a_hail_of_hits_does_not_stop_its_thinking() {
    let mut s = Stage::new(Box::new(Weakling));
    s.scene.ships[0].hp = 1;
    s.scene.ships[0].shield = 0;
    s.scene.aliens = vec![alien(9001, "somebody_new", Pos::new(10900.0, 6000.0), 4000)];
    let mut acts = Vec::new();
    for _ in 0..40 {
        s.crowd.bot_hit(s.i, 9001, s.now);
        s.crowd.bot_hit(s.i, PLAYER as u64, s.now);
        acts.extend(s.play(0.2));
    }
    assert!(acts.iter().any(|a| matches!(a, Act::Fly(_))), "{acts:?}");
}
