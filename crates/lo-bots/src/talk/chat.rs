//! The chat of the bots (`bot/chat_engine.py`): the lines that wait for their time, the messages of the players, the calls for help.
//!
//! A line goes out after the time a pilot needs to type it; the global and company channels take a few of them a minute.

use super::dialog::{Kind, Meta, Say, State, Voice, best_drawn, ranked};
use super::intent::{Intent, intent};
use super::requests::{Decision, Deed, Request};
use crate::catalog::roamed;
use crate::crowd::Crowd;
use crate::goals::Goal;
use crate::name_style::is_mentioned;
use crate::personality::Emotion;
use crate::society::{Ask, Channel, Line};
use serde_json::json;
use std::collections::HashMap;

const EVENT_SEC: f64 = 5.0;
/// One player's map calls.
const MAP_CALL_SEC: f64 = 120.0;
/// From there on a pilot is a friend, or an enemy.
const MAP_CALL_REL: f64 = 0.25;
/// Without a map, "help" counts only that long after the last hit.
const HURT_SEC: f64 = 90.0;

/// A bot's line as the chat server sends it.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub bot: usize,
    pub to: Place,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    Room(String),
    Whisper(String),
}

/// What a player wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    /// The room, or the bot whispered to.
    pub at: Place,
    pub text: String,
    pub who: Voice,
}

/// What a bot in trouble asks for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Cry {
    Help {
        map: i64,
    },
    /// A much stronger pilot beside it.
    Strong {
        uid: i64,
        name: String,
    },
}

#[derive(Default)]
pub(crate) struct Talk {
    pub(crate) state: State,
    /// There is a chat server.
    pub(crate) open: bool,
    pub(crate) said: Vec<Said>,
    pub(crate) heard: Vec<Heard>,
    pub(crate) cries: Vec<(usize, Cry)>,
    /// What the bots do once their answer is written.
    pub(crate) deeds: Vec<(f64, usize, Deed)>,
    /// The bots' lines of the last minute.
    sent: Vec<f64>,
    event_at: f64,
    /// Company and hour of the calls to the front.
    pub(crate) fronts: Vec<(i64, i64)>,
    map_calls: HashMap<String, f64>,
    pub(super) moments: super::moments::Moments,
    pub(crate) rules: super::moderation::Rules,
}

/// The channel of a room.
pub(crate) fn channel_of(route: &str) -> Option<Channel> {
    let room = |kind: &str| route.starts_with(&format!("/room/{kind}/"));
    if room("global") {
        Some(Channel::Global)
    } else if room("faction") {
        Some(Channel::Company)
    } else if room("clan") {
        Some(Channel::Clan)
    } else if room("group") {
        Some(Channel::Group)
    } else {
        None
    }
}

impl Crowd {
    /// The bots read and write: a chat server is there.
    pub fn open_chat(&mut self) {
        self.talk.open = true;
        self.choose_moderators();
    }

    /// A bot in trouble calls its clan or its group, if it plays.
    pub fn call_for_help(&mut self, i: usize) {
        if self.bots[i].online {
            let map = self.bots[i].map();
            self.talk.cries.push((i, Cry::Help { map }));
        }
    }

    pub fn hear(&mut self, what: Heard) {
        self.talk.heard.push(what);
    }

    /// The lines that went out since the last time.
    pub fn take_said(&mut self) -> Vec<Said> {
        std::mem::take(&mut self.talk.said)
    }

    pub(crate) fn online_bots(&self) -> Vec<usize> {
        let all = self.bots.iter().filter(|b| b.online);
        all.map(|b| b.slot).collect()
    }

    /// Online and not destroyed.
    pub(crate) fn live_bots(&self) -> Vec<usize> {
        let all = self.online_bots().into_iter();
        all.filter(|i| self.bots[*i].dead_until <= self.now)
            .collect()
    }

    /// The room a bot writes to.
    pub(crate) fn route(&self, i: usize, channel: Channel) -> Option<String> {
        let b = &self.bots[i];
        match channel {
            Channel::Global => Some("/room/global/local/".into()),
            Channel::Company => Some(format!("/room/faction/{}/", b.company())),
            Channel::Clan => b
                .has_clan()
                .then(|| format!("/room/clan/{}/", b.int("clan"))),
            Channel::Group => {
                let squad = self.society.squad(b.uid());
                squad.map(|s| format!("/room/group/group_{}/", s.id))
            }
            Channel::Whisper => None,
        }
    }

    /// The bot as the others hear it.
    pub(crate) fn voice(&self, i: usize) -> Voice {
        let b = &self.bots[i];
        Voice {
            uid: b.uid(),
            name: b.name().to_string(),
            company: b.company(),
            clan_tag: b.clan_tag().to_string(),
            admin: false,
        }
    }

    // ------------------------------------------------------------ writing
    /// Puts a line among those that wait, unless the bot may not or does not want to write.
    pub(crate) fn queue(&mut self, line: Line) -> bool {
        if line.text.is_empty() || !self.may("chat") {
            return false;
        }
        let b = &mut self.bots[line.bot];
        if !line.priority && b.is_warned("chat", line.at) && b.r.random() < 0.75 {
            return false;
        }
        self.lines.push(line);
        true
    }

    /// The bot writes, after the time a pilot needs to type it.
    pub(crate) fn speak(&mut self, i: usize, channel: Channel, text: Option<String>, now: f64) {
        self.write(Line::new(i, channel, text.unwrap_or_default(), now));
    }

    /// The same for a whole line; its time is when the bot starts.
    pub(crate) fn write(&mut self, mut line: Line) -> bool {
        if line.text.is_empty() || !self.may("chat") {
            return false;
        }
        let b = &mut self.bots[line.bot];
        if !line.priority && b.is_warned("chat", line.at) && b.r.random() < 0.75 {
            return false;
        }
        line.at += b.typing_sec(&line.text);
        line.first = line.at;
        self.lines.push(line);
        true
    }

    /// To a player: a whisper, or a line in the channel they wrote in.
    pub(crate) fn reply(
        &mut self,
        i: usize,
        channel: Channel,
        text: Option<String>,
        name: &str,
        now: f64,
    ) {
        let to = (channel == Channel::Whisper).then(|| name.to_string());
        self.write(Line {
            to,
            ..Line::new(i, channel, text.unwrap_or_default(), now)
        });
    }

    fn send_due(&mut self, now: f64) {
        let lines = std::mem::take(&mut self.lines);
        let (due, later): (Vec<Line>, Vec<Line>) = lines.into_iter().partition(|l| l.at <= now);
        self.lines = later;
        for line in due {
            self.send(line, now);
        }
    }

    fn send(&mut self, mut line: Line, now: f64) {
        let i = line.bot;
        if !self.bots[i].online {
            return;
        }
        if matches!(line.channel, Channel::Global | Channel::Company) {
            if self.muted(self.bots[i].name(), now) > 0.0 {
                return;
            }
            self.talk.sent.retain(|t| now - t < 60.0);
            if self.talk.sent.len() as i64 >= self.whole("chat_min") && !line.priority {
                // It waits a little; too long, it is dropped.
                if now - line.first < 60.0 {
                    line.at = now + self.bots[i].r.uniform(6.0, 15.0);
                    self.lines.push(line);
                }
                return;
            }
            self.talk.sent.push(now);
        }
        let said = json!({"channel": line.channel.name(), "text": line.text, "recipient": line.to});
        self.bots[i].event_at("said", now, said);
        let out = |to: Place| Said {
            bot: i,
            to,
            text: line.text.clone(),
        };
        if let Some(name) = &line.to {
            self.talk.said.push(out(Place::Whisper(name.clone())));
            return;
        }
        let route = self.route(i, line.channel);
        if let Some(route) = &route {
            self.talk.said.push(out(Place::Room(route.clone())));
        }
        let voice = self.voice(i);
        self.moderate(&voice, &line.text, line.channel, now);
        if let Some(route) = route {
            self.heard_bot(&line, &route, now);
        }
    }

    // ------------------------------------------------------------ the tick
    /// What the bots hear, say by themselves and send; every second.
    pub(crate) fn chat_tick(&mut self, now: f64) {
        if !self.talk.open {
            return self.send_due(now);
        }
        self.wear_tags(now);
        for (i, cry) in std::mem::take(&mut self.talk.cries) {
            if self.bots[i].online {
                self.cry(i, cry, now);
            }
        }
        for heard in std::mem::take(&mut self.talk.heard) {
            self.listen(&heard, now);
        }
        if now - self.talk.event_at >= EVENT_SEC {
            self.talk.event_at = now;
            self.tell_events(now);
            self.small_talk(now);
            self.taunt(now);
            self.start_private(now);
            self.group_banter(now);
            self.see_admin(now);
            self.recall_rules(now);
        }
        let deeds = std::mem::take(&mut self.talk.deeds);
        let (due, later): (Vec<_>, Vec<_>) = deeds.into_iter().partition(|d| d.0 <= now);
        self.talk.deeds = later;
        for (_, i, deed) in due {
            if self.bots[i].online {
                self.carry_out(i, deed, now);
            }
        }
        self.send_due(now);
    }

    /// A bot calls its clan or group for help, or asks a strong pilot.
    fn cry(&mut self, i: usize, cry: Cry, now: f64) {
        let me = self.bots[i].uid();
        let squad = self.society.squad(me);
        match cry {
            Cry::Help { map } => {
                let b = &mut self.bots[i];
                let channel = if b.has_clan() {
                    Channel::Clan
                } else if squad.is_some() {
                    Channel::Group
                } else {
                    Channel::Company
                };
                let map = b.catalog().links.name(map);
                let text = b.phrase("call_help", &[("map", &map)]);
                let text = text.filter(|t| !t.is_empty());
                self.write(Line {
                    priority: true,
                    ..Line::new(i, channel, text.unwrap_or(format!("help {map}")), now)
                });
                let mut mates = self.online_bots();
                let together = squad.as_ref().map(|s| s.members.clone());
                mates.retain(|o| {
                    let other = &self.bots[*o];
                    let with = together.as_ref().is_some_and(|g| g.contains(&other.uid()));
                    *o != i && (self.bots[i].same_clan(other) || with)
                });
                let voice = self.voice(i);
                let call = Call {
                    who: &voice,
                    map: Some(&map),
                    most: Some(3),
                    silent: true,
                };
                let coming = self.help_call(call, &mates, channel, now);
                if squad.is_none_or(|s| s.leader == me) {
                    for o in &coming {
                        let uid = self.bots[*o].uid();
                        if self.society.squad(uid).is_none() {
                            self.ask_group(i, Ask::Invite(uid), now);
                        }
                    }
                }
                let names: Vec<&str> = coming.iter().map(|o| self.bots[*o].name()).collect();
                let e = json!({"map": map, "coming": names});
                self.bots[i].event_at("called_help", now, e);
            }
            Cry::Strong { uid, name } => {
                if squad.is_some() || self.society.squad(uid).is_some() {
                    return;
                }
                self.ask_group(i, Ask::Invite(uid), now);
                let b = &mut self.bots[i];
                let text = b.phrase("ask_strong_help", &[("name", &name)]);
                let text = text.filter(|t| !t.is_empty());
                self.write(Line {
                    to: Some(name.clone()),
                    priority: true,
                    ..Line::new(
                        i,
                        Channel::Whisper,
                        text.unwrap_or("can you help me?".into()),
                        now,
                    )
                });
                self.bots[i].event_at("asked_strong", now, json!({"name": name}));
            }
        }
    }

    // ------------------------------------------------------------ the players' messages
    fn listen(&mut self, h: &Heard, now: f64) {
        match &h.at {
            Place::Room(route) => {
                let channel = channel_of(route);
                if let Some(c @ (Channel::Global | Channel::Company)) = channel {
                    self.moderate(&h.who, &h.text, c, now);
                    self.map_call(c, &h.text, &h.who, now);
                }
                if channel == Some(Channel::Group) && self.group_order(&h.text, &h.who, now) {
                    return;
                }
                if channel == Some(Channel::Clan) {
                    let all = self.listeners(Channel::Clan, &h.who, true);
                    if self.clan_order(Channel::Clan, &h.text, &h.who, &all, now) {
                        return;
                    }
                }
                let Some(channel) = channel else { return };
                let all = self.listeners(channel, &h.who, true);
                if !self.heed_admin(channel, &all, &h.text, &h.who, now) {
                    self.answer_room(route, channel, &h.text, &h.who, now);
                }
            }
            Place::Whisper(name) => {
                // Even one that has just left: its answer is lost.
                let Some(i) = self.find(name) else { return };
                let c = Channel::Whisper;
                if !self.clan_order(c, &h.text, &h.who, &[i], now)
                    && !self.heed_admin(c, &[i], &h.text, &h.who, now)
                {
                    self.answer_whisper(i, &h.text, &h.who, now);
                }
            }
        }
    }

    /// The bots that hear a channel; `alive`: without those that wait to come back.
    pub(crate) fn listeners(&self, channel: Channel, who: &Voice, alive: bool) -> Vec<usize> {
        let mut all = if alive {
            self.live_bots()
        } else {
            self.online_bots()
        };
        match channel {
            Channel::Company => all.retain(|i| self.bots[*i].company() == who.company),
            Channel::Clan => all.retain(|i| {
                let tag = self.bots[*i].clan_tag();
                !tag.is_empty() && tag == who.clan_tag
            }),
            Channel::Group => {
                let known = self.find(&who.name).map(|b| self.bots[b].uid());
                let uid = known.or_else(|| self.society.person_named(&who.name).map(|p| p.uid));
                let group = uid.and_then(|u| self.society.group(u)).unwrap_or_default();
                all.retain(|i| group.contains(&self.bots[*i].uid()));
            }
            Channel::Global | Channel::Whisper => {}
        }
        all
    }

    fn answer_room(&mut self, route: &str, channel: Channel, text: &str, who: &Voice, now: f64) {
        let name = who.name.as_str();
        if self.find(name).is_some() {
            return;
        }
        let (kind, map) = intent(text);
        let map = map.as_deref();
        let all = self.listeners(channel, who, true);
        let asked = kind.filter(|k| k.request() || *k == Intent::Assist);
        let Some(kind) = asked else {
            let all = self.listeners(channel, who, false);
            return self.on_player(channel, text, who, &all, now, Some(route));
        };
        let q = Request {
            kind,
            who,
            map,
            text,
            mail: false,
        };
        let mut named = all.clone();
        named.retain(|i| is_mentioned(self.bots[*i].name(), text));
        let call = Call::of(who, map);
        for i in &named {
            self.bots[*i].memory.event(name, "chat", now, 1.0);
            if kind == Intent::Assist {
                self.help_call(call, &[*i], channel, now);
            } else {
                self.answer_request(*i, q, None, channel, now);
            }
        }
        if !named.is_empty() {
            return;
        }
        match kind {
            Intent::Assist => {
                if map.is_some() {
                    self.help_call(call, &all, channel, now);
                }
            }
            Intent::Follow => {
                if channel == Channel::Group {
                    for i in all.into_iter().take(3) {
                        self.answer_request(i, q, None, channel, now);
                    }
                }
            }
            Intent::Friend => {}
            _ => {
                let called = self.open_call(q, &all, now);
                let nobody = called.is_empty();
                for (i, d) in called {
                    self.answer_request(i, q, d, channel, now);
                }
                if nobody && kind == Intent::Clan {
                    // Somebody may still talk about clans.
                    let all = self.listeners(channel, who, false);
                    self.on_player(channel, text, who, &all, now, Some(route));
                } else if nobody
                    && matches!(kind, Intent::Group | Intent::Quest)
                    && !all.is_empty()
                    && self.r.random() < 0.5
                {
                    let keen = |b: &mut crate::bot::Bot| b.trait_of("sociability") * b.r.random();
                    let i = best_drawn(&all, |i| keen(&mut self.bots[i])).unwrap_or(all[0]);
                    let meta = Meta {
                        kind: Kind::React,
                        reply_to: Some(name.to_string()),
                        ..Meta::default()
                    };
                    let s = Say {
                        meta,
                        ..Say::default()
                    };
                    self.say(i, "group_busy", channel, now, s);
                }
            }
        }
    }

    /// A request to nobody: the bots that answer it, with what they decided.
    fn open_call(&mut self, q: Request, all: &[usize], now: f64) -> Vec<(usize, Option<Decision>)> {
        let company = q.who.company;
        if q.kind == Intent::Duel {
            let mut foes = all.to_vec();
            foes.retain(|i| self.bots[*i].company() != company);
            let foes = ranked(&foes, |i| {
                let b = &mut self.bots[i];
                b.trait_of("aggression") * b.r.uniform(0.5, 1.5)
            });
            return self.takers(q, &foes[..foes.len().min(4)], 1, now);
        }
        let mut near = all.to_vec();
        near.retain(|i| company == 0 || self.bots[*i].company() == company);
        match q.kind {
            Intent::Gate => {
                // As many as were asked for.
                let count = GATE_COUNT.captures(q.text);
                let count = count.and_then(|c| c[1].parse().ok()).unwrap_or(3);
                let near = ranked(&near, |i| {
                    let b = &mut self.bots[i];
                    (b.trait_of("sociability") + b.trait_of("ambition")) * b.r.uniform(0.5, 1.5)
                });
                self.takers(q, &near[..near.len().min(12)], count, now)
            }
            Intent::Group | Intent::Quest | Intent::Private => {
                let near = ranked(&near, |i| {
                    let b = &mut self.bots[i];
                    b.trait_of("sociability") * b.r.uniform(0.5, 1.5)
                });
                self.takers(q, &near[..near.len().min(4)], 1, now)
            }
            _ => {
                let mut with: Vec<(bool, f64, usize)> = Vec::new();
                for i in near {
                    let name = self.bots[i].name().to_string();
                    if let Some(k) = self.clan_with(&name) {
                        let member = k["leader"] != name.to_lowercase().as_str();
                        with.push((member, -self.bots[i].trait_of("talkativeness"), i));
                    }
                }
                with.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
                with.iter().take(2).map(|x| (x.2, None)).collect()
            }
        }
    }

    /// They think about it one after the other, until enough of them accept.
    fn takers(
        &mut self,
        q: Request,
        all: &[usize],
        count: usize,
        now: f64,
    ) -> Vec<(usize, Option<Decision>)> {
        let mut out = Vec::new();
        for i in all {
            let d = self.decision(*i, q, now).filter(Decision::accepts);
            if d.is_some() {
                out.push((*i, d));
                if out.len() >= count {
                    break;
                }
            }
        }
        out
    }

    fn answer_whisper(&mut self, i: usize, text: &str, who: &Voice, now: f64) {
        let name = who.name.as_str();
        let (mut kind, map) = intent(text);
        if self.bots[i].social.word.taken_up(name, text, now) {
            kind = Some(Intent::Group);
        }
        let c = Channel::Whisper;
        let asked = kind.filter(|k| k.request() || *k == Intent::Assist);
        let Some(kind) = asked else {
            return self.on_player(c, text, who, &[i], now, None);
        };
        self.bots[i].memory.event(name, "chat", now, 1.0);
        let q = Request {
            kind,
            who,
            map: map.as_deref(),
            text,
            mail: false,
        };
        if kind != Intent::Assist {
            return self.answer_request(i, q, None, c, now);
        }
        let call = Call::of(who, q.map);
        let comes = !self.help_call(call, &[i], Channel::Company, now).is_empty();
        if comes {
            // It says so in private only.
            let public = |l: &Line| l.bot == i && l.channel == Channel::Company;
            self.lines.retain(|l| !public(l));
        }
        let state = if comes { "reply_yes" } else { "reply_no" };
        let text = self.bots[i].phrase(state, &[]);
        self.reply(i, c, text, name, now);
    }

    // ------------------------------------------------------------ calls for help
    /// Some of the helpful bots of the pilot's company or clan go there -> those.
    pub(crate) fn help_call(
        &mut self,
        call: Call,
        all: &[usize],
        channel: Channel,
        now: f64,
    ) -> Vec<usize> {
        if !self.may("assist") {
            return Vec::new();
        }
        let name = call.who.name.as_str();
        let map = match call.map {
            Some(m) => self.pack.catalog.links.named(m),
            // Only somebody under fire needs help where they are.
            None => {
                let person = self.society.person_named(name);
                let hurt = |p: &crate::society::Person| now - self.society.hurt_at(p.uid);
                person.filter(|p| hurt(p) < HURT_SEC).map(|p| p.map)
            }
        };
        let Some(map) = map.filter(|m| self.is_known_map(*m)) else {
            return Vec::new();
        };
        let most = call.most.unwrap_or(match self.whole("help_max") {
            n if n > 0 => n as usize,
            _ => 0,
        });
        let order = ranked(all, |i| {
            let b = &mut self.bots[i];
            b.trait_of("helpfulness") * b.r.uniform(0.6, 1.4)
        });
        let mut coming = Vec::new();
        for i in order {
            if coming.len() >= most {
                break;
            }
            let b = &self.bots[i];
            let mate = !call.who.clan_tag.is_empty() && b.clan_tag() == call.who.clan_tag;
            if b.company() != call.who.company && !mate || !self.reaches(i, map) {
                continue;
            }
            let b = &mut self.bots[i];
            let mut p = 0.15 + 0.6 * b.trait_of("helpfulness") + 0.5 * b.memory.relation(name, now)
                - 0.3 * b.mood.get(Emotion::Fatigue);
            if matches!(b.goal, Some(Goal::Quest | Goal::Group)) {
                p -= 0.2;
            }
            if b.r.random() >= p {
                continue;
            }
            coming.push(i);
            b.force("assist", 1.2, 900.0, json!({"map": map, "name": name}), now);
            b.memory.event(name, "i_helped", now, 1.0);
            let place = self.map_name(map);
            if !call.silent && !self.help_reply(i, name, &place, channel, now) {
                let text = self.bots[i].phrase("going_to_help", &[("map", &place)]);
                self.speak(i, channel, text, now);
            }
        }
        coming
    }

    /// A map named in the global or company channel draws the player's friends there, and their enemies.
    fn map_call(&mut self, channel: Channel, text: &str, who: &Voice, now: f64) {
        let name = who.name.as_str();
        if !self.on("map_call") || name.is_empty() || self.find(name).is_some() {
            return;
        }
        let map = super::intent::map_in(text).and_then(|m| self.map_named(&m));
        let Some(map) = map.filter(|m| roamed(*m)) else {
            return;
        };
        let key = name.to_lowercase();
        let last = self.talk.map_calls.get(&key).copied().unwrap_or(0.0);
        if now - last < MAP_CALL_SEC {
            return;
        }
        self.talk.map_calls.insert(key, now);
        let busy = [Goal::Assist, Goal::Duel, Goal::Group];
        let mut all = self.live_bots();
        all.retain(|i| {
            !self.bots[*i].goal.is_some_and(|g| busy.contains(&g)) && self.reaches(*i, map)
        });
        let order = ranked(&all, |i| {
            let b = &mut self.bots[i];
            b.memory.relation(name, now).abs() * b.r.uniform(0.7, 1.3)
        });
        let (mut friends, mut hunters) = (0, 0);
        let place = self.map_name(map);
        let level = self.whole("pvp_level");
        for i in order {
            let felt = self.bots[i].memory.relation(name, now);
            let plan = json!({"map": map, "name": name});
            if felt >= MAP_CALL_REL
                && self.may("assist")
                && friends < self.whole("map_call_friends")
            {
                let b = &mut self.bots[i];
                let p = 0.3 + 0.6 * felt + 0.2 * b.trait_of("helpfulness")
                    - 0.2 * b.mood.get(Emotion::Fatigue);
                if b.r.random() >= p {
                    continue;
                }
                friends += 1;
                b.force("assist", 1.2, 900.0, plan, now);
                if b.r.random() < 0.5 {
                    let text = b.phrase("going_to_help", &[("map", &place)]);
                    let at = now + b.r.uniform(3.0, 12.0);
                    self.speak(i, channel, text, at);
                }
            } else if felt <= -MAP_CALL_REL
                && self.bots[i].company() != who.company
                && self.may("pvp")
                && self.may("attack_player")
                && self.bots[i].level() >= level
                && hunters < self.whole("map_call_hunters")
            {
                let b = &mut self.bots[i];
                let p = 0.3 - 0.6 * felt + 0.2 * b.trait_of("aggression");
                if b.r.random() < p {
                    // Without a word.
                    hunters += 1;
                    b.force("duel", 1.5, 900.0, plan, now);
                }
            }
        }
    }
}

static GATE_COUNT: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| super::text::loose(r"\b([1-7])\b"));

/// Somebody needs help.
#[derive(Clone, Copy)]
pub(crate) struct Call<'a> {
    pub who: &'a Voice,
    pub map: Option<&'a str>,
    /// At most this many come; the pack's own number when missing.
    pub most: Option<usize>,
    /// They come without a word.
    pub silent: bool,
}

impl<'a> Call<'a> {
    fn of(who: &'a Voice, map: Option<&'a str>) -> Call<'a> {
        Call {
            who,
            map,
            most: None,
            silent: false,
        }
    }
}
