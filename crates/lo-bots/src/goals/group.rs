//! Beside the others: in a group (`goals/group.py`) and against a player who challenged it (`goals/duel.py`).

use super::Goal;
use crate::catalog::roamed;
use crate::crowd::Crowd;
use crate::society::Person;
use lo_game::group::is_bot;

impl Crowd {
    /// A pilot of the server, bot or player.
    pub(crate) fn person(&self, uid: i64) -> Option<Person> {
        match self.uids.get(&uid) {
            Some(i) => self.bots[*i].registered().then(|| self.bots[*i].person()),
            None => self.society.person(uid),
        }
    }

    pub(crate) fn person_named(&self, name: &str) -> Option<Person> {
        match self.find(name) {
            Some(i) => self.person(self.bots[i].uid()),
            None => self.society.person_named(name),
        }
    }

    /// Whom it follows in its group: a player first, otherwise the leader; nobody when it leads other bots.
    pub(crate) fn leader(&self, i: usize) -> Option<Person> {
        let me = self.bots[i].uid();
        let squad = self.society.squad(me)?;
        let others = squad.members.iter().filter(|u| **u != me);
        let others: Vec<Person> = others.filter_map(|u| self.person(*u)).collect();
        let others: Vec<Person> = others.into_iter().filter(|p| p.online).collect();
        if let Some(player) = others.iter().find(|p| !is_bot(p.uid)) {
            return Some(player.clone());
        }
        if squad.leader == me || others.is_empty() {
            return None;
        }
        self.person(squad.leader)
    }

    pub(super) fn group_start(&mut self, i: usize, now: f64) {
        if let Some(o) = self.order(i, now) {
            let plan = &mut self.bots[i].plan;
            plan.order = Some(o.t);
            if let Some(first) = o.aliens.first() {
                plan.tip = Some(first.clone());
            }
        }
        self.join_leader(i, now);
    }

    /// Where it should be: the map of its group's order, or its leader's.
    pub(crate) fn group_map(&mut self, i: usize, now: f64) -> Option<i64> {
        if self.order(i, now).is_some()
            && let Some(map) = self.destination(i, now)
        {
            return Some(map);
        }
        self.leader(i).map(|p| p.map)
    }

    pub(crate) fn join_leader(&mut self, i: usize, now: f64) {
        let Some(leader) = self.leader(i) else {
            self.bots[i].plan.finished = true;
            return;
        };
        let map = self.group_map(i, now);
        let b = &mut self.bots[i];
        b.plan.leader = Some(leader.uid);
        b.plan.map = map;
        if let Some(map) = map.filter(|m| roamed(*m))
            && b.catalog().can_enter(map, b.company(), b.level())
        {
            self.go(i, map, now);
        }
    }

    pub(super) fn group_step(&mut self, i: usize, dt: f64, now: f64) {
        if self.journey(i) {
            return;
        }
        if self.leader(i).is_none() {
            self.bots[i].plan.finished = true;
            return;
        }
        if self.group_map(i, now) != Some(self.bots[i].map()) {
            self.join_leader(i, now);
            return;
        }
        let wanted = self.order(i, now).and_then(|o| {
            let c = self.bots[i].catalog();
            let map = self.bots[i].map();
            o.aliens.into_iter().find(|t| c.lives_on(t, map))
        });
        self.farm(i, dt, wanted.as_deref());
    }

    /// Alone again, or it has nobody to go to; a player's order holds until they say otherwise.
    pub(super) fn group_over(&mut self, i: usize) -> bool {
        self.leader(i).is_none() || self.order(i, self.now).is_none() && self.bots[i].plan.finished
    }

    // ------------------------------------------------------------ a duel
    pub(super) fn duel_start(&mut self, i: usize, now: f64) {
        let plan = self.asked(i, Goal::Duel).cloned().unwrap_or_default();
        let map = plan["map"].as_i64().unwrap_or(0);
        let own = &mut self.bots[i].plan;
        own.map = Some(map);
        own.name = plan["name"].as_str().map(str::to_string);
        if !self.go(i, map, now) {
            self.bots[i].plan.finished = true;
        }
    }

    /// It follows its rival from map to map, and hunts a little while it waits.
    pub(super) fn duel_step(&mut self, i: usize, dt: f64, now: f64) {
        if self.journey(i) {
            return;
        }
        let name = self.bots[i].plan.name.clone().unwrap_or_default();
        let rival = self.person_named(&name).filter(|p| p.online);
        let Some(rival) = rival else {
            self.bots[i].plan.finished = true;
            return;
        };
        let to = rival.map;
        if to != self.bots[i].map() && roamed(to) && self.reaches(i, to) {
            self.bots[i].plan.map = Some(to);
            self.go(i, to, now);
        } else if self.has_aliens(i) && self.bots[i].r.random() < 0.3 {
            self.farm(i, dt * 0.3, None);
        }
    }
}
