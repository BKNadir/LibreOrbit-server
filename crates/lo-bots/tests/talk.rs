//! The bots' chat against OpenOrbit's: `tools/bots_diff/gen_talk.py` writes the fixture. To look for a difference, write one with `--full`
//! and name it in `BOTS_TALK`.

mod common;

use common::{World, check};
use lo_bots::talk::facts::{Speaker, amount, grind_maps};
use lo_bots::talk::grammar::{Expander, Slots, tidy};
use lo_bots::talk::knowledge::{Ending, add_endings, alien_maps, nick, turkish};
use lo_bots::talk::nlu::{Msg, read, short_name};
use lo_bots::talk::persona::{Case, Persona};
use lo_bots::talk::style::messages;
use lo_bots::talk::{intent, lexicon};
use lo_core::pyrandom::Random;
use serde_json::{Value, json};

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn all(v: &Value) -> &[Value] {
    v.as_array().expect("a list")
}

fn slots(v: &Value) -> Slots {
    let of = v.as_object().expect("fields").iter();
    of.map(|(k, v)| (k.clone(), text(v).to_string())).collect()
}

fn persona_row(p: &Persona) -> Value {
    let case = match p.case {
        Case::Lower => "lower",
        Case::Sentence => "sentence",
        Case::Proper => "proper",
    };
    let b = &p.bio;
    json!({
        "case": case, "punct": p.punct, "qmark": p.qmark, "emoji": p.emoji, "error": p.error, "fix": p.fix, "ascii": p.ascii,
        "elong": p.elong, "verbose": p.verbose, "split": p.split, "cps": p.cps, "english": p.english, "abbreviations": p.abbreviations,
        "bio": {"age": b.age, "occ": b.occupation, "job": b.job, "city": b.city, "city_from": b.city_from, "since": b.since,
            "returning": b.returning},
        "opinion": p.opinion("goliath", &[1, 2, 3]), "nick": nick("goliath", p), "short": short_name("DarkWolf_77", p),
    })
}

fn row(m: &Msg) -> Value {
    let flags = [
        m.question, m.you, m.all, m.me, m.after, m.sure, m.favorite, m.want, m.laugh,
    ];
    let flags: String = flags.map(|f| if f { '1' } else { '0' }).iter().collect();
    json!({
        "lang": m.lang, "acts": m.acts, "topics": m.topics, "kind": m.kind, "main": m.main(), "topic": m.topic(), "flags": flags,
        "entities": m.entities, "asked": m.asked, "maps": m.maps, "ships": m.ships, "lasers": m.lasers, "aliens": m.aliens,
        "companies": m.companies, "numbers": m.numbers, "names": m.names,
    })
}

#[test]
fn the_bots_read_and_write_like_openorbits() {
    let world = World::load();
    let catalog = &world.catalog;
    let own = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/talk.json");
    let path = std::env::var("BOTS_TALK").unwrap_or(own.into());
    let f: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();

    for (key, maps) in f["aliens"].as_object().unwrap() {
        let (alien, company) = key.split_once(' ').unwrap();
        let found = alien_maps(catalog, alien, company.parse().unwrap());
        check(&json!(found), maps, key);
    }
    for (key, maps) in f["grind"].as_object().unwrap() {
        let (company, level) = key.split_once(' ').unwrap();
        let found = grind_maps(catalog, company.parse().unwrap(), level.parse().unwrap());
        check(&json!(found), maps, &format!("hunting maps {key}"));
    }
    for w in all(&f["turkish"]) {
        let of = |e| turkish(text(&w[0]), e, text(&w[1]));
        let found = [Ending::Locative, Ending::Ablative, Ending::Dative].map(of);
        check(&json!(found), &json!(all(w)[2..]), &w.to_string());
    }
    for a in all(&f["amounts"]) {
        assert_eq!(amount(a[0].as_f64().unwrap()), text(&a[1]));
    }

    let asked = all(&f["messages"]).iter().map(|m| text(&m["text"]));
    let asked: Vec<Msg> = asked.map(|t| read(t, &[], &catalog.facts)).collect();
    for b in all(&f["bots"]) {
        let name = text(&b["name"]);
        let p = Persona::new(name, &b["personality"]);
        check(&persona_row(&p), &b["persona"], name);
        let mut r = Random::new(b["seed"].as_i64().unwrap());
        let mut fields = slots(&f["slots"]);
        add_endings(&mut fields, p.lang, &p);
        let protect: Vec<&str> = fields.values().map(String::as_str).collect();
        for line in all(&b["lines"]) {
            let act = text(&line[0]);
            let mut ex = Expander::new(&fields, &p, p.lang, 0.5);
            let pattern = r.choice(lexicon::act(p.lang, act)).as_str().unwrap();
            let said = ex.run(pattern, &mut r).map(|t| tidy(&t));
            let asks = act.starts_with("ask");
            let sent = said
                .as_ref()
                .filter(|t| !t.is_empty())
                .map(|t| messages(t, &p, &mut r, asks, p.lang, &protect));
            let at = format!("{name} {act}: {pattern}");
            check(&json!([act, said, sent, r.randrange(0, 1000)]), line, &at);
        }
        let speaker = Speaker {
            catalog,
            persona: &p,
            lang: p.lang,
            level: b["level"].as_i64().unwrap(),
        };
        let company = b["company"].as_i64().unwrap();
        let mut known = Vec::new();
        for m in &asked {
            if known.len() >= all(&b["facts"]).len() {
                break;
            }
            let t = &m.text;
            if let Some((act, mut s)) = speaker.fact(m, company, &mut r) {
                s.retain(|_, v| !v.is_empty());
                let at = format!("{name}, asked {t:?}");
                check(&json!([t, act, s]), &b["facts"][known.len()], &at);
                known.push(act);
            }
        }
        assert_eq!(known.len(), all(&b["facts"]).len(), "{name}");
    }

    let names: Vec<&str> = all(&f["names"]).iter().map(text).collect();
    for m in all(&f["messages"]) {
        let t = text(&m["text"]);
        check(&row(&read(t, &names, &catalog.facts)), &m["read"], t);
        let (kind, map) = intent::intent(t);
        let found = json!({
            "intent": kind.map(|k| k.name()), "map": map, "link": intent::has_link(t), "insult": intent::insulting(t),
            "warning": intent::warning(t),
        });
        for k in ["intent", "map", "link", "insult", "warning"] {
            assert_eq!(found[k], m[k], "{k} of {t:?}");
        }
    }
}
