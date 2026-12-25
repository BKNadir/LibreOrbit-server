//! The Eternal Black Light against OpenOrbit's `ebl.py` and `pve_common.Run` (`tests/data/ebl_run.json`, written by
//! `tools/mode_diff/gen_ebl_fixture.py`): runs over several rooms with the same seed, the boosters, the death's reward, the CPU.

mod common;

use common::differs;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::bundles::Msg;
use lo_game::ebl::{self, Ebl};
use lo_game::gates::Gates;
use lo_game::map_links::MapLinks;
use lo_game::mode_passes::ModePasses;
use lo_game::mode_run::{Act, Ctx, Foe, Phase, Run, Stage, View};
use lo_game::rankings::Rankings;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn clean((name, mut f): Msg) -> Value {
    if name == "EternalBlacklightRankingEventInfoCommand" {
        let info = &mut f["rankInfoCommand"];
        let mut rows: Vec<&mut Value> = Vec::new();
        let Value::Object(info) = info else { panic!() };
        for (k, v) in info.iter_mut() {
            match k.as_str() {
                "topRankers" => rows.extend(v.as_array_mut().unwrap()),
                "myRank" => rows.push(v),
                _ => {}
            }
        }
        for r in rows {
            r["lastUpdateTime"] = json!(r["lastUpdateTime"] != "");
        }
    }
    json!([name, f])
}

fn profile(before: &Value, level: i64) -> Profile {
    let mut d = json!({"pilot": {"factionId": 2, "userName": "Tester", "level": level}, "position": {"mapId": 1}});
    for (k, v) in before.as_object().unwrap() {
        if !v.is_null() {
            d[k] = v.clone();
        }
    }
    Profile::from_value("x.json", d)
}

fn kept(p: &Profile) -> Value {
    json!({"pve": p.d["pve"], "monthly": p.d["monthly"], "ammunition": p.d["ammunition"]})
}

/// The acts as the fixture's events.
fn play(acts: Vec<Act>, alive: &mut BTreeMap<u64, Foe>, kinds: &Map<String, Value>) -> Value {
    let mut out = Vec::new();
    for act in acts {
        out.push(match act {
            Act::Send(m) => {
                out.extend(m.into_iter().map(|m| json!(["send", clean(m)])));
                continue;
            }
            Act::Log(s) => json!(["log", s]),
            Act::Spawn(s) => {
                let at = (s.at.0.trunc(), s.at.1.trunc());
                let mut d = kinds[&s.tip].clone();
                s.scale.unwrap().apply(&mut d);
                let hp = d["hp"].as_i64().unwrap();
                let foe = Foe {
                    hp,
                    at,
                    last_hit: 0.0,
                    engaged: true,
                    ..Foe::default()
                };
                alive.insert(s.unit, foe);
                let cargo = d.get("cargo").cloned().unwrap_or(json!({}));
                json!([
                    "spawn",
                    s.unit,
                    s.tip,
                    at.0,
                    at.1,
                    hp,
                    d["shield"],
                    d["damage"],
                    d["reward"],
                    cargo
                ])
            }
            Act::AddPortal(g) => json!(["add", g]),
            Act::Prize(loot, n) => json!(["got", loot, n]),
            Act::Stats => json!(["got", "stats", 0]),
            _ => panic!("not in this mode"),
        });
    }
    json!(out)
}

#[test]
fn rooms_checkpoints_and_the_single_life() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = GameData::new(here.join("../../data"), None);
    let fx = std::fs::read_to_string(here.join("tests/data/ebl_run.json")).unwrap();
    let fx: Value = serde_json::from_str(&fx).unwrap();
    let modes = data.raw("pve_modes.json").unwrap();
    let ebl = Ebl::load(&data).unwrap();
    let ranks = Rankings::load(&data).unwrap();
    let (gates, links) = (Gates::load(&data).unwrap(), MapLinks::load(&data).unwrap());
    let passes = ModePasses::load(&data).unwrap();
    let settings = Settings::unbound();
    let kinds = modes["kinds"].as_object().unwrap();
    let ctx = Ctx {
        gates: &gates,
        settings: &settings,
        links: &links,
        passes: &passes,
        kinds,
        hangar: &common::Dock,
    };
    let runs = list(&fx["runs"]);
    assert_eq!(runs.len(), 11);
    for (n, r) in runs.iter().enumerate() {
        let mut p = profile(&r["before"], 20);
        let mut rng = Random::new(r["seed"].as_i64().unwrap());
        for (l, leg) in list(&r["legs"]).iter().enumerate() {
            let name = format!("run {n}, room {l}");
            let now = leg["now"].as_f64().unwrap();
            let lines = RefCell::new(Vec::new());
            let log = |s: &str| lines.borrow_mut().push(json!(s));
            let map = ebl.gate_jump(&mut p, now, &log);
            assert_eq!(json!(lines.take()), leg["entry"], "{name}");
            assert_eq!(json!(map), leg["map"], "{name}");
            let (w, h) = links.map_size(map);
            let size = (w as f64, h as f64);
            let mut view = View::default();
            let a = ebl.arrive(&ranks, &p, map, size, now);
            let first = play(a.acts, &mut view.alive, kinds);
            differs(&first, &leg["first"], &format!("{name}, arrival"));
            let mut visit = a.visit.expect("waves");
            let mut run = Run::new(&ctx, size, 0, (6.0, 2.0), now);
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
                let got = play(acts, &mut view.alive, kinds);
                differs(&got, &s[3], &format!("{name} at {}", s[0]));
            }
            assert!(matches!(run.phase, Phase::Hold | Phase::Dead), "{name}");
            for pick in list(&leg["picks"]) {
                let f = json!({"choosenOption": pick[0]});
                let (chosen, m) = ebl.choose(&mut p, &mut rng, &f, &log);
                let mut msgs = vec![clean(m)];
                if chosen {
                    msgs.insert(0, json!(["got", "stats", 0]));
                }
                differs(&json!(msgs), &pick[1], &format!("{name}, booster"));
                let said: Vec<Value> = lines.take().iter().map(|l| json!(["log", l])).collect();
                differs(&json!(said), &pick[2], &format!("{name}, booster"));
                p.d["position"]["mapId"] = json!(map);
                let mut mods = ebl::mods(&modes["ebl"], &p);
                mods.sort_by(|a, b| a.0.cmp(&b.0));
                differs(&json!(mods), &pick[3], &format!("{name}, bonuses"));
                p.d["position"]["mapId"] = json!(1);
                assert!(ebl::mods(&modes["ebl"], &p).is_empty());
            }
            let a = ebl.arrive(&ranks, &p, map, size, view.now);
            assert!(a.visit.is_none(), "{name}");
            let again = play(a.acts, &mut view.alive, kinds);
            differs(&again, &leg["again"], &format!("{name}, back again"));
        }
        differs(&kept(&p), &r["after"], &format!("run {n}, the save"));
        let feats: Vec<Value> = p.pending.iter().map(|(k, f)| json!([k, f])).collect();
        differs(
            &json!(feats),
            &r["feats"],
            &format!("run {n}, achievements"),
        );
        let titles = list(&p.d["achievements"]["titles"]);
        differs(&json!(titles), &r["titles"], &format!("run {n}, titles"));
    }
    let mut opened = 0;
    for (n, c) in list(&fx["cpus"]).iter().enumerate() {
        let mut p = profile(&c["before"], c["level"].as_i64().unwrap());
        let map = c["map"].as_i64().unwrap();
        let lines = RefCell::new(Vec::new());
        let log = |s: &str| lines.borrow_mut().push(json!(s));
        let msgs = ebl.use_cpu(&links, &settings, &mut p, map, &log);
        opened += i32::from(msgs.is_some());
        let msgs = msgs.map(|m| m.into_iter().map(clean).collect::<Vec<_>>());
        differs(&json!(msgs), &c["msgs"], &format!("CPU {n}"));
        differs(&json!(lines.take()), &c["log"], &format!("CPU {n}, log"));
        let portals = json!(ebl.portals(&links, &p, map));
        differs(&portals, &c["portals"], &format!("CPU {n}, portals"));
        differs(&kept(&p), &c["after"], &format!("CPU {n}, the save"));
    }
    assert!(opened > 10, "{opened}");
}
