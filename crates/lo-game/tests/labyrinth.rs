//! The Frozen Labyrinth against OpenOrbit's `labyrinth.py` (`tests/data/labyrinth.json`, written by
//! `tools/labyrinth_diff/gen_fixture.py`), and the keys, the Synk and the boxes.

use lo_core::pyrandom::Random;
use lo_data::GameData;
use lo_game::labyrinth::{self, Hunter, Labyrinth, SYNK};
use lo_game::map_links::MapLinks;
use lo_game::{loot, world::WorldData};
use lo_save::Profile;
use serde_json::{Value, json};
use std::path::Path;

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn load() -> (GameData, Labyrinth, MapLinks) {
    let data = GameData::new(root().join("data"), None);
    let lab = Labyrinth::load(&data).unwrap();
    let links = MapLinks::load(&data).unwrap();
    (data, lab, links)
}

fn profile(d: Value) -> Profile {
    Profile::from_value("test.json", d)
}

#[test]
fn portals_regions_and_types_as_in_openorbit() {
    let (data, lab, links) = load();
    let file = root().join("crates/lo-game/tests/data/labyrinth.json");
    let fx: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let maps = fx["portals"].as_object().unwrap();
    assert_eq!(maps.len(), 16);
    for (map, want) in maps {
        let got = lab.portals(&links, map.parse().unwrap(), 5);
        assert_eq!(&Value::Array(got), want, "map {map}");
    }
    for z in fx["zones"].as_array().unwrap() {
        let n = |i: usize| z[i].as_f64().unwrap();
        let got = lab.zone_of(&links, n(0) as i64, n(1), n(2));
        assert_eq!(got as i64, z[3].as_i64().unwrap(), "{z}");
    }
    let types = &WorldData::load(&data).unwrap().cfg["types"];
    for (k, want) in fx["types"].as_object().unwrap() {
        let mut got = types[k].clone();
        let own = got.as_object_mut().unwrap();
        own.remove("lab");
        own.remove("invulnerable");
        assert_eq!(&got, want, "{k}");
    }
}

#[test]
fn every_region_is_populated_with_known_aliens_inside_it() {
    let (data, lab, links) = load();
    let world = WorldData::load(&data).unwrap();
    let mut rng = Random::default();
    for map in 430..=445 {
        for zone in 0..4 {
            let rows = lab.population(map, zone);
            assert!(!rows.is_empty());
            for (tip, n) in rows {
                assert!(n > 0 && world.cfg["types"][&tip].is_object(), "{tip}");
            }
            let (x, y) = lab.spot(&links, map, zone, &[], &mut rng);
            assert_eq!(lab.zone_of(&links, map, x, y), zone);
        }
    }
}

#[test]
fn keys_and_synk() {
    let (_, lab, _) = load();
    let mut rng = Random::default();
    let mut p = profile(json!({"pilot": {"userId": 7, "userName": "Me"}}));
    assert_eq!(labyrinth::keys(&p), 0);
    let msgs = labyrinth::add_keys(&mut p, 2);
    assert_eq!(msgs[0].1, json!({"labyrinthKeys": 2}));
    let (map, zone, _) = lab.synk(&mut p, 100.0, &mut rng);
    assert!(lab.has(map) && zone < 4);
    assert_eq!(lab.synk(&mut p, 200.0, &mut rng), (map, zone, 100.0));
    assert_eq!(lab.synk_killed(&mut p, 1000.0, &mut rng), 1);
    let (_, _, when) = lab.synk(&mut p, 1000.0, &mut rng);
    assert!((1300.0..=1600.0).contains(&when), "{when}");
    let state = lab.synk_cmd(&mut p, 1000.0, &mut rng).1;
    assert_eq!(state["isGateActive"], json!(false));
    assert_eq!(Hunter::of(&p).kills, 1);
    assert_eq!(labyrinth::keys(&p), 2);
}

#[test]
fn the_ten_best_hunters() {
    let hunter = |uid: i64, kills: i64| {
        profile(
            json!({"pilot": {"userId": uid, "userName": format!("P{uid}")}, "labyrinth": {"hunts": kills}}),
        )
    };
    let all: Vec<Hunter> = (1..=12).map(|i| Hunter::of(&hunter(i, i))).collect();
    let top = labyrinth::top_rankers(&all, &all[0]).1["topRankers"].clone();
    let kills: Vec<i64> = top
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["kills"].as_i64().unwrap())
        .collect();
    assert_eq!(kills, (3..=12).rev().collect::<Vec<_>>());
    let none = [Hunter::of(&hunter(1, 0))];
    let top = labyrinth::top_rankers(&none, &none[0]).1["topRankers"].clone();
    assert_eq!((&top[0]["rank"], &top[0]["kills"]), (&json!(1), &json!(0)));
}

#[test]
fn drops_and_the_synks_box() {
    let (data, lab, _) = load();
    let types = WorldData::load(&data).unwrap().cfg["types"].clone();
    let mut rng = Random::default();
    let (keys, items) = lab.loot(&types["lab_skoll"], &mut rng);
    assert_eq!(keys, 3);
    assert_eq!(items.len(), 2);
    let found = (0..2000).filter(|_| lab.loot(&types["lab_frozen_icy"], &mut rng).0 == 1);
    assert!((50..160).contains(&found.count()));
    let spec = &types[SYNK]["box"];
    for _ in 0..50 {
        let got = loot::roll(spec, &json!({}), &mut rng);
        assert!((4..=5).contains(&got.len()), "{got:?}");
        let ammo = got
            .iter()
            .find(|(l, _)| l == "ammunition_rocket_bdr-1211")
            .unwrap();
        assert!((1000..=2000).contains(&ammo.1));
    }
    let one = json!({"guaranteed": [["a", 1]], "contents": [["b", 2, 0], ["c", [3, 4], 5]]});
    let got = loot::roll(&one, &json!({}), &mut rng);
    assert_eq!((got[0].0.as_str(), got[1].0.as_str()), ("a", "c"));
}
