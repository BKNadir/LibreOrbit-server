//! Order in the chat: the bots that moderate it (`bot/moderation.py`), and what the bots make of the administrator's words
//! (`bot/admin_warnings.py`).
//!
//! Somebody who breaks a rule is warned, then muted, then banned for some hours; only a moderator that is online does it.

use super::dialog::{Voice, best_drawn};
use super::intent::{Intent, has_link, insulting, intent, warning};
use crate::bot::Bot;
use crate::crowd::Crowd;
use crate::name_style::is_mentioned;
use crate::number;
use crate::personality::Emotion;
use crate::society::{Channel, Line};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};

/// Shown before a moderator's name; no clan may take it.
pub const TAG: &str = "CM";
/// The client's patch draws this role in its own color.
pub const ROLE: &str = "mod";
/// A second fault this long after a warning is punished.
const WARNING_SEC: f64 = 1800.0;
const SIGHT: f64 = 1600.0;
const COMMENT_SEC: f64 = 900.0;

#[derive(Default)]
struct Record {
    warned: Option<f64>,
    mutes: i64,
    until: f64,
    last: Vec<(f64, String)>,
}

#[derive(Default)]
pub(crate) struct Rules {
    records: HashMap<String, Record>,
    moderators: Vec<usize>,
    recalled: Option<f64>,
    /// Map -> the last word about an administrator there.
    seen: HashMap<i64, f64>,
}

/// What a muted player reads.
pub fn notice(lang: Option<&str>, left: f64) -> String {
    let n = ((left / 60.0).ceil() as i64).max(1);
    match lang.unwrap_or("en") {
        "tr" => format!("Susturuldun: {n} dk kaldı."),
        "de" => format!("Du bist stummgeschaltet: noch {n} Min."),
        "es" => format!("Estás silenciado: quedan {n} min."),
        "fr" => format!("Tu es muet : encore {n} min."),
        "pl" => format!("Jesteś wyciszony: zostało {n} min."),
        "pt" => format!("Você está silenciado: faltam {n} min."),
        "ru" => format!("Вы заглушены: осталось {n} мин."),
        _ => format!("You are muted: {n} min left."),
    }
}

impl Crowd {
    fn is_moderated(&self) -> bool {
        self.on("moderator") && self.may("chat")
    }

    /// The most patient, helpful and loyal ones: always the same.
    pub(crate) fn choose_moderators(&mut self) {
        self.talk.rules.moderators.clear();
        if !self.is_moderated() {
            return;
        }
        let worth = |b: &Bot| {
            let calm = b.trait_of("patience") + b.trait_of("helpfulness") + b.trait_of("loyalty");
            calm - b.trait_of("aggression") + 0.001 * (b.uid() % 97) as f64
        };
        let mut all: Vec<(f64, usize)> = self.bots.iter().map(|b| (-worth(b), b.slot)).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let count = match self.whole("mod_count") {
            0 => 1,
            n => n.max(0) as usize,
        };
        self.talk.rules.moderators = all.into_iter().take(count).map(|x| x.1).collect();
    }

    pub fn is_moderator(&self, i: usize) -> bool {
        self.talk.rules.moderators.contains(&i)
    }

    /// The seconds before somebody may write again.
    pub(crate) fn muted(&self, name: &str, now: f64) -> f64 {
        let record = self.talk.rules.records.get(&name.to_lowercase());
        record.map_or(0.0, |r| (r.until - now).max(0.0))
    }

    /// Everybody who may not write, by lowercase name, and until when.
    pub fn mutes(&self, now: f64) -> HashMap<String, f64> {
        if !self.is_moderated() {
            return HashMap::new();
        }
        let all = self.talk.rules.records.iter();
        let muted = all.filter(|(_, r)| r.until > now);
        muted.map(|(n, r)| (n.clone(), r.until)).collect()
    }

    /// The rule a message breaks.
    fn fault(&mut self, name: &str, text: &str, now: f64) -> Option<&'static str> {
        let records = &mut self.talk.rules.records;
        let r = records.entry(name.to_lowercase()).or_default();
        r.last.retain(|x| now - x.0 < 60.0);
        r.last.push((now, text.trim().to_lowercase()));
        let same = r.last.iter().filter(|x| x.1 == r.last[r.last.len() - 1].1);
        let fast = r.last.iter().filter(|x| now - x.0 < 10.0);
        let flood = same.count() >= 3 || fast.count() >= 5;
        let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
        let upper = letters.iter().filter(|c| c.is_uppercase()).count();
        if self.on("rule_ads") && has_link(text) {
            return Some("ads");
        }
        if self.on("rule_insult") && insulting(text) {
            return Some("insult");
        }
        if self.on("rule_flood") && flood {
            return Some("flood");
        }
        let shouts = letters.len() >= 8 && upper as f64 / letters.len() as f64 > 0.7;
        (self.on("rule_caps") && shouts).then_some("caps")
    }

    /// A line in a public channel: a moderator acts if it breaks a rule.
    pub(crate) fn moderate(&mut self, who: &Voice, text: &str, channel: Channel, now: f64) {
        let public = matches!(channel, Channel::Global | Channel::Company);
        let bot = self.find(&who.name);
        if !self.is_moderated() || !public || who.admin || bot.is_some_and(|b| self.is_moderator(b))
        {
            return;
        }
        let Some(rule) = self.fault(&who.name, text, now) else {
            return;
        };
        // In the order of the pack.
        let mut all = self.online_bots();
        all.retain(|i| self.is_moderator(*i));
        let keen = |b: &mut Bot| b.trait_of("patience") * b.r.random();
        let Some(i) = best_drawn(&all, |i| keen(&mut self.bots[i])) else {
            return;
        };
        let or = |n: i64, usual: i64| if n == 0 { usual } else { n };
        let most = or(self.whole("ban_threshold"), 3);
        let hours = or(self.whole("ban_hours"), 24);
        let minutes = or(self.whole("mute_min"), 10);
        let Some(r) = self.talk.rules.records.get_mut(&who.name.to_lowercase()) else {
            return;
        };
        if r.until > now {
            return;
        }
        let warned = r.warned.take().filter(|t| now - t <= WARNING_SEC);
        let b = &mut self.bots[i];
        let at = now + b.r.uniform(2.0, 8.0);
        let (state, field) = if warned.is_none() {
            r.warned = Some(now);
            (format!("mod_warning_{rule}"), None)
        } else {
            r.mutes += 1;
            if r.mutes >= most {
                r.until = now + (hours * 3600) as f64;
                r.mutes = 0;
                ("mod_ban".into(), Some(("hour", hours.to_string())))
            } else {
                r.until = now + (minutes * 60) as f64;
                ("mod_mute".into(), Some(("min", minutes.to_string())))
            }
        };
        let mut fields = vec![("name", who.name.as_str())];
        fields.extend(field.as_ref().map(|f| (f.0, f.1.as_str())));
        let line = b.phrase(&state, &fields);
        let judge = b.name().to_string();
        self.write(Line {
            priority: true,
            ..Line::new(i, channel, line.unwrap_or_default(), at)
        });
        // The muted bot bears the moderator a grudge.
        if let Some(b) = bot.filter(|_| state == "mod_mute") {
            self.bots[b].memory.event(&judge, "insult", now, 1.0);
        }
    }

    /// Now and then a moderator recalls the rules.
    pub(super) fn recall_rules(&mut self, now: f64) {
        let next = self.talk.rules.recalled;
        if !self.is_moderated() || now < next.unwrap_or(0.0) {
            return;
        }
        let first = next.is_none();
        let wait = 2700.0 + 2700.0 * (now as i64 % 100) as f64 / 100.0;
        self.talk.rules.recalled = Some(now + if first { 600.0 } else { wait });
        let mut all = self.online_bots();
        all.retain(|i| self.is_moderator(*i));
        if first || all.is_empty() {
            return;
        }
        let i = all[now as usize % all.len()];
        let line = self.bots[i].phrase("mod_rules", &[]);
        self.speak(i, Channel::Global, line, now);
    }

    // ------------------------------------------------------------ the administrator
    /// The administrator warned or greeted the bots -> did they answer?
    pub(super) fn heed_admin(
        &mut self,
        channel: Channel,
        all: &[usize],
        text: &str,
        who: &Voice,
        now: f64,
    ) -> bool {
        if !who.admin {
            return false;
        }
        let whisper = channel == Channel::Whisper;
        let mut named = all.to_vec();
        named.retain(|i| whisper || is_mentioned(self.bots[*i].name(), text));
        let about = warning(text);
        let name = who.name.as_str();
        let answer = |c: &mut Crowd, i: usize, state: &str| {
            let line = c.bots[i].phrase(state, &[("name", name)]);
            c.write(Line {
                to: whisper.then(|| name.to_string()),
                priority: true,
                ..Line::new(i, channel, line.unwrap_or_default(), now)
            });
        };
        if !about.is_empty() {
            let warned = if named.is_empty() { all } else { &named };
            for i in warned {
                self.bots[*i].warn(about.iter().copied(), name, now);
            }
            let mut sorry = named.clone();
            if sorry.is_empty() {
                sorry = all.to_vec();
                sorry.retain(|i| self.bots[*i].r.random() < 0.15);
            }
            for i in sorry.into_iter().take(2) {
                answer(self, i, "admin_apology");
            }
            return true;
        }
        if intent(text).0 != Some(Intent::Greeting) || whisper || !named.is_empty() {
            return false;
        }
        let mut polite = all.to_vec();
        polite.retain(|i| {
            let b = &mut self.bots[*i];
            b.r.random() < 0.5 + 0.4 * b.trait_of("sociability")
        });
        for i in polite.into_iter().take(3) {
            answer(self, i, "admin_greeting");
        }
        true
    }

    /// A bot beside an administrator says so to its company.
    pub(super) fn see_admin(&mut self, now: f64) {
        for (map, x, y) in self.society.admins() {
            let last = self.talk.rules.seen.get(&map).copied().unwrap_or(0.0);
            if now - last < COMMENT_SEC {
                continue;
            }
            let mut near = self.live_bots();
            near.retain(|i| {
                let b = &self.bots[*i];
                let near = |p: lo_world::Pos| (p.x - x).hypot(p.y - y) < SIGHT;
                b.map() == map && b.body.as_ref().is_some_and(|body| near(body.at))
            });
            let keen = |b: &mut Bot| b.trait_of("talkativeness") * b.r.random();
            let Some(i) = best_drawn(&near, |i| keen(&mut self.bots[i])) else {
                continue;
            };
            self.talk.rules.seen.insert(map, now);
            let place = self.map_name(map);
            let b = &mut self.bots[i];
            b.event_at("admin_saw", now, json!({"map": place}));
            let line = b.phrase("admin_saw", &[("map", &place)]);
            self.speak(i, Channel::Company, line, now);
        }
    }
}

impl Bot {
    /// Warned by the administrator about this: "chat", "pvp" or "box".
    pub(crate) fn is_warned(&self, about: &str, now: f64) -> bool {
        now < number(&self.k["warning"][about])
    }

    /// It holds longer each time.
    fn warn(&mut self, about: impl Iterator<Item = &'static str>, name: &str, now: f64) {
        if !self.k["warning"].is_object() {
            self.k["warning"] = json!({});
        }
        let w = &mut self.k["warning"];
        let again = now - number(&w["last"]) < 86400.0;
        let n = if again {
            number(&w["number"]) as i64 + 1
        } else {
            1
        };
        w["number"] = json!(n);
        w["last"] = json!(now);
        let times = f64::from(1 << (n - 1).clamp(0, 3));
        let mut minutes: BTreeMap<&str, f64> = BTreeMap::new();
        for a in about {
            match a {
                "chat" => drop(minutes.insert("chat", 30.0)),
                "pvp" => drop(minutes.insert("pvp", 240.0)),
                "box" => drop(minutes.insert("box", 1440.0)),
                _ => minutes.extend([("chat", 30.0), ("pvp", 60.0)]),
            }
        }
        for (a, m) in &minutes {
            let until = number(&w[*a]).max(now + m * 60.0 * times);
            w[*a] = json!(until);
        }
        let about: Vec<&str> = minutes.into_keys().collect();
        self.memory.event(name, "warned", now, 1.0);
        self.event_at("admin_warned", now, json!({"subject": about.join(",")}));
        self.mood.push(Emotion::Morale, -0.05);
    }
}
