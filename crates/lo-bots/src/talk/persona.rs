//! A bot's lasting ways of writing and its life (`bot/talk/persona.py`), the same at every session: drawn from its name.

use super::lexicon;
use crate::gear::list;
use lo_core::pyrandom::Random;
use md5::{Digest, Md5};
use serde_json::Value;

/// The seed of what does not change.
pub fn seed_of(parts: &[&str]) -> i64 {
    let sum = Md5::digest(parts.join("|").as_bytes());
    sum[..6].iter().fold(0, |a, b| a << 8 | i64::from(*b))
}

pub(super) fn drawn(parts: &[&str]) -> Random {
    Random::new(seed_of(parts))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Lower,
    Sentence,
    Proper,
}

#[derive(Clone, Debug)]
pub struct Bio {
    pub age: i64,
    /// school, uni, work, army or none.
    pub occupation: &'static str,
    pub job: String,
    pub city: String,
    /// "from ..." in the languages that inflect it.
    pub city_from: String,
    pub since: i64,
    pub returning: bool,
}

#[derive(Clone, Debug)]
pub struct Persona {
    pub lang: &'static str,
    pub name: String,
    lower: String,
    pub case: Case,
    pub punct: f64,
    pub qmark: f64,
    pub emoji: f64,
    pub error: f64,
    /// Corrects a typing error in the next line.
    pub fix: f64,
    /// Does not type the accents.
    pub ascii: bool,
    pub elong: f64,
    pub verbose: f64,
    pub split: f64,
    /// Letters typed in a second.
    pub cps: f64,
    /// Answers English in English.
    pub english: bool,
    pub helpful: f64,
    pub social: f64,
    pub talk: f64,
    pub aggression: f64,
    pub abbreviations: Vec<(&'static str, &'static str)>,
    pub bio: Bio,
}

fn bio(lang: &str, r: &mut Random) -> Bio {
    let own = lexicon::data(lang)
        .map(|d| &d["bio"])
        .filter(|b| b.is_object());
    let d = own.unwrap_or(&lexicon::english()["bio"]);
    let age = r.gauss(23.5, 6.5).round_ties_even().clamp(14.0, 44.0) as i64;
    let occupation = if age < 18 {
        "school"
    } else if age < 24 {
        let army = if matches!(lang, "tr" | "ru") {
            4.0
        } else {
            0.0
        };
        r.choices(
            &["uni", "work", "none", "army"],
            &[55.0, 32.0, 9.0, army],
            1,
        )[0]
    } else {
        r.choices(&["work", "none", "uni"], &[80.0, 10.0, 10.0], 1)[0]
    };
    let since = (r.triangular(2008.0, 2025.0, 2011.0) as i64).clamp(2008, 2026);
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let c = r.choice(list(&d["cities"]));
    let (city, city_from) = match c {
        Value::Array(c) => (text(&c[0]), text(&c[1])),
        c => (text(c), text(c)),
    };
    let job = if occupation == "work" {
        text(r.choice(list(&d["jobs"])))
    } else {
        String::new()
    };
    Bio {
        age,
        occupation,
        job,
        city,
        city_from,
        since,
        returning: since < 2018 && r.random() < 0.55,
    }
}

impl Persona {
    pub fn new(name: &str, personality: &Value) -> Persona {
        let style = |k: &str, v: f64| personality["style"][k].as_f64().unwrap_or(v);
        let of = |k: &str| personality["traits"][k].as_f64().unwrap_or(0.5);
        let lang = personality["lang"].as_str().and_then(lexicon::known);
        let lang = lang.unwrap_or("en");
        let lower = name.to_lowercase();
        let r = &mut drawn(&["persona", &lower]);
        let case = if r.random() < 0.25 + 0.7 * style("lowercase", 0.6) {
            Case::Lower
        } else if r.random() < 0.8 {
            Case::Sentence
        } else {
            Case::Proper
        };
        let punct = (style("punctuation", 0.3) * r.uniform(0.2, 1.0)).clamp(0.0, 0.9);
        let qmark = r.uniform(0.15, 0.95);
        let emoji = (style("emoji", 0.3) * r.uniform(0.2, 0.9)).clamp(0.0, 0.6);
        let error = (style("error", 0.08) * r.uniform(0.6, 1.4)).clamp(0.0, 0.25);
        let fix = r.uniform(0.15, 0.7);
        let short = style("abbreviation", 0.5).clamp(0.0, 1.0);
        let ascii = r.random() < lexicon::ascii_ratio(lang);
        let elong = r.uniform(0.0, 0.35);
        let verbose = (0.25 + 0.6 * of("talkativeness") + r.gauss(0.0, 0.12)).clamp(0.05, 0.95);
        let split = r.uniform(0.05, 0.45) * (0.5 + of("talkativeness"));
        let cps = r.gauss(5.2, 1.4).clamp(2.6, 9.5);
        let english = r.random() < lexicon::english_share(lang);
        let mut abbreviations: Vec<(&str, &str)> = Vec::new();
        for (word, abbr) in lexicon::abbreviations(lang) {
            if r.random() < short {
                match abbreviations.iter_mut().find(|a| a.0 == word) {
                    Some(a) => a.1 = abbr,
                    None => abbreviations.push((word, abbr)),
                }
            }
        }
        Persona {
            lang,
            name: name.to_string(),
            lower,
            case,
            punct,
            qmark,
            emoji,
            error,
            fix,
            ascii,
            elong,
            verbose,
            split,
            cps,
            english,
            helpful: of("helpfulness"),
            social: of("sociability"),
            talk: of("talkativeness"),
            aggression: of("aggression"),
            abbreviations,
            bio: bio(lang, r),
        }
    }

    /// A word of a class: mostly one of its few favorites.
    pub fn pick(&self, class: &str, lang: &str, r: &mut Random) -> Option<&'static str> {
        let words = lexicon::words(lang, class);
        if words.is_empty() {
            return None;
        }
        let own = &mut drawn(&["fav", &self.lower, lang, class]);
        let n = *own.choice(&[1, 2, 2, 3]);
        let all: Vec<&'static Value> = words.iter().collect();
        let favorites = own.sample(&all, n.min(words.len()));
        let word = if r.random() < 0.82 {
            *r.choice(&favorites)
        } else {
            r.choice(words)
        };
        word.as_str()
    }

    /// The same verdict every time on the same question.
    pub fn opinion<T: Clone>(&self, topic: &str, choices: &[T]) -> T {
        drawn(&["op", &self.lower, topic]).choice(choices).clone()
    }

    /// A draw of its own for a subject.
    pub fn own(&self, subject: &str, more: &[&str]) -> Random {
        let mut parts = vec![subject, self.lower.as_str()];
        parts.extend(more);
        drawn(&parts)
    }
}
