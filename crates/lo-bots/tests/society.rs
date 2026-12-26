//! The bots' social life against OpenOrbit's (`tests/data/society.json`, written by `tools/bots_diff/gen_society.py`): packs on the server's real
//! groups, with a player who invites bots, gives orders, changes maps, kicks and leaves, with the same seeds.

mod common;

use common::{World, check, num};
use lo_bots::crowd::{AtClans, Crowd, Society};
use lo_bots::society::{Ask, News, Order, Person, Squad, Task};
use lo_bots::talk::chat::{Heard, Place, Said};
use lo_bots::talk::dialog::Voice;
use lo_bots::talk::moderation::{ROLE, TAG, notice};
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::auction::{Auction, Lot};
use lo_game::bank::Bank;
use lo_game::bundles::Templates;
use lo_game::cbs::{self, Cbs, Impact, Yard};
use lo_game::cbs_assets::{ASSET_BASE, CbsAssets};
use lo_game::clan::{self, Book, Notice};
use lo_game::contacts::{self, Step};
use lo_game::group::{Cx, Groups, Icons, Mate, Out, Wingman};
use lo_game::items::ItemData;
use lo_game::mail::{Letter, USER};
use lo_game::map_links::MapLinks;
use lo_game::shop::Shop;
use lo_save::Profile;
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
    /// The player's contacts, and what their requests mean to the bots.
    contacts: Value,
    asked: Vec<(i64, Step, String)>,
    clans: Office,
    /// The letters between the player and the bots.
    sent: Vec<Letter>,
    got: Vec<Value>,
    now: f64,
}

/// The clans' records, with the player's save.
struct Office {
    book: Book,
    save: Profile,
    shop: Shop,
    settings: Settings,
    cbs: CbsAssets,
    told: Vec<(String, Notice)>,
    /// The asteroids everybody shares.
    stations: Option<cbs::Shared>,
    asteroids: Arc<Cbs>,
    bank: Bank,
    view: cbs::View,
    /// The bots as the last request saw them.
    bots: Arc<Vec<clan::Person>>,
}

impl Server {
    fn at_clans<R>(&mut self, f: impl FnOnce(&mut Book, &clan::Cx, &mut Profile) -> R) -> R {
        self.at_yard(|book, cx, p, _| f(book, cx, p))
    }

    fn at_yard<R>(
        &mut self,
        f: impl FnOnce(&mut Book, &clan::Cx, &mut Profile, Option<Yard>) -> R,
    ) -> R {
        let o = &mut self.clans;
        let yard = o.stations.as_mut().map(|shared| Yard {
            cbs: &o.asteroids,
            bank: &o.bank,
            shared,
        });
        let cx = clan::Cx {
            shop: &o.shop,
            items: &self.items,
            links: &self.links,
            settings: &o.settings,
            cbs: &o.cbs,
            lang: "en",
            multiplayer: true,
            built: Default::default(),
            people: clan::People {
                players: vec![clan::person(&o.save)],
                bots: o.bots.clone(),
            },
            now: self.now,
            log: &|_| {},
        };
        f(&mut o.book, &cx, &mut o.save, yard)
    }

    /// The player's session at the asteroids.
    fn at_stations(&mut self, map: Option<i64>, f: impl FnOnce(&mut cbs::Cx)) {
        let o = &mut self.clans;
        let mut cx = cbs::Cx {
            cbs: &o.asteroids,
            book: &mut o.book,
            shared: o.stations.as_mut(),
            host: true,
            p: &mut o.save,
            view: &mut o.view,
            here: map.map(|map| cbs::Here {
                map,
                ..Default::default()
            }),
            shop: &o.shop,
            items: &self.items,
            links: &self.links,
            bank: &o.bank,
            people: &[],
            now: self.now,
            attack_interval: 1.0,
            rng: &mut Random::default(),
            log: &|_| {},
            posts: Vec::new(),
        };
        cx.prepare();
        f(&mut cx);
        let paid = std::mem::take(&mut cx.posts);
        for post in paid {
            if let cbs::Post::Pay {
                to,
                uridium,
                credits,
                ..
            } = post
            {
                assert_eq!(to, "captain");
                for (k, n) in [("uridium", uridium), ("credits", credits)] {
                    o.save.d["pilot"][k] = json!(o.save.d["pilot"][k].as_i64().unwrap() + n);
                }
            }
        }
    }

    /// The shared asteroids as they are written.
    fn yard(&self) -> Value {
        let Some(h) = &self.clans.stations else {
            return Value::Null;
        };
        let kept = ["asteroids", "pending", "shared_seq", "bot_clans"];
        let all = kept.map(|k| (k.to_string(), h.record(k).clone()));
        let all = all.into_iter().filter(|(_, v)| !v.is_null());
        let mut out = Value::Object(all.collect());
        // the empty deflector of a free asteroid is written sooner than OpenOrbit's
        let all = out["asteroids"].as_object_mut().into_iter().flatten();
        for (_, a) in all.filter(|(_, a)| a["state"] == "vacant") {
            a.as_object_mut().unwrap().shift_remove("deflector");
        }
        out
    }

    /// The player at a bots' station: its deflector goes down, its modules are hit once or until they fall.
    fn shot_act(&mut self, what: &str, x: i64) -> Option<Value> {
        let yard = self.yard();
        let all = yard["asteroids"].as_object().unwrap().iter();
        let built = all.filter(|(_, a)| a["state"] == "built");
        let built: Vec<i64> = built.map(|(id, _)| id.parse().unwrap()).collect();
        if built.is_empty() || what == "look_at" {
            let pilot = &self.clans.save.d["pilot"];
            return Some(json!([self.now, pilot["uridium"], pilot["credits"]]));
        }
        let aid = built[x as usize % built.len()];
        if what == "down" {
            self.at_yard(|_, _, _, yard| {
                yard.unwrap().edit(aid, |a| {
                    a["deflector"]["on"] = json!(false);
                    a["deflector"]["sec"] = json!(0.0);
                });
            });
            return None;
        }
        let dmg = (40000 + 5000 * x) * if what == "siege" { 20 } else { 1 };
        for n in 0..if what == "siege" { 6 } else { 1 } {
            let slot = if x % 5 != 0 { (x + n) % cbs::SLOTS } else { 0 };
            if slot != cbs::DEFLECTOR {
                let uid = ASSET_BASE + aid * 100 + slot;
                let map = Some(self.clans.asteroids.map_of(aid));
                self.at_stations(map, |c| {
                    c.asset_damage(uid, dmg, 1, Impact::Both, 77);
                });
            }
        }
        None
    }

    /// The player at the auction, bidding or only looking -> what the window shows.
    fn auction_act(&mut self, auction: &Auction, what: &str, x: i64) -> Value {
        let o = &mut self.clans;
        let (shop, items, settings, p) = (&o.shop, &self.items, &o.settings, &mut o.save);
        let mut gain = |p: &mut Profile, _: &str, n: i64| {
            p.d["pilot"]["credits"] = json!(p.d["pilot"]["credits"].as_i64().unwrap() + n);
        };
        auction.settle(
            shop,
            items,
            settings,
            p,
            self.now,
            &mut |_, _, _| Vec::new(),
            &mut gain,
            &mut |_| Vec::new(),
            &mut |_, _, _, _, _| Vec::new(),
            "",
            &|_| {},
        );
        if what == "lot" {
            let lots = auction.lots();
            let other = |l: &&Lot| !l.0.starts_with("ship_") && !l.0.starts_with("drone_");
            let lots: Vec<&Lot> = lots.iter().filter(other).collect();
            let lot = lots[x as usize % lots.len()];
            let price = auction.next_bid(settings, p, lot, self.now) + 7 * x;
            let f = json!({"type": lot.2, "lootId": lot.0, "price": price});
            auction.bid(shop, items, settings, p, &f, self.now, &|_| {});
        }
        let list = auction.list_cmd(shop, items, settings, p, self.now);
        let of = |k: &str| list[0].1[k].as_array().unwrap();
        let pick = |x: &Value, keys: &[&str]| -> Vec<Value> {
            keys.iter().map(|k| x[*k].clone()).collect()
        };
        let (all, history) = (of("auctionList"), of("historyList"));
        let seen = [
            "id",
            "type",
            "highestBid",
            "highestBidderId",
            "highestBidderName",
            "myBid",
        ];
        let lots = all
            .iter()
            .filter(|l| l["highestBid"] != 0)
            .map(|l| pick(l, &seen));
        let last = ["winnerId", "currendBid", "lootId", "auctionStartTime"];
        let last = history.iter().take(10).map(|h| pick(h, &last));
        json!([
            self.now,
            p.d["pilot"]["credits"],
            all.len(),
            of("myBidList").len(),
            lots.collect::<Vec<_>>(),
            history.len(),
            last.collect::<Vec<_>>()
        ])
    }

    /// The player in the clan window.
    fn clan_act(&mut self, what: &str, x: i64) {
        self.at_clans(|book, cx, p| book.bind(p, cx.now, cx.log));
        let all: Vec<i64> = self
            .clans
            .book
            .all()
            .iter()
            .map(|k| k["id"].as_i64().unwrap())
            .collect();
        let other = all.get(x as usize % all.len().max(1)).copied();
        let mine = self.clans.book.of(&self.clans.save).cloned();
        let ids = |f: &str| -> Vec<Value> {
            let all = mine
                .as_ref()
                .and_then(|k| k[f].as_array())
                .into_iter()
                .flatten();
            all.map(|a| a["id"].clone()).collect()
        };
        let requests: Vec<(&str, Value)> = match what {
            "found" => vec![(
                "FoundClanRequest",
                json!({"clanTag": format!("P{x}"), "clanName": format!("Players {x}"), "clanDescription": "pvp"}),
            )],
            "apply" => other
                .map(|c| ("ApplyClanRequest", json!({"clanId": c, "message": "hello"})))
                .into_iter()
                .collect(),
            "accept" => ids("applications")
                .into_iter()
                .map(|a| ("ApplyAcceptRequest", json!({"applyId": a})))
                .collect(),
            "decline" => ids("applications")
                .into_iter()
                .map(|a| ("ApplyDeclineRequest", json!({"applyId": a})))
                .collect(),
            "offer" if mine.is_some() => vec![(
                "ClanNewDiplomacyRequest",
                json!({"diploClanID": other, "diploForm": x % 4, "desc": "please"}),
            )],
            "treaties" => {
                let status = if x % 3 != 0 { "allow" } else { "deny" };
                ids("diplomacy_requests")
                    .into_iter()
                    .map(|a| {
                        (
                            "ClanEditDiploOfferRequest",
                            json!({"diploId": a, "status": status}),
                        )
                    })
                    .collect()
            }
            "leave_clan" if x < 12 => mine
                .iter()
                .map(|k| {
                    let ends = k["leader"] == "captain";
                    (
                        if ends {
                            "DeleteClanRequest"
                        } else {
                            "LeaveClanRequest"
                        },
                        json!({}),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        for (name, f) in requests {
            let out = self.at_clans(|book, cx, p| book.handle(cx, p, name, &f));
            self.clans
                .told
                .extend(out.into_iter().flat_map(|o| o.notices));
        }
    }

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

    fn ask(&mut self, uid: i64, ask: Ask, wings: &[Wingman]) -> bool {
        let (name, f) = ask.request();
        let mut s = self.0.lock().unwrap();
        let mut done = true;
        s.with(wings, uid, |g, cx| {
            let out = g.handle(cx, uid, name, &f);
            let own = out.get(&uid).into_iter().flatten();
            done = own.into_iter().all(|m| m.0 != "InvitationErrorCommand");
            out
        });
        done
    }

    fn players(&self) -> Vec<Person> {
        let uid = self.0.lock().unwrap().player.uid;
        self.person(uid).into_iter().collect()
    }

    fn ship_of(&self, name: &str) -> Option<String> {
        let p = &self.0.lock().unwrap().player;
        (p.name.to_lowercase() == name.to_lowercase()).then(|| p.ship.clone())
    }

    fn letters(&mut self) -> Vec<Letter> {
        std::mem::take(&mut self.0.lock().unwrap().sent)
    }

    fn mail(&mut self, letter: Letter) {
        let mut s = self.0.lock().unwrap();
        let mine = letter.to.iter().any(|n| n.to_lowercase() == "captain");
        if mine && letter.kind == USER {
            let row = json!([letter.sender, letter.subject, letter.body]);
            s.got.push(row);
        }
    }

    fn news(&mut self) -> Vec<(i64, News)> {
        std::mem::take(&mut self.0.lock().unwrap().news)
    }

    fn contact(&mut self, to: &str, step: Step, from: &str) {
        let mut s = self.0.lock().unwrap();
        assert_eq!(to, s.player.name);
        contacts::told(&mut s.contacts, step, from);
    }

    fn contact_news(&mut self) -> Vec<(i64, Step, String)> {
        std::mem::take(&mut self.0.lock().unwrap().asked)
    }

    fn person_named(&self, name: &str) -> Option<Person> {
        let uid = {
            let p = &self.0.lock().unwrap().player;
            (p.name.to_lowercase() == name.to_lowercase()).then_some(p.uid)
        };
        self.person(uid?)
    }

    fn died(&mut self, uid: i64, now: f64) {
        self.0.lock().unwrap().groups.note_death(uid, now);
    }

    fn recent_deaths(&self, uid: i64, sec: f64, now: f64) -> usize {
        self.0.lock().unwrap().groups.recent_deaths(uid, sec, now)
    }

    fn person(&self, uid: i64) -> Option<Person> {
        let s = self.0.lock().unwrap();
        let p = &s.player;
        (p.uid == uid).then(|| Person {
            uid,
            name: p.name.clone(),
            level: p.level,
            company: p.company,
            clan: s.clans.save.d["pilot"]["clanId"].as_i64().unwrap_or(0),
            map: p.map,
            online: p.online,
        })
    }

    fn relation(&self, clan: i64, other: i64) -> i64 {
        let s = self.0.lock().unwrap();
        s.clans.book.relation(clan, other, s.now)
    }

    fn vacant(&self, asteroid: i64) -> bool {
        let s = self.0.lock().unwrap();
        s.clans.stations.as_ref().is_none_or(|h| h.vacant(asteroid))
    }

    fn clans(&mut self, bots: &Arc<Vec<clan::Person>>, f: &mut AtClans) {
        let mut s = self.0.lock().unwrap();
        s.clans.bots = bots.clone();
        s.at_yard(|book, cx, _, yard| f(book, cx, yard));
    }

    fn clans_told(&mut self, notices: Vec<(String, Notice)>) {
        let mut s = self.0.lock().unwrap();
        for (who, n) in notices {
            assert_eq!(who, "captain");
            s.at_clans(|book, cx, p| book.notice(cx, p, &n));
        }
    }

    fn clan_news(&mut self) -> Vec<(String, Notice)> {
        std::mem::take(&mut self.0.lock().unwrap().clans.told)
    }
}

/// The names in each list.
fn lists(c: &Value) -> Value {
    let all = ["friend", "incoming", "outgoing", "declined", "blocked"];
    let all = all.map(|k| (k.to_string(), json!(contacts::names(c, k))));
    Value::Object(all.into_iter().collect())
}

/// Without the window's settings, which OpenOrbit writes when it reads.
fn record(k: &Value) -> Value {
    let mut out = k.clone();
    out["contacts"] = lists(&k["contacts"]);
    out
}

fn digest(crowd: &mut Crowd, i: usize, full: bool) -> Value {
    let uid = crowd.bots[i].uid();
    let group = crowd.society.squad(uid);
    let group = group.map(|s| [vec![s.leader], s.members].concat());
    let b = &mut crowd.bots[i];
    if full {
        let mut out = record(b.save());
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
        lists(&b.k["contacts"]),
        b.k["clan"],
    ])
}

fn kinds(e: &Value) -> Vec<&Value> {
    let all = e["_events"].as_array().unwrap().iter();
    all.map(|e| &e["type"]).collect()
}

fn compare(crowd: &mut Crowd, row: &Value, at: &str) {
    for (i, expected) in row[1].as_array().unwrap().iter().enumerate() {
        let own = digest(crowd, i, expected.is_object());
        if expected.is_object()
            && (own["_random"] != expected["_random"] || kinds(&own) != kinds(expected))
        {
            for (who, e) in [("rust", &own), ("python", expected)] {
                eprintln!("{who}: {} {} {}", e["_goal"], e["_group"], e["_events"]);
            }
        }
        check(&own, expected, &format!("{at}, bot {i}"));
    }
}

fn asteroids(data: &GameData) -> Cbs {
    let read = |f: &str| -> Value {
        let text = std::fs::read_to_string(World::layout().data.join("defaults").join(f));
        serde_json::from_str(&text.expect(f)).expect(f)
    };
    let links = MapLinks::load(data).unwrap();
    let templates = Templates::new(json!({}), read("maps.json"), json!({}), &links);
    let assets = CbsAssets::load(data).unwrap();
    let settings = Arc::new(Settings::unbound());
    Cbs::load(data, &assets, &templates, &links, settings).unwrap()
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

/// A line of a bot as the generator writes it.
fn said(crowd: &Crowd, line: &Said, now: f64) -> Value {
    let to = match &line.to {
        Place::Room(path) => path.clone(),
        Place::Whisper(name) => format!("@{name}"),
    };
    let (b, chief) = (&crowd.bots[line.bot], crowd.is_moderator(line.bot));
    let role = if chief { ROLE } else { "chatter" };
    let tag = if chief { TAG } else { b.clan_tag() };
    json!([now, to, line.text, b.name(), role, tag])
}

/// The player writes -> what the chat server does with it.
fn write(crowd: &mut Crowd, server: &Shared, x: &Value, now: f64) -> Option<Value> {
    let part = |i: usize| x[i].as_str().unwrap();
    let (kind, bot, text) = (part(0), part(1).to_lowercase(), part(2));
    let mut s = server.0.lock().unwrap();
    let pilot = s.clans.save.d["pilot"].clone();
    if kind == "mail" {
        let (subject, body) = text.split_once('|').unwrap();
        let sender_id = s.player.uid;
        s.sent.push(Letter {
            kind: USER,
            subject: subject.to_string(),
            body: body.to_string(),
            sender: "Captain".to_string(),
            sender_id,
            extra: Default::default(),
            to: vec![bot],
        });
        return None;
    }
    let clan = pilot["clanId"].as_i64().unwrap_or(0);
    let path = match kind {
        "global" | "admin" => "/room/global/local/".to_string(),
        "faction" => format!("/room/faction/{}/", s.player.company),
        "clan" if clan != 0 => format!("/room/clan/{clan}/"),
        "group" => format!("/room/group/group_{}/", s.groups.squad(s.player.uid)?.0),
        "whisper" => String::new(),
        _ => return None,
    };
    let who = Voice {
        uid: s.player.uid,
        name: s.player.name.clone(),
        company: s.player.company,
        clan_tag: pilot["clanTag"].as_str().unwrap_or_default().to_string(),
        admin: kind == "admin",
    };
    let text = text.to_string();
    if kind == "whisper" {
        let there = crowd.bots.iter();
        let there = there
            .filter(|b| b.online)
            .any(|b| b.name().to_lowercase() == bot);
        if there {
            let at = Place::Whisper(bot);
            crowd.hear(Heard { at, text, who });
        }
        return Some(json!([now, "heard", there]));
    }
    let until = crowd.mutes(now).get("captain").copied();
    if let Some(until) = until.filter(|_| matches!(kind, "global" | "admin" | "faction")) {
        return Some(json!([now, "muted", notice(Some("fr"), until - now)]));
    }
    let at = Place::Room(path);
    crowd.hear(Heard { at, text, who });
    None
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
        let asteroids = Arc::new(asteroids(&data));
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
            contacts: Value::Null,
            asked: Vec::new(),
            clans: {
                let pilot = json!({"userId": me, "userName": p[1], "factionId": p[3], "clanId": 0, "clanTag": "", "level": p[2],
                                   "credits": 5_000_000, "uridium": 0, "ep": 0, "honourPoints": 0, "dailyRank": 1});
                let save = json!({"pilot": pilot, "position": {"mapId": p[4]}, "ships": {}, "drones": [], "items": {}, "ores": []});
                let mut book = Book::seeded(Random::from_str_seed("book"));
                book.restore(pack["clans"].as_array().unwrap().clone());
                Office {
                    book,
                    save: Profile::from_value("player.json", save),
                    shop: Shop::load(&data).unwrap(),
                    settings: Settings::unbound(),
                    cbs: CbsAssets::load(&data).unwrap(),
                    told: Vec::new(),
                    stations: None,
                    asteroids: asteroids.clone(),
                    bank: Bank::load(&data, Arc::new(Settings::unbound())).unwrap(),
                    view: Default::default(),
                    bots: Default::default(),
                }
            },
            sent: Vec::new(),
            got: Vec::new(),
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
        let auction = Arc::new(Auction::load(&data).unwrap());
        crowd.open_auction(auction.clone());
        if !pack["yard"].is_null() {
            crowd.open_stations(asteroids);
            let mut s = server.0.lock().unwrap();
            let o = &mut s.clans;
            o.asteroids.absorb(&mut o.save);
            let mut shared = cbs::Shared::take(&mut o.save);
            shared.let_bots(true);
            o.stations = Some(shared);
        }
        let talks = !pack["said"].is_null();
        let mut lines = pack["said"].as_array().into_iter().flatten();
        if talks {
            crowd.open_chat();
        }
        let mut auctions = pack["auctions"].as_array().unwrap().iter();
        crowd.logos = (1..41).map(|i| format!("clan_{i:03}")).collect();
        let mut rows = pack["rows"].as_array().unwrap().iter().peekable();
        compare(&mut crowd, rows.next().unwrap(), &format!("{name}, start"));
        for (n, dt) in pack["steps"].as_array().unwrap().iter().enumerate() {
            now += num(dt);
            server.0.lock().unwrap().now = now;
            let script = pack["script"].as_array().unwrap().iter();
            for row in script.filter(|s| s[0] == n) {
                if row[1] == "say" {
                    if let Some(own) = write(&mut crowd, &server, &row[2], now) {
                        let at = format!("{name}, tick {n}, the chat server");
                        check(&own, lines.next().unwrap(), &at);
                    }
                    continue;
                }
                let mut x = row[2].as_i64().unwrap();
                if row[1] == "invite" {
                    x = crowd.bots.get(x as usize).map_or(x, |b| b.uid());
                }
                let wings: Vec<Wingman> = crowd.bots.iter_mut().map(|b| b.wingman()).collect();
                let squad = crowd.society.squad(me);
                let ask = |name: &str, f: Value| {
                    let mut s = server.0.lock().unwrap();
                    s.with(&wings, me, |g, cx| g.handle(cx, me, name, &f));
                };
                match row[1].as_str().unwrap() {
                    "cry" => crowd.call_for_help(x as usize),
                    "invite" => ask("GroupInvitationRequest", json!({"candidateId": x})),
                    "leave" => ask("LeaveGroupRequest", json!({})),
                    "kick" => {
                        let member = squad.and_then(|s| s.members.get(x as usize).copied());
                        if let Some(member) = member {
                            ask("KickMemberRequest", json!({"memberId": member}));
                        }
                    }
                    what @ ("friend" | "answer" | "remove" | "block") => {
                        let mut s = server.0.lock().unwrap();
                        let of = |list: &str| {
                            let all = contacts::names(&s.contacts, list).into_iter();
                            all.take(x as usize + 1).collect::<Vec<String>>()
                        };
                        let (kind, names) = match what {
                            "friend" => {
                                let bot = crowd.bots.iter().find(|b| b.uid() == x);
                                let bot = bot.filter(|b| b.registered());
                                let name = bot.map(|b| b.name().to_string());
                                (contacts::CREATE, name.into_iter().collect())
                            }
                            "answer" => (x % 2 + 1, of("incoming")),
                            "remove" => (contacts::REMOVE_FRIEND, of("friend")),
                            _ => (contacts::BLOCK, of("outgoing")),
                        };
                        for name in names {
                            let bot = crowd.bots.iter().find(|b| b.name() == name);
                            let there = bot.is_some_and(|b| b.registered());
                            let own = s.player.name.clone();
                            let done = contacts::act(&mut s.contacts, &own, kind, &name, there);
                            if let Some((step, b)) = done.step.zip(bot) {
                                s.asked.push((b.uid(), step, own));
                            }
                        }
                    }
                    what @ ("found" | "apply" | "accept" | "decline" | "offer" | "treaties"
                    | "leave_clan") => {
                        // earlier than the round: it looks again
                        let bots = crowd.clan_people(now - 3.0);
                        let mut s = server.0.lock().unwrap();
                        s.clans.bots = bots;
                        s.clan_act(what, x);
                    }
                    what @ ("hit" | "down" | "siege" | "look_at") => {
                        if let Some(own) = server.0.lock().unwrap().shot_act(what, x) {
                            let at = format!("{name}, tick {n}, the player's money");
                            check(&own, auctions.next().unwrap(), &at);
                        }
                    }
                    what @ ("lot" | "look") => {
                        let own = server.0.lock().unwrap().auction_act(&auction, what, x);
                        check(
                            &own,
                            auctions.next().unwrap(),
                            &format!("{name}, tick {n}, the auction"),
                        );
                    }
                    "help" => {
                        let other = crowd.bots[x as usize].name().to_string();
                        let kind = if x % 3 != 0 { "helped_me" } else { "killed_me" };
                        for b in crowd.bots.iter_mut().skip(x as usize).take(6) {
                            b.memory.event("Captain", kind, now, 1.0);
                            let kind = if x % 2 != 0 { "helped_me" } else { "killed_me" };
                            b.memory.event(&other, kind, now, 3.0);
                        }
                    }
                    "map" => {
                        let mut s = server.0.lock().unwrap();
                        s.player.map = x;
                        s.clans.save.d["position"]["mapId"] = json!(x);
                    }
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
            if !pack["yard"].is_null() {
                server.0.lock().unwrap().at_stations(None, |c| {
                    c.tick();
                });
            }
            crowd.hear_news(now);
            crowd.tick(now);
            for line in crowd.take_said().iter().filter(|_| talks) {
                let own = said(&crowd, line, now);
                let at = format!("{name}, tick {n}, a bot's line");
                let expected = lines.next().unwrap_or(&Value::Null);
                assert_eq!(&own, expected, "{at}");
            }
            if rows.peek().is_some_and(|r| num(&r[0]) <= now) {
                let row = rows.next().unwrap();
                if let Some(clans) = row.get(2) {
                    let own = json!(server.0.lock().unwrap().clans.book.all());
                    check(&own, clans, &format!("{name}, tick {n}, the clans"));
                }
                if let Some(yard) = row.get(3) {
                    let own = server.0.lock().unwrap().yard();
                    check(&own, yard, &format!("{name}, tick {n}, the asteroids"));
                }
                compare(&mut crowd, row, &format!("{name}, tick {n}"));
            }
        }
        let own = lists(&server.0.lock().unwrap().contacts);
        check(
            &own,
            &pack["contacts"],
            &format!("{name}, the player's contacts"),
        );
        {
            let s = server.0.lock().unwrap();
            let clans = json!(s.clans.book.all());
            check(&clans, &pack["last"], &format!("{name}, the clans"));
            check(&s.yard(), &pack["yard"], &format!("{name}, the asteroids"));
            assert!(lines.next().is_none(), "{name}: more lines");
            let letters = if talks {
                &pack["letters"]
            } else {
                &Value::Null
            };
            if talks {
                check(&json!(s.got), letters, &format!("{name}, the letters"));
            }
            for k in ["credits", "clanId", "clanTag"] {
                let own = &s.clans.save.d["pilot"][k];
                check(own, &pack["pilot"][k], &format!("{name}, the player's {k}"));
            }
        }
        for (i, end) in pack["end"].as_array().unwrap().iter().enumerate() {
            check(
                &record(crowd.bots[i].save()),
                end,
                &format!("{name}, record {i}"),
            );
        }
    }
}
