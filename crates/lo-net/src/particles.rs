//! The pilot's particle cannons and Singularity Drive (`particle.Shot`): the slug or the GSP of the shortcut bar, the RG-SL and AGS-X
//! CPUs that fire them with the lasers, and what stays afterwards (the drive's field, Nidhogg's corrosion, Midas' hold).
//!
//! They fire at aliens and at the bots' ships, as in OpenOrbit: not at another player.

use super::*;
use lo_game::{combat_items as items, shot};
use lo_world::Pos;
use std::collections::HashMap;

const CANNON_ATTACK: i32 = 21;
const DRIVE_ATTACK: i32 = 22;
const THERMAL_LOOK: i64 = 8;
const ELECTRO_LOOK: i64 = 9;
const CORROSIVE_LOOK: i64 = 146;
const AURUM_LOOK: i64 = 163;
/// The cooldown groups of the shortcut bar.
const COOLDOWN_CANNON: i64 = 60;
const COOLDOWN_DRIVE: i64 = 61;
const CPU_CANNON: &str = "equipment_extra_cpu_rg-sl";
const CPU_DRIVE: &str = "equipment_extra_cpu_ags-x";
/// The Stagnation resonator's slow ends this long after leaving the field.
const SLOW_SEC: f64 = 1.2;

/// A Singularity Drive's field, at work.
struct Zone {
    at: Pos,
    next: f64,
    end: f64,
    damage: f64,
    target: i64,
    look: i64,
    area: f64,
    slow: f64,
    /// Adhesion: it follows its target.
    follows: bool,
    /// Aftershock: the damage at the end, and its reach.
    after: Option<(f64, f64)>,
}

#[derive(Default)]
pub(crate) struct Particles {
    zones: Vec<Zone>,
    /// Target -> stacks and their end.
    corrosive: HashMap<i64, (f64, f64)>,
    /// Target -> the end of Midas' hold, and of the time it cannot be held again.
    held: HashMap<i64, (f64, f64)>,
}

/// Something these weapons may hit.
#[derive(Clone)]
struct Foe {
    id: i64,
    at: Pos,
    /// An alien's type.
    npc: Option<Value>,
    shell: lo_world::msg::Shell,
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn look(id: i64, modifier: i64, n: i64, on: bool) -> Msg {
    (
        "VisualModifierCommand".to_string(),
        json!({"userId": id, "modifier": modifier, "attribute": n, "additionalAttribute": "", "count": n, "activated": on}),
    )
}

fn visual(kind: i64, from: i64, to: &[i64]) -> Msg {
    (
        "PlayVisualEffectCommand".to_string(),
        json!({"activatorId": from, "targetIds": to, "visualEffect": kind}),
    )
}

impl Session {
    /// The part more the pilot's damage does to a corroded target.
    pub(crate) fn corrosion(&self, target: i64, now: f64) -> f64 {
        let on = self.particles.corrosive.get(&target);
        let ratio = &self.game.particle.d["cannon_common"]["abrasion"]["ratio"];
        on.filter(|k| now < k.1).map_or(0.0, |k| k.0 * num(ratio))
    }

    /// `menu`: a slug or a GSP of the shortcut bar is chosen, and fired if there is a target.
    pub(crate) async fn particle_menu(&mut self, item: &str, kind: &str, action: i64) {
        if !(0..=1).contains(&action) {
            return;
        }
        let now = lo_core::pytime::now();
        let game = self.game.clone();
        let msgs = {
            let mut p = game.lock();
            let old = p.d["selected"][kind].as_str().unwrap_or("").to_string();
            if item != old && shot::ammo(&p, item) > 0 {
                p.d["selected"][kind] = json!(item);
                p.mark_dirty();
                let name = if kind == "slug" { "slug" } else { "GSP" };
                game.log(&format!("   {name} selected: {item}"));
                self.menu_items(&mut p, &[&old, item], now)
            } else {
                Vec::new()
            }
        };
        self.reply(msgs);
        // a single click in the item bar only chooses
        let target = *self.selected.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(target) = target.filter(|_| action == 1) {
            if kind == "slug" {
                self.fire_cannon(target, item, false, now).await;
            } else {
                self.fire_drive(target, item, false, now).await;
            }
        }
    }

    /// `auto`: the CPUs fire with the lasers.
    pub(crate) async fn particle_auto(&mut self, target: i64, now: f64) {
        let [slug, gsp] = {
            let mut p = self.game.lock();
            let sets = [
                (CPU_CANNON, COOLDOWN_CANNON, "slug"),
                (CPU_DRIVE, COOLDOWN_DRIVE, "gsp"),
            ];
            sets.map(|(cpu, group, kind)| {
                let on = truthy(&items::toggled(&self.game.items, &mut p, cpu));
                let ready = self.ready(&p, &json!(group), now);
                let chosen = p.d["selected"][kind].as_str().map(str::to_string);
                chosen.filter(|_| on && ready)
            })
        };
        if let Some(slug) = slug {
            self.fire_cannon(target, &slug, true, now).await;
        }
        if let Some(gsp) = gsp {
            self.fire_drive(target, &gsp, true, now).await;
        }
    }

    /// The target of these weapons, and how far it is.
    async fn foe(&mut self, id: i64) -> Option<(Foe, f64)> {
        let aim = self.aim_at(id).await?;
        let shell = match (&aim.data, &aim.ship) {
            (Some(_), _) => Default::default(),
            (None, Some(s)) if self.attack_error(id, &aim).is_none() => s.shell?,
            _ => return None,
        };
        let foe = Foe {
            id,
            at: aim.at,
            npc: aim.data,
            shell,
        };
        Some((foe, aim.distance))
    }

    /// `ally`: the panel spares these when "Particle weapons hit allies" is off.
    fn spared(&self, aim: &lo_world::Aim, player: lo_core::PlayerId) -> bool {
        if self.game.settings.switch("particle_allies") {
            return false;
        }
        let (faction, clan) = {
            let p = self.game.lock();
            let n = |k: &str| p.d["pilot"][k].as_i64().unwrap_or(0);
            (n("factionId"), n("clanId"))
        };
        let theirs = aim.ship.as_ref().map_or(0, |s| s.clan);
        if i64::from(aim.faction) == faction || self.same_group(player.0 as i64) {
            return true;
        }
        if clan == 0 || theirs == 0 {
            return false;
        }
        let ties = self.game.clans().relations(clan, lo_core::pytime::now());
        clan == theirs || ties.iter().any(|t| t.0 == theirs && matches!(t.1, 1 | 2))
    }

    /// `others`: those an area effect catches, the nearest first.
    async fn foes_near(&mut self, at: Pos, radius: f64, skip: &[i64]) -> Vec<Foe> {
        let near = self.around().await;
        let mut out = Vec::new();
        for a in near.aliens {
            let id = a.id.0 as i64;
            if !a.friendly && !skip.contains(&id) && a.at.distance(at) <= radius {
                out.push(Foe {
                    id,
                    at: a.at,
                    npc: Some(a.data),
                    shell: Default::default(),
                });
            }
        }
        for s in near.ships {
            let id = s.id.0 as i64;
            if skip.contains(&id) || s.at.distance(at) > radius {
                continue;
            }
            let Some(aim) = self.aim_at(id).await else {
                continue;
            };
            let shell = aim.ship.as_ref().and_then(|s| s.shell);
            let may = self.attack_error(id, &aim).is_none() && !self.spared(&aim, s.player);
            if let Some(shell) = shell.filter(|_| may) {
                out.push(Foe {
                    id,
                    at: s.at,
                    npc: None,
                    shell,
                });
            }
        }
        out.sort_by(|a, b| a.at.distance(at).total_cmp(&b.at.distance(at)));
        out
    }

    /// `hit_npc` by one of these weapons.
    async fn particle_hit(&mut self, foe: &Foe, damage: i64, look: (i32, i64, bool), now: f64) {
        let (attack_type, cannon, strike) = look;
        let source = if foe.npc.is_some() { "pve" } else { "bot" };
        let (damage, pierce) = self.with_ctx(now, |_, c, _| {
            let k = c.settings.multiplier("player_damage", Some(source));
            let pierce = c.mods.get("shield_penetration").map_or(0.0, num);
            ((damage as f64 * k) as i64, pierce)
        });
        self.fighting(now, 0.0);
        let blow = lo_world::Blow {
            damage,
            attack_type,
            cannon,
            strike,
            pierce,
            ..Default::default()
        };
        self.strike(foe.id, blow, foe.npc.as_ref(), now).await;
    }

    /// Why a shot does not leave; the pilot's own click is logged.
    fn withheld(&self, what: &str, ammo: &str, why: &str, auto: bool) {
        if !auto {
            let line = format!("   {what} not fired ({ammo}): {why}");
            self.game.log(&line);
        }
    }

    // ------------------------------------------------------------ the cannons
    async fn fire_cannon(&mut self, target: i64, slug: &str, auto: bool, now: f64) {
        let game = self.game.clone();
        let rules = &game.particle.d["cannon_common"];
        let row = &game.particle.d["slugs"][slug];
        let Some(element) = row["element"].as_str().filter(|_| self.can_fire()) else {
            return;
        };
        let Some((foe, distance)) = self.foe(target).await else {
            return;
        };
        let range = num(&rules["range"]) * game.settings.multiplier("weapon_range", None);
        let peace = self.in_peace();
        let fired = self.with_ctx(now, |s, c, p| {
            let iid = game.particle.cannon_for(p, element);
            let none = format!("no {element} cannon equipped");
            let why = if iid.is_none() {
                none.as_str()
            } else if !s.ready(p, &json!(COOLDOWN_CANNON), now) {
                "cooldown"
            } else if shot::ammo(p, slug) <= 0 {
                "no ammo"
            } else if peace {
                "safe zone"
            } else if distance > range {
                "out of range"
            } else {
                ""
            };
            let Some(iid) = iid.filter(|_| why.is_empty()) else {
                s.withheld("cannon", slug, why, auto);
                return None;
            };
            shot::use_ammo(p, c.settings, slug, 1);
            let loot = p.d["items"][iid.to_string()].as_str().unwrap_or("");
            let cannon = game.particle.d["cannons"][loot].clone();
            let more = |k: &str| c.mods.get(k).map_or(0.0, num);
            let sec = num(&rules["interval_sec"]) * (1.0 + more("cannon_cooldown")).max(0.1);
            let mut msgs = vec![s.particle_cool(c, p, COOLDOWN_CANNON, sec)];
            let bonus = (more("cannon_hit"), more("top"));
            let shot = game
                .particle
                .cannon_shot(&game.items, p, iid, slug, bonus, &mut s.rng);
            msgs.extend(s.ammo_msgs(p, slug, now));
            let uid = p.user_id().unwrap_or(0);
            msgs.push((
                "CannonAttackCommand".to_string(),
                json!({"cannonType": cannon["cannonType"], "hit": shot.is_some(), "attackerId": uid, "attackedId": target}),
            ));
            p.ach("shot", json!({"weapon": "CANNON"}));
            Some((msgs, cannon, shot))
        });
        let Some((mut msgs, cannon, shot)) = fired else {
            return;
        };
        self.fighting(now, num(&rules["interval_sec"]));
        let Some((damage, crit)) = shot else {
            msgs.push(shot::missed_msg(target, i64::from(CANNON_ATTACK)));
            self.reply(msgs);
            return;
        };
        self.reply(msgs);
        let kind = cannon["cannonType"].as_i64().unwrap_or(0);
        let damage = foe.shell.after_cannon(damage, element) as i64;
        self.particle_hit(&foe, damage, (CANNON_ATTACK, kind, crit), now)
            .await;
        match element {
            "thermal" => {
                let s = &rules["splash"];
                let mut near = self.foes_near(foe.at, num(&s["radius"]), &[target]).await;
                near.truncate(num(&s["target"]) as usize);
                if near.is_empty() {
                    return;
                }
                let ids: Vec<i64> = near.iter().map(|n| n.id).collect();
                self.reply(vec![visual(THERMAL_LOOK, target, &ids)]);
                let part = (damage as f64 * num(&s["ratio"])) as i64;
                for n in near {
                    self.particle_hit(&n, part, (CANNON_ATTACK, kind, false), now)
                        .await;
                }
            }
            "corrosive" => {
                let a = &rules["abrasion"];
                let old = self.particles.corrosive.get(&target);
                let stacks = old.filter(|k| now < k.1).map_or(0.0, |k| k.0) + 1.0;
                let stacks = stacks.min(num(&a["multiplier"]));
                let until = now + num(&a["sec"]);
                self.particles.corrosive.insert(target, (stacks, until));
                if self.aim_at(target).await.is_some() {
                    self.reply(vec![look(target, CORROSIVE_LOOK, stacks as i64, true)]);
                }
            }
            "electro" => {
                let z = &rules["chain"];
                let (mut chain, mut seen, mut from) = (Vec::new(), vec![target], foe.at);
                while seen.len() < num(&z["target"]) as usize {
                    let near = self.foes_near(from, num(&z["radius"]), &seen).await;
                    let Some(n) = near.into_iter().next() else {
                        break;
                    };
                    seen.push(n.id);
                    from = n.at;
                    chain.push(n);
                }
                if chain.is_empty() {
                    return;
                }
                self.reply(vec![visual(ELECTRO_LOOK, target, &seen[1..])]);
                let mut damage = damage;
                for n in chain {
                    damage = (damage as f64 * (1.0 - num(&z["reduction"]))) as i64;
                    self.particle_hit(&n, damage, (CANNON_ATTACK, kind, false), now)
                        .await;
                }
            }
            _ => self.immobilize(&foe, &cannon["immobilize"], now).await,
        }
    }

    /// Midas: a chance to hold its target in place, which cannot be held again for a while.
    async fn immobilize(&mut self, foe: &Foe, rule: &Value, now: f64) {
        let chance = num(&rule["chance"]);
        let held = self.particles.held.get(&foe.id);
        let still = foe.npc.as_ref().is_some_and(|n| num(&n["speed"]) <= 0.0);
        if chance <= 0.0 || still || held.is_some_and(|h| now < h.1) {
            return;
        }
        if self.aim_at(foe.id).await.is_none() || self.rng.random() >= chance {
            return;
        }
        let sec = num(&rule[if foe.npc.is_some() {
            "pve_sec"
        } else {
            "pvp_sec"
        }]);
        let free = now + num(&rule["immunity_sec"]);
        self.particles.held.insert(foe.id, (now + sec, free));
        self.foe_effect(foe, "immobile", sec, json!(1.0), "aurum");
        self.reply(vec![look(foe.id, AURUM_LOOK, 0, true)]);
    }

    fn foe_effect(&self, foe: &Foe, kind: &str, sec: f64, value: Value, source: &str) {
        let id = foe.id.max(0) as u64;
        let alien = foe.npc.is_some();
        self.tell(lo_world::MapCmd::Effect {
            player: (!alien).then_some(lo_core::PlayerId(id)),
            alien: alien.then_some(lo_core::EntityId(id)),
            kind: kind.into(),
            sec,
            value,
            source: Some(source.into()),
        });
    }

    // ------------------------------------------------------------ the drive
    async fn fire_drive(&mut self, target: i64, gsp: &str, auto: bool, now: f64) {
        let game = self.game.clone();
        let rules = &game.particle.d["drive_common"];
        let power = game.particle.d["gsp"].get(gsp).map(num);
        let Some(more) = power.filter(|_| self.can_fire()) else {
            return;
        };
        let Some((foe, distance)) = self.foe(target).await else {
            return;
        };
        let range = num(&rules["range"]) * game.settings.multiplier("weapon_range", None);
        let peace = self.in_peace();
        let fired = self.with_ctx(now, |s, c, p| {
            let drive = game.particle.drive_power(p, &mut s.rng);
            let why = if drive.count == 0 {
                "no drive equipped"
            } else if !s.ready(p, &json!(COOLDOWN_DRIVE), now) {
                "cooldown"
            } else if shot::ammo(p, gsp) < drive.count {
                "not enough GSP"
            } else if peace {
                "safe zone"
            } else if distance > range {
                "out of range"
            } else {
                ""
            };
            if !why.is_empty() {
                s.withheld("drive", gsp, why, auto);
                return None;
            }
            shot::use_ammo(p, c.settings, gsp, drive.count);
            let mut msgs = vec![s.particle_cool(c, p, COOLDOWN_DRIVE, num(&rules["cooldown_sec"]))];
            msgs.extend(s.ammo_msgs(p, gsp, now));
            // Hyperion's Quantum Amplifier
            let bonus = lo_game::ship_ability::take(&game.items, p, "next_gsp");
            let strike = game.resonator.strike_mods(p, &mut s.rng);
            p.ach("shot", json!({"weapon": "DRIVE"}));
            Some((msgs, drive, bonus, strike))
        });
        let Some((mut msgs, drive, bonus, strike)) = fired else {
            return;
        };
        self.fighting(now, num(&rules["cooldown_sec"]));
        let looks = &rules["effect"][drive.best.to_string()];
        let field = lo_game::particle::resonate(
            drive.damage * more * (1.0 + bonus),
            drive.area,
            num(&rules["duration_sec"]),
            &strike,
        );
        let zone = Zone {
            at: foe.at,
            next: now,
            end: now + field.sec,
            damage: field.damage,
            target,
            look: looks[1].as_i64().unwrap_or(0),
            area: field.area,
            slow: field.slow,
            follows: field.follows,
            after: field.after,
        };
        msgs.push(visual(
            looks[0].as_i64().unwrap_or(0),
            self.uid(),
            &[target],
        ));
        msgs.push(look(target, zone.look, 0, true));
        self.reply(msgs);
        self.particles.zones.push(zone);
        self.fields(now).await;
    }

    /// A second of each field whose time has come.
    async fn fields(&mut self, now: f64) {
        let hit = num(&self.game.particle.d["drive_common"]["hit"]);
        let mut zones = std::mem::take(&mut self.particles.zones);
        for z in zones.iter_mut().filter(|z| now >= z.next) {
            z.next = now + 1.0;
            if z.follows
                && let Some(aim) = self.aim_at(z.target).await
            {
                z.at = aim.at;
            }
            for foe in self.foes_near(z.at, z.area, &[]).await {
                if !self.can_fire() {
                    break;
                }
                if z.slow > 0.0 {
                    self.foe_effect(&foe, "slow", SLOW_SEC, json!(z.slow), "resonator");
                }
                if self.rng.random() < hit {
                    let damage = foe.shell.after_drive(z.damage) as i64;
                    self.particle_hit(&foe, damage, (DRIVE_ATTACK, 0, false), now)
                        .await;
                }
            }
        }
        self.particles.zones = zones;
    }

    /// `clear`: the pilot left or was destroyed, the fields go.
    pub(crate) fn particle_clear(&mut self) {
        let zones = std::mem::take(&mut self.particles.zones);
        let off = zones.iter().map(|z| look(z.target, z.look, 0, false));
        self.reply(off.collect());
    }

    pub(crate) async fn particle_tick(&mut self, now: f64) {
        if !self.particles.zones.is_empty() {
            let hull = num(&self.game.lock().d["ship"]["hitPoints"]);
            if hull <= 0.0 || self.jump.is_some() {
                self.particle_clear();
            }
            let zones = std::mem::take(&mut self.particles.zones);
            let (over, on) = zones.into_iter().partition(|z| now >= z.end);
            self.particles.zones = on;
            let over: Vec<Zone> = over;
            for z in over {
                self.reply(vec![look(z.target, z.look, 0, false)]);
                let Some((damage, area)) = z.after else {
                    continue;
                };
                for foe in self.foes_near(z.at, area, &[]).await {
                    self.particle_hit(&foe, damage as i64, (DRIVE_ATTACK, 0, false), now)
                        .await;
                }
            }
            self.fields(now).await;
        }
        let mut off = Vec::new();
        for (id, h) in &mut self.particles.held {
            if h.0 > 0.0 && now >= h.0 {
                h.0 = 0.0;
                off.push((*id, AURUM_LOOK));
            }
        }
        self.particles.held.retain(|_, h| now < h.1);
        let worn = self.particles.corrosive.iter();
        off.extend(
            worn.filter(|(_, k)| now >= k.1)
                .map(|(id, _)| (*id, CORROSIVE_LOOK)),
        );
        self.particles.corrosive.retain(|_, k| now < k.1);
        for (id, l) in off {
            if self.aim_at(id).await.is_some() {
                self.reply(vec![look(id, l, 0, false)]);
            }
        }
    }
}
