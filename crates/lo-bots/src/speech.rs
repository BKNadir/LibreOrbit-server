//! What a bot writes in the chat (`bot/speech.py`): the sentences of its language for a situation, in its own style.

use crate::bot::Bot;
use crate::gear::list;
use crate::languages::{LANGUAGES, Language, language};
use lo_core::pyrandom::Random;
use regex::{NoExpand, Regex};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

const EMOJI: [&str; 7] = [":D", ":)", "xD", "^^", ":P", ";)", "xd"];

/// Language -> its abbreviations.
static SHORT: LazyLock<HashMap<&str, Vec<(Regex, String)>>> = LazyLock::new(|| {
    let of = |l: &'static Language| {
        let rows = list(&l.data["abbreviation"]).iter();
        rows.filter_map(|r| {
            let word = regex::escape(r[0].as_str()?);
            let word = Regex::new(&format!(r"\b{word}\b")).ok()?;
            Some((word, r[1].as_str()?.to_string()))
        })
        .collect()
    };
    LANGUAGES.iter().map(|l| (l.code.as_str(), of(l))).collect()
});

/// The fields of a sentence put in their places; `None` when one is missing.
fn fill(text: &str, fields: &[(&str, &str)]) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        let end = at + rest[at..].find('}')?;
        let (_, v) = fields.iter().find(|f| f.0 == &rest[at + 1..end])?;
        out.push_str(&rest[..at]);
        out.push_str(v);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Abbreviations, no accents, lower or upper case, punctuation, emoji and typing errors.
pub fn styled(text: &str, style: &Value, r: &mut Random, lang: &str) -> String {
    let of = |k: &str, v: f64| style[k].as_f64().unwrap_or(v);
    let mut text = text.to_string();
    if r.random() < of("abbreviation", 0.4) {
        for (word, short) in SHORT.get(lang).into_iter().flatten() {
            text = word.replace_all(&text, NoExpand(short)).into_owned();
        }
    }
    let data = language(lang).map_or(&Value::Null, |l| &l.data);
    let plain = data["ascii"].as_object().filter(|t| !t.is_empty());
    if let Some(plain) = plain
        && r.random() < data["ascii_ratio"].as_f64().unwrap_or(0.0)
    {
        let letter = |c: char| match plain.get(c.encode_utf8(&mut [0; 4])) {
            Some(v) => v.as_str().unwrap_or_default().to_string(),
            None => c.to_string(),
        };
        text = text.chars().map(letter).collect();
    }
    if r.random() < of("lowercase", 0.6) {
        text = text.to_lowercase().replace("i\u{307}", "i");
    } else if !text.is_empty() && r.random() < 0.5 {
        let mut all = text.chars();
        let first: String = all
            .next()
            .into_iter()
            .flat_map(char::to_uppercase)
            .collect();
        text = first + all.as_str();
    }
    if r.random() < of("uppercase", 0.05) * 0.25 {
        text = text.to_uppercase();
    }
    let worded = |t: &str| t.chars().last().is_some_and(char::is_alphanumeric);
    if r.random() < of("punctuation", 0.3) && worded(&text) {
        text.push_str(r.choice(&[".", "!", "..."]));
    }
    if r.random() < of("emoji", 0.3) * 0.6 && !EMOJI.iter().any(|e| text.ends_with(e)) {
        text.push(' ');
        text.push_str(r.choice(&EMOJI));
    }
    let mut all: Vec<char> = text.chars().collect();
    if r.random() < of("error", 0.08) && all.len() > 4 {
        // Only inside a long word.
        let i = r.randrange(1, all.len() as i64 - 2) as usize;
        if all[i - 1..]
            .iter()
            .take(4)
            .filter(|c| c.is_alphabetic())
            .count()
            == 4
        {
            all.swap(i, i + 1);
        }
        text = all.into_iter().collect();
    }
    text
}

impl Bot {
    pub fn lang(&self) -> &'static str {
        let own = self.k["personality"]["lang"].as_str().and_then(language);
        own.map_or("en", |l| l.code.as_str())
    }

    /// One of its language's sentences for a situation, with its fields, in its style.
    pub fn phrase(&mut self, state: &str, fields: &[(&str, &str)]) -> Option<String> {
        let lang = self.lang();
        let of = |code: &str| {
            let all = list(&language(code)?.data["templates"][state]);
            (!all.is_empty()).then_some(all)
        };
        let all = of(lang).or_else(|| of("en"))?;
        let text = fill(self.r.choice(all).as_str()?, fields)?;
        let style = self.k["personality"]["style"].clone();
        Some(styled(&text, &style, &mut self.r, lang))
    }

    /// One of its language's sentences as it is, without its style.
    pub(crate) fn raw_phrase(&mut self, state: &str) -> Option<String> {
        let of = |code: &str| Some(list(&language(code)?.data["templates"][state]));
        let all = of(self.lang())
            .filter(|a| !a.is_empty())
            .or_else(|| of("en"))?;
        let all = Some(all).filter(|a| !a.is_empty())?;
        self.r.choice(all).as_str().map(str::to_string)
    }

    /// The time to read, think and type.
    pub fn typing_sec(&mut self, text: &str) -> f64 {
        let reaction = crate::number(&self.k["personality"]["reaction_sec"]);
        let think = reaction * self.r.uniform(2.0, 5.0);
        think + text.chars().count() as f64 / self.r.uniform(3.5, 7.0)
    }
}
