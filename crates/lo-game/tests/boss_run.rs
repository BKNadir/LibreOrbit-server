//! World Boss against OpenOrbit's `world_boss.py` (`tests/data/boss_run.json`, written by `tools/mode_diff/gen_boss_fixture.py`): whole battles
//! with the same seed (the Fortress destroyed, escaped, left and taken up again, a pilot destroyed), then the window, the portal and the end of
//! the event.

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
use lo_game::mode_run::{Act, Ctx, Foe, Mode, Run, View};
use lo_game::world::WorldData;
use lo_game::world_boss::WorldBoss;
use lo_save::Profile;
use serde_json::{Map, Value, json};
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

/// The fixture's local times as instants, the numbers rounded alike.
fn instants(v: &Value) -> Value {
    match v {
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| (k.clone(), instants(v)))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(all) => all.iter().map(instants).collect(),
        Value::String(s) if s.len() == 23 && s.as_bytes()[10] == b'T' => json!(time(v)),
        _ => v.clone(),
    }
}

fn rounded(v: &Value) -> Value {
    match v {
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| (k.clone(), rounded(v)))
            .collect::<Map<_, _>>()
            .into(),
        Value::Array(all) => all.iter().map(rounded).collect(),
        Value::Number(n) if n.is_f64() => json!((n.as_f64().unwrap() * 1000.0).round() / 1000.0),
        _ => v.clone(),
    }
}

fn profile(pilot: &Value, ship: &Value, before: &Value) -> Profile {
    let mut d = json!({"pilot": pilot, "ship": ship, "position": {"mapId": 5}});
    for (k, v) in instants(before).as_object().unwrap() {
        if !v.is_null() {
            d[k] = v.clone();
        }
    }
    Profile::from_value("x.json", d)
}

fn saved(p: &Profile, after: &Value, name: &str) {
    let other = p.d.get("other_items").cloned().unwrap_or(json!({}));
    let kept = json!({"world_boss": p.d.get("world_boss"), "other_items": other});
    differs(&rounded(&kept), &rounded(&instants(after)), name);
}

/// The map as the run left it.
#[derive(Default)]
struct Field {
    /// Hull, shield, protected, floor, damage taken off.
    held: BTreeMap<u64, (i64, i64, bool, i64, f64)>,
    pos: BTreeMap<u64, (f64, f64)>,
    now: f64,
    /// The way home: when, where.
    home: Option<(f64, i64)>,
}

impl Field {
    /// The acts as the fixture's events: the log, the rest.
    fn play(&mut self, acts: Vec<Act>, items: &ItemData, kinds: &Map<String, Value>) -> Value {
        let (mut logs, mut out): (Vec<String>, Vec<Value>) = (Vec::new(), Vec::new());
        for act in acts {
            let event = match act {
                Act::Send(msgs) => {
                    out.extend(msgs.into_iter().map(|m| json!(["send", m])));
                    continue;
                }
                Act::Log(s) => {
                    logs.push(s);
                    continue;
                }
                Act::Line(key) => json!(["send", items.legacy(&format!("0|A|STM|{key}"))]),
                Act::AddPortal(g) => json!(["add", g]),
                Act::Wild(s) => {
                    let (d, k) = (&kinds[&s.tip], s.scale.unwrap());
                    let of = |v: &Value, k: f64| (v.as_f64().unwrap_or(0.0) * k) as i64;
                    let (hp, shield) = (of(&d["hp"], k.hp).max(1), of(&d["shield"], k.hp));
                    self.held.insert(s.unit, (hp, shield, false, 0, 0.0));
                    self.pos.insert(s.unit, s.at);
                    let id = s.unit - FIRST;
                    json!([
                        "spawn",
                        id,
                        s.tip,
                        s.at.0,
                        s.at.1,
                        hp,
                        shield,
                        of(&d["damage"], k.damage)
                    ])
                }
                Act::Coins(c) => json!(["box", c.unit, c.tip, c.at.0, c.at.1, c.life]),
                Act::Look(l) => json!(["send", ["VisualModifierCommand", {
                    "userId": l.unit - FIRST, "modifier": l.modifier, "attribute": l.attribute, "additionalAttribute": l.extra,
                    "count": i64::from(l.on), "activated": l.on}]]),
                Act::Fly(unit, to, speed) => {
                    let at = self.pos[&unit];
                    let ms = (at.0 - to.0).hypot(at.1 - to.1) / speed.max(60.0) * 1000.0;
                    json!(["send", ["MoveCommand", {"userId": unit - FIRST, "x": to.0, "y": to.1, "timeToTarget": ms as i64}]])
                }
                Act::Withdraw(units) => {
                    for u in &units {
                        self.held.remove(u);
                    }
                    let units: Vec<u64> = units.iter().map(|u| u - FIRST).collect();
                    json!(["gone", units])
                }
                Act::Strike(unit, n) => json!(["got", "strike", unit - FIRST, n]),
                Act::Mine(unit, loot, at) => json!(["mine", unit - FIRST, loot, at.0, at.1]),
                Act::Affect {
                    kind,
                    sec,
                    value,
                    source,
                } => json!(["boost", kind, sec, value, source]),
                Act::Prize(loot, n) => json!(["send", ["prize", {"loot": loot, "n": n}]]),
                Act::Home(map, wait) => {
                    self.home = Some((self.now + wait, map));
                    continue;
                }
                Act::Engage(..) => continue,
                Act::Rocket(unit) => {
                    json!([
                        "send",
                        items.legacy(&format!("0|v|{}|77|H|1|0|0", unit - FIRST))
                    ])
                }
                Act::Guard(u, on) => {
                    self.held.get_mut(&u).unwrap().2 = on;
                    continue;
                }
                Act::Floor(u, n) => {
                    self.held.entry(u).and_modify(|h| h.3 = n);
                    continue;
                }
                Act::Reduce(u, off) => {
                    self.held.entry(u).and_modify(|h| h.4 = off);
                    continue;
                }
                Act::Hull(u, hp, shield) => {
                    self.held.entry(u).and_modify(|h| (h.0, h.1) = (hp, shield));
                    continue;
                }
                _ => panic!("not in this mode"),
            };
            out.push(event);
        }
        json!([logs, out])
    }
}

fn add(got: &mut Value, more: &Value) {
    for i in 0..2 {
        let more = list(&more[i]).iter().cloned();
        got[i].as_array_mut().unwrap().extend(more);
    }
}

/// Several aliens that leave one after the other are one event, in any order.
fn merged(v: &Value) -> Value {
    let mut out: Vec<Value> = Vec::new();
    for e in list(&v[1]) {
        match out.last_mut() {
            Some(last) if e[0] == "gone" && last[0] == "gone" => {
                let both = [list(&last[1]), list(&e[1])].concat();
                last[1] = both.into();
            }
            _ => out.push(e.clone()),
        }
    }
    for e in out.iter_mut().filter(|e| e[0] == "gone") {
        e[1].as_array_mut().unwrap().sort_by_key(|u| u.as_i64());
    }
    json!([v[0], out])
}

#[test]
fn battles_and_the_window() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = GameData::new(here.join("../../data"), None);
    let fx = std::fs::read_to_string(here.join("tests/data/boss_run.json")).unwrap();
    let fx: Value = serde_json::from_str(&fx).unwrap();
    let me = Arc::new(WorldBoss::load(&data).unwrap());
    let world = WorldData::load(&data).unwrap();
    let kinds = world.cfg["types"].as_object().unwrap();
    let items = ItemData::load(&data).unwrap();
    let (gates, links) = (Gates::load(&data).unwrap(), MapLinks::load(&data).unwrap());
    let passes = ModePasses::load(&data).unwrap();
    let settings = Settings::unbound();
    let open = Settings::fixed(Values::clean(&json!({"session_always_open": true})));
    let cal = EventCalendar::load(&data, Arc::new(Settings::unbound())).unwrap();
    let ctx = Ctx {
        gates: &gates,
        settings: &settings,
        links: &links,
        passes: &passes,
        kinds,
        hangar: &common::Dock,
    };
    let size = links.map_size(me.map());
    let space = (size.0 as f64, size.1 as f64);

    for (n, r) in list(&fx["runs"]).iter().enumerate() {
        let set = if r["always"] == true {
            &open
        } else {
            &settings
        };
        let mut p = profile(&r["pilot"], &r["ship"], &r["before"]);
        let mut rng = Random::new(int(&r["seed"]));
        let mut memory: Option<Value> = None;
        for (turn, v) in list(&r["visits"]).iter().enumerate() {
            let name = format!("battle {n} ({}), visit {turn}", r["end"]);
            let mut map = Field::default();
            let came = time(&v["came"]);
            let power = v["power"].as_f64().unwrap_or(1.0);
            let left = memory.take();
            let (acts, mode) = me.arrive(&mut p, &mut rng, &cal, set, space, left, power, came);
            let got = map.play(acts, &items, kinds);
            if v["steps"].is_null() {
                assert!(mode.is_none(), "{name}");
                // the way home is the session's
                let first = list(&v["first"][1]).iter().filter(|e| e[0] != "home");
                differs(
                    &got[1],
                    &first.cloned().collect(),
                    &format!("{name}, refused"),
                );
                saved(&p, &v["saved"], &name);
                continue;
            }
            differs(
                &merged(&got),
                &merged(&v["first"]),
                &format!("{name}, arrival"),
            );
            let mut mode = mode.expect("a battle");
            mode.set_power(power);
            let mut run = Run::new(&ctx, space, 0, (0.0, 0.0), came);
            let mut view = View::default();
            let mut held: BTreeMap<u64, Value> = BTreeMap::new();
            for s in list(&v["steps"]) {
                let at = format!("{name} at {}", s[0]);
                let now = time(&s[0]);
                let act = &s[2];
                let mut got = json!([[], []]);
                p.d["ship"]["hitPoints"] = s[1][3].clone();
                view.now = now;
                map.now = now;
                if let Some((_, to)) = map.home.take_if(|h| h.0 <= now) {
                    add(&mut got, &json!([[], [["home", to]]]));
                }
                view.ship = (s[1][0].as_f64().unwrap(), s[1][1].as_f64().unwrap());
                view.dead = s[1][2] == true;
                for (u, a) in s[3].as_object().unwrap() {
                    let u = u.parse::<u64>().unwrap() + FIRST;
                    if a.is_null() {
                        view.alive.remove(&u);
                        continue;
                    }
                    let foe = Foe {
                        at: (a[0].as_f64().unwrap(), a[1].as_f64().unwrap()),
                        hp: int(&a[2]),
                        shield: int(&a[3]),
                        taken: int(&a[4]),
                        ..Foe::default()
                    };
                    map.pos.insert(u, foe.at);
                    if let Some(h) = map.held.get_mut(&u) {
                        (h.0, h.1) = (foe.hp, foe.shield);
                    }
                    view.alive.insert(u, foe);
                }
                if act[0] == "box" {
                    assert!(mode.collect(act[1].as_u64().unwrap(), 0).is_empty());
                } else if act[0] == "kill" {
                    let u = act[1].as_u64().unwrap() + FIRST;
                    map.held.remove(&u);
                    let spot = (act[3].as_f64().unwrap(), act[4].as_f64().unwrap());
                    let tip = act[2].as_str().unwrap();
                    let acts = mode.kill(tip, spot, &mut p, &mut rng, &settings, now);
                    add(&mut got, &map.play(acts, &items, kinds));
                }
                let acts = run.tick(&mut mode, &ctx, &mut p, &mut rng, &view);
                add(&mut got, &map.play(acts, &items, kinds));
                differs(&merged(&got), &merged(&s[4]), &at);
                for (u, h) in s[5].as_object().unwrap() {
                    let u = u.parse::<u64>().unwrap() + FIRST;
                    if h.is_null() {
                        held.remove(&u);
                    } else {
                        held.insert(u, h.clone());
                    }
                }
                for (u, h) in &held {
                    let m = map.held.get(u).unwrap_or_else(|| panic!("{at}: {u}"));
                    let got = json!([m.0, m.1, m.2, m.3, m.4]);
                    differs(
                        &rounded(&got),
                        &rounded(h),
                        &format!("{at}, unit {}", u - FIRST),
                    );
                }
                let ship = &p.d["ship"];
                differs(&json!([ship["hitPoints"], ship["shield"]]), &s[6], &at);
            }
            differs(
                &json!(mode.again(None)),
                &v["again"],
                &format!("{name}, again"),
            );
            memory = mode.snapshot().filter(|_| v["relog"] != true);
            saved(&p, &v["saved"], &format!("{name}, the save"));
        }
        let titles = p.d["achievements"]["titles"].clone();
        let titles = if titles.is_null() { json!([]) } else { titles };
        differs(&titles, &r["titles"], &format!("battle {n}, titles"));
    }

    for (n, a) in list(&fx["asks"]).iter().enumerate() {
        let what = a["what"].as_str().unwrap();
        let name = format!("request {n} ({what} on {})", a["now"]);
        let set = if a["always"] == true {
            &open
        } else {
            &settings
        };
        let mut p = profile(&a["pilot"], &json!({}), &a["before"]);
        let (now, mut rng) = (time(&a["now"]), Random::new(int(&a["seed"])));
        let (mut events, mut later, mut logs) = (Vec::new(), Vec::new(), Vec::new());
        match what {
            "door" => match me.enter(&cal, set, &mut rng, now) {
                Ok(at) => differs(&json!([me.map(), at]), &a["to"], &name),
                Err(msg) => events.push(msg),
            },
            "info" => (events, later) = me.handle(&mut p, &cal, set, None, now),
            _ => {
                if let Some(e) = me.tick(&mut p, &cal, false, now) {
                    logs.push(format!("honor {}", e.honor));
                    differs(&json!(e.fragments), &json!(e.honor), &name);
                    events.push(items.stm(
                        "history_msg_event_infiltrator_fragment_honor_converted",
                        &[("AMOUNT", e.honor.to_string())],
                    ));
                }
            }
        }
        if what != "tick" {
            let events: Vec<Value> = events.iter().map(|m| json!(["send", m])).collect();
            differs(&json!(events), &a["events"], &name);
        }
        differs(&json!(later), &a["later"], &name);
        if what == "tick" {
            differs(
                &json!(logs.len()),
                &json!(list(&a["log"]).len().min(1)),
                &name,
            );
        }
        saved(&p, &a["after"], &format!("{name}, the save"));
    }
}
