//! The bots' mail (`society.mail_tasks`): a player's letter is read after some minutes; the bot decides about what it asks and writes back.

use crate::crowd::Crowd;
use crate::number;
use crate::talk::dialog::Voice;
use crate::talk::intent::{Intent, intent};
use crate::talk::requests::{Decision, Request};
use lo_game::mail::{CLAN, Letter, USER};
use serde_json::{Map, json};

/// A letter in a bot's box, and when the bot saw it.
pub(crate) struct Unread {
    letter: Letter,
    seen: Option<f64>,
}

impl Crowd {
    /// The letters that came for the bots.
    pub(super) fn hear_mail(&mut self) {
        for letter in self.society.letters() {
            // Another bot's letter, or the system's, is not answered.
            let personal = letter.kind == USER || letter.kind == CLAN;
            if !personal || letter.sender.is_empty() || self.find(&letter.sender).is_some() {
                continue;
            }
            for to in &letter.to {
                if let Some(i) = self.find(to) {
                    self.bots[i].social.mail.push(Unread {
                        letter: letter.clone(),
                        seen: None,
                    });
                }
            }
        }
    }

    /// At most one letter at a time.
    pub(super) fn read_mail(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        let reaction = number(&b.k["personality"]["reaction_sec"]);
        let mut due = None;
        for (n, m) in b.social.mail.iter_mut().enumerate() {
            let seen = *m.seen.get_or_insert(now);
            if now - seen >= reaction * 20.0 + b.r.uniform(30.0, 300.0) {
                due = Some(n);
                break;
            }
        }
        if let Some(n) = due {
            let letter = b.social.mail.remove(n).letter;
            self.answer_mail(i, &letter, now);
        }
    }

    fn answer_mail(&mut self, i: usize, letter: &Letter, now: f64) {
        let name = letter.sender.as_str();
        let who = Voice {
            uid: letter.sender_id,
            name: name.to_string(),
            company: self.society.person_named(name).map_or(0, |p| p.company),
            ..Voice::default()
        };
        let text = format!("{}\n{}", letter.subject, letter.body);
        let (kind, map) = intent(&text);
        let kind = kind.filter(|k| k.request());
        let decided = kind.and_then(|kind| {
            let q = Request {
                kind,
                who: &who,
                map: map.as_deref(),
                text: &text,
                mail: true,
            };
            self.decision(i, q, now)
        });
        if let Some(deed) = decided.as_ref().and_then(|d| d.deed.clone()) {
            self.carry_out(i, deed, now);
        }
        let b = &mut self.bots[i];
        b.memory.event(name, "chat", now, 1.0);
        b.event_at("mail_received", now, json!({"name": name}));
        self.write_back(i, letter, kind.zip(decided));
    }

    /// The sentences of the chat are too short for a mail.
    fn mail_text(&mut self, i: usize, kind: Intent, d: &Decision) -> Option<String> {
        let b = &mut self.bots[i];
        if kind == Intent::Group {
            let yes = d.accepts();
            return b.phrase(
                if yes {
                    "mail_group_yes"
                } else {
                    "mail_group_no"
                },
                &[],
            );
        }
        let (act, fields) = d.says.as_ref()?;
        let fields: Vec<(&str, &str)> = fields.iter().map(|f| (f.0, f.1.as_str())).collect();
        let text = b.phrase(act, &fields).filter(|t| !t.is_empty())?;
        if text.split_whitespace().count() >= 4 {
            return Some(text);
        }
        let more = b.phrase("mail_reply", &[]).unwrap_or_default();
        Some(format!("{text}, {more}"))
    }

    fn write_back(&mut self, i: usize, letter: &Letter, d: Option<(Intent, Decision)>) {
        let text = d.as_ref().and_then(|(k, d)| self.mail_text(i, *k, d));
        let b = &mut self.bots[i];
        let text = text.filter(|t| !t.is_empty());
        let text = text.or_else(|| b.phrase("mail_reply", &[]));
        let Some(mut body) = text.filter(|t| !t.is_empty()) else {
            return;
        };
        // After a decision it does not stay silent.
        if d.is_none() && b.r.random() >= 0.85 || !b.may("chat") {
            return;
        }
        if body.chars().count() < 5 {
            body.push_str(" :)");
        }
        let subject: String = letter.subject.chars().take(46).collect();
        let body: String = body.trim().chars().take(1500).collect();
        if body.chars().count() < 5 {
            return;
        }
        let answer = Letter {
            kind: USER,
            subject: format!("Re: {subject}").trim().to_string(),
            body,
            sender: b.name().to_string(),
            sender_id: b.uid(),
            extra: Map::new(),
            to: vec![letter.sender.clone()],
        };
        self.society.mail(answer);
    }
}
