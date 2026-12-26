//! Who an alien's reward goes to: the first to fire tags it, a group shares it, and an alien fought together is split by damage
//! (`world.tag_sharers`).

use crate::alien::AlienEntity;
use crate::msg::{Part, RewardDelta, SessionMsg, Ties};
use crate::state::MapState;
use lo_core::{EntityId, GameEvent, PlayerId, VictimKind};
use serde_json::Value;
use std::collections::HashMap;

/// The tag drops when its owner does not hit for this long.
const TAG_SEC: f64 = 15.0;

/// The panel's settings `tag` and `group_split`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShareRules {
    pub tag: bool,
    pub split: bool,
}

pub(crate) fn grouped(ties: &HashMap<PlayerId, Ties>, a: PlayerId, b: PlayerId) -> bool {
    let groups = ties.get(&a).zip(ties.get(&b));
    groups.is_some_and(|(a, b)| a.group != 0 && a.group == b.group)
}

impl MapState {
    pub(crate) fn same_group(&self, a: PlayerId, b: PlayerId) -> bool {
        grouped(&self.ties, a, b)
    }

    /// A pilot, or their P.E.T., hits an alien (`tag_alien`, `record_damage`).
    pub(crate) fn mark_alien(&mut self, target: EntityId, player: PlayerId, damage: i64, now: f64) {
        let split = self.share.split;
        // `is_helping`: the tag, the reward and the box are the helped player's
        let helped = self.helps.get(&player).copied();
        let helped = helped.filter(|h| self.aims.get(h).is_some_and(|a| a.0 == target));
        let player = helped.unwrap_or(player);
        let Some(a) = self.aliens.get_mut(&target) else {
            return;
        };
        if a.tag
            .is_none_or(|(who, at)| who == player || now - at > TAG_SEC)
        {
            a.tag = Some((player, now));
        }
        // what it really loses, except for an alien that loses nothing
        let had = (a.hp + a.shield).max(0);
        a.taken += damage.clamp(0, if a.unbreakable() { i64::MAX } else { had });
        let set = |k: &str| a.kind.data.get(k).is_some_and(lo_core::settings::truthy);
        let together =
            set("shared") || set("chest") || set("boss") || a.kind.tip.starts_with("wb_");
        if split && together && damage > 0 {
            match a.dealt.iter_mut().find(|d| d.0 == player) {
                Some(d) => d.1 += damage,
                None => a.dealt.push((player, damage)),
            }
        }
    }

    /// The pilot whose alien it is, while the tag holds.
    pub(crate) fn tagged_by(&self, a: &AlienEntity, now: f64) -> Option<PlayerId> {
        let tag = a
            .tag
            .filter(|(_, at)| self.share.tag && now - at <= TAG_SEC);
        tag.map(|t| t.0)
    }

    /// On the map, alive and not jumping away.
    fn present(&self, player: PlayerId) -> bool {
        self.ship(player).is_some_and(|s| s.alive && !s.stance.gone)
    }

    /// The reward and the quest count of an alien `killer` destroyed, to those they belong to.
    pub(crate) fn share_kill(
        &mut self,
        killer: PlayerId,
        dead: &AlienEntity,
        mut reward: RewardDelta,
        now: f64,
    ) {
        if let Some((_, data)) = &mut reward.alien {
            data["taken"] = dead.taken.into();
        }
        let victim = VictimKind::Alien {
            npc: dead
                .kind
                .data
                .get("npc_id")
                .and_then(Value::as_i64)
                .unwrap_or(0),
            name: dead.kind.name.clone(),
        };
        let mut parts: Vec<(PlayerId, Part)> = Vec::new();
        let mut dealt = dead.dealt.clone();
        dealt.retain(|(p, _)| self.present(*p));
        let name = &dead.kind.name;
        if dealt.len() > 1 {
            let total: i64 = dealt.iter().map(|d| d.1).sum();
            let most = dealt.iter().rev().max_by_key(|d| d.1).map(|d| d.0);
            for (p, n) in &dealt {
                let ratio = *n as f64 / total as f64;
                let part = Part {
                    share: 1,
                    own: *p == killer,
                    ratio,
                    cargo: Some(*p) == most,
                };
                parts.push((*p, part));
            }
            let shares: Vec<_> = dealt
                .iter()
                .map(|(p, n)| format!("h{} {}%", p.0, 100 * n / total))
                .collect();
            self.log(format!(
                "   {name}: reward split by damage ({})",
                shares.join(", ")
            ));
        } else {
            let tag = dead
                .tag
                .filter(|(_, at)| self.share.tag && now - at <= TAG_SEC);
            let tagger = tag
                .map(|t| t.0)
                .filter(|p| *p != killer && self.present(*p) && !self.same_group(*p, killer));
            if tagger.is_some() {
                self.log(format!(
                    "   {name} was tagged by someone else: the reward and quest are theirs"
                ));
            }
            let owner = tagger.unwrap_or(killer);
            let mates = self.ships.values().map(|s| s.player);
            let mut who: Vec<PlayerId> = mates
                .filter(|p| *p != owner && self.present(*p) && self.same_group(owner, *p))
                .collect();
            who.sort_unstable_by_key(|p| p.0);
            who.insert(0, owner);
            let share = who.len() as i64;
            parts.extend(who.into_iter().map(|p| {
                (
                    p,
                    Part {
                        share,
                        own: p == owner,
                        ratio: 1.0,
                        cargo: true,
                    },
                )
            }));
        }
        for (player, part) in parts {
            if part.own {
                self.events.push(GameEvent::Kill {
                    by: player,
                    victim: victim.clone(),
                    map: self.map_id,
                });
            }
            self.send_msg(
                player,
                SessionMsg::Reward(RewardDelta {
                    part,
                    ..reward.clone()
                }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AlienKind, Pos, ShipSnapshot, Weapon};
    use serde_json::json;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    /// Pilots 1 and 2 in a group, 3 alone, around one alien.
    fn map(
        rules: ShareRules,
        data: Value,
    ) -> (MapState, EntityId, Vec<UnboundedReceiver<SessionMsg>>) {
        let mut state = MapState::new(1);
        state.configure(1800.0, 250.0, 1000.0, 1150.0);
        state.share = rules;
        let mut out = Vec::new();
        for player in 1..=3 {
            let (tx, rx) = unbounded_channel();
            let ship = ShipSnapshot {
                player: PlayerId(player),
                name: format!("pilot{player}"),
                map: 1,
                pos: Pos::new(player as f64, 0.0),
                speed: 100.0,
                hp: 1000,
                shield: 1000,
                faction: 0,
            };
            state.join(ship, tx);
            let group = i64::from(player < 3);
            state.ties.insert(
                PlayerId(player),
                Ties {
                    group,
                    ..Ties::default()
                },
            );
            out.push(rx);
        }
        let kind = AlienKind {
            name: "Streuner".into(),
            hp: 1000,
            range: 500.0,
            period: 1.0,
            passive: true,
            data,
            ..AlienKind::default()
        };
        let alien = state.spawn_alien(kind, Pos::new(100.0, 0.0));
        (state, alien, out)
    }

    fn shoot(state: &mut MapState, player: u64, alien: EntityId, damage: i32, now: f64) {
        let weapon = Weapon {
            damage: damage.into(),
            range: 700.0,
            cooldown: 0.0,
            attack_type: 1,
        };
        state.attack(PlayerId(player), alien, &weapon, now);
    }

    fn parts(out: &mut [UnboundedReceiver<SessionMsg>]) -> Vec<Option<Part>> {
        let one = |rx: &mut UnboundedReceiver<SessionMsg>| {
            let mut part = None;
            while let Ok(m) = rx.try_recv() {
                if let SessionMsg::Reward(r) = m {
                    part = Some(r.part);
                }
            }
            part
        };
        out.iter_mut().map(one).collect()
    }

    #[test]
    fn a_group_divides_the_reward() {
        let (mut state, alien, mut out) = map(ShareRules::default(), json!({}));
        shoot(&mut state, 2, alien, 2000, 1.0);
        let parts = parts(&mut out);
        let part = |own| Part {
            share: 2,
            own,
            ratio: 1.0,
            cargo: true,
        };
        assert_eq!(parts, [Some(part(false)), Some(part(true)), None]);
    }

    #[test]
    fn the_first_to_fire_keeps_the_alien() {
        let rules = ShareRules {
            tag: true,
            split: false,
        };
        let (mut state, alien, mut out) = map(rules, json!({}));
        shoot(&mut state, 3, alien, 10, 1.0);
        shoot(&mut state, 1, alien, 2000, 2.0);
        assert_eq!(parts(&mut out), [None, None, Some(Part::default())]);
        // 15 s without a hit: whoever destroys it
        let (mut state, alien, mut out) = map(rules, json!({}));
        shoot(&mut state, 1, alien, 10, 1.0);
        shoot(&mut state, 3, alien, 2000, 20.0);
        assert_eq!(parts(&mut out), [None, None, Some(Part::default())]);
    }

    #[test]
    fn an_escort_fires_for_the_pilot_it_helps() {
        let rules = ShareRules {
            tag: true,
            split: false,
        };
        let (mut state, alien, mut out) = map(rules, json!({}));
        state.helps.insert(PlayerId(3), PlayerId(1));
        state.aims.insert(PlayerId(1), (alien, true));
        shoot(&mut state, 3, alien, 2000, 1.0);
        let got = parts(&mut out);
        assert!(got[0].is_some_and(|p| p.own) && got[2].is_none(), "{got:?}");
        // another alien than the player's target is its own
        let (mut state, alien, mut out) = map(rules, json!({}));
        state.helps.insert(PlayerId(3), PlayerId(1));
        shoot(&mut state, 3, alien, 2000, 1.0);
        assert_eq!(parts(&mut out), [None, None, Some(Part::default())]);
    }

    #[test]
    fn a_boss_is_split_by_damage() {
        let rules = ShareRules {
            tag: true,
            split: true,
        };
        let (mut state, alien, mut out) = map(rules, json!({"boss": true}));
        shoot(&mut state, 3, alien, 250, 1.0);
        shoot(&mut state, 1, alien, 750, 2.0);
        let parts = parts(&mut out);
        let part = |own, ratio, cargo| Part {
            share: 1,
            own,
            ratio,
            cargo,
        };
        assert_eq!(
            parts,
            [
                Some(part(true, 0.75, true)),
                None,
                Some(part(false, 0.25, false))
            ]
        );
    }
}
