//! The small grammar of the chat lines (`bot/talk/grammar.py`).
//!
//! `(a|b)` one of them, `[x]` an optional part, `{slot}` a field (without it the pattern is not used), `<class>` a word of the bot's own,
//! `@act` another act, `//` where the line may be cut in two messages.

use super::lexicon;
use super::persona::Persona;
use super::text::around;
use lo_core::pyrandom::Random;
use regex::{Captures, Regex};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// The fields of a line; an empty one is a missing one.
pub type Slots = BTreeMap<String, String>;

enum Node {
    Text(String),
    One(Vec<Vec<Node>>),
    Maybe(Vec<Vec<Node>>),
    Split,
    Slot(String),
    Word(String),
    Act(String),
}

static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    let all = r"\(|\)|\[|\]|\||\{[a-z_0-9]+\}|<[a-z_0-9]+>|@[a-z_0-9]+|//|[^()\[\]|{<@/]+|[{<@/]";
    Regex::new(all).expect("an expression")
});

fn parse(tokens: &[&str], mut i: usize, stop: &str) -> (Vec<Vec<Node>>, usize) {
    let (mut all, mut now) = (Vec::new(), Vec::new());
    while i < tokens.len() {
        let t = tokens[i];
        if t == stop {
            break;
        }
        let inside = |a: &str| t[1..].strip_suffix(a).filter(|x| !x.is_empty());
        match t.as_bytes()[0] {
            b'|' => all.push(std::mem::take(&mut now)),
            b'(' => {
                let (sub, end) = parse(tokens, i + 1, ")");
                now.push(Node::One(sub));
                i = end;
            }
            b'[' => {
                let (sub, end) = parse(tokens, i + 1, "]");
                now.push(Node::Maybe(sub));
                i = end;
            }
            b'/' if t == "//" => now.push(Node::Split),
            b'{' if inside("}").is_some() => now.push(Node::Slot(t[1..t.len() - 1].into())),
            b'<' if inside(">").is_some() => now.push(Node::Word(t[1..t.len() - 1].into())),
            b'@' if t.len() > 1 => now.push(Node::Act(t[1..].into())),
            _ => now.push(Node::Text(t.into())),
        }
        i += 1;
    }
    all.push(now);
    (all, i)
}

fn tree(pattern: &str) -> Vec<Vec<Node>> {
    let tokens: Vec<&str> = TOKEN.find_iter(pattern).map(|m| m.as_str()).collect();
    parse(&tokens, 0, "").0
}

pub struct Expander<'a> {
    slots: &'a Slots,
    persona: &'a Persona,
    lang: &'a str,
    optional: f64,
    depth: usize,
}

impl<'a> Expander<'a> {
    pub fn new(slots: &'a Slots, persona: &'a Persona, lang: &'a str, optional: f64) -> Self {
        Expander {
            slots,
            persona,
            lang,
            optional,
            depth: 0,
        }
    }

    /// The line, or `None` when a field is missing.
    pub fn run(&mut self, pattern: &str, r: &mut Random) -> Option<String> {
        self.one_of(&tree(pattern), r)
    }

    fn one_of(&mut self, all: &[Vec<Node>], r: &mut Random) -> Option<String> {
        let mut out = String::new();
        for n in r.choice(all) {
            match n {
                Node::Text(t) => out.push_str(t),
                Node::One(all) => out.push_str(&self.one_of(all, r)?),
                Node::Maybe(all) => {
                    if r.random() < self.optional {
                        out.push_str(&self.one_of(all, r).unwrap_or_default());
                    }
                }
                Node::Split => out.push_str(" // "),
                Node::Slot(k) => out.push_str(self.slots.get(k).filter(|v| !v.is_empty())?),
                Node::Word(k) => out.push_str(self.persona.pick(k, self.lang, r)?),
                Node::Act(k) => {
                    let all = lexicon::act(self.lang, k);
                    let act = if all.is_empty() {
                        None
                    } else {
                        r.choice(all).as_str()
                    };
                    let act = act.filter(|_| self.depth <= 6)?;
                    // A field missing below leaves it counted, as in OpenOrbit.
                    self.depth += 1;
                    out.push_str(&self.one_of(&tree(act), r)?);
                    self.depth -= 1;
                }
            }
        }
        Some(out)
    }
}

static LAUGHS: LazyLock<Regex> = LazyLock::new(|| {
    let one = |w: &str| format!(r"({w})\b(?:\s+{w}\b)+");
    let all = ["lol", "xd", "haha", "kek", "lmao", "jaja", "kkk"].map(one);
    Regex::new(&format!(r"(?i)\b(?:{})", all.join("|"))).expect("an expression")
});

/// "lol lol" -> "lol".
pub(crate) fn one_laugh(text: &str) -> String {
    let first = |c: &Captures| {
        let mut said = c.iter().skip(1).flatten();
        said.next().map_or("", |m| m.as_str()).to_string()
    };
    LAUGHS.replace_all(text, first).into_owned()
}

/// The spaces and the punctuation of a line.
pub fn tidy(text: &str) -> String {
    macro_rules! rx {
        ($p:literal) => {{
            static RX: LazyLock<fancy_regex::Regex> = LazyLock::new(|| around($p));
            &*RX
        }};
    }
    let text = rx!(r"[ \t]+").replace_all(text, " ");
    let text = rx!(r" +([,!?.;])(?=\s|$)").replace_all(&text, "$1");
    let text = rx!(r"([,])(?=\S)").replace_all(&text, "$1 ");
    let text = rx!(r",\s*,").replace_all(&text, ",");
    let text = one_laugh(&rx!(r"([?!])\s*,").replace_all(&text, "$1"));
    let text = rx!(r"^\s*[,]\s*").replace_all(&text, "");
    let text = rx!(r"\s*//\s*").replace_all(&text, " // ");
    let text = rx!(r"^(//\s*)+|(\s*//)+$").replace_all(text.trim(), "");
    let text = rx!(r"(//\s*){2,}").replace_all(text.trim(), "// ");
    text.trim_matches([' ', ',']).to_string()
}
