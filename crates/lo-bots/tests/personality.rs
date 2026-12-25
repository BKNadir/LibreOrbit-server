//! Names, rosters, moods and memories against OpenOrbit's (`tests/data/personality.json`, written by `tools/bots_diff/gen_personality.py`).

use lo_bots::name_style as ns;
use lo_bots::personality::{self as ps, Emotion, Memory, Mood, RosterSpec};
use lo_core::pyrandom::Random;
use serde_json::{Map, Value};

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn near(a: f64, b: f64, at: &str) {
    assert!((a - b).abs() < 1e-9, "{at}: rust {a}, python {b}");
}

fn data() -> Value {
    serde_json::from_str(include_str!("data/personality.json")).unwrap()
}

#[test]
fn rosters() {
    for case in list(&data()["rosters"]) {
        let ask = &case[0];
        let companies = match &ask["company_distribution"] {
            Value::Array(a) => [num(&a[0]), num(&a[1]), num(&a[2])],
            _ => [1.0; 3],
        };
        let existing: Vec<String> = list(&ask["existing"])
            .iter()
            .map(|n| text(n).to_string())
            .collect();
        let pool: Vec<(String, Vec<String>)> = ask["pool"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), list(v).iter().map(|n| text(n).into()).collect()))
            .collect();
        let spec = RosterSpec {
            count: ask["count"].as_u64().unwrap() as usize,
            companies,
            lang: ask["lang"].as_str().unwrap_or("mixed"),
            name_lang: ask["name_lang"].as_str(),
            existing: &existing,
            special: list(&ask["special"]),
            pool: &pool,
        };
        let seed = text(&ask["seed"]);
        let ours = ps::generate_roster(&mut Random::from_str_seed(seed), &spec);
        assert_eq!(ours.len(), list(&case[1]).len(), "{seed}");
        for (a, b) in ours.iter().zip(list(&case[1])) {
            assert_eq!(a, b, "roster {seed}");
        }
    }
}

#[test]
fn names() {
    let all = data();
    for x in list(&all["plain"]) {
        let n = text(&x[0]);
        assert_eq!(ns::plain(n), text(&x[1]), "{n}");
        assert_eq!(ns::is_case_safe(n), x[2], "{n}");
    }
    for x in list(&all["mentioned"]) {
        let (n, m) = (text(&x[0]), text(&x[1]));
        assert_eq!(ns::is_mentioned(n, m), x[2], "{n} in {m}");
    }
    for (i, x) in list(&all["decorated"]).iter().enumerate() {
        let n = text(&x[0]);
        let mut r = Random::from_str_seed(&format!("{n}{i}"));
        let ours = ns::decorate(n, &mut r, text(&x[1]), x[2].as_str());
        assert_eq!(ours, text(&x[3]), "{n}");
    }
}

#[test]
fn moods_and_memories() {
    let all = data();
    let start: Value = serde_json::json!({"anger": 0.4, "morale": 0.1});
    let mut mood = Mood::new(&start, Some(1000.0), 0.0);
    for x in list(&all["moods"]) {
        mood.update(num(&x[0]));
        let e = match text(&x[1]) {
            "anger" => Emotion::Anger,
            "morale" => Emotion::Morale,
            "boredom" => Emotion::Boredom,
            "fatigue" => Emotion::Fatigue,
            _ => Emotion::Confidence,
        };
        mood.push(e, num(&x[2]));
        for (k, v) in mood.save().as_object().unwrap() {
            near(num(v), num(&x[3][k]), k);
        }
    }
    let mut memory = Memory(Map::new());
    let mut now = 0.0;
    for x in list(&all["memory"][0]) {
        now = num(&x[0]);
        let d = memory.event(text(&x[1]), text(&x[2]), now, num(&x[3]));
        near(d, num(&x[4]), "event");
        near(memory.relation("ANN", now), num(&x[5]), "relation");
        assert_eq!(memory.count("Bob", "chat"), x[6]);
    }
    let saved = Value::Object(memory.0.clone());
    assert_eq!(saved.to_string(), all["memory"][1].to_string());
    assert_eq!(Value::from(memory.grudges(-0.05, now)), all["memory"][2]);
    assert_eq!(Value::from(memory.allies(0.05, now)), all["memory"][3]);
}

#[test]
fn habits_and_picks() {
    let all = data();
    for x in list(&all["habits"]) {
        let mut p = serde_json::json!({"_name": x[0], "archetype": x[1], "habit": x[2]});
        assert_eq!(ps::time_zone(&mut p), x[3]);
        assert_eq!(ps::taste(&mut p), text(&x[4]));
        for (h, t) in list(&x[5]).iter().enumerate() {
            near(ps::online_tendency(&mut p, h as i64), num(t), "tendency");
        }
        let mut r = Random::from_str_seed(text(&x[0]));
        near(ps::session_min(&p, &mut r), num(&x[6]), "session");
    }
    for (i, x) in list(&all["picks"]).iter().enumerate() {
        let scores: Vec<(String, f64)> = list(&x[0])
            .iter()
            .map(|s| (text(&s[0]).to_string(), num(&s[1])))
            .collect();
        let mut r = Random::from_str_seed(&format!("p{i}"));
        let ours = ps::softmax_pick(&scores, num(&x[1]), &mut r);
        assert_eq!(ours.as_deref(), x[2].as_str(), "pick {i}");
    }
}
