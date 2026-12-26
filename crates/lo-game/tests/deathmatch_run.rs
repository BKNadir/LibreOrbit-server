//! Team Deathmatch against OpenOrbit's `team_deathmatch.py` (`tests/data/deathmatch_run.json`, written by
//! `tools/mode_diff/gen_deathmatch_fixture.py`): the lobby over the bots' matches, then whole matches with the same seed.

#[allow(dead_code)]
mod common;

use common::differs;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::deathmatch::{Deathmatch, Match, Outcome, Pilot, Row, Rows, Step};
use lo_game::event_calendar::EventCalendar;
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn pilot(company: &Value, level: i64) -> Profile {
    let d = json!({
        "pilot": {"userId": 7, "userName": "Pilot", "factionId": company, "level": level},
        "tdm": {"period": "now", "overall": {"1": 4, "2": 0, "3": 9}, "matches": {}, "settled": null},
    });
    Profile::from_value("x.json", d)
}

fn sides(v: &Value) -> HashMap<i64, i64> {
    let all = v.as_object().into_iter().flatten();
    all.map(|(k, n)| (k.parse().unwrap(), int(n))).collect()
}

fn rows(v: &Value) -> Rows {
    let row = |r: &Value| Row {
        running: r["state"] == 1,
        start: num(&r["start"]),
        end: num(&r["end"]),
        queue: sides(&r["queue"]),
        size: sides(&r["size"]),
        points: sides(&r["points"]),
    };
    let all = list(v).iter();
    all.map(|r| ((int(&r[0]), int(&r[1])), row(&r[2])))
        .collect()
}

/// What the session makes of the match's steps.
struct Table<'a> {
    rules: &'a Deathmatch,
    m: Match,
    p: Profile,
    rng: Random,
    feats: i64,
}

impl Table<'_> {
    fn tick(&mut self, now: f64) -> Vec<Value> {
        let mut out = Vec::new();
        for step in self.m.tick(now) {
            match step {
                Step::Say(key) => {
                    out.push(json!(["LegacyModule", {"message": format!("0|A|STM|{key}")}]))
                }
                Step::Log(line) => out.push(json!(["log", line])),
                Step::Status => {
                    out.push(json!(self.m.status(&self.p.d["tdm"]["overall"], now)));
                }
                Step::Kill => {
                    let n = int(&self.p.d["tdm"]["kills"]);
                    self.p.d["tdm"]["kills"] = json!(n + 1);
                    self.feats += 1;
                }
                Step::Over(outcome, pays) => {
                    self.m.count(&mut self.p);
                    let won = (self.m.player.kills, self.m.player.deaths);
                    let rewards = pays.then(|| self.rules.reward(won.0, won.1));
                    out.push(json!(self.m.status(&self.p.d["tdm"]["overall"], now)));
                    let rewards = rewards.unwrap_or_default();
                    out.push(json!(self.m.result(outcome, &rewards, &mut self.rng)));
                }
            }
        }
        out
    }

    fn act(&mut self, op: &[Value], now: f64) -> (Value, Vec<Value>) {
        let uid = |v: &Value| v.as_i64();
        let (m, mut first) = (&mut self.m, Vec::new());
        let got = match op[0].as_str().unwrap() {
            "arrive" => {
                m.arrive(now);
                first = m.exits().into_iter().map(|e| json!(e)).collect();
                Value::Null
            }
            "ready" => {
                m.ready = true;
                Value::Null
            }
            "hit" => {
                m.hit(int(&op[1]), int(&op[2]), int(&op[3]));
                Value::Null
            }
            "online" => {
                if op[2] == true {
                    m.online.insert(int(&op[1]));
                } else {
                    m.online.remove(&int(&op[1]));
                }
                Value::Null
            }
            "bot" => {
                m.bot_fell(int(&op[1]), uid(&op[2]), &mut self.rng, now);
                Value::Null
            }
            "hero" => {
                m.hero_fell(uid(&op[1]), now);
                Value::Null
            }
            "repair" if m.can_repair(now) => {
                let at = m.scattered(m.own, Some(200.0), &mut self.rng);
                json!([at, m.repaired()])
            }
            "repair" => json!([null, 0]),
            "spawn" => {
                let id = int(&op[1]);
                let at = m.scattered(m.bot(id).unwrap().company, None, &mut self.rng);
                json!([at, m.protection(id, now)])
            }
            "safe" => json!(m.safe((num(&op[1]), num(&op[2])), now)),
            "result" => json!(m.result(Outcome::Lose, &[], &mut self.rng)),
            _ => Value::Null,
        };
        first.extend(self.tick(now));
        (got, first)
    }
}

#[test]
fn same_as_openorbit() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = GameData::new(root.join("data"), None);
    let text = include_str!("data/deathmatch_run.json");
    let fx: Value = serde_json::from_str(text).unwrap();
    let mut rules = Deathmatch::load(&data).unwrap();
    let mut cal = EventCalendar::load(&data, Arc::new(Settings::unbound())).unwrap();
    cal.configure(&["--event=none".to_string()]);

    for r in list(&fx["rewards"]) {
        let ours = json!(rules.reward(int(&r[0]), int(&r[1])));
        differs(&ours, &r[2], &format!("reward {} {}", r[0], r[1]));
    }
    for (n, l) in list(&fx["lobbies"]).iter().enumerate() {
        let mut p = pilot(&l["company"], int(&l["level"]));
        let mut now = 0.0;
        for (i, s) in list(&l["steps"]).iter().enumerate() {
            now = num(&s["now"]);
            rules.follow(&cal, &mut p, &rows(&s["rows"]), now);
            let mut out = vec![rules.overview(&p, None, true)];
            out.push(rules.overview(&p, None, false));
            out.extend((0..5).map(|m| rules.detail(&p, None, m, now)));
            let name = format!("lobby {n}, step {i}");
            differs(&json!(out), &s["out"], &name);
            differs(&p.d["tdm"], &s["tdm"], &name);
        }
        rules.settle(&mut p, now);
        differs(&p.d["tdm"], &l["end"], &format!("lobby {n}, the end"));
    }

    let usual = rules.d.clone();
    for r in list(&fx["matches"]) {
        rules.d = usual.clone();
        for (k, v) in r["rules"].as_object().unwrap() {
            rules.d[k] = v.clone();
        }
        let p = pilot(&r["company"], 20);
        let (own, opp) = (int(&r["company"]), int(&r["opp"]));
        let bot = |i: i64| Pilot {
            uid: 100 + i,
            name: format!("Bot {i}"),
            company: if i < 4 { own } else { opp },
        };
        let seed = int(&r["seed"]);
        let mut draws = Random::new(1);
        let mut q = rules.join(&p, int(&r["mid"]), &mut draws, 0.0).unwrap();
        rules.welcome(&mut q, (0..4).map(bot).collect(), (4..9).map(bot).collect());
        assert_eq!((q.map, q.opponent), (82, opp));
        let mut t = Table {
            m: Match::new(&rules, &p, &q),
            rules: &rules,
            p,
            rng: Random::new(seed),
            feats: 0,
        };
        for (i, s) in list(&r["steps"]).iter().enumerate() {
            let now = num(&s["now"]);
            t.feats = 0;
            let (mut got, mut events) = t.act(list(&s["op"]), now);
            if s["op"][0] == "safe" {
                // the warning comes with the answer
                if got[1] == true {
                    let text = "0|A|STM|tdm_no_attack_phase_radiation";
                    events.insert(0, json!(["LegacyModule", {"message": text}]));
                }
                got = got[0].clone();
            }
            let mut roster = t.m.roster(now);
            roster.sort_unstable();
            let ours = json!({
                "now": s["now"], "op": s["op"], "got": got, "events": events, "feats": t.feats, "over": t.m.over,
                "roster": if t.m.begin.is_some() { json!(roster) } else { s["roster"].clone() },
                "left": t.m.left(now), "tdm": t.p.d["tdm"],
            });
            differs(&ours, s, &format!("match {seed}, step {i} {}", s["op"]));
        }
        assert_eq!(json!(t.m.over), r["over"]);
        if t.m.close() {
            t.m.count(&mut t.p);
        }
        differs(&t.p.d["tdm"], &r["tdm"], &format!("match {seed}, the end"));
    }
}
