//! The raids on the Black Light (`bot/goals/bl_raid.py`): the pilots of a company gather at X-8, form a group and go in together.

use crate::blacklight::{RAID_MIN, TEAM_MAX};
use crate::crowd::Crowd;
use crate::goals::{Goal, Raid};
use serde_json::json;
use std::cmp::Reverse;

/// It waits that long at most.
const GATHER_SEC: f64 = 20.0 * 60.0;
/// They go in at once from this many, or a smaller team after `WAIT_SEC`.
const FULL_TEAM: usize = 5;
const WAIT_SEC: f64 = 8.0 * 60.0;
const RAID_SEC: (f64, f64) = (3600.0, 9000.0);
const COOLDOWN: (f64, f64) = (3600.0, 4.0 * 3600.0);

impl Crowd {
    fn waiting(&mut self, i: usize) -> &mut Vec<usize> {
        let company = self.bots[i].company();
        &mut self.raiders[(company - 1).clamp(0, 2) as usize]
    }

    pub(super) fn raiders_wait(&mut self, i: usize) -> bool {
        !self.waiting(i).is_empty()
    }

    pub(super) fn raid_start(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        let gateway = b.gateway();
        b.plan.raid = Some(Raid::Gathering(now));
        b.plan.map = Some(gateway);
        b.plan.min = Some(GATHER_SEC);
        self.go(i, gateway, now);
    }

    pub(crate) fn raid_step(&mut self, i: usize, now: f64) {
        let b = &self.bots[i];
        match b.plan.raid {
            Some(Raid::Gathering(since)) if b.map() == b.gateway() => {
                if !self.waiting(i).contains(&i) {
                    self.waiting(i).push(i);
                }
                let map = self.bots[i].map();
                let mut here = std::mem::take(self.waiting(i));
                here.retain(|o| {
                    let o = &self.bots[*o];
                    o.online && o.map() == map && o.goal == Some(Goal::Raid)
                });
                *self.waiting(i) = here.clone();
                let first = here.iter().map(|o| match self.bots[*o].plan.raid {
                    Some(Raid::Gathering(t)) => t,
                    _ => now,
                });
                let waited = now - first.fold(f64::INFINITY, f64::min);
                if here.len() >= FULL_TEAM || here.len() >= RAID_MIN && waited >= WAIT_SEC {
                    self.raid(i, here, now);
                } else if now - since > GATHER_SEC {
                    self.waiting(i).retain(|o| *o != i);
                    self.bots[i].plan.finished = true;
                }
            }
            Some(Raid::Gathering(_)) => {}
            Some(Raid::Hunting) if b.map() != b.black_light_map() => {
                let to = b.black_light_map();
                if b.en_route.is_empty() && !self.go(i, to, now) {
                    self.bots[i].plan.finished = true;
                }
            }
            Some(Raid::Hunting) => {
                if now > b.plan.until || self.team(i) < 2 {
                    self.bots[i].plan.finished = true;
                }
            }
            None => self.bots[i].plan.finished = true,
        }
    }

    /// They go in, the oldest leading.
    fn raid(&mut self, i: usize, mut party: Vec<usize>, now: f64) {
        party.sort_by_key(|o| (Reverse(self.bots[*o].level()), self.bots[*o].uid()));
        let leader = party[0];
        party.truncate(TEAM_MAX);
        let end = now + self.bots[i].r.uniform(RAID_SEC.0, RAID_SEC.1);
        self.gather(leader, &party, end);
        for o in &party {
            self.waiting(*o).retain(|w| w != o);
            let b = &mut self.bots[*o];
            let map = b.black_light_map();
            b.plan.raid = Some(Raid::Hunting);
            b.plan.map = Some(map);
            b.plan.until = end;
            b.plan.min = Some(end - b.goal_start);
            b.k["bl_raids"] = json!(b.int("bl_raids") + 1);
            b.event_at("bl_raid", now, json!({"size": party.len()}));
            self.go(*o, map, now);
        }
    }

    pub(super) fn raid_over(&mut self, i: usize, now: f64) -> bool {
        self.waiting(i).retain(|o| *o != i);
        if self.bots[i].plan.raid == Some(Raid::Hunting) && self.group_of(i).is_some() {
            self.leave_group(i);
        }
        let b = &mut self.bots[i];
        b.k["bl_next"] = json!(now + b.r.uniform(COOLDOWN.0, COOLDOWN.1));
        true
    }
}
