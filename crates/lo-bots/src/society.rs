//! The bots among the pilots of the server (`bot/society.py`): who they meet, their groups and what a group's leader says.
//!
//! Not ported yet: mail.

mod auction;
mod clan_management;
mod clan_stations;
pub mod clans;
mod friends;
mod groups;
pub mod orders;

pub use orders::{Order, Task};

use crate::bot::Bot;
use crate::crowd::Crowd;
use crate::goals::Goal;
use crate::number;
use crate::playstyle::Activity;
use lo_save::truthy;
use serde_json::{Value, json};

/// The invitations are looked at that often.
const LOOK_SEC: f64 = 5.0;

/// A group: its leader and its members in the order they came.
#[derive(Clone, Debug, PartialEq)]
pub struct Squad {
    pub id: i64,
    pub leader: i64,
    pub members: Vec<i64>,
}

/// What a bot asks of the groups; the numbers are pilots' uids.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    Invite(i64),
    Accept(i64),
    Reject(i64),
    Leave,
    Kick(i64),
}

impl Ask {
    /// The client's request.
    pub fn request(self) -> (&'static str, Value) {
        match self {
            Ask::Invite(o) => ("GroupInvitationRequest", json!({"candidateId": o})),
            Ask::Accept(by) => ("InvitationAcceptRequest", json!({"inviterId": by})),
            Ask::Reject(by) => ("InvitationRejectRequest", json!({"inviterId": by})),
            Ask::Leave => ("LeaveGroupRequest", json!({})),
            Ask::Kick(o) => ("KickMemberRequest", json!({"memberId": o})),
        }
    }
}

impl News {
    /// What a message to a bot's client means to it.
    pub fn of(uid: i64, name: &str, f: &Value) -> Option<News> {
        match name {
            "InvitationInitializationCommand" if f["candidateId"] == uid => Some(News::Invited {
                by: f["inviterId"].as_i64()?,
                name: f["inviterName"].as_str()?.to_string(),
            }),
            "GroupInitializationCommand" | "GroupMemberInitializationCommand" => Some(News::Joined),
            _ => None,
        }
    }
}

/// What the groups tell a bot.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Invited {
        by: i64,
        name: String,
    },
    /// Somebody accepted its invitation, or joined its group.
    Joined,
}

/// A pilot of the server as the bots know them.
#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub uid: i64,
    pub name: String,
    pub level: i64,
    pub company: i64,
    pub clan: i64,
    pub map: i64,
    pub online: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Group,
    Clan,
}

/// Something a bot writes when the time comes.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub bot: usize,
    pub channel: Channel,
    pub text: String,
    pub at: f64,
}

/// A bot's social life while it runs.
#[derive(Default)]
pub struct Social {
    pub(crate) next: f64,
    pub(crate) pending: Vec<(News, f64)>,
    /// No new group before then.
    pub(crate) no_party_until: f64,
    pub(crate) ship_at: f64,
    pub(crate) roles_at: f64,
    pub(crate) order_at: f64,
    /// The members told to stay close.
    pub(crate) warned: std::collections::HashSet<i64>,
    /// A rest from its group's order.
    pub(crate) break_until: f64,
    pub(crate) break_told: bool,
    pub(crate) clan_tag: String,
    /// Paid with its applications to clans, by the clan's id.
    pub(crate) fees: Value,
    pub(crate) left_clan_at: f64,
}

impl Bot {
    pub fn person(&self) -> Person {
        Person {
            uid: self.uid(),
            name: self.name().to_string(),
            level: self.level(),
            company: self.company(),
            clan: self.int("clan"),
            map: self.map(),
            online: self.online,
        }
    }
}

impl Crowd {
    /// Once a second: each online bot at its own moments.
    pub(crate) fn social_tick(&mut self, now: f64) {
        self.hear_news(now);
        self.hear_contacts();
        self.hear_clans(now);
        let full = now - self.social_at >= LOOK_SEC;
        if full {
            self.social_at = now;
            self.sweep(now);
        }
        for i in 0..self.bots.len() {
            let b = &self.bots[i];
            if !b.online || b.dead_until > now {
                continue;
            }
            if full && !b.social.pending.is_empty() {
                self.invitations(i, now);
            }
            let b = &mut self.bots[i];
            if now < b.social.next {
                continue;
            }
            b.social.next = now + b.r.uniform(20.0, 70.0) * (1.5 - b.trait_of("sociability"));
            self.meet(i, now);
            if self.may("friend") {
                self.friendship(i, now);
            }
            if self.may("group") {
                self.party(i, now);
            }
            if self.may("clan") {
                self.clan_round(i, now);
            }
            if self.may("auction") {
                self.bid(i, now);
            }
        }
    }

    /// Two hunters of a map get to know each other.
    fn meet(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        let open = 0.3 * (0.3 + b.trait_of("sociability"));
        let hunts = matches!(b.goal, Some(Goal::Grinding | Goal::Quest));
        if b.r.random() > open * b.style.likes(Activity::Social).min(1.3) || !hunts {
            return;
        }
        let b = &self.bots[i];
        let mut near: Vec<usize> = self.pilots_on(b.map()).to_vec();
        near.retain(|o| {
            let o = &self.bots[*o];
            let side = o.company() == b.company() || b.same_clan(o);
            o.slot != i && side && o.online && o.dead_until <= now
        });
        if near.is_empty() {
            return;
        }
        let mates = near.iter().copied();
        let mates: Vec<usize> = mates.filter(|o| b.same_clan(&self.bots[*o])).collect();
        if !mates.is_empty() && self.bots[i].r.random() < 0.7 {
            near = mates;
        }
        let me = &self.bots[i].memory;
        let known = |o: &usize| me.relation(self.bots[*o].name(), now) > 0.0;
        let known: Vec<usize> = near.iter().copied().filter(known).collect();
        let r = &mut self.bots[i].r;
        let o = if !known.is_empty() && r.random() < 0.6 {
            *r.choice(&known)
        } else {
            *r.choice(&near)
        };
        let (mine, theirs) = (
            self.bots[i].name().to_string(),
            self.bots[o].name().to_string(),
        );
        let met = "hunted_together";
        self.bots[i].memory.event(&theirs, met, now, 1.0);
        self.bots[o].memory.event(&mine, met, now, 1.0);
    }

    /// The bot writes, after the time a pilot needs to type it.
    pub(crate) fn speak(&mut self, i: usize, channel: Channel, text: Option<String>, now: f64) {
        let Some(text) = text.filter(|t| !t.is_empty() && self.may("chat")) else {
            return;
        };
        let at = now + self.bots[i].typing_sec(&text);
        self.lines.push(Line {
            bot: i,
            channel,
            text,
            at,
        });
    }

    /// What is written now: the bot, its chat room and the text.
    pub fn due_lines(&mut self, now: f64) -> Vec<(usize, String, String)> {
        let lines = std::mem::take(&mut self.lines);
        let (due, later): (Vec<Line>, Vec<Line>) = lines.into_iter().partition(|l| l.at <= now);
        self.lines = later;
        let mut out = Vec::new();
        for l in due {
            if !self.bots[l.bot].online {
                continue;
            }
            let b = &self.bots[l.bot];
            let (name, room) = match l.channel {
                Channel::Group => {
                    let squad = self.society.squad(b.uid());
                    let room = squad.map(|s| format!("/room/group/group_{}/", s.id));
                    ("group", room)
                }
                Channel::Clan => {
                    let clan = b.has_clan().then_some(b.int("clan"));
                    ("clan", clan.map(|c| format!("/room/clan/{c}/")))
                }
            };
            let said = json!({"channel": name, "text": l.text, "recipient": null});
            self.bots[l.bot].event_at("said", now, said);
            if let Some(room) = room {
                out.push((l.bot, room, l.text));
            }
        }
        out
    }

    fn is_mate(&self, i: usize, p: &Person) -> bool {
        truthy(&self.bots[i].k["clan"]) && p.clan as f64 == number(&self.bots[i].k["clan"])
    }
}
