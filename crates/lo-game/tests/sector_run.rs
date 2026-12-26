//! Sector Control against OpenOrbit's `sector_control.py` (`tests/data/sector_run.json`, written by
//! `tools/mode_diff/gen_sector_fixture.py`): the lobby over the bots' matches, standbys, then whole matches with the same seed.

#[allow(dead_code)]
mod common;

use common::differs;
use lo_core::pyrandom::Random;
use lo_data::GameData;
use lo_game::deathmatch::{Pilot, Row, Rows};
use lo_game::sector_control::{Entry, Fill, Hero, Match, Queue, SectorControl, Step, Taken, Unit};
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn at(v: &Value) -> (f64, f64) {
    (num(&v[0]), num(&v[1]))
}

fn pilot(company: &Value, level: i64) -> Profile {
    let d = json!({
        "pilot": {"userId": 7, "userName": "Pilot", "factionId": company, "level": level, "ep": 1000, "honourPoints": 50},
        "ship": {"hitPoints": 1, "hitMax": 1_000_000_000},
    });
    Profile::from_value("x.json", d)
}

fn rows(v: &Value) -> Rows {
    let sides = |v: &Value| -> HashMap<i64, i64> {
        let all = v.as_object().into_iter().flatten();
        all.map(|(k, n)| (k.parse().unwrap(), int(n))).collect()
    };
    let row = |r: &Value| Row {
        running: r["state"] == 1,
        start: num(&r["start"]),
        end: num(&r["end"]),
        queue: sides(&r["queue"]),
        size: sides(&r["size"]),
        points: sides(&r["tickets"]),
    };
    let all = list(v).iter();
    all.map(|r| ((int(&r[0]), int(&r[1])), row(&r[2])))
        .collect()
}

fn bots(v: &Value) -> Vec<Pilot> {
    let bot = |b: &Value| Pilot {
        uid: int(&b[0]),
        name: format!("Bot {}", b[0]),
        company: int(&b[1]),
    };
    list(v).iter().map(bot).collect()
}

fn text(key: &str) -> Value {
    json!(["LegacyModule", {"message": format!("0|A|STM|{key}")}])
}

/// What the session makes of a request to join, and of the standby until its confirmation window.
fn standby(rules: &SectorControl, s: &Value, name: &str) {
    let mut p = pilot(&s["company"], int(&s["level"]));
    let (own, mid) = (int(&s["company"]), int(&s["mid"]));
    let mut rng = Random::new(int(&s["seed"]));
    let mut logs = Vec::new();
    let mut queue: Option<Queue> = None;
    let mut asked = 0;
    for (i, step) in list(&s["steps"]).iter().enumerate() {
        let now = num(&step[0]);
        let mut out = Vec::new();
        // the bots' matches do not move meanwhile
        rules.follow(&mut p, &rows(&s["rows"]), now);
        if i == 0 {
            match rules.join(&p, mid, now) {
                Entry::Nothing => {}
                Entry::Refused(why) => out.push(json!(why)),
                Entry::Queue(mut q) => {
                    rules.welcome(&mut q, own, bots(&s["waits"]), now);
                    if q.taken.is_none() && q.teams.iter().all(Vec::is_empty) {
                        rules.welcome(&mut q, own, bots(&s["waits"]), now);
                    }
                    let mine = Some(q.as_own(own));
                    out.push(json!(rules.overview(&p, mine)));
                    out.push(text(&format!(
                        "msg_sectorcontrol_queue_status|%POSITION%|1|%MATCHID%|{mid}"
                    )));
                    if q.taken.is_some() {
                        out.push(json!(rules.confirmation()));
                        logs.push(format!("   SC: joining running match {mid}"));
                    } else {
                        logs.push(format!("   SC: queued for match {mid} ({})", q.map));
                    }
                    queue = Some(*q);
                }
            }
        } else if let Some(q) = &mut queue {
            if let Fill::Need(companies) = rules.fill(q, &p, &mut rng, now) {
                for c in companies {
                    asked += 1;
                    if asked % 7 != 3 {
                        let b = bots(&json!([[1000 + asked, c]]));
                        q.teams[(c - 1) as usize].extend(b);
                    }
                }
                if let Some((msg, sizes)) = rules.ready(q, own, now) {
                    out.push(json!(msg));
                    logs.push(format!("   SC: match ready {sizes}, confirmation"));
                }
                out.push(json!(rules.overview(&p, Some(q.as_own(own)))));
            }
        }
        differs(&json!(out), &step[1], &format!("{name}, step {i}"));
    }
    differs(&json!(logs), &s["log"], name);
    let q = queue.as_ref();
    let teams = q.map(|q| {
        let uids = |t: &Vec<Pilot>| t.iter().map(|b| b.uid).collect::<Vec<_>>();
        q.teams.iter().map(uids).collect::<Vec<_>>()
    });
    differs(&json!(teams), &s["teams"], name);
    let taken = q.is_some_and(|q| q.taken.is_some());
    differs(&json!(taken), &s["taken"], name);
}

struct Table {
    m: Match,
    p: Profile,
    rng: Random,
}

impl Table {
    fn act(&mut self, op: &[Value], now: f64) -> (Value, Vec<Value>) {
        let (m, mut first) = (&mut self.m, Vec::new());
        let got = match op[0].as_str().unwrap() {
            "arrive" => {
                m.arrive(now);
                first = m.places().into_iter().map(|e| json!(e)).collect();
                Value::Null
            }
            "ready" => {
                m.ready = true;
                first = m.hud(true).into_iter().map(|e| json!(e)).collect();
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
                m.bot_fell(int(&op[1]), op[2].as_i64(), &mut self.rng, now);
                Value::Null
            }
            "hero" => {
                m.hero_fell(op[1].as_i64(), now);
                Value::Null
            }
            "repair" if m.can_repair(now) => {
                m.repaired();
                let at = m.scattered(m.own, Some(250.0), &mut self.rng);
                json!([[at.0, at.1], 10.0_f64.max(m.attack_at - now)])
            }
            "repair" => json!([null, 0]),
            "spawn" => {
                let id = int(&op[1]);
                let at = m.scattered(m.bot(id).unwrap().company, None, &mut self.rng);
                json!([at, m.protection(id, 10.0, now)])
            }
            "safe" => json!(m.safe((num(&op[1]), num(&op[2])), now)),
            _ => Value::Null,
        };
        (got, first)
    }

    fn tick(&mut self, now: f64, hero: Hero, units: &[Unit]) -> Vec<Value> {
        let mut out = Vec::new();
        for step in self.m.tick(now, hero, units) {
            match step {
                Step::Say(key) => out.push(text(&key)),
                Step::Log(line) => out.push(json!(["log", line])),
                Step::Msgs(all) => out.extend(all.into_iter().map(|m| json!(m))),
                Step::Repair(hp) => out.push(json!(["heal", hp])),
                Step::Over(false) => {}
                Step::Over(true) => {
                    let prize = self.m.prize(&self.p);
                    if prize.ep != 0 || prize.honor != 0 {
                        out.push(json!(["gain", prize.ep, prize.honor]));
                    }
                    out.push(json!(["log", prize.log]));
                    let who = lo_game::sector_control::name(self.m.own);
                    out.push(text(&format!("msg_sectorcontrol_team_won|%COMPANY%|{who}")));
                    out.push(text(&prize.text));
                }
            }
        }
        out
    }
}

#[test]
fn same_as_openorbit() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let data = GameData::new(root.join("data"), None);
    let raw = include_str!("data/sector_run.json");
    let fx: Value = serde_json::from_str(raw).unwrap();
    let mut rules = SectorControl::load(&data).unwrap();

    for (n, l) in list(&fx["lobbies"]).iter().enumerate() {
        let mut p = pilot(&l["company"], int(&l["level"]));
        for (i, s) in list(&l["steps"]).iter().enumerate() {
            let now = num(&s["now"]);
            rules.follow(&mut p, &rows(&s["rows"]), now);
            let mut out = vec![json!(rules.overview(&p, None))];
            let details = (0..4).map(|m| {
                let known = rules.detail(&p, None, m, now);
                json!(known.into_iter().collect::<Vec<_>>())
            });
            out.extend(details);
            let name = format!("lobby {n}, step {i}");
            differs(&json!(out), &s["out"], &name);
            differs(&p.d["sc"], &s["sc"], &name);
        }
    }
    for (n, s) in list(&fx["standbys"]).iter().enumerate() {
        standby(&rules, s, &format!("standby {n}"));
    }

    let usual = rules.d.clone();
    for r in list(&fx["matches"]) {
        rules.d = usual.clone();
        for (k, v) in r["rules"].as_object().unwrap() {
            rules.d[k] = v.clone();
        }
        let (p, seed) = (pilot(&r["company"], 20), int(&r["seed"]));
        let Entry::Queue(mut q) = rules.join(&p, 1, 0.0) else {
            panic!("refused");
        };
        for b in bots(&r["bots"]) {
            q.teams[(b.company - 1) as usize].push(b);
        }
        q.taken = r["running"].is_object().then(|| Taken {
            tickets: [0, 1, 2].map(|i| int(&r["running"]["tickets"][i])),
            start: num(&r["running"]["start"]),
        });
        let mut t = Table {
            m: Match::new(&rules, &p, &q),
            p,
            rng: Random::new(seed),
        };
        for (i, s) in list(&r["steps"]).iter().enumerate() {
            let now = num(&s["now"]);
            let hero = Hero {
                at: at(&s["hero"][0]),
                dead: s["hero"][1] == true,
                hidden: s["hero"][2] == true,
            };
            let units = list(&s["units"]).iter().map(|u| Unit {
                company: int(&u[1]),
                at: at(&u[2]),
            });
            let units: Vec<Unit> = units.collect();
            let (got, mut events) = t.act(list(&s["op"]), now);
            events.extend(t.tick(now, hero, &units));
            if s["op"][0] == "bot" && s["op"][2] == 7 {
                // a kill pays once the match has counted it
                for (k, n) in [("ep", 777), ("honourPoints", 33)] {
                    t.p.d["pilot"][k] = json!(int(&t.p.d["pilot"][k]) + n);
                }
            }
            let mut roster = t.m.roster(now);
            roster.sort_unstable();
            let bonus = [1, 2, 3].map(|c| t.m.underdog(c));
            let ours = json!({
                "now": s["now"], "op": s["op"], "got": got, "events": events, "over": t.m.over, "hero": s["hero"], "units": s["units"],
                "roster": roster, "bonus": bonus, "left": hero.dead && t.m.offers_repair(now),
            });
            differs(&ours, s, &format!("match {seed}, step {i} {}", s["op"]));
        }
        assert_eq!(json!(t.m.over), r["over"]);
    }
}
