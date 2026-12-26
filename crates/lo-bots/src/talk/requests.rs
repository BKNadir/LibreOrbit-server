//! What the players ask of a bot (`bot/interaction.py`): a group, a clan, a duel, "come here". The bot decides by its character, does it, and says so.

use super::dialog::{Voice, map_label};
use super::intent::Intent;
use super::text::loose;
use crate::catalog::roamed;
use crate::crowd::Crowd;
use crate::goals::Goal;
use crate::personality::Emotion;
use crate::society::clans::{clan_company, whole};
use crate::society::groups::GROUP_MAX;
use crate::society::{Ask, Channel, Person};
use lo_game::contacts::{self, ACCEPT, CREATE};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::LazyLock;

/// The lowest level for a gate, and for a hard one.
const GATE_LEVEL: (i64, i64) = (8, 12);
/// 4-4: everybody can meet there.
const DUEL_MAP: i64 = 16;
const GROUP_SEC: f64 = 300.0;
const CLAN_SEC: f64 = 3600.0;

static HARD_GATE: LazyLock<Regex> = LazyLock::new(|| {
    loose(r"\b(hades|low|legends? of war|qz|quarantine|kronos|kuiper|lambda|kappa|zeta)\b")
});
static WHERE: LazyLock<Regex> =
    LazyLock::new(|| loose(r"\b(where (are|r) (you|u)|where u at|wya|nerdesin|neredesin)\b"));
static MY_CLAN: LazyLock<Regex> = LazyLock::new(|| {
    loose(
        r"\b(join (my|our|us)|my clan|our clan|klan[ıi]ma|klan[ıi]m[ıi]za|bizim klan|benim klan)\b",
    )
});
static YES: LazyLock<Regex> = LazyLock::new(|| {
    loose(
        r"^\s*(y|ya|yes|yep|yup|yeah|sure|ok|okay|k|kk|why not|lets go|let'?s go|inv|inv me|go|evet|olur|tamam|tmm|tabi|tabii|hadi|gel)\b",
    )
});
static NO: LazyLock<Regex> =
    LazyLock::new(|| loose(r"^\s*(no|nah|nope|not now|later|hay[ıi]r|yok|olmaz|sonra)\b"));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Promise {
    Group,
    Clan,
}

/// What a bot promised to players, and what it offered them: until when.
#[derive(Default)]
pub(crate) struct Word {
    promises: HashMap<(Promise, String), f64>,
    offers: HashMap<String, f64>,
}

impl Word {
    pub(crate) fn promise(&mut self, what: Promise, name: &str, until: f64) {
        self.promises.insert((what, name.to_lowercase()), until);
    }

    pub(crate) fn holds(&self, what: Promise, name: &str, now: f64) -> bool {
        let until = self.promises.get(&(what, name.to_lowercase()));
        until.is_some_and(|t| now <= *t)
    }

    /// "Shall we group?"
    pub(crate) fn offer_group(&mut self, name: &str, now: f64) {
        self.offers.insert(name.to_lowercase(), now + 600.0);
        self.promise(Promise::Group, name, now + 600.0);
    }

    /// The player says yes to its offer; a no ends it.
    pub(crate) fn taken_up(&mut self, name: &str, text: &str, now: f64) -> bool {
        let name = name.to_lowercase();
        if self.offers.get(&name).is_none_or(|t| now > *t) {
            return false;
        }
        let text = super::text::dotless(text);
        let no = NO.is_match(&text);
        let yes = !no && YES.is_match(&text);
        if no || yes {
            self.offers.remove(&name);
        }
        yes
    }
}

/// What the bot does once it has said yes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Deed {
    Invite(String),
    Duel { name: String, map: i64 },
    Hunt(i64),
    Befriend(String),
    AcceptFriend(String),
    Apply(i64),
}

/// The bot's decision and the sentence for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Decision {
    pub accept: Option<bool>,
    pub says: Option<(&'static str, Vec<(&'static str, String)>)>,
    pub deed: Option<Deed>,
    /// It answers with a whisper.
    pub whispers: bool,
}

impl Decision {
    fn new(accept: Option<bool>, says: &'static str) -> Decision {
        Decision {
            accept,
            says: Some((says, Vec::new())),
            ..Decision::default()
        }
    }

    fn no(says: &'static str) -> Decision {
        Decision::new(Some(false), says)
    }

    fn yes(says: &'static str) -> Decision {
        Decision::new(Some(true), says)
    }

    fn silent(accept: Option<bool>) -> Decision {
        Decision {
            accept,
            ..Decision::default()
        }
    }

    fn with(mut self, key: &'static str, value: impl Into<String>) -> Decision {
        if let Some((_, fields)) = &mut self.says {
            fields.push((key, value.into()));
        }
        self
    }

    fn then(mut self, deed: Deed) -> Decision {
        self.deed = Some(deed);
        self
    }

    pub(crate) fn accepts(&self) -> bool {
        self.accept == Some(true)
    }
}

/// A request to a bot, as it was written.
#[derive(Clone, Copy)]
pub(crate) struct Request<'a> {
    pub kind: Intent,
    pub who: &'a Voice,
    pub map: Option<&'a str>,
    pub text: &'a str,
    /// By mail: the answer comes minutes later.
    pub mail: bool,
}

impl Crowd {
    /// A map by its name, if the bots know it.
    pub(crate) fn map_named(&self, name: &str) -> Option<i64> {
        let map = self.pack.catalog.links.named(name)?;
        roamed(map).then_some(map)
    }

    pub(crate) fn is_known_map(&self, map: i64) -> bool {
        roamed(map)
    }

    pub(crate) fn map_name(&self, map: i64) -> String {
        self.pack.catalog.links.name(map)
    }

    /// Nothing when it stays silent.
    pub(crate) fn decision(&mut self, i: usize, q: Request, now: f64) -> Option<Decision> {
        match q.kind {
            Intent::Group | Intent::Quest => Some(self.on_group(i, q, now)),
            Intent::Duel => self.on_duel(i, q, now),
            Intent::Gate => Some(self.on_gate(i, q, now)),
            Intent::Private => self.on_private(i, q, now),
            Intent::Follow => Some(self.on_follow(i, q, now)),
            Intent::Friend => Some(self.on_friend(i, q, now)),
            Intent::Clan => Some(self.on_clan(i, q, now)),
            _ => None,
        }
    }

    /// Of another company, as far as it is known.
    fn foreign(&self, i: usize, who: &Voice) -> bool {
        who.company != 0 && who.company != self.bots[i].company()
    }

    fn felt(&self, i: usize, name: &str, now: f64) -> f64 {
        self.bots[i].memory.relation(name, now)
    }

    fn on_group(&mut self, i: usize, q: Request, now: f64) -> Decision {
        if !self.may("group") {
            return Decision::no("reply_no");
        }
        let name = q.who.name.as_str();
        let person = self.person_named(name);
        let uid = person.as_ref().map_or(q.who.uid, |p| p.uid);
        let me = self.bots[i].uid();
        let mine = self.society.squad(me);
        let theirs = self.society.squad(uid).filter(|_| uid != 0);
        if let Some(g) = &mine {
            if g.members.contains(&uid) {
                return Decision::silent(None);
            }
            let leads = g.leader == me && g.members.len() < GROUP_MAX;
            if !leads || theirs.is_some() {
                return Decision::no("already_in_group");
            }
        }
        if !self.joins(i, name, uid, now) {
            return Decision::no("reply_no");
        }
        let online = person.is_some_and(|p| p.online);
        let word = &mut self.bots[i].social.word;
        if q.mail {
            word.promise(Promise::Group, name, now + 6.0 * 3600.0);
        } else if theirs.is_some() || !online {
            // The invitation is theirs.
            word.promise(Promise::Group, name, now + GROUP_SEC);
        } else {
            return Decision::yes("invite_sent").then(Deed::Invite(name.to_string()));
        }
        Decision::yes("inv_me")
    }

    /// "Need fillers for Hades": it waits for the invitation.
    fn on_gate(&mut self, i: usize, q: Request, now: f64) -> Decision {
        if !(self.may("gate_filler") && self.may("group")) {
            return Decision::no("reply_no");
        }
        let hard = HARD_GATE.is_match(&super::text::dotless(q.text));
        let (easy, high) = GATE_LEVEL;
        if self.bots[i].level() < if hard { high } else { easy } {
            return Decision::no("cant_come");
        }
        let busy = [Goal::Gate, Goal::Mode, Goal::Duel, Goal::Match];
        if self.bots[i].goal.is_some_and(|g| busy.contains(&g)) {
            return Decision::no("reply_no");
        }
        let felt = self.felt(i, &q.who.name, now);
        let foreign = self.foreign(i, q.who);
        let b = &mut self.bots[i];
        let mut p =
            0.3 + 0.35 * b.trait_of("sociability") + 0.35 * b.trait_of("ambition") + 0.6 * felt
                - 0.3 * b.mood.get(Emotion::Fatigue);
        if foreign {
            p -= 0.6;
        }
        if b.r.random() >= p {
            return Decision::no("reply_no");
        }
        let word = &mut b.social.word;
        word.promise(Promise::Group, &q.who.name, now + 1200.0);
        Decision::yes("inv_me")
    }

    fn on_private(&mut self, i: usize, q: Request, now: f64) -> Option<Decision> {
        if !self.may("chat") {
            return None;
        }
        let felt = self.felt(i, &q.who.name, now);
        let foreign = self.foreign(i, q.who);
        let b = &mut self.bots[i];
        let p =
            0.3 + 0.5 * b.trait_of("sociability") + 0.3 * b.trait_of("helpfulness") + 0.6 * felt
                - if foreign { 0.3 } else { 0.0 };
        (b.r.random() < p).then(|| Decision {
            whispers: true,
            ..Decision::yes("pm_reply")
        })
    }

    /// Where it can go among these.
    fn meeting(&self, i: usize, places: &[Option<i64>]) -> Option<i64> {
        let mut known = places.iter().flatten().copied();
        known.find(|m| self.is_known_map(*m) && self.reaches(i, *m))
    }

    fn on_duel(&mut self, i: usize, q: Request, now: f64) -> Option<Decision> {
        if q.who.company == self.bots[i].company() {
            return Some(Decision::no("duel_same"));
        }
        if !(self.may("pvp") && self.may("attack_player")) {
            return Some(Decision::no("duel_refuse"));
        }
        let name = q.who.name.as_str();
        let player = self.person_named(name).filter(|p| p.online)?;
        let felt = self.felt(i, name, now);
        let b = &mut self.bots[i];
        let gap = (player.level - b.level()) as f64;
        let mut p = 0.05
            + 0.5 * b.trait_of("aggression")
            + 0.25 * b.trait_of("rivalry")
            + 0.3 * b.mood.get(Emotion::Anger)
            - 0.5 * felt
            - 0.07 * gap.max(0.0)
            + 0.03 * (-gap).max(0.0);
        let busy = [
            Goal::Quest,
            Goal::Mode,
            Goal::Gate,
            Goal::Group,
            Goal::Match,
        ];
        if b.goal.is_some_and(|g| busy.contains(&g)) {
            p -= 0.25;
        }
        if b.r.random() >= p {
            return Some(Decision::no("duel_refuse"));
        }
        let asked = q.map.and_then(|m| self.map_named(m));
        let Some(map) = self.meeting(i, &[asked, Some(player.map), Some(DUEL_MAP)]) else {
            return Some(Decision::no("cant_come"));
        };
        let deed = Deed::Duel {
            name: name.to_string(),
            map,
        };
        let says = Decision::yes("duel_accept").with("map", self.map_name(map));
        Some(says.then(deed))
    }

    fn on_follow(&mut self, i: usize, q: Request, now: f64) -> Decision {
        let here = self.bots[i].map();
        let place = self.map_name(here);
        if WHERE.is_match(&super::text::dotless(q.text)) {
            // Nobody names a gate's map.
            return match map_label(&place) {
                Some(map) => Decision::new(None, "used_in").with("map", map),
                None => Decision::new(None, "used_in_gate"),
            };
        }
        let name = q.who.name.as_str();
        let person = self.person_named(name);
        let map = match q.map {
            Some(m) => self.map_named(m),
            None => person.as_ref().map(|p| p.map),
        };
        let Some(map) = map.filter(|m| self.is_known_map(*m)) else {
            return Decision::silent(None);
        };
        if map == here {
            return Decision::yes("used_in").with("map", place);
        }
        if !self.reaches(i, map) {
            return Decision::no("cant_come");
        }
        let felt = self.felt(i, name, now);
        let foreign = self.foreign(i, q.who);
        let squad = self.society.group(self.bots[i].uid());
        let mate = person.is_some_and(|p| squad.is_some_and(|g| g.contains(&p.uid)));
        let b = &mut self.bots[i];
        let mut p =
            0.2 + 0.5 * b.trait_of("helpfulness") + 0.6 * felt - 0.3 * b.mood.get(Emotion::Fatigue);
        if foreign {
            p -= 0.6;
        }
        let busy = [Goal::Quest, Goal::Mode, Goal::Gate];
        if b.goal.is_some_and(|g| busy.contains(&g)) {
            p -= 0.2;
        }
        if mate {
            p += 0.4;
        }
        if b.r.random() >= p {
            return Decision::no("reply_no");
        }
        let says = Decision::yes("coming").with("map", self.map_name(map));
        says.then(Deed::Hunt(map))
    }

    fn on_friend(&mut self, i: usize, q: Request, now: f64) -> Decision {
        if !self.may("friend") {
            return Decision::no("reply_no");
        }
        let name = q.who.name.as_str();
        if contacts::holds(&self.bots[i].k["contacts"], "friend", name) {
            return Decision::silent(None);
        }
        let felt = self.felt(i, name, now);
        let foreign = self.foreign(i, q.who);
        let b = &mut self.bots[i];
        let mut p = 0.25 + 0.5 * b.trait_of("sociability") + 0.7 * felt;
        if foreign {
            p -= 0.3;
        }
        if b.r.random() >= p {
            return Decision::no("reply_no");
        }
        let name = name.to_string();
        Decision::yes("friend_done").then(if contacts::holds(&b.k["contacts"], "incoming", &name) {
            Deed::AcceptFriend(name)
        } else {
            Deed::Befriend(name)
        })
    }

    /// The clan of a pilot, as its record is now.
    pub(crate) fn clan_with(&mut self, name: &str) -> Option<Value> {
        let key = name.to_lowercase();
        let mut found = None;
        self.at_clans(self.now, |_, o| {
            found = o.book.clan_with(&key).cloned();
        });
        found
    }

    fn on_clan(&mut self, i: usize, q: Request, now: f64) -> Decision {
        let name = q.who.name.as_str();
        let own = self.bots[i].name().to_string();
        let mine = self.clan_with(&own);
        let person = self.person_named(name);
        let theirs = person.as_ref().and_then(|_| self.clan_with(name));
        let text = |k: &Value, what: &str| k[what].as_str().unwrap_or_default().to_string();
        let invited = MY_CLAN.is_match(&super::text::dotless(q.text));
        if let (Some(k), Some(player)) = (theirs.filter(|_| invited), person) {
            return self.on_their_clan(i, &k, mine.as_ref(), &player, now);
        }
        let Some(k) = mine else {
            return Decision::new(None, "no_clan");
        };
        let tag = text(&k, "tag");
        let leader = text(&k, "leader");
        if leader == own.to_lowercase() {
            let word = &mut self.bots[i].social.word;
            word.promise(Promise::Clan, name, now + CLAN_SEC);
            return Decision::yes("clan_apply").with("tag", tag);
        }
        let shown = k["members"][&leader]["name"].as_str().unwrap_or(&leader);
        let says = Decision::new(None, "clan_member").with("tag", tag);
        says.with("leader", shown)
    }

    /// "Join my clan": does it apply?
    fn on_their_clan(
        &mut self,
        i: usize,
        k: &Value,
        mine: Option<&Value>,
        player: &Person,
        now: f64,
    ) -> Decision {
        if let Some(own) = mine {
            let of = |what: &str| own[what].as_str().unwrap_or_default();
            let says = Decision::no("clan_member").with("tag", of("tag"));
            return says.with("leader", of("leader"));
        }
        let open = [0, self.bots[i].company()].contains(&clan_company(k));
        if !self.may("clan") || !open {
            return Decision::no("reply_no");
        }
        let felt = self.felt(i, &player.name, now);
        let b = &mut self.bots[i];
        let above = (b.level() - player.level - 4).max(0) as f64;
        let p = 0.15 + 0.4 * b.trait_of("sociability") + 0.7 * felt - 0.03 * above;
        if b.r.random() >= p {
            return Decision::no("reply_no");
        }
        Decision::yes("applied_to_clan").then(Deed::Apply(whole(&k["id"])))
    }

    // ------------------------------------------------------------ doing it
    pub(crate) fn carry_out(&mut self, i: usize, deed: Deed, now: f64) {
        match deed {
            Deed::Invite(name) => self.invite_named(i, &name, now),
            Deed::Duel { name, map } => {
                if !self.may("pvp") || !self.reaches(i, map) {
                    return;
                }
                let b = &mut self.bots[i];
                b.force("duel", 1.5, 900.0, json!({"map": map, "name": name}), now);
                b.memory.event(&name, "challenge", now, 1.0);
            }
            Deed::Hunt(map) => {
                let b = &mut self.bots[i];
                if b.catalog().can_enter(map, b.company(), b.level()) {
                    b.force("grinding", 0.8, 600.0, json!({"map": map}), now);
                }
            }
            Deed::Befriend(name) | Deed::AcceptFriend(name) if !self.may("friend") => drop(name),
            Deed::Befriend(name) => {
                self.contact(i, CREATE, &name);
                self.bots[i].memory.event(&name, "friend", now, 1.0);
            }
            Deed::AcceptFriend(name) => {
                self.contact(i, ACCEPT, &name);
                self.bots[i].memory.event(&name, "friend", now, 1.0);
            }
            Deed::Apply(clan) if self.may("clan") => {
                let text = format!("lvl {}", self.bots[i].level());
                let asked = json!({"clanId": clan, "message": text});
                self.at_clans(now, |c, o| {
                    c.clan_does(i, o, "ApplyClanRequest", &asked);
                });
            }
            Deed::Apply(_) => {}
        }
    }

    /// The invitation that cannot be sent stays a promise.
    fn invite_named(&mut self, i: usize, name: &str, now: f64) {
        if !self.may("group") {
            return;
        }
        let sent = match self.person_named(name).filter(|p| p.online) {
            Some(p) => self.ask_group(i, Ask::Invite(p.uid), now),
            None => false,
        };
        if !sent {
            let word = &mut self.bots[i].social.word;
            word.promise(Promise::Group, name, now + GROUP_SEC);
        }
    }

    /// The bot decides, says it, and does it once it is written.
    pub(crate) fn answer_request(
        &mut self,
        i: usize,
        q: Request,
        decided: Option<Decision>,
        channel: Channel,
        now: f64,
    ) {
        let Some(d) = decided.or_else(|| self.decision(i, q, now)) else {
            return;
        };
        let b = &mut self.bots[i];
        let text = d.says.as_ref().and_then(|(act, fields)| {
            let fields: Vec<(&str, &str)> = fields.iter().map(|f| (f.0, f.1.as_str())).collect();
            b.phrase(act, &fields)
        });
        let wait = b.typing_sec(text.as_deref().unwrap_or("ok")) + b.r.uniform(1.0, 3.0);
        if let Some(deed) = d.deed {
            self.talk.deeds.push((self.now + wait, i, deed));
        }
        let channel = if d.whispers {
            Channel::Whisper
        } else {
            channel
        };
        self.reply(i, channel, text, &q.who.name, now);
    }
}
