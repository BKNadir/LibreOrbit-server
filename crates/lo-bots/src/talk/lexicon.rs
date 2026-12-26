//! The words of each language (`bot/talk/lexicon.py`): `languages/talk/*.json`, unchanged copies of OpenOrbit's.

use crate::gear::list;
use crate::languages::language;
use serde_json::Value;
use std::sync::LazyLock;

macro_rules! files {
    ($($code:literal),*) => {
        [$(($code, include_str!(concat!("../../languages/talk/", $code, ".json")))),*]
    };
}

/// Language -> its data, by code.
pub static DATA: LazyLock<Vec<(&'static str, Value)>> = LazyLock::new(|| {
    files!("de", "en", "es", "fr", "pl", "pt", "ru", "tr")
        .into_iter()
        .map(|(code, text)| (code, serde_json::from_str(text).expect("a language file")))
        .collect()
});

pub fn known(lang: &str) -> Option<&'static str> {
    DATA.iter().find(|d| d.0 == lang).map(|d| d.0)
}

pub fn data(lang: &str) -> Option<&'static Value> {
    DATA.iter().find(|d| d.0 == lang).map(|d| &d.1)
}

pub fn english() -> &'static Value {
    data("en").expect("English")
}

/// The language's list, or the English one when it is missing or empty.
fn either(lang: &str, part: &str, name: &str) -> &'static [Value] {
    let own = data(lang).map_or(&[][..], |d| list(&d[part][name]));
    if own.is_empty() {
        list(&english()[part][name])
    } else {
        own
    }
}

/// The words of a class.
pub fn words(lang: &str, class: &str) -> &'static [Value] {
    either(lang, "lex", class)
}

/// The patterns of an act.
pub fn act(lang: &str, name: &str) -> &'static [Value] {
    either(lang, "acts", name)
}

/// The language's own name of a thing.
pub fn name(lang: &str, key: &str) -> Option<&'static str> {
    data(lang)?["names"][key].as_str()
}

/// How many of its players also chat in English.
pub fn english_share(lang: &str) -> f64 {
    let share = data(lang).and_then(|d| d["english"].as_f64());
    if lang == "en" {
        1.0
    } else {
        share.unwrap_or(0.5)
    }
}

pub fn ascii_ratio(lang: &str) -> f64 {
    let ratio = language(lang).and_then(|l| l.data["ascii_ratio"].as_f64());
    ratio.unwrap_or(0.0)
}

/// Word -> abbreviation: the language's list and the chat's own.
pub fn abbreviations(lang: &str) -> Vec<(&'static str, &'static str)> {
    let pairs = |v: &'static Value| {
        let rows = list(&v["abbreviation"]).iter();
        rows.filter_map(|x| Some((x[0].as_str()?, x[1].as_str()?)))
    };
    let mut out: Vec<_> = language(lang)
        .into_iter()
        .flat_map(|l| pairs(&l.data))
        .collect();
    let base = out.len();
    let own: Vec<_> = data(lang).into_iter().flat_map(pairs).collect();
    out.extend(
        own.into_iter()
            .filter(|x| !out[..base].contains(x))
            .collect::<Vec<_>>(),
    );
    out
}
