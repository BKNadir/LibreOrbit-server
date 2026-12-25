//! The quest goal (`bot/goals/quest.py`): takes a quest near its level, goes where its next condition counts and hunts what it asks for.

use crate::blacklight::PIRATE_MAPS;
use crate::crowd::Crowd;
use crate::goals::Goal;
use crate::playstyle::Quirk;
use crate::quests::{Objective, QuestKind};
use lo_save::truthy;
use serde_json::{Value, json};

impl Crowd {
    pub(super) fn quest_eligible(&mut self, i: usize, now: f64) -> bool {
        let b = &mut self.bots[i];
        if now < b.no_quest_until {
            return false;
        }
        if truthy(&b.k["quest"]) {
            return b.next_objective().is_some_and(|o| !o.maps.is_empty());
        }
        !b.open_quests().is_empty()
    }

    pub(super) fn quest_start(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        if !truthy(&b.k["quest"]) {
            let few: Vec<i64> = b.open_quests().into_iter().take(6).collect();
            let taken = few.into_iter().find(|id| {
                b.k["quest"] = json!({"id": id, "conditions": {}});
                b.next_objective().is_some_and(|o| !o.maps.is_empty())
            });
            let Some(id) = taken else {
                b.k["quest"] = Value::Null;
                b.plan.finished = true;
                b.no_quest_until = now + b.r.uniform(900.0, 2400.0);
                return;
            };
            let name = b.catalog().quests.quests.get(&id).map(|q| q.name.clone());
            b.event("quest_taken", json!({"name": name}));
        }
        self.quest_go(i, now);
    }

    /// The quest waits for a new level: too strong an alien, or a map where it kept dying.
    fn put_off(&mut self, i: usize) {
        let b = &mut self.bots[i];
        let quest = b.k["quest"].take();
        if truthy(&quest) {
            if !b.k["deferred"].is_object() {
                b.k["deferred"] = json!({});
            }
            b.k["deferred"][quest["id"].to_string()] = json!(b.level());
        }
        b.plan.finished = true;
    }

    /// Goes where the next condition counts.
    pub(crate) fn quest_go(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        let catalog = b.pack.catalog.clone();
        let next = b.next_objective().filter(|o| !o.maps.is_empty());
        let Some(Objective {
            condition,
            kind,
            types,
            mut maps,
        }) = next
        else {
            b.plan.finished = true;
            return;
        };
        if !types.is_empty() {
            let v = b.value();
            maps.retain(|m| {
                let worth = catalog.evaluate_map(*m, v.dps, v.ehp, 0.8);
                worth.targets.iter().any(|t| types.contains(t))
            });
            if maps.is_empty() {
                self.put_off(i);
                return;
            }
        }
        let safe: Vec<i64> = maps
            .iter()
            .copied()
            .filter(|m| !b.avoids(*m, now))
            .collect();
        if !safe.is_empty() {
            maps = safe;
        } else if !b.has(Quirk::Kamikaze) {
            self.put_off(i);
            return;
        }
        let map = self.quest_map(i, &maps, &types);
        self.pirate_group(i, map, now);
        let b = &mut self.bots[i];
        b.plan.condition = Some(condition);
        b.plan.seek_pilots = kind == QuestKind::Pilots;
        b.plan.map = Some(map);
        let wanted = catalog.map_aliens(map).iter();
        let wanted = wanted.filter(|(a, _)| types.contains(&a.tip));
        b.plan.tip = crate::best_by(wanted, |a| a.1).map(|(a, _)| a.tip.clone());
        self.go(i, map, now);
    }

    /// The map with the most of its aliens, few pilots, little danger and not far; the nearest one when nothing has to be destroyed.
    fn quest_map(&mut self, i: usize, maps: &[i64], types: &[String]) -> i64 {
        let v = self.bots[i].value();
        let b = &self.bots[i];
        let (catalog, risk) = (b.catalog(), b.trait_of("risk"));
        let appeal = |m: i64| -> (f64, f64) {
            let jumps = self.distance(i, m) as f64 - 1.0;
            if types.is_empty() {
                return (-jumps, 0.0);
            }
            let here = catalog.map_aliens(m).iter();
            let here = here.filter(|(a, _)| types.contains(&a.tip));
            let n: f64 = here.map(|a| a.1).sum();
            let crowd = self.pilots_on(m).len() as f64 - f64::from(m == b.map());
            let deaths = catalog.evaluate_map(m, v.dps, v.ehp, 0.5).deaths_per_hour;
            let danger = deaths * (1.6 - risk) * 0.35;
            let foreign = match catalog.links.company(m) {
                Some(c) if c != b.company() => 1.0 - 0.35 * (1.0 - risk),
                _ => 1.0,
            };
            let near = 0.75f64.powf(jumps);
            let worth =
                n * foreign * (1.0 - danger.min(0.9)) / (1.0 + 0.25 * crowd.max(0.0)) * near;
            (worth, -jumps)
        };
        let mut best: Option<((f64, f64), i64)> = None;
        for m in maps {
            let a = appeal(*m);
            if best.is_none_or(|b| a > b.0) {
                best = Some((a, *m));
            }
        }
        best.map_or(1, |b| b.1)
    }

    /// A quest on the pirate maps is played with up to three others: its clan first, then who is already there and who it knows.
    fn pirate_group(&mut self, i: usize, map: i64, now: f64) {
        let me = &self.bots[i];
        if !PIRATE_MAPS.contains(&map) || self.group_of(i).is_some() || !me.may("group") {
            return;
        }
        let fits = |o: &&crate::bot::Bot| {
            o.slot != i
                && o.online
                && (o.company() == me.company() || me.same_clan(o))
                && o.dead_until <= now
                && (o.level() - me.level()).abs() <= 6
                && self.group_of(o.slot).is_none()
                && matches!(o.goal, Some(Goal::Grinding | Goal::Quest))
                && o.catalog().can_enter(map, o.company(), o.level())
        };
        let mut all: Vec<(bool, bool, f64, usize)> = self
            .bots
            .iter()
            .filter(fits)
            .map(|o| {
                let known = me.memory.relation(o.name(), now);
                (!me.same_clan(o), o.map() != map, -known, o.slot)
            })
            .collect();
        if all.is_empty() {
            return;
        }
        all.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2)));
        let party: Vec<usize> = std::iter::once(i)
            .chain(all.iter().take(3).map(|o| o.3))
            .collect();
        let until = now + self.bots[i].r.uniform(40.0 * 60.0, 90.0 * 60.0);
        self.gather(i, &party, until);
        for o in &party[1..] {
            if self.group_of(*o) == self.group_of(i) {
                self.bots[*o].force("group", 0.9, until - now, json!({}), now);
            }
        }
        let names: Vec<&str> = party[1..].iter().map(|o| self.bots[*o].name()).collect();
        let fields = json!({"name": names.join(", ")});
        self.bots[i].event_at("group_invite", now, fields);
    }

    pub(super) fn quest_step(&mut self, i: usize, dt: f64) {
        if self.journey(i) {
            return;
        }
        let now = self.now;
        let b = &mut self.bots[i];
        let Some(o) = b.next_objective() else {
            b.plan.finished = true;
            return;
        };
        if b.plan.condition.as_ref() != Some(&o.condition) || !o.maps.contains(&b.map()) {
            self.quest_go(i, now);
            return;
        }
        match o.kind {
            QuestKind::Visit | QuestKind::Home => {
                let here = Some((o.condition, b.map()));
                if b.plan.visit != here {
                    b.plan.visit = here;
                    b.advance_quest(o.kind, 1, None);
                }
            }
            QuestKind::Pilots => self.farm(i, dt, None),
            _ => {
                let tip = b.plan.tip.clone();
                self.farm(i, dt, tip.as_deref());
            }
        }
    }
}
