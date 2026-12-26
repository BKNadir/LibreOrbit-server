//! What a bot knows of the maps and of itself (`bot/talk/knowledge.py`), and how it writes it.

use super::grammar::Slots;
use super::persona::{Persona, seed_of};
use crate::bot::Bot;
use crate::catalog::Catalog;
use lo_core::pyrandom::Random;

pub type Ladder = [(i64, &'static [&'static str])];
pub const SHIPS: &Ladder = &[
    (0, &["liberator", "piranha"]),
    (4, &["piranha", "nostromo"]),
    (7, &["bigboy", "nostromo", "piranha"]),
    (10, &["vengeance", "leonov", "bigboy"]),
    (12, &["goliath", "vengeance"]),
    (15, &["goliath", "aegis", "citadel", "spearhead"]),
];
pub const LASERS: &Ladder = &[
    (0, &["MP-1", "LF-1"]),
    (5, &["MP-1", "LF-2"]),
    (8, &["LF-2", "LF-3"]),
    (11, &["LF-3"]),
];
const NICKS: [(&str, &str); 6] = [
    ("goliath", "goli"),
    ("vengeance", "venge"),
    ("leonov", "leo"),
    ("nostromo", "nosto"),
    ("piranha", "pira"),
    ("liberator", "libe"),
];

pub(crate) fn slots<const N: usize>(all: [(&str, String); N]) -> Slots {
    all.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

pub fn company_name(company: i64) -> &'static str {
    match company {
        1 => "MMO",
        2 => "EIC",
        3 => "VRU",
        _ => "",
    }
}

/// An alien's name without its signs.
pub fn alien_name(name: &str) -> String {
    let kept: String = name
        .chars()
        .filter(|c| c.is_ascii_alphabetic() || *c == ' ')
        .collect();
    kept.trim().to_string()
}

/// The company's maps where the alien (or "boss") lives, most of them first.
pub fn alien_maps(catalog: &Catalog, alien: &str, company: i64) -> Vec<String> {
    let f = if (1..=3).contains(&company) {
        company
    } else {
        1
    };
    let near = (1..5).map(|i| (f - 1) * 4 + i);
    let far = (1..5).map(|i| 16 + (f - 1) * 4 + i);
    let boss = alien == "boss";
    let mut rows = Vec::new();
    for map in near.chain(far) {
        let all = catalog.map_aliens(map).iter();
        let same = all.filter(|(a, _)| {
            alien_name(&a.name).to_lowercase() == alien || boss && a.name.contains("Boss")
        });
        let n: f64 = same.map(|a| a.1).sum();
        if n > 0.0 {
            rows.push((if boss { map as f64 } else { -n }, map));
        }
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    rows.iter().map(|r| catalog.links.name(r.1)).collect()
}

/// What suits a level.
pub fn ladder(table: &Ladder, level: i64, r: &mut Random) -> &'static str {
    let row = table.iter().rev().find(|row| level >= row.0);
    r.choice(row.unwrap_or(&table[0]).1)
}

pub fn ship_name(loot: &str) -> String {
    loot.replace("ship_", "")
}

/// The ship as this pilot writes it: some always say goli, others goliath.
pub fn nick(ship: &str, persona: &Persona) -> String {
    let short = NICKS.iter().find(|n| n.0 == ship);
    match short.filter(|_| persona.own("nick", &[]).random() < 0.5) {
        Some(n) => n.1.to_string(),
        None => ship.to_string(),
    }
}

/// What the bot is doing, as the end of `doing_*`.
pub fn doing(b: &Bot) -> &'static str {
    match b.goal.map_or("resting", |g| g.name()) {
        "quest" => "quest",
        "pvp" | "assist" | "duel" => "pvp",
        "shopping" => "shopping",
        "selling" => "selling",
        "gate" | "mod" => "gate",
        "exploring" => "exploring",
        "resting" => "resting",
        _ => "grinding",
    }
}

const UNITS: [&str; 10] = [
    "", "bir", "iki", "üç", "dört", "beş", "altı", "yedi", "sekiz", "dokuz",
];
const TENS: [&str; 10] = [
    "", "on", "yirmi", "otuz", "kırk", "elli", "altmış", "yetmiş", "seksen", "doksan",
];

/// The last word of a number as Turkish says it, or the word itself.
fn spoken(word: &str) -> String {
    let start = word.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let Ok(n) = word[start..].parse::<u64>() else {
        return word.to_lowercase();
    };
    let said = if n == 0 {
        "sıfır"
    } else if n % 10 != 0 {
        UNITS[(n % 10) as usize]
    } else if n % 100 != 0 {
        TENS[(n / 10 % 10) as usize]
    } else if n % 1000 != 0 {
        "yüz"
    } else if n % 1_000_000 != 0 {
        "bin"
    } else if n % 1_000_000_000 != 0 {
        "milyon"
    } else {
        "milyar"
    };
    said.to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    /// "in 2-3"
    Locative,
    /// "from 2-3"
    Ablative,
    /// "to 2-3"
    Dative,
}

/// 2-3 -> 2-3'te: the vowel follows the spoken word's last one, t after a hard consonant.
pub fn turkish(word: &str, ending: Ending, between: &str) -> String {
    let w = spoken(word);
    let vowel = w.chars().rev().find(|c| "aıoueiöü".contains(*c));
    let v = if vowel.is_some_and(|c| "aıou".contains(c)) {
        'a'
    } else {
        'e'
    };
    let last = w.chars().next_back();
    let is = |all: &str| last.is_some_and(|c| all.contains(c));
    let d = if is("fstkçşhp") { 't' } else { 'd' };
    match ending {
        Ending::Locative => format!("{word}{between}{d}{v}"),
        Ending::Ablative => format!("{word}{between}{d}{v}n"),
        Ending::Dative => {
            let between = if between == " " { "'" } else { between };
            let y = if is("aıoueiöü") { "y" } else { "" };
            format!("{word}{between}{y}{v}")
        }
    }
}

/// The inflected maps and years of the languages that need them.
pub fn add_endings(f: &mut Slots, lang: &str, persona: &Persona) {
    if lang != "tr" {
        return;
    }
    let mut own = Random::new(seed_of(&["sep", &persona.name.to_lowercase()]));
    let between = *own.choice(&["'", "", " ", "'"]);
    let close = if between == " " { "'" } else { between };
    let mut add = |key: &str, all: &[(&str, Ending)], between: &str| {
        let Some(word) = f.get(key).filter(|v| !v.is_empty()).cloned() else {
            return;
        };
        for (end, ending) in all {
            f.insert(format!("{key}_{end}"), turkish(&word, *ending, between));
        }
    };
    use Ending::{Ablative, Dative, Locative};
    for key in ["map", "map1"] {
        let all = [("de", Locative), ("e", Dative), ("den", Ablative)];
        add(key, &all, between);
    }
    add("since", &[("den", Ablative), ("de", Locative)], close);
}
