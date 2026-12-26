//! A bot's ship on a map: what its pilot does of what it sees (`ship.rs`).

mod common;

use common::World;
use lo_bots::catalog::Catalog;
use lo_bots::crowd::{Alone, Crowd, Society};
use lo_bots::drafts::Draft;
use lo_bots::goals::Goal;
use lo_bots::ship::fight::Rival;
use lo_bots::ship::tactics::Battle;
use lo_bots::ship::tactics::beacon::{Ball, RaidNews, RaidPlan};
use lo_bots::ship::{Act, Exit, Ground, Haul, View, Watcher};
use lo_core::pyrandom::Random;
use lo_core::{EntityId, PlayerId};
use lo_game::sector_control::Sector;
use lo_game::team_match::Front;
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
            shell: Default::default(),
        })
    }
}

/// The veterans of the crowd test, one of them on the map, in session.
fn crowd(
    catalog: Arc<Catalog>,
    society: Box<dyn Society>,
    now: f64,
    refused: &[&str],
) -> (Crowd, usize) {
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
    let mut package = pack["package"].clone();
    for what in refused {
        package["settings"]["permissions"][*what] = json!(false);
    }
    let mut crowd = Crowd::load(catalog, &package, &saved, society, r, now);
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
    battle: Option<i64>,
}

impl Stage {
    fn new(society: Box<dyn Society>) -> Stage {
        Stage::refused(society, &[])
    }

    /// A pack without some of its permissions.
    fn refused(society: Box<dyn Society>, refused: &[&str]) -> Stage {
        let now = 1_790_000_000.0;
        let (mut crowd, i) = crowd(World::load().catalog, society, now, refused);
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
            battle: None,
        }
    }

    /// `seconds` of looks at the same scene; its ship goes where it wants -> its acts.
    fn play(&mut self, seconds: f64) -> Vec<Act> {
        let mut out = Vec::new();
        for _ in 0..(seconds / 0.2) as usize {
            self.now += 0.2;
            let view = View {
                battle: self.battle,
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
        jammed: false,
        frozen: false,
        pace: 1.0,
        laser_taken: 0.0,
        evasion: 0.0,
        effects: Default::default(),
        aim: None,
        firing: false,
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

const CANNONS: [&str; 4] = ["midas", "nidhogg", "helios", "indra"];

impl Stage {
    fn bot(&mut self) -> &mut lo_bots::bot::Bot {
        &mut self.crowd.bots[self.i]
    }

    /// A ship without abilities.
    fn plain(&mut self) {
        self.board("ship_goliath");
    }

    fn enemy(&mut self, at: Pos, hull: (i64, i64)) {
        self.scene.ships.push(ship(PLAYER, "watcher", at, 3, hull));
    }

    /// Under a player's fire, with this share of its hull and shield.
    fn hurt(&mut self, share: f64, seconds: usize) -> Vec<Act> {
        let own = &mut self.scene.ships[0];
        own.hp = (own.max_hp as f64 * share) as i64;
        own.shield = (own.max_shield as f64 * share) as i64;
        let mut acts = Vec::new();
        for _ in 0..seconds {
            self.crowd.bot_hit(self.i, PLAYER as u64, self.now);
            acts.extend(self.play(1.0));
        }
        acts
    }

    fn lines(acts: &[Act], start: &str) -> usize {
        let of = |a: &&Act| matches!(a, Act::Show(_, Value::String(t)) if t.starts_with(start));
        acts.iter().filter(of).count()
    }
}

#[test]
fn in_danger_it_uses_its_shield_and_its_technologies() {
    let mut s = Stage::new(Box::new(Weakling));
    s.plain();
    let b = s.bot();
    b.k["gear"]["extras"] = json!({"equipment_extra_cpu_ish-01": 1});
    b.k["stock"]["ammunition_mine_acm-01"] = json!(25);
    b.k["stock"]["tech_backup-shields"] = json!(1);
    b.k["stock"]["tech_battle-repair-bot"] = json!(1);
    s.enemy(Pos::new(10400.0, 6000.0), (90_000, 0));
    let acts = s.hurt(0.2, 25);
    assert_eq!(Stage::lines(&acts, "0|n|ISH|"), 1, "{acts:?}");
    let immune =
        |a: &&Act| matches!(a, Act::Afflict { kind: "immune_until", sec, .. } if *sec == 3.0);
    assert_eq!(acts.iter().filter(immune).count(), 1);
    assert_eq!(Stage::lines(&acts, "0|n|A|S|SBU|"), 1);
    let shield = |a: &&Act| {
        matches!(
            a,
            Act::Heal {
                hp: 0,
                shield: 75_000
            }
        )
    };
    assert_eq!(acts.iter().filter(shield).count(), 1);
    let repairs = |a: &&Act| {
        matches!(
            a,
            Act::Heal {
                hp: 10_000,
                shield: 0
            }
        )
    };
    assert_eq!(acts.iter().filter(repairs).count(), 10);
    // ten for the shield, and those it drops behind it as it flees
    let mines = acts.iter().filter(|a| matches!(a, Act::Mine(_))).count() as i64;
    let b = s.bot();
    assert_eq!(b.stock("ammunition_mine_acm-01"), 15 - mines);
    assert_eq!(b.stock("tech_backup-shields"), 0);
}

#[test]
fn without_the_permission_it_keeps_them() {
    let mut s = Stage::refused(Box::new(Weakling), &["technology"]);
    s.plain();
    s.bot().k["stock"]["tech_backup-shields"] = json!(1);
    s.enemy(Pos::new(10400.0, 6000.0), (90_000, 0));
    s.hurt(0.2, 20);
    assert_eq!(s.bot().stock("tech_backup-shields"), 1);
}

#[test]
fn a_fleeing_pilot_drops_an_emp_and_hides() {
    let mut s = Stage::new(Box::new(Weakling));
    s.plain();
    let b = s.bot();
    b.k["personality"]["traits"]["risk"] = json!(0.1);
    b.k["gear"]["extras"] = json!({"equipment_extra_cpu_cl04k-m": 10});
    b.k["stock"]["ammunition_specialammo_emp-01"] = json!(5);
    s.enemy(Pos::new(10400.0, 6000.0), (90_000, 0));
    let acts = s.hurt(0.1, 4);
    assert_eq!(Stage::lines(&acts, "0|n|EMP|"), 1, "{acts:?}");
    assert!(acts.contains(&Act::Jam(3.0)));
    assert_eq!(Stage::lines(&acts, "0|n|INV|"), 1);
    assert!(s.crowd.is_cloaked(s.i));
    assert_eq!(s.bot().stock("ammunition_specialammo_emp-01"), 4);
}

#[test]
fn a_smart_bomb_takes_a_fifth_of_the_enemies_near() {
    let mut s = Stage::new(Box::new(Weakling));
    s.plain();
    let b = s.bot();
    b.k["personality"]["traits"]["aggression"] = json!(0.9);
    b.k["gear"]["extras"] = json!({"equipment_extra_cpu_smb-01": 1});
    b.k["cargo"]["3"] = json!(150);
    b.k["stock"]["ammunition_mine_acm-01"] = Value::Null;
    s.enemy(Pos::new(10300.0, 6000.0), (100_000, 50_000));
    let acts = s.hurt(0.9, 12);
    let bomb = Act::Blast {
        target: PLAYER as u64,
        damage: 30_000,
        hull: false,
    };
    assert_eq!(acts.iter().filter(|a| **a == bomb).count(), 1, "{acts:?}");
    assert_eq!(s.bot().cargo(3), 50, "a hundred Xenomit");
}

#[test]
fn its_particle_cannons_and_drives_fire_with_its_lasers() {
    let mut hits = [0usize; 4];
    for (n, name) in CANNONS.into_iter().enumerate() {
        let mut s = Stage::new(Box::new(Alone));
        s.plain();
        let element = ["aurum", "corrosive", "thermal", "electro"][n];
        let table = s.crowd.bots[s.i].catalog().particle["slugs"].clone();
        let slugs = table.as_object().unwrap().iter();
        let slug = slugs.clone().find(|(_, v)| v["element"] == element);
        let slug = slug.unwrap().0.clone();
        let b = s.bot();
        let cannon = format!("equipment_weapon_cannon_ul-{name}");
        b.k["gear"]["particle"] = json!({"cannons": {element: cannon}, "breakers": [], "lenses": [],
                                         "drives": ["equipment_weapon_drive_igd-l01"]});
        for loot in table.as_object().unwrap().keys() {
            b.k["stock"][loot] = Value::Null;
        }
        b.k["stock"][&slug] = json!(50);
        b.k["stock"]["ammunition_spool_gsp-30"] = json!(50);
        for (k, x) in [10300.0, 10400.0, 10450.0].into_iter().enumerate() {
            let at = Pos::new(x, 6000.0);
            s.scene
                .aliens
                .push(alien(9001 + k as u64, "somebody_new", at, 900_000));
        }
        let mut acts = Vec::new();
        for _ in 0..30 {
            s.crowd.bot_hit(s.i, 9001, s.now);
            acts.extend(s.play(1.0));
        }
        let beams = |of: i32| {
            let all = acts.iter().filter_map(move |a| match a {
                Act::Beam {
                    target,
                    damage,
                    kind,
                    ..
                } if *kind == of => Some((*target, *damage)),
                _ => None,
            });
            all.collect::<Vec<_>>()
        };
        let shots = Stage::shown(&acts, "CannonAttackCommand");
        assert!((5..=8).contains(&shots), "{name}: {shots}");
        assert_eq!(s.bot().stock(&slug), 50 - shots as i64);
        hits[n] = beams(21).len();
        let others = beams(21).iter().filter(|h| h.0 != 9001).count();
        assert_eq!(others > 0, n >= 2, "{name} reaches the aliens around");
        let held = |a: &Act| matches!(a, Act::Afflict { kind: "frozen", sec, .. } if *sec == 5.0);
        assert_eq!(acts.iter().any(held), n == 0, "{name} holds");
        // a field of the lightest drive: 54 a second to each alien, more on a corroded one
        let field = beams(22);
        assert!(field.len() > 30, "{name}: {}", field.len());
        let most = if n == 1 { 54 * 5 / 4 } else { 54 };
        assert!(
            field.iter().all(|h| (54..=most).contains(&h.1)),
            "{field:?}"
        );
    }
    assert!(hits.iter().all(|h| *h > 0), "{hits:?}");
}

#[test]
fn a_chain_impulse_empties_the_shields_of_a_pack() {
    let mut s = Stage::new(Box::new(Alone));
    s.plain();
    s.bot().k["stock"]["tech_chain-impulse"] = json!(2);
    for k in 0..4 {
        let at = Pos::new(10300.0 + 50.0 * k as f64, 6000.0);
        let mut a = alien(9001 + k, "somebody_new", at, 900_000);
        a.shield = 4000 * k as i64;
        s.scene.aliens.push(a);
    }
    let mut acts = Vec::new();
    for _ in 0..20 {
        s.crowd.bot_hit(s.i, 9001, s.now);
        acts.extend(s.play(1.0));
    }
    let taken = acts.iter().filter_map(|a| match a {
        Act::Beam {
            damage,
            shield: true,
            ..
        } => Some(*damage),
        _ => None,
    });
    let mut taken: Vec<i64> = taken.collect();
    taken.sort_unstable();
    assert_eq!(taken, [0, 4000, 8000, 10_000]);
    assert_eq!(Stage::lines(&acts, "0|n|ECI|1|"), 1);
}

#[test]
fn in_a_match_it_waits_for_the_attack_phase_then_fires_at_the_others() {
    let mut s = Stage::new(Box::new(Weakling));
    let attack_at = s.now + 10.0;
    let battle = Battle {
        map: MAP,
        hero: PLAYER,
        sides: vec![3, 2],
        spawns: vec![(12000.0, 6000.0), (10000.0, 6000.0)],
        radius: 1200.0,
        attack_at,
        pilots: vec![s.i],
        ..Battle::default()
    };
    s.crowd.battles.insert(PLAYER, battle);
    s.battle = Some(PLAYER);
    let (hero, mates) = (PLAYER, Vec::new());
    s.crowd.bots[s.i].draft = Some(Draft { hero, mates });
    // the player of the other side, within reach
    let at = Pos::new(10500.0, 6000.0);
    s.scene
        .ships
        .push(ship(PLAYER, "hero", at, 3, (200_000, 0)));
    let early = s.play(9.0);
    assert_eq!(shots(&early), (0, 0, 0), "it fires in the start phase");
    let own = s.scene.ships[0].at;
    let far = own.distance(Pos::new(10000.0, 6000.0));
    assert!(far <= 1200.0, "it left the start zone: {far} {own:?}");
    let late = s.play(20.0);
    assert!(shots(&late).0 > 5, "it does not fire: {:?}", shots(&late));

    // of the same company: never
    s.scene.ships[1].faction = 2;
    s.crowd.battles.get_mut(&PLAYER).unwrap().sides = vec![2, 3];
    s.play(3.0);
    assert_eq!(shots(&s.play(8.0)), (0, 0, 0), "it fires at its own side");
}

#[test]
fn in_sector_control_it_flies_to_a_point_and_fights_there() {
    let mut s = Stage::new(Box::new(Weakling));
    let attack_at = s.now + 5.0;
    let points = [(12000.0, 6000.0), (14000.0, 9000.0)];
    let points = points.iter().map(|at| Sector {
        at: *at,
        ..Sector::default()
    });
    let front = Front {
        points: points.collect(),
        radius: 650.0,
        held: vec![(1, 0), (2, 0), (3, 0)],
        tickets: [500.0; 3],
        late_at: s.now + 900.0,
        ..Front::default()
    };
    let battle = Battle {
        map: MAP,
        hero: PLAYER,
        sides: vec![3, 1, 2],
        spawns: vec![(16000.0, 6000.0), (16000.0, 10000.0), (10000.0, 6000.0)],
        radius: 900.0,
        attack_at,
        pilots: vec![s.i],
        front: Some(front),
        ..Battle::default()
    };
    s.crowd.battles.insert(PLAYER, battle);
    s.battle = Some(PLAYER);
    let (hero, mates) = (PLAYER, Vec::new());
    s.crowd.bots[s.i].draft = Some(Draft { hero, mates });
    s.play(4.0);
    let own = s.scene.ships[0].at;
    let far = own.distance(Pos::new(10000.0, 6000.0));
    assert!(far <= 900.0, "it left the start area: {far} {own:?}");
    s.play(25.0);
    let away = s.scene.ships[0].at.distance(Pos::new(12000.0, 6000.0));
    assert!(away <= 650.0, "it is not at the point: {away}");

    // the player comes there: it fires, and stays in the circle
    let at = Pos::new(12200.0, 6000.0);
    s.scene
        .ships
        .push(ship(PLAYER, "hero", at, 3, (200_000, 0)));
    let acts = s.play(20.0);
    assert!(shots(&acts).0 > 5, "it does not fire: {:?}", shots(&acts));
    let away = s.scene.ships[0].at.distance(Pos::new(12000.0, 6000.0));
    assert!(away <= 650.0, "it left the point: {away}");
}

fn raid_plan() -> RaidPlan {
    RaidPlan {
        map: MAP,
        beacon: 132,
        thieves: 2,
        at: Pos::new(12000.0, 9000.0),
        radius: 450.0,
        slow: 0.25,
        min_level: 1,
        sec: 600.0,
    }
}

#[test]
fn a_raider_takes_the_beacon_and_escapes_with_it() {
    let mut s = Stage::new(Box::new(Alone));
    let come = s.crowd.start_raid(PLAYER, &raid_plan(), s.now);
    assert!((1..=3).contains(&come.len()), "{come:?}");
    let news = s.crowd.raid_news();
    assert!(
        matches!(&news[..], [(PLAYER, RaidNews::Began { escorts, .. })] if *escorts == come.len() - 1)
    );
    s.i = come[0];
    assert_eq!(s.crowd.bots[s.i].goal, Some(Goal::Match));
    let watcher = Watcher {
        uid: PLAYER,
        name: "watcher".into(),
        at: Pos::new(10000.0, 6000.0),
    };
    let grounds = s.grounds.clone();
    let here = s.crowd.sync(MAP, &grounds, SIZE, &[watcher], s.now);
    let e = here.iter().find(|e| e.bot == s.i).expect("its ship");
    s.scene.ships = vec![ship(e.uid, "itself", e.at, 2, (e.max_hp, e.max_shield))];

    let acts = s.play(20.0);
    let slowed =
        |a: &Act| matches!(a, Act::Afflict { kind: "slow", source, .. } if source == "ctb");
    assert_eq!(acts.iter().filter(|a| slowed(a)).count(), 1);
    let uid = s.crowd.bots[s.i].uid();
    let news = s.crowd.raid_news();
    let taken = |n: &(i64, RaidNews)| matches!(n.1, RaidNews::Taken { uid: u, .. } if u == uid);
    assert!(news.iter().any(taken), "{news:?}");
    let freed = |n: &(i64, RaidNews)| matches!(n.1, RaidNews::Freed { escaped: true, .. });
    assert!(news.iter().any(freed), "{news:?}");
    // the way out is the portal
    assert!(acts.contains(&Act::Fly(Pos::new(3000.0, 6000.0))));
    s.crowd.close_raids(s.now);
    assert_eq!(s.crowd.raid_news(), vec![(PLAYER, RaidNews::Over)]);
    assert!(s.crowd.bots[s.i].draft.is_none() && s.crowd.bots[s.i].map() != MAP);
}

#[test]
fn without_its_thief_the_raid_is_over() {
    let mut s = Stage::new(Box::new(Alone));
    let come = s.crowd.start_raid(PLAYER, &raid_plan(), s.now);
    s.crowd.raid_news();
    s.crowd.raider_fell(come[0], s.now);
    assert_eq!(s.crowd.raid_news(), vec![(PLAYER, RaidNews::Over)]);
    assert!(come.iter().all(|i| s.crowd.bots[*i].draft.is_none()));
}

#[test]
fn the_company_of_a_stolen_beacon_hunts_its_carrier() {
    let mut s = Stage::new(Box::new(Weakling));
    s.enemy(Pos::new(10300.0, 6000.0), (900_000, 0));
    s.crowd.carries(PLAYER, Some((2, 3)));
    let acts = s.play(15.0);
    let at_player = |a: &&Act| matches!(a, Act::Laser { target, .. } if *target == PLAYER as u64);
    assert!(acts.iter().filter(at_player).count() > 3);
}

#[test]
fn some_play_for_the_ball_for_a_while() {
    let mut s = Stage::new(Box::new(Alone));
    let id = 150_400_001;
    s.scene.aliens = vec![alien(
        id,
        "spaceball",
        Pos::new(10400.0, 6000.0),
        1_000_000_000,
    )];
    s.crowd.contests.ball = Some(Ball {
        id,
        map: MAP,
        owner: 2,
    });
    let acts = s.play(1200.0);
    let shots = acts
        .iter()
        .filter(|a| matches!(a, Act::Laser { target, .. } if *target == id));
    assert!(shots.count() > 50);
}

#[test]
fn an_idle_bot_accompanies_a_pilot_it_likes_and_fires_at_their_target() {
    let mut s = Stage::new(Box::new(Alone));
    s.enemy(Pos::new(10600.0, 6000.0), (900_000, 0));
    s.scene.ships[1].faction = 2;
    let (i, now) = (s.i, s.now);
    let hero = s.scene.ships[1].name.clone();
    for _ in 0..20 {
        s.crowd.bots[i].memory.event(&hero, "gift", now, 1.0);
    }
    let helps = |a: &Act| *a == Act::Help(Some(PLAYER as u64));
    let mut joined = false;
    for _ in 0..200 {
        // the player stays near while it looks around
        let own = s.scene.ships[0].at;
        s.scene.ships[1].at = Pos::new(own.x + 600.0, own.y);
        if s.play(5.0).iter().any(helps) {
            joined = true;
            break;
        }
    }
    assert!(joined, "it never joined the player");
    s.play(5.0);
    let away = s.scene.ships[0].at.distance(s.scene.ships[1].at);
    assert!((200.0..500.0).contains(&away), "{away}");

    let at = Pos::new(s.scene.ships[1].at.x + 300.0, s.scene.ships[1].at.y);
    s.scene.aliens = vec![alien(9, "npc_x", at, 3000)];
    s.scene.aliens[0].tag = Some(PlayerId(PLAYER as u64));
    assert_eq!(shots(&s.play(5.0)).0, 0, "not its target yet");
    s.scene.ships[1].aim = Some(EntityId(9));
    assert!(shots(&s.play(6.0)).0 > 2);
    // the time is over
    s.scene.aliens.clear();
    let acts = s.play(200.0);
    assert!(acts.contains(&Act::Help(None)));
}
