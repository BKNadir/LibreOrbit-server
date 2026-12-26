//! The pilot's own shots (`world.laser_start`, `hero_laser`, `side_laser`, `rocket`): the session decides when a shot leaves, pays the
//! ammo, rolls the hit and tells the map, which applies the damage.

use super::*;
use lo_game::shot::{self, Gun};

/// Something a shot leaves for later (`world.later`).
pub(crate) enum Later {
    /// The end of an ammo's or the rocket's countdown.
    Timer { group: i64, ms: i64, end: f64 },
    /// One more volley of an RSB-75 salvo.
    Volley { target: i64, ammo: String },
    /// An ore's beam ends (its hash).
    Harvest(String),
    /// A special rocket reaches its target.
    Special { target: i64, rocket: String },
    /// Chain Impulse reaches its targets.
    Chain(Vec<i64>),
    /// Messages for later (the end of a look).
    Say(Vec<Msg>),
    /// A rocket reaches its target.
    Impact {
        target: i64,
        hit: bool,
        blow: lo_world::Blow,
        npc: Option<Value>,
    },
}

/// The pilot's guns and what is still in flight.
#[derive(Default)]
pub(crate) struct Fire {
    pub gun: Gun,
    pub later: Vec<(f64, Later)>,
}

impl Fire {
    pub fn harvesting(&self, hash: &str) -> bool {
        self.later
            .iter()
            .any(|(_, l)| matches!(l, Later::Harvest(h) if h == hash))
    }
}

impl Session {
    /// What the lasers are firing at.
    pub(crate) fn attacking(&self) -> Option<i64> {
        let a = self.attack.lock().unwrap_or_else(|e| e.into_inner());
        a.as_ref().map(|t| t.id)
    }

    pub(crate) fn uid(&self) -> i64 {
        self.game.lock().user_id().unwrap_or(0).max(0)
    }

    /// Neither destroyed nor jumping.
    pub(crate) fn can_fire(&self) -> bool {
        let p = self.game.lock();
        let hp = p.d["ship"].get("hitPoints").and_then(Value::as_f64);
        self.jump.is_none() && hp.unwrap_or(1.0) > 0.0
    }

    pub(crate) async fn aim_at(&self, target: i64) -> Option<lo_world::Aim> {
        let player = self.map.as_ref()?.player;
        let target = lo_core::EntityId(target.max(0) as u64);
        self.map_ask(|reply| lo_world::MapCmd::Aim {
            player,
            target,
            reply,
        })
        .await
        .flatten()
    }

    /// The target of a shot: an alien, a ship, or a Clan Battle Station's module.
    pub(crate) async fn target_at(&mut self, target: i64) -> Option<lo_world::Aim> {
        if self.at_module(target) {
            return self.aim_at_station(target).await;
        }
        self.aim_at(target).await
    }

    /// Why this target may not be attacked.
    pub(crate) async fn refused(&mut self, target: i64, aim: &lo_world::Aim) -> Option<Vec<Msg>> {
        if self.at_module(target) {
            return self.station_denied(target).await;
        }
        self.attack_error(target, aim)
    }

    /// `World.send`: the shield's look follows every shield update, or the client draws the bubble beside the ship.
    pub(crate) fn reply(&self, mut msgs: Vec<Msg>) {
        const SHIELD: &str = "AttributeShieldUpdateCommand";
        if msgs.is_empty() {
            return;
        }
        if msgs.iter().any(|(n, _)| n == SHIELD) {
            let look = self.game.skill_tree.shield_cmd(&mut self.game.lock());
            let with_look = |m: Msg| {
                let look = (m.0 == SHIELD).then(|| look.clone());
                std::iter::once(m).chain(look)
            };
            msgs = msgs.into_iter().flat_map(with_look).collect();
        }
        let _ = self.write(self.game.encode_msgs(msgs));
    }

    /// The shortcut items' current state (`menu_status`).
    pub(crate) fn menu_items(&self, p: &mut Profile, ids: &[&str], now: f64) -> Vec<Msg> {
        let game = &self.game;
        let ctx = templates::Ctx {
            items: &game.items,
            maps: &game.links,
            markers: &game.markers,
            cal: &game.cal,
            settings: &game.settings,
            now,
            hook: &|_| None,
            daily: None,
        };
        ids.iter()
            .filter_map(|id| templates::menu_status(&ctx, p, &self.menu, id))
            .map(|st| ("MenuItemStatusCommand".to_string(), Value::Object(st)))
            .collect()
    }

    /// `ammo_msgs`: the ammo's counters in the shortcut bar and the inventory.
    pub(crate) fn ammo_msgs(&self, p: &mut Profile, ammo: &str, now: f64) -> Vec<Msg> {
        let mut msgs = self.menu_items(p, &[ammo], now);
        msgs.push(shot::count_msg(p, ammo));
        msgs
    }

    /// `ammo_out`, with the shortcut items and the highlight of the ammo it changed to.
    fn ammo_out(
        &mut self,
        c: &shot::Ctx,
        p: &mut Profile,
        kind: &str,
        empty: &str,
        need: i64,
    ) -> (Option<String>, Vec<Msg>) {
        let game = self.game.clone();
        let (sub, tail) = shot::ammo_out(c, p, kind, empty, need, &|s| game.log(s));
        let mut msgs = Vec::new();
        if let Some(sub) = &sub {
            msgs = self.menu_items(p, &[empty, sub], c.now);
            msgs.extend(self.highlight_moves(kind, sub));
        }
        msgs.extend(tail);
        (sub, msgs)
    }

    /// `highlight_moves`: the laser ammo changed during an attack.
    fn highlight_moves(&mut self, kind: &str, ammo: &str) -> Vec<Msg> {
        let lit = self.fire.gun.lit.as_deref() == Some(ammo);
        if kind != "laser" || self.attacking().is_none() || lit {
            return Vec::new();
        }
        self.fire.gun.light(ammo)
    }

    /// `laser_start`: the attack begins; the shots leave from `fire_tick`.
    pub(crate) async fn laser_start(&mut self, target: i64) -> std::io::Result<()> {
        let Some(aim) = self.target_at(target).await else {
            return Ok(());
        };
        if let Some(denied) = self.refused(target, &aim).await {
            self.reply(denied);
            return Ok(());
        }
        if !self.can_fire() {
            return Ok(());
        }
        let now = lo_core::pytime::now();
        self.reveal(now);
        *self.selected.lock().unwrap_or_else(|e| e.into_inner()) = Some(target);
        *self.attack.lock().unwrap_or_else(|e| e.into_inner()) = Some(AttackTarget {
            id: target,
            name: aim.name,
        });
        self.fire.gun.next = self.fire.gun.next.max(now);
        let (uid, ammo) = {
            let p = self.game.lock();
            let ammo = p.d["selected"].get("laser").and_then(Value::as_str);
            (p.user_id().unwrap_or(0), ammo.map(str::to_string))
        };
        let mut msgs = ammo.map_or(Vec::new(), |a| self.fire.gun.light(&a));
        let (n, m) = self.game.items.legacy(&format!("0|n|LSH|{target}|{uid}"));
        msgs.push((n.to_string(), m));
        self.reply(msgs);
        Ok(())
    }

    /// `laser_stop`.
    pub(crate) fn laser_stop(&mut self) {
        *self.attack.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let mut msgs = vec![(
            "AttackAbortLaserCommand".to_string(),
            json!({"uid": self.uid()}),
        )];
        if let Some(lit) = self.fire.gun.lit.clone() {
            msgs.push(self.fire.gun.highlight(&lit, false));
        }
        self.reply(msgs);
    }

    /// The step of the pilot's weapons: what is in flight, then the next salvo when its time has come.
    pub(crate) async fn fire_tick(&mut self, now: f64) {
        let mut due = Vec::new();
        self.fire.later = std::mem::take(&mut self.fire.later)
            .into_iter()
            .filter_map(|(at, l)| {
                if at <= now {
                    due.push(l);
                    return None;
                }
                Some((at, l))
            })
            .collect();
        for l in due {
            match l {
                Later::Timer { group, ms, end } => {
                    if self.fire.gun.timers.get(&group) == Some(&end) {
                        self.reply(vec![shot::timer_msg(group, ms, false)]);
                    }
                }
                Later::Harvest(hash) => self.harvest_end(&hash).await,
                Later::Special { target, rocket } => self.special_hit(target, &rocket, now).await,
                Later::Chain(targets) => self.chain_impulse(targets, now).await,
                Later::Say(msgs) => self.reply(msgs),
                Later::Volley { target, ammo } => {
                    if self.attacking() == Some(target) && self.can_fire() {
                        let uid = self.uid();
                        let run = self.with_ctx(now, |_, c, p| {
                            vec![shot::laser_run(c, p, uid, target, &ammo)]
                        });
                        self.reply(run);
                    }
                }
                Later::Impact {
                    target,
                    hit,
                    blow,
                    npc,
                } => {
                    // a pilot hit in flight may have reached a safe zone, cloaked or jumped
                    if npc.is_none() && !self.at_module(target) {
                        let Some(aim) = self.target_at(target).await else {
                            continue;
                        };
                        if self.attack_error(target, &aim).is_some() {
                            continue;
                        }
                    }
                    if hit {
                        self.strike(target, blow, npc.as_ref(), now).await;
                    } else {
                        self.reply(vec![shot::missed_msg(target, 0)]);
                    }
                }
            }
        }
        if self.attacking().is_some() && self.can_fire() && now >= self.fire.gun.next {
            self.salvo(now).await;
        }
    }

    /// Runs `f` with the game data and the ship's current bonuses.
    pub(crate) fn with_ctx<T>(
        &mut self,
        now: f64,
        f: impl FnOnce(&mut Session, &shot::Ctx, &mut Profile) -> T,
    ) -> T {
        let game = self.game.clone();
        let mut p = game.lock();
        let mods = game.mods(&mut p, &mut self.rng, now);
        let ctx = shot::Ctx {
            items: &game.items,
            lasers: &game.lasers,
            skills: &game.skill_tree,
            settings: &game.settings,
            cal: &game.cal,
            mods: &mods,
            now,
        };
        f(self, &ctx, &mut p)
    }

    /// `hero_laser` / `side_laser`: one salvo at the target.
    async fn salvo(&mut self, now: f64) {
        let Some(target) = self.attacking() else {
            return;
        };
        let Some(aim) = self.target_at(target).await else {
            if self.at_module(target) {
                self.laser_stop();
            }
            *self.attack.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return;
        };
        let (pilot, module) = (aim.ship.is_some(), self.at_module(target));
        if let Some(denied) = self.refused(target, &aim).await {
            if !module {
                self.reply(denied);
            }
            self.laser_stop();
            return;
        }
        if aim.ship.is_some() {
            self.pvp_shot(target, now);
        }
        let game = self.game.clone();
        let cfg = &game.world_data.cfg["combat"];
        let chance = cfg["laser_hit_chance"].as_f64().unwrap_or(0.8);
        let (msgs, stop, shot) = self.with_ctx(now, |s, c, p| {
            let uid = p.user_id().unwrap_or(0);
            let range = shot::laser_range(c, p, game.combat.laser_range);
            let mut msgs = Vec::new();
            if aim.distance > range {
                if s.fire.gun.warned != Some(target) {
                    s.fire.gun.warned = Some(target);
                    msgs.push(shot::range_msg(target, range, shot::RANGE_LASER));
                    msgs.extend(s.fire.gun.combat_state(shot::OUT_OF_RANGE, now));
                }
                return (msgs, false, None);
            }
            if s.fire.gun.warned.take() == Some(target) {
                msgs.extend(s.fire.gun.combat_state(shot::CONTINUES, now));
            }
            let n = (shot::ship_lasers(p, c.lasers).len() + shot::drone_lasers(p, c.lasers).len())
                as i64;
            let ammo = p.d["selected"].get("laser").and_then(Value::as_str);
            let ammo = ammo.unwrap_or("").to_string();
            let slow = shot::slow(c.items, &ammo);
            if slow.is_some() && now < s.fire.gun.ready.get(&ammo).copied().unwrap_or(0.0) {
                return (msgs, false, None);
            }
            if n == 0 {
                game.log("   no laser shot: no laser equipped");
                msgs.push(c.items.stm("no_lasers_on_board", &[]));
                return (msgs, true, None);
            }
            if !shot::use_ammo(p, c.settings, &ammo, n) {
                // if it was changed, the next shot is with the new ammo
                let (sub, out) = s.ammo_out(c, p, "laser", &ammo, n);
                msgs.extend(out);
                return (msgs, sub.is_none(), None);
            }
            s.fire.gun.next = now + game.combat.laser_interval;
            msgs.extend(s.ammo_msgs(p, &ammo, now));
            if let Some((group, sec)) = slow {
                let ms = (sec * 1000.0) as i64;
                s.fire.gun.ready.insert(ammo.clone(), now + sec);
                s.countdown(group, ms, now);
                msgs.push(shot::timer_msg(group, ms, true));
            }
            msgs.push(shot::laser_run(c, p, uid, target, &ammo));
            if ammo == shot::RAPID_AMMO {
                for i in 1..shot::RAPID_VOLLEYS {
                    let volley = Later::Volley {
                        target,
                        ammo: ammo.clone(),
                    };
                    let at = now + shot::RAPID_STEP * i as f64;
                    s.fire.later.push((at, volley));
                }
            }
            p.ach("shot", json!({"weapon": "LASER"}));
            if aim.data.is_some() {
                p.ach(
                    "laser_types",
                    json!({"items": s.fire.gun.types(&ammo, now)}),
                );
            }
            let (chance, more) = shot::laser_chance(c, p, &mut s.fire.gun, chance);
            msgs.extend(more);
            let foe = aim.ship.as_ref();
            let chance = chance * (1.0 - foe.map_or(0.0, |s| s.evasion.clamp(0.0, 1.0)));
            let mut blow = None;
            if s.rng.random() < chance {
                let to = shot::Target {
                    name: &aim.name,
                    data: aim.data.as_ref(),
                    friend: foe.is_some()
                        && p.d["pilot"]["factionId"].as_i64() == Some(aim.faction as i64),
                    structure: module,
                };
                let d = shot::laser_damage(c, p, &mut s.fire.gun, &mut s.rng, &ammo, &to);
                let source = if aim.data.is_some() { "pve" } else { "pvp" };
                let k = c.settings.multiplier("player_damage", Some(source));
                let pierce = c.mods.get("shield_penetration").and_then(Value::as_f64);
                // `_hit` rounds a pilot's damage, `hit_npc` cuts an alien's
                let scale = |v: i64| match foe {
                    Some(s) => {
                        let k = k * (1.0 + s.laser_taken).max(0.0);
                        (v as f64 * k).round_ties_even() as i64
                    }
                    None if module => v,
                    None => (v as f64 * k) as i64,
                };
                blow = Some(lo_world::Blow {
                    damage: scale(d.normal),
                    shield: scale(d.shield),
                    attack_type: 1,
                    strike: d.crit,
                    pierce: pierce.unwrap_or(0.0),
                    ammo: ammo.clone(),
                    ..Default::default()
                });
            } else {
                msgs.push(shot::missed_msg(target, 1));
            }
            if stats::lab_bonus(c.items, p, 0) != 0.0 {
                msgs.extend(s.lab_spend(p, 0, n));
            }
            let ship = shot::ship_lasers(p, c.lasers);
            (msgs, false, Some((blow, ship)))
        });
        self.reply(msgs);
        if stop {
            self.laser_stop();
        }
        let Some((blow, ship)) = shot else {
            return;
        };
        self.fighting(now, 0.0);
        if let Some(blow) = blow {
            self.strike(target, blow, aim.data.as_ref(), now).await;
            // destroying a pilot or a module ends the attack
            if (pilot || module) && self.target_at(target).await.is_none() {
                self.laser_stop();
            }
            // LF-5 Anchorlock: a chance to slow the target down
            if aim.data.is_some()
                && let Some((chance, slow, sec)) = game.lasers.slow_proc(&ship)
                && self.rng.random() < chance
                && let Some(link) = &self.map
            {
                let _ = link.handle.try_send(lo_world::MapCmd::Effect {
                    player: None,
                    alien: Some(lo_core::EntityId(target.max(0) as u64)),
                    kind: "slow".into(),
                    sec,
                    value: json!(slow),
                    source: Some("lf-5-al".into()),
                });
            }
        }
        if module && self.target_at(target).await.is_none() {
            return;
        }
        // AROL-X fires the selected rocket by itself
        let auto = {
            let mut p = game.lock();
            let on =
                lo_game::combat_items::toggled(&game.items, &mut p, "equipment_extra_cpu_arol-x");
            truthy(&on)
        };
        if auto && now >= self.fire.gun.rocket_ready {
            let _ = self.rocket(target).await;
        }
        if !pilot {
            self.auto_launcher(target, now).await;
        }
        if !module {
            self.particle_auto(target, now).await;
        }
    }

    /// Starts a cooldown group's countdown; its end is sent when no newer shot restarted it.
    fn countdown(&mut self, group: i64, ms: i64, now: f64) {
        let end = now + ms as f64 / 1000.0;
        self.fire.gun.timers.insert(group, end);
        self.fire.later.push((end, Later::Timer { group, ms, end }));
    }

    /// The pilot is fighting (`attacked`, `last_combat`): `reload` is when the weapon could fire again.
    pub(crate) fn fighting(&mut self, now: f64, reload: f64) {
        *self.combat_at.lock().unwrap_or_else(|e| e.into_inner()) = now;
        let window = self.game.items.e["out_of_combat_sec"]
            .as_f64()
            .unwrap_or(5.0);
        self.attack_until = self.attack_until.max(now + window.max(reload + 1.0));
    }

    /// `lab_spend`: the laser or rocket upgrade runs down with the shots.
    pub(crate) fn lab_spend(&self, p: &mut Profile, part: i64, n: i64) -> Vec<Msg> {
        let key = part.to_string();
        let left = p.d["upgrades"][&key][1].as_i64().unwrap_or(0) - n;
        if left > 0 {
            p.d["upgrades"][&key][1] = json!(left);
        } else {
            for map in ["upgrades", "lab_clock"] {
                if let Some(u) = p.d[map].as_object_mut() {
                    u.shift_remove(&key);
                }
            }
            self.game.log(&format!("   upgrade finished: part {part}"));
        }
        p.mark_dirty();
        let mut msgs = Vec::new();
        if left <= 0 && part >= 2 {
            // the ship's speed or shield goes back to what it was
            let game = &self.game;
            msgs.extend(stats::apply_stats(
                &game.items,
                &game.ship_modules,
                &game.skill_tree,
                &game.settings,
                p,
                &mut Random::default(),
                lo_core::pytime::now(),
                Some(&game.cal),
            ));
        }
        msgs.push(self.game.shop.lab_cmd(p));
        msgs
    }

    /// The map applies a hit; the damage counts for the quests and the leeches give their share back.
    pub(crate) async fn strike(
        &mut self,
        target: i64,
        mut blow: lo_world::Blow,
        npc: Option<&Value>,
        now: f64,
    ) {
        blow.more = self.corrosion(target, now);
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return;
        };
        let (laser, ammo, normal) = (blow.attack_type == 1, blow.ammo.clone(), blow.damage);
        let kept = 1.0 - blow.lost;
        let answer = if self.at_module(target) {
            Some((0, self.station_struck(target, &blow).await))
        } else {
            self.map_ask(|reply| lo_world::MapCmd::Strike {
                player,
                target: lo_core::EntityId(target.max(0) as u64),
                blow,
                reply,
            })
            .await
        };
        let Some((dealt, drained)) = answer else {
            return;
        };
        let game = self.game.clone();
        let mut msgs = Vec::new();
        let mut back = (0, 0);
        {
            let mut p = game.lock();
            if dealt > 0 {
                match npc {
                    Some(d) => p.ach("damage", json!({"count": dealt, "npc": d["npc_id"]})),
                    None => p.ach("damage_player", json!({"count": dealt})),
                }
            }
            let uid = p.user_id().unwrap_or(0);
            let ship =
                |p: &Profile, k: &str| p.d["ship"].get(k).and_then(Value::as_i64).unwrap_or(0);
            let heal = |kind: &str, now: i64, gain: i64| {
                let (n, m) = game
                    .items
                    .legacy(&format!("0|A|HL|{uid}|{uid}|{kind}|{now}|{gain}"));
                (n.to_string(), m)
            };
            if drained > 0 && kept > 0.0 {
                let (sh, max) = (ship(&p, "shield"), ship(&p, "shieldMax"));
                let new = (sh + (drained as f64 * kept) as i64).min(max.max(sh));
                p.d["ship"]["shield"] = json!(new);
                p.mark_dirty();
                msgs.push((
                    "AttributeShieldUpdateCommand".to_string(),
                    json!({"shieldNow": new, "shieldMax": max}),
                ));
                if new > sh {
                    back.1 = new - sh;
                    msgs.push(heal("SHD", new, new - sh));
                }
            }
            // Energy Leech: a tenth of what an ordinary ammo deals
            let tech = &game.items.e["technology"];
            let kinds = tech["ammo_types"].as_array().into_iter().flatten();
            let ordinary = kinds.into_iter().any(|a| a.as_str() == Some(&ammo));
            let (hp, max) = (ship(&p, "hitPoints"), ship(&p, "hitMax"));
            if npc.is_some()
                && laser
                && ordinary
                && normal > 0
                && hp < max
                && lo_game::technology::is_active(&mut p, "tech_energy-leech", now)
            {
                let share = tech["items"]["tech_energy-leech"]["laser_hp"].as_f64();
                let new = ((hp as f64 + normal as f64 * share.unwrap_or(0.1)) as i64).min(max);
                p.d["ship"]["hitPoints"] = json!(new);
                p.mark_dirty();
                back.0 = new - hp;
                msgs.push((
                    "HitpointInfoCommand".to_string(),
                    json!({"hitpoints": new, "hitpointsMax": max, "nanoHull": ship(&p, "nanoHull"),
                           "nanoHullMax": ship(&p, "maxNanoHull")}),
                ));
                if back.0 > 0 {
                    msgs.push(heal("HPT", new, back.0));
                }
            }
        }
        self.reply(msgs);
        if back != (0, 0)
            && let Some(link) = &self.map
        {
            let _ = link.handle.try_send(lo_world::MapCmd::Refill {
                player,
                hp: back.0,
                shield: back.1,
            });
        }
    }

    /// `rocket` (`AttackRocketRequest`). The special rockets' own effects are not ported: they fly as ordinary ones at aliens.
    pub(crate) async fn rocket(&mut self, target: i64) -> std::io::Result<()> {
        let now = lo_core::pytime::now();
        if !self.can_fire() {
            return Ok(());
        }
        let Some(aim) = self.target_at(target).await else {
            return Ok(());
        };
        if let Some(denied) = self.refused(target, &aim).await {
            self.reply(denied);
            return Ok(());
        }
        let (npc, module) = (aim.data.is_some(), self.at_module(target));
        let game = self.game.clone();
        let selected = {
            let p = game.lock();
            let r = p.d["selected"].get("rocket").and_then(Value::as_str);
            r.unwrap_or("").to_string()
        };
        let row = &game.items.e["rockets"][selected.as_str()];
        let special = row.get("special").is_some_and(truthy);
        if special && module && !harms(row) {
            return Ok(());
        }
        if !npc && !module && (special || !row.is_object()) {
            let text = game.shop.reason_text("special_rocket_pvp");
            self.reply(vec![lo_game::shop::Shop::screen(text)]);
            return Ok(());
        }
        if !row.is_object() {
            return Ok(());
        }
        if special {
            let range = shot::rocket_range(&game.settings, &game.world_data.cfg, &selected);
            if aim.distance > range {
                self.reply(vec![shot::range_msg(target, range, shot::RANGE_ROCKET)]);
            } else {
                self.special_rocket(&selected, target, now).await;
            }
            return Ok(());
        }
        if now < self.fire.gun.rocket_ready - shot::ROCKET_ALLOWANCE {
            return Ok(());
        }
        let cfg = &game.world_data.cfg;
        let flight = cfg["combat"]["rocket_flight_sec"].as_f64().unwrap_or(0.8);
        let (msgs, reload) = self.with_ctx(now, |s, c, p| {
            let mut msgs = Vec::new();
            let range = shot::rocket_range(c.settings, cfg, &selected);
            if aim.distance > range {
                msgs.push(shot::range_msg(target, range, shot::RANGE_ROCKET));
                return (msgs, None);
            }
            let mut rocket = selected.clone();
            if !shot::use_ammo(p, c.settings, &rocket, 1) {
                // with the automatic change on, the same shot leaves with the new type
                let (sub, out) = s.ammo_out(c, p, "rocket", &rocket, 1);
                msgs.extend(out);
                match sub {
                    Some(sub) if shot::use_ammo(p, c.settings, &sub, 1) => rocket = sub,
                    _ => return (msgs, None),
                }
            }
            const PLT: &str = "ammunition_rocket_plt-2021";
            if (npc || module) && rocket != PLT && shot::ammo(p, PLT) > 0 {
                let kind = lo_game::tips::EQUIP_YOUR_ROCKETS;
                msgs.extend(lo_game::tips::show(c.settings, p, kind, &|l| game.log(l)));
            }
            p.ach("shot", json!({"weapon": "ROCKET_LAUNCHER"}));
            let base = cfg["combat"]["rocket_cooldown_ms"]
                .as_f64()
                .unwrap_or(4000.0);
            let ms = shot::rocket_ms(c, p, base);
            s.fire.gun.rocket_ready = now + ms as f64 / 1000.0;
            let base = cfg["combat"]["rocket_hit_chance"].as_f64().unwrap_or(0.8);
            let hit = s.rng.random() < shot::rocket_chance(c, p, &rocket, base);
            let uid = p.user_id().unwrap_or(0);
            msgs.extend(s.ammo_msgs(p, &rocket, now));
            msgs.push(shot::rocket_msg(c, p, uid, target, hit, &rocket));
            msgs.push(shot::timer_msg(shot::ROCKET_GROUP, ms, true));
            let own = p.d["pilot"].get("factionId").and_then(Value::as_i64);
            let foreign = own != Some(aim.faction as i64);
            let dmg = shot::rocket_damage(c, p, &mut s.rng, &rocket, npc, foreign, module);
            if stats::lab_bonus(c.items, p, 1) != 0.0 {
                msgs.extend(s.lab_spend(p, 1, 1));
            }
            let source = if npc { "pve" } else { "pvp" };
            let k = c.settings.multiplier("player_damage", Some(source));
            let pierce = c.mods.get("shield_penetration").and_then(Value::as_f64);
            let scaled = dmg as f64 * k;
            let scaled = if module {
                dmg as f64
            } else if npc {
                scaled
            } else {
                scaled.round_ties_even()
            };
            let blow = lo_world::Blow {
                damage: scaled as i64,
                attack_type: 0,
                pierce: pierce.unwrap_or(0.0),
                ammo: rocket,
                ..Default::default()
            };
            let impact = Later::Impact {
                target,
                hit,
                blow,
                npc: aim.data.clone(),
            };
            s.fire.later.push((now + flight, impact));
            s.countdown(shot::ROCKET_GROUP, ms, now);
            (msgs, Some(ms as f64 / 1000.0))
        });
        self.reply(msgs);
        if let Some(reload) = reload {
            self.reveal(now);
            if aim.ship.is_some() {
                self.pvp_shot(target, now);
            }
            self.fighting(now, reload + flight);
        }
        Ok(())
    }

    /// `menu_action` for an ammo of the shortcut bar -> whether it was one.
    pub(crate) async fn select_ammo(&mut self, item: &str, action: i64) -> std::io::Result<bool> {
        let game = self.game.clone();
        let kind = match lo_game::combat_items::ammo_kind(&game.items, item) {
            Some(k @ ("laser" | "rocket" | "launcher")) => k,
            Some(k @ ("slug" | "gsp")) => {
                self.particle_menu(item, k, action).await;
                return Ok(true);
            }
            _ => return Ok(false),
        };
        if !(0..=1).contains(&action) {
            return Ok(true);
        }
        let (old, have, quick) = {
            let p = game.lock();
            let old = p.d["selected"].get(kind).and_then(Value::as_str);
            // Settings > "Start and stop attacks using the shortcut bar"
            let quick = p.gameplay("quickslotStopAttack")
                && p.d["autopilot"].get("state").and_then(Value::as_i64) != Some(0);
            let old = old.unwrap_or("").to_string();
            (old, shot::ammo(&p, item), quick)
        };
        let quick = quick && action == 1 && kind == "laser";
        let target = *self.selected.lock().unwrap_or_else(|e| e.into_inner());
        if quick && item == old {
            if self.attacking().is_some() {
                game.log("   attack with shortcut stopped");
                self.laser_stop();
            } else if have > 0
                && let Some(t) = target
            {
                self.quick_start(t).await?;
            }
            return Ok(true);
        }
        if item == old || have <= 0 {
            return Ok(true);
        }
        let now = lo_core::pytime::now();
        let mut msgs = {
            let mut p = game.lock();
            p.d["selected"][kind] = json!(item);
            p.mark_dirty();
            self.menu_items(&mut p, &[&old, item], now)
        };
        msgs.extend(self.highlight_moves(kind, item));
        self.reply(msgs);
        game.log(&format!("   {kind} ammo: {item}"));
        if quick
            && self.attacking().is_none()
            && let Some(t) = target
        {
            self.quick_start(t).await?;
        }
        // an ammo with its own cooldown fires at once instead of waiting for the next salvo
        let ready = self.fire.gun.ready.get(item).copied().unwrap_or(0.0);
        if kind == "laser"
            && shot::slow(&game.items, item).is_some()
            && self.attacking().is_some()
            && self.can_fire()
            && now >= ready
        {
            game.log(&format!("   instant shot: {item}"));
            self.salvo(now).await;
        }
        Ok(true)
    }

    async fn quick_start(&mut self, target: i64) -> std::io::Result<()> {
        self.laser_start(target).await?;
        if self.attacking().is_some() {
            self.game.log(&format!("   attack with shortcut: {target}"));
        }
        Ok(())
    }
}

/// A special rocket that also damages a structure.
pub(crate) fn harms(row: &Value) -> bool {
    ["damage", "shield_damage"]
        .iter()
        .any(|k| row.get(*k).is_some_and(truthy))
}
