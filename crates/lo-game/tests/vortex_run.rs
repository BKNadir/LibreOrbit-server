//! Vortex of Greed against OpenOrbit's `vortex.py` (`tests/data/vortex_run.json`, written by `tools/mode_diff/gen_vortex_fixture.py`): whole
//! sessions with the same seed (evacuated, as the treasure holder, to the end, left, destroyed), then the portal, the window and the shop.

mod common;

use chrono::NaiveDateTime;
use common::differs;
use lo_core::pyrandom::Random;
use lo_core::settings::{Settings, Values};
use lo_data::GameData;
use lo_game::event_calendar::EventCalendar;
use lo_game::gates::Gates;
use lo_game::items::ItemData;
use lo_game::map_links::MapLinks;
use lo_game::mode_passes::ModePasses;
use lo_game::mode_run::{Act, Ctx, Foe, Free, Mode, Run, Stage, View};
use lo_game::vortex::Vortex;
use lo_game::vortex_run::Raid;
use lo_game::world::WorldData;
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

const FIRST: u64 = (1 << 32) - 1;

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap()
}

fn time(v: &Value) -> f64 {
    let t = NaiveDateTime::parse_from_str(v.as_str().unwrap(), "%Y-%m-%dT%H:%M:%S%.f").unwrap();
    lo_core::pytime::timestamp(t)
}

fn profile(pilot: &Value, before: &Value) -> Profile {
    let mut d = json!({"pilot": pilot, "position": {"mapId": 5}});
    for (k, v) in before.as_object().unwrap() {
        if !v.is_null() {
            d[k] = v.clone();
        }
    }
    Profile::from_value("x.json", d)
}

fn kept(p: &Profile) -> Value {
    let other = p.d.get("other_items").cloned().unwrap_or(json!({}));
    json!({"vortex": p.d.get("vortex"), "other_items": other})
}

/// The acts as the fixture's events: the log, the rest.
fn play(
    acts: Vec<Act>,
    p: &Profile,
    items: &ItemData,
    view: &mut View,
    free: Option<Free>,
) -> Value {
    let (mut logs, mut out) = (Vec::new(), Vec::new());
    for act in acts {
        out.push(match act {
            Act::Send(msgs) => {
                out.extend(msgs.into_iter().map(|m| json!(["send", m])));
                continue;
            }
            Act::Log(s) => {
                logs.push(s);
                continue;
            }
            Act::Line(key) => json!(["send", items.legacy(&format!("0|A|STM|{key}"))]),
            Act::Wild(s) => {
                let foe = Foe {
                    hp: 1,
                    at: s.at,
                    last_hit: 0.0,
                    engaged: true,
                    ..Foe::default()
                };
                view.alive.insert(s.unit, foe);
                json!(["spawn", s.unit - FIRST, s.tip, s.at.0, s.at.1])
            }
            Act::Coins(c) => json!(["box", c.unit, c.tip, c.at.0, c.at.1, c.life]),
            Act::CoinsGone(units) => json!(["gone", units]),
            Act::Zone(at) => json!(["zone", at.0, at.1]),
            Act::ZonesOff => json!(["zones off"]),
            Act::Repairs => {
                let left = match free {
                    Some(Free::Session(left)) => json!(left),
                    _ => Value::Null,
                };
                json!(["repairs", left])
            }
            Act::Grant(loot, n) => json!(["got", {"loot": loot, "n": n}]),
            Act::Prize(loot, n) => json!(["send", ["prize", {"loot": loot, "n": n}]]),
            Act::Resource(loot, n) => {
                json!(["send", ["res", {"loot": loot, "total": p.resource(&loot), "n": n}]])
            }
            Act::Money => json!(["send", ["money", {}]]),
            Act::Home(map, _) => json!(["home", map]),
            _ => panic!("not in this mode"),
        });
    }
    json!([logs, out])
}

fn add(got: &mut Value, more: &Value) {
    for i in 0..2 {
        let more = list(&more[i]).iter().cloned();
        got[i].as_array_mut().unwrap().extend(more);
    }
}

#[test]
fn sessions_and_the_shop() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = GameData::new(here.join("../../data"), None);
    let fx = std::fs::read_to_string(here.join("tests/data/vortex_run.json")).unwrap();
    let fx: Value = serde_json::from_str(&fx).unwrap();
    let v = Arc::new(Vortex::load(&data).unwrap());
    let world = WorldData::load(&data).unwrap();
    let kinds = world.cfg["types"].as_object().unwrap();
    let items = ItemData::load(&data).unwrap();
    let (gates, links) = (Gates::load(&data).unwrap(), MapLinks::load(&data).unwrap());
    let passes = ModePasses::load(&data).unwrap();
    let settings = Settings::unbound();
    let open = json!({"session_always_open": true});
    let open = Settings::fixed(Values::clean(&open));
    let cal = EventCalendar::load(&data, Arc::new(Settings::unbound())).unwrap();
    let ctx = Ctx {
        gates: &gates,
        settings: &settings,
        links: &links,
        passes: &passes,
        kinds,
        hangar: &common::Dock,
    };
    let size = links.map_size(v.map());
    let space = (size.0 as f64, size.1 as f64);

    for (n, r) in list(&fx["runs"]).iter().enumerate() {
        let name = format!("session {n} ({})", r["end"]);
        let set = if r["always"] == true {
            &open
        } else {
            &settings
        };
        let mut before = r["before"].clone();
        if before["vortex"]["boss_session"] == "start" {
            before["vortex"]["boss_session"] = json!(time(&r["session"]));
        }
        let mut p = profile(&r["pilot"], &before);
        let mut rng = Random::new(int(&r["seed"]));
        let mut view = View {
            now: time(&r["start"]),
            ..View::default()
        };
        let came = v.arrive(&mut p, &cal, set, space, view.now);
        let (acts, mut visit) = came.expect("a session");
        let first = play(acts, &p, &items, &mut view, None);
        differs(&first, &r["first"], &format!("{name}, arrival"));
        let mut run = Run::new(&ctx, space, 0, (0.0, 0.0), view.now);
        for step in list(&r["steps"]) {
            let at = format!("{name} at {}", step[0]);
            view.now = time(&step[0]);
            let now = view.now;
            let ship = (step[1][0].as_f64().unwrap(), step[1][1].as_f64().unwrap());
            let (dead, jumping) = (step[1][2] == true, step[1][3] == true);
            let mut got = json!([[], []]);
            // what is due comes before what happens there
            let mut early = view.clone();
            early.dead = step[2][0] == "repair" || (step[2][0] != "death" && dead);
            early.ship = ship;
            if step[2][0] == "repair" {
                let spot = visit.revive(&mut rng, now);
                differs(&json!(spot), &step[2][1], &format!("{at}, the repair"));
            } else if step[2][0] == "death" {
                let mut s = Stage {
                    ctx: &ctx,
                    p: &mut p,
                    rng: &mut rng,
                    view: &early,
                    size: space,
                    tips: &BTreeMap::new(),
                    acts: Vec::new(),
                    over: false,
                };
                assert!(run.on_death(&mut visit, &mut s).is_none());
                let acts = s.acts;
                add(&mut got, &play(acts, &p, &items, &mut view, None));
            }
            for k in list(&step[3]) {
                let unit = k[0].as_u64().unwrap() + FIRST;
                view.alive.remove(&unit).unwrap();
                let (tip, spot) = (
                    k[1].as_str().unwrap(),
                    (int(&k[2]) as f64, int(&k[3]) as f64),
                );
                let acts = visit.kill(tip, spot, &mut p, &mut rng, &settings, now);
                add(&mut got, &play(acts, &p, &items, &mut view, None));
            }
            for b in list(&step[4]) {
                let msgs = visit.collect(b[0].as_u64().unwrap(), int(&b[1]));
                let acts = vec![Act::Send(msgs)];
                add(&mut got, &play(acts, &p, &items, &mut view, None));
            }
            (view.ship, view.dead, view.jumping) = (ship, dead, jumping);
            let acts = run.tick(&mut visit, &ctx, &mut p, &mut rng, &view);
            let free = Raid::free_repair(&visit, now);
            add(&mut got, &play(acts, &p, &items, &mut view, free));
            differs(&got, &step[5], &at);
            if !step[6].is_null() {
                differs(&json!(visit.again(None)), &step[6], &format!("{at}, again"));
            }
        }
        let left = visit.leave(&mut p, view.now);
        let left = play(left, &p, &items, &mut view, None);
        let msgs: Vec<&Value> = list(&left[1]).iter().map(|e| &e[1]).collect();
        differs(&json!(msgs), &r["left"], &format!("{name}, left"));
        let mut after = r["after"].clone();
        if after["vortex"]["boss_session"].is_string() {
            after["vortex"]["boss_session"] = json!(time(&after["vortex"]["boss_session"]));
        }
        differs(&kept(&p), &after, &format!("{name}, the save"));
        let titles = p.d["achievements"]["titles"].clone();
        let titles = if titles.is_null() { json!([]) } else { titles };
        differs(&titles, &r["titles"], &name);
    }

    for (n, a) in list(&fx["asks"]).iter().enumerate() {
        let what = a["what"].as_str().unwrap();
        let name = format!("request {n} ({what} on {})", a["now"]);
        let set = if a["always"] == true {
            &open
        } else {
            &settings
        };
        let mut p = profile(&a["pilot"], &a["before"]);
        let (now, mut rng) = (time(&a["now"]), Random::new(int(&a["seed"])));
        let (shop, eid) = (a["shop"].as_str().unwrap(), int(&a["eid"]));
        let mut view = View::default();
        let mut logs = Vec::new();
        let acts = match what {
            "door" => match v.enter(&p, set, size, &mut rng, now) {
                Ok(at) => {
                    differs(&json!([v.map(), at]), &a["to"], &name);
                    Vec::new()
                }
                Err(act) => vec![*act],
            },
            "tick" => {
                logs.extend(v.tick(&mut p, &cal, false, now));
                Vec::new()
            }
            "buy" => match v.buy(shop, eid, &cal, &mut p, now) {
                Ok(b) => {
                    logs.push(format!(
                        "   Vortex shop ({shop}): {} x{}, {} SC",
                        b.loot, b.count, b.price
                    ));
                    vec![
                        Act::Send(v.shop_cmd(shop, &cal, &mut p, now).into_iter().collect()),
                        Act::Resource(v.coin().into(), -b.price),
                        Act::Grant(b.loot, b.count),
                        Act::Money,
                    ]
                }
                Err(msgs) => vec![Act::Send(msgs)],
            },
            _ => {
                let kind = if what == "info" {
                    "StrikeAndExitInfoRequest"
                } else {
                    "ExchangeShopRequest"
                };
                let f = json!({"eventName": shop, "action": 0, "eId": eid});
                let msgs = v.handle(kind, &f, set, &cal, &mut p, now);
                vec![Act::Send(msgs.unwrap())]
            }
        };
        let got = play(acts, &p, &items, &mut view, None);
        differs(&got[1], &a["events"], &name);
        differs(&json!(logs), &a["log"], &name);
        if what != "tick" && what != "door" {
            differs(&kept(&p), &a["after"], &format!("{name}, the save"));
        }
    }
}
