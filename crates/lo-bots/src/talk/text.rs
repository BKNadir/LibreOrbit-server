//! Letters and expressions as Python's `re` and `unicodedata` see them.

use regex::{Regex, RegexBuilder};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

fn unaccented(text: &str) -> String {
    text.nfkd()
        .filter(|c| canonical_combining_class(*c) == 0)
        .collect()
}

/// Lowercase without accents: cues match messages typed with or without them.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.replace(['İ', 'I', 'ı'], "i").to_lowercase().chars() {
        match c {
            'ß' => out.push_str("ss"),
            'ł' => out.push('l'),
            'ø' => out.push('o'),
            'đ' => out.push('d'),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            c => out.push(c),
        }
    }
    unaccented(&out)
}

/// The other comparison of OpenOrbit's bots: a few letters fewer are replaced.
pub fn bare(text: &str) -> String {
    let lower = text.to_lowercase().replace('ı', "i").replace('ß', "ss");
    unaccented(&lower.replace('ł', "l"))
}

/// Python takes the four Turkish i for one letter when it ignores case.
pub fn dotless(text: &str) -> String {
    text.replace(['ı', 'İ'], "i")
}

/// An expression that ignores case, for a text passed through `dotless`.
pub fn loose(pattern: &str) -> Regex {
    let made = RegexBuilder::new(&dotless(pattern))
        .case_insensitive(true)
        .size_limit(100 << 20)
        .build();
    made.expect("an expression")
}

/// One of the words, not inside a longer one; only good to know whether there is one.
pub fn whole(alternatives: &str) -> String {
    format!(r"(?:^|\W)(?:{alternatives})(?:\W|$)")
}

/// A word whatever its case, wherever it stands.
pub fn any_case(word: &str) -> String {
    let one = |c: char| match c {
        'i' | 'I' | 'ı' | 'İ' => "[iIıİ]".to_string(),
        c => regex::escape(c.encode_utf8(&mut [0; 4])),
    };
    word.chars().map(one).collect()
}

/// An expression that looks around itself.
pub fn around(pattern: &str) -> fancy_regex::Regex {
    fancy_regex::Regex::new(pattern).expect("an expression")
}

/// Where the first group of every match is.
pub fn spans(rx: &fancy_regex::Regex, text: &str, group: usize) -> Vec<(usize, usize)> {
    let all = rx.captures_iter(text).filter_map(Result::ok);
    all.filter_map(|c| c.get(group).map(|m| (m.start(), m.end())))
        .collect()
}

/// The first of each, in order.
pub fn unique<T: PartialEq>(all: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut out = Vec::new();
    for x in all {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}
