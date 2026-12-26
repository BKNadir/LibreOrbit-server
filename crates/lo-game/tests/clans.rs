//! Clans between pilots: founding, an application accepted, war and its relations, taxes, and `clans.json`.
//! `tools/clan_diff` compares the messages with OpenOrbit's.

use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::cbs_assets::CbsAssets;
use lo_game::clan::{Book, Cx, Out, person};
use lo_game::items::ItemData;
use lo_game::map_links::MapLinks;
use lo_game::ranks::hof_shared;
use lo_game::shop::Shop;
use lo_save::Profile;
use serde_json::{Value, json};
use std::path::Path;

fn pilot(name: &str, uid: i64) -> Profile {
    let d = json!({
        "pilot": {"userName": name, "userId": uid, "credits": 9_000_000, "uridium": 50_000, "factionId": 1, "ep": 1000,
                  "honourPoints": 101, "level": 1, "dailyRank": 1},
        "position": {"mapId": 1, "x": 0, "y": 0}, "ships": {}, "drones": [], "items": {}, "other_items": {},
    });
    Profile::from_value(format!("{name}.json"), d)
}

struct Server {
    shop: Shop,
    items: ItemData,
    links: MapLinks,
    cbs: CbsAssets,
    settings: Settings,
}

impl Server {
    fn new() -> Server {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let data = GameData::new(root, None);
        Server {
            shop: Shop::load(&data).expect("shop"),
            items: ItemData::load(&data).expect("items"),
            links: MapLinks::load(&data).expect("links"),
            cbs: CbsAssets::load(&data).expect("cbs"),
            settings: Settings::unbound(),
        }
    }

    /// The first pilot asks; the others are told as their sessions would.
    fn ask(&self, book: &mut Book, who: &mut [&mut Profile], name: &str, f: Value) -> Out {
        let cx = Cx {
            shop: &self.shop,
            items: &self.items,
            links: &self.links,
            settings: &self.settings,
            cbs: &self.cbs,
            built: Default::default(),
            lang: "en",
            multiplayer: true,
            people: who.iter().map(|p| person(p)).collect::<Vec<_>>().into(),
            now: 1_000_000.0,
            log: &|_| {},
        };
        let out = book.handle(&cx, who[0], name, &f).expect("a clan request");
        for (key, n) in &out.notices {
            let found = who.iter_mut().skip(1).find(|p| person(p).key == *key);
            if let Some(p) = found {
                book.notice(&cx, p, n);
            }
        }
        out
    }
}

#[test]
fn a_clan_from_its_founding_to_a_war() {
    let s = Server::new();
    let dir = std::env::temp_dir().join(format!("lo_clans_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut book = Book::open(dir.join("clans.json"));
    let (mut a, mut b, mut c) = (pilot("Ann", 1), pilot("Bob", 2), pilot("Cid", 3));

    let first = json!({"clanTag": "ONE", "clanName": "First"});
    s.ask(&mut book, &mut [&mut a], "FoundClanRequest", first.clone());
    let one = a.d["pilot"]["clanId"].as_i64().unwrap();
    assert!(one > 0 && a.d["pilot"]["clanTag"] == "ONE");
    let out = s.ask(&mut book, &mut [&mut c], "FoundClanRequest", first);
    assert_eq!(out.msgs[0].1["success"], false, "the name is taken");
    s.ask(
        &mut book,
        &mut [&mut c],
        "FoundClanRequest",
        json!({"clanTag": "TWO", "clanName": "Second"}),
    );
    let two = c.d["pilot"]["clanId"].as_i64().unwrap();

    // an application, accepted by the leader
    s.ask(
        &mut book,
        &mut [&mut b, &mut a],
        "ApplyClanRequest",
        json!({"clanId": one, "message": "hello"}),
    );
    let id = book.get(one).unwrap()["applications"][0]["id"].clone();
    s.ask(
        &mut book,
        &mut [&mut a, &mut b],
        "ApplyAcceptRequest",
        json!({"applyId": id}),
    );
    assert_eq!(b.d["pilot"]["clanId"], one);
    assert_eq!(b.d["clan"]["members"].as_object().unwrap().len(), 2);

    // only taxed income pays into the treasury
    s.ask(
        &mut book,
        &mut [&mut a, &mut b],
        "ChangeClanTaxRequest",
        json!({"tax": 5}),
    );
    assert_eq!(book.tax(&mut b, 1000, "sellOre_1"), 50);
    assert_eq!(book.tax(&mut b, 1000, "auction_bookMoneyBack"), 0);
    assert_eq!(book.get(one).unwrap()["treasury"], 50);

    // a war needs credits in the treasury
    let war = json!({"diploForm": 3, "diploClanID": two, "desc": ""});
    s.ask(
        &mut book,
        &mut [&mut a, &mut b, &mut c],
        "ClanNewDiplomacyRequest",
        war.clone(),
    );
    assert_eq!(book.relation(one, two, 1_000_001.0), 0);
    for _ in 0..200 {
        book.tax(&mut b, 1_000_000, "sellOre_1");
    }
    s.ask(
        &mut book,
        &mut [&mut a, &mut b, &mut c],
        "ClanNewDiplomacyRequest",
        war,
    );
    assert_eq!(book.relation(one, two, 1_000_001.0), 3);
    assert_eq!(book.relation(two, one, 1_000_001.0), 3);

    // the file brings it all back
    let (file, text) = book.take_unsaved().expect("something to write");
    std::fs::write(&file, text).unwrap();
    assert!(book.take_unsaved().is_none(), "nothing new to write");
    let again = Book::open(file);
    assert_eq!(again.relation(one, two, 1_000_001.0), 3);
    assert_eq!(again.get(one), book.get(one));

    // a deleted clan does not come back from the save of a member who was away
    s.ask(&mut book, &mut [&mut a], "DeleteClanRequest", json!({}));
    assert!(book.get(one).is_none() && a.d["pilot"]["clanId"] == 0);
    assert_eq!(book.relation(two, one, 1_000_001.0), 0);
    book.bind(&mut b, 1_000_002.0, &|_| {});
    assert!(book.get(one).is_none() && b.d["pilot"]["clanId"] == 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn hall_of_fame_lists_put_everyone_in_order() {
    let list = |name: &str, points: i64| {
        let row = json!({"userName": name, "points": points, "rank": 1});
        let f = json!({"type": 1, "dataList": [row], "myList": [row], "currentPage": 1, "totalPage": 1});
        ("HallOfFamePages".to_string(), f)
    };
    let mut all: Vec<_> = (0..60).map(|i| list(&format!("P{i:02}"), i)).collect();
    all.push(list("alone", 59));
    let (_, f) = hof_shared(all.clone(), 5, 1).unwrap();
    let names: Vec<&str> = f["dataList"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["userName"].as_str())
        .collect();
    assert_eq!(
        (names.len(), names[0], names[1], names[2]),
        (50, "alone", "P59", "P58")
    );
    assert_eq!(
        (f["totalPage"].as_i64(), f["myList"][0]["rank"].as_i64()),
        (Some(2), Some(56))
    );
    let (_, f) = hof_shared(all, 5, 9).unwrap();
    assert_eq!(
        (
            f["currentPage"].as_i64(),
            f["dataList"].as_array().unwrap().len()
        ),
        (Some(2), 11)
    );
}
