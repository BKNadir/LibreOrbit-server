//! Kristallon Apotheosis against OpenOrbit's `apotheosis.py` (`tests/data/apotheosis_run.json`, written by
//! `tools/mode_diff/gen_apotheosis_fixture.py`): whole fights with the same seed (Emperor Kristallon destroyed, escaped, left and taken up
//! again, a pilot destroyed), then the weeks, the windows, the collection, the window and the portal.

mod common;

use chrono::NaiveDateTime;
use common::differs;
use lo_core::pyrandom::Random;
use lo_core::settings::{Settings, Values};
use lo_data::GameData;
use lo_game::apotheosis::Apotheosis;
use lo_game::event_calendar::EventCalendar;
use lo_game::gates::Gates;
use lo_game::items::ItemData;
use lo_game::map_links::MapLinks;
use lo_game::mode_passes::ModePasses;
use lo_game::mode_run::{Act, Ctx, Foe, Mode, Run, View};
use lo_game::world::WorldData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::path::Path;
use std::sync::Arc;

const UNIT: u64 = 1 << 32;

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap()
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn time(v: &Value) -> f64 {
    let t = NaiveDateTime::parse_from_str(v.as_str().unwrap(), "%Y-%m-%dT%H:%M:%S%.f").unwrap();
    lo_core::pytime::timestamp(t)
}

/// The fixture's local times as instants.
fn instants(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let all = m.iter().map(|(k, v)| (k.clone(), instants(v)));
            all.collect::<Map<_, _>>().into()
        }
        Value::String(s) if s.len() == 23 && s.as_bytes()[10] == b'T' => json!(time(v)),
        _ => v.clone(),
    }
}

fn rounded(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let all = m.iter().map(|(k, v)| (k.clone(), rounded(v)));
            all.collect::<Map<_, _>>().into()
        }
        Value::Array(all) => all.iter().map(rounded).collect(),
        Value::Number(n) if n.is_f64() => json!((n.as_f64().unwrap() * 1000.0).round() / 1000.0),
        _ => v.clone(),
    }
}

fn profile(pilot: &Value, before: &Value) -> Profile {
    let mut d = json!({"pilot": pilot, "ship": {"hitMax": 100000}, "position": {"mapId": 5}, "other_items": {}});
    if !before.is_null() {
        d["apotheosis"] = instants(before);
    }
    Profile::from_value("x.json", d)
}

fn saved(p: &Profile, after: &Value, name: &str) {
    // looking at it is enough for OpenOrbit to write an empty one
    let or_empty = |v: Option<&Value>| match v {
        Some(v) if !v.is_null() => v.clone(),
        _ => json!({}),
    };
    let kept = or_empty(p.d.get("apotheosis"));
    let after = or_empty(Some(after));
    differs(&rounded(&kept), &rounded(&instants(&after)), name);
}

fn titles(p: &Profile, want: &Value, name: &str) {
    let got = p.d["achievements"]["titles"].clone();
    let got = if got.is_null() { json!([]) } else { got };
    differs(&got, want, &format!("{name}, titles"));
}

/// The map as the fight left it.
#[derive(Default)]
struct Field {
    hull: Option<(i64, i64)>,
    now: f64,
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
                Act::Home(map, wait) => {
                    self.home = Some((self.now + wait, map));
                    continue;
                }
                Act::Engage(..) => continue,
                Act::Hull(_, hp, shield) => {
                    self.hull = Some((hp, shield));
                    continue;
                }
                Act::Line(key) => json!(["send", items.legacy(&format!("0|A|STM|{key}"))]),
                Act::AddPortal(g) => json!(["add", g]),
                Act::Wild(s) => {
                    let (d, k) = (&kinds[&s.tip], s.scale.unwrap());
                    let of = |v: &Value, k: f64| (v.as_f64().unwrap_or(0.0) * k) as i64;
                    let (hp, shield) = (of(&d["hp"], k.hp).max(1), of(&d["shield"], k.hp));
                    self.hull = Some((hp, shield));
                    let damage = of(&d["damage"], k.damage);
                    json!(["spawn", s.tip, s.at.0, s.at.1, hp, shield, damage])
                }
                Act::Look(l) => json!(["send", ["VisualModifierCommand", {
                    "userId": l.unit - UNIT + 1, "modifier": l.modifier, "attribute": l.attribute, "additionalAttribute": l.extra,
                    "count": i64::from(l.on), "activated": l.on}]]),
                Act::Withdraw(units) => {
                    assert_eq!(units, [UNIT]);
                    json!(["got", "gone", 1])
                }
                Act::Strike(_, n) => json!(["got", "strike", 1, n]),
                Act::KeyedBox(tip, at, life) => json!(["box", tip, at.0, at.1, life]),
                Act::Affect {
                    kind,
                    sec,
                    value,
                    source,
                } => json!(["effect", kind, sec, value, source]),
                Act::Prize(loot, n) | Act::Grant(loot, n) => {
                    json!(["send", ["prize", {"loot": loot, "n": n}]])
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

#[test]
fn fights_and_the_week() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = GameData::new(here.join("../../data"), None);
    let fx = std::fs::read_to_string(here.join("tests/data/apotheosis_run.json")).unwrap();
    let fx: Value = serde_json::from_str(&fx).unwrap();
    let me = Arc::new(Apotheosis::load(&data).unwrap());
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
    let choose = |always: &Value| if *always == true { &open } else { &settings };

    for (n, r) in list(&fx["runs"]).iter().enumerate() {
        let set = choose(&r["always"]);
        let mut p = profile(&r["pilot"], &r["before"]);
        let mut rng = Random::new(int(&r["seed"]));
        let mut memory: Option<Value> = None;
        for (turn, v) in list(&r["visits"]).iter().enumerate() {
            let name = format!("fight {n} ({}), visit {turn}", r["end"]);
            let mut map = Field::default();
            let came = time(&v["came"]);
            let power = v["power"].as_f64().unwrap_or(1.0);
            let mut acts = me.ensure(&mut p, set, false, came);
            let arrival = me.arrive(&mut p, &cal, set, space, memory.take(), power, came);
            let Some((more, mut mode)) = arrival else {
                assert!(v["steps"].is_null(), "{name}");
                // the way home is the session's
                let first = list(&v["first"][1]).iter().filter(|e| e[0] != "home");
                let got = map.play(acts, &items, kinds);
                let name = format!("{name}, refused");
                differs(&got[1], &first.cloned().collect(), &name);
                saved(&p, &v["saved"], &name);
                continue;
            };
            acts.extend(more);
            let got = map.play(acts, &items, kinds);
            differs(&got, &v["first"], &format!("{name}, arrival"));
            let mut run = Run::new(&ctx, space, 0, (0.0, 0.0), came);
            let mut view = View::default();
            for s in list(&v["steps"]) {
                let at = format!("{name} at {}", s[0]);
                let now = time(&s[0]);
                let act = &s[2];
                let mut got = json!([[], []]);
                (view.now, map.now) = (now, now);
                p.d["ship"]["hitMax"] = s[1][3].clone();
                view.ship = (num(&s[1][0]), num(&s[1][1]));
                view.dead = s[1][2] == true;
                view.alive.clear();
                if let Some(a) = s[3].get(0) {
                    let foe = Foe {
                        at: (num(&a[0]), num(&a[1])),
                        hp: int(&a[2]),
                        shield: int(&a[3]),
                        taken: int(&a[4]),
                        ..Foe::default()
                    };
                    if act.is_null() {
                        assert_eq!(map.hull, Some((foe.hp, foe.shield)), "{at}");
                    }
                    map.hull = Some((foe.hp, foe.shield));
                    view.alive.insert(UNIT, foe);
                }
                if act[0] == "kill" {
                    let spot = (num(&act[1]), num(&act[2]));
                    let boss = lo_game::apotheosis::BOSS;
                    let acts = mode.kill(boss, spot, &mut p, &mut rng, &settings, now);
                    add(&mut got, &map.play(acts, &items, kinds));
                }
                if let Some((_, to)) = map.home.take_if(|h| h.0 <= now) {
                    add(&mut got, &json!([[], [["home", to]]]));
                }
                let acts = run.tick(&mut mode, &ctx, &mut p, &mut rng, &view);
                add(&mut got, &map.play(acts, &items, kinds));
                differs(&got, &s[4], &at);
            }
            let name = format!("{name}, the end");
            differs(&json!(mode.again(None)), &v["again"], &name);
            memory = mode.snapshot().filter(|_| v["relog"] != true);
            saved(&p, &v["saved"], &name);
        }
        titles(&p, &r["titles"], &format!("fight {n}"));
    }

    for (n, a) in list(&fx["asks"]).iter().enumerate() {
        let what = a["what"].as_str().unwrap();
        let name = format!("request {n} ({what} on {})", a["now"]);
        let set = choose(&a["always"]);
        let mut p = profile(&a["pilot"], &a["before"]);
        let (now, mut rng) = (time(&a["now"]), Random::new(int(&a["seed"])));
        let mut acts = Vec::new();
        let to = &a["to"];
        let mut want = a["events"].clone();
        if what != "kill" && what != "tick" || what == "tick" && me.active(&cal, now) {
            // `portals` looks at the week on its own maps only
            if what != "portals" || me.entry(&links, int(&to[0])) {
                acts = me.ensure(&mut p, set, false, now);
            }
        }
        if what != "tick" {
            // these drop its messages
            acts.retain(|x| matches!(x, Act::Log(_)));
        }
        match what {
            "door" => match me.enter(&p, &cal, &mut rng, now) {
                Some(at) => differs(&json!([[me.map(), at]]), to, &name),
                None => acts.push(Act::Line("kristallon_apotheosis_not_enabled".into())),
            },
            "info" => {
                let reset = &mut want[1][0][1][1]["nextResetTime"];
                *reset = json!((time(reset) * 1000.0) as i64);
                let msg = me.progress_cmd(&p, &cal, set, None, now);
                acts.push(Act::Send(vec![msg]));
            }
            "portals" => {
                let got = me.portals(&links, &p, &cal, int(&to[0]), Some(&to[1]), now);
                differs(&json!(got), &to[2], &name);
            }
            "kill" => {
                let c = me.collected(&mut p, int(&to[0]), now);
                assert_eq!(c.again.is_some(), to[1] == true, "{name}");
                assert_eq!(c.over, to[1] == false, "{name}");
                acts.extend(c.acts);
            }
            _ => {}
        }
        differs(&Field::default().play(acts, &items, kinds), &want, &name);
        saved(&p, &a["after"], &format!("{name}, the save"));
        titles(&p, &a["titles"], &name);
    }

    for (map, want) in fx["spots"].as_object().unwrap() {
        let (rows, scale) = me.harvest(&links, map.parse().unwrap());
        let got: Vec<Value> = rows
            .iter()
            .map(|(tip, _)| {
                let d = &kinds[tip];
                let of = |k: &str, by: f64| (num(&d[k]) * by) as i64;
                let (hp, shield) = (of("hp", scale.hp).max(1), of("shield", scale.hp));
                json!([
                    "spawn",
                    tip,
                    1000,
                    1000,
                    hp,
                    shield,
                    of("damage", scale.damage)
                ])
            })
            .collect();
        differs(&json!(got), want, &format!("map {map}"));
    }
}
