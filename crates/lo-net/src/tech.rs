//! The technology items at work (`technology.Technology`): Chain Impulse, NPC Nuke, Burning Trail, Backup Shield, Battle Repair Bot, …
//!
//! What only changes a number elsewhere is read from the profile there: Precision Targeter and Versus Laser Overdrive in `shot`,
//! Energy Leech in `fire`, the Emergency Reserves and the Anti-Mine Transmitter in the map's `Defense`.

use super::*;
use crate::fire::Later;
use lo_game::technology as tech;
use lo_world::Pos;

const ATTACK_ROCKET: i32 = 0;
const ATTACK_LASER: i32 = 1;
const ATTACK_ECI: i32 = 5;
/// Burning Trail's charge: design 1 for its pilot (red), 2 for the others (orange).
const TRAIL_ASSET: i64 = 61;
const TRAIL_BASE: i64 = 158_700_000;
const CHAIN_DELAY: f64 = 0.3;

struct Charge {
    at: Pos,
    end: f64,
    id: i64,
}

struct Nuke {
    next: f64,
    left: i64,
}

/// What runs on this map; the timers themselves are in the profile.
#[derive(Default)]
pub(crate) struct Tech {
    /// Timed active item -> its end.
    ending: Vec<(String, f64)>,
    /// Item cooling down -> when it is ready.
    waiting: Vec<(String, f64)>,
    next_second: f64,
    charges: Vec<Charge>,
    /// The seconds Burning Trail has run, the charges it has laid.
    trail_sec: i64,
    trail_seq: i64,
    nuke: Option<Nuke>,
    started: bool,
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn on_map(cfg: &Value, map_id: i64) -> bool {
    let only = cfg["map_only"].as_array().filter(|m| !m.is_empty());
    only.is_none_or(|m| m.iter().any(|v| v.as_i64() == Some(map_id)))
}

impl Tech {
    /// A new map: what was running goes on.
    pub fn new(game: &Player, map_id: i64, now: f64) -> Tech {
        let mut t = Tech::default();
        let mut p = game.lock();
        for (item, end, ready) in tech::timers(&p) {
            let cfg = &game.items.e["technology"]["items"][&item];
            let mut end = end;
            if now < end && !on_map(cfg, map_id) {
                // Versus Laser Overdrive stops outside the Vortex of Greed
                tech::end_now(&mut p, &item, now);
                end = now;
            }
            if now < end {
                if item == "tech_npc-nuke" {
                    let (sec, every) = (num(&cfg["duration_sec"]), num(&cfg["interval_sec"]));
                    let (start, total) = (end - sec, (sec / every).floor());
                    let done = ((now - start) / every).floor().clamp(0.0, total);
                    t.nuke = Some(Nuke {
                        next: start + (done + 1.0) * every,
                        left: (total - done) as i64,
                    });
                }
                t.ending.push((item, end));
            } else if now < ready {
                t.waiting.push((item, ready));
            }
        }
        t
    }
}

impl Session {
    fn tech_cfg(&self, item: &str) -> Value {
        self.game.items.e["technology"]["items"][item].clone()
    }

    pub(crate) fn tech_look(&self, item: &str, on: bool) -> Vec<Msg> {
        let look = &self.game.items.e["technology"]["items"][item]["visual"];
        if !truthy(look) {
            return Vec::new();
        }
        vec![(
            "VisualModifierCommand".to_string(),
            json!({"userId": self.uid(), "modifier": look, "attribute": 0, "additionalAttribute": "", "count": 0,
                   "activated": on}),
        )]
    }

    pub(crate) async fn around(&self) -> lo_world::Around {
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return Default::default();
        };
        self.map_ask(|reply| lo_world::MapCmd::Around { player, reply })
            .await
            .unwrap_or_default()
    }

    /// `hit_npc` by a technology on each of them.
    pub(crate) async fn tech_hits(
        &mut self,
        hits: &[&lo_world::Near],
        damage: i64,
        kind: i32,
        now: f64,
    ) {
        let shield_only = kind == ATTACK_ECI;
        let (damage, pierce) = self.with_ctx(now, |_, c, _| {
            let k = c.settings.multiplier("player_damage", Some("pve"));
            let pierce = c.mods.get("shield_penetration").map_or(0.0, num);
            ((damage as f64 * k) as i64, pierce)
        });
        for n in hits.iter().filter(|n| !n.friendly) {
            let mut blow = lo_world::Blow {
                attack_type: kind,
                pierce,
                lost: 1.0,
                ..Default::default()
            };
            if shield_only {
                blow.shield = damage;
            } else {
                blow.damage = damage;
            }
            self.fighting(now, 0.0);
            self.strike(n.id.0 as i64, blow, Some(&n.data), now).await;
        }
    }

    /// Chain Impulse reaches its targets.
    pub(crate) async fn chain_impulse(&mut self, targets: Vec<i64>, now: f64) {
        let damage = self.tech_cfg("tech_chain-impulse")["damage"]
            .as_i64()
            .unwrap_or(0);
        for id in targets {
            let near = self.around().await;
            let n = near.aliens.iter().find(|n| n.id.0 as i64 == id);
            if let Some(n) = n {
                self.tech_hits(&[n], damage, ATTACK_ECI, now).await;
            }
            if self.aim_at(id).await.is_none() && n.is_none_or(|n| !n.friendly) {
                self.game.lock().ach("chain_kill", json!({}));
            }
        }
    }

    /// `activate`: a click on a technology item.
    pub(crate) async fn tech_activate(&mut self, item: &str) {
        let now = lo_core::pytime::now();
        let game = self.game.clone();
        let cfg = self.tech_cfg(item);
        let ready = {
            let mut p = game.lock();
            let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
            let allowed = cfg.is_object()
                && tech::count(&p, item) > 0.0
                && num(&p.d["ship"]["hitPoints"]) > 0.0
                && self.jump.is_none()
                && !tech::echoes_map(&game.items, map_id)
                && on_map(&cfg, map_id);
            allowed.then(|| tech::timer_fields(&mut p, item, now).activatable)
        };
        match ready {
            None => return game.log(&format!("   technology unavailable: {item}")),
            Some(false) => {
                let msg = tech::timer_msg(&mut game.lock(), item, now);
                return self.reply(vec![msg]);
            }
            Some(true) => {}
        }
        let Some(mut msgs) = self.tech_start(item, &cfg, now).await else {
            return game.log(&format!("   technology useless right now: {item}"));
        };
        let (sec, cooldown) = {
            let k = game
                .settings
                .multiplier("skill_cooldown", Some("technology"));
            (num(&cfg["duration_sec"]), num(&cfg["cooldown_sec"]) * k)
        };
        if sec > 0.0 {
            self.tech.ending.retain(|(i, _)| i != item);
            self.tech.ending.push((item.to_string(), now + sec));
        } else {
            self.tech.waiting.retain(|(i, _)| i != item);
            self.tech.waiting.push((item.to_string(), now + cooldown));
        }
        let left = {
            let mut p = game.lock();
            if !game.settings.switch("infinite_technology") {
                tech::add(&mut p, item, -1);
            }
            p.ach("spend", json!({"loot": item, "count": 1}));
            tech::start_timer(&mut p, item, sec, cooldown, now);
            msgs.push(tech::timer_msg(&mut p, item, now));
            msgs.extend(self.menu_items(&mut p, &[item], now));
            tech::count(&p, item)
        };
        self.reply(msgs);
        self.push_defense(now);
        game.log(&format!("   technology: {item} ({left} left)"));
    }

    /// `start`: the item's first effect, or `None` when it would do nothing now.
    async fn tech_start(&mut self, item: &str, cfg: &Value, now: f64) -> Option<Vec<Msg>> {
        if let Some(add) = cfg["shield"].as_f64() {
            {
                let p = self.game.lock();
                let g = &p.d["ship"];
                if num(&g["shield"]) >= num(&g["shieldMax"]) {
                    return None;
                }
            }
            let old = cfg["old"].as_str().unwrap_or("");
            let mut msgs = vec![self.legacy(&format!("0|n|A|S|{old}|{}", self.uid()))];
            msgs.extend(self.heal(0.0, add));
            return Some(msgs);
        }
        match item {
            "tech_chain-impulse" => {
                let near = self.around().await;
                let mut near: Vec<(f64, i64)> = near
                    .aliens
                    .iter()
                    .map(|n| (n.at.distance(near.ship), n.id.0 as i64))
                    .filter(|(d, _)| *d <= num(&cfg["radius"]))
                    .collect();
                near.sort_by(|a, b| a.0.total_cmp(&b.0));
                near.truncate(cfg["target"].as_u64().unwrap_or(0) as usize);
                if near.is_empty() {
                    return None;
                }
                let ids: Vec<i64> = near.iter().map(|(_, id)| *id).collect();
                let list: Vec<String> = ids.iter().map(i64::to_string).collect();
                let msg = self.legacy(&format!("0|n|ECI|1|{}|{}", self.uid(), list.join("|")));
                self.fire.later.push((now + CHAIN_DELAY, Later::Chain(ids)));
                self.fighting(now, 0.0);
                return Some(vec![msg]);
            }
            "tech_npc-nuke" => {
                let every = num(&cfg["interval_sec"]);
                self.tech.nuke = Some(Nuke {
                    next: now + every,
                    left: (num(&cfg["duration_sec"]) / every) as i64,
                });
                return Some(vec![self.game.items.stm("tech_used_NNK", &[])]);
            }
            "tech_speed-burst" => {
                if let Some(link) = &self.map {
                    let _ = link.handle.try_send(lo_world::MapCmd::Effect {
                        player: Some(link.player),
                        alien: None,
                        kind: "speed_up".into(),
                        sec: num(&cfg["duration_sec"]),
                        value: cfg["speed"].clone(),
                        source: Some(item.into()),
                    });
                }
            }
            "tech_burning-trail" => {
                self.clear_trail();
                self.tech.trail_sec = 0;
            }
            _ => {}
        }
        Some(self.tech_look(item, true))
    }

    /// The step of the technologies.
    pub(crate) async fn tech_tick(&mut self, now: f64) {
        let game = self.game.clone();
        if self.tech.ending.is_empty()
            && self.tech.waiting.is_empty()
            && self.tech.charges.is_empty()
            && self.tech.nuke.is_none()
        {
            self.tech.started = true;
            return;
        }
        if num(&game.lock().d["ship"]["hitPoints"]) <= 0.0 {
            self.tech_death(now).await;
        }
        if !std::mem::replace(&mut self.tech.started, true) {
            // the client forgot the looks with the old map
            let looks = self.tech.ending.iter();
            let looks = looks.flat_map(|(i, _)| self.tech_look(i, true)).collect();
            self.reply(looks);
        }
        let (due, waiting) = std::mem::take(&mut self.tech.waiting)
            .into_iter()
            .partition(|(_, at)| now >= *at);
        self.tech.waiting = waiting;
        for (item, _) in due {
            let msgs = {
                let mut p = game.lock();
                let mut msgs = vec![tech::timer_msg(&mut p, &item, now)];
                msgs.extend(self.menu_items(&mut p, &[&item], now));
                msgs
            };
            self.reply(msgs);
        }
        self.trail_tick(now).await;
        if now >= self.tech.next_second {
            self.tech.next_second = now + 1.0;
            let running = self.tech.ending.iter().filter(|(_, end)| now < *end);
            let running: Vec<String> = running.map(|(i, _)| i.clone()).collect();
            for item in running {
                self.tech_second(&item, now).await;
            }
        }
        self.nuke_tick(now).await;
        let over = self.tech.ending.iter().filter(|(_, end)| now >= *end);
        let over: Vec<String> = over.map(|(i, _)| i.clone()).collect();
        for item in over {
            self.tech_finish(&item, now, 1.0).await;
        }
    }

    /// `second`: what works second by second.
    pub(crate) async fn tech_second(&mut self, item: &str, now: f64) {
        let cfg = self.tech_cfg(item);
        if let Some(hp) = cfg["hp_sec"].as_f64() {
            let alive = num(&self.game.lock().d["ship"]["hitPoints"]) > 0.0;
            if alive {
                let msgs = self.heal(hp, num(&cfg["shield_per_sec"]));
                self.reply(msgs);
            }
        }
        if item == "tech_frost-field" {
            let near = self.around().await;
            let hits = near.within(near.ship, num(&cfg["radius"]));
            if let Some(link) = &self.map {
                for n in &hits {
                    let _ = link.handle.try_send(lo_world::MapCmd::Effect {
                        player: None,
                        alien: Some(n.id),
                        kind: "slow".into(),
                        sec: 1.5,
                        value: cfg["slow"].clone(),
                        source: Some(item.into()),
                    });
                }
            }
            let damage = num(&cfg["damage_per_sec"]) as i64;
            self.tech_hits(&hits, damage, ATTACK_LASER, now).await;
        }
        if item == "tech_burning-trail" {
            if self.tech.trail_sec % cfg["interval_sec"].as_i64().unwrap_or(1).max(1) == 0 {
                let at = self.around().await.ship;
                self.tech.trail_seq += 1;
                let id = TRAIL_BASE + self.uid() % 10_000 * 10 + self.tech.trail_seq % 10;
                let charge = Charge {
                    at,
                    end: now + num(&cfg["lifetime_sec"]),
                    id,
                };
                self.trail_asset(&charge, true);
                self.tech.charges.push(charge);
            }
            self.tech.trail_sec += 1;
        }
    }

    /// The charge's fire, for its pilot and for the others on the map.
    fn trail_asset(&self, c: &Charge, on: bool) {
        let kind = json!({"_": "AssetTypeModule", "typeValue": TRAIL_ASSET});
        let msg = |design: i64| -> Msg {
            if !on {
                let gone = json!({"assetType": kind, "uid": c.id});
                return ("AssetRemoveCommand".to_string(), gone);
            }
            (
                "AssetCreateCommand".to_string(),
                json!({"designId": design, "clanId": 0, "showBubble": true, "userName": "", "assetId": c.id, "expansionStage": 0,
                       "modifier": [], "type": kind, "detectedByWarnRadar": true, "invisible": false, "posY": c.at.y as i64,
                       "clanRelation": {"_": "ClanRelationModule", "type": 0}, "clanTag": "", "factionId": 0, "posX": c.at.x as i64,
                       "visibleOnWarnRadar": false}),
            )
        };
        self.reply(vec![msg(1)]);
        if let Some(link) = &self.map {
            let (name, data) = msg(2);
            let _ = link.handle.try_send(lo_world::MapCmd::Others {
                player: link.player,
                packets: vec![lo_world::shared::packet(&name, data)],
            });
        }
    }

    fn clear_trail(&mut self) {
        for c in std::mem::take(&mut self.tech.charges) {
            self.trail_asset(&c, false);
        }
    }

    /// A charge burns out, or explodes under an alien.
    async fn trail_tick(&mut self, now: f64) {
        if self.tech.charges.is_empty() {
            return;
        }
        let cfg = self.tech_cfg("tech_burning-trail");
        let damage = cfg["damage"].as_i64().unwrap_or(0);
        for c in std::mem::take(&mut self.tech.charges) {
            if now >= c.end {
                self.trail_asset(&c, false);
                continue;
            }
            let near = self.around().await;
            let hits = near.within(c.at, num(&cfg["trigger"]));
            let Some(n) = hits.first() else {
                self.tech.charges.push(c);
                continue;
            };
            self.reply(vec![self.legacy(&format!("0|n|BT|{}", n.id.0))]);
            self.trail_asset(&c, false);
            self.tech_hits(&[n], damage, ATTACK_ROCKET, now).await;
        }
    }

    /// NPC Nuke: the blasts are counted, so a late step does not lose the last one.
    async fn nuke_tick(&mut self, now: f64) {
        let cfg = self.tech_cfg("tech_npc-nuke");
        while let Some(n) = self.tech.nuke.as_mut() {
            if n.left <= 0 {
                self.tech.nuke = None;
                return;
            }
            if now < n.next {
                return;
            }
            n.next += num(&cfg["interval_sec"]).max(1.0);
            n.left -= 1;
            let near = self.around().await;
            let hits = near.within(near.ship, num(&cfg["radius"]));
            self.reply(vec![self.legacy(&format!("0|n|NNK|{}", self.uid()))]);
            self.fighting(now, 0.0);
            let damage = cfg["damage"].as_i64().unwrap_or(0);
            self.tech_hits(&hits, damage, ATTACK_ROCKET, now).await;
        }
    }

    /// `finish`: the item's time is over, or the ship destroyed when `frac` of it had passed: the Blob explodes.
    async fn tech_finish(&mut self, item: &str, now: f64, frac: f64) {
        self.tech.ending.retain(|(i, _)| i != item);
        if item == "tech_explosive-charging-blob" {
            let cfg = self.tech_cfg(item);
            let (lo, hi) = (num(&cfg["damage"][0]), num(&cfg["damage"][1]));
            let damage = (lo + (hi - lo) * frac.clamp(0.0, 1.0)) as i64;
            let near = self.around().await;
            let hits = near.within(near.ship, num(&cfg["radius"]));
            self.tech_hits(&hits, damage, ATTACK_ROCKET, now).await;
            self.game
                .log(&format!("   Explosive Charging Blob exploded: {damage}"));
        }
        if item == "tech_npc-nuke" {
            self.tech.nuke = None;
        }
        let mut msgs = self.tech_look(item, false);
        {
            let mut p = self.game.lock();
            let ready = tech::timers(&p).into_iter().find(|(i, ..)| i == item);
            let ready = ready.map_or(now, |(.., r)| r);
            self.tech.waiting.push((item.to_string(), ready));
            msgs.push(tech::timer_msg(&mut p, item, now));
        }
        self.reply(msgs);
        self.push_defense(now);
    }

    /// `on_death`: what runs ends, the cooldowns stay.
    async fn tech_death(&mut self, now: f64) {
        for (item, end) in self.tech.ending.clone() {
            let frac = tech::cut(&mut self.game.lock(), &item, now);
            let frac = if now >= end { 1.0 } else { frac };
            self.tech_finish(&item, now, frac).await;
        }
        self.clear_trail();
    }
}
