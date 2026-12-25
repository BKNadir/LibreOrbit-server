//! `alien.py`'s abilities used by the map's aliens: summons (on hit, at an HP threshold, periodic, on death),
//! the threshold kamikaze and the low-HP flight with repair. The visual effects (red glow, swarm) are not sent yet.

use crate::Pos;
use crate::alien::{AlienEntity, AlienKind, FleeState};
use crate::state::MapState;
use lo_core::{EntityId, PlayerId};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn i(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

/// The facts of one alien a decision needs, copied out so the state can be changed afterwards.
struct Facts {
    name: String,
    tip: String,
    hp: i64,
    max_hp: i64,
    shield: i64,
    max_shield: i64,
    abilities: Value,
    ab: HashMap<String, f64>,
    children: HashSet<EntityId>,
    next_summon: f64,
    kamikaze_at: Option<f64>,
    kamikaze_approach: Option<f64>,
    flee: Option<FleeState>,
    last_hit: f64,
    engaged: Option<PlayerId>,
    summoned: bool,
    speed: f64,
    pos: Pos,
    /// The alien's movement speed factor (`n.effect.speed_factor`).
    speed_factor: f64,
    /// Whether it is frozen (`n.effect.frozen`).
    frozen: bool,
    /// Its current movement's end (`n.mover.t1`).
    mover_end: f64,
}

impl MapState {
    fn facts(&self, id: EntityId, now: f64) -> Option<Facts> {
        let a = self.aliens.get(&id)?;
        Some(Facts {
            name: a.kind.name.clone(),
            tip: a.kind.tip.clone(),
            hp: a.hp,
            max_hp: a.max_hp.max(1),
            shield: a.shield,
            max_shield: a.max_shield.max(0),
            abilities: a.kind.abilities.clone(),
            ab: a.ab.clone(),
            children: a.children.clone(),
            next_summon: a.next_summon,
            kamikaze_at: a.kamikaze_at,
            kamikaze_approach: a.kamikaze_approach,
            flee: a.flee.clone(),
            last_hit: a.last_hit,
            engaged: a.engaged,
            summoned: a.summoned,
            speed: a.kind.speed,
            pos: a.pos(now),
            speed_factor: a.effects.speed_factor(now),
            frozen: a.effects.frozen(now),
            mover_end: a.mover.t1,
        })
    }

    /// `alien.emp`: an EMP pulse to that player (`SessionMsg::Emp`).
    fn send_emp(&self, player: PlayerId, name: &str) {
        self.send_msg(
            player,
            crate::msg::SessionMsg::Emp {
                name: name.to_string(),
            },
        );
    }

    /// A player's position at `now`.
    pub(crate) fn player_pos(&self, player: PlayerId, now: f64) -> Option<Pos> {
        self.pos_of(player, now)
    }

    /// The alien was hit and survived (`alien.Abilities.on_hit`): the HP-threshold and on-hit summons, the
    /// kamikaze's trigger.
    pub(crate) fn on_alien_hit(&mut self, id: EntityId, player: PlayerId, now: f64) {
        let Some(x) = self.facts(id, now) else {
            return;
        };
        if !x.abilities.is_object() {
            return;
        }
        // Being hit ends a disappearing alien's refill (`alien.on_hit`: `n.ab.pop('hidden')`).
        if x.ab.contains_key("hidden")
            && let Some(a) = self.aliens.get_mut(&id)
        {
            a.ab.remove("hidden");
        }
        // emp_on_shield_down: an EMP pulse each time the shield runs out (Obscured Mimesis); critical_emp: once
        // at hp_ratio (Spookfish) — `alien.on_hit`.
        if x.abilities.get("emp_on_shield_down").is_some() && x.hp > 0 {
            if x.shield > 0 {
                if let Some(a) = self.aliens.get_mut(&id) {
                    a.ab.remove("emp_shield");
                }
            } else if !x.ab.contains_key("emp_shield") {
                if let Some(a) = self.aliens.get_mut(&id) {
                    a.ab.insert("emp_shield".into(), now);
                }
                self.send_emp(player, &x.name);
            }
        }
        if let Some(c) = x.abilities.get("critical_emp")
            && !x.ab.contains_key("emp_critical")
            && x.hp > 0
            && (x.hp as f64) <= (x.max_hp as f64) * f(&c["hp_ratio"])
        {
            if let Some(a) = self.aliens.get_mut(&id) {
                a.ab.insert("emp_critical".into(), now);
            }
            self.send_emp(player, &x.name);
        }
        let mut schedule: Vec<(f64, String, usize)> = Vec::new();
        // summon_at_hp_threshold: once per entry when the HP falls to its ratio.
        for (k, c) in x.abilities["summon_at_hp_threshold"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let key = format!("esik_{k}");
            let ratio = f(&c["ratio"]);
            if !x.ab.contains_key(&key) && x.hp > 0 && (x.hp as f64) <= (x.max_hp as f64) * ratio {
                schedule.push((
                    now,
                    c["type"].as_str().unwrap_or("").to_string(),
                    i(&c["count"]).max(0) as usize,
                ));
                if let Some(a) = self.aliens.get_mut(&id) {
                    a.ab.insert(key, now);
                }
            }
        }
        // summon_on_hit: the first summon waits after a calm period; then the wave and its cooldown.
        if let Some(v) = x.abilities.get("summon_on_hit").filter(|v| v.is_object()) {
            let first = f(&v["first_cooldown_sec"]);
            let calm = f(&v["calm_sec"]);
            let last = x.ab.get("summon_hit").copied().unwrap_or(-1e18);
            let quiet = now - last > calm;
            let tip = v["type"].as_str().unwrap_or("").to_string();
            let max = i(&v["max_count"]).max(1);
            let live = self.live_children(id, &tip);
            let room = max - live;
            if first > 0.0 && quiet {
                if let Some(a) = self.aliens.get_mut(&id) {
                    a.next_summon = now + first;
                    a.ab.insert("summon_hit".into(), now);
                }
                schedule.push((now + first, tip, 1));
            } else if now >= x.next_summon && room > 0 && !tip.is_empty() {
                let count = (room as usize).min(i(&v["count"]).max(0) as usize);
                let gap = f(&v["interval_sec"]);
                let group = v["group"]
                    .as_array()
                    .filter(|g| g.len() >= 2)
                    .map(|g| (i(&g[0]).max(1), i(&g[1]).max(1)))
                    .unwrap_or((1, 1));
                let mut delays: Vec<f64> = Vec::new();
                let mut k = 0;
                while delays.len() < count {
                    let size = rand_int(&mut self.rng, group.0, group.1) as usize;
                    for _ in 0..size {
                        delays.push(k as f64 * gap);
                    }
                    k += 1;
                }
                delays.truncate(count);
                let last_delay = delays.last().copied().unwrap_or(0.0);
                for d in &delays {
                    schedule.push((now + d, tip.clone(), 1));
                }
                if let Some(a) = self.aliens.get_mut(&id) {
                    a.next_summon = now + f(&v["cooldown_sec"]).max(last_delay + gap);
                    a.ab.insert("summoned".into(), 1.0);
                    a.ab.insert("summon_hit".into(), now);
                }
            }
        }
        // kamikaze_threshold: below the ratio, it waits then runs at the player.
        if let Some(t) = x
            .abilities
            .get("kamikaze_threshold")
            .filter(|v| v.is_object())
            && x.kamikaze_at.is_none()
            && x.hp > 0
            && (x.hp as f64) <= x.max_hp as f64 * f(&t["ratio"])
            && let Some(a) = self.aliens.get_mut(&id)
        {
            a.kamikaze_at = Some(now + f(&t["wait_sec"]));
            a.engaged = Some(player);
        }
        // reverse_controls: below its HP (or shield) ratio, the shot reverses the player's controls
        // (`alien.on_hit`/`reverse_controls`).
        if let Some(t) = x
            .abilities
            .get("reverse_controls")
            .filter(|v| v.is_object())
            && x.hp > 0
        {
            let cooldown = t
                .get("cooldown_sec")
                .and_then(Value::as_f64)
                .unwrap_or(1e18);
            let last = x.ab.get("reverse").copied().unwrap_or(-1e18);
            let under = if let Some(r) = t.get("shield_ratio").and_then(Value::as_f64) {
                (x.shield as f64) <= (x.max_shield as f64) * r
            } else {
                (x.hp as f64)
                    <= (x.max_hp as f64) * t.get("hp_ratio").and_then(Value::as_f64).unwrap_or(0.0)
            };
            if under && now >= last + cooldown {
                if let Some(a) = self.aliens.get_mut(&id) {
                    a.ab.insert("reverse".into(), now);
                }
                let sec = t.get("sec").and_then(Value::as_f64).unwrap_or(0.0);
                self.reverse_controls(player, &x.name, sec, now);
            }
        }
        // disappear: lost hull adds up; at `damage` it teleports away (`alien.on_hit`/`vanish`).
        if let Some(k) = x.abilities.get("disappear").filter(|v| v.is_object())
            && x.hp > 0
        {
            let prev = x.ab.get("last_hp").copied().unwrap_or(x.max_hp as f64);
            let loss = x.ab.get("loss").copied().unwrap_or(0.0) + (prev - x.hp as f64).max(0.0);
            let trigger = loss >= f(&k["damage"]);
            if let Some(a) = self.aliens.get_mut(&id) {
                a.ab.insert("last_hp".into(), x.hp as f64);
                a.ab.insert("loss".into(), if trigger { 0.0 } else { loss });
            }
            if trigger {
                self.vanish(id, player, k, now);
            }
        }
        for (due, tip, count) in schedule {
            if tip.is_empty() || count == 0 {
                continue;
            }
            if let Some(a) = self.aliens.get_mut(&id) {
                for _ in 0..count {
                    a.pending.push((due, tip.clone()));
                }
            }
        }
    }

    /// `alien.reverse_controls`: the client reverses the player's movement for `sec` seconds (modifier 27,
    /// `MIRRORED_CONTROLS`); overlapping reversals extend the time and the visual closes at the last end.
    pub(crate) fn reverse_controls(&mut self, player: PlayerId, name: &str, sec: f64, now: f64) {
        if now >= self.mirror_end {
            self.send_packets(player, vec![mirror_visual(player, true)]);
        }
        if now + sec > self.mirror_end {
            self.mirror_end = now + sec;
            self.mirror_player = Some(player);
        }
        self.log(format!(
            "   {name} reversed the controls ({} s)",
            sec as i64
        ));
    }

    /// Closes the reversed-controls visual when the last reversal ends (`alien.reverse_controls`'s `later`).
    pub(crate) fn mirror_step(&mut self, now: f64) {
        if self.mirror_end > 0.0 && now >= self.mirror_end {
            self.mirror_end = 0.0;
            if let Some(player) = self.mirror_player.take() {
                self.send_packets(player, vec![mirror_visual(player, false)]);
            }
        }
    }

    /// `alien.after_shot`: a laser hit reverses the controls (`reverse_shot`) and/or slows the ship
    /// (`slowing_shots`).
    pub(crate) fn after_shot(&mut self, alien: EntityId, player: PlayerId, now: f64) {
        let Some(x) = self.facts(alien, now) else {
            return;
        };
        if let Some(t) = x.abilities.get("reverse_shot").filter(|v| v.is_object()) {
            let next = x.ab.get("reverse_next").copied().unwrap_or(0.0);
            if x.hp > 0 && now >= next {
                if let Some(a) = self.aliens.get_mut(&alien) {
                    a.ab.insert("reverse_next".into(), now + f(&t["cooldown_sec"]));
                }
                let sec = t.get("sec").and_then(Value::as_f64).unwrap_or(0.0);
                self.reverse_controls(player, &x.name, sec, now);
            }
        }
        let Some(s) = x.abilities.get("slowing_shots").filter(|v| v.is_object()) else {
            return;
        };
        if s.get("range").and_then(Value::as_f64).is_some_and(|r| {
            x.pos
                .distance(self.player_pos(player, now).unwrap_or(x.pos))
                > r
        }) {
            return;
        }
        if let Some(visual) = s.get("visual").and_then(Value::as_str) {
            self.send_packets(
                player,
                vec![crate::msg::OutPacket {
                    class: "LegacyModule",
                    data: json!({"message": format!("0|n|{visual}|{}|{}", alien.0, player.0)}),
                }],
            );
        }
        let source = format!("slow_{}", x.tip);
        let sec = s.get("sec").and_then(Value::as_f64).unwrap_or(0.0);
        if let Some(speed) = s.get("speed").and_then(Value::as_f64) {
            if let Some(ship) = self.ships.values_mut().find(|s| s.player == player) {
                ship.effects.remove(Some("speed_limit"), Some(&source));
            }
            self.apply_effect(
                Some(player),
                None,
                "speed_limit",
                sec,
                json!(speed),
                Some(&source),
                now,
            );
        } else {
            let ratio = s.get("ratio").and_then(Value::as_f64).unwrap_or(0.0);
            if let Some(ship) = self.ships.values_mut().find(|s| s.player == player) {
                ship.effects.remove(Some("slow"), Some(&source));
            }
            self.apply_effect(
                Some(player),
                None,
                "slow",
                sec,
                json!(ratio),
                Some(&source),
                now,
            );
        }
    }

    /// `alien.vanish`: Emperor Lordakium teleports out of sight (one real spot and `fake` fakes), drops the
    /// player's selection and refills while hidden.
    fn vanish(&mut self, id: EntityId, player: PlayerId, k: &Value, now: f64) {
        let Some(hero) = self.player_pos(player, now) else {
            return;
        };
        let Some(kind) = self.aliens.get(&id).map(|a| a.kind.clone()) else {
            return;
        };
        let fakes = i(&k["fake"]).max(0) as usize;
        let distance = k.get("distance").and_then(Value::as_f64).unwrap_or(1500.0);
        let mut spots = self.ring_spots(hero, distance, fakes + 1);
        let Some(first) = spots.first().copied() else {
            return;
        };
        if let Some(a) = self.aliens.get_mut(&id) {
            a.mover = crate::mover::Mover::new(first.x, first.y);
            a.engaged = None;
            a.next_think = now + 2.0;
            a.ab.insert("hidden".into(), now);
        }
        self.send_msg(player, crate::msg::SessionMsg::Deselect { id });
        // The fakes look the same, have 1 HP, do not fire and explode when killed (`alien.fake_type`).
        let mut fake = kind;
        fake.tip = format!("sahte_{}", fake.tip);
        fake.hp = 1;
        fake.shield = 0;
        fake.shield_absorb = 0.0;
        fake.damage = 0;
        fake.aggressive = false;
        fake.reward = crate::msg::RewardDelta::default();
        fake.abilities = json!({"explode_on_death": {
            "damage": k.get("explosion").and_then(Value::as_i64).unwrap_or(60000),
            "radius": k.get("explosion_radius").and_then(Value::as_f64).unwrap_or(500.0),
        }});
        if let Some(d) = fake.data.as_object_mut() {
            d.insert("hp".into(), json!(1));
            d.insert("shield".into(), json!(0));
            d.insert("damage".into(), json!(0));
            d.insert("uncounted".into(), json!(true));
        }
        let lifetime = now
            + k.get("fake_lifetime_sec")
                .and_then(Value::as_f64)
                .unwrap_or(90.0);
        for pos in spots.drain(1..) {
            let fid = EntityId(self.next_entity());
            let mut e = AlienEntity::new(fid, fake.clone(), pos);
            e.summoned = true;
            e.ab.insert("lifetime".into(), lifetime);
            e.ab.insert("uncounted".into(), 1.0);
            self.aliens.insert(fid, e);
        }
    }

    /// `count` points around `around` at `r`, at equal angles from a random start, shuffled, inside the map.
    fn ring_spots(&mut self, around: Pos, r: f64, count: usize) -> Vec<Pos> {
        let count = count.max(1);
        let a0 = self.rng.uniform(0.0, std::f64::consts::TAU);
        let (w, h) = self.map_size;
        let mut out: Vec<Pos> = (0..count)
            .map(|k| {
                let a = a0 + std::f64::consts::TAU * k as f64 / count as f64;
                Pos::new(
                    (around.x + a.cos() * r).clamp(500.0, (w - 500.0).max(500.0)),
                    (around.y + a.sin() * r).clamp(500.0, (h - 500.0).max(500.0)),
                )
            })
            .collect();
        for k in (1..out.len()).rev() {
            let j = self.rng.int(0, k as i64) as usize;
            out.swap(k, j);
        }
        out
    }

    /// `alien.on_kill`: an alien that explodes when killed (the fake Emperors) hits a nearby ship.
    pub(crate) fn alien_explode_on_death(
        &mut self,
        attacker: EntityId,
        kind: &AlienKind,
        pos: Pos,
        player: PlayerId,
        now: f64,
    ) {
        let Some(p) = kind.abilities.get("explode_on_death") else {
            return;
        };
        let Some(ship_id) = self.ship_id_of(player) else {
            return;
        };
        let Some(hero) = self.pos_of(player, now) else {
            return;
        };
        if !self.ship(player).is_some_and(|s| s.alive)
            || pos.distance(hero) > p.get("radius").and_then(Value::as_f64).unwrap_or(0.0)
        {
            return;
        }
        let damage = p.get("damage").and_then(Value::as_i64).unwrap_or(0);
        let (died, hp, shield) =
            self.hit(player, damage, now, Some((attacker, kind.name.clone())), 1);
        let mut packets = vec![crate::msg::OutPacket {
            class: "AttackHitCommand",
            data: json!({
                "attackType": {"_": "AttackTypeModule", "attackTypeValue": 0},
                "attackerId": attacker.0,
                "victimId": ship_id.0,
                "victimHitpoints": hp,
                "victimShield": shield,
                "victimNanoHull": 0,
                "damage": damage,
                "skilled": false,
                "strike": false,
                "cannonType": 0,
            }),
        }];
        if died {
            packets.push(crate::msg::OutPacket {
                class: "ShipDestroyedCommand",
                data: json!({"destroyedUserId": ship_id.0, "explosionTypeId": 0}),
            });
        }
        self.send_packets(player, packets);
    }

    /// The helpers of `parent` of this tip still alive.
    fn live_children(&self, parent: EntityId, tip: &str) -> i64 {
        self.aliens
            .get(&parent)
            .map(|a| {
                a.children
                    .iter()
                    .filter(|c| {
                        self.aliens
                            .get(c)
                            .is_some_and(|x| x.kind.tip == tip && x.hp > 0)
                    })
                    .count() as i64
            })
            .unwrap_or(0)
    }

    /// `alien.on_kill`: the dying alien's helpers wander without chasing anyone, then vanish
    /// (`summons_scatter_on_death`, the Cubikon's Protegits).
    pub(crate) fn alien_scatter_summons(
        &mut self,
        children: &HashSet<EntityId>,
        abilities: &Value,
        now: f64,
    ) {
        let Some(g) = abilities.get("summons_scatter_on_death") else {
            return;
        };
        let range = g.get("lifetime_sec").and_then(Value::as_array);
        let (lo, hi) = match range {
            Some(r) if r.len() >= 2 => (r[0].as_f64().unwrap_or(0.0), r[1].as_f64().unwrap_or(0.0)),
            _ => return,
        };
        for cid in children {
            let life = self.rng.uniform(lo, hi.max(lo));
            if let Some(c) = self.aliens.get_mut(cid)
                && c.hp > 0
            {
                c.kind.passive = true;
                c.engaged = None;
                c.ab.insert("lifetime".into(), now + life);
            }
        }
    }

    /// `alien.spawn_on_death`.
    pub(crate) fn alien_spawn_on_death(&mut self, kind: &AlienKind, pos: Pos, now: f64) {
        for c in kind.abilities["spawn_on_death"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let tip = c["type"].as_str().unwrap_or("").to_string();
            let count = i(&c["count"]).max(0);
            for _ in 0..count {
                if let Some(kind) = self.kinds.get(&tip).cloned() {
                    self.new_summon(&kind, pos, now, None);
                }
            }
        }
    }

    /// A summon around its parent (`alien.summon`): 300 units away, attacking the parent's target.
    pub(crate) fn spawn_summon(&mut self, parent: EntityId, tip: &str, now: f64) {
        let Some(x) = self.facts(parent, now) else {
            return;
        };
        let Some(kind) = self.kinds.get(tip).cloned() else {
            return;
        };
        let id = self.new_summon(&kind, x.pos, now, x.engaged);
        if let (Some(id), Some(a)) = (id, self.aliens.get_mut(&parent)) {
            a.children.insert(id);
        }
    }

    fn new_summon(
        &mut self,
        kind: &AlienKind,
        around: Pos,
        now: f64,
        player: Option<PlayerId>,
    ) -> Option<EntityId> {
        let id = EntityId(self.next_entity());
        let a = self.rng.uniform(0.0, 1.0) * std::f64::consts::TAU;
        let pos = Pos::new(around.x + a.cos() * 300.0, around.y + a.sin() * 300.0);
        let mut e = AlienEntity::new(id, kind.clone(), pos);
        e.summoned = true;
        e.engaged = player;
        e.next_think = now;
        e.ab.insert("helper".into(), 1.0);
        self.aliens.insert(id, e);
        Some(id)
    }

    /// Per-tick abilities: the pending summons, the periodic summon while fighting, the kamikaze and the low-HP flight.
    pub(crate) fn abilities_step(&mut self, now: f64) {
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        let mut spawns: Vec<(EntityId, String)> = Vec::new();
        for id in &ids {
            let Some(x) = self.facts(*id, now) else {
                continue;
            };
            {
                let Some(a) = self.aliens.get_mut(id) else {
                    continue;
                };
                a.pending.retain(|(due, tip)| {
                    if *due <= now {
                        spawns.push((*id, tip.clone()));
                        false
                    } else {
                        true
                    }
                });
            }
            // periodic_summon: while fighting, every cooldown_sec, within each type's live limit.
            if let Some(p) = x.abilities.get("periodic_summon").filter(|v| v.is_object())
                && x.engaged.is_some()
                && now >= x.ab.get("periodic").copied().unwrap_or(0.0)
            {
                let mut due: Vec<(String, i64)> = Vec::new();
                for e in p["summons"].as_array().into_iter().flatten() {
                    let tip = e["type"].as_str().unwrap_or("").to_string();
                    let max = i(&e["max_count"]).max(0);
                    let live = x
                        .children
                        .iter()
                        .filter(|c| {
                            self.aliens
                                .get(c)
                                .is_some_and(|x| x.kind.tip == tip && x.hp > 0)
                        })
                        .count() as i64;
                    let room = max - live;
                    if room > 0 && !tip.is_empty() {
                        due.push((tip, room.min(i(&e["count"]).max(0))));
                    }
                }
                if let Some(a) = self.aliens.get_mut(id) {
                    a.ab.insert("periodic".into(), now + f(&p["cooldown_sec"]));
                    for (tip, n) in due {
                        for _ in 0..n {
                            a.pending.push((now, tip.clone()));
                        }
                    }
                }
            }
        }
        for (parent, tip) in spawns {
            self.spawn_summon(parent, &tip, now);
        }
        // A hidden alien refills its hull and shield every second (`alien.hidden_regen`); the fakes leave when
        // their lifetime ends (`alien.expire`).
        let mut expiring: Vec<EntityId> = Vec::new();
        for id in &ids {
            let Some(a) = self.aliens.get(id) else {
                continue;
            };
            if a.ab.get("lifetime").is_some_and(|t| now >= *t) {
                expiring.push(*id);
                continue;
            }
            let Some(k) = a.kind.abilities.get("disappear") else {
                continue;
            };
            if !a.ab.contains_key("hidden") || now < a.ab.get("reload").copied().unwrap_or(0.0) {
                continue;
            }
            let hp = a.hp + k.get("hp_sec").and_then(Value::as_i64).unwrap_or(0);
            let shield = a.shield + k.get("shield_per_sec").and_then(Value::as_i64).unwrap_or(0);
            if let Some(a) = self.aliens.get_mut(id) {
                a.hp = hp.min(a.max_hp);
                a.shield = shield.min(a.max_shield);
                a.ab.insert("reload".into(), now + 1.0);
            }
        }
        for id in expiring {
            self.remove_alien(id);
        }
        self.kamikaze_step(now);
        self.flee_step(now);
        self.capsules_step(now);
        self.capsule_tick(now);
        self.mirror_step(now);
    }

    fn kamikaze_step(&mut self, now: f64) {
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        for id in ids {
            let Some(x) = self.facts(id, now) else {
                continue;
            };
            if !x
                .abilities
                .get("kamikaze_threshold")
                .is_some_and(Value::is_object)
            {
                continue;
            }
            let Some(until) = x.kamikaze_at else {
                continue;
            };
            if now < until {
                continue;
            }
            let Some(player) = x.engaged else {
                continue;
            };
            let t = x.abilities["kamikaze_threshold"].clone();
            if x.kamikaze_approach.is_none()
                && let Some(a) = self.aliens.get_mut(&id)
            {
                a.kamikaze_approach = Some(now + f(&t["approach_sec"]));
                a.next_think = now;
            }
            let Some(ppos) = self.player_pos(player, now) else {
                continue;
            };
            if x.pos.distance(ppos) <= f(&t["radius"]) {
                let damage = (x.hp as f64 * f(&t["damage_hp_ratio"])) as i64;
                self.kamikaze_explode(id, player, damage, now);
            } else if x.kamikaze_approach.is_some_and(|t| now >= t)
                && let Some(a) = self.aliens.get_mut(&id)
            {
                a.kamikaze_at = Some(now + f(&t["wait_sec"]));
                a.kamikaze_approach = None;
            }
        }
    }

    fn kamikaze_explode(&mut self, id: EntityId, player: PlayerId, damage: i64, now: f64) {
        let Some(dead) = self.aliens.remove(&id) else {
            return;
        };
        let pos = dead.pos(now);
        let ship = self.ship_id_of(player);
        let (died, hp, shield) =
            self.hit(player, damage, now, Some((id, dead.kind.name.clone())), 1);
        if let Some(ship) = ship {
            self.send_packets(
                player,
                vec![crate::msg::OutPacket {
                    class: "AttackHitCommand",
                    data: json!({
                        "attackType": {"_": "AttackTypeModule", "attackTypeValue": 0},
                        "attackerId": id.0, "victimId": ship.0,
                        "victimHitpoints": hp, "victimShield": shield, "victimNanoHull": 0,
                        "damage": damage, "skilled": false, "strike": false, "cannonType": 0,
                    }),
                }],
            );
            self.send_packets(
                player,
                vec![crate::msg::OutPacket {
                    class: "ShipDestroyedCommand",
                    data: json!({"destroyedUserId": id.0, "explosionTypeId": 0}),
                }],
            );
            if died {
                self.send_packets(
                    player,
                    vec![crate::msg::OutPacket {
                        class: "ShipDestroyedCommand",
                        data: json!({"destroyedUserId": ship.0, "explosionTypeId": 0}),
                    }],
                );
            }
        }
        self.forget_alien(id, player);
        if !dead.summoned {
            self.schedule_respawn(id, &dead.kind, pos, now);
        }
    }

    /// `alien.flees`: the map's own strays do; helpers, a mode's or an event's aliens, immobile ones, special bosses, the Barracuda and the Hooligan do not,
    /// and nobody on the pirate and walled maps (`never`).
    fn flees(&self, id: EntityId) -> bool {
        let Some(a) = self.aliens.get(&id) else {
            return false;
        };
        let has = |k: &str| a.kind.abilities.get(k).is_some();
        if a.kind.gate {
            return !(a.kind.permanent
                || a.summoned
                || a.kind.passive
                || a.kind.speed <= 0.0
                || has("kamikaze_threshold")
                || has("player_speed"));
        }
        let special = self.low_hp["special"].as_array().into_iter().flatten();
        !(self.low_hp["never"].as_bool().unwrap_or(false)
            || a.summoned
            || a.visitor
            || a.kind.hunt
            || a.kind.passive
            || a.kind.managed
            || has("kamikaze_threshold")
            || has("player_speed")
            || special
                .filter_map(serde_json::Value::as_str)
                .any(|t| t == a.kind.tip))
    }

    /// A gate map: the nearer of its top left and bottom right corners.
    fn corner(&self, here: Pos, margin: f64) -> Pos {
        let (w, h) = self.map_size;
        let (a, b) = (Pos::new(margin, margin), Pos::new(w - margin, h - margin));
        if here.distance(b) < here.distance(a) {
            b
        } else {
            a
        }
    }

    /// `alien.flee_spot`: the edge point farthest from the ship, without going through a zone; else where it is.
    fn flee_spot(&self, here: Pos, ship: Pos, margin: f64) -> Pos {
        let (w, h) = self.map_size;
        if w <= 0.0 || h <= 0.0 {
            return Pos::new(here.x * 2.0 - ship.x, here.y * 2.0 - ship.y);
        }
        let zones: Vec<&crate::msg::PeaceZone> = self
            .ships
            .values()
            .flat_map(|s| s.stance.zones.iter())
            .collect();
        let mut best = here;
        let mut far = -1.0;
        for x in [margin, (w / 2.0).floor(), w - margin] {
            for y in [margin, (h / 2.0).floor(), h - margin] {
                let p = Pos::new(x, y);
                let d = p.distance(ship);
                if p != Pos::new((w / 2.0).floor(), (h / 2.0).floor())
                    && d > far
                    && !crate::alien::near_zone(&zones, p, 600.0)
                    && !crate::alien::crosses(&zones, here, p)
                {
                    (best, far) = (p, d);
                }
            }
        }
        best
    }

    /// Every three seconds a runaway heads for its corner.
    fn runaways(&mut self, margin: f64, now: f64) {
        let due = self.aliens.values();
        let due = due.filter(|a| a.hp > 0 && now >= a.next_think && a.runs_away());
        let due: Vec<(EntityId, Pos, bool)> =
            due.map(|a| (a.id, a.pos(now), a.kind.gate)).collect();
        for (id, here, gate) in due {
            let ships = self.ships.values().filter(|s| s.alive).map(|s| s.pos(now));
            let near = ships.min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)));
            let to = match near {
                Some(ship) if !gate => self.flee_spot(here, ship, margin),
                _ => self.corner(here, margin),
            };
            let Some(a) = self.aliens.get_mut(&id) else {
                continue;
            };
            a.next_think = now + 3.0;
            let speed = a.speed();
            let ms = a.mover.go(to.x, to.y, speed, now, None);
            self.send_move_alien(id, to, ms);
        }
    }

    fn flee_step(&mut self, now: f64) {
        let low = self.low_hp.clone();
        if !low.is_object() {
            return;
        }
        let ratio = f(&low["ratio"]);
        let return_ratio = f(&low["return_ratio"]);
        let regen = &low["regeneration"];
        let hp_sec = f(&regen["hp_ratio_per_sec"]);
        let shield_sec = f(&regen["shield_ratio_per_sec"]);
        let cooldown = f(&regen["cooldown_sec"]);
        self.runaways(f(&low["edge_margin"]), now);
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        for id in ids {
            let Some(x) = self.facts(id, now) else {
                continue;
            };
            // held in place: it keeps its phase and does not move
            let held = self
                .aliens
                .get(&id)
                .is_some_and(|a| a.effects.immobile(now));
            if x.summoned || x.speed <= 0.0 || x.frozen || held {
                continue;
            }
            if x.flee.is_none() {
                // `flee_repair` (Terror Mimesis): flees at each HP ratio, once per ratio; the others use the
                // map's low-HP ratio (`alien.flees`).
                if let Some(fr) = x.abilities.get("flee_repair") {
                    let ratios: Vec<f64> = fr["ratios"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(f)
                        .collect();
                    let crossed: Vec<f64> = ratios
                        .iter()
                        .copied()
                        .filter(|r| {
                            x.hp > 0
                                && (x.hp as f64) <= (x.max_hp as f64) * r
                                && !x.ab.contains_key(&format!("flee_{r}"))
                        })
                        .collect();
                    if crossed.is_empty() {
                        continue;
                    }
                    if let Some(a) = self.aliens.get_mut(&id) {
                        for r in &crossed {
                            a.ab.insert(format!("flee_{r}"), now);
                        }
                    }
                } else if x.hp <= 0 || (x.hp as f64) >= x.max_hp as f64 * ratio || !self.flees(id) {
                    continue;
                }
                let away = x.engaged.and_then(|p| self.player_pos(p, now)).or_else(|| {
                    let near = |s: &&crate::state::ShipEntity| s.pos(now).distance(x.pos);
                    let ships = self.ships.values().filter(|s| s.alive);
                    ships
                        .min_by(|a, b| near(a).total_cmp(&near(b)))
                        .map(|s| s.pos(now))
                });
                let Some(ppos) = away else {
                    continue;
                };
                let margin = f(&low["edge_margin"]);
                let target = if self.aliens.get(&id).is_some_and(|a| a.kind.gate) {
                    self.corner(x.pos, margin)
                } else {
                    self.flee_spot(x.pos, ppos, margin)
                };
                self.log(format!(
                    "   {} fleeing at low HP (HP %{})",
                    x.name,
                    100 * x.hp / x.max_hp
                ));
                let ms = self
                    .aliens
                    .get_mut(&id)
                    .map(|a| {
                        a.flee = Some(FleeState {
                            target,
                            reload: 0.0,
                            park: false,
                        });
                        a.mover
                            .go(target.x, target.y, x.speed * x.speed_factor, now, None)
                    })
                    .unwrap_or(0);
                self.send_move_alien(id, target, ms);
                continue;
            }
            let Some(st) = x.flee.clone() else {
                continue;
            };
            if !st.park {
                if x.pos.distance(st.target) > 150.0
                    && now >= {
                        let a = self.aliens.get(&id);
                        a.map(|a| a.mover.t1).unwrap_or(0.0)
                    }
                {
                    let ms = self
                        .aliens
                        .get_mut(&id)
                        .map(|a| {
                            a.mover.go(
                                st.target.x,
                                st.target.y,
                                x.speed * x.speed_factor,
                                now,
                                None,
                            )
                        })
                        .unwrap_or(0);
                    self.send_move_alien(id, st.target, ms);
                } else if x.pos.distance(st.target) <= 150.0
                    && let Some(a) = self.aliens.get_mut(&id)
                {
                    a.flee.as_mut().expect("flee").park = true;
                    a.engaged = None;
                    self.log(format!(
                        "   {} parked in the corner: ({},{})",
                        x.name, x.pos.x as i64, x.pos.y as i64
                    ));
                }
                continue;
            }
            // parked: it does not answer when hit
            if let Some(a) = self.aliens.get_mut(&id) {
                a.engaged = None;
            }
            if x.hp as f64 >= x.max_hp as f64 * return_ratio
                && x.shield as f64 >= x.max_shield as f64 * return_ratio
            {
                if let Some(a) = self.aliens.get_mut(&id) {
                    a.flee = None;
                    a.next_think = now;
                }
                continue;
            }
            if now >= st.reload && now - x.last_hit >= cooldown && hp_sec > 0.0 {
                let gain = (x.max_hp as f64 * hp_sec) as i64;
                if let Some(a) = self.aliens.get_mut(&id) {
                    if !a.kind.gate {
                        a.hp = (a.hp + gain).min(x.max_hp);
                    }
                    let more = (x.max_shield as f64 * shield_sec) as i64;
                    a.shield = (a.shield + more).min(x.max_shield);
                    if let Some(st) = a.flee.as_mut() {
                        st.reload = now + 1.0;
                    }
                }
            }
        }
    }

    fn send_move_alien(&self, id: EntityId, to: Pos, ms: i64) {
        let observers: Vec<PlayerId> = self.alien_observers(id);
        let packet = crate::msg::OutPacket {
            class: "MoveCommand",
            data: json!({"userId": id.0, "x": to.x as i64, "y": to.y as i64, "timeToTarget": ms}),
        };
        for player in observers {
            self.send_only(player, vec![packet.clone()]);
        }
    }

    /// Emperor Sibelon's capsules (`alien.speed_skill`'s capsule part): spawn them, go and fetch them,
    /// collect them.
    fn capsules_step(&mut self, now: f64) {
        let ids: Vec<EntityId> = self.aliens.keys().copied().collect();
        for id in ids {
            let Some(x) = self.facts(id, now) else {
                continue;
            };
            let Some(k) = x.abilities.get("capsules").filter(|v| v.is_object()) else {
                continue;
            };
            if !x.ab.contains_key("speed") {
                continue;
            }
            let count = i(&k["count"]);
            let owned = |s: &MapState, owner: EntityId| -> Vec<u64> {
                let mut v: Vec<u64> = s
                    .capsules
                    .values()
                    .filter(|c| c.owner == owner)
                    .map(|c| c.id)
                    .collect();
                v.sort_unstable();
                v
            };
            let mut mine = owned(self, id);
            if (mine.len() as i64) < count && now >= x.ab.get("capsule_at").copied().unwrap_or(0.0)
            {
                if let Some(a) = self.aliens.get_mut(&id) {
                    a.ab.insert("capsule_at".into(), now + f(&k["interval_sec"]));
                }
                self.spawn_capsule(id, now);
                mine = owned(self, id);
            }
            if mine.is_empty() || x.frozen {
                continue;
            }
            let Some(aid) = mine.into_iter().min_by(|a, b| {
                let d = |c: &crate::state::Capsule| (c.x - x.pos.x).hypot(c.y - x.pos.y);
                d(&self.capsules[a]).total_cmp(&d(&self.capsules[b]))
            }) else {
                continue;
            };
            let Some(c) = self.capsules.get(&aid) else {
                continue;
            };
            let d = (c.x - x.pos.x).hypot(c.y - x.pos.y);
            let harvest = k
                .get("harvest_distance")
                .and_then(Value::as_f64)
                .unwrap_or(150.0);
            if d <= harvest {
                if c.collecting.is_none() {
                    let ms = f(&k["collect_ms"]);
                    let timer = (ms / 1000.0).ceil() as i64;
                    if let Some(c) = self.capsules.get_mut(&aid) {
                        c.collecting = Some(now + ms / 1000.0);
                    }
                    self.broadcast_packets(vec![crate::msg::OutPacket {
                        class: "StartCapsuleCollectCommand",
                        data: json!({"collectorId": id.0, "assetId": aid, "timer": timer}),
                    }]);
                } else if c.collecting.is_some_and(|t| now >= t) {
                    self.collect_capsule(id, aid, k, now);
                }
                continue;
            }
            let same = x.ab.get("capsule").is_some_and(|v| *v as u64 == aid);
            if !same || x.mover_end <= now {
                let speed = (x.ab.get("speed").copied().unwrap_or(x.speed)) * x.speed_factor;
                let (cx, cy) = (c.x, c.y);
                if let Some(a) = self.aliens.get_mut(&id) {
                    a.ab.insert("capsule".into(), aid as f64);
                    let ms = a
                        .mover
                        .go(cx, cy, speed.max(1.0), now, Some((x.pos.x, x.pos.y)));
                    // stops chasing and goes to the capsule (`n.next_think = now + ms/1000 + 0.5`)
                    a.next_think = now + ms as f64 / 1000.0 + 0.5;
                }
                let ms = self
                    .aliens
                    .get(&id)
                    .map(|a| a.mover.ms_left(now))
                    .unwrap_or(0);
                self.send_move_alien(id, Pos::new(cx, cy), ms);
            }
        }
    }

    /// `alien.spawn_capsule`: a capsule `far` away from the player, out of a random type.
    fn spawn_capsule(&mut self, owner: EntityId, now: f64) {
        let Some(apos) = self.aliens.get(&owner).map(|a| a.pos(now)) else {
            return;
        };
        if self.capsule_types.is_empty() {
            return;
        }
        self.next_capsule += 1;
        let aid = self.next_capsule;
        let (x, y) = self.far_spot(apos, 2500.0, now);
        let n = self.capsule_types.len() as i64;
        let kind = self.capsule_types[self.rng.range(0, n) as usize].clone();
        let capsule = crate::state::Capsule {
            id: aid,
            x,
            y,
            kind: kind.clone(),
            owner,
            collecting: None,
        };
        let packet = capsule.create_packet();
        self.capsules.insert(aid, capsule);
        self.broadcast_packets(vec![packet]);
        self.log(format!(
            "   capsule appeared: {kind} ({},{})",
            x as i64, y as i64
        ));
    }

    /// `alien.far_spot`: 40 draws around `near`, at least `far` from the player; the farthest attempt
    /// otherwise.
    fn far_spot(&mut self, near: Pos, far: f64, now: f64) -> (f64, f64) {
        let (mw, mh) = self.map_size;
        if mw < 1000.0 || mh < 1000.0 {
            return (near.x, near.y);
        }
        let hero = self
            .ships
            .values()
            .find(|s| s.alive)
            .or_else(|| self.ships.values().next())
            .map(|s| s.pos(now))
            .unwrap_or(near);
        let mut best = None;
        let mut bid = -1.0;
        for _ in 0..40 {
            let a = self.rng.uniform(0.0, 2.0 * std::f64::consts::PI);
            let r = self.rng.uniform(far * 0.3, far);
            let x = (near.x + a.cos() * r).clamp(500.0, mw - 500.0);
            let y = (near.y + a.sin() * r).clamp(500.0, mh - 500.0);
            let d = (x - hero.x).hypot(y - hero.y);
            if d >= far {
                return (x as i64 as f64, y as i64 as f64);
            }
            if d > bid {
                best = Some((x as i64 as f64, y as i64 as f64));
                bid = d;
            }
        }
        best.unwrap_or((near.x, near.y))
    }

    fn collect_capsule(&mut self, id: EntityId, aid: u64, k: &Value, now: f64) {
        let Some(kind) = self.capsules.get(&aid).map(|c| c.kind.clone()) else {
            return;
        };
        match kind.as_str() {
            "hp" => {
                if let Some(a) = self.aliens.get_mut(&id) {
                    let gain = a.max_hp as f64 * f(&k["hp"]);
                    a.hp = ((a.hp as f64 + gain).min(a.max_hp as f64)) as i64;
                }
            }
            "shield" => {
                if let Some(a) = self.aliens.get_mut(&id) {
                    let gain = a.max_shield as f64 * f(&k["shield"]);
                    a.shield = ((a.shield as f64 + gain).min(a.max_shield as f64)) as i64;
                }
            }
            _ => {
                if let Some(a) = self.aliens.get_mut(&id) {
                    *a.ab.entry("damage_bonus".into()).or_insert(0.0) += f(&k["damage"]);
                }
                // the player's lasers and rockets lose that share for an hour (`w.hero_effect('weakness', …)`)
                let source = format!("kapsul_{}", id.0);
                let val = json!(f(&k["damage"]));
                let players: Vec<PlayerId> = self.ships.values().map(|s| s.player).collect();
                for p in players {
                    self.apply_effect(
                        Some(p),
                        None,
                        "weakness",
                        3600.0,
                        val.clone(),
                        Some(&source),
                        now,
                    );
                }
            }
        }
        self.drop_capsule(aid, "collected");
        let pos = self
            .aliens
            .get(&id)
            .map(|a| a.pos(now))
            .unwrap_or(Pos::new(0.0, 0.0));
        let t = match kind.as_str() {
            "damage" => 0,
            "shield" => 1,
            _ => 2,
        };
        self.broadcast_packets(vec![crate::msg::OutPacket {
            class: "EmperorSibelonBuffRingCommand",
            data: json!({"avatarId": id.0, "type": t, "radius": 300,
                         "x": pos.x as i64, "y": pos.y as i64}),
        }]);
        self.announce_selection(id);
    }

    /// `alien.drop_capsule`: stops a collection in progress, then removes the capsule.
    fn drop_capsule(&mut self, aid: u64, why: &str) {
        let Some(c) = self.capsules.remove(&aid) else {
            return;
        };
        let mut packets = Vec::new();
        if c.collecting.is_some() {
            packets.push(crate::msg::OutPacket {
                class: "StopCapsuleCollectCommand",
                data: json!({"collectorId": c.owner.0}),
            });
        }
        packets.push(crate::state::Capsule::remove_packet(aid));
        self.broadcast_packets(packets);
        self.log(format!("   capsule {why}: {}", c.kind));
    }

    /// `alien.capsule_tick`: a capsule vanishes when a player passes near it or when its owner died.
    fn capsule_tick(&mut self, now: f64) {
        // the weakness of an Emperor that left without being killed
        let dead: Vec<String> = self
            .ships
            .values()
            .flat_map(|s| s.effects.sources("weakness", now))
            .filter(|src| {
                src.strip_prefix("kapsul_")
                    .and_then(|r| r.parse::<u64>().ok())
                    .is_some_and(|npc| !self.aliens.contains_key(&EntityId(npc)))
            })
            .collect();
        for src in dead {
            for s in self.ships.values_mut() {
                s.effects.remove(Some("weakness"), Some(&src));
            }
        }
        if self.capsules.is_empty() {
            return;
        }
        let ships: Vec<Pos> = self
            .ships
            .values()
            .filter(|s| s.alive)
            .map(|s| s.pos(now))
            .collect();
        let mut drop: Vec<(u64, &'static str)> = Vec::new();
        for c in self.capsules.values() {
            let Some(owner) = self.aliens.get(&c.owner) else {
                drop.push((c.id, "left without owner"));
                continue;
            };
            let harvest = owner
                .kind
                .abilities
                .get("capsules")
                .and_then(|k| k.get("harvest_distance"))
                .and_then(Value::as_f64)
                .unwrap_or(150.0);
            if ships
                .iter()
                .any(|p| (c.x - p.x).hypot(c.y - p.y) <= harvest)
            {
                drop.push((c.id, "destroyed by a player"));
            }
        }
        for (aid, why) in drop {
            self.drop_capsule(aid, why);
        }
    }
}

/// `random.randint` for the summon groups.
fn rand_int(rng: &mut lo_core::Rng, a: i64, b: i64) -> i64 {
    rng.int(a, b)
}

/// `alien.visual` with `MIRRORED_CONTROLS` (27): the client reverses the player's movement.
fn mirror_visual(player: PlayerId, on: bool) -> crate::msg::OutPacket {
    crate::msg::OutPacket {
        class: "VisualModifierCommand",
        data: json!({"userId": player.0, "modifier": 27, "attribute": 0,
                     "additionalAttribute": "", "count": 0, "activated": on}),
    }
}
