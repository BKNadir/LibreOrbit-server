//! Astral Ascension against OpenOrbit's `astral.py` and `pve_common.Run` (`tests/data/astral_run.json`, written by
//! `tools/mode_diff/gen_astral_fixture.py`): whole runs with the same seed, the rewards, the equipment, the end; and the CPU.

mod common;

use common::{Dock, differs};
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::astral::{Astral, Pilot};
use lo_game::gates::Gates;
use lo_game::items::ItemData;
use lo_game::map_links::MapLinks;
use lo_game::mode_passes::ModePasses;
use lo_game::mode_run::{Act, Ctx, Foe, Phase, Run, Stage, View};
use lo_game::rankings::Rankings;
use lo_game::world::WorldData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

const KEPT: [&str; 12] = [
    "pve",
    "monthly",
    "ships",
    "active_ship",
    "items",
    "upgrade_level",
    "drones",
    "ammunition",
    "selected",
    "next_ship",
    "next_hangar",
    "next_id",
];

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn profile(fx: &Value, before: &Value) -> Profile {
    let mut d = json!({"pilot": {"factionId": 2, "userName": "Tester", "level": 20, "userId": 77}, "position": {"mapId": 1}});
    for (k, v) in before.as_object().unwrap() {
        if !v.is_null() {
            d[k] = v.clone();
        }
    }
    let mut p = Profile::from_value("x.json", d);
    p.d["ship"] = fx["ship"].clone();
    p
}

/// What the fixture keeps of the save; the generator's fields only.
fn kept(p: &Profile) -> Value {
    let mut d: Map<String, Value> = Map::new();
    for k in KEPT {
        d.insert(k.into(), p.d.get(k).cloned().unwrap_or(Value::Null));
    }
    let r = &mut d["pve"]["astral"]["run"];
    if r["inside"] == true {
        r["rented"] = Value::Null;
    }
    Value::Object(d)
}

/// The state read without being written: absent, empty and null are the same.
fn trimmed(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let all = m.iter().map(|(k, v)| (k.clone(), trimmed(v)));
            Value::Object(all.filter(|(_, v)| !v.is_null()).collect())
        }
        Value::Array(a) => a.iter().map(trimmed).collect(),
        _ => v.clone(),
    }
}

struct Table {
    astral: Arc<Astral>,
    ranks: Rankings,
    kinds: Map<String, Value>,
}

impl Table {
    /// The acts as the fixture's events.
    fn play(
        &self,
        acts: Vec<Act>,
        p: &mut Profile,
        now: f64,
        alive: &mut BTreeMap<u64, Foe>,
    ) -> Value {
        let mut out = Vec::new();
        for act in acts {
            out.push(match act {
                Act::Send(m) => {
                    out.extend(m.into_iter().map(|m| json!(["send", m])));
                    continue;
                }
                Act::Astral(w) => json!(["send", self.astral.window(w, p, &self.ranks, now)]),
                Act::Log(s) => json!(["log", s]),
                Act::Spawn(s) => {
                    let at = (s.at.0 as i64, s.at.1 as i64);
                    let mut d = self.kinds[&s.tip].clone();
                    s.scale.unwrap().apply(&mut d);
                    let foe = Foe {
                        hp: d["hp"].as_i64().unwrap(),
                        at: (at.0 as f64, at.1 as f64),
                        last_hit: 0.0,
                        engaged: true,
                        ..Foe::default()
                    };
                    alive.insert(s.unit, foe);
                    json!([
                        "spawn",
                        s.unit,
                        s.tip,
                        at.0,
                        at.1,
                        d["hp"],
                        d["shield"],
                        d["damage"],
                        d["reward"]
                    ])
                }
                Act::AddPortal(g) => json!(["add", g]),
                Act::Grant(loot, n) | Act::Prize(loot, n) => json!(["got", loot, n]),
                Act::Stats => json!(["got", "stats", 0]),
                _ => panic!("not in this mode"),
            });
        }
        json!(out)
    }
}

/// OpenOrbit's log lines of the end come before its messages, the gains among them.
fn expected(events: &Value) -> Value {
    list(events)
        .iter()
        .map(|e| {
            if e[0] == "send" && e[1][0] == "got" {
                e[1].clone()
            } else {
                e.clone()
            }
        })
        .collect()
}

#[test]
fn whole_runs_with_the_rented_ship() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = GameData::new(here.join("../../data"), None);
    let fx = std::fs::read_to_string(here.join("tests/data/astral_run.json")).unwrap();
    let fx: Value = serde_json::from_str(&fx).unwrap();
    let astral = Arc::new(Astral::load(&data).unwrap());
    let items = ItemData::load(&data).unwrap();
    let world = WorldData::load(&data).unwrap();
    let table = Table {
        astral: astral.clone(),
        ranks: Rankings::load(&data).unwrap(),
        kinds: world.cfg["types"].as_object().unwrap().clone(),
    };
    let (gates, links) = (Gates::load(&data).unwrap(), MapLinks::load(&data).unwrap());
    let passes = ModePasses::load(&data).unwrap();
    let settings = Settings::unbound();
    let ctx = Ctx {
        gates: &gates,
        settings: &settings,
        links: &links,
        passes: &passes,
        kinds: &table.kinds,
        hangar: &Dock,
    };
    let lines = RefCell::new(Vec::new());
    let log = |s: &str| lines.borrow_mut().push(json!(s));
    for (n, r) in list(&fx["runs"]).iter().enumerate() {
        let mut p = profile(&fx, &r["before"]);
        let mut rng = Random::new(r["seed"].as_i64().unwrap());
        for (l, leg) in list(&r["legs"]).iter().enumerate() {
            let name = format!("run {n}, visit {l}");
            let now = leg["now"].as_f64().unwrap();
            let mut who = Pilot {
                hangar: &Dock,
                p: &mut p,
                rng: &mut rng,
                now,
            };
            let map = match leg["way"][0].as_str().unwrap() {
                "choose" => {
                    let window = astral.gate_jump(&mut who, &items, &log).unwrap_err();
                    differs(
                        &json!([[window]]),
                        &leg["windows"],
                        &format!("{name}, ships"),
                    );
                    let f = json!({"loadoutId": leg["way"][1]});
                    astral.select_ship(&mut who, &f, &log).unwrap()
                }
                "gate" => astral.choose_gate(who.p, leg["way"][1].as_object().unwrap(), &log),
                _ => {
                    astral.leaving(&mut who, &log);
                    let own = trimmed(&kept(who.p));
                    differs(
                        &own,
                        &trimmed(&leg["windows"][0]),
                        &format!("{name}, outside"),
                    );
                    astral.gate_jump(&mut who, &items, &log).unwrap()
                }
            };
            assert_eq!(json!(map), leg["map"], "{name}");
            differs(&json!(lines.take()), &leg["entry"], &format!("{name}, log"));
            let (w, h) = links.map_size(map);
            let size = (w as f64, h as f64);
            let mut view = View::default();
            let a = astral.arrive(&mut who, size);
            let first = table.play(a.acts, &mut p, now, &mut view.alive);
            differs(&first, &leg["first"], &format!("{name}, arrival"));
            let mut visit = a.visit.expect("a rift");
            let mut run = Run::new(&ctx, size, 0, (6.0, 3.0), now);
            if a.cleared {
                run.phase = Phase::Hold;
            }
            view.ship = ((w / 3) as f64, (h / 3) as f64);
            for s in list(&leg["steps"]) {
                view.now = s[0].as_f64().unwrap();
                for u in list(&s[2]) {
                    view.alive.remove(&u.as_u64().unwrap()).unwrap();
                }
                p.d["ship"]["hitPoints"] = s[3].clone();
                let mut acts = Vec::new();
                if s[1] == "die" {
                    view.dead = true;
                    let tips = BTreeMap::new();
                    let mut stage = Stage {
                        ctx: &ctx,
                        p: &mut p,
                        rng: &mut rng,
                        view: &view,
                        size,
                        tips: &tips,
                        acts: Vec::new(),
                        over: false,
                    };
                    assert_eq!(run.on_death(&mut visit, &mut stage), Some(0));
                    acts = stage.acts;
                }
                acts.extend(run.tick(&mut visit, &ctx, &mut p, &mut rng, &view));
                let got = table.play(acts, &mut p, view.now, &mut view.alive);
                differs(&got, &expected(&s[4]), &format!("{name} at {}", s[0]));
                differs(&p.d["ship"]["hitPoints"], &s[5], &format!("{name}, hull"));
            }
            assert!(matches!(run.phase, Phase::Hold | Phase::Dead), "{name}");
            differs(
                &trimmed(&kept(&p)),
                &trimmed(&leg["after"]),
                &format!("{name}, the save"),
            );
            for ask in list(&leg["asks"]) {
                let acts = if ask[0] == "reward" {
                    let mut who = Pilot {
                        hangar: &Dock,
                        p: &mut p,
                        rng: &mut rng,
                        now: view.now,
                    };
                    astral.select_reward(&mut who, &items, &ask[1], size)
                } else {
                    astral.change_equipment(&mut p, &items, &ask[1])
                };
                let got = table.play(acts, &mut p, view.now, &mut view.alive);
                differs(&got, &ask[2], &format!("{name}, {}", ask[1]));
            }
            if !leg["last"].is_null() {
                differs(
                    &trimmed(&kept(&p)),
                    &trimmed(&leg["last"]),
                    &format!("{name}, the save later"),
                );
            }
        }
        differs(
            &trimmed(&kept(&p)),
            &trimmed(&r["after"]),
            &format!("run {n}, the save"),
        );
        let feats: Vec<Value> = p.pending.iter().map(|(k, f)| json!([k, f])).collect();
        differs(
            &json!(feats),
            &r["feats"],
            &format!("run {n}, achievements"),
        );
    }
    let mut opened = 0;
    for (n, c) in list(&fx["cpus"]).iter().enumerate() {
        let mut p = profile(&fx, &c["before"]);
        let map = c["map"].as_i64().unwrap();
        let msgs = astral.use_cpu(&links, &settings, &mut p, map, &log);
        opened += i32::from(msgs.is_some());
        differs(&json!(msgs), &c["msgs"], &format!("CPU {n}"));
        differs(&json!(lines.take()), &c["log"], &format!("CPU {n}, log"));
        differs(
            &json!(astral.portals(&links, &p, map)),
            &c["portals"],
            &format!("CPU {n}, portals"),
        );
        let mut rng = Random::new(1);
        let mut who = Pilot {
            hangar: &Dock,
            p: &mut p,
            rng: &mut rng,
            now: 0.0,
        };
        assert!(
            astral
                .select_ship(&mut who, &json!({"loadoutId": "rl_none"}), &log)
                .is_err()
        );
        let none = astral.select_reward(&mut who, &items, &json!({"lootId": "x"}), (0.0, 0.0));
        assert!(none.is_empty());
        differs(
            &trimmed(&kept(&p)),
            &trimmed(&c["after"]),
            &format!("CPU {n}, the save"),
        );
    }
    assert!(opened > 5, "{opened}");
}
