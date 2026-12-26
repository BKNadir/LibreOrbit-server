//! Reading a message (`bot/talk/nlu.py`): its language, what it does (a greeting, a question, an insult...), its topics and what it names.
//!
//! The cues of every language are tried on every message; the language with the most of them is the message's.

use super::facts::Facts;
use super::lexicon;
use super::persona::Persona;
use super::style::without;
use super::text::{around, fold, spans, unique, whole};
use crate::gear::list;
use crate::name_style::{is_mentioned, plain};
use lo_core::pyrandom::Random;
use regex::{Regex, RegexSet, RegexSetBuilder};
use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

const SHIPS: [(&str, &[&str]); 21] = [
    ("goliath", &["goliath", "goli", "golli"]),
    (
        "vengeance",
        &["vengeance", "venge", "vengi", "veng", "venga"],
    ),
    ("leonov", &["leonov", "leo", "leonof"]),
    ("bigboy", &["bigboy", "big boy", "bigb"]),
    ("nostromo", &["nostromo", "nosto", "nostro"]),
    ("piranha", &["piranha", "pira", "piranya"]),
    ("liberator", &["liberator", "libe", "libo"]),
    ("phoenix", &["phoenix", "fönix", "phonix", "fenix"]),
    ("aegis", &["aegis"]),
    ("citadel", &["citadel", "cita"]),
    ("spearhead", &["spearhead", "spear"]),
    ("solace", &["solace"]),
    ("diminisher", &["diminisher", "dimi"]),
    ("sentinel", &["sentinel"]),
    ("spectrum", &["spectrum"]),
    ("venom", &["venom"]),
    ("cyborg", &["cyborg"]),
    ("tartarus", &["tartarus"]),
    ("pusat", &["pusat"]),
    ("yamato", &["yamato"]),
    ("defcom", &["defcom"]),
];
const ALIENS: [(&str, &[&str]); 13] = [
    ("streuner", &["streuner", "stru", "streu", "streuneri"]),
    ("lordakia", &["lordakia", "lorda", "lordak"]),
    ("saimon", &["saimon", "saimo"]),
    ("mordon", &["mordon"]),
    ("devolarium", &["devolarium", "devo", "devolar"]),
    ("sibelon", &["sibelon"]),
    ("sibelonit", &["sibelonit", "sibelo"]),
    ("lordakium", &["lordakium"]),
    ("kristallin", &["kristallin", "kristal"]),
    ("kristallon", &["kristallon"]),
    ("cubikon", &["cubikon", "kubikon"]),
    ("protegit", &["protegit"]),
    ("boss", &["boss", "bosslar", "bosses", "bossu"]),
];
const ACTS: [&str; 25] = [
    "greet",
    "bye",
    "back",
    "brb",
    "thanks",
    "congrats",
    "yes",
    "no",
    "insult",
    "botq",
    "rollcall",
    "complain",
    "howareyou",
    "sorry",
    "wow",
    "sad",
    "newbie",
    "brag",
    "agree",
    "ask",
    "blame",
    "helpq",
    "wish",
    "likeq",
    "presence",
];
const TOPICS: [&str; 40] = [
    "ship", "laser", "shield", "drone", "pet", "map", "alien", "boss", "quest", "uri", "credits",
    "honor", "level", "clan", "company", "gate", "pvp", "lag", "event", "age", "origin", "job",
    "playtime", "food", "sleep", "music", "football", "weather", "doing", "realname", "tired",
    "school", "start", "best", "money", "game", "quiet", "ore", "ammo", "bored",
];
/// What a question about a thing wants to know.
const FACTS: [&str; 7] = ["get", "price", "what", "sell", "make", "reward", "xp"];
/// The most telling first.
const QUESTIONS: [&str; 10] = [
    "q_which",
    "q_worth",
    "q_where",
    "q_how",
    "q_why",
    "q_when",
    "q_howmuch",
    "q_who",
    "q_what",
    "q_yn",
];
/// The most precise first.
const TOPIC_ORDER: [&str; 41] = [
    "howareyou",
    "age",
    "origin",
    "job",
    "school",
    "playtime",
    "realname",
    "doing",
    "boss",
    "alien",
    "laser",
    "ammo",
    "ship",
    "drone",
    "pet",
    "ore",
    "shield",
    "gate",
    "quest",
    "uri",
    "credits",
    "money",
    "honor",
    "level",
    "clan",
    "pvp",
    "company",
    "start",
    "lag",
    "event",
    "food",
    "sleep",
    "tired",
    "bored",
    "music",
    "football",
    "weather",
    "quiet",
    "map",
    "best",
    "game",
];
/// Asked of someone, they are questions without a mark.
const PERSONAL: [&str; 15] = [
    "age", "origin", "job", "school", "playtime", "realname", "level", "ship", "clan", "doing",
    "music", "food", "sleep", "tired", "football",
];

static MAP: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| around(r"(?i)(?<![\w-])([1-5])\s*[-xX/]\s*([1-8xX]|bl)(?![\d])"));
static LASER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(lf|mp|sl|sll)\s*-?\s*(0?[1-4])\b").expect("lasers"));
static COMPANY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(mmo|eic|vru|mars|earth|venus)\b").expect("companies"));
static NUMBER: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| around(r"(?<![\w-])([0-9]{1,4})(?![\w-])"));
static LAUGH: LazyLock<Regex> = LazyLock::new(|| {
    let all = concat!(
        r"(?i)^(\W*(x+d+|xd|lo+l+|lmao+|rofl|kek|ha(ha)+h?|a?h(ah)+a?|he(he)+|sj(sj)+s?|s(js)+j?|as[dfgh]{2,}\w*|jaja+|ja(ja)+|",
        r"хаха+|ахах\w*|kk+|rs(rs)+|mdr|ptdr|:d+|xdd+|:p|\^\^)\W*)+$"
    );
    Regex::new(all).expect("laughs")
});
static SMASH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[asdfghjklşi]{6,}$").expect("keys"));

struct Alias {
    rx: fancy_regex::Regex,
    of: Vec<(String, &'static str)>,
}

impl Alias {
    fn new(table: &[(&'static str, &[&str])]) -> Alias {
        let mut of: Vec<(&str, &'static str)> = Vec::new();
        for (k, all) in table {
            of.extend(all.iter().map(|a| (*a, *k)));
        }
        of.sort_by_key(|(a, _)| std::cmp::Reverse(a.chars().count()));
        let of: Vec<_> = of.into_iter().map(|(a, k)| (fold(a), k)).collect();
        let all: Vec<String> = of.iter().map(|(a, _)| regex::escape(a)).collect();
        let rx = format!(r"(?<!\w)({})(?:[a-z]{{0,4}})?(?!\w)", all.join("|"));
        Alias {
            rx: around(&rx),
            of,
        }
    }

    fn get(&self, word: &str) -> Option<&'static str> {
        self.of.iter().find(|a| a.0 == word).map(|a| a.1)
    }

    fn find(&self, text: &str) -> Vec<&'static str> {
        let all = spans(&self.rx, text, 1).into_iter();
        unique(all.filter_map(|(a, b)| self.get(&text[a..b])))
    }
}

static SHIP: LazyLock<Alias> = LazyLock::new(|| Alias::new(&SHIPS));
static ALIEN: LazyLock<Alias> = LazyLock::new(|| Alias::new(&ALIENS));

/// A cue's word as an expression on a folded text; a word ending in `*` starts longer ones.
fn cue(word: &str) -> String {
    let Some(rx) = word.strip_prefix("re:") else {
        let word = fold(word);
        return match word.strip_suffix('*') {
            Some(start) => regex::escape(start) + r"\w*",
            None => regex::escape(&word),
        };
    };
    // The letters are folded, not what follows a backslash.
    let (mut out, mut plain) = (String::new(), String::new());
    let mut all = rx.chars();
    while let Some(c) = all.next() {
        if c == '\\' {
            out.push_str(&fold(&std::mem::take(&mut plain)));
            out.push(c);
            out.extend(all.next());
        } else {
            plain.push(c);
        }
    }
    out + &fold(&plain)
}

/// Every cue of every language: cue, language.
static CUES: LazyLock<(Vec<(&'static str, &'static str)>, RegexSet)> = LazyLock::new(|| {
    let mut by_cue: Vec<(&'static str, Vec<(&'static str, String)>)> = Vec::new();
    for (lang, d) in lexicon::DATA.iter() {
        for (name, words) in d["nlu"].as_object().into_iter().flatten() {
            let words = list(words).iter().filter_map(|w| w.as_str());
            let all: Vec<String> = words.map(cue).collect();
            if all.is_empty() {
                continue;
            }
            let row = (*lang, whole(&all.join("|")));
            match by_cue.iter_mut().find(|c| c.0 == name) {
                Some(c) => c.1.push(row),
                None => by_cue.push((name, vec![row])),
            }
        }
    }
    let rows = by_cue
        .into_iter()
        .flat_map(|(c, all)| all.into_iter().map(move |(l, rx)| ((c, l), rx)));
    let (names, all): (Vec<_>, Vec<_>) = rows.unzip();
    let set = RegexSetBuilder::new(all)
        .size_limit(500 << 20)
        .dfa_size_limit(50 << 20)
        .build();
    (names, set.expect("the cues"))
});

/// The common words of every language: never the start of a name.
static STOP: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let all = lexicon::DATA.iter().flat_map(|d| list(&d.1["nlu"]["stop"]));
    all.filter_map(|w| w.as_str()).map(fold).collect()
});

pub fn is_laugh(text: &str) -> bool {
    let f = fold(text);
    laughs(&f)
}

fn laughs(f: &str) -> bool {
    LAUGH.is_match(f) || f.split_whitespace().count() == 1 && SMASH.is_match(f)
}

#[derive(Clone, Debug, Default)]
pub struct Msg {
    pub text: String,
    /// Folded.
    pub f: String,
    pub acts: BTreeSet<&'static str>,
    pub topics: BTreeSet<&'static str>,
    pub kind: Option<&'static str>,
    pub question: bool,
    pub you: bool,
    pub all: bool,
    pub me: bool,
    pub after: bool,
    /// It follows an answer: its topic comes from there.
    pub inherited: bool,
    pub sure: bool,
    pub favorite: bool,
    pub want: bool,
    /// Things named (`facts`).
    pub entities: Vec<String>,
    pub asked: BTreeSet<&'static str>,
    pub maps: Vec<String>,
    pub ships: Vec<&'static str>,
    pub lasers: Vec<String>,
    pub aliens: Vec<&'static str>,
    pub companies: Vec<i64>,
    pub numbers: Vec<i64>,
    pub names: Vec<String>,
    pub laugh: bool,
    pub lang: Option<&'static str>,
}

impl Msg {
    /// What the message mainly does.
    pub fn main(&self) -> &'static str {
        let words = self.f.split_whitespace().count();
        let does = |k: &str| self.acts.contains(k);
        let first = [
            "botq", "insult", "brb", "back", "bye", "congrats", "thanks", "sorry",
        ];
        for k in first {
            if does(k) && !(self.question && matches!(k, "back" | "bye") && words > 4) {
                return k;
            }
        }
        if does("greet") && (words <= 4 || !self.question) {
            return if does("howareyou") {
                "howareyou"
            } else {
                "greet"
            };
        }
        if does("howareyou") {
            return "howareyou";
        }
        if does("rollcall") {
            return "rollcall";
        }
        if does("wish") && !self.question {
            return "wish";
        }
        if let Some(k) = ["blame", "helpq", "likeq"].into_iter().find(|k| does(k)) {
            return k;
        }
        if self.question {
            return "question";
        }
        let last = [
            "complain", "brag", "newbie", "sad", "wow", "yes", "no", "agree",
        ];
        if let Some(k) = last.into_iter().find(|k| does(k)) {
            return k;
        }
        if self.laugh { "laugh" } else { "statement" }
    }

    /// The leading topic.
    pub fn topic(&self) -> Option<&'static str> {
        TOPIC_ORDER.into_iter().find(|k| self.topics.contains(k))
    }
}

/// A name written the short way: "elif" for elifkasirga. The words used.
fn short_mention(name: &str, words: &[String]) -> Vec<String> {
    let base = plain(name);
    let base = fold(if base.is_empty() { name } else { &base });
    let s: String = base
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect();
    let hit = words.iter().filter(|w| s.len() >= 5 && s.starts_with(*w));
    hit.cloned().collect()
}

/// `names`: those of the bots that may be called.
pub fn read(text: &str, names: &[&str], facts: &Facts) -> Msg {
    let mut m = Msg {
        text: text.to_string(),
        f: fold(text),
        ..Msg::default()
    };
    let mut f = m.f.clone();
    if !names.is_empty() {
        let mut hit = Vec::new();
        let called = names.iter().filter(|n| is_mentioned(n, text));
        m.names = called.map(|n| n.to_string()).collect();
        if m.names.is_empty() {
            let words: Vec<String> = f
                .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
                .filter(|w| w.len() >= 4 && !STOP.contains(*w))
                .filter(|w| SHIP.get(w).is_none() && ALIEN.get(w).is_none())
                .filter(|w| facts.find(w).is_empty())
                .map(str::to_string)
                .collect();
            for n in names {
                let used = short_mention(n, &words);
                if !used.is_empty() {
                    m.names.push(n.to_string());
                }
                hit.extend(used);
            }
        }
        // The rest is read without the names in it.
        for n in &m.names {
            let mut all = vec![fold(n), fold(&plain(n))];
            all.extend(hit.iter().cloned());
            let mut all = unique(all);
            all.sort_by_key(|v| std::cmp::Reverse(v.chars().count()));
            for v in all.iter().filter(|v| v.chars().count() >= 3) {
                f = without(&f, v);
            }
        }
    }
    let mut langs: Vec<(&'static str, f64)> = Vec::new();
    for i in CUES.1.matches(&f) {
        let (cue, lang) = CUES.0[i];
        let n = if cue == "stop" { 0.5 } else { 1.0 };
        match langs.iter_mut().find(|l| l.0 == lang) {
            Some(l) => l.1 += n,
            None => langs.push((lang, n)),
        }
        if ACTS.contains(&cue) {
            m.acts.insert(cue);
        } else if TOPICS.contains(&cue) {
            m.topics.insert(cue);
        } else if let Some(at) = QUESTIONS.iter().position(|q| *q == cue) {
            let old = m.kind.and_then(|k| QUESTIONS.iter().position(|q| *q == k));
            if old.is_none_or(|old| at < old) {
                m.kind = Some(cue);
            }
        } else if FACTS.contains(&cue) {
            m.asked.insert(cue);
        } else {
            match cue {
                "me" => m.me = true,
                "after" => m.after = true,
                "you" => m.you = true,
                "all" => m.all = true,
                "sure" => m.sure = true,
                "fav" => m.favorite = true,
                "want" => m.want = true,
                _ => {}
            }
        }
    }
    let rank = |l: &(&str, f64)| (l.1, l.0 == "en");
    let mut best: Option<(&'static str, f64)> = None;
    for l in langs {
        if best.is_none_or(|b| rank(&l) > rank(&b)) {
            best = Some(l);
        }
    }
    m.lang = best.map(|l| l.0);
    let personal = PERSONAL.iter().chain(&["weather"]);
    m.question = text.trim_end().ends_with('?')
        || m.kind.is_some()
        || m.acts.contains("ask")
        || (m.you || m.all) && personal.into_iter().any(|t| m.topics.contains(t));
    for c in MAP.captures_iter(text).filter_map(Result::ok) {
        m.maps.push(format!("{}-{}", &c[1], c[2].to_uppercase()));
    }
    m.ships = SHIP.find(&f);
    let laser = |c: regex::Captures| {
        let n = c[2].trim_start_matches('0').to_string();
        format!("{}-{n}", c[1].to_uppercase())
    };
    m.lasers = unique(LASER.captures_iter(&f).map(laser));
    m.aliens = ALIEN.find(&f);
    let company = |c: regex::Match| match c.as_str().to_lowercase().as_str() {
        "mmo" | "mars" => 1,
        "eic" | "earth" => 2,
        _ => 3,
    };
    m.companies = unique(COMPANY.find_iter(&f).map(company));
    let rest = MAP.replace_all(&f, " ");
    let numbers = spans(&NUMBER, &rest, 1).into_iter();
    m.numbers = numbers
        .filter_map(|(a, b)| rest[a..b].parse().ok())
        .collect();
    let boss = m.aliens == ["boss"];
    for (there, topic) in [
        (!m.ships.is_empty(), "ship"),
        (!m.lasers.is_empty(), "laser"),
        (!m.aliens.is_empty(), if boss { "boss" } else { "alien" }),
        (!m.maps.is_empty(), "map"),
        (!m.companies.is_empty(), "company"),
    ] {
        if there {
            m.topics.insert(topic);
        }
    }
    // "delta force": not a gate.
    let gates = !m.asked.is_empty() || m.kind.is_some() || m.want;
    let all = facts.find(&f).into_iter();
    m.entities = all
        .filter(|k| gates || facts.entity(k).is_none_or(|e| e.kind != "gate"))
        .map(str::to_string)
        .collect();
    let named = m.entities.iter().filter_map(|k| facts.entity(k));
    m.topics.extend(named.filter_map(|e| e.topic()));
    if !m.entities.is_empty() && (m.want || !m.asked.is_empty()) {
        m.question = true;
    }
    m.laugh = laughs(&f);
    m
}

/// How a player writes someone else's name: without its decoration, often only its first part, each in their own way.
pub fn short_name(name: &str, writer: &Persona) -> String {
    let simple = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    let base = if !name.is_empty() && name.chars().all(simple) {
        name.to_string()
    } else {
        Some(plain(name))
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| name.to_string())
    };
    let mut own: Random = writer.own("short", &[&name.to_lowercase()]);
    if own.random() >= 0.5 {
        return base;
    }
    let mut parts = vec![String::new()];
    let mut before = ' ';
    for c in base.chars() {
        let cut = "._-".contains(c) || c.is_ascii_digit();
        if cut || before.is_ascii_lowercase() && c.is_ascii_uppercase() {
            parts.push(String::new());
        }
        if !cut {
            parts.last_mut().expect("never empty").push(c);
        }
        before = c;
    }
    let long = parts.into_iter().find(|p| p.chars().count() >= 3);
    long.unwrap_or(base)
}
