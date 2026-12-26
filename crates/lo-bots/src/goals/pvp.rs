//! The hunt for the pilots of the other companies (`bot/goals/pvp.py`). The encounters themselves are in `fights.rs`.

use crate::bot::Bot;
use crate::brain::Draw;
use crate::crowd::Crowd;
use crate::number;
use crate::personality::Emotion;
use crate::society::Channel;

/// Where it goes for want of better: 4-1 to 4-3 of its company, 4-4, 4-5.
const FALLBACK: [i64; 2] = [16, 29];

impl Crowd {
    /// The first of its enemies that is online.
    fn grudge(&self, i: usize, now: f64) -> Option<usize> {
        let names = self.bots[i].memory.grudges(-0.3, now);
        names.iter().find_map(|n| self.online(n))
    }

    pub(super) fn hunt_points(&self, i: usize, now: f64) -> f64 {
        let b = &self.bots[i];
        let aggression = b.trait_of("aggression");
        let mut p = 0.1 + 0.55 * aggression * b.trait_of("rivalry");
        if b.archetype() == "hunter" {
            p += 0.35;
        }
        p += 0.45 * b.mood.get(Emotion::Anger) * aggression;
        p *= 0.6 + 0.6 * b.mood.get(Emotion::Confidence);
        if self.grudge(i, now).is_some() {
            p += 0.25 * aggression;
        }
        if self.prime(now) {
            let more = self.real("prime_pvp");
            p *= if more == 0.0 { 1.0 } else { more };
        }
        p
    }

    /// Revenge first, then the map with the most enemies it can face, the front of the rush hour or an event's map.
    pub(super) fn hunt_start(&mut self, i: usize, now: f64) {
        let grudge = self.grudge(i, now);
        let order = self.hunted(i, now);
        let mut to = None;
        if let Some((name, map)) = &order {
            to = Some(*map);
            self.bots[i].plan.name = Some(name.clone());
        } else if let Some(o) = grudge.filter(|o| self.distance(i, self.bots[*o].map()) < 99) {
            to = Some(self.bots[o].map());
            self.bots[i].plan.name = Some(self.bots[o].name().to_string());
        } else {
            let power = self.bots[i].value().power.max(1.0);
            let company = self.bots[i].company();
            let places: Vec<(i64, Vec<usize>)> = self.on_map.clone();
            let mut all: Vec<(f64, i64)> = Vec::new();
            for (map, pilots) in places {
                let mut enemies = pilots;
                enemies.retain(|o| {
                    let o = &self.bots[*o];
                    o.company() != company && o.dead_until <= self.now
                });
                if enemies.is_empty() || !self.reaches(i, map) {
                    continue;
                }
                let strongest = enemies.iter().map(|o| self.bots[*o].value().power);
                let threat = strongest.fold(0.0, f64::max) / power;
                let risk = self.bots[i].trait_of("risk");
                all.push((
                    enemies.len() as f64 - 2.5 * (threat - 1.0 - risk).max(0.0),
                    map,
                ));
            }
            let best = all
                .iter()
                .max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            to = best.map(|b| b.1).or(to);
        }
        if order.is_none() && grudge.is_none() {
            let front = Crowd::front(now);
            if self.prime(now)
                && self.on("big_battle")
                && self.bots[i].r.random() < 0.75
                && self.reaches(i, front)
            {
                to = Some(front);
                self.call_to_front(i, front, now);
            }
            let mut fights: Vec<i64> = Vec::new();
            for (map, kind) in self.event_maps(now).iter() {
                if *kind != Draw::Aliens
                    && self.event_pull(i, *map, now) > 1.0
                    && self.reaches(i, *map)
                {
                    fights.push(*map);
                }
            }
            let b = &mut self.bots[i];
            if !fights.is_empty() && b.r.random() < 0.3 + 0.5 * b.trait_of("rivalry") {
                to = Some(*b.r.choice(&fights));
            }
        }
        let b = &self.bots[i];
        let to = to.unwrap_or_else(|| {
            let mut all = std::iter::once(12 + b.company()).chain(FALLBACK);
            all.find(|m| b.catalog().can_enter(*m, b.company(), b.level()))
                .unwrap_or_else(|| b.map())
        });
        self.bots[i].plan.map = Some(to);
        self.go(i, to, now);
    }

    /// One loud pilot of each company an hour calls the others.
    fn call_to_front(&mut self, i: usize, front: i64, now: f64) {
        let b = &mut self.bots[i];
        let key = (b.company(), (now / 3600.0).floor() as i64);
        let loud = b.trait_of("talkativeness") + b.trait_of("aggression") > 1.0;
        if !self.talk.open || !loud || self.talk.fronts.contains(&key) {
            return;
        }
        self.talk.fronts.retain(|k| k.1 == key.1);
        self.talk.fronts.push(key);
        let map = b.catalog().links.name(front);
        let line = b.phrase("battle_call", &[("map", &map)]);
        let at = now + b.r.uniform(3.0, 20.0);
        self.speak(i, Channel::Company, line, at);
    }

    /// The pilot its clan sent it after, or one of the clan it fights: name and map, if it can go there.
    pub(crate) fn hunted(&mut self, i: usize, now: f64) -> Option<(String, i64)> {
        let k = &self.bots[i].k;
        let lasts = |o: &serde_json::Value| now < number(&o["end_time"]);
        if lasts(&k["hunt_order"])
            && let Some(name) = k["hunt_order"]["name"].as_str().map(str::to_string)
            && let Some(found) = self.within_reach(i, &name)
        {
            return Some(found);
        }
        let k = &self.bots[i].k;
        let clan = k["clan_focus"]["clan"]
            .as_i64()
            .filter(|_| lasts(&k["clan_focus"]))?;
        let mut names: Vec<String> = Vec::new();
        self.at_clans(now, |_, o| {
            let members = o.book.get(clan).and_then(|c| c["members"].as_object());
            names = members.into_iter().flatten().map(|m| m.0.clone()).collect();
        });
        names.iter().find_map(|n| self.within_reach(i, n))
    }

    fn within_reach(&self, i: usize, name: &str) -> Option<(String, i64)> {
        let p = self.person_named(name).filter(|p| p.online && p.map != 0)?;
        let goes = p.company != self.bots[i].company() && self.distance(i, p.map) < 99;
        goes.then_some((p.name, p.map))
    }
}

impl Bot {
    /// The one it was sent after, or a pilot of the clan it fights, counts like an enemy.
    pub(crate) fn order_grudge(&self, name: &str, clan: i64, now: f64) -> f64 {
        let (hunt, focus) = (&self.k["hunt_order"], &self.k["clan_focus"]);
        let sent = hunt["name"].as_str() == Some(name.to_lowercase().as_str());
        if sent && now < number(&hunt["end_time"]) {
            1.0
        } else if clan != 0 && focus["clan"] == clan && now < number(&focus["end_time"]) {
            0.8
        } else {
            0.0
        }
    }
}
