//! The gate waves against OpenOrbit's `galaxy_gates.Run` (`tests/data/gate_run.json`, written by `tools/gate_diff/gen_fixture.py`):
//! every wave of every gate, step by step with the same seed, kills and deaths; and the portals of X-1.

use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::gate_run::{Act, Ctx, Phase, Point, Run, View};
use lo_game::gates::Gates;
use lo_game::items::ItemData;
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn point(v: &Value) -> Point {
    (v[0].as_f64().unwrap(), v[1].as_f64().unwrap())
}

/// What the run left on the map besides its messages.
#[derive(Default)]
struct Map {
    alive: BTreeMap<u64, (i64, Point)>,
    guards: BTreeSet<u64>,
    floors: BTreeMap<u64, i64>,
}

impl Map {
    /// The acts as the fixture's events.
    fn play(&mut self, acts: Vec<Act>) -> Vec<Value> {
        let mut out = Vec::new();
        for act in acts {
            out.push(match act {
                Act::Send(msgs) => {
                    out.extend(msgs.into_iter().map(|m| json!(["send", m])));
                    continue;
                }
                Act::Log(s) => json!(["log", s]),
                Act::Spawn(s) => {
                    self.alive.insert(s.unit, (i64::MAX, s.at));
                    let (x, y) = (s.at.0 as i64, s.at.1 as i64);
                    json!(["spawn", s.unit, s.tip, x, y, s.own_look, s.hold])
                }
                Act::Guard(u, on) => {
                    if on {
                        self.guards.insert(u);
                    } else {
                        self.guards.remove(&u);
                    }
                    continue;
                }
                Act::Floor(u, hp) => {
                    self.floors.insert(u, hp);
                    continue;
                }
                Act::Shield(u, on) => json!(["shield", u, on]),
                Act::AddPortal(g) => json!(["add", g]),
                Act::RemovePortal(id) => json!(["remove", id]),
                Act::AutoJump(g, sec) => json!(["auto", g, sec]),
                Act::Started => continue,
                Act::Complete => json!(["complete"]),
            });
        }
        out
    }
}

/// Numbers compared by value: 300 and 300.0 are one.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            let found = |(k, a): (&String, &Value)| y.get(k).is_some_and(|b| same(a, b));
            x.len() == y.len() && x.iter().all(found)
        }
        _ => a == b,
    }
}

fn check(got: Vec<Value>, want: &Value, at: &str) {
    let want = list(want);
    for (i, w) in want.iter().enumerate() {
        let g = got.get(i).unwrap_or(&Value::Null);
        assert!(same(g, w), "{at}, event {i}:\n rust   {g}\n python {w}");
    }
    assert_eq!(got.len(), want.len(), "{at}: more events: {got:?}");
}

struct Data {
    gates: Gates,
    items: ItemData,
    settings: std::sync::Arc<Settings>,
    links: lo_game::map_links::MapLinks,
    fx: Value,
}

fn load() -> Data {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = GameData::new(here.join("../../data"), None);
    let fx = std::fs::read_to_string(here.join("tests/data/gate_run.json")).unwrap();
    Data {
        gates: Gates::load(&data).unwrap(),
        items: ItemData::load(&data).unwrap(),
        settings: std::sync::Arc::new(Settings::unbound()),
        links: lo_game::map_links::MapLinks::load(&data).unwrap(),
        fx: serde_json::from_str(&fx).unwrap(),
    }
}

fn profile(faction: i64) -> Profile {
    Profile::from_value("x.json", json!({"pilot": {"factionId": faction}}))
}

#[test]
fn every_wave_of_every_gate() {
    let d = load();
    let ctx = Ctx {
        gates: &d.gates,
        items: &d.items,
        settings: &d.settings,
    };
    let runs = list(&d.fx["runs"]);
    assert!(runs.len() > 100);
    for r in runs {
        let (key, map_id) = (r["key"].as_str().unwrap(), r["map"].as_i64().unwrap());
        let name = format!("{key} wave {} (seed {})", r["wave"], r["seed"]);
        let mut p = profile(2);
        d.gates.ensure(&mut p);
        let rec = &mut p.d["gates"]["gates"][key];
        rec["ready"] = json!(true);
        rec["wave"] = r["wave"].clone();
        rec["hp"] = r["hp"].clone();
        let mut rng = Random::new(r["seed"].as_i64().unwrap());
        let mut map = Map::default();
        let (w, h) = d.links.map_size(map_id);
        let size = (w as f64, h as f64);
        let (mut run, acts) = Run::new(&ctx, &p, key, map_id, size, 1000.0);
        check(map.play(acts), &r["first"], &format!("{name}, entry"));
        let mut dead = false;
        for s in list(&r["steps"]) {
            let at = format!("{name}, at {}", s[0]);
            for u in list(&s[3]) {
                let u = u.as_u64().unwrap();
                map.alive.remove(&u);
                map.guards.remove(&u);
                map.floors.remove(&u);
            }
            for (u, hp) in s[4].as_object().unwrap() {
                if let Some(a) = map.alive.get_mut(&u.parse().unwrap()) {
                    a.0 = hp.as_i64().unwrap();
                }
            }
            let mut acts = Vec::new();
            match s[2].as_str() {
                Some("die") => {
                    dead = true;
                    acts = run.on_death(&ctx, &mut p).1;
                }
                Some(_) => {
                    dead = false;
                    acts = run.revive(&ctx);
                }
                None => {}
            }
            let view = View {
                now: s[0].as_f64().unwrap(),
                ship: point(&s[1]),
                dead,
                jumping: false,
                alive: map.alive.clone(),
            };
            acts.extend(run.tick(&ctx, &mut p, &mut rng, &view));
            check(map.play(acts), &s[5], &at);
            assert_eq!(json!(map.guards), s[6], "{at}: untouchable aliens");
            map.floors.retain(|_, hp| *hp > 0);
            assert!(
                same(&json!(map.floors), &s[7]),
                "{at}: {:?} / {}",
                map.floors,
                s[7]
            );
        }
        let phase = match run.phase {
            Phase::Move => "move",
            Phase::Done => "done",
            Phase::Void => "void",
            Phase::Dead => "dead",
            _ => "?",
        };
        let rec = &p.d["gates"]["gates"][key];
        let end = json!([phase, rec["wave"], rec["hp"], rec["cleared"]]);
        assert_eq!(end, r["end"], "{name}: the end");
    }
}

#[test]
fn the_portals_next_to_the_base() {
    let d = load();
    for row in list(&d.fx["portals"]) {
        let mut p = profile(row[0].as_i64().unwrap());
        p.d["gates"] = json!({"gates": d.fx["gates"]});
        let home = row[1].as_i64().unwrap();
        for (station, want) in [(Some(&row[2]), &row[3]), (None, &row[4])] {
            let got = json!(d.gates.home_portals(&p, home, station));
            assert!(same(&got, want), "company {}:\n {got}\n {want}", row[0]);
        }
        assert!(d.gates.home_portals(&p, home + 1, None).is_empty());
    }
}
