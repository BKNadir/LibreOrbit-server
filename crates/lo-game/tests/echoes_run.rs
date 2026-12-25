//! Deep Space Echoes against OpenOrbit's `echoes.py` and `pve_common.Run` (`tests/data/echoes_run.json`, written by
//! `tools/mode_diff/gen_echoes_fixture.py`): the fifty levels with the same seed, some lost first, and the requests, refused or not.

mod common;

use common::differs;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::bundles::Msg;
use lo_game::echoes::{HALL_ARRIVAL, Level};
use lo_game::expedition::Expedition;
use lo_game::gates::Gates;
use lo_game::items::ItemData;
use lo_game::map_links::MapLinks;
use lo_game::mode_passes::ModePasses;
use lo_game::mode_run::{Act, Ctx, Foe, Phase, Run, Stage, View};
use lo_game::shop::Shop;
use lo_game::world::WorldData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// The month's last day is the computer's own.
fn clean((name, mut f): Msg) -> Value {
    if f.get("eventEndTime").is_some() {
        f["eventEndTime"] = json!("");
    }
    json!([name, f])
}

fn cleaned(msgs: Vec<Msg>) -> Value {
    msgs.into_iter().map(clean).collect()
}

fn profile(fx: &Value, before: &Value, level: i64) -> Profile {
    let mut d = json!({"pilot": {"factionId": 2, "userName": "Tester", "level": level, "userId": 77}, "position": {"mapId": 1},
                       "ships": fx["ships"]});
    for (k, v) in before.as_object().unwrap() {
        d[k] = v.clone();
    }
    let mut p = Profile::from_value("x.json", d);
    p.d["ship"] = fx["ship"].clone();
    p
}

fn kept(p: &Profile) -> Value {
    json!({"pve": p.d["pve"], "other_items": p.d["other_items"], "active_ship": p.d["active_ship"]})
}

fn feats(p: &Profile) -> Vec<Value> {
    let titles = list(&p.d["achievements"]["titles"]).iter();
    let done = p.pending.iter().map(|(k, f)| json!([k, f]));
    titles.map(|t| json!(["title", t])).chain(done).collect()
}

/// The friendly ship on its way, as the map moves it.
#[derive(Default)]
struct Friend {
    from: (f64, f64),
    to: (f64, f64),
    start: f64,
    end: f64,
}

impl Friend {
    fn at(&self, now: f64) -> (f64, f64) {
        if now >= self.end {
            return self.to;
        }
        let f = (now - self.start) / (self.end - self.start);
        let on = |a: f64, b: f64| a + (b - a) * f;
        (on(self.from.0, self.to.0), on(self.from.1, self.to.1))
    }
}

/// The acts as the fixture's events.
fn play(
    acts: Vec<Act>,
    view: &mut View,
    friend: &mut Option<Friend>,
    kinds: &Map<String, Value>,
) -> Value {
    let mut out = Vec::new();
    let whole = |(x, y): (f64, f64)| (x as i64, y as i64);
    for act in acts {
        out.push(match act {
            Act::Send(m) => {
                out.extend(m.into_iter().map(|m| json!(["send", clean(m)])));
                continue;
            }
            Act::Log(s) => json!(["log", s]),
            Act::Spawn(s) => {
                let at = whole(s.at);
                let mut d = kinds[&s.tip].clone();
                s.scale.unwrap().apply(&mut d);
                let foe = Foe {
                    hp: d["hp"].as_i64().unwrap(),
                    at: (at.0 as f64, at.1 as f64),
                    last_hit: 0.0,
                    engaged: s.lair.is_none(),
                    ..Foe::default()
                };
                view.alive.insert(s.unit, foe);
                let lair = s.lair.map(|(r, group)| (r, group - 1));
                json!([
                    "spawn",
                    s.unit,
                    s.tip,
                    at.0,
                    at.1,
                    d["hp"],
                    d["shield"],
                    d["damage"],
                    lair
                ])
            }
            Act::AddPortal(g) => json!(["add", g]),
            Act::Grant(loot, n) => json!(["send", ["got", {"loot": loot, "n": n}]]),
            Act::Ally(tip, at, hp, shield) => {
                let to = whole(at);
                *friend = Some(Friend {
                    to: (to.0 as f64, to.1 as f64),
                    ..Friend::default()
                });
                json!(["ally", tip, to.0, to.1, hp, shield])
            }
            Act::AllyMove(to, speed) => {
                let f = friend.as_mut().unwrap();
                let from = f.at(view.now);
                let sec = (to.0 - from.0).hypot(to.1 - from.1) / speed;
                *f = Friend {
                    from,
                    to,
                    start: view.now,
                    end: view.now + sec * 1.05,
                };
                json!(["ally moves", to.0 as i64, to.1 as i64])
            }
            Act::AllyGone => {
                *friend = None;
                json!(["ally gone"])
            }
            Act::Clear if view.alive.is_empty() => continue,
            Act::Clear => {
                let ids: Vec<u64> = std::mem::take(&mut view.alive).into_keys().collect();
                json!(["clear", ids])
            }
            Act::KeyedBox(tip, at, _) => json!(["box", tip, at.0 as i64, at.1 as i64]),
            _ => panic!("not in this mode"),
        });
    }
    json!(out)
}

/// OpenOrbit gives a reward's name and count in a tuple.
fn expected(events: &Value) -> Value {
    let one = |e: &Value| match (e[0].as_str(), e[1].as_str()) {
        (Some("got"), Some(_)) => json!(["send", ["got", {"loot": e[1], "n": e[2]}]]),
        _ => e.clone(),
    };
    list(events).iter().map(one).collect()
}

#[test]
fn fifty_levels_and_the_hall() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = GameData::new(here.join("../../data"), None);
    let fx = std::fs::read_to_string(here.join("tests/data/echoes_run.json")).unwrap();
    let fx: Value = serde_json::from_str(&fx).unwrap();
    let e = Arc::new(Expedition::load(&data).unwrap());
    let items = ItemData::load(&data).unwrap();
    let shop = Shop::load(&data).unwrap();
    let world = WorldData::load(&data).unwrap();
    let (gates, links) = (Gates::load(&data).unwrap(), MapLinks::load(&data).unwrap());
    let passes = ModePasses::load(&data).unwrap();
    let settings = Settings::unbound();
    let kinds = world.cfg["types"].as_object().unwrap();
    let ctx = Ctx {
        gates: &gates,
        settings: &settings,
        links: &links,
        passes: &passes,
        kinds,
        hangar: &common::Dock,
    };
    let mut board = |p: &mut Profile, _: &mut Random, sid: &str| p.d["active_ship"] = json!(sid);
    let lines = RefCell::new(Vec::new());
    let log = |s: &str| lines.borrow_mut().push(json!(s));

    let run = &fx["levels"];
    let mut p = profile(&fx, &run["before"], 20);
    let mut rng = Random::new(run["seed"].as_i64().unwrap());
    let legs = list(&run["legs"]);
    assert!(legs.len() > 55);
    for (n, leg) in legs.iter().enumerate() {
        let name = format!("try {n}, level {} ({})", leg["level"], leg["type"]);
        let now = leg["now"].as_f64().unwrap();
        p.d["pve"]["echoes"]["none"] = json!([]);
        let f = json!({"hangarId": leg["ship"]});
        let started = e.start_level(&mut p, &mut rng, &f, now, &log, &mut board);
        let (level, map, close): (Level, i64, Msg) = started.expect(&name);
        differs(&json!(lines.take()), &leg["entry"], &name);
        differs(&json!([clean(close)]), &leg["start"], &name);
        assert_eq!(json!(map), leg["map"], "{name}");
        let (mut view, mut friend) = (View::default(), None);
        let a = e.arrive(&ctx, &mut p, map, Some(level), now);
        let first = play(a.acts, &mut view, &mut friend, kinds);
        differs(
            &first,
            &expected(&leg["first"]),
            &format!("{name}, arrival"),
        );
        let (w, h) = links.map_size(map);
        let size = (w as f64, h as f64);
        let mut visit = a.visit.expect("waves");
        let mut waves = Run::new(&ctx, size, 0, (5.0, 4.0), now);
        view.ship = ((w / 3) as f64, (h / 3) as f64);
        for s in list(&leg["steps"]) {
            view.now = s[0].as_f64().unwrap();
            for u in list(&s[2]) {
                view.alive.remove(&u.as_u64().unwrap()).unwrap();
            }
            let mut acts = Vec::new();
            if s[1] == "die" {
                view.dead = true;
                let tips = BTreeMap::new();
                let mut stage = Stage {
                    ctx: &ctx,
                    p: &mut p,
                    rng: &mut rng,
                    view: &View {
                        ally: friend.as_ref().map(|f| f.at(view.now)),
                        ..View::default()
                    },
                    size,
                    tips: &tips,
                    acts: Vec::new(),
                    over: false,
                };
                assert_eq!(waves.on_death(&mut visit, &mut stage), Some(0));
                acts = stage.acts;
            } else if s[1] == "ally" {
                friend = None;
            }
            view.ally = friend.as_ref().map(|f| f.at(view.now));
            acts.extend(waves.tick(&mut visit, &ctx, &mut p, &mut rng, &view));
            let got = play(acts, &mut view, &mut friend, kinds);
            differs(&got, &expected(&s[3]), &format!("{name} at {}", s[0]));
        }
        assert!(
            matches!(waves.phase, Phase::Done | Phase::Dead | Phase::Hold),
            "{name}"
        );
        let back = e.arrive(&ctx, &mut p, map, None, view.now);
        assert!(back.visit.is_none() && matches!(back.acts[..], [Act::AddPortal(_)]));
    }
    differs(&kept(&p), &run["after"], "the save after the levels");
    differs(&json!(feats(&p)), &run["feats"], "the achievements");

    let mut yes = 0;
    for (n, a) in list(&fx["asks"]).iter().enumerate() {
        let what = a["what"].as_str().unwrap();
        let name = format!("request {n} ({what} {})", a["f"]);
        let mut p = profile(&fx, &a["before"], a["level"].as_i64().unwrap());
        let mut rng = Random::new(a["seed"].as_i64().unwrap());
        let now = 1_750_939_200.0;
        let mut dest = None;
        let msgs = match what {
            "select" => {
                let ask = "ExpeditionSelectShipRequest";
                e.handle(ask, &shop, &items, &mut p, &a["f"], now, &log)
            }
            "start" => match e.start_level(&mut p, &mut rng, &a["f"], now, &log, &mut board) {
                Ok((_, map, close)) => {
                    dest = Some(map);
                    vec![close]
                }
                Err(msg) => vec![msg],
            },
            "enter" => match e.enter_hall(&p) {
                Ok(map) => {
                    dest = Some(map);
                    Vec::new()
                }
                Err(msg) => vec![msg],
            },
            "window" => e.start_window(&items, &mut p, now),
            _ => {
                let acts = e.arrive(&ctx, &mut p, 473, None, now).acts;
                let [Act::Send(msgs)] = &acts[..] else {
                    panic!("{name}")
                };
                msgs.clone()
            }
        };
        yes += i32::from(dest.is_some());
        differs(&cleaned(msgs), &a["msgs"], &name);
        assert_eq!(json!(dest), a["map"], "{name}");
        differs(&json!(lines.take()), &a["log"], &format!("{name}, log"));
        // OpenOrbit writes the month's state when it first reads it, not always at the same moment
        if a["after"]["pve"] != json!({}) {
            differs(&kept(&p), &a["after"], &format!("{name}, the save"));
        }
        differs(&json!(feats(&p)), &a["feats"], &format!("{name}, titles"));
    }
    assert!(yes > 10, "{yes}");
    assert_eq!(HALL_ARRIVAL, (10000.0, 6300.0));
}
