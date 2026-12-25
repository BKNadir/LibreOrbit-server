//! A bot's personality (`bot/personality.py`): lasting traits, archetype, play habit, writing style and name; its mood and its memory of the
//! others. The records are the save's own dictionaries.

use crate::languages::{language, pick_mixed};
use crate::name_style as ns;
use crate::{number, round_to};
use lo_core::pyrandom::Random;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub const TRAITS: [&str; 10] = [
    "aggression",
    "rivalry",
    "sociability",
    "patience",
    "risk",
    "loyalty",
    "helpfulness",
    "talkativeness",
    "frugality",
    "ambition",
];

pub struct Archetype {
    pub name: &'static str,
    share: f64,
    traits: [f64; 10],
    pub label: &'static str,
    /// How much it plays, how well.
    pub activity: (f64, f64),
}

const fn archetype(
    name: &'static str,
    share: f64,
    traits: [f64; 10],
    label: &'static str,
    activity: (f64, f64),
) -> Archetype {
    Archetype {
        name,
        share,
        traits,
        label,
        activity,
    }
}

#[rustfmt::skip]
pub const ARCHETYPES: [Archetype; 7] = [
    archetype("grinder", 0.27, [0.35, 0.50, 0.35, 0.85, 0.30, 0.60, 0.50, 0.30, 0.60, 0.75], "PvE grinder", (1.3, 1.15)),
    archetype("hunter", 0.14, [0.90, 0.90, 0.45, 0.40, 0.80, 0.50, 0.30, 0.55, 0.35, 0.70], "PvP hunter", (1.2, 1.0)),
    archetype("social", 0.14, [0.30, 0.35, 0.90, 0.50, 0.40, 0.80, 0.80, 0.90, 0.50, 0.40], "social", (1.0, 0.8)),
    archetype("trader", 0.08, [0.20, 0.55, 0.55, 0.70, 0.35, 0.50, 0.40, 0.50, 0.85, 0.60], "trader", (0.9, 0.95)),
    archetype("quester", 0.16, [0.40, 0.45, 0.40, 0.70, 0.45, 0.55, 0.60, 0.35, 0.55, 0.65], "quester", (1.0, 1.0)),
    archetype("casual", 0.17, [0.30, 0.20, 0.50, 0.35, 0.50, 0.40, 0.55, 0.50, 0.30, 0.25], "casual", (0.55, 0.7)),
    archetype("leader", 0.04, [0.55, 0.75, 0.85, 0.60, 0.55, 0.90, 0.70, 0.75, 0.60, 0.85], "leader", (1.3, 1.0)),
];

/// Habit: share, tendency to be online by hour, minutes of a session.
pub(crate) type Habit = (&'static str, f64, [f64; 24], (f64, f64));
#[rustfmt::skip]
const HABITS: [Habit; 4] = [
    (
        "evening",
        0.40,
        [
            0.4, 0.2, 0.06, 0.06, 0.06, 0.06, 0.06, 0.06, 0.12, 0.12, 0.12, 0.12, 0.2, 0.2, 0.2, 0.2, 0.4, 0.85, 0.85, 0.85, 0.85, 0.85,
            0.85, 0.65,
        ],
        (40.0, 150.0),
    ),
    (
        "night_owl",
        0.20,
        [
            0.85, 0.85, 0.85, 0.6, 0.6, 0.08, 0.08, 0.08, 0.08, 0.08, 0.14, 0.14, 0.14, 0.14, 0.14, 0.25, 0.25, 0.25, 0.25, 0.5, 0.5, 0.8,
            0.8, 0.8,
        ],
        (60.0, 240.0),
    ),
    (
        "daytime",
        0.20,
        [
            0.06, 0.06, 0.06, 0.06, 0.06, 0.06, 0.06, 0.25, 0.65, 0.65, 0.65, 0.65, 0.65, 0.65, 0.65, 0.65, 0.65, 0.4, 0.4, 0.4, 0.2, 0.2,
            0.1, 0.1,
        ],
        (30.0, 120.0),
    ),
    (
        "devoted",
        0.20,
        [
            0.55, 0.55, 0.25, 0.25, 0.25, 0.25, 0.25, 0.55, 0.55, 0.55, 0.8, 0.8, 0.8, 0.8, 0.8, 0.8, 0.8, 0.8, 0.8, 0.8, 0.8, 0.8, 0.8,
            0.8,
        ],
        (90.0, 300.0),
    ),
];

pub fn clamp(v: f64, a: f64, b: f64) -> f64 {
    if v < a {
        a
    } else if v > b {
        b
    } else {
        v
    }
}

/// `round(clamp(v, a, b), digits)` between whole bounds: Python writes a bound that was reached as `0` or `1`, not `0.0`.
fn bounded(v: f64, a: i64, b: f64, digits: usize) -> Value {
    if v < a as f64 {
        json!(a)
    } else if v > b && b.fract() == 0.0 {
        json!(b as i64)
    } else {
        json!(round_to(v.min(b), digits))
    }
}

// ------------------------------------------------------------ names
const NUMBERS: [&str; 34] = [
    "1", "7", "13", "23", "34", "35", "06", "16", "41", "42", "61", "69", "77", "88", "99", "007",
    "123", "1903", "1905", "1907", "1453", "2000", "2003", "2005", "2010", "666", "777", "1923",
    "01", "07", "27", "33", "38", "55",
];

fn leet(s: &str, r: &mut Random, ratio: f64) -> String {
    let digit = |c: char| match c.to_ascii_lowercase() {
        'a' => Some('4'),
        'e' => Some('3'),
        'i' => Some('1'),
        'o' => Some('0'),
        's' => Some('5'),
        't' => Some('7'),
        _ => None,
    };
    s.chars()
        .map(|c| match digit(c) {
            Some(d) if r.random() < ratio => d,
            _ => c,
        })
        .collect()
}

/// A field of a name pattern: `{list}`, `{list_k}` in lowercase, `{a|b}` from two lists, `{list?}` empty half the time, `{leet:list}`.
fn part(field: &str, parts: &Value, r: &mut Random) -> String {
    let (leeted, field) = match field.strip_prefix("leet:") {
        Some(rest) => (true, rest),
        None => (false, field),
    };
    let optional = field.ends_with('?');
    let field = field.trim_end_matches('?');
    let (lower, field) = match field.strip_suffix("_k") {
        Some(rest) => (true, rest),
        None => (false, field),
    };
    if optional && r.random() < 0.5 {
        return String::new();
    }
    let mut all: Vec<&str> = field
        .split('|')
        .filter_map(|a| parts[a].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if all.is_empty() {
        all.push("");
    }
    let mut s = r.choice(&all).to_string();
    if leeted {
        s = leet(&s, r, 0.6);
    }
    if lower { s.to_lowercase() } else { s }
}

/// A name built from the language's own lists and patterns (`mixed`: a language by weight).
pub fn generate_name(r: &mut Random, lang: &str) -> String {
    let l = match language(lang) {
        Some(l) => l,
        None => pick_mixed(r),
    };
    let names = &l.data["names"];
    let none = Vec::new();
    let patterns = names["patterns"].as_array().unwrap_or(&none);
    let weights: Vec<f64> = patterns.iter().map(|p| number(&p[0])).collect();
    let pattern = r.choices(patterns, &weights, 1)[0].clone();
    let mut rest = pattern[1].as_str().unwrap_or_default();
    let mut s = String::new();
    while let Some(i) = rest.find('{') {
        s.push_str(&rest[..i]);
        match rest[i + 1..].find('}') {
            Some(n) if n > 0 => {
                s.push_str(&part(&rest[i + 1..i + 1 + n], &names["parts"], r));
                rest = &rest[i + n + 2..];
            }
            _ => {
                rest = &rest[i + 1..];
            }
        }
    }
    s.push_str(rest);
    s.retain(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if s.len() >= 3 {
        s.truncate(20);
        return s;
    }
    let numbers: Vec<&str> = names["parts"]["number"]
        .as_array()
        .filter(|a| !a.is_empty())
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_else(|| NUMBERS.iter().copied().chain(["21"]).collect());
    s + *r.choice(&numbers)
}

/// `NAME_PATTERN`: 3 to 20 characters, no space, no invisible one, none of the protocol's.
pub fn valid_name(name: &str) -> bool {
    (3..=20).contains(&name.chars().count())
        && !name.chars().any(|c| {
            matches!(c, '\0'..=' ' | '/' | '|' | '<' | '>' | '\\' | '"' | '\u{7f}' | '\u{200b}'..='\u{200f}' | '\u{2028}' | '\u{2029}')
        })
}

// ------------------------------------------------------------ roster
/// A bot's lasting personality: traits around the archetype's averages, habit, writing style.
pub fn generate_personality(r: &mut Random, archetype: Option<&str>, lang: &str) -> Value {
    let names: Vec<usize> = (0..ARCHETYPES.len()).collect();
    let a = match archetype.filter(|a| !a.is_empty()) {
        Some(a) => ARCHETYPES.iter().position(|x| x.name == a).unwrap_or(0),
        None => r.choices(&names, &ARCHETYPES.each_ref().map(|a| a.share), 1)[0],
    };
    let a = &ARCHETYPES[a];
    let mut traits = Map::new();
    for (name, avg) in TRAITS.iter().zip(a.traits) {
        let v = round_to(clamp(r.gauss(avg, 0.14), 0.02, 0.98), 2);
        traits.insert(name.to_string(), json!(v));
    }
    let habits: Vec<usize> = (0..HABITS.len()).collect();
    let habit = r.choices(&habits, &HABITS.each_ref().map(|h| h.1), 1)[0];
    let (talk, anger) = (
        number(&traits["talkativeness"]),
        number(&traits["aggression"]),
    );
    let mut draw = |mu: f64, sigma: f64| round_to(clamp(r.gauss(mu, sigma), 0.0, 1.0), 2);
    let mut style = json!({
        "lowercase": draw(0.6, 0.25),
        "punctuation": draw(0.3, 0.25),
        "abbreviation": draw(0.5, 0.25),
        "emoji": draw(0.3 + talk * 0.2, 0.2),
    });
    style["error"] = bounded(r.gauss(0.08, 0.06), 0, 0.3, 2);
    style["uppercase"] = bounded(r.gauss(0.05 + anger * 0.1, 0.05), 0, 0.4, 2);
    let reaction = round_to(clamp(r.gauss(0.9, 0.35), 0.35, 2.0), 2);
    json!({
        "archetype": a.name, "traits": traits, "habit": HABITS[habit].0, "style": style, "lang": lang, "reaction_sec": reaction,
    })
}

/// What the pack asks of its roster.
#[derive(Default)]
pub struct RosterSpec<'a> {
    pub count: usize,
    /// Weights of the companies MMO, EIC, VRU.
    pub companies: [f64; 3],
    /// Chat language; `mixed`: that of the name.
    pub lang: &'a str,
    pub name_lang: Option<&'a str>,
    /// Names already taken.
    pub existing: &'a [String],
    /// The user's own bots: `{name, company?, archetype?, lang?}`.
    pub special: &'a [Value],
    /// Real players' names by language, in the file's order.
    pub pool: &'a [(String, Vec<String>)],
}

/// The pack's roster `[{no, name, company, personality}]`: the same seed and request give the same one.
pub fn generate_roster(r: &mut Random, spec: &RosterSpec) -> Vec<Value> {
    let count = spec.count;
    let name_lang = spec
        .name_lang
        .filter(|l| !l.is_empty())
        .unwrap_or(spec.lang);
    let mut used: HashSet<String> = spec.existing.iter().map(|a| a.to_lowercase()).collect();
    let text = |o: &Value, k: &str| o[k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let special: Vec<&Value> = spec
        .special
        .iter()
        .filter(|o| !used.contains(&text(o, "name").unwrap_or_default().to_lowercase()))
        .take(count)
        .collect();
    // whole numbers by share (largest remainder), then shuffled: the split holds even in a small roster
    let sum: f64 = spec.companies.iter().sum();
    let total = if sum == 0.0 { 1.0 } else { sum };
    let shares = spec.companies.map(|f| count as f64 * f / total);
    let mut number = shares.map(|p| p as usize);
    let mut order = [0, 1, 2];
    order.sort_by(|&a, &b| {
        let left = |i: usize| shares[i] - number[i] as f64;
        left(b).total_cmp(&left(a))
    });
    let missing = count.saturating_sub(number.iter().sum());
    for i in order.into_iter().take(missing) {
        number[i] += 1;
    }
    let mut companies: Vec<i64> = (0..3)
        .flat_map(|f| std::iter::repeat_n(f as i64 + 1, number[f]))
        .collect();
    r.shuffle(&mut companies);
    let company_of = |o: &Value| o["company"].as_i64().filter(|c| *c != 0);
    for o in &special {
        if let Some(i) = company_of(o).and_then(|c| companies.iter().position(|x| *x == c)) {
            companies.remove(i);
        }
    }
    let mut remaining = companies.into_iter();
    let mut out = Vec::new();
    for no in 1..=count {
        let o = special.get(no - 1).copied();
        let company = o
            .and_then(company_of)
            .or_else(|| remaining.next())
            .unwrap_or_else(|| r.randint(1, 3));
        let names = match language(name_lang) {
            Some(l) => l.code.clone(),
            None => pick_mixed(r).code.clone(),
        };
        let own = o.and_then(|o| text(o, "lang"));
        let chat = own.clone().unwrap_or_else(|| match language(spec.lang) {
            Some(l) => l.code.clone(),
            None => names.clone(),
        });
        let listed = spec
            .pool
            .iter()
            .find(|(l, all)| *l == names && !all.is_empty());
        let real: Vec<&String> = match listed {
            Some((_, all)) => all.iter().collect(),
            None => spec.pool.iter().flat_map(|(_, all)| all).collect(),
        };
        let real: Vec<&String> = real
            .into_iter()
            .filter(|x| !used.contains(&x.to_lowercase()) && ns::is_case_safe(x))
            .collect();
        let name = if let Some(o) = o {
            text(o, "name").unwrap_or_default()
        } else if !real.is_empty() {
            r.choice(&real).to_string()
        } else {
            (0..50)
                .find_map(|_| {
                    let ascii = generate_name(r, &names);
                    let name = ns::decorate(&ascii, r, &names, None);
                    let free = !used.contains(&name.to_lowercase());
                    (free && valid_name(&name) && ns::is_case_safe(&name)).then_some(name)
                })
                .unwrap_or_else(|| format!("Pilot{}", r.randint(1000, 99999)))
        };
        used.insert(name.to_lowercase());
        let archetype = o.and_then(|o| text(o, "archetype"));
        let mut personality = generate_personality(r, archetype.as_deref(), &chat);
        personality["name_lang"] = json!(own.unwrap_or(names));
        let mut x = json!({"no": no, "name": name, "company": company, "personality": personality});
        if o.is_some() {
            x["special"] = json!(true);
        }
        out.push(x);
    }
    out
}

// ------------------------------------------------------------ mood
/// Emotion, its usual value, half-life of a change in seconds.
const EMOTIONS: [(&str, f64, f64); 5] = [
    ("anger", 0.0, 600.0),
    ("morale", 0.6, 1800.0),
    ("boredom", 0.0, 900.0),
    ("fatigue", 0.0, 1e9),
    ("confidence", 0.5, 1200.0),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Emotion {
    Anger,
    Morale,
    Boredom,
    Fatigue,
    Confidence,
}

/// Emotions from 0 to 1: events push them, time brings them back.
#[derive(Clone, Debug)]
pub struct Mood {
    pub values: [f64; 5],
    pub time: f64,
}

impl Mood {
    pub fn new(saved: &Value, time: Option<f64>, now: f64) -> Mood {
        Mood {
            values: EMOTIONS.map(|(k, usual, _)| saved[k].as_f64().unwrap_or(usual)),
            time: time.filter(|t| *t != 0.0).unwrap_or(now),
        }
    }

    pub fn update(&mut self, now: f64) {
        let dt = (now - self.time).max(0.0);
        self.time = now;
        if dt <= 0.0 {
            return;
        }
        for (v, (_, usual, half)) in self.values.iter_mut().zip(EMOTIONS) {
            *v = usual + (*v - usual) * 0.5f64.powf(dt / half);
        }
    }

    pub fn push(&mut self, e: Emotion, by: f64) {
        let v = &mut self.values[e as usize];
        *v = clamp(*v + by, 0.0, 1.0);
    }

    pub fn get(&self, e: Emotion) -> f64 {
        self.values[e as usize]
    }

    pub fn save(&self) -> Value {
        EMOTIONS
            .iter()
            .zip(self.values)
            .map(|((k, _, _), v)| (k.to_string(), json!(round_to(v, 3))))
            .collect::<Map<_, _>>()
            .into()
    }
}

// ------------------------------------------------------------ memory
/// What an event does to a relationship.
fn weight(kind: &str) -> f64 {
    match kind {
        "killed_me" => -0.35,
        "i_killed" => -0.05,
        "helped_me" => 0.25,
        "i_helped" | "clan" => 0.1,
        "chat" => 0.03,
        "insult" => -0.2,
        "praise" => 0.12,
        "group" => 0.08,
        "friend" => 0.2,
        "declined" | "gossip_bad" => -0.08,
        "hunted_together" => 0.05,
        "gossip_good" => 0.06,
        _ => 0.0,
    }
}

const REMEMBERED: usize = 60;
const FORGET_SEC: f64 = 6.0 * 3600.0;

/// Relationships from -1 (grudge) to 1 (friendship), in the save as `{name in lowercase: {d, n: {event: count}, s: last time, name}}`.
#[derive(Clone, Debug, Default)]
pub struct Memory(pub Map<String, Value>);

impl Memory {
    /// Something happened with someone -> the relationship.
    pub fn event(&mut self, name: &str, kind: &str, now: f64, multiplier: f64) -> f64 {
        if name.trim().is_empty() {
            return 0.0;
        }
        let key = name.to_lowercase();
        let e = self
            .0
            .entry(key)
            .or_insert_with(|| json!({"d": 0.0, "n": {}, "s": now, "name": name}));
        let since = now - e["s"].as_f64().unwrap_or(now);
        let mut d = number(&e["d"]);
        if since > 0.0 {
            d *= 0.5f64.powf(since / FORGET_SEC);
        }
        e["d"] = bounded(d + weight(kind) * multiplier, -1, 1.0, 3);
        d = number(&e["d"]);
        e["n"][kind] = json!(e["n"][kind].as_i64().unwrap_or(0) + 1);
        e["s"] = json!(now);
        if self.0.len() > REMEMBERED {
            let oldest = self
                .0
                .iter()
                .min_by(|a, b| number(&a.1["s"]).total_cmp(&number(&b.1["s"])))
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                self.0.shift_remove(&k);
            }
        }
        d
    }

    fn fades(e: &Value, now: f64) -> f64 {
        let dt = (now - number(&e["s"])).max(0.0);
        number(&e["d"]) * 0.5f64.powf(dt / FORGET_SEC)
    }

    pub fn relation(&self, name: &str, now: f64) -> f64 {
        self.0
            .get(&name.to_lowercase())
            .map_or(0.0, |e| Self::fades(e, now))
    }

    pub fn count(&self, name: &str, kind: &str) -> i64 {
        let e = self.0.get(&name.to_lowercase());
        e.and_then(|e| e["n"][kind].as_i64()).unwrap_or(0)
    }

    fn names(&self, keep: impl Fn(f64) -> bool, now: f64) -> Vec<String> {
        self.0
            .values()
            .filter_map(|e| e["name"].as_str())
            .filter(|n| keep(self.relation(n, now)))
            .map(str::to_string)
            .collect()
    }

    pub fn grudges(&self, threshold: f64, now: f64) -> Vec<String> {
        self.names(|d| d <= threshold, now)
    }

    pub fn allies(&self, threshold: f64, now: f64) -> Vec<String> {
        self.names(|d| d >= threshold, now)
    }
}

// ------------------------------------------------------------ habits
/// `str(name or archetype)`: what an old record's missing fields are derived from.
fn identity(p: &Value) -> &str {
    let name = p["_name"].as_str().filter(|s| !s.is_empty());
    name.or(p["archetype"].as_str()).unwrap_or("None")
}

/// The bot's time zone, in hours from the server's: most live on its time.
pub fn time_zone(p: &mut Value) -> i64 {
    if let Some(d) = p["timezone_offset"].as_i64() {
        return d;
    }
    let d = match crc32fast::hash(identity(p).as_bytes()) % 100 {
        0..55 => 0,
        55..70 => -1,
        70..82 => 1,
        82..88 => -2,
        88..93 => 2,
        93..97 => -7,
        _ => 7,
    };
    p["timezone_offset"] = json!(d);
    d
}

const FAMILIES: [&str; 10] = [
    "goliath",
    "vengeance",
    "aegis",
    "citadel",
    "spearhead",
    "leonov",
    "nostromo",
    "piranha",
    "bigboy",
    "solace",
];

/// The ship family the bot likes, so that they do not all fly the same one.
pub fn taste(p: &mut Value) -> String {
    if let Some(z) = p["taste"].as_str() {
        return z.to_string();
    }
    let n = crc32fast::hash(format!("z{}", identity(p)).as_bytes()) as usize;
    let z = FAMILIES[n % FAMILIES.len()];
    p["taste"] = json!(z);
    z.to_string()
}

pub(crate) fn habit(p: &Value) -> &'static Habit {
    let name = p["habit"].as_str().unwrap_or_default();
    HABITS.iter().find(|h| h.0 == name).unwrap_or(&HABITS[0])
}

pub fn activity(p: &Value) -> (f64, f64) {
    let name = p["archetype"].as_str().unwrap_or_default();
    ARCHETYPES
        .iter()
        .find(|a| a.name == name)
        .map_or((1.0, 1.0), |a| a.activity)
}

/// The tendency to be online at an hour of the server.
pub fn online_tendency(p: &mut Value, hour: i64) -> f64 {
    let at = (hour + time_zone(p)).rem_euclid(24) as usize;
    habit(p).2[at] * activity(p).0
}

pub fn session_min(p: &Value, r: &mut Random) -> f64 {
    let (a, b) = habit(p).3;
    r.uniform(a, b)
}

/// One of the scored choices: at a low temperature, nearly always the best.
pub fn softmax_pick<T: Clone>(scores: &[(T, f64)], temperature: f64, r: &mut Random) -> Option<T> {
    let best = scores.iter().map(|s| s.1).fold(f64::NEG_INFINITY, f64::max);
    if scores.is_empty() {
        return None;
    }
    let t = temperature.max(0.02);
    let weights: Vec<f64> = scores.iter().map(|s| ((s.1 - best) / t).exp()).collect();
    let keys: Vec<&T> = scores.iter().map(|s| &s.0).collect();
    Some(r.choices(&keys, &weights, 1)[0].clone())
}
