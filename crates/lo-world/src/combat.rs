//! Combat: a weapon damages an alien; at zero HP the alien dies and its reward is sent to the killer.

use crate::Pos;
use crate::state::MapState;
use lo_core::{EntityId, PlayerId};

/// `VisualModifierCommand`: the Insta-Shield.
const INVINCIBILITY: i64 = 33;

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

/// What the session's rules decided about a shot that hits; the map applies it (`world.hit_npc`, `player_combat._hit`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Blow {
    pub damage: i64,
    /// Damage to the shield alone, before the rest; what it takes away goes to the shooter (Shield Leech).
    pub shield: i64,
    /// `AttackTypeModule`: 0 rocket, 1 laser.
    pub attack_type: i32,
    /// A critical hit.
    pub strike: bool,
    /// The share the shield absorbs falls by this much (`shield_penetration`).
    pub pierce: f64,
    pub ammo: String,
    /// The shield does not count (SP-100X).
    pub hull_only: bool,
    /// An explosion's exact shares of the shield and the hull.
    pub split: Option<(i64, i64)>,
    /// Nidhogg's corrosion: this part more damage.
    pub more: f64,
    /// The particle cannon's kind, for its look.
    pub cannon: i64,
    /// The share of the drained shield that does not go to the shooter.
    pub lost: f64,
}

/// A living alien of the map.
#[derive(Clone, Debug, PartialEq)]
pub struct Near {
    pub id: EntityId,
    pub at: crate::Pos,
    pub data: serde_json::Value,
    pub friendly: bool,
    /// The alien type's key (`npc.json`).
    pub tip: String,
}

/// Another pilot's ship.
#[derive(Clone, Debug, PartialEq)]
pub struct NearShip {
    pub id: EntityId,
    pub player: PlayerId,
    pub at: crate::Pos,
    /// Hull and shield, with their maximums.
    pub health: [i64; 4],
}

/// What an area effect chooses from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Around {
    pub ship: crate::Pos,
    pub aliens: Vec<Near>,
    pub ships: Vec<NearShip>,
}

impl Around {
    pub fn within(&self, at: crate::Pos, radius: f64) -> Vec<&Near> {
        let near = self.aliens.iter();
        near.filter(|n| n.at.distance(at) <= radius).collect()
    }
}

/// A target as the shooter's rules need it.
#[derive(Clone, Debug, PartialEq)]
pub struct Aim {
    pub distance: f64,
    pub at: crate::Pos,
    pub name: String,
    /// The alien's row; `None` for a player's ship.
    pub data: Option<serde_json::Value>,
    pub faction: i32,
    /// A pilot's ship: what protects it.
    pub ship: Option<AimedShip>,
}

/// What `player_combat.attack_error` and the shots read from the attacked pilot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AimedShip {
    /// Jumping.
    pub gone: bool,
    pub cloaked: bool,
    /// In a safe zone and not fighting.
    pub protected: bool,
    pub immune: bool,
    pub clan: i64,
    pub evasion: f64,
    /// `laser_taken`: a ratio added to 1.
    pub laser_taken: f64,
    /// A bot's ship, and what it keeps off.
    pub shell: Option<crate::msg::Shell>,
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
    /// The target of `player`'s shot, `None` when it cannot be fired at any more.
    pub fn aim(&self, player: PlayerId, target: EntityId, now: f64) -> Option<Aim> {
        let from = self.pos_of(player, now)?;
        if !self.ship(player).is_some_and(|s| s.alive) {
            return None;
        }
        if let Some(a) = self.aliens.get(&target) {
            return (a.hp > 0 && !a.kind.friendly).then(|| Aim {
                distance: a.pos(now).distance(from),
                at: a.pos(now),
                name: a.kind.name.clone(),
                data: Some(a.kind.data.clone()),
                faction: 0,
                ship: None,
            });
        }
        let s = self.ships.get(&target)?;
        (s.alive && s.player != player && now >= s.jammed).then(|| Aim {
            distance: s.pos(now).distance(from),
            at: s.pos(now),
            name: s.name.clone(),
            data: None,
            faction: s.faction,
            ship: Some(AimedShip {
                gone: s.stance.gone,
                cloaked: s.stance.cloaked,
                protected: s.stance.peace.is_some() && !s.stance.fighting,
                immune: s.effects.invulnerable(now),
                clan: s.stance.clan,
                evasion: s.defense.evasion,
                laser_taken: s.defense.laser_taken,
                shell: s.defense.shell,
            }),
        })
    }

    pub fn shot_at(&self, target: EntityId) {
        if let Some(s) = self.ships.get(&target) {
            s.tell(crate::msg::SessionMsg::Pvp);
        }
    }

    /// A shot that hits -> (damage dealt, shield taken from the target).
    pub fn strike(
        &mut self,
        player: PlayerId,
        target: EntityId,
        blow: &Blow,
        now: f64,
    ) -> (i64, i64) {
        let mut blow = blow.clone();
        // some aliens take damage from their own ammo only (`ammo_only`)
        let refused = self.aliens.get(&target).is_some_and(|a| {
            let only = a.kind.data.get("ammo_only").and_then(|v| v.as_array());
            only.is_some_and(|l| !l.is_empty() && !l.iter().any(|x| x.as_str() == Some(&blow.ammo)))
        });
        if refused {
            blow.damage = 0;
            blow.shield = 0;
        }
        // Target Marker, an infection: the pilots' hits do more
        let marked = self.aliens.get(&target).map(|a| {
            (
                1.0 + a.effects.damage_bonus(now) + blow.more,
                a.effects.shield_damage(now),
            )
        });
        if marked.is_none() && blow.more > 0.0 {
            blow.damage = (blow.damage as f64 * (1.0 + blow.more)) as i64;
            blow.shield = (blow.shield as f64 * (1.0 + blow.more)) as i64;
        }
        if let Some((more, melt)) = marked.filter(|_| !blow.hull_only) {
            blow.damage = (blow.damage as f64 * more) as i64;
            blow.shield = (blow.shield as f64 * more) as i64;
            if let Some((sh, hull)) = blow.split.as_mut() {
                *sh = (*sh as f64 * more * melt) as i64;
                *hull = (*hull as f64 * more) as i64;
            }
        }
        let drained = self.drain_shield(player, target, &blow, now);
        let hp = |m: &MapState| m.aliens.get(&target).map(|a| a.hp + a.shield);
        if blow.damage <= 0 && !(refused && hp(self).is_some()) {
            return (drained, drained);
        }
        let weapon = Weapon {
            damage: blow.damage,
            range: f64::INFINITY,
            cooldown: 0.0,
            attack_type: blow.attack_type,
        };
        let dealt = match self.attack_with(player, target, &weapon, &blow, now) {
            AttackResult::Hit { damage, .. } | AttackResult::Killed { damage } => damage,
            _ => 0,
        };
        (drained + dealt, drained)
    }

    /// One living alien of the map.
    pub fn alien(&self, id: EntityId) -> Option<&crate::alien::AlienEntity> {
        self.aliens.get(&id)
    }

    /// `mine_npc` for each alien within the radius.
    pub fn bomb(&mut self, player: PlayerId, radius: f64, shield: f64, hp: f64, now: f64) {
        const MINE: i32 = 2;
        let Some(at) = self.pos_of(player, now) else {
            return;
        };
        let near: Vec<(EntityId, i64, i64)> = self
            .aliens
            .values()
            .filter(|a| a.hp > 0 && a.pos(now).distance(at) <= radius)
            .map(|a| {
                let max = |k: &str| a.kind.data.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
                let sh = (max("shield") * shield).min(a.shield as f64);
                (a.id, sh as i64, (max("hp") * hp) as i64)
            })
            .collect();
        for (id, sh, hull) in near {
            let blow = Blow {
                damage: sh + hull,
                attack_type: MINE,
                split: Some((sh, hull)),
                ..Default::default()
            };
            self.strike(player, id, &blow, now);
        }
    }

    /// The aliens that were after a ship forget it for a moment.
    fn daze(&mut self, player: PlayerId, sec: f64, now: f64) -> usize {
        let mut n = 0;
        for a in self.aliens.values_mut() {
            if a.engaged == Some(player) {
                a.engaged = None;
                a.next_shot = a.next_shot.max(now + sec);
                a.blocked = a.blocked.max(now + sec);
                n += 1;
            }
        }
        n
    }

    pub fn jammed(&self, id: EntityId, now: f64) -> bool {
        self.ships.get(&id).is_some_and(|s| now < s.jammed)
    }

    /// A bot's EMP: whoever aims at its ship loses it, and cannot aim at it again for `sec`.
    pub fn jam(&mut self, player: PlayerId, sec: f64, now: f64) {
        self.daze(player, sec, now);
        let Some(id) = self.ship_id_of(player) else {
            return;
        };
        if let Some(s) = self.ships.get_mut(&id) {
            s.jammed = now + sec;
        }
        for s in self.ships.values().filter(|s| s.player != player) {
            s.tell(crate::msg::SessionMsg::Deselect { id });
        }
    }

    pub fn emp(&mut self, player: PlayerId, sec: f64, now: f64) -> usize {
        let n = self.daze(player, sec, now);
        if let Some(id) = self.ship_id_of(player)
            && let Some(s) = self.ships.get_mut(&id)
        {
            s.effects.remove(Some("slow"), None);
            s.effects.remove(Some("speed_limit"), None);
        }
        n
    }

    pub fn provoke(&mut self, player: PlayerId, alien: EntityId) {
        if let Some(a) = self.aliens.get_mut(&alien)
            && a.engaged.is_none()
        {
            a.engaged = Some(player);
        }
    }

    /// `alien_cpu`: one called alien at a time; it hunts its caller and does not come back once destroyed.
    pub fn call_alien(
        &mut self,
        player: PlayerId,
        mut kind: crate::alien::AlienKind,
        angle: f64,
        limit: usize,
        (w, h): (f64, f64),
        now: f64,
    ) -> Result<(), &'static str> {
        const AWAY: f64 = 800.0;
        const EDGE: f64 = 600.0;
        let at = self.pos_of(player, now).ok_or("")?;
        if self
            .aliens
            .values()
            .any(|a| a.hp > 0 && a.ab.contains_key("cpu"))
        {
            return Err("msg_aliencpu_npc_already_exists");
        }
        if self.aliens.len() > limit {
            return Err("msg_aliencpu_npc_limit_reached");
        }
        kind.hunt = true;
        let x = (at.x + angle.cos() * AWAY).max(EDGE).min(w - EDGE);
        let y = (at.y + angle.sin() * AWAY).max(EDGE).min(h - EDGE);
        let id = self.spawn_alien(kind, crate::Pos::new(x.trunc(), y.trunc()));
        if let Some(a) = self.aliens.get_mut(&id) {
            a.kind.create["userId"] = serde_json::json!(id.0);
            a.summoned = true;
            a.ab.insert("cpu".into(), 1.0);
        }
        Ok(())
    }

    /// No damage: its helpers live (`world.guarded`), its escort protects it, or nothing can hurt it (Iceterion).
    pub(crate) fn guarded(&self, id: EntityId) -> bool {
        let Some(a) = self.aliens.get(&id) else {
            return false;
        };
        let by_helpers = a.kind.abilities.get("invulnerable_while_summons_live");
        a.guard
            || a.kind.data["invulnerable"] == true
            || by_helpers.is_some_and(|v| v.as_bool().unwrap_or(true))
                && a.children
                    .iter()
                    .any(|c| self.aliens.get(c).is_some_and(|x| x.hp > 0))
    }

    /// What its Guardians leave of the damage (`damage_reduction`).
    pub(crate) fn reduced(&self, id: EntityId, damage: i64) -> i64 {
        match self.aliens.get(&id).map_or(0.0, |a| a.reduce) {
            0.0 => damage,
            off => (damage as f64 * (1.0 - off).max(0.0)) as i64,
        }
    }

    /// The hull after a hit, not below the alien's floor (`hp_floor`); Plutus' tower loses nothing.
    pub(crate) fn floored(&self, id: EntityId, hp: i64) -> i64 {
        let kept = self.aliens.get(&id);
        if let Some(a) = kept.filter(|a| a.unbreakable()) {
            return a.hp;
        }
        hp.max(
            self.aliens
                .get(&id)
                .map_or(hp, |a| if a.floor > 0 { a.floor } else { hp }),
        )
    }

    /// A gate map starts empty; `wide`: it shows every alien, however far.
    pub fn open_gate(&mut self, wide: bool) {
        self.clear_population();
        self.wide = wide;
    }

    /// Every living alien: hull, place, and whether another one called it.
    pub fn living(&self, now: f64) -> Vec<crate::msg::Living> {
        let living = self.aliens.values().filter(|a| a.hp > 0);
        let row = |a: &crate::alien::AlienEntity| crate::msg::Living {
            id: a.id,
            hp: a.hp,
            shield: a.shield,
            taken: a.taken,
            last_hit: a.last_hit,
            engaged: a.engaged.is_some() || a.kind.hunt,
            at: a.pos(now),
            goal: a.goal.map_or(a.pos(now), |g| crate::Pos::new(g.0, g.1)),
            helper: a.ab.contains_key("helper"),
        };
        living.map(row).collect()
    }

    /// Plutus' radioactive field on a ship outside its circles.
    pub fn alien_hit(
        &mut self,
        player: PlayerId,
        alien: EntityId,
        amount: i64,
        (attack, asset): (i64, bool),
        now: f64,
    ) {
        let Some(id) = self.by_player.get(&player).copied() else {
            return;
        };
        let name = self.aliens.get(&alien).map(|a| a.kind.name.clone());
        let Some(ship) = self.ships.get_mut(&id).filter(|s| s.alive) else {
            return;
        };
        let d = &mut ship.defense;
        let kept = (d.npc_damage, d.wave_damage, d.hp_floor);
        if asset {
            (d.npc_damage, d.wave_damage, d.hp_floor) = (1.0, 1.0, 0);
        }
        let killer = name.map(|n| (alien, n));
        let (_, hp, shield) = self.hit(player, amount, now, killer, 1);
        if let Some(ship) = self.ships.get_mut(&id) {
            let d = &mut ship.defense;
            (d.npc_damage, d.wave_damage, d.hp_floor) = kept;
        }
        let packet = crate::msg::OutPacket {
            class: "AttackHitCommand",
            data: serde_json::json!({
                "attackType": {"_": "AttackTypeModule", "attackTypeValue": attack},
                "attackerId": alien.0, "victimId": id.0, "victimHitpoints": hp, "victimShield": shield,
                "victimNanoHull": 0, "damage": self.last_damage, "skilled": false, "strike": false,
                "cannonType": 0,
            }),
        };
        self.send_packets(player, vec![packet]);
    }

    /// A Clan Battle Station's weapon hits the ship: no panel multiplier, no Anti-AI, nothing goes back to a structure.
    pub fn station_hits_ship(
        &mut self,
        player: PlayerId,
        (station, name): (EntityId, String),
        amount: i64,
        attack: i64,
        now: f64,
    ) {
        let Some(id) = self.by_player.get(&player).copied() else {
            return;
        };
        let Some(ship) = self.ships.get_mut(&id).filter(|s| s.alive) else {
            return;
        };
        let d = &mut ship.defense;
        let kept = (
            d.npc_damage,
            d.wave_damage,
            d.hp_floor,
            d.mirror,
            d.absorb_hp,
        );
        (d.npc_damage, d.wave_damage, d.hp_floor) = (1.0, 1.0, 0);
        (d.mirror, d.absorb_hp) = (0.0, 0.0);
        let (died, hp, shield) = self.hit(player, amount, now, Some((station, name)), 1);
        let mut nano = 0;
        if let Some(ship) = self.ships.get_mut(&id) {
            let d = &mut ship.defense;
            nano = d.nano;
            (
                d.npc_damage,
                d.wave_damage,
                d.hp_floor,
                d.mirror,
                d.absorb_hp,
            ) = kept;
        }
        let mut packets = vec![crate::msg::OutPacket {
            class: "AttackHitCommand",
            data: serde_json::json!({
                "attackType": {"_": "AttackTypeModule", "attackTypeValue": attack},
                "attackerId": station.0, "victimId": id.0, "victimHitpoints": hp, "victimShield": shield,
                "victimNanoHull": nano, "damage": self.last_damage, "skilled": false, "strike": false, "cannonType": 0,
            }),
        }];
        if died {
            packets.push(crate::msg::OutPacket {
                class: "ShipDestroyedCommand",
                data: serde_json::json!({"destroyedUserId": id.0, "explosionTypeId": 0}),
            });
        }
        self.send_packets(player, packets);
    }

    /// `pet.station_hit`: the P.E.T.'s shield takes its share (`absorb`), its hull the rest.
    pub fn station_hits_pet(
        &mut self,
        player: PlayerId,
        station: EntityId,
        (amount, absorb): (i64, f64),
        attack: i64,
    ) {
        let Some(owner) = self.by_player.get(&player).copied() else {
            return;
        };
        let Some(pet) = self.pets.get_mut(&owner) else {
            return;
        };
        let amount = amount.max(0);
        let shield = pet.shield.min((amount as f64 * absorb) as i64);
        let hull = pet.hp.min(amount - shield);
        pet.shield -= shield;
        pet.hp -= hull;
        let (id, hp, left) = (pet.id, pet.hp, pet.shield);
        if shield + hull <= 0 {
            return;
        }
        let packet = crate::msg::OutPacket {
            class: "AttackHitCommand",
            data: serde_json::json!({
                "attackType": {"_": "AttackTypeModule", "attackTypeValue": attack},
                "attackerId": station.0, "victimId": id, "victimHitpoints": hp, "victimShield": left,
                "victimNanoHull": 0, "damage": shield + hull, "skilled": false, "strike": false, "cannonType": 0,
            }),
        };
        self.send_packets(player, vec![packet]);
        self.send_msg(
            player,
            crate::msg::SessionMsg::PetDamaged { hp, shield: left },
        );
        if hp <= 0 {
            self.pets.remove(&owner);
            self.send_msg(player, crate::msg::SessionMsg::PetDestroyed { id });
        }
    }

    /// The P.E.T.'s place.
    pub fn pet_at(&self, player: PlayerId, now: f64) -> Option<(i64, crate::Pos)> {
        let pet = self.pets.get(self.by_player.get(&player)?)?;
        let (x, y) = pet.mover.pos(now);
        Some((pet.id, crate::Pos::new(x, y)))
    }

    /// A wave alien; it stands still until `hold`.
    pub fn wave_alien(
        &mut self,
        kind: crate::alien::AlienKind,
        pos: crate::Pos,
        hold: f64,
        ambush: Option<(f64, u64)>,
    ) -> EntityId {
        let id = self.summon(kind, pos);
        if let Some(a) = self.aliens.get_mut(&id) {
            a.summoned = false;
            a.visitor = true;
            a.next_think = hold;
            a.ambush = ambush;
        }
        id
    }

    /// The mode's friendly ship, `None` when it is gone.
    pub fn set_ally(&mut self, id: Option<EntityId>) {
        self.ally = id;
    }

    /// `echoes.take_shot`: half of the shots near a mode's friendly ship go to it -> did this one?
    pub(crate) fn shot_at_ally(&mut self, alien: EntityId, player: PlayerId, now: f64) -> bool {
        let Some(ally) = self.ally.filter(|id| self.aliens.contains_key(id)) else {
            return false;
        };
        if self.rng.float() > 0.5 {
            return false;
        }
        let (Some(a), Some(friend)) = (self.aliens.get(&alien), self.aliens.get(&ally)) else {
            return false;
        };
        if a.pos(now).distance(friend.pos(now)) > self.fire_range(a) + 200.0 {
            return false;
        }
        let ship = self.ships.values().find(|s| s.player == player);
        let k = ship.map_or(1.0, |s| {
            if a.kind.hunt {
                s.defense.wave_damage
            } else {
                s.defense.npc_damage
            }
        });
        let (damage, period) = (a.kind.damage as f64, a.kind.period.max(0.1));
        let damage = (damage * self.rng.uniform(0.8, 1.0) * k) as i64;
        if let Some(a) = self.aliens.get_mut(&alien) {
            a.next_shot = now + period;
            a.firing = Some(player);
        }
        let Some(friend) = self.aliens.get_mut(&ally) else {
            return false;
        };
        let to_shield = friend.shield.min((damage as f64 * 0.7) as i64);
        friend.shield -= to_shield;
        friend.hp = (friend.hp - (damage - to_shield)).max(0);
        let (hp, shield) = (friend.hp, friend.shield);
        let out = |class, data| crate::msg::OutPacket { class, data };
        let mut packets = vec![
            out(
                "AttackLaserRunCommand",
                serde_json::json!({"attackerId": alien.0, "targetId": ally.0, "laserColor": 0,
                                   "isDiminishedBySkillShield": false, "skilledLaser": false, "visualType": 0}),
            ),
            out(
                "AttackHitCommand",
                serde_json::json!({"attackType": {"_": "AttackTypeModule", "attackTypeValue": 1}, "attackerId": alien.0,
                                   "victimId": ally.0, "victimHitpoints": hp, "victimShield": shield, "victimNanoHull": 0,
                                   "damage": damage, "skilled": false, "strike": false, "cannonType": 0}),
            ),
        ];
        if hp <= 0 {
            packets.push(out(
                "ShipDestroyedCommand",
                serde_json::json!({"destroyedUserId": ally.0, "explosionTypeId": 0}),
            ));
        }
        self.send_packets(player, packets);
        if hp <= 0 {
            self.ally = None;
            self.remove_alien(ally);
        }
        true
    }

    /// The run's hold on a wave alien: its protection, the shield's look, its hull's floor.
    pub fn tune_alien(&mut self, id: EntityId, tune: crate::msg::Tune, now: f64) {
        let Some(a) = self.aliens.get_mut(&id) else {
            return;
        };
        match tune {
            crate::msg::Tune::Guard(on) => a.guard = on,
            crate::msg::Tune::Floor(hp) => a.floor = hp,
            crate::msg::Tune::Reduce(off) => a.reduce = off,
            crate::msg::Tune::Hull(hp, shield) => (a.hp, a.shield) = (hp, shield),
            crate::msg::Tune::Hold(sec) => a.next_think = now + sec,
            crate::msg::Tune::Shield(on) => {
                let look = serde_json::json!({"userId": id.0, "modifier": INVINCIBILITY, "attribute": 0,
                                              "additionalAttribute": "", "count": i32::from(on), "activated": on});
                // whoever sees it later gets it with the ship
                let mut kept = look.clone();
                kept["_"] = "VisualModifierCommand".into();
                a.kind.create["modifier"] = if on {
                    serde_json::json!([kept])
                } else {
                    serde_json::json!([])
                };
                for p in self.alien_observers(id) {
                    let class = "VisualModifierCommand";
                    self.send_only(
                        p,
                        vec![crate::msg::OutPacket {
                            class,
                            data: look.clone(),
                        }],
                    );
                }
            }
        }
    }

    /// An alien of a mode or an event, with an id of the map.
    pub fn summon(&mut self, kind: crate::alien::AlienKind, pos: crate::Pos) -> EntityId {
        let id = self.spawn_alien(kind, crate::Pos::new(pos.x.trunc(), pos.y.trunc()));
        if let Some(a) = self.aliens.get_mut(&id) {
            a.kind.create["userId"] = serde_json::json!(id.0);
            a.summoned = true;
        }
        id
    }

    pub fn around(&self, player: PlayerId, now: f64) -> Around {
        let Some(ship) = self.pos_of(player, now) else {
            return Around::default();
        };
        let living = self.aliens.values().filter(|a| a.hp > 0);
        let aliens = living.map(|a| Near {
            id: a.id,
            at: a.pos(now),
            data: a.kind.data.clone(),
            friendly: a.kind.friendly,
            tip: a.kind.tip.clone(),
        });
        let others = self.ships.values();
        let others = others.filter(|s| s.alive && s.player != player);
        let ships = others.map(|s| NearShip {
            id: s.id,
            player: s.player,
            at: s.pos(now),
            health: [s.hp, s.max_hp, s.shield, s.max_shield],
        });
        Around {
            ship,
            aliens: aliens.collect(),
            ships: ships.collect(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn afflict(
        &mut self,
        player: PlayerId,
        alien: EntityId,
        kind: &str,
        sec: f64,
        value: serde_json::Value,
        source: &str,
        extra: serde_json::Map<String, serde_json::Value>,
        now: f64,
    ) {
        if let Some(a) = self.aliens.get_mut(&alien) {
            a.effects.add(kind, sec, value, Some(source), now, extra);
            if kind == "poison" {
                a.poisoner = Some(player);
            }
        }
    }

    pub fn cure(&mut self, alien: EntityId, source: &str) {
        if let Some(a) = self.aliens.get_mut(&alien) {
            a.effects.remove(None, Some(source));
        }
    }

    pub fn shield_off(&mut self, alien: EntityId, share: f64) -> i64 {
        let Some(a) = self.aliens.get_mut(&alien) else {
            return 0;
        };
        let taken = (a.shield as f64 * share) as i64;
        a.shield -= taken;
        self.announce_selection(alien);
        taken
    }

    pub fn shield_back(&mut self, alien: EntityId, amount: i64) {
        if let Some(a) = self.aliens.get_mut(&alien) {
            a.shield = (a.shield + amount).min(a.kind.shield.max(a.shield));
            self.announce_selection(alien);
        }
    }

    pub fn teleport(&mut self, player: PlayerId, to: crate::Pos) {
        if let Some(id) = self.ship_id_of(player)
            && let Some(s) = self.ships.get_mut(&id)
        {
            s.mover = crate::mover::Mover::new(to.x, to.y);
        }
    }

    pub fn draw_fire(&mut self, player: PlayerId, radius: f64, now: f64) {
        let Some(at) = self.pos_of(player, now) else {
            return;
        };
        for a in self.aliens.values_mut() {
            if a.hp > 0 && a.kind.damage > 0 && a.pos(now).distance(at) <= radius {
                a.engaged = Some(player);
                a.next_think = now;
            }
        }
    }

    pub fn set_vision(&mut self, player: PlayerId, factor: f64) {
        if let Some(id) = self.ship_id_of(player)
            && let Some(s) = self.ships.get_mut(&id)
        {
            s.vision = factor;
        }
    }

    /// Damage that goes back to an alien: Revenge, Prismatic Reflecting.
    pub(crate) fn answer(&mut self, player: PlayerId, alien: EntityId, damage: f64, now: f64) {
        let k = self.ship(player).map_or(1.0, |s| s.defense.player_damage);
        let blow = Blow {
            damage: (damage.trunc() * k) as i64,
            attack_type: 1,
            ..Default::default()
        };
        self.strike(player, alien, &blow, now);
    }

    pub fn let_go(&mut self, player: PlayerId) {
        for a in self.aliens.values_mut() {
            if a.engaged == Some(player) {
                a.engaged = None;
            }
        }
    }

    /// The shield-only part of a shot (SAB-50, CBO-100): it never touches the hull.
    fn drain_shield(&mut self, player: PlayerId, target: EntityId, blow: &Blow, now: f64) -> i64 {
        if blow.shield <= 0 {
            return 0;
        }
        let Some(ship_id) = self.ship_id_of(player) else {
            return 0;
        };
        let victim = self.ships.get(&target).map(|s| s.player);
        let (taken, hp, left) = if let Some(a) = self.aliens.get_mut(&target) {
            let taken = blow.shield.min(a.shield).max(0);
            a.shield -= taken;
            a.last_hit = now;
            a.engaged = Some(player);
            (taken, a.hp, a.shield)
        } else if let Some(s) = self.ships.get_mut(&target).filter(|s| s.alive) {
            let dmg = blow.shield as f64 * (1.0 + s.defense.damage_taken).max(0.0);
            let taken = if s.effects.invulnerable(now) {
                0
            } else {
                (dmg as i64).min(s.shield).max(0)
            };
            s.shield -= taken;
            let (hp, shield) = (s.hp, s.shield);
            s.tell(crate::msg::SessionMsg::Damaged { hp, shield });
            (taken, hp, shield)
        } else {
            return 0;
        };
        self.end_protection(player);
        let nano = self.ships.get(&target).map_or(0, |s| s.defense.nano);
        let packet = crate::msg::OutPacket {
            class: "AttackHitCommand",
            data: serde_json::json!({
                "attackType": {"_": "AttackTypeModule", "attackTypeValue": blow.attack_type},
                "attackerId": ship_id.0, "victimId": target.0, "victimHitpoints": hp, "victimShield": left,
                "victimNanoHull": nano, "damage": taken, "skilled": victim.is_none() && blow.attack_type == 1,
                "strike": victim.is_none() && blow.strike,
                "cannonType": 0,
            }),
        };
        if let Some(victim) = victim {
            self.mirror(&[player, victim], std::slice::from_ref(&packet));
            self.send_only(player, vec![packet.clone()]);
            self.send_only(victim, vec![packet]);
        } else {
            self.send_packets(player, vec![packet]);
            self.on_alien_hit(target, player, now);
            self.announce_selection(target);
        }
        taken
    }

    /// Applies one shot at an alien `target` (the player's ship is at `from`).
    pub fn attack(
        &mut self,
        player: PlayerId,
        target: EntityId,
        weapon: &Weapon,
        now: f64,
    ) -> AttackResult {
        let plain = Blow {
            attack_type: 1,
            ..Blow::default()
        };
        self.attack_with(player, target, weapon, &plain, now)
    }

    fn attack_with(
        &mut self,
        player: PlayerId,
        target: EntityId,
        weapon: &Weapon,
        blow: &Blow,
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
            return self.attack_ship(player, target, weapon, blow, now);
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
        let guarded = self.guarded(target);
        let damage = if guarded {
            0
        } else if let Some((shield, hull)) = blow.split {
            shield + hull
        } else {
            let damage = ((weapon.damage.max(0) as f64) * (1.0 - weak).max(0.0)) as i64;
            self.reduced(target, damage)
        };
        let (target_hp, target_shield, absorb) = {
            let a = &self.aliens[&target];
            (
                a.hp,
                a.shield,
                (a.kind.shield_absorb - blow.pierce).clamp(0.0, 1.0),
            )
        };
        let to_shield = if self.aliens[&target].kind.managed
            || self.aliens[&target].unbreakable()
            || blow.hull_only
            || damage == 0
        {
            0
        } else if let Some((shield, _)) = blow.split {
            shield.min(target_shield)
        } else {
            (((damage as f64) * absorb).round() as i64).min(target_shield)
        };
        // Weaken Shields: the shield melts faster, what passes to the hull stays the same
        let melt = self.aliens[&target].effects.shield_damage(now);
        let (damage, to_shield) = if melt > 1.0 && to_shield > 0 && blow.split.is_none() {
            let want = (to_shield as f64 * melt).round() as i64;
            let loss = want.min(target_shield);
            let taken = if loss >= want {
                to_shield
            } else {
                (loss as f64 / melt).round() as i64
            };
            (damage - taken + loss, loss)
        } else {
            (damage, to_shield)
        };
        let shield_left = target_shield - to_shield;
        let hp_left = self.floored(target, target_hp - (damage - to_shield));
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
                "skilled": blow.attack_type == 1,
                "strike": blow.strike,
                "cannonType": blow.cannon,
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
        self.mark_alien(target, player, damage, now);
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
            self.event_kill(&dead, dead_pos, player, now);
        }
        self.alien_scatter_summons(&dead.children, &dead.kind.abilities, now);
        if !dead.summoned && !uncounted {
            self.schedule_respawn(target, &dead.kind, dead_pos, now);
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
        reward.alien = Some((dead.kind.name.clone(), dead.kind.tagged()));
        reward.at = Some(dead.pos(now));
        self.share_kill(player, &dead, reward, now);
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
        blow: &Blow,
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
        self.pierce = blow.pierce;
        let (died, hp, shield) = self.hit(
            target_player,
            damage,
            now,
            Some((ship_id, attacker_name)),
            0,
        );
        self.pierce = 0.0;
        let damage = self.last_damage;
        let nano = self.ships.get(&target).map_or(0, |s| s.defense.nano);
        let packet = crate::msg::OutPacket {
            class: "AttackHitCommand",
            data: serde_json::json!({
                "attackType": {"_": "AttackTypeModule", "attackTypeValue": weapon.attack_type},
                "attackerId": ship_id.0,
                "victimId": target.0,
                "victimHitpoints": hp,
                "victimShield": shield,
                "victimNanoHull": nano,
                "damage": damage,
                "skilled": false,
                "strike": false,
                "cannonType": blow.cannon,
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
            self.player_killed(player, target);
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
