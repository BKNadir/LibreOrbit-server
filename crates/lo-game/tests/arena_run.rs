//! Voyagers' Ascent and Trinity Trials against OpenOrbit's `arena.py` and `pve_common.Run` (`tests/data/arena_run.json`, written by
//! `tools/mode_diff/gen_arena_fixture.py`): every difficulty won and lost with the same seed, the windows, the entries, the OS module.

use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::arena::{Arena, Which};
use lo_game::bundles::Msg;
use lo_game::gates::Gates;
use lo_game::map_links::MapLinks;
use lo_game::mode_passes::ModePasses;
use lo_game::mode_run::{Act, Ctx, Foe, Phase, Run, Stage, View};
use lo_game::shop::Shop;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

struct Data {
    arena: Arena,
    gates: Gates,
    links: MapLinks,
    passes: ModePasses,
    settings: Settings,
    shop: Shop,
    kinds: Map<String, Value>,
    fx: Value,
}

fn load() -> Data {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = GameData::new(here.join("../../data"), None);
    let fx = std::fs::read_to_string(here.join("tests/data/arena_run.json")).unwrap();
    let arena = Arena::load(&data).unwrap();
    let mut kinds = Map::new();
    arena.register(&mut kinds);
    Data {
        arena,
        gates: Gates::load(&data).unwrap(),
        links: MapLinks::load(&data).unwrap(),
        passes: ModePasses::load(&data).unwrap(),
        settings: Settings::unbound(),
        shop: Shop::load(&data).unwrap(),
        kinds,
        fx: serde_json::from_str(&fx).unwrap(),
    }
}

impl Data {
    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            gates: &self.gates,
            settings: &self.settings,
            links: &self.links,
            passes: &self.passes,
            kinds: &self.kinds,
        }
    }
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// Equal values; 2 and 2.0 are the same.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

/// Panics at the first value that is not the same.
fn differs(a: &Value, b: &Value, at: &str) {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (a, b)) in x.iter().zip(y).enumerate() {
                differs(a, b, &format!("{at}/{i}"));
            }
        }
        (Value::Object(x), Value::Object(y)) if x.len() == y.len() => {
            for (k, v) in x {
                differs(v, &y[k], &format!("{at}/{k}"));
            }
        }
        _ => assert!(same(a, b), "{at}:\n rust   {a}\n python {b}"),
    }
}

fn clean((name, mut f): Msg) -> Value {
    if f.get("remainSeconds").is_some() {
        f["remainSeconds"] = Value::Null;
    }
    json!([name, f])
}

fn msgs(all: Vec<Msg>) -> Value {
    all.into_iter().map(clean).collect()
}

fn profile(before: &Value) -> Profile {
    let mut d =
        json!({"pilot": {"factionId": 2}, "ship": {"hitMax": 100_000, "hitPoints": 100_000}});
    for (k, v) in before.as_object().unwrap() {
        if !v.is_null() {
            d[k] = v.clone();
        }
    }
    Profile::from_value("x.json", d)
}

/// Nothing written and an empty part are the same.
fn kept(p: &Profile) -> Value {
    json!({"pve": p.d["pve"], "passes": p.d["passes"], "other_items": p.d["other_items"]})
}

/// The acts as the fixture's events.
fn play(acts: Vec<Act>, alive: &mut BTreeMap<u64, Foe>) -> Vec<Value> {
    let mut out = Vec::new();
    for act in acts {
        out.push(match act {
            Act::Send(m) => {
                out.extend(m.into_iter().map(|m| json!(["send", clean(m)])));
                continue;
            }
            Act::Log(s) => json!(["log", s]),
            Act::Spawn(s) => {
                assert!(s.scale.is_none() && s.lair.is_none());
                let at = (s.at.0.trunc(), s.at.1.trunc());
                let foe = Foe {
                    hp: 1,
                    at,
                    last_hit: 0.0,
                    engaged: true,
                };
                alive.insert(s.unit, foe);
                json!(["spawn", s.unit, s.tip, at.0, at.1])
            }
            Act::Guard(..) => panic!("nobody stands by in the arenas"),
            Act::AddPortal(g) => json!(["add", g]),
            Act::Grant(loot, n) => json!(["got", loot, n]),
            Act::Missile(u, n) => json!(["got", format!("missile {u}"), n]),
        });
    }
    out
}

#[test]
fn every_difficulty_won_and_lost() {
    let d = load();
    let runs = list(&d.fx["runs"]);
    assert_eq!(runs.len(), 35);
    let mut missiles = 0;
    for r in runs {
        let name = format!("{} {} (seed {})", r["which"], r["ask"], r["seed"]);
        let mut p = profile(&r["before"]);
        let now = r["now"].as_f64().unwrap();
        let lines = RefCell::new(Vec::new());
        let log = |s: &str| lines.borrow_mut().push(json!(s));
        let ask = match r["which"].as_str() {
            Some("voyagers") => "VoyagersGateEnterRequest",
            _ => "TrinityTrialsGateEnterRequest",
        };
        let visit = d
            .arena
            .enter(ask, &mut p, &r["ask"], "X-8", &d.settings, now, &log);
        let mut visit = visit.unwrap_or_else(|m| panic!("{name}: {m:?}"));
        assert_eq!(json!(lines.into_inner()), r["entry"], "{name}");
        assert_eq!(json!(visit.map), r["map"], "{name}");
        let (w, h) = d.links.map_size(visit.map);
        let ctx = d.ctx();
        let mut rng = Random::new(r["seed"].as_i64().unwrap());
        let mut run = Run::new(&ctx, (w as f64, h as f64), 0, 4.0, now);
        let mut view = View::default();
        // the fixture leaves the steps without any event out
        for s in list(&r["steps"]) {
            view.now = s[0].as_f64().unwrap();
            view.ship = (s[1][0].as_f64().unwrap(), s[1][1].as_f64().unwrap());
            for u in list(&s[3]) {
                view.alive.remove(&u.as_u64().unwrap()).unwrap();
            }
            for u in list(&s[4]) {
                view.alive.get_mut(&u.as_u64().unwrap()).unwrap().last_hit = view.now;
            }
            for n in list(&s[6]) {
                let at = (n[1].as_f64().unwrap(), n[2].as_f64().unwrap());
                view.alive.get_mut(&n[0].as_u64().unwrap()).unwrap().at = at;
            }
            let mut acts = Vec::new();
            if s[2] == "die" {
                view.dead = true;
                let tips = BTreeMap::new();
                let mut stage = Stage {
                    ctx: &ctx,
                    p: &mut p,
                    rng: &mut rng,
                    view: &view,
                    size: (0.0, 0.0),
                    tips: &tips,
                    acts: Vec::new(),
                };
                assert_eq!(run.on_death(&mut visit, &mut stage), Some(0));
                acts = stage.acts;
            }
            acts.extend(run.tick(&mut visit, &ctx, &mut p, &mut rng, &view));
            missiles += acts
                .iter()
                .filter(|a| matches!(a, Act::Missile(..)))
                .count();
            let got = play(acts, &mut view.alive);
            differs(&json!(got), &s[5], &format!("{name} at {}", s[0]));
        }
        assert!(matches!(run.phase, Phase::Hold | Phase::Dead), "{name}");
        let after = kept(&p);
        assert!(
            same(&after, &r["after"]),
            "{name}:\n rust   {after}\n python {}",
            r["after"]
        );
    }
    assert!(missiles > 20, "Voidmare fired {missiles} times");
}

#[test]
fn windows_entries_and_the_os_module() {
    let d = load();
    let (mut entered, mut levels) = (0, 0);
    for (i, a) in list(&d.fx["asks"]).iter().enumerate() {
        let mut p = profile(&a["before"]);
        let now = a["now"].as_f64().unwrap();
        let entry = a["entry"].as_str().unwrap();
        let lines = RefCell::new(Vec::new());
        let log = |s: &str| lines.borrow_mut().push(json!(s));
        d.passes.os_level(&mut p, now, &log);
        let (which, ask) = match a["which"].as_str() {
            Some("voyagers") => (Which::Voyagers, "VoyagersGateEnterRequest"),
            _ => (Which::Trinity, "TrinityTrialsGateEnterRequest"),
        };
        let window = clean(d.arena.window(which, &mut p, entry, &d.settings, now));
        assert!(
            same(&window, &a["window"]),
            "{i}: {window}\n python {}",
            a["window"]
        );
        let got = d
            .arena
            .enter(ask, &mut p, &a["ask"], entry, &d.settings, now, &log);
        match got {
            Ok(v) => {
                entered += 1;
                assert_eq!(json!(v.map), a["dest"], "{i}");
            }
            Err(m) => assert!(same(&msgs(m), &a["msgs"]), "{i}: {}", a["msgs"]),
        }
        if !a["level"].is_null() {
            levels += 1;
            let m = d
                .passes
                .drop_level(&d.shop, "", &Value::Null, &mut p, now, &log);
            let m = msgs(m);
            assert!(same(&m, &a["level"]), "{i}: {m}\n python {}", a["level"]);
        }
        assert_eq!(json!(lines.into_inner()), a["log"], "{i}");
        let after = kept(&p);
        assert!(
            same(&after, &a["after"]),
            "{i}:\n rust   {after}\n python {}",
            a["after"]
        );
    }
    assert!(entered > 50 && levels > 100, "{entered} {levels}");
}
