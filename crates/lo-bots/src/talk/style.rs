//! A line as a bot types it (`bot/talk/style.py`): its capitals, abbreviations, accents, question marks, emoticons and typing errors, and one
//! thought in two messages.

use super::grammar::one_laugh;
use super::lexicon;
use super::nlu::is_laugh;
use super::persona::{Case, Persona};
use super::text::{any_case, around, dotless, loose, spans};
use crate::languages::language;
use lo_core::pyrandom::Random;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const KEYS: &str = "qwertyuiopasdfghjklzxcvbnm";
const NEIGHBORS: [&str; 26] = [
    "wa", "qes", "wrd", "etf", "ryg", "tuh", "yij", "uok", "ipl", "ol", "qsz", "awdx", "sefc",
    "drgv", "fthb", "gyjn", "hukm", "jil", "kol", "asx", "zsdc", "xdfv", "cfgb", "vghn", "bhjm",
    "njk",
];

static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\W\d_]{4,}").expect("words"));
static VOWEL_END: LazyLock<Regex> = LazyLock::new(|| {
    let rx = r"(?i)\b([^\W\d_]{1,4}?)([aeiouıİüöäoyа-яё])\b";
    Regex::new(rx).expect("a vowel")
});
static QUESTION: LazyLock<Regex> = LazyLock::new(|| {
    loose(concat!(
        r"(\bm[ıiuü](s[ıiuü]n(.z)?|y[ıiuü]z|d[ıiuü]r)?\s*$|\b(var m[ıi]|yok mu|ne oldu|nerde|nerede)\s*$|",
        r"^\s*(who|what|where|which|how|why|anyone|any1|does|do you|is it|are you|can i|wer|wo|wie|warum|quien|qué|que|donde|dónde|",
        r"como|cómo|qui|quoi|où|comment|kto|gdzie|jak|czy|quem|onde|cadê|кто|что|где|как|почему)\b)",
    ))
});
static LAUGH_END: LazyLock<Regex> = LazyLock::new(|| {
    loose(r"(sj|sk|js|kd|asd|xd|haha|ahah|lol|lmao|rofl|kek|hah|[:;][dDpP)(]|\^\^)\w*\W*$")
});
static CAPITALS: LazyLock<Regex> = LazyLock::new(|| {
    let rx = r"\b(EIC|MMO|VRU|LF-?\d|MP-?\d|CBS|GG|PVP|PVE|EP|XP)\b";
    Regex::new(rx).expect("game words")
});
/// Every word that has an abbreviation.
static SHORT: LazyLock<HashMap<&str, fancy_regex::Regex>> = LazyLock::new(|| {
    let of = |w: &str| around(&format!(r"(?i)(?<!\w){}(?!\w)", any_case(w)));
    let all = lexicon::DATA
        .iter()
        .flat_map(|d| lexicon::abbreviations(d.0));
    all.map(|(w, _)| (w, of(w))).collect()
});

fn lower(text: &str, lang: &str) -> String {
    if lang == "tr" {
        text.replace('I', "ı").replace('İ', "i").to_lowercase()
    } else {
        text.to_lowercase()
    }
}

fn typo(word: &str, r: &mut Random) -> String {
    let mut w: Vec<char> = word.chars().collect();
    let i = r.randrange(1, w.len() as i64 - 1) as usize;
    let k = r.random();
    if (0.4..0.65).contains(&k) {
        w.remove(i);
    } else if (0.65..0.8).contains(&k) {
        w.insert(i, w[i]);
    } else {
        let key = w[i].to_lowercase().next().and_then(|c| KEYS.find(c));
        match key.filter(|_| k >= 0.8) {
            Some(n) => {
                let near: Vec<char> = NEIGHBORS[n].chars().collect();
                w[i] = *r.choice(&near);
            }
            None => w.swap(i, i + 1),
        }
    }
    w.into_iter().collect()
}

/// The messages of a line, usually one. `protect`: words left as they are (names, maps).
pub fn messages(
    text: &str,
    persona: &Persona,
    r: &mut Random,
    question: bool,
    lang: &str,
    protect: &[&str],
) -> Vec<String> {
    let mut parts: Vec<String> = text
        .split("//")
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() > 1 && r.random() >= persona.split {
        parts = vec![parts.join(if r.random() < 0.7 { ", " } else { " " })];
    }
    let plain = persona.ascii && r.random() < 0.95;
    let letters = language(lang).and_then(|l| l.data["ascii"].as_object());
    let letters = letters.filter(|t| plain && !t.is_empty());
    let keep: HashSet<String> = protect.iter().map(|w| w.to_lowercase()).collect();
    let sad: Vec<String> = lexicon::words(lang, "sad")
        .iter()
        .filter_map(|w| Some(w.as_str()?.to_lowercase()))
        .filter(|w| !w.is_empty())
        .collect();
    let count = parts.len();
    let mut out = Vec::new();
    for (n, mut line) in parts.into_iter().enumerate() {
        let last = n + 1 == count;
        for (word, short) in &persona.abbreviations {
            line = SHORT[word]
                .replace_all(&line, fancy_regex::NoExpand(short))
                .into_owned();
        }
        if let Some(table) = letters {
            let of = |c: char| match table.get(c.encode_utf8(&mut [0; 4])) {
                Some(v) => v.as_str().unwrap_or_default().to_string(),
                None => c.to_string(),
            };
            line = line.chars().map(of).collect();
        }
        if persona.case == Case::Lower {
            let capitals: Vec<String> = if r.random() < 0.3 {
                let all = CAPITALS.find_iter(&line);
                all.map(|m| m.as_str().to_string()).collect()
            } else {
                Vec::new()
            };
            line = lower(&line, lang);
            for c in capitals {
                line = line.replacen(&c.to_lowercase(), &c, 1);
            }
        } else if let Some(c) = line.chars().next().filter(|c| c.is_alphabetic()) {
            line = c.to_uppercase().collect::<String>() + &line[c.len_utf8()..];
        }
        if persona.elong > 0.0 && r.random() < persona.elong * 0.35 {
            let ends: Vec<_> = VOWEL_END.captures_iter(&line).collect();
            if !ends.is_empty() {
                let x = r.choice(&ends);
                if !keep.contains(&x[0].to_lowercase()) {
                    let end = x.get(0).map_or(0, |m| m.end());
                    let more = x[2].repeat(r.randint(1, 3) as usize);
                    line = format!("{}{more}{}", &line[..end], &line[end..]);
                }
            }
        }
        let laughs = |line: &str| LAUGH_END.is_match(&dotless(line));
        let asks = last && question || QUESTION.is_match(&dotless(&line));
        let marked = line.ends_with('?');
        if marked && r.random() > persona.qmark {
            line = line.trim_end_matches('?').trim_end().to_string();
        } else if asks && !marked && r.random() < persona.qmark * 0.8 {
            line.push('?');
        } else if last
            && !asks
            && line.chars().next_back().is_some_and(char::is_alphanumeric)
            && line.chars().count() > 3
            && !laughs(&line)
            && r.random() < persona.punct
        {
            if persona.case != Case::Lower || r.random() < 0.6 {
                line.push('.');
            } else {
                line.push_str(r.choice(&["!", "..", "..."]));
            }
        }
        line = one_laugh(&line);
        let bare = line.trim_end_matches(['.', '!']).to_lowercase();
        if last
            && !line.is_empty()
            && !line.ends_with([')', '(', '!'])
            && !laughs(&line)
            && !sad.iter().any(|s| bare.ends_with(s))
            && r.random() < persona.emoji * 0.45
            && let Some(e) = persona.pick("emo", lang, r)
        {
            line = format!("{line} {e}");
        }
        let mut fixed = None;
        if r.random() < persona.error {
            let words: Vec<String> = WORD
                .find_iter(&line)
                .map(|m| m.as_str().to_string())
                .filter(|w| !keep.contains(&w.to_lowercase()) && !is_laugh(w))
                .collect();
            if !words.is_empty() {
                let w = r.choice(&words);
                let t = typo(w, r);
                if t != *w {
                    line = line.replacen(w, &t, 1);
                    if r.random() < persona.fix {
                        let before = format!("*{w}");
                        let f = r.choice(&[before.clone(), before, format!("{w}*")]).clone();
                        let small = persona.case == Case::Lower;
                        fixed = Some(if small { lower(&f, lang) } else { f });
                    }
                }
            }
        }
        if is_laugh(line.trim()) {
            line = line.to_lowercase();
        }
        out.push(line);
        out.extend(fixed);
    }
    out.retain(|m| !m.trim().is_empty());
    out
}

/// A word put out of a folded text wherever it stands alone.
pub(crate) fn without(text: &str, word: &str) -> String {
    let rx = around(&format!(
        "(?<![a-z0-9])({})(?![a-z0-9])",
        regex::escape(word)
    ));
    let mut out = String::new();
    let mut at = 0;
    for (a, b) in spans(&rx, text, 1) {
        out.push_str(&text[at..a]);
        out.push(' ');
        at = b;
    }
    out + &text[at..]
}
