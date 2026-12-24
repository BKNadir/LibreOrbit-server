//! Combat: a weapon damages an alien; at zero HP the alien dies and its reward is sent to the killer.

use crate::Pos;
use crate::state::MapState;
use lo_core::{EntityId, PlayerId};

/// The weapon used for one attack.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weapon {
    pub damage: i64,
    pub range: f64,
    /// Seconds before the same weapon can fire again.
    pub cooldown: f64,
    /// The protocol's attack type (`AttackTypeModule`: 0 rocket, 1 laser).
    pub attack_type: i32,
}

/// The outcome of an attack.
#[derive(Clone, Debug, PartialEq)]
pub enum AttackResult {
    /// The target lost `damage` HP but survives.
    Hit { damage: i64, hp_left: i64 },
    /// The target died; its reward went to the killer.
    Killed { damage: i64 },
    /// The target is out of the weapon's range.
    OutOfRange,
    /// The target does not exist (or is not an alien).
    NoTarget,
    /// The weapon is still cooling down.
    CoolingDown,
}

impl MapState {
    /// Applies one shot at an alien `target` (the player's ship is at `from`).
    pub fn attack(
        &mut self,
        player: PlayerId,
        target: EntityId,
        weapon: &Weapon,
        now: f64,
    ) -> AttackResult {
        let Some(ship_id) = self.ship_id_of(player) else {
            return AttackResult::NoTarget;
        };
        let Some(shooter_pos) = self.pos_of(player, now) else {
            return AttackResult::NoTarget;
        };
        if !self.cooldown_ready(player, weapon, now) {
            return AttackResult::CoolingDown;
        }
        // Attacking lifts the on-the-spot repair's protection (`world.end_invuln(force=True)`).
        self.end_protection(player);
        // Another player's ship (`player_combat.py`): its own attack path.
        if !self.aliens.contains_key(&target) && self.ships.contains_key(&target) {
            return self.attack_ship(player, target, weapon, now);
        }
        let Some(alien_pos) = self.aliens.get(&target).map(|a| a.pos(now)) else {
            return AttackResult::NoTarget;
        };
        if alien_pos.distance(shooter_pos) > weapon.range {
            if std::env::var_os("LO_DEBUG_NPCS").is_some() {
                eprintln!(
                    "out of range: ship {shooter_pos:?} alien {alien_pos:?} d={:.0}",
                    alien_pos.distance(shooter_pos)
                );
            }
            return AttackResult::OutOfRange;
        }
        // The player's weakness (Emperor Sibelon's damage capsules) lowers the laser and the rocket damage.
        let weak = self.ship(player).map_or(0.0, |s| s.effects.weakness(now));
        // `invulnerable_while_summons_live` (`world.guarded`): no damage while a helper it summoned lives.
        let guarded = self.aliens[&target]
            .kind
            .abilities
            .get("invulnerable_while_summons_live")
            .is_some_and(|v| v.as_bool().unwrap_or(true))
            && self.aliens[&target]
                .children
                .iter()
                .any(|c| self.aliens.get(c).is_some_and(|x| x.hp > 0));
        let damage = if guarded {
            0
        } else {
            ((weapon.damage.max(0) as f64) * (1.0 - weak).max(0.0)) as i64
        };
        let (target_hp, target_shield, absorb) = {
            let a = &self.aliens[&target];
            (a.hp, a.shield, a.kind.shield_absorb.clamp(0.0, 1.0))
        };
        let to_shield = if self.aliens[&target].kind.managed {
            0
        } else {
            (((damage as f64) * absorb).round() as i64).min(target_shield)
        };
        let shield_left = target_shield - to_shield;
        let hp_left = target_hp - (damage - to_shield);
        let hit = |victim_hp: i64, shield: i64| crate::msg::OutPacket {
            class: "AttackHitCommand",
            data: serde_json::json!({
                "attackType": {"_": "AttackTypeModule", "attackTypeValue": weapon.attack_type},
                "attackerId": ship_id.0,
                "victimId": target.0,
                "victimHitpoints": victim_hp,
                "victimShield": shield,
                "victimNanoHull": 0,
                "damage": damage,
                "skilled": true,
                "strike": false,
                "cannonType": 0,
            }),
        };
        // A managed object (the Spaceball) takes the hit but never loses HP or dies.
        if self.aliens[&target].kind.managed {
            let hp = self.aliens[&target].hp;
            let packet = hit(hp, 0);
            self.send_packets(player, vec![packet]);
            self.mark_fired(player, weapon, now);
            return AttackResult::Hit {
                damage,
                hp_left: hp,
            };
        }
        if hp_left > 0 {
            let mut reveal = false;
            if let Some(a) = self.aliens.get_mut(&target) {
                a.hp = hp_left;
                a.shield = shield_left;
                a.last_hit = now;
                // it answers the one who hit it (`npc_retaliating`)
                a.engaged = Some(player);
                // a hidden commando becomes visible when hit (`world.hit_npc`)
                if a.kind.hidden {
                    a.kind.hidden = false;
                    reveal = true;
                }
            }
            if reveal {
                self.reveal_alien(target);
            }
            self.send_packets(player, vec![hit(hp_left, shield_left)]);
            self.mark_fired(player, weapon, now);
            self.on_alien_hit(target, player, now);
            // the client's target follows the alien's values (`world.hit_npc`: `self.selection(n)`), unless it just
            // vanished (the selection was dropped instead)
            if self
                .aliens
                .get(&target)
                .is_some_and(|a| !a.ab.contains_key("hidden"))
            {
                self.announce_selection(target);
            }
            return AttackResult::Hit { damage, hp_left };
        }
        let Some(dead) = self.aliens.remove(&target) else {
            return AttackResult::NoTarget;
        };
        let dead_pos = dead.pos(now);
        // A fake Emperor (`uncounted`): no reward, no box, no respawn, no event — it only explodes (`world.kill`).
        let uncounted = dead.ab.contains_key("uncounted");
        self.mark_fired(player, weapon, now);
        if !uncounted {
            self.alien_spawn_on_death(&dead.kind, dead_pos, now);
        }
        self.alien_scatter_summons(&dead.children, &dead.kind.abilities, now);
        if !dead.summoned && !uncounted {
            self.schedule_respawn(target, &dead.kind, dead_pos, now);
        }
        if !uncounted {
            self.events.push(lo_core::GameEvent::Kill {
                by: player,
                victim: lo_core::VictimKind::Alien {
                    npc: dead
                        .kind
                        .data
                        .get("npc_id")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0),
                    name: dead.kind.name.clone(),
                },
                map: self.map_id,
            });
        }
        self.send_packets(
            player,
            vec![
                hit(0, 0),
                crate::msg::OutPacket {
                    class: "ShipDestroyedCommand",
                    data: serde_json::json!({"destroyedUserId": target.0, "explosionTypeId": 0}),
                },
                crate::msg::OutPacket {
                    class: "ShipRemoveCommand",
                    data: serde_json::json!({"userId": target.0}),
                },
                crate::msg::OutPacket {
                    class: "ShipDeselectionCommand",
                    data: serde_json::json!({}),
                },
            ],
        );
        self.forget_alien(target, player);
        self.alien_explode_on_death(target, &dead.kind, dead_pos, player, now);
        if uncounted {
            return AttackResult::Killed { damage };
        }
        let mut reward = dead.kind.reward.clone();
        let k = if dead.kind.reward_multiplier > 0.0 {
            dead.kind.reward_multiplier
        } else {
            1.0
        };
        if k != 1.0 {
            reward.credits = (reward.credits as f64 * k).round() as i64;
            reward.uridium = (reward.uridium as f64 * k).round() as i64;
            reward.experience = (reward.experience as f64 * k).round() as i64;
            reward.honor = (reward.honor as f64 * k).round() as i64;
        }
        reward.alien = Some((dead.kind.name.clone(), dead.kind.data.clone()));
        self.reward(player, reward);
        // the Infiltration system counts its commandos (`on_kill`)
        self.send_msg(player, crate::msg::SessionMsg::AlienKilled { id: target });
        AttackResult::Killed { damage }
    }

    /// A player's shot at another player's ship (`world.hero_laser` on a player target): damage to the victim,
    /// `AttackHitCommand` to both, the death of the victim and the kill event for the attacker.
    fn attack_ship(
        &mut self,
        player: PlayerId,
        target: EntityId,
        weapon: &Weapon,
        now: f64,
    ) -> AttackResult {
        let Some(ship_id) = self.ship_id_of(player) else {
            return AttackResult::NoTarget;
        };
        let Some(target_player) = self
            .ships
            .get(&target)
            .filter(|s| s.alive)
            .map(|s| s.player)
        else {
            return AttackResult::NoTarget;
        };
        if target_player == player {
            return AttackResult::NoTarget;
        }
        let Some(shooter_pos) = self.pos_of(player, now) else {
            return AttackResult::NoTarget;
        };
        let tpos = self.ships[&target].pos(now);
        if tpos.distance(shooter_pos) > weapon.range {
            return AttackResult::OutOfRange;
        }
        let weak = self.ship(player).map_or(0.0, |s| s.effects.weakness(now));
        let damage = ((weapon.damage.max(0) as f64) * (1.0 - weak).max(0.0)) as i64;
        let attacker_name = self
            .ships
            .get(&ship_id)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        self.mark_fired(player, weapon, now);
        let (died, hp, shield) = self.hit(
            target_player,
            damage,
            now,
            Some((ship_id, attacker_name)),
            0,
        );
        let packet = crate::msg::OutPacket {
            class: "AttackHitCommand",
            data: serde_json::json!({
                "attackType": {"_": "AttackTypeModule", "attackTypeValue": weapon.attack_type},
                "attackerId": ship_id.0,
                "victimId": target.0,
                "victimHitpoints": hp,
                "victimShield": shield,
                "victimNanoHull": 0,
                "damage": damage,
                "skilled": true,
                "strike": false,
                "cannonType": 0,
            }),
        };
        self.mirror(&[player, target_player], std::slice::from_ref(&packet));
        self.send_only(player, vec![packet.clone()]);
        self.send_only(target_player, vec![packet]);
        if died {
            let destroyed = crate::msg::OutPacket {
                class: "ShipDestroyedCommand",
                data: serde_json::json!({"destroyedUserId": target.0, "explosionTypeId": 0}),
            };
            self.mirror(&[player, target_player], std::slice::from_ref(&destroyed));
            self.send_only(target_player, vec![destroyed.clone()]);
            self.send_only(player, vec![destroyed]);
            self.events.push(lo_core::GameEvent::Kill {
                by: player,
                victim: lo_core::VictimKind::Player(target_player),
                map: self.map_id,
            });
        }
        AttackResult::Hit {
            damage,
            hp_left: hp,
        }
    }

    /// The aliens a ship can see.
    pub fn aliens_in_view(&self, player: PlayerId, now: f64) -> Vec<(EntityId, Pos, i64)> {
        let Some(p) = self.pos_of(player, now) else {
            return Vec::new();
        };
        self.aliens
            .values()
            .map(|a| (a.id, a.pos(now), a.hp))
            .filter(|(_, pos, _)| pos.distance(p) <= self.sight)
            .collect()
    }
}
