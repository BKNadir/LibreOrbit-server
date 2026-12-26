//! What makes the bots talk by themselves (`bot/chat_engine.py`): what happens to them, the calendar, their matches, their friends among the
//! players, a word to their group, a taunt.

use super::dialog::{Kind, Meta, Say, best_drawn};
use super::grammar::Slots;
use super::knowledge::{company_name, slots};
use super::topics::{News, Purpose};
use crate::bot::Bot;
use crate::crowd::Crowd;
use crate::goals::Goal;
use crate::number;
use crate::personality::Emotion;
use crate::society::clans::whole;
use crate::society::{Channel, Line, Person};
use lo_save::truthy;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Between two advertisements of a clan, and of any clan.
const RECRUIT_CLAN_SEC: f64 = 7200.0;
const RECRUIT_ANY_SEC: f64 = 1500.0;
const REPEAT_SEC: f64 = 2700.0;
const BOT_GAP_SEC: f64 = 600.0;
/// The calls of one pilot, of a side on a map, and the same call.
const TEAM_BOT_SEC: f64 = 90.0;
const TEAM_GAP_SEC: f64 = 12.0;
const TEAM_PER_MIN: usize = 3;
const TEAM_SAME_SEC: f64 = 40.0;
const LFG_SEC: f64 = 600.0;
const PRIVATE_SEC: f64 = 720.0;

type Side = (i64, i64);

#[derive(Default)]
pub(crate) struct Moments {
    /// Clan (0: any) -> its last advertisement.
    recruited: HashMap<String, f64>,
    recruited_at: Option<f64>,
    written: Vec<(f64, String)>,
    /// Bot -> its last word about trade or its clan.
    word_at: HashMap<usize, f64>,
    calendar_at: Option<f64>,
    calendar_on: Option<(f64, BTreeSet<String>)>,
    calendar_said: HashMap<String, f64>,
    calls: HashMap<Side, Vec<f64>>,
    called: HashMap<i64, f64>,
    call_same: HashMap<(Side, String, String), f64>,
    lfg: HashMap<(i64, String), f64>,
    /// Pilot -> the last whisper about a shot.
    whispered: HashMap<String, f64>,
    /// Player -> seen first, whispered to last.
    seen: HashMap<String, f64>,
    private: HashMap<String, f64>,
    /// Group -> its next word.
    banter: HashMap<i64, f64>,
}

fn team_act(what: &str) -> Option<&'static str> {
    Some(match what {
        "push" => "team_push",
        "defend" => "team_defend",
        "retreat" => "team_retreat",
        "regroup" => "team_regroup",
        "need_heal" => "team_need_heal",
        "healed" => "team_healed",
        "point_taken" => "team_point_taken",
        "point_lost" => "team_point_lost",
        "carrier" => "team_carrier",
        "goal_push" => "team_goal_push",
        _ => return None,
    })
}

fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

/// The letters and digits alone.
fn letters(text: &str) -> String {
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    text.to_lowercase().chars().filter(word).collect()
}

impl Crowd {
    pub(crate) fn rude(&self) -> i64 {
        self.whole("rude_chat")
    }

    /// The bots' new events turn into chat.
    pub(super) fn tell_events(&mut self, now: f64) {
        for i in 0..self.bots.len() {
            let b = &mut self.bots[i];
            if !b.online {
                continue;
            }
            let since = b.social.told_at.replace(now).unwrap_or(now);
            let new = b.events.iter().filter(|e| number(&e["t"]) > since);
            for e in new.cloned().collect::<Vec<Value>>() {
                self.tell_of(i, &e, now);
            }
        }
        let looked = self.talk.moments.calendar_at.unwrap_or(-1e9);
        if now - looked >= 60.0 {
            self.talk.moments.calendar_at = Some(now);
            self.tell_calendar(now);
        }
    }

    /// An event that really began or ended, at most once in three hours.
    fn tell_calendar(&mut self, now: f64) {
        let catalog = self.pack.catalog.clone();
        let calendar = &catalog.calendar;
        let mut on = calendar.active(now);
        on.retain(|k| calendar.event(k).is_some());
        let before = self.talk.moments.calendar_on.replace((now, on.clone()));
        let Some((prev, old)) = before.filter(|_| self.may("chat")) else {
            return;
        };
        let mut changed: Vec<(&String, bool)> = on.difference(&old).map(|k| (k, true)).collect();
        changed.extend(old.difference(&on).map(|k| (k, false)));
        changed.sort();
        for (k, started) in changed {
            let period = calendar.period(k, if started { now } else { prev });
            let just = |t: f64| (0.0..600.0).contains(&(now - t));
            let real = match period {
                Some((from, _)) if started => calendar.forced(k) || just(from),
                Some((_, to)) => just(to),
                None => started && calendar.forced(k),
            };
            let said = &mut self.talk.moments.calendar_said;
            let last = said.get(k).copied().unwrap_or(-1e9);
            if real && now - last >= 3.0 * 3600.0 {
                said.insert(k.clone(), now);
                self.tell_event(k, started, now);
            }
        }
    }

    fn tell_of(&mut self, i: usize, e: &Value, now: f64) {
        let kind = e["type"].as_str().unwrap_or_default();
        let b = &mut self.bots[i];
        let talk = b.trait_of("talkativeness");
        let at_home = Channel::Company;
        match kind {
            "team" => {
                self.call_team(i, e, now);
            }
            "tdm_done" | "sc_done" => self.tell_match(i, e, now),
            "pvp_queue" => self.seek_players(i, e, now),
            "witness" => self.tell_witness(i, e, now),
            "diplomacy" => {
                let state = match e["form"].as_i64() {
                    Some(0) => "peace",
                    Some(1) => "alliance",
                    Some(3) => "war_declared",
                    _ => return,
                };
                let came = truthy(&e["incoming"]);
                if came && !truthy(&e["accept"]) || b.r.random() >= 0.4 + 0.5 * talk {
                    return;
                }
                // An offer of peace is not announced before it is accepted.
                if state == "peace" && !came {
                    return;
                }
                let clan = text(&e["clan"]);
                let tag = if truthy(&e["tag"]) {
                    text(&e["tag"])
                } else {
                    clan.clone()
                };
                let line = b.phrase(state, &[("clan", &clan), ("tag", &tag)]);
                let at = now + b.r.uniform(5.0, 30.0);
                let war = state == "war_declared";
                let channel = if war { Channel::Global } else { at_home };
                self.speak(i, channel, line, at);
            }
            "i_killed_boss" => {
                if b.r.random() < 0.3 * talk {
                    self.tell(i, News::KilledBoss, at_home, Slots::new(), now);
                }
            }
            "level" => {
                if b.r.random() < 0.25 * talk {
                    let level = slots([("level", text(&e["level"]))]);
                    self.tell(i, News::Level, at_home, level, now);
                }
            }
            "new_ship" => {
                if b.r.random() < 0.45 * talk {
                    let global = b.r.random() < 0.4;
                    let channel = if global { Channel::Global } else { at_home };
                    self.tell(i, News::NewShip, channel, Slots::new(), now);
                }
            }
            "death" => self.tell_death(i, e, talk, now),
            "i_killed_player" => self.tell_player_shot(i, e, talk, now),
            "clan_founded" => {
                let clan = text(&e["name"]);
                if self.may_recruit(&clan, now) {
                    let b = &mut self.bots[i];
                    let level = (b.level() - 4).max(3).to_string();
                    let f = [
                        ("tag", &*text(&e["tag"])),
                        ("clan", &clan),
                        ("level", &level),
                    ];
                    let line = b.phrase("clan_recruit", &f);
                    let at = now + b.r.uniform(20.0, 120.0);
                    self.speak(i, Channel::Global, line, at);
                }
            }
            "i_killed" => {
                let victim = text(&e["victim"]);
                let p = 0.1 + 0.4 * talk * b.trait_of("aggression");
                if !victim.is_empty() && b.r.random() < p {
                    self.tell(i, News::PvpWin, at_home, slots([("name", victim)]), now);
                }
            }
            "gate_done" => {
                if b.r.random() < 0.5 * talk {
                    self.tell(i, News::GateDone, at_home, Slots::new(), now);
                }
            }
            "mode_done" => {
                if truthy(&e["mod"]) && b.r.random() < 0.3 * talk {
                    let gate = super::dialog::without_brackets(&text(&e["mod"]));
                    self.tell(i, News::ModeDone, at_home, slots([("gate", gate)]), now);
                }
            }
            "quest_done" => {
                if b.r.random() < 0.05 * talk {
                    self.tell(i, News::QuestDone, at_home, Slots::new(), now);
                }
            }
            _ => {}
        }
    }

    /// At most a whisper a minute to the same player.
    fn whispered(&self, name: &str, now: f64) -> bool {
        let last = self.talk.moments.whispered.get(&name.to_lowercase());
        now - last.copied().unwrap_or(0.0) < 60.0
    }

    fn whisper(&mut self, i: usize, name: &str, text: Option<String>, now: f64) {
        self.reply(i, Channel::Whisper, text, name, now);
    }

    fn tell_death(&mut self, i: usize, e: &Value, talk: f64, now: f64) {
        let killer = text(&e["killer"]);
        let to = if killer.is_empty() {
            text(&e["name"])
        } else {
            killer.clone()
        };
        if self.whispered(&to, now) {
            return;
        }
        let by_bot = self.find(&killer).is_some();
        let rude = self.rude();
        let b = &mut self.bots[i];
        let map = text(&e["map"]);
        if !killer.is_empty() && !by_bot && b.r.random() < 0.2 + 0.5 * talk {
            let hard = rude as f64;
            let angry = rude > 0
                && b.mood.get(Emotion::Anger) > 0.55 - 0.1 * hard
                && b.trait_of("aggression") > 0.6 - 0.1 * hard;
            let line = b.phrase(if angry { "died_angry" } else { "died" }, &[]);
            let whispered = &mut self.talk.moments.whispered;
            whispered.insert(killer.to_lowercase(), now);
            self.whisper(i, &killer, line, now);
        } else if by_bot && b.r.random() < 0.15 + 0.35 * talk {
            // Another bot shot it: its company hears it.
            let f = slots([("name", killer), ("map", map)]);
            self.tell(i, News::PvpLoss, Channel::Company, f, now);
        } else if killer.is_empty() && b.r.random() < 0.12 * talk {
            let f = slots([("map", map)]);
            self.tell(i, News::Death, Channel::Company, f, now);
        }
    }

    fn tell_player_shot(&mut self, i: usize, e: &Value, talk: f64, now: f64) {
        let name = text(&e["name"]);
        let rude = self.rude();
        if self.whispered(&name, now) || self.bots[i].r.random() >= 0.25 + 0.3 * talk {
            return;
        }
        let whispered = &mut self.talk.moments.whispered;
        whispered.insert(name.to_lowercase(), now);
        let b = &mut self.bots[i];
        let line = if rude > 0 {
            b.phrase("i_killed", &[])
        } else {
            Some("gg".into())
        };
        self.whisper(i, &name, line, now);
        let b = &mut self.bots[i];
        let p = 0.25 * (rude - 1) as f64 * b.trait_of("aggression");
        if rude >= 2 && !name.is_empty() && b.r.random() < p {
            let map = b.catalog().links.name(b.map());
            let line = b.phrase("banter_kill", &[("name", &name), ("map", &map)]);
            let at = now + b.r.uniform(4.0, 15.0);
            self.speak(i, Channel::Global, line, at);
        }
    }

    fn tell_witness(&mut self, i: usize, e: &Value, now: f64) {
        let own = self.bots[i].name().to_lowercase();
        let (who, name) = (text(&e["who"]), text(&e["name"]));
        let (act, field) = match e["sub"].as_str() {
            Some("boss") if !who.is_empty() && who.to_lowercase() != own => {
                ("witness_boss", ("who", who))
            }
            Some("player_died") if !name.is_empty() => ("witness_death", ("name", name)),
            // A boss or an event's alien appeared.
            Some("spawn") if !name.is_empty() => {
                let kept = |c: &char| c.is_alphanumeric() || c.is_whitespace() || "_-".contains(*c);
                let alien: String = name.chars().filter(kept).collect();
                let alien = alien.trim_matches([' ', '-']).to_lowercase();
                ("witness_spawn", ("alien", alien))
            }
            _ => return,
        };
        self.tell_seen(i, act, slots([field]), now);
    }

    // ------------------------------------------------------------ team modes
    /// A short call to its side, when a player is there.
    fn call_team(&mut self, i: usize, e: &Value, now: f64) -> bool {
        let what = e["sub"].as_str().unwrap_or_default();
        let Some(act) = team_act(what).filter(|_| self.may("chat")) else {
            return false;
        };
        let b = &mut self.bots[i];
        let side = (b.map(), b.company());
        let near = |p: &Person| (p.map, p.company) == side;
        if b.body.is_none() || !self.society.players().iter().any(near) {
            return false;
        }
        let m = &mut self.talk.moments;
        let times = m.calls.entry(side).or_default();
        times.retain(|t| now - t < 60.0);
        let same = (side, what.to_string(), text(&e["point"]));
        let ago = |t: Option<&f64>| now - t.copied().unwrap_or(-1e9);
        if times.len() >= TEAM_PER_MIN
            || times.last().is_some_and(|t| now - t < TEAM_GAP_SEC)
            || ago(m.called.get(&b.uid())) < TEAM_BOT_SEC
            || ago(m.call_same.get(&same)) < TEAM_SAME_SEC
        {
            return false;
        }
        let shy = if b.quiet() { 0.3 } else { 1.0 };
        if b.r.random() > (0.3 + 0.6 * b.trait_of("talkativeness")) * shy {
            return false;
        }
        let uid = b.uid();
        let mut fields = Slots::new();
        for (from, to) in [("point", "point"), ("who", "name")] {
            if truthy(&e[from]) {
                fields.insert(to.into(), text(&e[from]));
            }
        }
        if !self.callout(i, act, fields, now) {
            return false;
        }
        let m = &mut self.talk.moments;
        m.calls.entry(side).or_default().push(now);
        m.called.insert(uid, now);
        m.call_same.insert(same, now);
        if m.called.len() + m.call_same.len() > 400 {
            m.called.retain(|_, t| now - *t < 120.0);
            m.call_same.retain(|_, t| now - *t < 120.0);
        }
        true
    }

    /// Won or lost, now and then with its kills.
    fn tell_match(&mut self, i: usize, e: &Value, now: f64) {
        let b = &mut self.bots[i];
        // Who won, and the history first.
        b.after_match(now);
        let same = |x: &&Value| x["type"] == e["type"] && x["t"] == e["t"];
        let won = b.events.iter().find(same).and_then(|x| x["won"].as_bool());
        let Some(won) = won else { return };
        if b.r.random() > 0.15 + 0.35 * b.trait_of("talkativeness") {
            return;
        }
        let key = if e["type"] == "tdm_done" {
            "team_deathmatch"
        } else {
            "sector_control"
        };
        let lang = self.persona(i).lang;
        let mut f = slots([("event", self.event_name(lang, key))]);
        let kills = e["kills"].as_i64().unwrap_or(0);
        if kills >= 3 {
            f.insert("kills".into(), kills.to_string());
        }
        let news = if won { News::MatchWin } else { News::MatchLoss };
        self.tell(i, news, Channel::Company, f, now);
    }

    /// "tdm anyone?"
    fn seek_players(&mut self, i: usize, e: &Value, now: f64) {
        let mode = e["mode"].as_str().unwrap_or_default();
        let key = match mode {
            "tdm" => "team_deathmatch",
            "sc" => "sector_control",
            _ => return,
        };
        let b = &mut self.bots[i];
        let side = (b.company(), mode.to_string());
        let last = self.talk.moments.lfg.get(&side).copied();
        if now - last.unwrap_or(-1e9) < LFG_SEC {
            return;
        }
        let p = 0.2 + 0.4 * b.trait_of("sociability") * b.trait_of("talkativeness");
        if b.r.random() > p || b.quiet() || !self.looking_for(i, key, now) {
            return;
        }
        self.talk.moments.lfg.insert(side, now);
    }

    // ------------------------------------------------------------ the players
    /// A friend whispers to a player: when they come, and now and then.
    pub(super) fn start_private(&mut self, now: f64) {
        if !self.may("chat") {
            return;
        }
        for who in self.society.players() {
            let key = who.name.to_lowercase();
            let m = &mut self.talk.moments;
            let first = *m.seen.entry(key.clone()).or_insert(now);
            let last = m.private.get(&key).copied().unwrap_or(0.0);
            if now - last < PRIVATE_SEC || now - first < 20.0 {
                continue;
            }
            let mut friends = self.live_bots();
            friends.retain(|i| {
                let b = &self.bots[*i];
                b.company() == who.company && b.memory.relation(&who.name, now) >= 0.3
            });
            let liked = |b: &mut Bot| b.memory.relation(&who.name, now) * b.r.uniform(0.6, 1.4);
            let Some(i) = best_drawn(&friends, |i| liked(&mut self.bots[i])) else {
                continue;
            };
            let grouping = self.may("group");
            let b = &mut self.bots[i];
            let idle = matches!(b.goal, Some(Goal::Grinding | Goal::Quest));
            let purpose = if now - first < 300.0 && last == 0.0 {
                Purpose::Greeting
            } else if b.r.random() > 0.35 * (0.5 + b.trait_of("sociability")) {
                // Not this time.
                self.talk.moments.private.insert(key, now - 360.0);
                continue;
            } else if grouping && idle && b.r.random() < 0.6 {
                Purpose::Group
            } else {
                Purpose::Chat
            };
            self.talk.moments.private.insert(key, now);
            if purpose == Purpose::Group {
                b.social.word.offer_group(&who.name, now);
            }
            if self.whisper_first(i, &who.name, purpose, now) {
                continue;
            }
            let state = match purpose {
                Purpose::Greeting => "private_greeting",
                Purpose::Group => "private_group",
                Purpose::Chat => "private_chat",
            };
            let b = &mut self.bots[i];
            let map = b.catalog().links.name(b.map());
            let line = b.phrase(state, &[("name", &who.name), ("map", &map)]);
            let at = now + b.r.uniform(2.0, 10.0);
            self.whisper(i, &who.name, line, at);
        }
    }

    /// A word to a group with a player, every 4 to 8 minutes.
    pub(super) fn group_banter(&mut self, now: f64) {
        if !self.may("chat") {
            return;
        }
        let mut alive = HashSet::new();
        for who in self.society.players() {
            let Some(squad) = self.society.squad(who.uid) else {
                continue;
            };
            alive.insert(squad.id);
            let mut all = self.live_bots();
            all.retain(|i| squad.members.contains(&self.bots[*i].uid()));
            let next = self.talk.moments.banter.get(&squad.id).copied();
            if all.is_empty() || now < next.unwrap_or(0.0) {
                continue;
            }
            let wait = self.r.uniform(240.0, 480.0);
            self.talk.moments.banter.insert(squad.id, now + wait);
            // Not as soon as it is formed.
            if next.is_none() {
                continue;
            }
            let keen = |b: &mut Bot| b.trait_of("talkativeness") * b.r.random();
            let i = best_drawn(&all, |i| keen(&mut self.bots[i])).unwrap_or(all[0]);
            let s = Say {
                delay: Some(0.0),
                ..Say::default()
            };
            if self.say(i, "group_line", Channel::Group, now, s).is_none() {
                let line = self.bots[i].phrase("group_banter", &[]);
                self.speak(i, Channel::Group, line, now);
            }
        }
        self.talk.moments.banter.retain(|id, _| alive.contains(id));
    }

    /// Rude bots tease another company, or a player of it.
    pub(super) fn taunt(&mut self, now: f64) {
        let rude = self.rude();
        if rude < 2 || self.r.random() > 0.05 * (rude - 1) as f64 {
            return;
        }
        let mut all = self.live_bots();
        all.retain(|i| self.bots[*i].trait_of("aggression") > 0.55 && !self.is_moderator(*i));
        let keen = |b: &mut Bot| b.trait_of("aggression") * b.r.random();
        let Some(i) = best_drawn(&all, |i| keen(&mut self.bots[i])) else {
            return;
        };
        let mut foes = self.society.players();
        let b = &mut self.bots[i];
        foes.retain(|p| p.company != b.company());
        let mut hated = foes.clone();
        hated.retain(|p| b.memory.relation(&p.name, now) < -0.2);
        let p = if hated.is_empty() {
            0.3 * (rude - 1) as f64
        } else {
            0.8
        };
        let line = if !foes.is_empty() && b.r.random() < p {
            let name =
                b.r.choice(if hated.is_empty() { &foes } else { &hated })
                    .name
                    .clone();
            let map = b.catalog().links.name(b.map());
            b.phrase("banter_player", &[("name", &name), ("map", &map)])
        } else {
            let own = b.company();
            let others: Vec<i64> = (1..=3).filter(|c| *c != own).collect();
            let company = company_name(*b.r.choice(&others));
            b.phrase("banter_company", &[("company", company)])
        };
        self.speak(i, Channel::Global, line, now);
    }

    // ------------------------------------------------------------ small talk
    fn may_recruit(&mut self, clan: &str, now: f64) -> bool {
        let m = &mut self.talk.moments;
        let ago = |t: Option<f64>| now - t.unwrap_or(-1e9);
        if ago(m.recruited_at) < RECRUIT_ANY_SEC
            || ago(m.recruited.get(clan).copied()) < RECRUIT_CLAN_SEC
        {
            return false;
        }
        m.recruited_at = Some(now);
        m.recruited.insert(clan.to_string(), now);
        true
    }

    /// A sentence nobody wrote lately.
    fn new_phrase(
        &mut self,
        i: usize,
        state: &str,
        f: &[(&str, &str)],
        now: f64,
    ) -> Option<String> {
        let written = &mut self.talk.moments.written;
        written.retain(|x| now - x.0 < REPEAT_SEC);
        for _ in 0..4 {
            let line = self.bots[i].phrase(state, f).filter(|t| !t.is_empty());
            let new = |t: &String| !self.talk.moments.written.iter().any(|x| x.1 == letters(t));
            if let Some(line) = line.filter(new) {
                return Some(line);
            }
        }
        None
    }

    fn wrote(&mut self, i: usize, text: &str, now: f64) {
        let m = &mut self.talk.moments;
        m.written.push((now, letters(text)));
        m.word_at.insert(i, now);
    }

    /// A topic, sometimes an advertisement for its clan or a word about the auction.
    pub(super) fn small_talk(&mut self, now: f64) {
        if self.may("chat") {
            self.open_topic(now);
        }
        let mut all = self.live_bots();
        if all.is_empty() || self.r.random() > 0.065 * (all.len() as f64 / 10.0).min(1.0) {
            return;
        }
        let word_at = &self.talk.moments.word_at;
        all.retain(|i| now - word_at.get(i).copied().unwrap_or(-1e9) >= BOT_GAP_SEC);
        let keen = |b: &mut Bot| b.trait_of("talkativeness") * b.r.random();
        let Some(i) = best_drawn(&all, |i| keen(&mut self.bots[i])) else {
            return;
        };
        let k = self.bots[i].r.random();
        let b = &self.bots[i];
        let kind = b.archetype().to_string();
        if b.has_clan() && kind == "leader" && k < 0.3 && self.advertise(i, now) {
            return;
        }
        if kind != "trader" || k >= 0.25 {
            return;
        }
        let items = ["LF-3", "B02", "iris", "havoc", "x4", "A03", "goli"];
        let item = *self.bots[i].r.choice(&items);
        let s = Say {
            slots: slots([("item", item.to_string())]),
            delay: Some(0.0),
            meta: Meta {
                kind: Kind::Opener,
                depth: 1,
                ..Meta::default()
            },
            ..Say::default()
        };
        if self.say(i, "tell_trade", Channel::Global, now, s).is_some() {
            return self.wrote(i, "trade", now);
        }
        if let Some(line) = self.new_phrase(i, "trade", &[("item", item)], now)
            && self.write(Line::new(i, Channel::Global, line.clone(), now))
        {
            self.wrote(i, &line, now);
        }
    }

    fn advertise(&mut self, i: usize, now: f64) -> bool {
        let own = self.bots[i].name().to_string();
        let Some(k) = self.clan_with(&own) else {
            return false;
        };
        let (tag, clan) = (text(&k["tag"]), text(&k["name"]));
        if k["leader"] != own.to_lowercase().as_str()
            || !self.may_recruit(&whole(&k["id"]).to_string(), now)
        {
            return false;
        }
        let level = (self.bots[i].level() - 4).max(3).to_string();
        let f = [("tag", tag.as_str()), ("clan", &clan), ("level", &level)];
        let Some(line) = self.new_phrase(i, "clan_recruit", &f, now) else {
            return false;
        };
        let sent = self.write(Line::new(i, Channel::Global, line.clone(), now));
        if sent {
            self.wrote(i, &line, now);
        }
        sent
    }

    /// It says hello when it comes, at times.
    pub(crate) fn say_hello(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        let channel = *b.r.choice(&[Channel::Global, Channel::Company]);
        let delay = Some(b.r.uniform(5.0, 40.0));
        if !self.talk.open {
            return;
        }
        let meta = Meta {
            kind: Kind::Event,
            depth: 1,
            acts: &["greet"],
            react: Some("greet_back"),
            ..Meta::default()
        };
        let s = Say {
            delay,
            meta,
            ..Say::default()
        };
        if self.say(i, "hello", channel, now, s).is_none() {
            let b = &mut self.bots[i];
            let channel = *b.r.choice(&[Channel::Global, Channel::Company]);
            let line = b.phrase("greeting", &[]);
            let at = now + b.r.uniform(5.0, 40.0);
            self.speak(i, channel, line, at);
        }
    }

    /// And good bye, at once.
    pub(crate) fn say_bye(&mut self, i: usize, now: f64) {
        if !self.talk.open {
            return;
        }
        let meta = Meta {
            kind: Kind::Event,
            depth: 1,
            acts: &["bye"],
            react: Some("bye_reply"),
            ..Meta::default()
        };
        let s = Say {
            delay: Some(0.0),
            meta,
            ..Say::default()
        };
        if self.say(i, "leaving", Channel::Global, now, s).is_none() {
            let text = self.bots[i].phrase("exit", &[]).unwrap_or_default();
            self.queue(Line::new(i, Channel::Global, text, now));
        }
        self.chat_tick(now);
    }
}
