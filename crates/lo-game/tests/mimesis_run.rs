//! Mimesis Mutiny against OpenOrbit's `mimesis.py` (`tests/data/mimesis_run.json`, written by `tools/mode_diff/gen_mimesis_fixture.py`): whole
//! escorts with the same seed (won, too late, the freighter lost, left under way), then the portal, the window and the seconds between.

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
use lo_game::mimesis::{Clock, Mimesis, Pilot};
use lo_game::mode_passes::ModePasses;
use lo_game::mode_run::{Act, Ctx, Foe, Mode, Run, View};
use lo_game::rankings::Rankings;
use lo_game::world::WorldData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::path::Path;
use std::sync::Arc;

type Point = (f64, f64);
type About<'a> = (&'a Map<String, Value>, &'a ItemData);

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn time(v: &Value) -> f64 {
    let t = NaiveDateTime::parse_from_str(v.as_str().unwrap(), "%Y-%m-%dT%H:%M:%S%.f").unwrap();
    lo_core::pytime::timestamp(t)
}

fn profile(faction: &Value, before: &Value) -> Profile {
    let mut d = json!({"pilot": {"factionId": faction}, "position": {"mapId": 5}});
    for (k, v) in before.as_object().unwrap() {
        if !v.is_null() {
            d[k] = v.clone();
        }
    }
    Profile::from_value("x.json", d)
}

fn kept(p: &Profile) -> Value {
    let mut m = p.d["mimesis"].clone();
    if m["period"].is_number() {
        m["period"] = json!(true);
    }
    let other = p.d["other_items"].clone();
    json!({"mimesis": m, "other_items": if other.is_null() { json!({}) } else { other }})
}

fn feats(p: &Profile) -> Value {
    let titles = list(&p.d["achievements"]["titles"]).iter();
    let done = p.pending.iter().map(|(k, f)| json!([k, f]));
    titles
        .map(|t| json!(["title", t]))
        .chain(done)
        .collect::<Vec<_>>()
        .into()
}

/// The map: the freighter on its way, the aliens.
#[derive(Default)]
struct Space {
    from: Point,
    to: Point,
    start: f64,
    end: f64,
    view: View,
}

impl Space {
    fn ship(&self) -> Point {
        let now = self.view.now;
        if now >= self.end {
            return self.to;
        }
        let f = (now - self.start) / (self.end - self.start);
        let on = |a: f64, b: f64| a + (b - a) * f;
        (on(self.from.0, self.to.0), on(self.from.1, self.to.1))
    }

    fn rest(&mut self, at: Point) {
        (self.from, self.to, self.end) = (at, at, 0.0);
    }

    /// The acts as the fixture's events: the log, the rest.
    fn play(&mut self, acts: Vec<Act>, p: &Profile, about: &About) -> Value {
        let (kinds, items) = about;
        let (mut logs, mut out) = (Vec::new(), Vec::new());
        for act in acts {
            out.push(match act {
                Act::Send(msgs) => {
                    for (name, mut f) in msgs {
                        if f.get("playerRankRanges").is_some() {
                            f["playerRankRanges"] = Value::Null;
                        }
                        out.push(json!(["send", [name, f]]));
                    }
                    continue;
                }
                Act::Log(s) => {
                    logs.push(s);
                    continue;
                }
                Act::Line(key) => json!(["send", items.legacy(&format!("0|A|STM|{key}"))]),
                Act::Spawn(s) => {
                    let mut d = kinds[&s.tip].clone();
                    s.scale.unwrap().apply(&mut d);
                    let foe = Foe {
                        hp: 1,
                        at: s.at,
                        last_hit: 0.0,
                        engaged: true,
                        ..Foe::default()
                    };
                    self.view.alive.insert(s.unit, foe);
                    let at = (s.at.0 as i64, s.at.1 as i64);
                    let n = (s.unit & 0xffff_ffff) + 1;
                    json!([
                        "spawn",
                        n,
                        s.tip,
                        at.0,
                        at.1,
                        d["hp"],
                        d["shield"],
                        d["damage"]
                    ])
                }
                Act::AddPortal(g) => json!(["add", g]),
                Act::Prize(loot, n) => json!(["got", {"loot": loot, "n": n}]),
                Act::Resource(loot, n) => {
                    let total = p.resource(&loot);
                    json!(["send", ["res", {"loot": loot, "total": total, "n": n}]])
                }
                Act::Money => json!(["send", ["money", {}]]),
                Act::Home(_, sec) => json!(["home", sec]),
                Act::Ally(_, at, hp, _) => {
                    self.rest(at);
                    (self.view.ally, self.view.ally_hp) = (Some(at), hp);
                    continue;
                }
                Act::AllyMove(to, speed) => {
                    let from = self.ship();
                    let sec = (to.0 - from.0).hypot(to.1 - from.1) / speed;
                    (self.from, self.to) = (from, to);
                    (self.start, self.end) = (self.view.now, self.view.now + sec * 1.05);
                    json!(["moves", to.0 as i64, to.1 as i64])
                }
                Act::AllyStop(at) => {
                    self.rest(at);
                    json!(["stops", at.0 as i64, at.1 as i64])
                }
                Act::AllyBoom => {
                    self.view.ally = None;
                    json!(["boom"])
                }
                Act::Clear if self.view.alive.is_empty() => continue,
                Act::Clear => {
                    let all = std::mem::take(&mut self.view.alive).into_keys();
                    let ids: Vec<u64> = all.map(|u| (u & 0xffff_ffff) + 1).collect();
                    json!(["clear", ids])
                }
                _ => panic!("not in this mode"),
            });
        }
        json!([logs, out])
    }
}

#[test]
fn escorts_and_the_portal() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = GameData::new(here.join("../../data"), None);
    let fx = std::fs::read_to_string(here.join("tests/data/mimesis_run.json")).unwrap();
    let fx: Value = serde_json::from_str(&fx).unwrap();
    let m = Arc::new(Mimesis::load(&data).unwrap());
    let world = WorldData::load(&data).unwrap();
    let kinds = world.cfg["types"].as_object().unwrap();
    let items = ItemData::load(&data).unwrap();
    let about: About = (kinds, &items);
    let (gates, links) = (Gates::load(&data).unwrap(), MapLinks::load(&data).unwrap());
    let passes = ModePasses::load(&data).unwrap();
    let ranks = Rankings::load(&data).unwrap();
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

    for (n, r) in list(&fx["runs"]).iter().enumerate() {
        let name = format!("escort {n} ({})", r["end"]);
        let always = r["always"] == true;
        let set = if always { &open } else { &settings };
        let mut p = profile(&r["faction"], &r["before"]);
        let mut rng = Random::new(r["seed"].as_i64().unwrap());
        let (mut clock, mut s) = (Clock::default(), Space::default());
        s.view.now = time(&r["start"]);
        let (acts, to) = m.enter(&mut p, &cal, &links, always, &mut clock, s.view.now);
        let (map, at) = to.expect("open");
        let door = s.play(acts, &p, &about);
        differs(&door, &r["door"], &format!("{name}, the portal"));
        differs(&json!([map, at]), &json!([r["map"], r["at"]]), &name);
        let hits: Vec<i64> = list(&r["hits"]).iter().filter_map(Value::as_i64).collect();
        let power = m.power(&hits);
        let now = s.view.now;
        let world = (&cal, &links, &ranks, set);
        let came = m.arrive(&mut p, &mut rng, kinds, world, map, &mut clock, power, now);
        let (acts, mut visit) = came.expect("an escort");
        let first = s.play(acts, &p, &about);
        differs(&json!(s.view.ally_hp), &r["hp"], &name);
        differs(&first, &r["first"], &format!("{name}, arrival"));
        let (w, h) = links.map_size(map);
        let mut run = Run::new(&ctx, (w as f64, h as f64), 0, (0.0, 0.0), now);
        for step in list(&r["steps"]) {
            let at = format!("{name} at {}", step[0]);
            s.view.now = time(&step[0]);
            let f = |i: usize| step[1][i].as_f64().unwrap();
            (s.view.ship, s.view.dead) = ((f(0), f(1)), step[1][2] == true);
            let mut acts = Vec::new();
            let boom = s.view.ally.is_some() && list(&step[4][1]).iter().any(|e| e[0] == "boom");
            for u in list(&step[3]) {
                let unit = u.as_u64().unwrap() - 1 + (1 << 32);
                s.view.alive.remove(&unit).unwrap();
                // the aliens' types by their number
                let tip = list(&r["first"][1])
                    .iter()
                    .chain(list(&r["steps"]).iter().flat_map(|s| list(&s[4][1])))
                    .find(|e| e[0] == "spawn" && e[1] == *u);
                let tip = tip.unwrap()[2].as_str().unwrap();
                // after the explosion that ends the run, a kill counts for nothing
                if !boom {
                    acts.extend(visit.kill(
                        tip,
                        (0.0, 0.0),
                        &mut p,
                        &mut rng,
                        &settings,
                        s.view.now,
                    ));
                }
            }
            if step[2] == "lost" {
                s.view.ally = None;
            } else if step[2] == "hurt" {
                s.view.ally_hp = (s.view.ally_hp as f64 * 0.97) as i64;
            }
            s.view.ally = s.view.ally.map(|_| s.ship());
            let mut got = s.play(acts, &p, &about);
            let acts = run.tick(&mut visit, &ctx, &mut p, &mut rng, &s.view);
            let more = s.play(acts, &p, &about);
            for i in 0..2 {
                got[i]
                    .as_array_mut()
                    .unwrap()
                    .extend(list(&more[i]).iter().cloned());
            }
            differs(&got, &step[4], &at);
            for q in list(&step[5]) {
                let spot = (q[0].as_f64().unwrap(), q[1].as_f64().unwrap());
                let ally = s.view.ally.map(|_| s.ship());
                differs(
                    &json!(visit.safe(spot, ally)),
                    &q[2],
                    &format!("{at}, radiation at {spot:?}"),
                );
            }
        }
        let acts = visit.leave(&mut p, s.view.now);
        let left = s.play(acts, &p, &about);
        differs(&left, &r["left"], &format!("{name}, left"));
        differs(&kept(&p), &r["after"], &format!("{name}, the save"));
        differs(&feats(&p), &r["feats"], &name);
    }

    for (n, a) in list(&fx["asks"]).iter().enumerate() {
        let what = a["what"].as_str().unwrap();
        let name = format!("request {n} ({what} on {})", a["now"]);
        let always = a["always"] == true;
        let set = if always { &open } else { &settings };
        let mut before = a["before"].clone();
        if before["mimesis"].is_object() {
            before["mimesis"]["period"] = json!(time(&fx["base"]));
        }
        let mut p = profile(&a["faction"], &before);
        let (mut clock, mut s, now) = (Clock::default(), Space::default(), time(&a["now"]));
        let mut logs = Vec::new();
        let events = match what {
            "door" => {
                let (acts, to) = m.enter(&mut p, &cal, &links, always, &mut clock, now);
                let to = to.map_or(Value::Null, |t| json!(t));
                differs(&to, &a["to"], &name);
                s.play(acts, &p, &about)
            }
            "info" => {
                let inside = a["inside"][0] == true;
                let info = m.info_cmd(&mut p, &ranks, set, inside, now);
                s.play(vec![Act::Send(vec![info])], &p, &about)
            }
            _ => {
                for f in list(&a["flight"]) {
                    let pilot = Pilot {
                        at: (f[1].as_f64().unwrap(), 700.0),
                        radiation: f[2] == true,
                        dead: f[3] == true,
                    };
                    let run = (false, false);
                    let now = time(&f[0]);
                    let acts = m.tick(&mut p, &cal, &ranks, set, &mut clock, &pilot, run, now);
                    let got = s.play(acts, &p, &about);
                    logs.extend(list(&got[0]).iter().cloned());
                    differs(&got[1], &f[4][1], &format!("{name}, second {}", f[0]));
                }
                json!([[], []])
            }
        };
        differs(&events, &a["events"], &name);
        differs(&json!(logs), &a["log"], &name);
        differs(&kept(&p), &a["after"], &format!("{name}, the save"));
        differs(&feats(&p), &a["feats"], &name);
    }
}
