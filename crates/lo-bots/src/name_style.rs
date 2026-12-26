//! Names as on real servers (`bot/name_style.py`): the decoration of an ASCII name, and the plain name behind a decorated one.

use lo_core::pyrandom::Random;
use std::collections::HashMap;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// The share of decorated names by language.
fn style_rate(lang: &str) -> f64 {
    match lang {
        "tr" => 0.5,
        "de" => 0.6,
        "ru" => 0.55,
        "es" | "pt" => 0.4,
        _ => 0.45,
    }
}

const WRAPS: [(f64, &str, &str); 23] = [
    (15.0, "-»", "«-"),
    (6.0, "-=", "=-"),
    (4.0, ".:", ":."),
    (2.0, ".::", "::."),
    (5.0, "**", "**"),
    (5.0, "*", "*"),
    (4.0, "#", ""),
    (2.0, "×", "×"),
    (2.0, "==", "=="),
    (2.0, "--", "--"),
    (4.0, "-", "-"),
    (1.0, "((", "))"),
    (1.0, "..", ".."),
    (2.0, "★", "★"),
    (1.0, "亗", "亗"),
    (1.0, "ッ", "ッ"),
    (1.0, "【", "】"),
    (1.0, "「", "」"),
    (1.0, "_", "_"),
    (1.0, "˘°*", "*°˘"),
    (1.0, "٠", "٠"),
    (1.0, "•", "•"),
    (1.0, "†", "†"),
];
const SUFFIXES: [(f64, &str); 7] = [
    (4.0, "ツ"),
    (3.0, "ᵀᴹ"),
    (3.0, "™"),
    (1.0, "彡"),
    (1.0, "☆"),
    (1.0, "®"),
    (1.0, "亗"),
];
/// Between two words: Hangul filler (twice), ideographic space, then visible ones.
const SEPARATORS: [&str; 8] = ["\u{3164}", "\u{3164}", "\u{3000}", "×", "_", ".", "•", "-"];
const UPPER: [(char, &str); 19] = [
    ('A', "ΛΔ"),
    ('B', "β"),
    ('C', "Ç"),
    ('D', "ÐĐ"),
    ('E', "ΣΞ"),
    ('G', "Ģ"),
    ('H', "Ħ"),
    ('I', "Ι"),
    ('K', "Ķ"),
    ('L', "Ł"),
    ('N', "И"),
    ('O', "ØΘ"),
    ('R', "Я"),
    ('S', "ŞŠ"),
    ('T', "ŦƬ"),
    ('U', "Ц"),
    ('W', "Ш"),
    ('Y', "¥"),
    ('Z', "Ź"),
];
const LOWER: [(char, &str); 19] = [
    ('a', "α"),
    ('b', "в"),
    ('c', "¢"),
    ('e', "єε"),
    ('h', "н"),
    ('i', "ι"),
    ('k', "кĸ"),
    ('l', "łℓ"),
    ('m', "м"),
    ('n', "ηи"),
    ('o', "σø"),
    ('p', "ρ"),
    ('r', "я"),
    ('s', "ѕ"),
    ('t', "т"),
    ('u', "υ"),
    ('w', "ω"),
    ('y', "у"),
    ('x', "х"),
];
const SMALL_CAPS: &str = "ᴀʙᴄᴅᴇfɢʜɪᴊᴋʟᴍɴᴏᴘqʀsᴛᴜᴠᴡxʏᴢ";
const CYRILLIC: [(&str, &str); 34] = [
    ("shch", "щ"),
    ("sh", "ш"),
    ("ch", "ч"),
    ("zh", "ж"),
    ("kh", "х"),
    ("ts", "ц"),
    ("yu", "ю"),
    ("ya", "я"),
    ("yo", "ё"),
    ("a", "а"),
    ("b", "б"),
    ("v", "в"),
    ("g", "г"),
    ("d", "д"),
    ("e", "е"),
    ("z", "з"),
    ("i", "и"),
    ("y", "й"),
    ("k", "к"),
    ("l", "л"),
    ("m", "м"),
    ("n", "н"),
    ("o", "о"),
    ("p", "п"),
    ("r", "р"),
    ("s", "с"),
    ("t", "т"),
    ("u", "у"),
    ("f", "ф"),
    ("h", "х"),
    ("c", "к"),
    ("w", "в"),
    ("x", "кс"),
    ("j", "дж"),
];
const MAX_LEN: usize = 20;

fn small_cap(c: char) -> Option<char> {
    let i = (c as u32).checked_sub('a' as u32)?;
    SMALL_CAPS.chars().nth(i as usize)
}

/// A fancy letter -> its Latin ones.
static REVERSE: LazyLock<HashMap<char, String>> = LazyLock::new(|| {
    let mut out: HashMap<char, String> = HashMap::new();
    for (l, all) in UPPER.iter().chain(&LOWER) {
        for c in all.chars() {
            out.entry(c)
                .or_insert_with(|| l.to_ascii_lowercase().to_string());
        }
    }
    for (l, c) in ('a'..='z').zip(SMALL_CAPS.chars()) {
        out.entry(c).or_insert_with(|| l.to_string());
    }
    for (l, c) in CYRILLIC {
        let mut all = c.chars();
        if let (Some(c), None) = (all.next(), all.next()) {
            out.entry(c).or_insert_with(|| l.to_string());
        }
    }
    let fixed = "ж zh ш sh щ shch ч ch ц ts ю yu я ya ё yo ы y э e х h ł l ø o ß b ı i đ d ð d ŧ t ħ h ꜰ f ꜱ s";
    let words: Vec<&str> = fixed.split(' ').collect();
    for w in words.chunks(2) {
        out.insert(w[0].chars().next().expect("a letter"), w[1].to_string());
    }
    out
});

/// "DarkHunter_77" -> Dark, Hunter, 77 (an ASCII name).
fn split_words(name: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut before: Option<char> = None;
    for c in name.chars() {
        if matches!(c, '_' | '.' | '-') {
            out.push(String::new());
            before = None;
            continue;
        }
        let cut = before.is_some_and(|b| {
            b.is_ascii_lowercase() && c.is_ascii_uppercase()
                || b.is_ascii_alphabetic() && c.is_ascii_digit()
                || b.is_ascii_digit() && c.is_ascii_alphabetic()
        });
        if cut {
            out.push(String::new());
        }
        out.last_mut().expect("never empty").push(c);
        before = Some(c);
    }
    out.retain(|w| !w.is_empty());
    out
}

pub(crate) fn swap_letters(s: &str, r: &mut Random) -> String {
    if r.random() < 0.2 {
        return s
            .chars()
            .map(|c| small_cap(c.to_ascii_lowercase()).unwrap_or(c))
            .collect();
    }
    let ratio = r.uniform(0.35, 0.9);
    let mut out = String::new();
    for c in s.chars() {
        let table: &[(char, &str)] = if c.is_uppercase() { &UPPER } else { &LOWER };
        match table.iter().find(|(l, _)| *l == c) {
            Some((_, like)) if r.random() < ratio => {
                let like: Vec<char> = like.chars().collect();
                out.push(*r.choice(&like));
            }
            _ => out.push(c),
        }
    }
    out
}

/// The name of a clan between two of the usual signs.
pub(crate) fn wrapped(s: &str, r: &mut Random) -> String {
    let (_, on, last) = r.choices(&WRAPS[..8], &WRAPS.map(|w| w.0)[..8], 1)[0];
    format!("{on}{s}{last}")
}

/// What looks like this capital letter.
pub(crate) fn lookalikes(c: char) -> Option<&'static str> {
    UPPER.iter().find(|(l, _)| *l == c).map(|(_, s)| *s)
}

pub fn to_cyrillic(s: &str) -> String {
    let s = s.to_lowercase();
    let (mut rest, mut out) = (s.as_str(), String::new());
    while let Some(first) = rest.chars().next() {
        if let Some((l, c)) = CYRILLIC.iter().find(|(l, _)| rest.starts_with(l)) {
            out.push_str(c);
            rest = &rest[l.len()..];
        } else {
            out.push(first);
            rest = &rest[first.len_utf8()..];
        }
    }
    out
}

/// Python's `str.capitalize`.
fn capitalize(s: &str) -> String {
    let mut all = s.chars();
    match all.next() {
        Some(c) => c
            .to_uppercase()
            .chain(all.as_str().to_lowercase().chars())
            .collect(),
        None => String::new(),
    }
}

/// Decorates an ASCII name at the language's rate; `tag`: the clan's, sometimes put at the end.
pub fn decorate(name: &str, r: &mut Random, lang: &str, tag: Option<&str>) -> String {
    if r.random() >= style_rate(lang) {
        return name.to_string();
    }
    for _ in 0..6 {
        let mut s = name.to_string();
        let part = split_words(&s);
        if lang == "ru" && r.random() < 0.45 {
            s = to_cyrillic(&s);
            if r.random() < 0.5 {
                s = capitalize(&s);
            }
        } else if r.random() < 0.55 {
            if r.random() < 0.35 {
                s = s.to_uppercase();
            }
            s = swap_letters(&s, r);
        }
        if part.len() > 1 && r.random() < 0.3 {
            let between = *r.choice(&SEPARATORS);
            let n = part[0].chars().count();
            let head: String = s.chars().take(n).collect();
            let tail: String = s.chars().skip(n).collect();
            s = format!("{head}{between}{tail}");
        }
        if r.random() < 0.55 {
            let weights = WRAPS.map(|w| w.0);
            let (_, on, last) = r.choices(&WRAPS, &weights, 1)[0];
            s = format!("{on}{s}{last}");
        }
        if r.random() < 0.18 {
            let weights = SUFFIXES.map(|w| w.0);
            s.push_str(r.choices(&SUFFIXES, &weights, 1)[0].1);
        }
        if let Some(tag) = tag.filter(|t| !t.is_empty())
            && r.random() < 0.1
        {
            s.push_str(&format!("[{tag}]"));
        }
        if (3..=MAX_LEN).contains(&s.chars().count()) && is_case_safe(&s) {
            return s;
        }
    }
    name.to_string()
}

/// The game compares names in lowercase: "ß" in capitals is "SS", such a name would not be found.
pub fn is_case_safe(name: &str) -> bool {
    let lower = name.to_lowercase();
    name.to_uppercase().to_lowercase() == lower && lower.chars().count() == name.chars().count()
}

/// The Latin lowercase skeleton of a decorated name: "-»Ajαх«-" -> "ajax".
pub fn plain(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let lower: Vec<char> = c.to_lowercase().collect();
        let known = REVERSE.get(&c).or_else(|| match lower[..] {
            [l] => REVERSE.get(&l),
            _ => None,
        });
        match known {
            Some(l) => out.push_str(l),
            None => {
                let base: String = c.nfkd().filter(|x| !is_combining_mark(*x)).collect();
                out.push_str(&base.to_lowercase());
            }
        }
    }
    out.retain(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    out
}

/// Is the name in the message, whole or by its skeleton, on word boundaries?
pub fn is_mentioned(name: &str, msg: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let (m, whole) = (msg.to_lowercase(), name.to_lowercase());
    let found = m.match_indices(&whole).any(|(i, _)| {
        !m[..i].chars().next_back().is_some_and(word)
            && !m[i + whole.len()..].chars().next().is_some_and(word)
    });
    if found {
        return true;
    }
    let s = plain(name);
    if s.len() < 3 || s == whole {
        return false;
    }
    m.split_whitespace().any(|w| {
        let w = plain(w);
        w == s || s.len() >= 5 && w.starts_with(&s)
    })
}
