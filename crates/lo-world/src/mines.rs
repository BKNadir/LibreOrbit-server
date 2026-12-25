//! The mines pilots lay (`combat_items.place_mine`, `mine_tick`, `explode`, `mine_npc`, `mine_hero`) and the status effects of the ships.

use crate::Pos;
use crate::combat::Blow;
use crate::mover::Mover;
use crate::msg::{OutPacket, SessionMsg};
use crate::state::MapState;
use lo_core::{EntityId, PlayerId};
use serde_json::{Value, json};

const MINE: i32 = 2;
const LURE_SEC: f64 = 2.0;
const BAIT_REACHED: f64 = 100.0;

/// What a session asks for: the pilot's bonuses are already in `damage` and `radius`.
#[derive(Clone, Debug)]
pub struct MineOrder {
    pub player: PlayerId,
    pub hash: String,
    pub loot: String,
    /// The type's row in `items.json` and the rules common to all mines.
    pub cfg: Value,
    pub rule: Value,
    pub damage: f64,
    pub radius: f64,
    /// The pilot's own mines hurt him too.
    pub own: bool,
    /// The looks of Explosives and Detonation II at their last level.
    pub looks: (bool, bool),
}

#[derive(Clone, Debug)]
pub struct LaidMine {
    pub order: MineOrder,
    pub at: Pos,
    pub armed_at: f64,
    pub end_time: f64,
}

fn num(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or(0.0)
}

fn removed(hash: &str) -> OutPacket {
    OutPacket {
        class: "RemoveMineCommand",
        data: json!({ "hash": hash }),
    }
}

impl MineOrder {
    fn time(&self, k: &str) -> f64 {
        let own = self.cfg[k].as_f64();
        own.unwrap_or_else(|| num(&self.rule, k))
    }

    /// `AddMineCommand`.
    pub fn shown(&self, at: Pos) -> Value {
        json!({"hash": self.hash, "x": at.x as i64, "y": at.y as i64, "typeId": self.cfg["tip"],
               "maxSkill1": self.looks.0, "maxSkill5b": self.looks.1})
    }
}

impl MapState {
    /// `place_mine`: not on another of the same type, not beyond the map's limit.
    pub fn lay_mine(&mut self, order: MineOrder, now: f64) -> Result<Pos, &'static str> {
        let at = self.pos_of(order.player, now).ok_or("")?;
        let gap = num(&order.rule, "stack_distance");
        let near = |m: &&LaidMine| m.order.loot == order.loot && m.at.distance(at) < gap;
        if self.laid.iter().any(|m| near(&m)) {
            return Err("msg_no_mine_stacking");
        }
        if self.laid.len() as f64 >= num(&order.rule, "map_limit") {
            return Err("msg_map_too_many_mine");
        }
        self.laid.push(LaidMine {
            at,
            armed_at: now + order.time("arm_sec"),
            end_time: now + order.time("lifetime_sec"),
            order,
        });
        Ok(at)
    }

    /// `alien_mine`: it goes off near any ship, and has no effect on aliens.
    pub fn lay_alien_mine(&mut self, mut order: MineOrder, at: Pos, limit: usize, now: f64) {
        let owner = order.player;
        if self.laid.iter().filter(|m| m.order.player == owner).count() >= limit {
            return;
        }
        self.mine_seq += 1;
        order.hash = format!("U{}_{}", owner.0, self.mine_seq);
        order.rule["npc_adaptation"] = json!(false);
        let at = Pos::new(at.x.trunc(), at.y.trunc());
        self.broadcast_packets(vec![OutPacket {
            class: "AddMineCommand",
            data: order.shown(at),
        }]);
        self.laid.push(LaidMine {
            at,
            armed_at: now + order.time("arm_sec"),
            end_time: now + order.time("lifetime_sec"),
            order,
        });
    }

    /// The standing mines, for a ship that enters.
    pub(crate) fn show_mines(&self, ship: EntityId) {
        if let Some(s) = self.ships.get(&ship).filter(|_| !self.laid.is_empty()) {
            let shown = |m: &LaidMine| OutPacket {
                class: "AddMineCommand",
                data: m.order.shown(m.at),
            };
            s.tell(SessionMsg::Packets(self.laid.iter().map(shown).collect()));
        }
    }

    /// A pilot's mines go with him.
    pub(crate) fn drop_mines_of(&mut self, player: PlayerId) {
        let (gone, kept) = std::mem::take(&mut self.laid)
            .into_iter()
            .partition(|m: &LaidMine| m.order.player == player);
        self.laid = kept;
        self.broadcast_packets(gone.iter().map(|m| removed(&m.order.hash)).collect());
    }

    /// The ships this mine works on.
    fn mine_targets(&self, m: &LaidMine, reach: f64, now: f64) -> Vec<PlayerId> {
        self.ships
            .values()
            .filter(|s| s.alive && !s.stance.safe() && (s.player != m.order.player || m.order.own))
            .filter(|s| s.pos(now).distance(m.at) <= reach)
            .map(|s| s.player)
            .collect()
    }

    fn mined_aliens(&self, m: &LaidMine, reach: f64, now: f64) -> Vec<EntityId> {
        if m.order.rule["npc_adaptation"].as_bool() != Some(true) {
            return Vec::new();
        }
        self.aliens
            .values()
            .filter(|a| a.hp > 0 && a.pos(now).distance(m.at) <= reach)
            .map(|a| a.id)
            .collect()
    }

    /// `mine_tick`.
    pub(crate) fn mines_step(&mut self, now: f64) {
        let (over, kept) = std::mem::take(&mut self.laid)
            .into_iter()
            .partition(|m: &LaidMine| now >= m.end_time);
        self.laid = kept;
        self.broadcast_packets(over.iter().map(|m| removed(&m.order.hash)).collect());
        let live: Vec<LaidMine> = self
            .laid
            .iter()
            .filter(|m| now >= m.armed_at && m.order.cfg.get("bait").is_none())
            .cloned()
            .collect();
        for m in live {
            let trigger = num(&m.order.rule, "trigger");
            let proof = |p: &PlayerId| self.ship(*p).is_some_and(|s| s.defense.mine_proof);
            let ship = self
                .mine_targets(&m, trigger, now)
                .iter()
                .any(|p| !proof(p));
            if ship || !self.mined_aliens(&m, trigger, now).is_empty() {
                self.explode_mine(&m, now);
            }
        }
    }

    /// `lure_tick`: the aliens a bait is made for come to the nearest one while they are not fighting.
    pub fn lure_step(&mut self, now: f64) {
        if now < self.next_lure {
            return;
        }
        self.next_lure = now + LURE_SEC;
        let live = |m: &&LaidMine| m.order.cfg["bait"].is_array() && m.armed_at <= now;
        let baits: Vec<&LaidMine> = self.laid.iter().filter(live).collect();
        if baits.is_empty() {
            return;
        }
        let mut called = Vec::new();
        for a in self.aliens.values() {
            if a.hp <= 0 || a.engaged.is_some() || a.kind.speed <= 0.0 {
                continue;
            }
            let at = a.pos(now);
            let likes = |m: &LaidMine| {
                let mut names = m.order.cfg["bait"].as_array().into_iter().flatten();
                names.any(|n| n.as_str().is_some_and(|n| a.kind.name.contains(n)))
            };
            let near = baits
                .iter()
                .filter(|m| likes(m) && m.at.distance(at) <= num(&m.order.cfg, "radius"))
                .min_by(|x, y| x.at.distance(at).total_cmp(&y.at.distance(at)));
            if let Some(m) = near.filter(|m| m.at.distance(at) >= BAIT_REACHED) {
                called.push((a.id, m.at, a.kind.speed * a.effects.speed_factor(now)));
            }
        }
        for (id, to, speed) in called {
            let ms = self.move_alien(id, to, speed, now).unwrap_or(0);
            if let Some(a) = self.aliens.get_mut(&id) {
                a.next_think = now + ms as f64 / 1000.0;
            }
        }
    }

    fn explode_mine(&mut self, m: &LaidMine, now: f64) {
        self.laid.retain(|x| x.order.hash != m.order.hash);
        self.broadcast_packets(vec![OutPacket {
            class: "LegacyModule",
            data: json!({"message": format!("0|n|MIN|{}", m.order.hash)}),
        }]);
        if let Some(s) = self.ship(m.order.player) {
            s.tell(SessionMsg::Log(format!(
                "   mine exploded: {}",
                m.order.loot
            )));
        }
        for id in self.mined_aliens(m, m.order.radius, now) {
            self.mine_alien(id, m, now);
        }
        for p in self.mine_targets(m, m.order.radius, now) {
            self.mine_ship(p, m, now);
        }
    }

    /// `mine_npc`.
    fn mine_alien(&mut self, id: EntityId, m: &LaidMine, now: f64) {
        let (cfg, f, player) = (&m.order.cfg, m.order.damage, m.order.player);
        let Some(a) = self.alien(id) else {
            return;
        };
        let max = |k: &str| num(&a.kind.data, k);
        let mut sh = (max("shield") * num(cfg, "shield") * f).min(a.shield as f64);
        let mut hp = max("hp") * num(cfg, "hp") * f;
        if cfg["damage_type"] == "standard" {
            sh = (hp * a.kind.shield_absorb).trunc().min(a.shield as f64);
            hp = ((a.hp - 1).max(0) as f64).min(hp - sh); // alone it does not destroy a ship
        }
        let (sh, hp) = (sh as i64, hp as i64);
        if sh > 0 || hp > 0 {
            let blow = Blow {
                damage: sh + hp,
                attack_type: MINE,
                split: Some((sh, hp)),
                ..Default::default()
            };
            self.strike(player, id, &blow, now);
        }
        let source = Some(m.order.loot.as_str());
        let slow = &cfg["slow"];
        let ill = &cfg["infection"];
        let mut held = Vec::new();
        if slow.is_array() {
            held.push(("slow", slow[1].as_f64(), slow[0].clone()));
        }
        if ill.is_object() {
            held.push(("slow", ill["sec"].as_f64(), ill["slow"].clone()));
            let bonus = ill["damage_bonus"].clone();
            held.push(("damage_bonus", ill["sec"].as_f64(), bonus));
        }
        if self.alien(id).is_none() || held.is_empty() {
            return;
        }
        for (kind, sec, v) in held {
            self.apply_effect(None, Some(id), kind, sec.unwrap_or(0.0), v, source, now);
        }
        self.provoke(player, id);
    }

    /// `mine_hero`.
    fn mine_ship(&mut self, player: PlayerId, m: &LaidMine, now: f64) {
        let (cfg, f) = (&m.order.cfg, m.order.damage);
        let Some(id) = self.ship_id_of(player) else {
            return;
        };
        let Some(s) = self.ships.get_mut(&id) else {
            return;
        };
        let d = &s.defense;
        let hull = s.hp;
        let standard = cfg["damage_type"] == "standard";
        let mut sh = ((d.max_shield as f64 * num(cfg, "shield") * f) as i64).min(s.shield);
        let mut hp = (d.max_hp as f64 * num(cfg, "hp") * f) as i64;
        if standard {
            sh = ((hp as f64 * d.absorb) as i64).min(s.shield);
            hp = (hp - sh).max(0);
        } else if cfg["damage_type"] == "direct" {
            hp = (d.base_hp as f64 * num(cfg, "hp") * f) as i64;
        }
        if s.effects.invulnerable(now) {
            (sh, hp) = (0, 0);
        }
        if cfg["emp"] == true {
            s.tell(SessionMsg::Uncloak);
        }
        if let Some(sec) = cfg["slow"][1].as_f64() {
            let source = Some(m.order.loot.as_str());
            let v = cfg["slow"][0].clone();
            s.effects
                .add("slow", sec, v, source, now, Default::default());
        }
        let ill = cfg["infection"]["sec"].as_f64();
        let ill = ill.map(|sec| SessionMsg::Infected {
            sec,
            source: m.order.loot.clone(),
        });
        if sh == 0 && hp == 0 {
            if let Some(ill) = ill {
                s.tell(ill);
            }
            return;
        }
        // the nano hull melts after the shield, before the hull
        let from_nano = s.defense.nano.min(hp).max(0);
        let mut new = hull - (hp - from_nano);
        if standard {
            new = new.max(hull.min(1));
        }
        let new = new.max(0);
        let hp = from_nano + hull - new;
        s.hp = new;
        s.shield -= sh;
        if from_nano > 0 {
            s.defense.nano -= from_nano;
            s.tell(SessionMsg::Nano(s.defense.nano));
        }
        s.tell(SessionMsg::Log(format!(
            "   mine hit the player: {}",
            sh + hp
        )));
        let owner = self
            .ship_id_of(m.order.player)
            .map_or(m.order.player.0, |o| o.0);
        let s = &self.ships[&id];
        let (left, shield) = (s.hp, s.shield);
        let hit = OutPacket {
            class: "AttackHitCommand",
            data: json!({"attackType": {"_": "AttackTypeModule", "attackTypeValue": MINE}, "attackerId": owner, "victimId": id.0,
                         "victimHitpoints": left, "victimShield": shield, "victimNanoHull": s.defense.nano, "damage": sh + hp,
                         "skilled": false, "strike": false, "cannonType": 0}),
        };
        if left > 0 {
            s.tell(SessionMsg::Damaged { hp: left, shield });
            self.send_packets(player, vec![hit]);
            if let (Some(ill), Some(s)) = (ill, self.ships.get(&id)) {
                s.tell(ill);
            }
            return;
        }
        let gone = OutPacket {
            class: "ShipDestroyedCommand",
            data: json!({"destroyedUserId": id.0, "explosionTypeId": 0}),
        };
        self.send_packets(player, vec![hit, gone]);
        self.ship_dies(player, id, now, None, 4);
    }

    /// The sessions learn when an effect began or ended: bonuses, speed and looks are theirs.
    pub(crate) fn effects_step(&mut self, now: f64) {
        for s in self.ships.values_mut() {
            s.effects.expired(now);
            if s.effects != s.effects_told {
                s.effects_told = s.effects.clone();
                s.tell(SessionMsg::Effects(s.effects.clone()));
            }
        }
    }

    /// While an effect holds the ship a flight only waits -> where the ship goes now, and whether it is held.
    pub(crate) fn hold_flight(
        &mut self,
        id: EntityId,
        to: Pos,
        speed: f64,
        now: f64,
    ) -> (Pos, bool) {
        let Some(s) = self.ships.get_mut(&id) else {
            return (to, false);
        };
        s.resume = None;
        if speed > 0.0 {
            return (to, false);
        }
        let at = s.pos(now);
        s.resume = Some(to);
        s.mover = Mover::new(at.x, at.y);
        (at, true)
    }

    /// `respeed_flight`.
    pub fn set_speed(&mut self, player: PlayerId, speed: f64, now: f64) {
        let Some(id) = self.ship_id_of(player) else {
            return;
        };
        let Some(s) = self.ships.get_mut(&id) else {
            return;
        };
        if s.speed == speed {
            return;
        }
        s.speed = speed;
        let flying = (s.mover.t1 > now).then(|| Pos::new(s.mover.x1, s.mover.y1));
        let Some(to) = flying.or(s.resume).filter(|_| s.alive) else {
            return;
        };
        let (to, held) = self.hold_flight(id, to, speed, now);
        let ms = match self.ships.get_mut(&id) {
            Some(s) if !held => s.mover.go(to.x, to.y, speed, now, None),
            _ => 0,
        };
        let packet = OutPacket {
            class: "MoveCommand",
            data: json!({"userId": id.0, "x": to.x as i64, "y": to.y as i64, "timeToTarget": ms}),
        };
        self.send_packets(player, vec![packet]);
    }
}
