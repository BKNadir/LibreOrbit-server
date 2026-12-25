//! The gate waves against OpenOrbit's `galaxy_gates.Run` (`tests/data/gate_run.json`, written by `tools/gate_diff/gen_fixture.py`):
//! every wave of every gate, step by step with the same seed, kills and deaths; and the portals of X-1.

use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::event_calendar::EventCalendar;
use lo_game::event_portals::EventPortals;
use lo_game::gate_run::{Act, Ctx, Phase, Point, Run, View};
use lo_game::gates::Gates;
use lo_game::items::ItemData;
use lo_game::rankings::Rankings;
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
                Act::Heal(_) => json!(["heal"]),
                Act::Hurt(u, n) => json!(["hurt", u, n]),
                Act::Started | Act::Wave(_) => continue,
                Act::Complete => json!(["complete"]),
            });
        }
        out
    }
}

/// The time left until the reset or the event's end depends on the time zone; a run's own time does not.
fn clean(mut events: Vec<Value>) -> Vec<Value> {
    for e in &mut events {
        if e[1][0] == "PlutusInfoCommand" && e[1][1]["status"]["mode"] != 3 {
            e[1][1]["status"]["timeLeft"] = Value::Null;
        }
    }
    events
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
    events: EventPortals,
    cal: EventCalendar,
    ranks: Rankings,
    links: lo_game::map_links::MapLinks,
    fx: Value,
}

impl Data {
    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            gates: &self.gates,
            items: &self.items,
            settings: &self.settings,
            events: &self.events,
            cal: &self.cal,
            links: &self.links,
            ranks: &self.ranks,
        }
    }
}

fn load(fixture: &str) -> Data {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = GameData::new(here.join("../../data"), None);
    let fx = std::fs::read_to_string(here.join("tests/data").join(fixture)).unwrap();
    let settings = std::sync::Arc::new(Settings::unbound());
    Data {
        events: EventPortals::load(&data).unwrap(),
        cal: EventCalendar::load(&data, settings.clone()).unwrap(),
        ranks: Rankings::load(&data).unwrap(),
        gates: Gates::load(&data).unwrap(),
        items: ItemData::load(&data).unwrap(),
        settings,
        links: lo_game::map_links::MapLinks::load(&data).unwrap(),
        fx: serde_json::from_str(&fx).unwrap(),
    }
}

fn profile(faction: i64) -> Profile {
    Profile::from_value("x.json", json!({"pilot": {"factionId": faction}}))
}

#[test]
fn every_wave_of_every_gate() {
    let d = load("gate_run.json");
    let ctx = d.ctx();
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
        let (mut run, acts) = Run::new(&ctx, &mut p, (key, false), map_id, size, 1000.0);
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
                    acts = run.on_death(&ctx, &mut p, 0.0).1;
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
                bare: BTreeSet::new(),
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
    let d = load("gate_run.json");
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

const NOON: f64 = 1750939200.0;

fn phase_name(p: Phase) -> &'static str {
    match p {
        Phase::Move => "move",
        Phase::Done => "done",
        Phase::Void => "void",
        Phase::Dead => "dead",
        _ => "?",
    }
}

fn forced(d: &mut Data, events: &Value) {
    let names: Vec<&str> = list(events).iter().filter_map(Value::as_str).collect();
    let names = if names.is_empty() {
        "none".to_string()
    } else {
        names.join(",")
    };
    d.cal.configure(&[format!("--event={names}")]);
}

#[test]
fn whole_runs_of_every_event_gate() {
    let mut d = load("event_gate_run.json");
    let events = d.fx["events"].clone();
    forced(&mut d, &events);
    let ctx = d.ctx();
    let mut types = serde_json::Map::new();
    d.events.register(&mut types);
    for r in list(&d.fx["runs"]) {
        let key = r["key"].as_str().unwrap();
        let name = format!("{key} {} (seed {})", r["plan"], r["seed"]);
        let mut p = profile(2);
        p.d["ship"] = json!({"hitMax": 100000});
        let mut rng = Random::new(r["seed"].as_i64().unwrap());
        let lines = std::cell::RefCell::new(Vec::new());
        let log = |s: &str| lines.borrow_mut().push(s.to_string());
        d.events
            .enter(&mut p, &mut rng, &d.cal, &d.settings, key, NOON, &log);
        assert_eq!(json!(d.events.order(&p, key)), r["order"], "{name}");
        for (n, visit) in list(&r["visits"]).iter().enumerate() {
            let at = format!("{name}, visit {n}");
            let map_id = visit["map"].as_i64().unwrap();
            assert_eq!(d.events.dest(key, &p), map_id, "{at}");
            let (w, h) = d.links.map_size(map_id);
            let size = (w as f64, h as f64);
            let mut now = visit["now"].as_f64().unwrap();
            let mut map = Map::default();
            let (mut run, acts) = Run::new(&ctx, &mut p, (key, true), map_id, size, now);
            check(
                clean(map.play(acts)),
                &visit["first"],
                &format!("{at}, entry"),
            );
            let mut tips = BTreeMap::new();
            let (mut dead, mut bare) = (false, BTreeSet::new());
            for e in list(&visit["steps"]) {
                now = e[0].as_f64().unwrap();
                let at = format!("{at}, at {now}");
                let mut got = Vec::new();
                bare.extend(list(&e[4]).iter().filter_map(Value::as_u64));
                for u in list(&e[3]) {
                    let u = u.as_u64().unwrap();
                    map.alive.remove(&u);
                    map.guards.remove(&u);
                    let alien = &types[&tips[&u]];
                    let msgs = d
                        .events
                        .kill_points(&mut p, &mut rng, &d.cal, key, alien, now);
                    got.extend(msgs.into_iter().map(|m| json!(["send", m])));
                }
                if e[2] == "die" {
                    dead = true;
                    let acts = run.on_death(&ctx, &mut p, now).1;
                    got.extend(map.play(acts));
                }
                let view = View {
                    now,
                    ship: point(&e[1]),
                    dead,
                    jumping: false,
                    alive: map.alive.clone(),
                    bare: bare.clone(),
                };
                got.extend(map.play(run.tick(&ctx, &mut p, &mut rng, &view)));
                for g in got.iter().filter(|g| g[0] == "spawn") {
                    let tip: String = g[2].as_str().unwrap().into();
                    tips.insert(g[1].as_u64().unwrap(), tip);
                }
                check(clean(got), &e[5], &at);
                assert_eq!(json!(map.guards), e[6], "{at}: untouchable aliens");
            }
            assert_eq!(visit["end"][0], phase_name(run.phase), "{at}");
            let mut rec = p.d["event_gates"][key].clone();
            rec.as_object_mut().unwrap().shift_remove("period");
            assert!(
                same(&rec, &visit["end"][1]),
                "{at}:\n {rec}\n {}",
                visit["end"][1]
            );
        }
        for (event, n) in r["points"].as_object().unwrap() {
            assert_eq!(p.d["event_gates"]["points"][event]["points"], *n, "{name}");
        }
        assert_eq!(json!(lines.into_inner()), r["entry"], "{name}: the log");
    }
}

#[test]
fn what_a_completed_event_gate_gives() {
    let mut d = load("event_gate_run.json");
    let events = d.fx["events"].clone();
    forced(&mut d, &events);
    for r in list(&d.fx["ends"]) {
        let (key, sec) = (r[0].as_str().unwrap(), r[2].as_f64().unwrap());
        let at = format!("{key} (seed {})", r[1]);
        let mut p = profile(2);
        let mut rng = Random::new(r[1].as_i64().unwrap());
        let lines = std::cell::RefCell::new(Vec::new());
        let log = |s: &str| lines.borrow_mut().push(s.to_string());
        d.events
            .enter(&mut p, &mut rng, &d.cal, &d.settings, key, NOON, &log);
        let rec = d.events.record(&mut p, key);
        rec["cpu_increase"] = r[3].clone();
        rec["durations"] = r[4].clone();
        if let Some(best) = list(&r[4]).first() {
            rec["best_sec"] = best.clone();
        }
        let (m, items) = d.events.rewards(&mut p, &mut rng, &d.settings, key, None);
        d.events.close(&mut p, key, NOON + sec, &log);
        let mut got = Vec::new();
        let mut money = serde_json::Map::new();
        for (k, n) in [
            ("ep", m.ep),
            ("honor", m.honor),
            ("credits", m.credits),
            ("uridium", m.uridium),
        ] {
            if n != 0 {
                money.insert(k.into(), json!(n));
            }
        }
        if !money.is_empty() {
            got.push(Value::Object(money));
        }
        got.extend(items.iter().map(|x| json!(x)));
        assert_eq!(json!(got), r[5], "{at}");
        assert_eq!(json!(lines.into_inner()), r[6], "{at}: the log");
        let mut rec = p.d["event_gates"][key].clone();
        for k in ["period", "last_day", "last_year"] {
            rec.as_object_mut().unwrap().shift_remove(k);
        }
        assert!(same(&rec, &r[7]), "{at}:\n {rec}\n {}", r[7]);
        assert_eq!(
            p.d["pilot"]["premium"] == true,
            r[8] == true,
            "{at}: premium"
        );
    }
}

#[test]
fn the_entry_portals_of_the_event_gates() {
    let mut d = load("event_gate_run.json");
    for (n, r) in d.fx["entries"]
        .as_array()
        .unwrap()
        .clone()
        .iter()
        .enumerate()
    {
        forced(&mut d, &r["events"]);
        let mut p = profile(r["faction"].as_i64().unwrap());
        p.d["pilot"]["level"] = r["level"].clone();
        p.d["quests"] = r["quests"].clone();
        p.d["event_gates"] = r["before"].clone();
        let (now, map) = (r["now"].as_f64().unwrap(), r["map"].as_i64().unwrap());
        let lines = std::cell::RefCell::new(Vec::new());
        let log = |s: &str| lines.borrow_mut().push(s.to_string());
        d.events.settle(&d.links, &mut p, &d.cal, map, now, &log);
        let fac = r["faction"].as_i64();
        let (links, cal, set) = (&d.links, &d.cal, &d.settings);
        let got = json!(
            d.events
                .event_entries(links, &p, cal, set, map, fac, now, None)
        );
        assert!(same(&got, &r["portals"]), "{n}:\n {got}\n {}", r["portals"]);
        assert_eq!(json!(lines.into_inner()), r["log"], "{n}: the log");
        for (key, ready) in r["after"].as_object().unwrap() {
            let got = p.d["event_gates"][key]["ready"] == true;
            assert_eq!(got, *ready == true, "{n}: {key}");
        }
    }
}
