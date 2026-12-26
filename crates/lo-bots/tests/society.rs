//! The bots' social life against OpenOrbit's (`tests/data/society.json`, written by `tools/bots_diff/gen_society.py`): packs on the server's real
//! groups, with a player who invites bots, gives orders, changes maps, kicks and leaves, with the same seeds.

mod common;

use common::{World, check, num};
use lo_bots::crowd::{Crowd, Society};
use lo_bots::society::{Ask, News, Order, Person, Squad, Task};
use lo_core::pyrandom::Random;
use lo_data::GameData;
use lo_game::group::{Cx, Groups, Icons, Mate, Out, Wingman};
use lo_game::items::ItemData;
use lo_game::map_links::MapLinks;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// The groups of a server with one player.
struct Server {
    groups: Groups,
    icons: Icons,
    items: ItemData,
    links: MapLinks,
    player: Wingman,
    news: Vec<(i64, News)>,
    now: f64,
}

impl Server {
    fn deliver(&mut self, out: Out, own: i64) {
        for (uid, msgs) in out {
            for (name, f) in msgs.iter().filter(|_| uid != own) {
                match News::of(uid, name, f) {
                    Some(news) if uid != self.player.uid => self.news.push((uid, news)),
                    _ => {}
                }
            }
        }
    }

    fn with(&mut self, wings: &[Wingman], own: i64, f: impl FnOnce(&mut Groups, &Cx) -> Out) {
        let all = wings.iter().chain([&self.player]);
        let mates: Vec<Mate> = all.map(|w| Mate::bot(&self.icons, w)).collect();
        let cx = Cx {
            items: &self.items,
            links: &self.links,
            mates: &mates,
            now: self.now,
        };
        let out = f(&mut self.groups, &cx);
        self.deliver(out, own);
    }
}

#[derive(Clone)]
struct Shared(Arc<Mutex<Server>>);

impl Society for Shared {
    fn open(&self) -> bool {
        true
    }

    fn squad(&self, uid: i64) -> Option<Squad> {
        let (id, leader, members) = self.0.lock().unwrap().groups.squad(uid)?;
        Some(Squad {
            id,
            leader,
            members,
        })
    }

    fn ask(&mut self, uid: i64, ask: Ask, wings: &[Wingman]) {
        let (name, f) = ask.request();
        let mut s = self.0.lock().unwrap();
        s.with(wings, uid, |g, cx| g.handle(cx, uid, name, &f));
    }

    fn news(&mut self) -> Vec<(i64, News)> {
        std::mem::take(&mut self.0.lock().unwrap().news)
    }

    fn died(&mut self, uid: i64, now: f64) {
        self.0.lock().unwrap().groups.note_death(uid, now);
    }

    fn recent_deaths(&self, uid: i64, sec: f64, now: f64) -> usize {
        self.0.lock().unwrap().groups.recent_deaths(uid, sec, now)
    }

    fn person(&self, uid: i64) -> Option<Person> {
        let p = &self.0.lock().unwrap().player;
        (p.uid == uid).then(|| Person {
            uid,
            name: p.name.clone(),
            level: p.level,
            company: p.company,
            clan: p.clan,
            map: p.map,
            online: p.online,
        })
    }

    fn relation(&self, _clan: i64, _other: i64) -> i64 {
        0
    }
}

fn digest(crowd: &mut Crowd, i: usize, full: bool) -> Value {
    let uid = crowd.bots[i].uid();
    let group = crowd.society.squad(uid);
    let group = group.map(|s| [vec![s.leader], s.members].concat());
    let b = &mut crowd.bots[i];
    if full {
        let mut out = b.save().clone();
        out["_events"] = json!(b.events[b.events.len().saturating_sub(6)..]);
        out["_random"] = json!(b.r.clone().random());
        out["_goal"] = json!(b.goal.map(|g| g.name()));
        out["_group"] = json!(group);
        return out;
    }
    json!([
        i64::from(b.online),
        b.map(),
        b.level(),
        b.k["ep"],
        b.credits(),
        b.uridium(),
        b.goal.map(|g| g.name()),
        b.en_route.len(),
        b.gear()["ship"],
        group,
    ])
}

fn compare(crowd: &mut Crowd, row: &Value, at: &str) {
    for (i, expected) in row[1].as_array().unwrap().iter().enumerate() {
        let own = digest(crowd, i, expected.is_object());
        if expected.is_object() && own["_random"] != expected["_random"] {
            for (who, e) in [("rust", &own), ("python", expected)] {
                eprintln!("{who}: {} {} {}", e["_goal"], e["_group"], e["_events"]);
            }
        }
        check(&own, expected, &format!("{at}, bot {i}"));
    }
}

fn order(v: &Value) -> Order {
    let aliens = v["aliens"].as_array().unwrap().iter();
    Order {
        task: match v["type"].as_str() {
            Some("farm") => Task::Farm,
            Some("free") => Task::Free,
            _ => Task::Follow,
        },
        map: v["map"].as_i64(),
        aliens: aliens.map(|a| a.as_str().unwrap().to_string()).collect(),
        by: Some("Captain".to_string()),
        ..Order::default()
    }
}

#[test]
fn bots_group_like_openorbits() {
    // SAFETY: the only test of this binary, before anything reads the time zone.
    unsafe { std::env::set_var("TZ", "Europe/Paris") };
    let file = std::env::var("BOTS_SOCIETY")
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok());
    let file = file.unwrap_or_else(|| include_str!("data/society.json").to_string());
    let expected: Value = serde_json::from_str(&file).unwrap();
    for pack in expected.as_array().unwrap() {
        let world = World::load();
        let name = pack["name"].as_str().unwrap();
        let mut now = num(&pack["start"]);
        let data = GameData::new(World::layout().data, None);
        let p = &pack["player"];
        let whole = |i: usize| p[i].as_i64().unwrap();
        let me = whole(0);
        let server = Shared(Arc::new(Mutex::new(Server {
            groups: Groups::default(),
            icons: Icons::load(&data).unwrap(),
            items: ItemData::load(&data).unwrap(),
            links: MapLinks::load(&data).unwrap(),
            player: Wingman {
                uid: me,
                name: p[1].as_str().unwrap().to_string(),
                online: true,
                level: whole(2),
                company: whole(3),
                clan: 0,
                tag: String::new(),
                ship: "ship_goliath".to_string(),
                health: [0; 4],
                map: whole(4),
                at: (1000, 1000),
            },
            news: Vec::new(),
            now,
        })));
        let mut crowd = Crowd::load(
            world.catalog.clone(),
            &pack["package"],
            &pack["saved"],
            Box::new(server.clone()),
            Random::from_str_seed("crowd"),
            now,
        );
        let mut rows = pack["rows"].as_array().unwrap().iter().peekable();
        compare(&mut crowd, rows.next().unwrap(), &format!("{name}, start"));
        for (n, dt) in pack["steps"].as_array().unwrap().iter().enumerate() {
            now += num(dt);
            server.0.lock().unwrap().now = now;
            let script = pack["script"].as_array().unwrap().iter();
            for row in script.filter(|s| s[0] == n) {
                let x = row[2].as_i64().unwrap();
                let wings: Vec<Wingman> = crowd.bots.iter_mut().map(|b| b.wingman()).collect();
                let squad = crowd.society.squad(me);
                let ask = |name: &str, f: Value| {
                    let mut s = server.0.lock().unwrap();
                    s.with(&wings, me, |g, cx| g.handle(cx, me, name, &f));
                };
                match row[1].as_str().unwrap() {
                    "invite" => ask("GroupInvitationRequest", json!({"candidateId": x})),
                    "leave" => ask("LeaveGroupRequest", json!({})),
                    "kick" => {
                        let member = squad.and_then(|s| s.members.get(x as usize).copied());
                        if let Some(member) = member {
                            ask("KickMemberRequest", json!({"memberId": member}));
                        }
                    }
                    "map" => server.0.lock().unwrap().player.map = x,
                    _ => {
                        if let Some(squad) = squad {
                            crowd.set_time(now);
                            crowd.give_order(&squad, order(&pack["orders"][x as usize]), now);
                        }
                    }
                }
            }
            let wings: Vec<Wingman> = crowd.bots.iter_mut().map(|b| b.wingman()).collect();
            server
                .0
                .lock()
                .unwrap()
                .with(&wings, 0, |g, cx| g.update(cx));
            crowd.hear_news(now);
            crowd.tick(now);
            if rows.peek().is_some_and(|r| num(&r[0]) <= now) {
                let row = rows.next().unwrap();
                compare(&mut crowd, row, &format!("{name}, tick {n}"));
            }
        }
        for (i, end) in pack["end"].as_array().unwrap().iter().enumerate() {
            check(crowd.bots[i].save(), end, &format!("{name}, record {i}"));
        }
    }
}
