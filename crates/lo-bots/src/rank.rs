//! A bot's rank (`bot/society.points`, `ranks.company_rank`): its place among the pilots of its company.

use crate::bot::Bot;
use crate::crowd::Crowd;
use crate::gear::list;
use crate::number;
use serde_json::Value;

/// The rank at a place (0: the most points) among `n` pilots: the ranks with a fixed number of places first, then the shares of the rest.
fn place_rank(ranks: &Value, place: usize, n: usize) -> i64 {
    let rows = || list(ranks).iter().rev();
    let of = |kind: &'static str| rows().filter(move |r| r["type"] == kind);
    let rank = |r: &Value| r["rank"].as_i64().unwrap_or(1);
    let (place, n) = (place as f64, n as f64);
    let mut fixed = 0.0;
    for r in of("fixedPlayersPerCompany") {
        fixed += number(&r["value"]);
        if place < fixed {
            return rank(r);
        }
    }
    let share = 100.0 * (place - fixed + 1.0) / (n - fixed).max(1.0);
    let mut sum = 0.0;
    for r in of("percentOfCompany") {
        sum += number(&r["value"]);
        if share <= sum + 1e-9 {
            return rank(r);
        }
    }
    1
}

impl Bot {
    /// Its rank points, with the players' formula.
    pub fn rank_points(&self) -> f64 {
        let ranks = &self.catalog().ranks;
        let f = |k: &str| number(&ranks["formula"][k]);
        let days = match number(&self.k["registered_at"]) {
            0.0 => self.stat("duration_sec") / 86400.0,
            since => (self.now() - since) / 86400.0,
        };
        number(&self.k["ep"]) * f("ep")
            + number(&self.k["honor"]) * f("honor")
            + number(&self.k["level"]) * f("level")
            + self.stat("npc_points") * f("npc")
            + self.stat("player_points") * f("player")
            + self.stat("quest") * f("quest")
            + days.floor().max(0.0) * f("day")
            + number(&ranks["ship_type"][self.ship()]) * f("ship")
            + self.stat("death") * f("death_by_enemy")
    }
}

impl Crowd {
    /// The rank its ship shows; `players`: company and points of the players of the server.
    pub fn rank(&self, i: usize, players: &[(i64, f64)]) -> i64 {
        let b = &self.bots[i];
        let (own, company) = (b.rank_points(), b.company());
        let mut n = 1;
        let mut above = 0;
        for o in self.bots.iter().filter(|o| o.slot != b.slot) {
            if o.company() == company && o.registered() {
                n += 1;
                let p = o.rank_points();
                // On a tie the first registered one.
                above += usize::from(p > own || p == own && o.uid() < b.uid());
            }
        }
        for (_, p) in players.iter().filter(|p| p.0 == company) {
            n += 1;
            above += usize::from(*p >= own);
        }
        self.rank_at(own, above, n)
    }

    /// The rank for these points, with so many of the company's `n` pilots above.
    fn rank_at(&self, own: f64, above: usize, n: usize) -> i64 {
        let ranks = &self.pack.catalog.ranks;
        let place = place_rank(&ranks["ranks"], above, n);
        if !self.pack.catalog.settings.switch("level_rank_threshold") {
            return place;
        }
        let steps = list(&ranks["thresholds"]);
        let reached = steps.iter().filter(|t| own >= number(t)).count();
        place.min(reached.max(1) as i64)
    }

    /// Everyone's rank at once.
    pub fn rank_all(&mut self, players: &[(i64, f64)]) {
        let bots = self.bots.iter().filter(|b| b.registered());
        let mut all: Vec<(i64, f64, i64, usize)> = bots
            .map(|b| (b.company(), b.rank_points(), b.uid(), b.slot))
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)).then(a.2.cmp(&b.2)));
        let mut ranks = vec![1; self.bots.len()];
        for company in all.chunk_by(|a, b| a.0 == b.0) {
            let own = players.iter().filter(|p| p.0 == company[0].0);
            let own: Vec<f64> = own.map(|p| p.1).collect();
            for (i, (_, points, _, slot)) in company.iter().enumerate() {
                let above = i + own.iter().filter(|p| *p >= points).count();
                ranks[*slot] = self.rank_at(*points, above, company.len() + own.len());
            }
        }
        self.ranks = ranks;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fixed_places_come_before_the_shares() {
        let ranks = json!([
            {"rank": 1, "type": "percentOfCompany", "value": 60},
            {"rank": 2, "type": "percentOfCompany", "value": 40},
            {"rank": 3, "type": "fixedPlayersPerCompany", "value": 2},
            {"rank": 4, "type": "fixedPlayersPerCompany", "value": 1},
        ]);
        let all: Vec<i64> = (0..8).map(|p| place_rank(&ranks, p, 8)).collect();
        assert_eq!(all, [4, 3, 3, 2, 2, 1, 1, 1]);
    }
}
