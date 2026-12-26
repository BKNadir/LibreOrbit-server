//! The conversations of the bots without a language model (`bot/talk/dialog.py`): who answers a message, with what, in which language and when.
//!
//! A bot's line carries its meaning (`Meta`), so the bots answer each other as they answer the players: one asks where the Lordakia are, another
//! names the right maps, the first one thanks. A follow-up ("why?") goes to the bot that answered; after a bot's question the player's next words
//! are its answer.

use super::alike::ratio;
use super::facts::{Speaker, grind_maps};
use super::grammar::{Expander, Slots, tidy};
use super::knowledge::{
    LASERS, SHIPS, add_endings, alien_maps, company_name, doing, ladder, nick, ship_name, slots,
};
use super::lexicon;
use super::nlu::{Msg, read, short_name};
use super::persona::Persona;
use super::style::messages;
use super::text::fold;
use crate::bot::Bot;
use crate::crowd::Crowd;
use crate::goals::Goal;
use crate::personality::Emotion;
use crate::society::{Channel, Line};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

// ------------------------------------------------------------ the numbers (`params.py`)
const ADDRESSED_QUESTION: f64 = 0.99;
const ADDRESSED_OTHER: f64 = 0.97;
const OPEN_QUESTION: f64 = 0.15;
const SECOND_ANSWER: f64 = 0.18;
const GREET_REPLY: f64 = 0.13;
const GREET_EXTRA: f64 = 0.25;
const STATEMENT_REPLY: f64 = 0.045;
const LAUGH_REPLY: f64 = 0.12;
const BYE_REPLY: f64 = 0.5;
const BACK_REPLY: f64 = 0.45;
const BOT_ACCUSATION: f64 = 0.85;
const INSULT_REPLY: f64 = 0.75;
const ASK_BACK: f64 = 0.35;
const ACK: f64 = 0.55;
const SHARE: f64 = 0.45;
const BOT_REPLY: f64 = 0.72;
const BOT_REACT: f64 = 0.3;
const EVENT_REACT: f64 = 0.6;
const FOLLOW_UP: f64 = 0.25;
const OPINION: f64 = 0.35;
const DEFEND: f64 = 0.4;
/// The lines of one exchange between bots.
pub(super) const MAX_DEPTH: i64 = 5;
/// The same opener in one channel.
pub(super) const CHANNEL_TOPIC_SEC: f64 = 1200.0;
pub(super) const OPENERS_PER_MIN: f64 = 0.46;
pub(super) const QUIET_AFTER_PLAYER: f64 = 60.0;
pub(super) const OPENER_SEC: f64 = 420.0;
/// Letters read in a second.
const READING: f64 = 18.0;
const THINKING: (f64, f64) = (1.6, 0.7);
const BUSY_SEC: f64 = 9.0;
const LATE: f64 = 0.06;
const SPLIT_GAP: (f64, f64) = (1.2, 3.5);
const OPTIONAL: f64 = 0.5;
const SIMILAR_WINDOW: usize = 400;
const REPEAT_SEC: f64 = 2700.0;
pub(super) const COMPLAINT_SEC: f64 = 1200.0;
const TRIES: usize = 6;

const GAME: [&str; 25] = [
    "alien", "boss", "ship", "laser", "shield", "drone", "pet", "gate", "quest", "uri", "credits",
    "money", "honor", "level", "clan", "pvp", "company", "start", "map", "best", "event", "lag",
    "game", "ore", "ammo",
];
const PERSONAL: [&str; 14] = [
    "age",
    "origin",
    "job",
    "school",
    "playtime",
    "realname",
    "music",
    "food",
    "sleep",
    "tired",
    "football",
    "weather",
    "doing",
    "howareyou",
];
const SHIP_ORDER: [&str; 11] = [
    "phoenix",
    "liberator",
    "piranha",
    "nostromo",
    "bigboy",
    "leonov",
    "vengeance",
    "goliath",
    "aegis",
    "citadel",
    "spearhead",
];
const OPINIONS: [&str; 9] = [
    "ans_laser",
    "ans_ship",
    "ans_pick",
    "ans_worth_yes",
    "ans_worth_no",
    "ans_map",
    "ans_level",
    "ans_where_alien",
    "ans_where_boss",
];

/// The act that answers a question about the bot.
fn about_self(topic: &str) -> Option<&'static str> {
    Some(match topic {
        "age" => "self_age",
        "origin" => "self_origin",
        "playtime" => "self_playtime",
        "realname" => "self_realname",
        "ship" => "self_ship",
        "level" => "self_level",
        "clan" => "self_clan",
        "laser" => "self_laser",
        "uri" | "credits" | "money" => "self_money",
        "company" => "self_company",
        "map" => "self_map",
        "doing" => "doing",
        "job" | "school" => "self_job",
        "music" => "self_music",
        "food" => "self_food",
        "sleep" | "tired" => "self_sleep",
        "football" => "self_football",
        "weather" => "self_weather",
        "pvp" => "self_pvp",
        "howareyou" => "howareyou",
        _ => return None,
    })
}

fn reaction(topic: Option<&str>) -> Option<&'static str> {
    Some(match topic? {
        "food" => "react_food",
        "sleep" | "tired" => "react_sleep",
        "school" | "job" => "react_work",
        "football" => "react_football",
        "weather" => "react_weather",
        "lag" => "react_lag",
        "music" => "react_music",
        "pvp" => "react_pvp",
        "company" => "react_company",
        "alien" | "boss" | "map" | "quest" | "event" => "react_game",
        "uri" | "credits" | "level" => "react_grind",
        "ship" => "react_ship",
        "quiet" => "react_quiet",
        "bored" => "react_bored",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    Opener,
    Event,
    Answer,
    #[default]
    React,
    AskBack,
    FollowUp,
    Opinion,
    End,
    Callout,
    Lfg,
}

/// What a bot's line means.
#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub kind: Kind,
    pub act: String,
    pub lang: String,
    pub topic: Option<&'static str>,
    pub question: bool,
    pub reply_to: Option<String>,
    pub depth: i64,
    pub acts: &'static [&'static str],
    pub asks: Option<&'static str>,
    pub aliens: Vec<&'static str>,
    pub ships: Vec<&'static str>,
    /// Said to everybody.
    pub all: bool,
    pub after: bool,
    /// How the others react: usually, one who dislikes the bot, an aggressive one.
    pub react: Option<&'static str>,
    pub spite: Option<&'static str>,
    pub fierce: Option<&'static str>,
    pub foe: Option<String>,
    /// "sure" or "why"; on an answer, that it answers one.
    pub follow: Option<&'static str>,
    /// The question it answers.
    pub question_key: Option<String>,
    pub asked: Option<Arc<Msg>>,
    pub slots: Slots,
}

pub(super) struct Turn {
    t: f64,
    who: String,
    bot: bool,
    reply_to: Option<String>,
}

/// What was said lately, and who waits for an answer.
#[derive(Default)]
pub(crate) struct State {
    /// Time, simplified line, bot.
    pub(super) recent: Vec<(f64, String, i64)>,
    pub(super) turns: HashMap<String, Vec<Turn>>,
    /// The last word of a player, by conversation and anywhere.
    pub(super) player_at: HashMap<String, f64>,
    /// Player -> their last question and the bot that answered.
    pub(super) last_topic: HashMap<String, (f64, Msg, Option<String>)>,
    /// Player -> the bot that asked them, its topic, where.
    pub(super) expect: HashMap<String, (f64, String, &'static str, Channel)>,
    /// Player -> their last line that named something.
    pub(super) named: HashMap<String, (f64, Msg)>,
    pub(super) opened: HashMap<i64, f64>,
    pub(super) acked: HashMap<Option<String>, f64>,
    pub(super) shared: HashMap<(i64, &'static str), f64>,
    pub(super) opined: HashMap<Option<String>, f64>,
    pub(super) opener_acts: HashMap<(i64, &'static str), f64>,
    pub(super) channel_topics: HashMap<(String, &'static str), f64>,
    pub(super) complained: Option<f64>,
    personas: Vec<Option<Arc<Persona>>>,
}

impl State {
    /// When somebody last wrote there.
    pub(super) fn last_turn(&self, key: &str) -> Option<f64> {
        self.turns.get(key)?.last().map(|t| t.t)
    }
}

/// Lets the old ones go when there are too many.
pub(super) fn thin<K: std::hash::Hash + Eq>(
    all: &mut HashMap<K, f64>,
    most: usize,
    now: f64,
    sec: f64,
) {
    if all.len() > most {
        all.retain(|_, t| now - *t < sec);
    }
}

/// A line to build and send.
#[derive(Default)]
pub(crate) struct Say<'a> {
    pub slots: Slots,
    /// The bot's own when missing.
    pub lang: Option<&'a str>,
    pub to: Option<&'a str>,
    pub meta: Meta,
    /// What it read before.
    pub heard: &'a str,
    pub delay: Option<f64>,
    pub question: bool,
    pub priority: bool,
    /// It must not ask back: the other one just did.
    pub no_ask: bool,
}

/// Who wrote, as the bots know them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Voice {
    pub uid: i64,
    pub name: String,
    pub company: i64,
    pub clan_tag: String,
    pub admin: bool,
}

type Move = (String, Slots);

fn only(act: impl Into<String>) -> Option<Move> {
    Some((act.into(), Slots::new()))
}

fn one(act: &str, key: &str, value: String) -> Option<Move> {
    Some((act.to_string(), slots([(key, value)])))
}

pub(crate) fn simple(text: &str) -> String {
    let mut out = String::new();
    let mut number = false;
    for c in fold(text).chars().filter(|c| !"'’`".contains(*c)) {
        if c.is_numeric() {
            if !number {
                out.push('#');
            }
            number = true;
        } else {
            number = false;
            out.push(if c.is_alphanumeric() { c } else { ' ' });
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn similar(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (x, y): (HashSet<&str>, HashSet<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    let (both, any) = (x.intersection(&y).count(), x.union(&y).count());
    if x.len() >= 3 && y.len() >= 3 && both as f64 / any as f64 >= 0.6 {
        return true;
    }
    a.chars().count() >= 12 && b.chars().count() >= 12 && ratio(a, b) >= 0.8
}

fn words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// "2-3" for a usual map; nobody names a gate's.
pub(crate) fn map_label(name: &str) -> Option<String> {
    let b = name.as_bytes();
    let usual = b.len() == 3 && (b'1'..=b'5').contains(&b[0]) && b[1] == b'-';
    (usual && (b'1'..=b'8').contains(&b[2])).then(|| name.to_string())
}

/// The language the bot answers in; nothing when it does not understand.
fn answers_in(p: &Persona, lang: Option<&str>) -> Option<&'static str> {
    match lang {
        None => Some(p.lang),
        Some(l) if l == p.lang => Some(p.lang),
        Some("en") if p.english => Some("en"),
        _ => None,
    }
}

fn best_laser(b: &Bot) -> String {
    let all = b.gear()["laser"].as_object().into_iter().flatten();
    let mut best: Option<String> = None;
    let rank = |x: &str| (x.starts_with("LF"), x.chars().next_back());
    for (loot, _) in all {
        let name = loot.rsplit("laser_").next().unwrap_or(loot).to_uppercase();
        if best.as_ref().is_none_or(|b| rank(&name) > rank(b)) {
            best = Some(name);
        }
    }
    best.unwrap_or_else(|| "LF-1".into())
}

fn fighting(b: &Bot) -> bool {
    let hunts = matches!(b.goal, Some(Goal::Grinding | Goal::Pvp));
    hunts && b.body.as_ref().is_some_and(|s| s.target.is_some())
}

/// The bot is on its way to this player's call for help.
fn helping(b: &Bot, name: &str) -> bool {
    let name = name.to_lowercase();
    let same = |n: Option<&str>| n.is_some_and(|n| n.to_lowercase() == name);
    let going = b.goal == Some(Goal::Assist) && !b.plan.finished;
    let will = &b.k["intent"];
    let plan = &will["plan"];
    going && same(b.plan.name.as_deref())
        || will["target"] == "assist"
            && same(plan["name"].as_str())
            && !lo_save::truthy(&plan["finished"])
}

/// A question about the bot, made from a topic.
fn question_on(text: &str, topic: &'static str) -> Msg {
    let mut m = Msg {
        text: text.to_string(),
        f: fold(text),
        question: true,
        you: true,
        ..Msg::default()
    };
    m.topics.insert(topic);
    m
}

pub(crate) fn room_key(channel: Channel, route: Option<&str>) -> String {
    format!("r|{}", route.unwrap_or(channel.name()))
}

fn pair_key(a: &str, b: &str) -> String {
    let mut pair = [a.to_lowercase(), b.to_lowercase()];
    pair.sort();
    format!("w|{}|{}", pair[0], pair[1])
}

fn round_key(name: &str, now: f64) -> String {
    format!("{name}|{now:.1}")
}

/// Python's `max` with a key drawn once for each: the first of the best.
pub(crate) fn best_drawn<T: Copy>(all: &[T], mut key: impl FnMut(T) -> f64) -> Option<T> {
    let mut best: Option<(f64, T)> = None;
    for x in all {
        let k = key(*x);
        if best.is_none_or(|b| k > b.0) {
            best = Some((k, *x));
        }
    }
    best.map(|b| b.1)
}

/// Python's `sorted` with a key drawn once for each, the greatest first.
pub(crate) fn ranked<T: Copy>(all: &[T], mut key: impl FnMut(T) -> f64) -> Vec<T> {
    let mut out: Vec<(f64, T)> = all.iter().map(|x| (-key(*x), *x)).collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|x| x.1).collect()
}

impl Crowd {
    pub(crate) fn persona(&mut self, i: usize) -> Arc<Persona> {
        let all = &mut self.talk.state.personas;
        if all.len() < self.bots.len() {
            all.resize(self.bots.len(), None);
        }
        let b = &self.bots[i];
        match &all[i] {
            Some(p) if p.name == b.name() => p.clone(),
            _ => {
                let p = Arc::new(Persona::new(b.name(), &b.k["personality"]));
                all[i] = Some(p.clone());
                p
            }
        }
    }

    /// The bot's line for an act, as the messages it sends; nothing without a pattern, a field, or anything new to say.
    ///
    /// What is sent is compared: no line of two words or more twice in `REPEAT_SEC`, by anyone, none twice by the same bot in 20 minutes, nothing
    /// close to a line of three words. `relax`: a direct answer, only its own lines and the last 90 seconds count.
    fn compose(
        &mut self,
        i: usize,
        act: &str,
        lang: &str,
        s: &Say,
        fields: &Slots,
        relax: bool,
    ) -> Option<Vec<String>> {
        let patterns = lexicon::act(lang, act);
        if patterns.is_empty() {
            return None;
        }
        let strict = !relax && matches!(s.meta.kind, Kind::Opener | Kind::Event);
        let brief = !relax && s.meta.kind == Kind::Callout;
        let (p, now, uid) = (self.persona(i), self.now, self.bots[i].uid());
        let recent = &mut self.talk.state.recent;
        recent.drain(..recent.len().saturating_sub(SIMILAR_WINDOW));
        recent.retain(|x| now - x.0 < 3.0 * 3600.0);
        let within = |sec: f64| {
            let near = recent.iter().filter(move |x| now - x.0 < sec);
            near.map(|x| x.1.clone()).collect::<HashSet<String>>()
        };
        let fresh = within(if brief { 30.0 } else { 90.0 });
        let lately = if brief {
            fresh.clone()
        } else {
            within(if relax { 90.0 } else { REPEAT_SEC })
        };
        let own = recent
            .iter()
            .filter(|x| x.2 == uid && now - x.0 < 1200.0 && !brief);
        let mine: HashSet<String> = own.map(|x| x.1.clone()).collect();
        let facts = self.pack.catalog.clone();
        let protect: Vec<&str> = fields.values().map(String::as_str).collect();
        let mut ex = Expander::new(fields, &p, lang, OPTIONAL * (0.6 + 0.8 * p.verbose));
        let r = &mut self.bots[i].r;
        for _ in 0..TRIES {
            let pattern = r.choice(patterns).as_str().unwrap_or_default();
            let line = ex.run(pattern, r).filter(|t| !t.is_empty());
            let Some(line) = line.map(|t| tidy(&t)).filter(|t| !t.is_empty()) else {
                continue;
            };
            let out = messages(&line, &p, r, s.question, lang, &protect);
            if out.is_empty() {
                continue;
            }
            let mut sent: Vec<String> = out.iter().map(|m| simple(m)).collect();
            let joined = out.join(" ");
            let whole = simple(&joined);
            let stale =
                |x: &String| mine.contains(x) || (strict || words(x) >= 2) && lately.contains(x);
            if sent.iter().any(stale) || stale(&whole) {
                continue;
            }
            let n = words(&whole);
            if n <= 2 && fresh.contains(&whole) && whole.chars().count() > 3 {
                continue;
            }
            let recent = &mut self.talk.state.recent;
            if n >= 3 && !relax && !brief && recent.iter().any(|x| similar(&whole, &x.1)) {
                continue;
            }
            let asks = |t: &String| t.trim_end().ends_with('?');
            if s.no_ask && (out.last().is_some_and(asks) || read(&joined, &[], &facts.facts).you) {
                continue;
            }
            if sent.len() > 1 {
                sent.push(whole);
            }
            recent.extend(sent.into_iter().map(|m| (now, m, uid)));
            return Some(out);
        }
        None
    }

    /// The time to read, think and type the first message.
    fn reply_delay(&mut self, i: usize, heard: &str, text: &str) -> f64 {
        let p = self.persona(i);
        let b = &mut self.bots[i];
        let busy = fighting(b);
        let r = &mut b.r;
        let mut t = heard.chars().count() as f64 / READING
            + r.gauss(THINKING.0.ln(), THINKING.1).exp()
            + text.chars().count() as f64 / p.cps;
        if busy {
            t += r.uniform(0.3, 1.0) * BUSY_SEC;
        }
        if r.random() < LATE {
            t += r.uniform(15.0, 70.0);
        }
        t
    }

    /// Builds a line and lets it go when it is typed -> when the last message does.
    pub(crate) fn say(
        &mut self,
        i: usize,
        act: &str,
        channel: Channel,
        now: f64,
        mut s: Say,
    ) -> Option<f64> {
        let p = self.persona(i);
        let lang = s.lang.unwrap_or(p.lang).to_string();
        let mut fields = self.own_slots(i, &p);
        fields.extend(std::mem::take(&mut s.slots));
        add_endings(&mut fields, &lang, &p);
        let mut out = self.compose(i, act, &lang, &s, &fields, false);
        if out.is_none() && (s.priority || s.meta.reply_to.is_some()) {
            // Rather a line said before than silence.
            out = self.compose(i, act, &lang, &s, &fields, true);
        }
        let out = out?;
        if s.meta.act.is_empty() {
            s.meta.act = act.to_string();
        }
        if s.meta.lang.is_empty() {
            s.meta.lang = lang;
        }
        s.meta.question |= s.question;
        let delay = match s.delay {
            Some(d) => d,
            None => self.reply_delay(i, s.heard, &out[0]),
        };
        let (mut t, mut last, count) = (now + delay, None, out.len());
        let mut meta = Some(s.meta);
        for (n, m) in out.into_iter().enumerate() {
            if n > 0 {
                let (a, b) = SPLIT_GAP;
                t += self.bots[i].r.uniform(a, b) + m.chars().count() as f64 / p.cps;
            }
            let line = Line {
                to: s.to.map(str::to_string),
                priority: s.priority,
                meta: meta.take_if(|_| n + 1 == count).map(Box::new),
                ..Line::new(i, channel, m, t)
            };
            if !self.queue(line) {
                return last;
            }
            last = Some(t);
        }
        last
    }

    fn own_slots(&self, i: usize, p: &Persona) -> Slots {
        let b = &self.bots[i];
        let bio = &p.bio;
        let mut f = slots([
            ("level", b.level().to_string()),
            ("ship", nick(&self.ship_of(i), p)),
            ("company", company_name(b.company()).to_string()),
            ("age", bio.age.to_string()),
            ("city", bio.city.clone()),
            ("city_from", bio.city_from.clone()),
            ("since", bio.since.to_string()),
            ("job", bio.job.clone()),
            ("years", (2026 - bio.since).max(1).to_string()),
            ("tag", b.clan_tag().to_string()),
            ("home", format!("{}-1", b.company())),
        ]);
        if let Some(map) = map_label(&b.catalog().links.name(b.map())) {
            f.insert("map".into(), map);
        }
        f
    }

    fn ship_of(&self, i: usize) -> String {
        ship_name(
            self.bots[i].gear()["ship"]
                .as_str()
                .unwrap_or("ship_phoenix"),
        )
    }

    /// The company of a pilot by name, 0 when nobody knows.
    pub(crate) fn company_of(&self, name: &str) -> i64 {
        match self.find(name) {
            Some(b) => self.bots[b].company(),
            None => self.society.person_named(name).map_or(0, |p| p.company),
        }
    }

    fn level_of(&self, name: &str) -> i64 {
        match self.find(name) {
            Some(b) => self.bots[b].level(),
            None => self.society.person_named(name).map_or(0, |p| p.level),
        }
    }

    fn mood_of(&self, i: usize, p: &Persona) -> &'static str {
        let mood = &self.bots[i].mood;
        if mood.get(Emotion::Anger) > 0.6 {
            return "bad";
        }
        if mood.get(Emotion::Fatigue) > 0.6 {
            return "tired";
        }
        // The same for half an hour.
        let half = (self.now as i64 / 1800).to_string();
        if p.own("mood", &[&half]).random() < 0.7 {
            "good"
        } else {
            "meh"
        }
    }

    // ------------------------------------------------------------ choosing the move
    fn game_answer(&mut self, i: usize, m: &Msg, asker: &str, lang: &str) -> Option<Move> {
        let p = self.persona(i);
        let catalog = self.pack.catalog.clone();
        let own = |x: i64, or: i64| if x == 0 { or } else { x };
        let company = own(self.company_of(asker), self.bots[i].company());
        let mut level = own(self.level_of(asker), 5);
        let topic = m.topic();
        if let (Some("level" | "map"), Some(n @ 1..=30)) = (topic, m.numbers.first()) {
            level = *n;
        }
        let b = &mut self.bots[i];
        // A new pilot does not always know.
        let knows = b.level() >= 3 || b.r.random() < 0.6;
        let best = m.topics.contains("best");
        let where_after = m.inherited && m.kind == Some("q_where");
        let unknown = || only("dunno_game");
        let pick = |s: &str| one("ans_pick", "item", nick(s, &p));
        let hunting = |b: &mut Bot| {
            let maps = grind_maps(&catalog, company, level);
            b.r.choice(&maps).clone()
        };
        match topic? {
            "alien" | "boss" => {
                let alien = m.aliens.first().copied().unwrap_or("boss");
                self.where_alien(i, alien, company, knows)
            }
            "map" if !m.aliens.is_empty() => self.where_alien(i, m.aliens[0], company, knows),
            "ship" => {
                if where_after {
                    return only("ans_where_buy");
                }
                let yes_no = m.kind == Some("q_yn") && !m.ships.is_empty() && !m.after;
                if m.kind == Some("q_worth") || yes_no {
                    let s = m.ships.first().copied().unwrap_or("goliath");
                    let act = if worth(&p, s) {
                        "ans_worth_yes"
                    } else {
                        "ans_worth_no"
                    };
                    return one(act, "item", nick(s, &p));
                }
                let bot = self.find(asker);
                if m.after || m.ships.is_empty() && m.kind == Some("q_which") && bot.is_some() {
                    let base = match (m.ships.first(), bot) {
                        (Some(s), _) => Some(s.to_string()),
                        (None, Some(o)) => Some(self.ship_of(o)),
                        (None, None) => self.society.ship_of(asker).map(|s| ship_name(&s)),
                    };
                    if let Some(s) = base.and_then(|s| next_ship(&s, &p)) {
                        return one("ans_ship", "item", nick(s, &p));
                    }
                }
                if m.ships.len() >= 2 {
                    let two = &m.ships[..2];
                    let mut sorted = two.to_vec();
                    sorted.sort();
                    return pick(p.opinion(&format!("vs_{}", sorted.join("_")), two));
                }
                if best {
                    let all = ["goliath", "goliath", "citadel", "aegis"];
                    return pick(p.opinion("best_ship", &all));
                }
                let mut own = super::persona::drawn(&[&p.name, "ship", &level.to_string()]);
                one("ans_ship", "item", nick(ladder(SHIPS, level, &mut own), &p))
            }
            "laser" => {
                if where_after {
                    return only("ans_where_buy");
                }
                if m.lasers.len() >= 2 {
                    let rank = |x: &String| (x.starts_with("LF"), x.chars().next_back());
                    let mut by_worth = m.lasers[..2].to_vec();
                    let mut sorted = by_worth.clone();
                    sorted.sort();
                    by_worth.sort_by_key(rank);
                    let topic = format!("vs_{}", sorted.join("_"));
                    let all = [&by_worth[1], &by_worth[1], &by_worth[0]];
                    return one("ans_pick", "item", p.opinion(&topic, &all).clone());
                }
                if best {
                    return one("ans_pick", "item", "LF-3".into());
                }
                if let (Some(l), Some("q_worth" | "q_yn")) = (m.lasers.first(), m.kind) {
                    return one("ans_worth_yes", "item", l.clone());
                }
                let mut own = super::persona::drawn(&[&p.name, "laser", &level.to_string()]);
                one("ans_laser", "item", ladder(LASERS, level, &mut own).into())
            }
            "drone" | "pet" | "shield" if where_after => only("ans_where_buy"),
            t @ ("drone" | "pet" | "shield") => {
                if knows {
                    only(format!("ans_{t}"))
                } else {
                    unknown()
                }
            }
            t @ ("uri" | "money" | "honor") => {
                let act = if t == "honor" { "ans_honor" } else { "ans_uri" };
                let n = if level >= 10 { 5 } else { 3 };
                one(act, "map1", format!("{company}-{n}"))
            }
            "credits" => {
                let n = if level < 6 { 2 } else { 4 };
                one("ans_credits", "map1", format!("{company}-{n}"))
            }
            "level" => one("ans_level", "map1", hunting(b)),
            t if t == "start" || m.acts.contains("newbie") => {
                let s = [
                    ("map1", format!("{company}-1")),
                    ("alien", "streuner".into()),
                ];
                Some(("ans_start".into(), slots(s)))
            }
            "quest" => one("ans_quest", "map1", format!("{company}-1")),
            "gate" if knows => only("ans_gate"),
            "gate" => unknown(),
            "pvp" => {
                let map = *b.r.choice(&["4-1", "4-2", "4-3", "4-4", "4-5"]);
                one("ans_pvp", "map1", map.into())
            }
            "company" => one("ans_company", "company", company_name(b.company()).into()),
            "clan" if b.clan_tag().is_empty() => only("ans_clan"),
            "clan" => one("ans_clan_have", "tag", b.clan_tag().to_string()),
            "map" => one("ans_map", "map1", hunting(b)),
            "lag" => only("react_lag"),
            "event" => {
                let calendar = &catalog.calendar;
                let on: Vec<String> = calendar
                    .active(self.now)
                    .into_iter()
                    .filter(|k| calendar.event(k).is_some())
                    .collect();
                if on.is_empty() {
                    return only("ans_event_none");
                }
                let names: Vec<String> = on.iter().map(|k| self.event_name(lang, k)).collect();
                let k = self.bots[i].r.randrange(0, on.len() as i64) as usize;
                let days = calendar.time_left(&on[k], self.now).div_euclid(86400);
                let left = (1..20).contains(&days).then(|| days.to_string());
                let names = names[..names.len().min(2)].join(", ");
                let s = [("event", names), ("n", left.unwrap_or_default())];
                Some(("ans_event".into(), slots(s)))
            }
            "best" | "game" => only("opinion"),
            _ => None,
        }
    }

    fn where_alien(&mut self, i: usize, alien: &str, company: i64, knows: bool) -> Option<Move> {
        let mut maps = alien_maps(&self.pack.catalog, alien, company);
        if maps.is_empty() {
            return one("dunno_alien", "alien", alien.into());
        }
        if !knows {
            return only("dunno_game");
        }
        let r = &mut self.bots[i].r;
        maps.truncate(*r.choice(&[1, 2, 2, 3]));
        let between = if r.random() < 0.5 { " " } else { ", " };
        let act = if alien == "boss" {
            "ans_where_boss"
        } else {
            "ans_where_alien"
        };
        let s = [
            ("alien", alien.to_string()),
            ("maps", maps.join(between)),
            ("map1", maps[0].clone()),
        ];
        Some((act.into(), slots(s)))
    }

    /// The short name of an event for the players of a language.
    pub(crate) fn event_name(&self, lang: &str, key: &str) -> String {
        let k = format!("ev_{key}");
        let known = lexicon::name(lang, &k).or_else(|| lexicon::name("en", &k));
        if let Some(n) = known {
            return n.to_string();
        }
        let event = self.pack.catalog.calendar.event(key);
        without_brackets(event.and_then(|e| e.data["name"].as_str()).unwrap_or(key)).to_lowercase()
    }

    /// The answer to a question about the bot itself.
    fn self_answer(&mut self, i: usize, m: &Msg) -> Option<Move> {
        let p = self.persona(i);
        let act = about_self(m.topic()?)?;
        let b = &self.bots[i];
        match act {
            "howareyou" => only(format!("howareyou_{}", self.mood_of(i, &p))),
            "doing" => only(format!("doing_{}", doing(b))),
            "self_job" => only(format!("self_{}", p.bio.occupation)),
            "self_playtime" if p.bio.returning => only("self_playtime_back"),
            "self_clan" if b.clan_tag().is_empty() => only("self_noclan"),
            "self_map" if !matches!(m.kind, Some("q_where") | None) => None,
            "self_laser" => one("self_laser", "item", best_laser(b)),
            "self_food" if m.favorite => only("self_fav_food"),
            act => only(act),
        }
    }

    /// What the bot says to a message, if anything.
    fn answer(&mut self, i: usize, m: &Msg, asker: &str, called: bool, lang: &str) -> Option<Move> {
        let (main, topic) = (m.main(), m.topic());
        let p = self.persona(i);
        let when = |b: bool, act: &str| if b { only(act) } else { None };
        let newbie = m.acts.contains("newbie");
        match main {
            "botq" => only(if called || m.you {
                "deny_bot"
            } else {
                "bots_all"
            }),
            "insult" => {
                let about = called || m.companies.contains(&self.bots[i].company());
                let harsh = self.rude() >= 2 && p.aggression > 0.55;
                let act = if harsh {
                    "insult_back_harsh"
                } else {
                    "insult_back"
                };
                when(about, act)
            }
            "greet" => only("greet_back"),
            "howareyou" if m.topics.contains("doing") && (called || m.you) => {
                only(format!("doing_{}", doing(&self.bots[i])))
            }
            "howareyou" => only(format!("howareyou_{}", self.mood_of(i, &p))),
            "bye" => only("bye_reply"),
            "back" => only("wb"),
            "brb" => when(called, "brb_reply"),
            "thanks" | "sorry" => when(called, "np"),
            "congrats" => when(called, "congrats_thanks"),
            "rollcall" => only("here"),
            "wish" => {
                let says = called || self.bots[i].r.random() < 0.5;
                when(says, "wish_thanks")
            }
            "likeq" => {
                let topic = format!("like_{}", simple(&m.text));
                let likes = p.opinion(&topic, &[true, true, false]);
                only(if likes { "like_yes" } else { "like_no" })
            }
            "blame" => {
                let late = helping(&self.bots[i], asker);
                only(if late { "excuse_helper" } else { "excuse" })
            }
            "helpq" => {
                let comes = helping(&self.bots[i], asker);
                only(if comes { "on_way" } else { "cant_help" })
            }
            "question" => self.answer_question(i, m, asker, called, lang),
            "complain" => only(reaction(topic).unwrap_or("sympathy")),
            "brag" => only("congrats"),
            "newbie" => {
                let company = self.company_of(asker);
                let own = self.bots[i].company();
                let company = if company == 0 { own } else { company };
                one("welcome_new", "map1", format!("{company}-1"))
            }
            "laugh" => only("laugh"),
            "sad" => only("sympathy"),
            _ => match reaction(topic) {
                Some(act) => only(act),
                None => when(called, "react_generic"),
            },
        }
        .filter(|_| main != "newbie" || newbie)
    }

    fn answer_question(
        &mut self,
        i: usize,
        m: &Msg,
        asker: &str,
        called: bool,
        lang: &str,
    ) -> Option<Move> {
        let p = self.persona(i);
        let topic = m.topic();
        let personal = topic.is_some_and(|t| PERSONAL.contains(&t));
        let game = topic.is_some_and(|t| GAME.contains(&t));
        let yes_no = matches!(m.kind, Some("q_yn") | None);
        if m.inherited {
            // After an answer this bot gave.
            if m.sure {
                return only("sure_yes");
            }
            if m.kind == Some("q_why") {
                return only("why_generic");
            }
            if yes_no && !personal {
                let item = match topic {
                    Some("ship") => m.ships.first().map(|s| (s.to_string(), nick(s, &p))),
                    Some("laser") => m.lasers.first().map(|l| (l.clone(), l.clone())),
                    _ => None,
                };
                let Some((item, name)) = item else {
                    return only("opinion_yn");
                };
                let act = if worth(&p, &item) {
                    "ans_good_yes"
                } else {
                    "ans_good_no"
                };
                return one(act, "item", name);
            }
        }
        if !m.you || !m.entities.is_empty() || !m.maps.is_empty() || !m.asked.is_empty() {
            let theirs = self.company_of(asker);
            let catalog = self.pack.catalog.clone();
            let b = &mut self.bots[i];
            let company = if theirs == 0 { b.company() } else { theirs };
            let speaker = Speaker {
                catalog: &catalog,
                persona: &p,
                lang,
                level: b.level(),
            };
            if let Some((act, s)) = speaker.fact(m, company, &mut b.r) {
                return Some((act.to_string(), s));
            }
        }
        let advice = matches!(m.kind, Some("q_worth" | "q_how" | "q_why"))
            || m.kind == Some("q_which") && !m.you
            || m.me
            || m.after
            || !m.aliens.is_empty()
            || m.acts.contains("newbie")
            || m.topics.contains("best");
        let mut found = if personal {
            self.self_answer(i, m)
        } else if game && (advice || !(m.you || m.all || called)) {
            self.game_answer(i, m, asker, lang)
        } else if topic.is_some_and(|t| about_self(t).is_some()) {
            self.self_answer(i, m)
        } else {
            None
        };
        if found.is_none() && (game || m.acts.contains("newbie")) {
            found = self.game_answer(i, m, asker, lang);
        }
        if found.is_some() {
            return found;
        }
        if let Some(act) = reaction(topic).filter(|_| !game) {
            return only(act);
        }
        if m.kind == Some("q_why") {
            return only("why_generic");
        }
        if called {
            return only(if yes_no { "opinion_yn" } else { "dunno" });
        }
        let says = m.kind == Some("q_yn") && self.bots[i].r.random() < 0.5;
        if says { only("opinion_yn") } else { None }
    }

    // ------------------------------------------------------------ who answers
    fn remember(&mut self, key: &str, who: &str, now: f64, bot: bool, reply_to: Option<String>) {
        let all = self.talk.state.turns.entry(key.to_string()).or_default();
        all.push(Turn {
            t: now,
            who: who.to_string(),
            bot,
            reply_to,
        });
        all.drain(..all.len().saturating_sub(30));
    }

    /// The last bot that spoke there, `to` this player if given.
    fn last_speaker(&self, key: &str, now: f64, sec: f64, to: Option<&str>) -> Option<usize> {
        let all = self.talk.state.turns.get(key)?.iter().rev();
        let mut near = all.take_while(|t| now - t.t <= sec);
        let turn = near.find(|t| t.bot && to.is_none_or(|n| t.reply_to.as_deref() == Some(n)))?;
        self.find(&turn.who)
    }

    /// How much the bot wants to join in.
    fn eagerness(&mut self, i: usize, m: &Msg) -> f64 {
        let p = self.persona(i);
        let b = &mut self.bots[i];
        let interest = match m.topic() {
            Some(
                "alien" | "boss" | "ship" | "laser" | "map" | "start" | "quest" | "level" | "uri"
                | "credits" | "gate" | "drone" | "shield" | "pet",
            ) => 0.35 + 0.55 * p.helpful + if b.level() >= 8 { 0.1 } else { -0.1 },
            Some("pvp" | "company") => 0.25 + 0.6 * p.aggression,
            _ => 0.2 + 0.6 * p.social,
        };
        let drawn = b.r.uniform(0.5, 1.5);
        (0.2 + interest)
            * (0.5 + p.talk)
            * drawn
            * if fighting(b) { 0.4 } else { 1.0 }
            * if b.quiet() { 0.12 } else { 1.0 }
    }

    /// The bots that answer, and whether they were called.
    fn responders(
        &mut self,
        m: &Msg,
        listeners: &[usize],
        called: &[usize],
        whisper: bool,
    ) -> Vec<(usize, bool)> {
        let main = m.main();
        if !called.is_empty() {
            let mut out = Vec::new();
            for i in called {
                let mut p = if m.question {
                    ADDRESSED_QUESTION
                } else {
                    ADDRESSED_OTHER
                };
                if whisper && !matches!(main, "laugh" | "statement" | "insult") {
                    p = 1.0;
                }
                if matches!(main, "laugh" | "statement") && !m.question {
                    p *= 0.7;
                }
                if main == "insult" {
                    p = INSULT_REPLY * (0.4 + 0.9 * self.persona(*i).aggression);
                }
                if self.bots[*i].r.random() < p {
                    out.push((*i, true));
                }
            }
            return out;
        }
        let pool: Vec<usize> = listeners
            .iter()
            .copied()
            .filter(|i| self.bots[*i].online)
            .collect();
        if pool.is_empty() {
            return Vec::new();
        }
        let (mut p, mut extra) = match main {
            "question" => (OPEN_QUESTION, SECOND_ANSWER),
            "greet" => (GREET_REPLY, GREET_EXTRA),
            "howareyou" => (GREET_REPLY, GREET_EXTRA * 0.5),
            "bye" => (BYE_REPLY, 0.2),
            "back" => (BACK_REPLY, 0.1),
            "botq" => (BOT_ACCUSATION, 0.35),
            "rollcall" => (0.8, 0.45),
            "laugh" => (LAUGH_REPLY, 0.0),
            "newbie" => (0.7, 0.3),
            "complain" => (STATEMENT_REPLY * 3.0, 0.15),
            "brag" => (0.55, 0.3),
            "insult" => (INSULT_REPLY * 0.6, 0.15),
            "blame" => (0.75, 0.3),
            "helpq" => (0.55, 0.15),
            "wish" => (0.3, 0.1),
            "likeq" => (0.6, 0.35),
            _ => (STATEMENT_REPLY, 0.08),
        };
        let crowded = ["question", "greet", "howareyou", "statement", "complain"];
        if crowded.contains(&main) {
            let one = (p * if m.acts.contains("newbie") { 1.4 } else { 1.0 }).min(0.9);
            p = 1.0 - (1.0 - one).powi(pool.len() as i32);
        }
        if self.r.random() >= p {
            return Vec::new();
        }
        let order = ranked(&pool, |i| self.eagerness(i, m));
        let mut out = vec![(order[0], false)];
        for i in order.iter().skip(1).take(3) {
            if self.r.random() < extra {
                out.push((*i, false));
                extra *= 0.45;
            }
        }
        out
    }

    // ------------------------------------------------------------ a player spoke
    /// A player wrote in a room `listeners` hear, or whispered to the only one.
    pub(crate) fn on_player(
        &mut self,
        channel: Channel,
        text: &str,
        who: &Voice,
        listeners: &[usize],
        now: f64,
        route: Option<&str>,
    ) {
        let name = who.name.as_str();
        let low = name.to_lowercase();
        let whispered = listeners.first().copied();
        let whispered = whispered.filter(|_| channel == Channel::Whisper);
        let mut listeners = listeners.to_vec();
        // Every bot's name: "is X on" may name one that is not here.
        let names: Vec<&str> = self.bots.iter().map(Bot::name).collect();
        let catalog = self.pack.catalog.clone();
        let mut m = read(text, &names, &catalog.facts);
        let key = match whispered {
            Some(b) => pair_key(name, self.bots[b].name()),
            None => room_key(channel, route),
        };
        let to = whispered.map(|_| name);
        let channel = if whispered.is_some() {
            Channel::Whisper
        } else {
            channel
        };
        for k in [key.as_str(), "any"] {
            self.talk.state.player_at.insert(k.to_string(), now);
        }
        self.remember(&key, name, now, false, None);
        let mut called: Vec<usize> = match whispered {
            Some(b) => vec![b],
            None => {
                let named = m.names.iter().filter_map(|n| self.find(n));
                named.filter(|b| listeners.contains(b)).collect()
            }
        };
        if matches!(m.main(), "blame" | "helpq") {
            // About a call for help: their company, first those on the way.
            let company = self.company_of(name);
            listeners.retain(|b| self.bots[*b].company() == company);
            if called.is_empty() {
                let near = listeners.iter().copied();
                called = near
                    .filter(|b| helping(&self.bots[*b], name))
                    .take(2)
                    .collect();
            }
        }
        if self.expected(&m, name, &listeners, &called, channel, to, now) {
            return;
        }
        let asks_who = m.acts.contains("presence") && !m.names.is_empty() && whispered.is_none();
        if asks_who && self.presence(&m, name, &listeners, channel, now) {
            return;
        }
        let state = &mut self.talk.state;
        let said = state.named.get(&low).cloned();
        if !m.ships.is_empty() || !m.lasers.is_empty() || !m.aliens.is_empty() {
            state.named.insert(low.clone(), (now, m.clone()));
        }
        let before = state.last_topic.get(&low).cloned();
        let follows = |b: &(f64, Msg, Option<String>)| {
            b.1.topic().is_some() && now - b.0 < 150.0 && m.main() == "question"
        };
        if m.topic().is_none()
            && m.question
            && words(&m.f) <= 4
            && let Some((t, asked, by)) = before.filter(|b| follows(b))
        {
            let by = by.and_then(|n| self.find(&n));
            if called.is_empty() || by.is_some_and(|b| called.contains(&b)) {
                inherit(&mut m, &asked, said.filter(|s| s.0 > t).map(|s| s.1));
                if called.is_empty() {
                    match by.filter(|b| listeners.contains(b)) {
                        Some(b) => called = vec![b],
                        // After a question nobody answered.
                        None => return,
                    }
                }
            }
        }
        if called.is_empty() && (m.you || m.main() == "wish") && !m.all {
            let sec = if m.main() == "wish" { 240.0 } else { 90.0 };
            let last = self.last_speaker(&key, now, sec, Some(name));
            let last = last.or_else(|| self.last_speaker(&key, now, 40.0, None));
            called = last.filter(|b| listeners.contains(b)).into_iter().collect();
        }
        if m.main() == "statement" && called.is_empty() && m.topic().is_none() && !m.question {
            return;
        }
        let (mut answered, mut lag) = (false, 0.0);
        for (i, direct) in self.responders(&m, &listeners, &called, whispered.is_some()) {
            let p = self.persona(i);
            let Some(lang) = answers_in(&p, m.lang) else {
                if direct && whispered.is_some() {
                    let s = Say {
                        lang: Some("en"),
                        to,
                        heard: text,
                        ..Say::default()
                    };
                    self.say(i, "no_understand", channel, now, s);
                }
                continue;
            };
            let Some((act, mut fields)) = self.answer(i, &m, name, direct, lang) else {
                continue;
            };
            fields.insert("name".into(), short_name(name, &p));
            let felt = if m.main() == "insult" {
                "insult"
            } else {
                "chat"
            };
            let b = &mut self.bots[i];
            b.memory.event(name, felt, now, 1.0);
            let topic = if m.main() == "howareyou" {
                Some("howareyou")
            } else {
                m.topic()
            };
            let asks = direct
                && act.starts_with("self_")
                && topic.is_some_and(|t| PERSONAL.contains(&t) || t == "ship" || t == "level")
                && b.r.random() < ASK_BACK * (0.5 + p.social);
            let kind = if m.question {
                Kind::Answer
            } else {
                Kind::React
            };
            let s = Say {
                slots: fields.clone(),
                lang: Some(lang),
                to,
                heard: text,
                priority: true,
                meta: Meta {
                    kind,
                    topic: m.topic(),
                    reply_to: Some(name.to_string()),
                    depth: 1,
                    ..Meta::default()
                },
                ..Say::default()
            };
            let Some(t) = self.say(i, &act, channel, now + lag, s) else {
                continue;
            };
            let own = self.bots[i].name().to_string();
            if let Some(topic) = topic.filter(|_| asks)
                && self.ask_back(i, topic, channel, t, (name, to), fields, lang, 1, direct)
            {
                let wait = (now, own.clone(), topic, channel);
                self.talk.state.expect.insert(low.clone(), wait);
            }
            if m.question && !answered {
                let last = (now, m.clone(), Some(own.clone()));
                self.talk.state.last_topic.insert(low.clone(), last);
            }
            answered = true;
            lag += self.bots[i].r.uniform(2.0, 7.0);
            if direct && act.starts_with("howareyou") {
                let wait = (now, own, "howareyou", channel);
                self.talk.state.expect.insert(low.clone(), wait);
            }
        }
        if m.question && !answered {
            self.talk.state.last_topic.insert(low, (now, m, None));
        }
    }

    /// "And you?"
    #[allow(clippy::too_many_arguments)]
    fn ask_back(
        &mut self,
        i: usize,
        topic: &'static str,
        channel: Channel,
        at: f64,
        (name, to): (&str, Option<&str>),
        slots: Slots,
        lang: &str,
        depth: i64,
        priority: bool,
    ) -> bool {
        let own = format!("askback_{topic}");
        let act = if lexicon::act(lang, &own).is_empty() {
            "askback".to_string()
        } else {
            own
        };
        let s = Say {
            slots,
            lang: Some(lang),
            to,
            delay: Some(self.bots[i].r.uniform(1.0, 3.0)),
            question: true,
            priority,
            meta: Meta {
                kind: Kind::AskBack,
                topic: Some(topic),
                reply_to: Some(name.to_string()),
                depth,
                ..Meta::default()
            },
            ..Say::default()
        };
        self.say(i, &act, channel, at, s).is_some()
    }

    /// A bot asked this player something a moment ago, and this is the answer.
    #[allow(clippy::too_many_arguments)]
    fn expected(
        &mut self,
        m: &Msg,
        name: &str,
        listeners: &[usize],
        called: &[usize],
        channel: Channel,
        to: Option<&str>,
        now: f64,
    ) -> bool {
        let low = name.to_lowercase();
        let Some((t, by, topic, at)) = self.talk.state.expect.get(&low).cloned() else {
            return false;
        };
        let Some(i) = self.find(&by).filter(|_| now - t <= 240.0 && at == channel) else {
            return false;
        };
        let here = listeners.contains(&i) && (called.is_empty() || called.contains(&i));
        let other = ["botq", "insult", "bye", "brb", "greet", "blame", "helpq"];
        // "17, u?" is an answer, a new question is not.
        let about = m.topic().is_none_or(|t| t == topic) && m.you && words(&m.f) <= 4;
        if !here || other.contains(&m.main()) || m.question && !about {
            return false;
        }
        self.talk.state.expect.remove(&low);
        let p = self.persona(i);
        let Some(lang) = answers_in(&p, m.lang) else {
            return false;
        };
        let mut fields = slots([("name", short_name(name, &p))]);
        let say = |fields: Slots, no_ask: bool| Say {
            slots: fields,
            lang: Some(lang),
            to,
            heard: &m.text,
            priority: true,
            no_ask,
            meta: Meta {
                kind: Kind::React,
                topic: Some(topic),
                reply_to: Some(name.to_string()),
                depth: 2,
                ..Meta::default()
            },
            ..Say::default()
        };
        if m.you
            && let Some((act, mut own)) = self.self_answer(i, &question_on(&m.text, topic))
        {
            own.extend(fields);
            self.say(i, &act, channel, now, say(own, true));
            return true;
        }
        let act = match (topic, m.ships.first()) {
            ("ship", Some(ship)) => {
                fields.insert("item".into(), nick(ship, &p));
                "react_have_ship"
            }
            ("help", _) => "help_ok",
            _ => "react_answer",
        };
        if act != "react_answer" || self.bots[i].r.random() < 0.8 {
            self.say(i, act, channel, now, say(fields, false));
        }
        true
    }

    /// "Is X on?": X itself, or somebody who knows.
    fn presence(
        &mut self,
        m: &Msg,
        name: &str,
        listeners: &[usize],
        channel: Channel,
        now: f64,
    ) -> bool {
        let Some(x) = self.find(&m.names[0]) else {
            return false;
        };
        let meta = Meta {
            kind: Kind::Answer,
            reply_to: Some(name.to_string()),
            depth: 1,
            ..Meta::default()
        };
        if self.bots[x].online
            && listeners.contains(&x)
            && let Some(lang) = answers_in(&self.persona(x), m.lang)
        {
            let s = Say {
                lang: Some(lang),
                heard: &m.text,
                priority: true,
                meta,
                ..Say::default()
            };
            self.say(x, "here", channel, now, s);
            return true;
        }
        let mut others: Vec<usize> = Vec::new();
        for i in listeners.iter().copied().filter(|i| *i != x) {
            if self.bots[i].online && answers_in(&self.persona(i), m.lang).is_some() {
                others.push(i);
            }
        }
        if others.is_empty() || self.r.random() > 0.85 {
            return true;
        }
        let company = self.bots[x].company();
        let best = best_drawn(&others, |i| {
            let social = self.persona(i).social;
            let b = &mut self.bots[i];
            let side = if b.company() == company { 2.0 } else { 1.0 };
            (0.3 + social) * b.r.random() * side
        });
        let i = best.expect("somebody");
        let p = self.persona(i);
        let seen = &self.bots[x];
        let online = seen.online;
        let map = map_label(&self.pack.catalog.links.name(seen.map()));
        let map = map.filter(|_| online && company == self.bots[i].company());
        let fields = [
            ("who", short_name(seen.name(), &p)),
            ("map1", map.unwrap_or_default()),
        ];
        let act = if online {
            "presence_yes"
        } else {
            "presence_no"
        };
        let s = Say {
            slots: slots(fields),
            lang: answers_in(&p, m.lang),
            heard: &m.text,
            meta,
            ..Say::default()
        };
        self.say(i, act, channel, now, s);
        true
    }

    // ------------------------------------------------------------ a bot spoke
    /// A bot's line went out in a room: the others may answer it.
    pub(crate) fn heard_bot(&mut self, line: &Line, route: &str, now: f64) {
        let (i, channel, text) = (line.bot, line.channel, line.text.as_str());
        let key = room_key(channel, Some(route));
        let name = self.bots[i].name().to_string();
        let meta = line.meta.as_deref();
        let to = meta.and_then(|m| m.reply_to.clone());
        self.remember(&key, &name, now, true, to);
        let Some(meta) = meta else { return };
        let player_at = self.talk.state.player_at.get(&key).copied();
        if now - player_at.unwrap_or(-1e9) < 8.0 || meta.depth.max(1) >= MAX_DEPTH {
            return;
        }
        let target = meta.reply_to.as_deref().and_then(|n| self.find(n));
        let kinds = [
            Kind::Answer,
            Kind::React,
            Kind::AskBack,
            Kind::FollowUp,
            Kind::Opinion,
        ];
        if let Some(a) = target.filter(|_| kinds.contains(&meta.kind)) {
            if self.bots[a].online && a != i {
                self.answered(i, a, meta, channel, &key, text, now);
            }
        } else if matches!(meta.kind, Kind::Opener | Kind::Event) {
            self.join_in(i, meta, channel, text, now);
        }
    }

    /// `a` asked, `i` answered: `a` thanks, tells its own, asks why, or answers the question asked back.
    #[allow(clippy::too_many_arguments)]
    fn answered(
        &mut self,
        i: usize,
        a: usize,
        meta: &Meta,
        channel: Channel,
        key: &str,
        text: &str,
        now: f64,
    ) {
        let depth = meta.depth.max(1);
        let name = self.bots[i].name().to_string();
        let p = self.persona(a);
        let called = slots([("name", short_name(&name, &p))]);
        let uid = self.bots[a].uid();
        let lang = meta.lang.as_str();
        let line = |m: Meta, fields: Slots, no_ask: bool| Say {
            slots: fields,
            lang: Some(lang),
            heard: text,
            no_ask,
            meta: Meta {
                depth: depth + 1,
                ..m
            },
            ..Say::default()
        };
        let to_them = |kind: Kind| Meta {
            kind,
            topic: meta.topic,
            reply_to: Some(name.clone()),
            ..Meta::default()
        };
        match meta.kind {
            Kind::FollowUp => {
                let act = if meta.follow == Some("sure") {
                    "sure_yes"
                } else {
                    "why_generic"
                };
                let m = Meta {
                    question_key: Some(format!("fu|{}", round_key(&name, now))),
                    follow: Some("yes"),
                    ..to_them(Kind::Answer)
                };
                self.say(a, act, channel, now, line(m, called, true));
                return;
            }
            Kind::Opinion => {
                // Someone disagreed.
                if meta.act.starts_with("disagree") && self.bots[a].r.random() < DEFEND {
                    let s = line(to_them(Kind::End), called, true);
                    self.say(a, "defend", channel, now, s);
                }
                return;
            }
            Kind::Answer if meta.asked.is_some() => {
                self.third_opinion(i, a, meta, channel, key, text, now, depth);
            }
            _ => {}
        }
        let told = |c: &Crowd, topic: &'static str| {
            let at = c.talk.state.shared.get(&(uid, topic));
            now - at.copied().unwrap_or(-1e9) < 120.0
        };
        if let (Kind::AskBack, Some(topic)) = (meta.kind, meta.topic) {
            if told(self, topic) {
                return;
            }
            self.talk.state.shared.insert((uid, topic), now);
            if let Some((act, mut own)) = self.self_answer(a, &question_on(text, topic)) {
                own.extend(called);
                let m = Meta {
                    topic: Some(topic),
                    ..Meta::default()
                };
                self.say(a, &act, channel, now, line(m, own, true));
            }
            return;
        }
        let question = &meta.question_key;
        let new = !self.talk.state.acked.contains_key(question);
        if meta.kind == Kind::Answer && new {
            self.talk.state.acked.insert(question.clone(), now);
            thin(&mut self.talk.state.acked, 500, now, 3600.0);
            let act = meta.act.as_str();
            let personal = meta.topic.is_some_and(|t| PERSONAL.contains(&t))
                || ["self_", "doing_", "howareyou"]
                    .iter()
                    .any(|s| act.starts_with(s));
            let topic = meta.topic.filter(|_| personal);
            if let Some(topic) = topic
                && self.bots[a].r.random() < SHARE
                && !self.asks_back(i)
                && !told(self, topic)
            {
                self.talk.state.shared.insert((uid, topic), now);
                thin(&mut self.talk.state.shared, 500, now, 120.0);
                if let Some((act, mut own)) = self.self_answer(a, &question_on(text, topic)) {
                    own.extend(called);
                    let m = Meta {
                        kind: Kind::End,
                        topic: Some(topic),
                        ..Meta::default()
                    };
                    self.say(a, &act, channel, now, line(m, own, true));
                }
                return;
            }
            if personal {
                return;
            }
            let doubtful = OPINIONS.contains(&act) || matches!(act, "ans_uri" | "ans_credits");
            let r = &mut self.bots[a].r;
            if meta.follow.is_none() && doubtful && r.random() < FOLLOW_UP {
                let why = OPINIONS[..5].contains(&act) && r.random() < 0.5;
                let follow = if why { "why" } else { "sure" };
                let m = Meta {
                    follow: Some(follow),
                    ..to_them(Kind::FollowUp)
                };
                let s = Say {
                    question: true,
                    ..line(m, called, false)
                };
                self.say(a, &format!("ask_{follow}"), channel, now, s);
            } else if r.random() < ACK {
                let m = Meta {
                    kind: Kind::End,
                    ..Meta::default()
                };
                self.say(a, "ack", channel, now, line(m, called, false));
            }
        } else if meta.kind == Kind::React
            && meta.act.starts_with("congrats")
            && new
            && self.bots[a].r.random() < ACK
        {
            self.talk.state.acked.insert(question.clone(), now);
            let m = Meta {
                kind: Kind::End,
                ..Meta::default()
            };
            self.say(a, "congrats_thanks", channel, now, line(m, called, false));
        }
    }

    /// The bot's "and you?" goes out right after its answer.
    fn asks_back(&self, i: usize) -> bool {
        let back = |l: &Line| l.meta.as_ref().is_some_and(|m| m.kind == Kind::AskBack);
        self.lines.iter().any(|l| l.bot == i && back(l))
    }

    /// The bots answer a question or a piece of news of one of them.
    fn join_in(&mut self, i: usize, meta: &Meta, channel: Channel, text: &str, now: f64) {
        let name = self.bots[i].name().to_string();
        let catalog = self.pack.catalog.clone();
        let parsed = read(text, &[], &catalog.facts);
        let mut m = Msg {
            text: text.to_string(),
            f: fold(text),
            acts: meta.acts.iter().copied().collect(),
            topics: meta.topic.into_iter().collect(),
            question: meta.question,
            kind: meta.asks.or(meta.question.then_some("q_yn")),
            all: meta.all,
            after: meta.after || parsed.after,
            lang: lexicon::known(&meta.lang),
            aliens: meta.aliens.clone(),
            ships: meta.ships.clone(),
            lasers: parsed.lasers,
            maps: parsed.maps,
            ..Msg::default()
        };
        if m.aliens.is_empty() {
            m.aliens = parsed.aliens;
        }
        if m.ships.is_empty() {
            m.ships = parsed.ships;
        }
        if parsed.topics.contains("best") {
            m.topics.insert("best");
        }
        let lang = meta.lang.as_str();
        let all = self.speakers(i, channel, lang, &[i]);
        if all.is_empty() {
            return;
        }
        let news = meta.kind == Kind::Event;
        let p = match (m.question, news) {
            (true, _) => BOT_REPLY,
            (_, false) => BOT_REACT,
            _ => EVENT_REACT,
        };
        if self.r.random() >= p {
            return;
        }
        let question_key = Some(round_key(&name, now));
        let many = news || m.all;
        let order = ranked(&all, |c| {
            let w = self.eagerness(c, &m);
            let liked = self.bots[c].memory.relation(&name, now).max(0.0);
            w * if news { 1.0 + liked } else { 1.0 }
        });
        let asked = m.question.then(|| Arc::new(m.clone()));
        for (n, c) in order.into_iter().take(if many { 3 } else { 2 }).enumerate() {
            if n > 0 && self.r.random() > if many { 0.45 } else { 0.25 } {
                break;
            }
            if n > 0 && self.bots[c].quiet() {
                continue;
            }
            let found = match meta.react {
                Some(react) => only(self.reacts(c, &name, meta, react, now)),
                None => self.answer(c, &m, &name, false, lang),
            };
            let Some((act, fields)) = found else { continue };
            let p = self.persona(c);
            let called = short_name(&name, &p);
            let asks = n == 0 && act.starts_with("self_") && self.bots[c].r.random() < ASK_BACK;
            let mut with_name = fields.clone();
            with_name.insert("name".into(), called.clone());
            let depth = meta.depth.max(1) + 1;
            let s = Say {
                slots: with_name,
                lang: Some(lang),
                heard: text,
                meta: Meta {
                    kind: if m.question {
                        Kind::Answer
                    } else {
                        Kind::React
                    },
                    topic: m.topic(),
                    reply_to: Some(name.clone()),
                    depth,
                    question_key: question_key.clone(),
                    asked: asked.clone(),
                    slots: fields,
                    ..Meta::default()
                },
                ..Say::default()
            };
            let t = self.say(c, &act, channel, now + n as f64 * 3.0, s);
            if let (Some(t), Some(topic)) = (t.filter(|_| asks), m.topic()) {
                let fields = slots([("name", called)]);
                let to = (name.as_str(), None);
                self.ask_back(c, topic, channel, t, to, fields, lang, depth, false);
            }
        }
    }

    /// The bots that hear `i` and speak the language; `but`: without these.
    fn speakers(&mut self, i: usize, channel: Channel, lang: &str, but: &[usize]) -> Vec<usize> {
        let mut all = self.listeners(channel, &self.voice(i), false);
        all.retain(|c| !but.contains(c));
        all.retain(|c| answers_in(&self.persona(*c), Some(lang)) == Some(lang));
        all
    }

    fn reacts(
        &mut self,
        c: usize,
        name: &str,
        meta: &Meta,
        react: &'static str,
        now: f64,
    ) -> &'static str {
        let fierce = self.persona(c).aggression > 0.6;
        let feels = |n: &str| self.bots[c].memory.relation(n, now);
        if let Some(act) = meta.spite.filter(|_| feels(name) < -0.2) {
            return act;
        }
        let grudge = || meta.foe.as_ref().is_some_and(|f| feels(f) < -0.15);
        match meta.fierce {
            Some(act) if fierce || grudge() => act,
            _ => react,
        }
    }

    /// Somebody else read the answer and gives a view: agrees, names another map or ship.
    #[allow(clippy::too_many_arguments)]
    fn third_opinion(
        &mut self,
        i: usize,
        a: usize,
        meta: &Meta,
        channel: Channel,
        key: &str,
        text: &str,
        now: f64,
        depth: i64,
    ) {
        let act = meta.act.as_str();
        let seen = &mut self.talk.state.opined;
        let Some(asked) = meta.asked.clone() else {
            return;
        };
        if !OPINIONS.contains(&act) || seen.contains_key(&meta.question_key) {
            return;
        }
        seen.insert(meta.question_key.clone(), now);
        thin(seen, 500, now, 3600.0);
        if self.r.random() >= OPINION {
            return;
        }
        let turns = self.talk.state.turns.get(key);
        let near = turns.into_iter().flatten().filter(|t| now - t.t < 40.0);
        let mut but: Vec<usize> = near.filter_map(|t| self.find(&t.who)).collect();
        but.extend([i, a]);
        let mut all = self.speakers(i, channel, &meta.lang, &but);
        all.retain(|c| !self.bots[*c].quiet());
        let Some(c) = best_drawn(&all, |c| self.eagerness(c, &asked)) else {
            return;
        };
        let asker = self.bots[a].name().to_string();
        let Some((own, mine)) = self.answer(c, &asked, &asker, false, &meta.lang) else {
            return;
        };
        if !OPINIONS.contains(&own.as_str()) {
            return;
        }
        let theirs = &meta.slots;
        let of = |s: &Slots, k: &str| s.get(k).filter(|v| !v.is_empty()).cloned();
        let (says, field) = if act.starts_with("ans_worth") && own.starts_with("ans_worth") {
            let says = if own == act {
                "agree"
            } else if own == "ans_worth_yes" {
                "disagree_yes"
            } else {
                "disagree_no"
            };
            let item = of(theirs, "item").or(of(&mine, "item"));
            (says, ("item", item.unwrap_or_default()))
        } else if let (Some(x), Some(y)) = (of(&mine, "item"), of(theirs, "item")) {
            let same = self.canonical(&x) == self.canonical(&y);
            (if same { "agree" } else { "disagree" }, ("item", x))
        } else if let (Some(x), Some(y)) = (of(&mine, "map1"), of(theirs, "map1")) {
            let maps = of(theirs, "maps").unwrap_or_default();
            let named = maps
                .split(", ")
                .chain(maps.split_whitespace())
                .any(|m| m == x);
            (
                if x == y || named { "agree" } else { "also_map" },
                ("map1", x),
            )
        } else {
            return;
        };
        let p = self.persona(c);
        let s = Say {
            slots: slots([field, ("name", short_name(self.bots[i].name(), &p))]),
            lang: Some(&meta.lang),
            heard: text,
            no_ask: true,
            meta: Meta {
                kind: Kind::Opinion,
                reply_to: Some(self.bots[i].name().to_string()),
                depth: depth + 1,
                topic: meta.topic,
                ..Meta::default()
            },
            ..Say::default()
        };
        self.say(c, says, channel, now, s);
    }

    /// "nosto" is a Nostromo.
    fn canonical(&self, item: &str) -> String {
        let m = read(item, &[], &self.pack.catalog.facts);
        let ship = m.ships.first().map(|s| s.to_string());
        ship.or(m.lasers.first().cloned())
            .unwrap_or_else(|| fold(item))
    }
}

/// A name without what stands in brackets.
pub(super) fn without_brackets(name: &str) -> String {
    let mut name = name.to_string();
    while let Some(a) = name.find('(') {
        let Some(b) = name[a..].find(')') else { break };
        name = name[..a].trim_end().to_string() + &name[a + b + 1..];
    }
    name.trim().to_string()
}

/// Each its own opinion of what is worth buying.
fn worth(p: &Persona, item: &str) -> bool {
    !matches!(item, "phoenix" | "liberator")
        && p.opinion(&format!("worth_{item}"), &[true, true, false])
}

/// The ship to buy after this one.
fn next_ship(ship: &str, p: &Persona) -> Option<&'static str> {
    let at = SHIP_ORDER.iter().position(|s| *s == ship)? + 1;
    let next = &SHIP_ORDER[at..(at + 2).min(SHIP_ORDER.len())];
    let next = if next.is_empty() {
        &SHIP_ORDER[8..]
    } else {
        next
    };
    Some(p.opinion(&format!("after_{ship}"), next))
}

/// A follow-up takes the subject of the question before, or what the player named since.
fn inherit(m: &mut Msg, before: &Msg, said: Option<Msg>) {
    m.topics.extend(&before.topics);
    for from in said.iter().chain([before]) {
        if m.entities.is_empty() {
            m.entities = from.entities.clone();
        }
        if m.aliens.is_empty() {
            m.aliens = from.aliens.clone();
        }
        if m.ships.is_empty() {
            m.ships = from.ships.clone();
        }
        if m.lasers.is_empty() {
            m.lasers = from.lasers.clone();
        }
    }
    if m.maps.is_empty() {
        m.maps = before.maps.clone();
    }
    m.you = true;
    m.inherited = true;
}
