//! The bots' languages (`bot/language_data.py`): one file per language in `languages/`, unchanged copies of OpenOrbit's.

use lo_core::pyrandom::Random;
use serde_json::Value;
use std::sync::LazyLock;

pub struct Language {
    pub code: String,
    pub weight: f64,
    pub data: Value,
}

macro_rules! files {
    ($($code:literal),*) => { [$(include_str!(concat!("../languages/", $code, ".json"))),*] };
}

/// In the panel's order.
pub static LANGUAGES: LazyLock<Vec<Language>> = LazyLock::new(|| {
    files!("tr", "en", "de", "es", "fr", "pl", "pt", "ru")
        .iter()
        .map(|text| {
            let data: Value = serde_json::from_str(text).expect("a language file");
            Language {
                code: data["code"].as_str().unwrap_or_default().to_string(),
                weight: data["weight"].as_f64().unwrap_or(5.0),
                data,
            }
        })
        .collect()
});

pub fn language(code: &str) -> Option<&'static Language> {
    LANGUAGES.iter().find(|l| l.code == code)
}

/// A language of the "mixed" roster, by the files' weights.
pub fn pick_mixed(r: &mut Random) -> &'static Language {
    let weights: Vec<f64> = LANGUAGES.iter().map(|l| l.weight).collect();
    let all: Vec<&'static Language> = LANGUAGES.iter().collect();
    r.choices(&all, &weights, 1)[0]
}
