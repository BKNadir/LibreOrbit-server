//! A player's orders to the bots of their group (`bot/group_orders.py`): stay with me, hunt this there, do your own thing. Without a word they
//! follow. An order holds until another one, or until the group breaks up.

use super::{Channel, Line, Person, Squad};
use crate::brain::Context;
use crate::crowd::Crowd;
use crate::goals::Goal;
use crate::number;
use crate::personality::Emotion;
use lo_game::group::is_bot;
use serde_json::Value;

/// The aliens of the order are looked for this close to the player.
pub const NEAR_HERO: f64 = 4000.0;
/// Destroyed that often in that time, a bot takes a break.
const BREAK_DEATHS: usize = 3;
const BREAK_SPAN: f64 = 600.0;
const BREAK_SEC: f64 = 300.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Task {
    #[default]
    Follow,
    Farm,
    /// On their own again.
    Free,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Order {
    pub task: Task,
    pub map: Option<i64>,
    /// The types of the aliens to hunt.
    pub aliens: Vec<String>,
    /// Who gave it; nobody: they follow without being told.
    pub by: Option<String>,
    pub t: f64,
    /// The player reached the map of the order.
    pub arrived: bool,
}

impl Crowd {
    fn obeys(&self) -> bool {
        self.settings
            .get("group_orders")
            .is_none_or(lo_save::truthy)
            && self.may("group")
    }

    fn players_of(&self, squad: &Squad) -> Vec<Person> {
        let players = squad.members.iter().filter(|u| !is_bot(**u));
        players.filter_map(|u| self.society.person(*u)).collect()
    }

    /// The order it obeys now.
    pub fn order(&mut self, i: usize, now: f64) -> Option<Order> {
        if !self.obeys() {
            return None;
        }
        let squad = self.society.squad(self.bots[i].uid())?;
        if squad.members.iter().all(|u| is_bot(*u)) {
            return None;
        }
        let order = self.orders.get(&squad.id);
        if order.is_some_and(|o| o.task == Task::Free) {
            return None;
        }
        let order = order.cloned().unwrap_or_default();
        (!self.on_break(i, now)).then_some(order)
    }

    /// Destroyed again and again, it repairs and rests before it comes back.
    fn on_break(&mut self, i: usize, now: f64) -> bool {
        let b = &mut self.bots[i];
        if now < b.social.break_until {
            return true;
        }
        let since = (now - BREAK_SPAN).max(b.social.break_until);
        let deaths = b.events.iter();
        let deaths = deaths.filter(|e| e["type"] == "death" && number(&e["t"]) > since);
        if deaths.count() < BREAK_DEATHS {
            return false;
        }
        b.social.break_until = now + BREAK_SEC;
        b.social.break_told = true;
        true
    }

    fn say_break(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        if !std::mem::take(&mut b.social.break_told) {
            return;
        }
        if b.goal == Some(Goal::Group) {
            b.plan.finished = true;
        }
        let text = b.phrase("order_break", &[]);
        self.speak(i, Channel::Group, text, now);
    }

    /// The map of the order until the player has been there and left, then the player's.
    pub(crate) fn destination(&mut self, i: usize, now: f64) -> Option<i64> {
        let squad = self.society.squad(self.bots[i].uid())?;
        let order = self.order(i, now)?;
        let players = self.players_of(&squad);
        let by = order.by.as_ref().map(|n| n.to_lowercase());
        let who = players
            .iter()
            .find(|p| by.as_ref() == Some(&p.name.to_lowercase()));
        let theirs = who.or(players.first()).map(|p| p.map);
        let mut map = order.map;
        if map.is_some() && map == theirs {
            if let Some(o) = self.orders.get_mut(&squad.id) {
                o.arrived = true;
            }
        } else if order.arrived && theirs.is_some_and(|m| m != 0) {
            // The player went on: the targets stay.
            if let Some(o) = self.orders.get_mut(&squad.id) {
                o.map = None;
            }
            map = None;
        }
        let b = &self.bots[i];
        map.filter(|m| b.catalog().can_enter(*m, b.company(), b.level()))
            .or(theirs)
    }

    /// In a player's group nothing else counts -> did the order decide?
    pub(crate) fn obey(&mut self, i: usize, run: bool, c: &mut Context) -> bool {
        let now = c.now;
        let order = if run { None } else { self.order(i, now) };
        self.say_break(i, now);
        let Some(order) = order else { return false };
        if !Goal::Group.allowed(self) || !self.eligible(i, Goal::Group, c) {
            return false;
        }
        let b = &mut self.bots[i];
        let current = b.goal;
        if current != Some(Goal::Group) || b.plan.order != Some(order.t) {
            if current.is_some_and(|g| g != Goal::Group) {
                b.mood.push(Emotion::Boredom, -0.35);
            }
            b.take_goal(Goal::Group, now);
            b.k["intent"] = Value::Null;
            self.start(i, Goal::Group, c);
            self.bots[i].plan.min = Some(Goal::Group.min_sec());
        } else if b.en_route.is_empty() {
            let here = b.map();
            if self.group_map(i, now).is_some_and(|m| m != here) {
                self.join_leader(i, now);
            }
        }
        true
    }

    /// A player of the group told its bots what to do -> how many can.
    pub fn give_order(&mut self, squad: &Squad, mut order: Order, now: f64) -> usize {
        let squads = self.bots.iter().map(|b| self.society.squad(b.uid()));
        let alive: Vec<i64> = squads.flatten().map(|s| s.id).collect();
        self.orders.retain(|id, _| alive.contains(id));
        (order.t, order.arrived) = (now, false);
        let first = order.aliens.first().filter(|_| order.task == Task::Farm);
        let first = first.cloned();
        let map = order.map.filter(|_| order.task != Task::Free);
        let who = order.by.clone().unwrap_or_default();
        let farm = order.task == Task::Farm;
        self.orders.insert(squad.id, order);
        let wing: Vec<usize> = (0..self.bots.len())
            .filter(|i| self.bots[*i].online && squad.members.contains(&self.bots[*i].uid()))
            .collect();
        let able = wing.iter().copied();
        let able: Vec<usize> = able
            .filter(|i| map.is_none_or(|m| self.reaches(*i, m)))
            .collect();
        for i in &wing {
            let b = &mut self.bots[*i];
            b.next_decision = now;
            b.k["intent"] = Value::Null;
            if let Some(tip) = &first {
                b.plan.tip = Some(tip.clone());
            }
        }
        self.acknowledge(&wing, &able, farm, map, now);
        for i in &able {
            self.bots[*i].memory.event(&who, "chat", now, 1.0);
        }
        able.len()
    }

    /// One or two of them answer.
    fn acknowledge(
        &mut self,
        wing: &[usize],
        able: &[usize],
        farm: bool,
        map: Option<i64>,
        now: f64,
    ) {
        let mut eager: Vec<(f64, usize)> = Vec::new();
        for i in wing {
            let b = &mut self.bots[*i];
            eager.push((-b.trait_of("talkativeness") * b.r.random(), *i));
        }
        eager.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (n, (_, i)) in eager.into_iter().take(2).enumerate() {
            let b = &mut self.bots[i];
            let far = map.filter(|m| farm && *m != b.map());
            let gap = n as f64 * b.r.uniform(1.5, 4.0);
            let text = if !able.contains(&i) {
                b.phrase("cant_come", &[])
            } else if let Some(map) = far {
                let map = b.catalog().links.name(map);
                b.phrase("coming", &[("map", &map)])
            } else {
                b.phrase("order_done", &[])
            };
            self.write(Line {
                priority: true,
                ..Line::new(i, Channel::Group, text.unwrap_or_default(), now + gap)
            });
        }
    }
}
