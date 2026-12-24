//! The game events bus (`GameEvent` → progression systems).
//!
//! A map never calls a quest or an achievement: it emits [`GameEvent`]s; the player's session runs every
//! [`Progression`] subscriber in order (quests → achievements → passes → event points → tips), so one task only
//! ever writes the profile.

use crate::ranks;
use lo_core::GameEvent;
use lo_save::Profile;
use serde_json::{Map, Value, json};

/// A message to send after a progression step (notices may be deferred until the "ready" bundle).
pub type Msg = (String, Value);

/// One progression system subscribed to the bus.
pub trait Progression: Send {
    fn on_event(
        &mut self,
        ev: &GameEvent,
        p: &mut Profile,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg>;
}

/// The ordered subscribers.
#[derive(Default)]
pub struct Bus {
    subscribers: Vec<Box<dyn Progression>>,
}

impl Bus {
    /// A bus with the rank counters; the session runs the quests, Passes and achievements itself.
    pub fn with_counters() -> Bus {
        let mut bus = Bus::default();
        bus.add(Box::new(Counters));
        bus
    }

    pub fn add(&mut self, s: Box<dyn Progression>) {
        self.subscribers.push(s);
    }

    pub fn len(&self) -> usize {
        self.subscribers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.subscribers.is_empty()
    }

    /// Runs every subscriber in order and returns the messages to send.
    pub fn apply(
        &mut self,
        ev: &GameEvent,
        p: &mut Profile,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let mut out = Vec::new();
        for s in &mut self.subscribers {
            out.extend(s.on_event(ev, p, now, log));
        }
        out
    }
}

/// The rank counters (`ranks.event`): kills by alien kind, player kills, deaths.
pub struct Counters;

impl Progression for Counters {
    fn on_event(
        &mut self,
        ev: &GameEvent,
        p: &mut Profile,
        _now: f64,
        _log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let mut kw = Map::new();
        match ev {
            GameEvent::Kill {
                victim: lo_core::VictimKind::Alien { npc, .. },
                ..
            } => {
                kw.insert("avatar".into(), json!("NPC"));
                kw.insert("npc".into(), json!(npc));
                ranks::event(p, "kill", &kw);
            }
            GameEvent::Kill {
                victim: lo_core::VictimKind::Player(_),
                ..
            } => {
                kw.insert("avatar".into(), json!("PLAYER"));
                ranks::event(p, "kill", &kw);
            }
            GameEvent::Died { by, .. } => {
                // `ranks.event`'s reason: radiation, an enemy (player or alien) or anything else.
                let reason = match by {
                    Some(lo_core::KillerKind::Radiation) => "RADIATION",
                    Some(lo_core::KillerKind::Player(_)) => "PLAYER",
                    Some(lo_core::KillerKind::Alien(_)) => "NPC",
                    _ => "MISC",
                };
                kw.insert("avatar".into(), json!("PLAYER"));
                kw.insert("reason".into(), json!(reason));
                ranks::event(p, "death", &kw);
            }
            GameEvent::QuestCompleted { .. } => {
                ranks::event(p, "quest", &kw);
            }
            _ => {}
        }
        Vec::new()
    }
}

/// The event name the other progression systems use for a [`GameEvent`] (`game.py`'s `ach_event`/`quest_event`).
pub fn kind(ev: &GameEvent) -> &'static str {
    match ev {
        GameEvent::Kill { .. } => "kill",
        GameEvent::BoxCollected { .. } => "box",
        GameEvent::OreMined { .. } => "loot",
        GameEvent::PortalUsed { .. } => "jump",
        GameEvent::Died { .. } => "death",
        GameEvent::ItemBought { .. } => "buy",
        GameEvent::PlayTime { .. } => "minute",
        GameEvent::Damage { .. } => "damage",
        GameEvent::QuestCompleted { .. } => "quest",
    }
}

/// The event name and arguments the quest engine reads (`game.py`'s `quest_event(kind, **kw)`).
pub fn event_kw(ev: &GameEvent) -> (&'static str, Map<String, Value>) {
    let mut kw = Map::new();
    let kind = match ev {
        GameEvent::Kill { victim, map, .. } => {
            kw.insert("map".into(), json!(map));
            match victim {
                lo_core::VictimKind::Alien { npc, name } => {
                    kw.insert("avatar".into(), json!("NPC"));
                    kw.insert("name".into(), json!(name));
                    kw.insert("npc".into(), json!(npc));
                }
                lo_core::VictimKind::Player(_) => {
                    kw.insert("avatar".into(), json!("PLAYER"));
                }
                lo_core::VictimKind::Pet(_) => {
                    kw.insert("avatar".into(), json!("PET"));
                }
                lo_core::VictimKind::Station => {
                    kw.insert("avatar".into(), json!("STATION"));
                }
            }
            "kill"
        }
        GameEvent::BoxCollected { kind, .. } => {
            if let lo_core::BoxKind::Event(e) = kind {
                kw.insert("tip".into(), json!(e));
            }
            "box"
        }
        GameEvent::OreMined { ore, amount, .. } => {
            let loot = match ore {
                lo_core::OreKind::Ore(name) => name.clone(),
                lo_core::OreKind::Palladium => "ore_palladium".to_string(),
            };
            kw.insert("loot".into(), json!(loot));
            kw.insert("amount".into(), json!(amount));
            "loot"
        }
        GameEvent::PortalUsed { to, .. } => {
            kw.insert("map".into(), json!(to));
            "jump"
        }
        GameEvent::Died { by, .. } => {
            let reason = match by {
                Some(lo_core::KillerKind::Radiation) => "RADIATION",
                Some(lo_core::KillerKind::Player(_)) => "PLAYER",
                Some(_) => "NPC",
                None => "MISC",
            };
            kw.insert("reason".into(), json!(reason));
            "death"
        }
        GameEvent::ItemBought { item, .. } => {
            kw.insert("loot".into(), json!(item));
            "buy"
        }
        GameEvent::PlayTime { seconds, .. } => {
            kw.insert("seconds".into(), json!(seconds));
            "minute"
        }
        GameEvent::Damage { damage, .. } => {
            kw.insert("count".into(), json!(damage));
            "damage"
        }
        GameEvent::QuestCompleted { quest, .. } => {
            kw.insert("id".into(), json!(quest));
            "quest"
        }
    };
    (kind, kw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lo_core::{PlayerId, VictimKind};
    use serde_json::json;

    #[test]
    fn a_kill_increments_the_rank_counters() {
        let mut p = Profile::from_value(
            std::path::PathBuf::from("/tmp/progression-test.json"),
            json!({"pilot": {}, "ship": {}, "position": {}}),
        );
        let mut bus = Bus::with_counters();
        bus.apply(
            &GameEvent::Kill {
                by: PlayerId(1),
                victim: VictimKind::Alien {
                    npc: 1,
                    name: "Streuner".into(),
                },
                map: 1,
            },
            &mut p,
            0.0,
            &|_| {},
        );
        bus.apply(
            &GameEvent::Kill {
                by: PlayerId(1),
                victim: VictimKind::Alien {
                    npc: 1,
                    name: "Streuner".into(),
                },
                map: 1,
            },
            &mut p,
            0.0,
            &|_| {},
        );
        assert_eq!(p.d["counters"]["npc"]["1"], json!(2));
    }

    #[test]
    fn deaths_are_counted_by_reason() {
        let mut p = Profile::from_value(
            std::path::PathBuf::from("/tmp/progression-test3.json"),
            json!({"pilot": {}, "ship": {}, "position": {}}),
        );
        let mut bus = Bus::with_counters();
        bus.apply(
            &GameEvent::Died {
                player: PlayerId(1),
                by: Some(lo_core::KillerKind::Radiation),
            },
            &mut p,
            0.0,
            &|_| {},
        );
        bus.apply(
            &GameEvent::Died {
                player: PlayerId(1),
                by: Some(lo_core::KillerKind::Alien("Streuner".into())),
            },
            &mut p,
            0.0,
            &|_| {},
        );
        assert_eq!(p.d["counters"]["death_by_radiation"], json!(1));
        assert_eq!(p.d["counters"]["death_by_enemy"], json!(1));
        assert_eq!(p.d["counters"]["death_other"], json!(0));
    }

    #[test]
    fn subscribers_run_in_order() {
        struct Push(&'static str);
        impl Progression for Push {
            fn on_event(
                &mut self,
                _e: &GameEvent,
                _p: &mut Profile,
                _n: f64,
                _l: &dyn Fn(&str),
            ) -> Vec<Msg> {
                vec![(self.0.to_string(), json!(null))]
            }
        }
        let mut bus = Bus::default();
        bus.add(Box::new(Push("a")));
        bus.add(Box::new(Push("b")));
        let mut p = Profile::from_value(
            std::path::PathBuf::from("/tmp/progression-test2.json"),
            json!({"pilot": {}, "ship": {}, "position": {}}),
        );
        let out = bus.apply(
            &GameEvent::PlayTime {
                player: PlayerId(1),
                seconds: 1,
            },
            &mut p,
            0.0,
            &|_| {},
        );
        assert_eq!(
            out.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(),
            vec!["a", "b"]
        );
    }
}
