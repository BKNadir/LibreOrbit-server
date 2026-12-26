//! What the bots bring up themselves (`bot/talk/dialog.py`): topics of conversation, news about them, calls to their team, whispers to players.

use super::dialog::{CHANNEL_TOPIC_SEC, COMPLAINT_SEC, OPENERS_PER_MIN, best_drawn, map_label};
use super::dialog::{Kind, MAX_DEPTH, Meta, OPENER_SEC, QUIET_AFTER_PLAYER, Say};
use super::grammar::Slots;
use super::knowledge::{SHIPS, alien_name, ladder, nick, slots};
use super::nlu::short_name;
use super::persona::Persona;
use crate::bot::Bot;
use crate::crowd::Crowd;
use crate::personality::{Emotion, Mood};
use crate::society::Channel;

/// The aliens in the order a pilot meets them.
const NEXT_ALIEN: [&str; 9] = [
    "streuner",
    "lordakia",
    "saimon",
    "mordon",
    "devolarium",
    "sibelonit",
    "lordakium",
    "kristallin",
    "kristallon",
];

/// A line a bot can open with: its act, its weight, what it means.
struct Opener {
    act: &'static str,
    weight: f64,
    topic: Option<&'static str>,
    asks: Option<&'static str>,
    question: bool,
    more: Meaning,
    /// Only below this level.
    below: i64,
}

#[derive(Clone, Copy)]
enum Meaning {
    Plain,
    /// The others answer with this act.
    React(&'static str),
    /// Is anybody here?
    Rollcall(&'static str),
    /// A complaint; the others may answer with this act.
    Complain(Option<&'static str>),
    Boss,
    /// About what comes after the one it has.
    After,
    /// Everybody may answer.
    All,
}

const fn told(act: &'static str, weight: f64, topic: &'static str, more: Meaning) -> Opener {
    Opener {
        act,
        weight,
        topic: Some(topic),
        asks: None,
        question: false,
        more,
        below: i64::MAX,
    }
}

const fn asked(
    act: &'static str,
    weight: f64,
    topic: &'static str,
    asks: Option<&'static str>,
    more: Meaning,
    below: i64,
) -> Opener {
    Opener {
        act,
        weight,
        topic: Some(topic),
        asks,
        question: true,
        more,
        below,
    }
}

const ANY: i64 = i64::MAX;
const OPENERS: [Opener; 23] = [
    asked(
        "ask_where_alien",
        6.0,
        "alien",
        Some("q_where"),
        Meaning::Plain,
        10,
    ),
    asked("ask_boss", 4.0, "boss", Some("q_where"), Meaning::Boss, ANY),
    asked(
        "ask_ship_next",
        5.0,
        "ship",
        Some("q_which"),
        Meaning::After,
        14,
    ),
    asked(
        "ask_ship_worth",
        3.0,
        "ship",
        Some("q_worth"),
        Meaning::Plain,
        14,
    ),
    asked(
        "ask_laser",
        3.0,
        "laser",
        Some("q_which"),
        Meaning::Plain,
        12,
    ),
    asked("ask_uri", 3.0, "uri", Some("q_how"), Meaning::Plain, ANY),
    asked(
        "ask_level_map",
        3.0,
        "map",
        Some("q_where"),
        Meaning::Plain,
        12,
    ),
    asked("ask_howlong", 2.0, "playtime", None, Meaning::All, ANY),
    asked("ask_age", 1.0, "age", None, Meaning::All, ANY),
    asked("ask_doing", 3.0, "doing", None, Meaning::All, ANY),
    asked("ask_music", 1.0, "music", None, Meaning::All, ANY),
    told("ask_anyone_map", 3.0, "map", Meaning::Rollcall("here_map")),
    told("tell_grind", 4.0, "map", Meaning::React("react_game")),
    told("tell_food", 2.0, "food", Meaning::Plain),
    told("tell_sleep", 2.0, "sleep", Meaning::Plain),
    told("tell_work", 2.0, "job", Meaning::Plain),
    told("tell_bored", 2.0, "game", Meaning::React("react_bored")),
    told("tell_weather", 1.0, "weather", Meaning::Plain),
    told("tell_football", 1.0, "football", Meaning::Plain),
    told("complain_uri", 2.0, "uri", Meaning::Complain(None)),
    told(
        "complain_aliens",
        2.0,
        "alien",
        Meaning::Complain(Some("sympathy")),
    ),
    told("complain_lag", 1.0, "lag", Meaning::Complain(None)),
    told("joke", 2.0, "", Meaning::React("laugh")),
];
const MORE: [Opener; 2] = [
    told("rollcall", 1.0, "", Meaning::Rollcall("here")),
    told("group_search", 2.0, "map", Meaning::React("group_maybe")),
];

impl Opener {
    fn meta(&self) -> Meta {
        let mut m = Meta {
            kind: Kind::Opener,
            depth: 1,
            topic: self.topic.filter(|t| !t.is_empty()),
            asks: self.asks,
            question: self.question,
            ..Meta::default()
        };
        match self.more {
            Meaning::Plain => {}
            Meaning::React(act) => m.react = Some(act),
            Meaning::Rollcall(act) => (m.acts, m.react) = (&["rollcall"], Some(act)),
            Meaning::Complain(act) => (m.acts, m.react) = (&["complain"], act),
            Meaning::Boss => m.aliens = vec!["boss"],
            Meaning::After => m.after = true,
            Meaning::All => m.all = true,
        }
        m
    }

    fn suits(&self, b: &Bot, p: &Persona) -> bool {
        b.level() < self.below && (self.act != "group_search" || p.social > 0.45)
    }

    /// The same bot does not say it again before.
    fn gap(&self) -> f64 {
        match self.act {
            "tell_food" => 2.0 * 3600.0,
            "tell_sleep" | "tell_work" | "tell_weather" | "tell_football" => 3.0 * 3600.0,
            _ => 3600.0,
        }
    }
}

/// A tired bot talks about sleep, an angry one complains.
fn mood_weight(mood: &Mood, act: &str) -> f64 {
    let felt: &[(Emotion, f64)] = match act {
        "tell_sleep" => &[(Emotion::Fatigue, 0.0)],
        "joke" => &[(Emotion::Boredom, 0.0), (Emotion::Morale, 0.6)],
        "tell_bored" | "group_search" => &[(Emotion::Boredom, 0.0)],
        "complain_uri" | "complain_aliens" | "complain_lag" => &[(Emotion::Anger, 0.0)],
        "tell_grind" => &[(Emotion::Morale, 0.6)],
        _ => &[],
    };
    let more = felt
        .iter()
        .map(|(e, usual)| (mood.get(*e) - usual).max(0.0));
    more.fold(1.0, |w, v| w * (1.0 + 5.0 * v))
}

/// Something that happened, and how it is told: the act, what it means, how the others answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum News {
    Level,
    NewShip,
    KilledBoss,
    Death,
    QuestDone,
    GateDone,
    ModeDone,
    PvpWin,
    PvpLoss,
    EventStart,
    EventEnd,
    MatchWin,
    MatchLoss,
}

impl News {
    fn told(self) -> (&'static str, Meta) {
        const BRAG: &[&str] = &["brag"];
        let meta = |topic, acts, react| Meta {
            kind: Kind::Event,
            depth: 1,
            topic: Some(topic),
            acts,
            react: Some(react),
            ..Meta::default()
        };
        let spite = Some("laugh");
        match self {
            News::Level => ("tell_level", meta("level", BRAG, "congrats")),
            News::NewShip => ("tell_ship", meta("ship", BRAG, "congrats_ship")),
            News::KilledBoss => ("tell_boss", meta("boss", BRAG, "congrats")),
            News::Death => {
                let m = meta("alien", &[], "sympathy_short");
                ("tell_death", Meta { spite, ..m })
            }
            News::QuestDone => ("tell_quest", meta("quest", &[], "congrats_small")),
            News::GateDone => ("tell_gate", meta("gate", &[], "congrats")),
            News::ModeDone => ("tell_mode", meta("gate", BRAG, "congrats_small")),
            News::PvpWin => {
                let m = meta("pvp", BRAG, "congrats_small");
                ("tell_pvp_win", Meta { fierce: spite, ..m })
            }
            News::PvpLoss => {
                let m = meta("pvp", &[], "sympathy_short");
                let fierce = Some("revenge");
                ("tell_pvp_loss", Meta { spite, fierce, ..m })
            }
            News::EventStart => ("tell_event_start", meta("event", &[], "react_event")),
            News::EventEnd => ("tell_event_end", meta("event", &[], "react_event_end")),
            News::MatchWin => ("tell_match_win", meta("pvp", BRAG, "congrats_small")),
            News::MatchLoss => {
                let m = meta("pvp", &["complain"], "sympathy_short");
                ("tell_match_loss", Meta { spite, ..m })
            }
        }
    }
}

/// Why a bot whispers to a player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    Greeting,
    Chat,
    Group,
}

impl Crowd {
    /// A bot sometimes opens a topic.
    pub(crate) fn open_topic(&mut self, now: f64) -> bool {
        let spoke = self.talk.state.player_at.get("any").copied();
        if now - spoke.unwrap_or(-1e9) < QUIET_AFTER_PLAYER {
            return false;
        }
        let online: Vec<usize> = self.online_bots();
        if online.is_empty() {
            return false;
        }
        let rate = OPENERS_PER_MIN * (online.len() as f64 / 20.0).min(1.6) * 5.0 / 60.0;
        if self.r.random() >= rate {
            return false;
        }
        let mut free = online;
        free.retain(|i| {
            let b = &mut self.bots[*i];
            let opened = self.talk.state.opened.get(&b.uid()).copied();
            now - opened.unwrap_or(-1e9) >= OPENER_SEC && !b.quiet()
        });
        let keen = |c: &mut Crowd, i: usize| {
            let talk = c.persona(i).talk;
            (0.25 + talk) * c.bots[i].r.random()
        };
        let Some(i) = best_drawn(&free, |i| keen(self, i)) else {
            return false;
        };
        let p = self.persona(i);
        let company = self.bots[i].r.random() < 0.72;
        let channel = if company {
            Channel::Company
        } else {
            Channel::Global
        };
        let key = super::dialog::room_key(channel, self.route(i, channel).as_deref());
        let state = &self.talk.state;
        let quiet = state.last_turn(&key).map_or(1e9, |t| now - t);
        let b = &self.bots[i];
        let uid = b.uid();
        let ago = |t: Option<&f64>| now - t.copied().unwrap_or(-1e9);
        let anger = b.mood.get(Emotion::Anger).min(1.0);
        let whine = ago(state.complained.as_ref()) >= COMPLAINT_SEC * (1.0 - 0.8 * anger);
        let lately = |what: &'static str| ago(state.channel_topics.get(&(key.clone(), what)));
        let usual = OPENERS.iter().chain(&MORE);
        let mut rows: Vec<(&Opener, f64)> = usual
            .filter(|o| o.suits(b, &p))
            .filter(|o| !matches!(o.act, "rollcall" | "ask_anyone_map") || quiet > 300.0)
            .filter(|o| whine || !o.act.starts_with("complain"))
            .filter(|o| ago(state.opener_acts.get(&(uid, o.act))) >= o.gap())
            .map(|o| (o, mood_weight(&b.mood, o.act)))
            // (a really tired one still says so)
            .filter(|(o, w)| *w > 2.0 || lately(o.act) >= CHANNEL_TOPIC_SEC)
            .filter(|(o, _)| {
                let same = |t: &'static str| lately(t) < CHANNEL_TOPIC_SEC;
                !(o.question && o.topic.is_some_and(same))
            })
            .collect();
        for _ in 0..3 {
            if rows.is_empty() {
                return false;
            }
            let weights: Vec<f64> = rows.iter().map(|(o, w)| o.weight * w).collect();
            let all: Vec<&Opener> = rows.iter().map(|x| x.0).collect();
            let o = self.bots[i].r.choices(&all, &weights, 1)[0];
            if self.open(i, o, &p, channel, now) {
                self.opened(uid, o, key, now);
                return true;
            }
            rows.retain(|x| x.0.act != o.act);
        }
        false
    }

    fn opened(&mut self, uid: i64, o: &Opener, key: String, now: f64) {
        let state = &mut self.talk.state;
        state.opened.insert(uid, now);
        state.opener_acts.insert((uid, o.act), now);
        if let Some(topic) = o.topic.filter(|t| o.question && !t.is_empty()) {
            state.channel_topics.insert((key.clone(), topic), now);
        }
        state.channel_topics.insert((key, o.act), now);
        super::dialog::thin(&mut state.channel_topics, 400, now, CHANNEL_TOPIC_SEC);
        super::dialog::thin(&mut state.opener_acts, 3000, now, 3600.0);
        if o.act.starts_with("complain") {
            state.complained = Some(now);
        }
    }

    fn open(&mut self, i: usize, o: &Opener, p: &Persona, channel: Channel, now: f64) -> bool {
        let mut meta = o.meta();
        let mut fields = Slots::new();
        if o.act == "ask_where_alien" {
            // The one after those around it.
            let here = self.most_here(self.bots[i].map());
            let at = NEXT_ALIEN[..8].iter().position(|a| *a == here);
            let alien = at.map_or("mordon", |n| NEXT_ALIEN[n + 1]);
            fields = slots([("alien", alien.to_string())]);
            meta.aliens = vec![alien];
        } else if o.act == "ask_ship_worth" {
            let b = &mut self.bots[i];
            let ship = ladder(SHIPS, b.level() + 4, &mut b.r);
            fields = slots([("item", nick(ship, p))]);
            meta.ships = vec![ship];
        }
        let s = Say {
            slots: fields,
            question: meta.question,
            meta,
            delay: Some(0.0),
            ..Say::default()
        };
        self.say(i, o.act, channel, now, s).is_some()
    }

    /// The most common alien of a map with a usual name.
    fn most_here(&self, map: i64) -> String {
        let c = &self.pack.catalog;
        let known = map_label(&c.links.name(map)).is_some();
        let mut best: Option<(f64, String)> = None;
        for (a, n) in c.map_aliens(map).iter().filter(|_| known) {
            let name = alien_name(&a.name).to_lowercase();
            if !name.contains("boss") && best.as_ref().is_none_or(|b| *n > b.0) {
                best = Some((*n, name));
            }
        }
        best.map_or_else(|| "streuner".into(), |b| b.1)
    }

    /// The bot tells what just happened to it; the others may congratulate it, or want revenge.
    pub(crate) fn tell(
        &mut self,
        i: usize,
        news: News,
        channel: Channel,
        mut fields: Slots,
        now: f64,
    ) -> bool {
        let p = self.persona(i);
        let b = &mut self.bots[i];
        let level = fields.get("level").and_then(|l| l.parse().ok());
        let level = level.unwrap_or(b.level());
        // Nobody announces level 2 or 3.
        if news == News::Level && level < 6 && b.r.random() < 0.97 {
            return false;
        }
        let big = [News::Level, News::NewShip, News::KilledBoss].contains(&news);
        if !big && b.quiet() && b.r.random() < 0.85 {
            return false;
        }
        let (act, mut meta) = news.told();
        if matches!(news, News::PvpWin | News::PvpLoss)
            && let Some(name) = fields.get_mut("name").filter(|n| !n.is_empty())
        {
            meta.foe = (news == News::PvpLoss).then(|| name.clone());
            *name = short_name(name, &p);
        }
        if let Some(map) = fields.get_mut("map") {
            *map = map_label(map).unwrap_or_default();
        }
        let s = Say {
            slots: fields,
            meta,
            delay: Some(self.bots[i].r.uniform(2.0, 9.0)),
            ..Say::default()
        };
        self.say(i, act, channel, now, s).is_some()
    }

    /// An event of the calendar began or ended: one bot of each company says so.
    pub(crate) fn tell_event(&mut self, key: &str, started: bool, now: f64) {
        for company in 1..=3 {
            let mut all = self.online_bots();
            all.retain(|i| {
                let b = &mut self.bots[*i];
                b.company() == company && !b.quiet()
            });
            let best = best_drawn(&all, |i| {
                let talk = self.persona(i).talk;
                (0.25 + talk) * self.bots[i].r.random()
            });
            let Some(i) = best else { continue };
            let lang = self.persona(i).lang;
            let fields = slots([("event", self.event_name(lang, key))]);
            let news = if started {
                News::EventStart
            } else {
                News::EventEnd
            };
            self.tell(i, news, Channel::Company, fields, now);
        }
    }

    /// A short call to its team, that nobody answers.
    pub(crate) fn callout(&mut self, i: usize, act: &str, mut fields: Slots, now: f64) -> bool {
        let p = self.persona(i);
        if let Some(name) = fields.get_mut("name") {
            *name = short_name(name, &p);
        }
        let delay = Some(self.bots[i].r.uniform(0.8, 3.0));
        self.call(i, act, fields, Kind::Callout, MAX_DEPTH, delay, now)
    }

    /// "tdm anyone?"
    pub(crate) fn looking_for(&mut self, i: usize, key: &str, now: f64) -> bool {
        let lang = self.persona(i).lang;
        let fields = slots([("event", self.event_name(lang, key))]);
        let delay = Some(self.bots[i].r.uniform(3.0, 12.0));
        self.call(i, "pvp_lfg", fields, Kind::Lfg, MAX_DEPTH, delay, now)
    }

    /// It saw something beside it.
    pub(crate) fn tell_seen(&mut self, i: usize, act: &str, fields: Slots, now: f64) -> bool {
        let delay = Some(self.bots[i].r.uniform(2.0, 8.0));
        self.call(i, act, fields, Kind::React, 2, delay, now)
    }

    #[allow(clippy::too_many_arguments)]
    fn call(
        &mut self,
        i: usize,
        act: &str,
        slots: Slots,
        kind: Kind,
        depth: i64,
        delay: Option<f64>,
        now: f64,
    ) -> bool {
        let meta = Meta {
            kind,
            depth,
            ..Meta::default()
        };
        let s = Say {
            slots,
            meta,
            delay,
            ..Say::default()
        };
        self.say(i, act, Channel::Company, now, s).is_some()
    }

    /// "On my way", or "how many are they?"
    pub(crate) fn help_reply(
        &mut self,
        i: usize,
        name: &str,
        map: &str,
        channel: Channel,
        now: f64,
    ) -> bool {
        let p = self.persona(i);
        let asks = self.bots[i].r.random() < 0.3;
        let act = if asks { "help_howmany" } else { "help_coming" };
        let s = Say {
            slots: slots([("map1", map.to_string()), ("name", short_name(name, &p))]),
            to: (channel == Channel::Whisper).then_some(name),
            question: asks,
            meta: Meta {
                kind: Kind::React,
                reply_to: Some(name.to_string()),
                topic: Some("help"),
                ..Meta::default()
            },
            ..Say::default()
        };
        let sent = self.say(i, act, channel, now, s).is_some();
        if sent && asks {
            self.expects(i, name, "help", channel, now);
        }
        sent
    }

    /// A whisper to a player on its own; the answer to a question is understood as one.
    pub(crate) fn whisper_first(
        &mut self,
        i: usize,
        name: &str,
        purpose: Purpose,
        now: f64,
    ) -> bool {
        let p = self.persona(i);
        let (act, topic) = match purpose {
            Purpose::Greeting => ("pm_greet", None),
            Purpose::Group => ("pm_group", None),
            Purpose::Chat => {
                let how = ("pm_howareyou", Some("howareyou"));
                let all = [how, ("pm_doing", Some("doing")), how];
                *self.bots[i].r.choice(&all)
            }
        };
        let s = Say {
            slots: slots([("name", short_name(name, &p))]),
            to: Some(name),
            question: topic.is_some(),
            delay: Some(self.bots[i].r.uniform(2.0, 10.0)),
            meta: Meta {
                kind: Kind::Opener,
                reply_to: Some(name.to_string()),
                topic,
                ..Meta::default()
            },
            ..Say::default()
        };
        let sent = self.say(i, act, Channel::Whisper, now, s).is_some();
        if let Some(topic) = topic.filter(|_| sent) {
            self.expects(i, name, topic, Channel::Whisper, now);
        }
        sent
    }

    /// The player's next words are the answer to this bot.
    fn expects(&mut self, i: usize, name: &str, topic: &'static str, channel: Channel, now: f64) {
        let wait = (now, self.bots[i].name().to_string(), topic, channel);
        self.talk.state.expect.insert(name.to_lowercase(), wait);
    }
}
