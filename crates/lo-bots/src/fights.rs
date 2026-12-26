//! The encounters of the bots without a ship on a map (`Manager.pvp_tick`), and the rush hour of the evening.

use crate::catalog::roamed;
use crate::crowd::Crowd;
use crate::goals::Goal;
use crate::off_map::Outcome;
use crate::personality::Emotion;
use lo_core::pytime;
use lo_save::truthy;

/// The rush hour's maps, one an hour: 4-4 twice, 4-5, 4-1, 4-2, 4-3.
const FRONTS: [i64; 6] = [16, 16, 29, 13, 14, 15];
/// The chance that a member of a clan at war attacks one it meets, each round.
const WAR_CHANCE: f64 = 0.03;
const WAR: i64 = 3;

impl Crowd {
    /// Is it the evening's rush hour?
    pub(crate) fn prime(&self, now: f64) -> bool {
        let hour = pytime::localtime(now.floor() as i64).map_or(0, |t| pytime_hour(&t));
        let (a, b) = (self.whole("prime_start"), self.whole("prime_end"));
        a < b && a <= hour && hour < b || a > b && (hour >= a || hour < b)
    }

    pub(crate) fn front(now: f64) -> i64 {
        FRONTS[(now / 3600.0).floor() as usize % FRONTS.len()]
    }

    fn clan(&self, i: usize) -> i64 {
        self.bots[i].int("clan")
    }

    fn relation(&self, a: usize, b: usize) -> i64 {
        self.society.relation(self.clan(a), self.clan(b))
    }

    fn alive(&self, i: usize, now: f64) -> bool {
        self.bots[i].dead_until <= now
    }

    pub(crate) fn fight_round(&mut self, now: f64) {
        if !self.may("pvp") {
            return;
        }
        let places: Vec<i64> = self.on_map.iter().map(|m| m.0).collect();
        for map in places.into_iter().filter(|m| roamed(*m)) {
            // The destroyed ones of a map may already be on the next one.
            let mut live = self.pilots_on(map).to_vec();
            live.retain(|i| {
                let b = &self.bots[*i];
                b.dead_until <= now && !b.embodied && b.en_route.is_empty()
            });
            if live.len() < 2 || self.war_round(&live, now) {
                continue;
            }
            // The companies in the order they are met.
            let mut sides: Vec<(i64, Vec<usize>)> = Vec::new();
            for i in &live {
                let company = self.bots[*i].company();
                match sides.iter_mut().find(|s| s.0 == company) {
                    Some(s) => s.1.push(*i),
                    None => sides.push((company, vec![*i])),
                }
            }
            for a in &live {
                self.attack(*a, &live, &sides, now);
            }
        }
    }

    /// One bot's chance to attack an enemy of its map.
    fn attack(&mut self, a: usize, live: &[usize], sides: &[(i64, Vec<usize>)], now: f64) {
        let own = self.bots[a].company();
        let friends = sides.iter().find(|s| s.0 == own).map_or(0, |s| s.1.len());
        let enemies = live.len() - friends;
        if !self.alive(a, now) || enemies == 0 {
            return;
        }
        if self.crew_fight(a, live, now) {
            return;
        }
        let b = &mut self.bots[a];
        let hunts = b.goal == Some(Goal::Pvp);
        let usual = if hunts {
            0.12
        } else {
            0.006 * b.trait_of("aggression")
        };
        if b.r.random() >= usual * (enemies as f64 / 3.0).min(1.0) {
            return;
        }
        let theirs: Vec<usize> = (0..sides.len()).filter(|s| sides[*s].0 != own).collect();
        let side = *b.r.choice(&theirs);
        let others: Vec<usize> = sides[side]
            .1
            .iter()
            .copied()
            .filter(|o| !self.bots[a].same_clan(&self.bots[*o]))
            .collect();
        if others.is_empty() {
            return;
        }
        let mut target = *self.bots[a].r.choice(&others);
        let clan = self.clan(a) != 0;
        if clan {
            let mut war = others;
            war.retain(|o| self.relation(a, *o) == WAR);
            if !war.is_empty() {
                target = *self.bots[a].r.choice(&war);
            }
        }
        if !self.alive(target, now) || clan && matches!(self.relation(a, target), 1 | 2) {
            return;
        }
        let (name, theirs) = (
            self.bots[target].name().to_string(),
            self.bots[target].value().power,
        );
        let b = &mut self.bots[a];
        if b.memory.count(&name, "i_killed") >= 3 && b.r.random() < 0.55 {
            return;
        }
        let ratio = theirs / b.value().power.max(0.5);
        let risk = b.trait_of("risk");
        if !hunts && ratio > 0.9 + 0.6 * risk || ratio > 1.6 + risk + b.mood.get(Emotion::Anger) {
            return;
        }
        if let Outcome::Won { winner, .. } = self.encounter(a, target, now)
            && truthy(&self.bots[winner].k["quest"])
        {
            self.bots[winner].pilot_for_quest();
        }
    }

    /// Clans at war fight wherever they meet -> did anyone?
    fn war_round(&mut self, live: &[usize], now: f64) -> bool {
        let mut clans: Vec<i64> = live.iter().map(|i| self.clan(*i)).collect();
        clans.retain(|c| *c != 0);
        clans.sort_unstable();
        clans.dedup();
        if clans.len() < 2 {
            return false;
        }
        let mut fought = false;
        for a in live {
            if !self.alive(*a, now) || self.clan(*a) == 0 {
                continue;
            }
            let b = &mut self.bots[*a];
            let hunts = matches!(b.goal, Some(Goal::Pvp | Goal::Station));
            let chance = WAR_CHANCE * if hunts { 3.0 } else { 1.0 };
            if b.r.random() >= chance * (0.5 + b.trait_of("aggression")) {
                continue;
            }
            let mut rivals = live.to_vec();
            rivals.retain(|o| o != a && self.alive(*o, now) && self.relation(*a, *o) == WAR);
            if !rivals.is_empty() {
                let target = *self.bots[*a].r.choice(&rivals);
                self.encounter(*a, target, now);
                fought = true;
            }
        }
        fought
    }
}

pub(crate) fn pytime_hour(t: &pytime::LocalTm) -> i64 {
    i64::from(chrono::Timelike::hour(&t.at))
}
