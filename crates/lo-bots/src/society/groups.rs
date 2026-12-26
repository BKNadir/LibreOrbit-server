//! The bots' groups (`society.party`, `builds.assign`): invitations, what a bot leader says, and the ship of each one's role.

use super::{Ask, Channel, News, Squad};
use crate::best_by;
use crate::builds::role_rank;
use crate::crowd::Crowd;
use crate::goals::Goal;
use crate::number;
use crate::personality::Emotion;
use crate::playstyle::Activity;
use crate::talk::requests::Promise;
use lo_game::group::{Wingman, is_bot};
use serde_json::json;

/// How long bots alone hunt together before one leaves.
const PARTY_MIN: (f64, f64) = (20.0 * 60.0, 100.0 * 60.0);
/// The leader's instructions.
const ORDER_SEC: (f64, f64) = (600.0, 1500.0);
/// A member destroyed that often in that time is told to stay close, then sent away.
const RECKLESS_SEC: f64 = 1200.0;
const RECKLESS: usize = 3;
const KICK: usize = 5;
const GROUP_SIZE: usize = 6;
pub(crate) const GROUP_MAX: usize = 8;

type Slots = &'static [(&'static str, usize)];

/// The roles of a team, with the members it needs before each is filled.
const RAMPART: Slots = &[
    ("tank", 1),
    ("healer", 2),
    ("engineer", 3),
    ("tank", 4),
    ("marker", 4),
    ("boss", 1),
    ("boss", 1),
    ("boss", 1),
];
const SWEEP: Slots = &[
    ("tank", 1),
    ("engineer", 2),
    ("aoe", 1),
    ("aoe", 1),
    ("marker", 4),
    ("aoe", 1),
];
const ASSAULT: Slots = &[
    ("tank", 1),
    ("healer", 2),
    ("shieldbreak", 2),
    ("control", 3),
    ("marker", 4),
    ("bulwark", 1),
];

impl Crowd {
    /// Asks the groups, and hears at once what they answer to the other bots.
    pub(crate) fn ask_group(&mut self, i: usize, ask: Ask, now: f64) -> bool {
        let me = self.bots[i].uid();
        let mut about = vec![me];
        if let Ask::Invite(o) | Ask::Accept(o) | Ask::Reject(o) | Ask::Kick(o) = ask {
            about.push(o);
        }
        for uid in about.clone() {
            about.extend(self.society.group(uid).into_iter().flatten());
        }
        about.sort_unstable();
        about.dedup();
        let bots = about.iter().filter_map(|u| self.uids.get(u).copied());
        let wings: Vec<Wingman> = bots
            .collect::<Vec<_>>()
            .into_iter()
            .map(|i| self.bots[i].wingman())
            .collect();
        let accepted = self.society.ask(me, ask, &wings);
        self.hear_news(now);
        accepted
    }

    /// A group of bots that agreed on it: the leader invites, the others accept at once.
    pub(crate) fn form_group(&mut self, leader: usize, members: &[usize]) {
        let now = self.now;
        let id = |s: &Self, i: usize| s.society.squad(s.bots[i].uid()).map(|q| q.id);
        let others = members.iter().copied().filter(|i| *i != leader);
        for i in others.clone() {
            if id(self, i).is_some() && id(self, i) != id(self, leader) {
                self.ask_group(i, Ask::Leave, now);
            }
        }
        for i in others {
            if id(self, i).is_some() {
                continue;
            }
            let squad = self.society.squad(self.bots[leader].uid());
            if squad.is_some_and(|s| s.members.len() >= GROUP_MAX) {
                break;
            }
            self.ask_group(leader, Ask::Invite(self.bots[i].uid()), now);
            self.ask_group(i, Ask::Accept(self.bots[leader].uid()), now);
        }
    }

    /// The invitations that came, and the groups that were formed.
    pub fn hear_news(&mut self, now: f64) {
        for (uid, news) in self.society.news() {
            if let Some(i) = self.uids.get(&uid) {
                // a group that is formed does not wait
                let at = if news == News::Joined { 0.0 } else { now };
                self.bots[*i].social.pending.push((news, at));
            }
        }
    }

    pub(super) fn invitations(&mut self, i: usize, now: f64) {
        let mut waiting = Vec::new();
        for (news, t) in std::mem::take(&mut self.bots[i].social.pending) {
            let b = &mut self.bots[i];
            let reaction = number(&b.k["personality"]["reaction_sec"]);
            if now - t < reaction * b.r.uniform(3.0, 9.0) {
                waiting.push((news, t));
                continue;
            }
            let News::Invited { by, name } = news else {
                self.grouped(i, now);
                continue;
            };
            if !self.may("group") {
                continue;
            }
            if self.joins(i, &name, by, now) {
                self.ask_group(i, Ask::Accept(by), now);
                let b = &mut self.bots[i];
                b.memory.event(&name, "group", now, 1.0);
                b.event_at("joined_group", now, json!({"name": name}));
                b.force("group", 0.8, 1800.0, json!({}), now);
            } else {
                self.ask_group(i, Ask::Reject(by), now);
                self.bots[i].event_at("group_declined", now, json!({"name": name}));
            }
        }
        self.bots[i].social.pending = waiting;
    }

    /// Its own invitation was accepted: it goes to the one it follows.
    fn grouped(&mut self, i: usize, now: f64) {
        let Some(leader) = self.leader(i) else { return };
        let b = &mut self.bots[i];
        if b.goal == Some(Goal::Group) {
            return;
        }
        b.memory.event(&leader.name, "group", now, 1.0);
        b.event_at("joined_group", now, json!({"name": leader.name}));
        b.force("group", 0.8, 1800.0, json!({}), now);
    }

    /// Does it accept the invitation?
    pub(crate) fn joins(&mut self, i: usize, name: &str, by: i64, now: f64) -> bool {
        let who = self.person(by);
        let mate = who.as_ref().is_some_and(|p| self.is_mate(i, p));
        let b = &mut self.bots[i];
        if b.social.word.holds(Promise::Group, name, now) {
            return true;
        }
        // A clan mate came when it called for help.
        if mate && now - b.social.called_at < 600.0 {
            return b.r.random() < 0.9;
        }
        let level = who.as_ref().map_or(b.level(), |p| p.level);
        let gap = ((level - b.level()).abs() - 3).max(0) as f64;
        let mut p = 0.25 + 0.5 * b.trait_of("sociability") + 0.6 * b.memory.relation(name, now)
            - 0.04 * gap
            - 0.3 * b.mood.get(Emotion::Fatigue);
        p *= b.style.likes(Activity::Social).powf(0.7).min(1.4);
        if b.goal == Some(Goal::Quest) {
            p -= 0.15;
        }
        if mate {
            p += 0.3;
        } else if who.is_some_and(|p| p.company != b.company()) {
            p -= 0.5;
        }
        b.r.random() < p.clamp(0.03, 0.95)
    }

    /// Its group's life, or the search for one.
    pub(super) fn party(&mut self, i: usize, now: f64) {
        let me = self.bots[i].uid();
        if let Some(squad) = self.society.squad(me) {
            return self.party_goes_on(i, &squad, now);
        }
        let b = &mut self.bots[i];
        if now >= b.social.ship_at {
            b.social.ship_at = now + 600.0;
            b.fly_best(false);
        }
        let idle = matches!(
            b.goal,
            Some(Goal::Grinding | Goal::Quest | Goal::Resting | Goal::Exploring)
        );
        if now < b.social.no_party_until || !idle {
            return;
        }
        let keen = b.style.likes(Activity::Social).powi(2);
        if b.r.random() > 0.004 * b.trait_of("sociability") * keen {
            return;
        }
        let b = &self.bots[i];
        let mut near: Vec<(f64, usize)> = Vec::new();
        for o in &self.bots {
            let mate = b.same_clan(o);
            if o.slot == i
                || !o.online
                || o.company() != b.company() && !mate
                || o.dead_until > now
                || (o.level() - b.level()).abs() > 6
            {
                continue;
            }
            let known = b.memory.relation(o.name(), now);
            let friends = crate::gear::list(&b.k["friends"]);
            let friend = friends.iter().any(|f| f == o.name());
            if (known > 0.12 || friend || mate) && self.group_of(o.slot).is_none() {
                let one = |x: bool| f64::from(u8::from(x));
                let worth =
                    known + 0.4 * one(friend) + 0.5 * one(mate) + 0.1 * one(o.map() == b.map());
                near.push((worth, o.slot));
            }
        }
        let r = &mut self.bots[i].r;
        let near: Vec<(f64, usize)> = near
            .into_iter()
            .map(|(w, o)| (w + r.uniform(0.0, 0.3), o))
            .collect();
        let Some((_, o)) = best_by(near, |x| x.0) else {
            return;
        };
        self.ask_group(i, Ask::Invite(self.bots[o].uid()), now);
        let r = &mut self.bots[i].r;
        let until = now + r.uniform(PARTY_MIN.0, PARTY_MIN.1);
        let theirs = until + r.uniform(-600.0, 600.0);
        self.invited(i, o, theirs, now);
        self.bots[i].party_until = Some(until);
    }

    fn invited(&mut self, i: usize, o: usize, until: f64, now: f64) {
        self.bots[o].party_until = Some(until);
        let name = self.bots[o].name().to_string();
        self.bots[i].event_at("group_invite", now, json!({"name": name}));
    }

    fn party_goes_on(&mut self, i: usize, squad: &Squad, now: f64) {
        let me = self.bots[i].uid();
        let players = squad.members.iter().any(|u| !is_bot(*u));
        let b = &mut self.bots[i];
        if !players && b.party_until.is_some_and(|t| now > t) {
            self.ask_group(i, Ask::Leave, now);
            let b = &mut self.bots[i];
            b.party_until = None;
            b.social.no_party_until = now + b.r.uniform(3600.0, 4.0 * 3600.0);
            b.event_at("left_group", now, json!({}));
            b.fly_best(false);
            return;
        }
        if squad.leader == me {
            self.lead(i, squad, players, now);
        }
        // what it said may have changed the group
        let left = self.society.squad(me);
        // broken up by the last refusal: it looks for others at once
        let squad = left.unwrap_or_else(|| Squad {
            members: vec![me],
            ..squad.clone()
        });
        let first = self.wing(&squad);
        let first = first.iter().min_by_key(|o| self.bots[**o].uid());
        if first != Some(&i) || now < self.bots[i].social.roles_at {
            return;
        }
        self.bots[i].social.roles_at = now + 60.0;
        self.assign_roles(&squad);
        if !players {
            self.recruit(i, &squad, now);
        }
    }

    /// A leader's instructions, and what it says to a member that keeps dying.
    fn lead(&mut self, i: usize, squad: &Squad, players: bool, now: f64) {
        let mut members = self.wing(squad);
        members.retain(|o| *o != i);
        if !players && now >= self.bots[i].social.order_at {
            let b = &mut self.bots[i];
            b.social.order_at = now + b.r.uniform(ORDER_SEC.0, ORDER_SEC.1);
            let map = b.catalog().links.name(b.map());
            if !members.is_empty() {
                let text = b.phrase("group_lead_order", &[("map", &map)]);
                self.speak(i, Channel::Group, text, now);
            }
            let name = self.bots[i].name().to_string();
            for o in members.iter().copied() {
                let b = &mut self.bots[o];
                let obeys = 0.35 + 0.35 * b.trait_of("loyalty") + 0.25 * b.trait_of("helpfulness")
                    - 0.2 * (1.0 - b.trait_of("patience"))
                    + 0.3 * b.memory.relation(&name, now).max(0.0);
                if b.r.random() < obeys {
                    b.force("group", 0.9, 1800.0, json!({}), now);
                } else if b.r.random() < 0.4 {
                    let text = b.phrase("group_lead_refuse", &[]);
                    let at = now + b.r.uniform(3.0, 12.0);
                    self.speak(o, Channel::Group, text, at);
                    self.ask_group(o, Ask::Leave, now);
                    self.bots[o].event_at("left_group", now, json!({}));
                }
            }
        }
        for o in members {
            let (uid, name) = (self.bots[o].uid(), self.bots[o].name().to_string());
            let n = self.society.recent_deaths(uid, RECKLESS_SEC, now);
            let b = &mut self.bots[i];
            let warned = b.social.warned.contains(&uid);
            if n >= KICK && warned && b.r.random() > 0.6 * b.trait_of("patience") {
                let text = b.phrase("group_kick_reckless", &[("name", &name)]);
                self.speak(i, Channel::Group, text, now);
                self.ask_group(i, Ask::Kick(uid), now);
                let by = json!({"by": self.bots[i].name()});
                self.bots[o].event_at("kicked_from_group", now, by);
                self.bots[i].social.warned.remove(&uid);
            } else if n >= RECKLESS && !warned {
                b.social.warned.insert(uid);
                let text = b.phrase("group_stay_close", &[("name", &name)]);
                self.speak(i, Channel::Group, text, now);
            }
        }
    }

    // ------------------------------------------------------------ the roles
    /// The online bots of a group.
    fn wing(&self, squad: &Squad) -> Vec<usize> {
        let bots = squad.members.iter().filter_map(|u| self.uids.get(u));
        bots.copied().filter(|i| self.bots[*i].online).collect()
    }

    /// The team for what the group does.
    fn team_slots(&self, wing: &[usize]) -> Slots {
        let fights = |i: &usize| {
            let goal = self.bots[*i].goal;
            matches!(goal, Some(Goal::Pvp | Goal::Duel | Goal::Match))
        };
        let links = &self.pack.catalog.links;
        let raids = |i: &usize| links.name(self.bots[*i].map()).starts_with("BL");
        if wing.iter().any(fights) {
            ASSAULT
        } else if wing.iter().any(raids) {
            RAMPART
        } else {
            SWEEP
        }
    }

    /// Each role to the one with its best ship, the others deal damage -> the bot, its role and its ship.
    fn plan_roles(&mut self, squad: &Squad) -> Vec<(usize, &'static str, Option<String>)> {
        let wing = self.wing(squad);
        let mut free = wing.clone();
        let mut out = Vec::new();
        for (role, least) in self.team_slots(&wing) {
            if wing.len() < *least {
                continue;
            }
            let mut best: Option<((usize, i64), usize, String)> = None;
            for i in &free {
                let b = &mut self.bots[*i];
                let Some(ship) = b.best_for(role) else {
                    continue;
                };
                let key = (role_rank(&ship, role).unwrap_or(usize::MAX), -b.level());
                if best.as_ref().is_none_or(|x| key < x.0) {
                    best = Some((key, *i, ship));
                }
            }
            if let Some((_, i, ship)) = best {
                free.retain(|o| *o != i);
                out.push((i, *role, Some(ship)));
            }
        }
        out.extend(free.into_iter().map(|i| (i, "dps", None)));
        out
    }

    pub(crate) fn assign_roles(&mut self, squad: &Squad) {
        for (i, _, ship) in self.plan_roles(squad) {
            match ship {
                Some(ship) => {
                    self.bots[i].fly(&ship);
                }
                None => self.bots[i].fly_best(true),
            }
        }
    }

    /// The first bot of a group without players invites one with a role it lacks.
    fn recruit(&mut self, i: usize, squad: &Squad, now: f64) {
        if squad.members.len() >= GROUP_SIZE {
            return;
        }
        let wing = self.wing(squad);
        let slots = self.team_slots(&wing).iter();
        let slots = slots.filter(|s| wing.len() + 1 >= s.1);
        let mut need: Vec<&str> = slots.map(|s| s.0).collect();
        for (_, role, _) in self.plan_roles(squad) {
            if let Some(at) = need.iter().position(|n| *n == role) {
                need.remove(at);
            }
        }
        if need.is_empty() {
            return;
        }
        let mut found: Vec<(f64, usize)> = Vec::new();
        for o in 0..self.bots.len() {
            let (b, other) = (&self.bots[i], &self.bots[o]);
            if o == i
                || !other.online
                || other.dead_until > now
                || (other.level() - b.level()).abs() > 6
                || self.group_of(o).is_some()
                || other.company() != b.company() && !b.same_clan(other)
            {
                continue;
            }
            let known = b.memory.relation(other.name(), now);
            let here = if other.map() == b.map() { 0.3 } else { 0.0 };
            let other = &mut self.bots[o];
            let ranks = need.iter().filter_map(|role| {
                let ship = other.best_for(role)?;
                role_rank(&ship, role)
            });
            if let Some(rank) = ranks.min() {
                found.push((rank as f64 - 0.5 * known - here, o));
            }
        }
        let r = &mut self.bots[i].r;
        let found: Vec<(f64, usize)> = found
            .into_iter()
            .map(|(w, o)| (w + r.uniform(0.0, 0.3), o))
            .collect();
        let Some((_, o)) = best_by(found, |x| -x.0) else {
            return;
        };
        self.ask_group(i, Ask::Invite(self.bots[o].uid()), now);
        let b = &mut self.bots[i];
        let own = b.party_until.filter(|t| *t != 0.0);
        let until = own.unwrap_or(now + PARTY_MIN.0) + b.r.uniform(-600.0, 600.0);
        self.invited(i, o, until, now);
    }
}

impl crate::bot::Bot {
    /// As the group window shows it.
    pub fn wingman(&mut self) -> Wingman {
        let v = self.value();
        let (hp, shield) = match &self.body {
            Some(b) => (b.hp, b.shield),
            None => (v.hp, v.shield),
        };
        let flying = self.body.as_ref();
        let flying = flying.map(|b| (b.at.x as i64, b.at.y as i64));
        let at = |k: &str| number(&self.k[k]) as i64;
        Wingman {
            uid: self.uid(),
            name: self.name().to_string(),
            online: self.online,
            level: self.level(),
            company: self.company(),
            clan: self.int("clan"),
            tag: self.social.clan_tag.clone(),
            ship: self.ship().to_string(),
            health: [hp as i64, v.hp as i64, shield as i64, v.shield as i64],
            map: self.map(),
            at: flying.unwrap_or((at("x"), at("y"))),
        }
    }

    /// Takes the ship of its hangar worth most.
    pub(crate) fn fly_best(&mut self, grouped: bool) {
        if let Some(ship) = self.best_ship(grouped) {
            self.fly(&ship);
        }
    }
}
