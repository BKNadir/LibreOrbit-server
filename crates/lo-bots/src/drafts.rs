//! The bots drafted into a player's team match (`team_deathmatch.pick_bots`, `draft_bots`, `release_bots`, `bot/modes.pvp_take`).

use crate::catalog::home;
use crate::crowd::Crowd;
use crate::goals::Goal;
use crate::matches::{LobbyKey, Team};
use lo_game::deathmatch::{Pilot, Row, Rows};
use serde_json::{Value, json};

/// A match that was never closed keeps its pilots this long at most.
const LONGEST: f64 = 3.0 * 3600.0;

/// What a drafted bot knows of its match.
#[derive(Clone, Debug, Default)]
pub struct Draft {
    /// The player whose match it is.
    pub hero: i64,
    /// Those on its side.
    pub mates: Vec<String>,
}

impl Crowd {
    fn pilot(&self, i: usize) -> Pilot {
        let b = &self.bots[i];
        Pilot {
            uid: b.uid(),
            name: b.name().to_string(),
            company: b.company(),
        }
    }

    /// `pvp_rows`: the bots' own queues and matches of a mode, for a player's lobby.
    pub fn match_rows(&self, team: Team, now: f64) -> Rows {
        let mut out = Rows::new();
        for (key, lobby) in self.lobbies.iter().filter(|l| l.0.0 == team) {
            let mut row = Row::default();
            let sizes = lobby.teams.iter().map(|t| (t.0, t.1.len() as i64));
            let Some(run) = &lobby.running else {
                row.queue = sizes.collect();
                out.insert((key.1, key.2), row);
                continue;
            };
            let part = ((now - run.start) / (run.end - run.start).max(1.0)).clamp(0.0, 1.0);
            // Points grow, tickets melt.
            let first = match team {
                Team::Deathmatch => 0.0,
                Team::Sector => crate::number(&team.data(&self.pack.catalog)["tickets"]),
            };
            let score = run.result.score.iter();
            let score = score.map(|(c, v)| (*c, (first - (first - *v as f64) * part) as i64));
            (row.running, row.start, row.end) = (true, run.start, run.end);
            row.size = sizes.collect();
            row.points = score.collect();
            out.insert((key.1, key.2), row);
        }
        out
    }

    /// `pvp_take`: a player joins this match, the bots that wait for it come into the player's queue.
    pub fn take_lobby(&mut self, key: &LobbyKey, now: f64) -> Vec<Pilot> {
        let waits = |l: &(LobbyKey, crate::matches::Lobby)| l.0 == *key && l.1.running.is_none();
        let Some(at) = self.lobbies.iter().position(waits) else {
            return Vec::new();
        };
        let (_, lobby) = self.lobbies.remove(at);
        let mut out = Vec::new();
        for i in lobby.teams.iter().flat_map(|t| t.1.iter().copied()) {
            self.bots[i].plan.finished = true;
            if self.bots[i].dead_until <= now {
                out.push(self.pilot(i));
            }
        }
        out
    }

    /// The bots of a match a player joins: they play on with the player, once the match is confirmed (`drop_match`).
    pub fn playing(&self, key: &LobbyKey, now: f64) -> Vec<Pilot> {
        let runs = self.lobbies.iter();
        let mut runs = runs.filter(|l| l.0 == *key && l.1.running.is_some());
        let teams = runs.next().map(|l| l.1.teams.as_slice());
        let all = teams.unwrap_or_default().iter().flat_map(|t| &t.1);
        all.filter(|i| self.bots[**i].online && self.bots[**i].dead_until <= now)
            .map(|i| self.pilot(*i))
            .collect()
    }

    /// The bots' match that began then goes on as a player's.
    pub fn drop_match(&mut self, key: &LobbyKey, start: f64) {
        let same = |l: &crate::matches::Lobby| l.running.as_ref().is_some_and(|r| r.start == start);
        self.lobbies.retain(|l| l.0 != *key || !same(&l.1));
    }

    /// `pick_bots`: who comes next into a player's queue: the pilots of the band, then those of the nearest levels.
    pub fn pick_pilot_for(
        &mut self,
        company: i64,
        levels: (i64, i64),
        level: i64,
        taken: &[i64],
        now: f64,
    ) -> Option<Pilot> {
        // the band first, then the nearest levels; at equal rank, luck
        type Rank = (i64, i64, i64, i64);
        let mut best: Option<(Rank, f64, usize)> = None;
        for i in 0..self.bots.len() {
            let b = &self.bots[i];
            let busy = b.goal.is_some_and(Goal::is_run) && !b.plan.finished;
            let held = b.draft.is_some() || taken.contains(&b.uid());
            if b.company() != company || b.dead_until > now || busy || held || !b.may("pvp") {
                continue;
            }
            let (own, away) = (b.level(), i64::from(!b.online));
            let recent = self.recent_matches(i, now) as i64;
            let key = if (levels.0..=levels.1).contains(&own) {
                (0, away, recent, 0)
            } else {
                (1, (own - level).abs(), recent, away)
            };
            let luck = self.bots[i].r.random();
            if best.is_none_or(|b| key < b.0 || key == b.0 && luck < b.1) {
                best = Some((key, luck, i));
            }
        }
        best.map(|b| self.pilot(b.2))
    }

    /// `draft_bots`: it leaves what it does for the match; its ship elsewhere must already be gone.
    pub fn draft(&mut self, i: usize, map: i64, hold: f64, draft: Draft, now: f64) {
        self.set_time(now);
        if !self.bots[i].online {
            self.enter(i, now, true);
        }
        self.drop_ship(i, now);
        self.jump_to(i, map, now);
        let b = &mut self.bots[i];
        (b.k["x"], b.k["y"]) = (json!(0), json!(0));
        b.arrival = None;
        b.en_route.clear();
        b.k["intent"] = Value::Null;
        b.take_goal(Goal::Match, now);
        b.plan.map = Some(map);
        b.plan.min = Some(LONGEST);
        b.session_end = b.session_end.max(now + hold);
        b.carry = None;
        b.draft = Some(draft);
    }

    /// `release_bots`: home, where it decides again.
    pub fn release(&mut self, i: usize, map: i64, event: &str, result: Value, now: f64) {
        self.set_time(now);
        self.drop_ship(i, now);
        let b = &mut self.bots[i];
        let draft = b.draft.take().unwrap_or_default();
        b.plan.finished = true;
        b.goal = None;
        b.k["target"] = Value::Null;
        b.carry = None;
        b.next_decision = now;
        let mut fields = result;
        fields["mates"] = json!(draft.mates.join(","));
        fields["drafted"] = json!(true);
        b.event_at(event, now, fields);
        if b.map() == map {
            let to = home(b.company());
            self.jump_to(i, to, now);
        }
    }

    fn drop_ship(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        if let Some(mut body) = b.body.take() {
            b.drop_abilities(&mut body, now);
        }
        b.embodied = false;
        b.last_step = now;
    }

    /// A drafted bot was destroyed: the match sends it back, whole.
    pub fn drafted_fell(&mut self, i: usize, now: f64) {
        self.drop_ship(i, now);
        let b = &mut self.bots[i];
        b.carry = None;
        (b.k["x"], b.k["y"]) = (json!(0), json!(0));
    }
}
