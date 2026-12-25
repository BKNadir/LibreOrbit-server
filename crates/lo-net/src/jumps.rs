//! The jump CPUs (JP-01/02 home, AJP-01 to the map chosen on the space map) and the CPUs that call an alien (`combat_items.start_jump`,
//! `jump_tick`, `jcpu`, `alien_cpu`).

use super::*;
use lo_game::{combat_items as items, extras, shot};

const GRAVEYARD: i64 = 42;
/// A ship that moved this far during the countdown cancels it.
const STILL: f64 = 5.0;

struct Countdown {
    dest: i64,
    start: f64,
    end: f64,
    /// The CPU that pays, `None` for the AJP-01.
    loot: Option<String>,
    at: lo_world::Pos,
}

#[derive(Default)]
pub(crate) struct JumpCpu {
    /// When the ship came to this map.
    born: f64,
    target: Option<i64>,
    running: Option<Countdown>,
}

impl JumpCpu {
    pub fn new(now: f64) -> JumpCpu {
        JumpCpu {
            born: now,
            ..Default::default()
        }
    }
}

impl Session {
    pub(crate) fn here(&self) -> i64 {
        self.game.lock().d["position"]["mapId"]
            .as_i64()
            .unwrap_or(1)
    }

    /// `jump_cpu`: home.
    pub(crate) async fn jump_home(&mut self, now: f64) {
        let game = self.game.clone();
        if !self.can_fire() || self.jump_cpu.running.is_some() {
            return;
        }
        let map_id = self.here();
        let (loot, home, refused) = {
            let mut p = game.lock();
            let Some(loot) = items::jump_loot(&game.items, &mut p) else {
                return;
            };
            let home = items::home_map(&game.items, &p).as_i64().unwrap_or(1);
            let allowed = items::jump_allowed(&game.items, &game.links, &loot, map_id);
            let refused =
                home == map_id || !allowed || extras::uses(&game.items, &mut p, &loot) <= 0;
            let mut msgs = Vec::new();
            if refused {
                let menu = game.items.s()["jump_cpu"]["menu"].as_str().unwrap_or("");
                msgs = self.menu_items(&mut p, &[menu], now);
                if home == map_id {
                    msgs.push(self.stm("jump_cpu_failed_ontarget"));
                } else if !allowed {
                    msgs.push(self.stm("jump_cpu_failed_map"));
                }
            }
            (loot, home, refused.then_some(msgs))
        };
        if let Some(msgs) = refused {
            return self.reply(msgs);
        }
        if !self.too_soon(now) {
            self.start_jump(home, Some(loot), now).await;
        }
    }

    fn too_soon(&self, now: f64) -> bool {
        let wait = self.game.items.s()["jump_cpu"]["cooldown_sec"].as_f64();
        let soon = now - self.jump_cpu.born < wait.unwrap_or(10.0);
        if soon {
            self.reply(vec![self.stm("jump_cpu_failed_time")]);
        }
        soon
    }

    async fn start_jump(&mut self, dest: i64, loot: Option<String>, now: f64) {
        let game = self.game.clone();
        let cfg = &game.items.s()["jump_cpu"];
        let sec = |k: &str| cfg[k].as_f64().unwrap_or(0.0);
        let cooling = || now < game.lock().d["ajp_ready"].as_f64().unwrap_or(0.0);
        let why = if now - self.last_combat() < sec("combat_sec") {
            Some("jump_cpu_failed_attack3")
        } else if self.radiation_since.is_some() {
            Some("jump_cpu_failed_map")
        } else if loot.is_none() && cooling() {
            Some("ttip_block_cooldown")
        } else {
            None
        };
        if let Some(why) = why {
            return self.reply(vec![self.stm(why)]);
        }
        let Some(at) = self.map_pos().await else {
            return;
        };
        let wait = sec(if loot.is_none() {
            "countdown_sec_ajp"
        } else {
            "countdown_sec"
        });
        self.jump_cpu.running = Some(Countdown {
            dest,
            start: now,
            end: now + wait,
            loot,
            at,
        });
        let wait = wait as i64;
        if wait > 0 {
            self.reply(vec![self.legacy(&format!("0|A|JCPU|S|{wait}|{dest}"))]);
        }
        game.log(&format!(
            "   CPU jump: {} -> {}, {wait} s",
            game.links.name(self.here()),
            game.links.name(dest)
        ));
    }

    fn cancel_jump(&mut self, key: &str) {
        if self.jump_cpu.running.take().is_some() {
            self.reply(vec![self.legacy("0|A|JCPU|S|-1|0"), self.stm(key)]);
            self.game.log("   CPU jump cancelled");
        }
    }

    pub(crate) async fn jump_cpu_tick(&mut self, now: f64) {
        let Some(j) = &self.jump_cpu.running else {
            return;
        };
        let (start, end, from) = (j.start, j.end, j.at);
        if !self.can_fire() {
            return self.cancel_jump("jump_cpu_malfunction");
        }
        if self.last_combat() > start {
            return self.cancel_jump("jump_cpu_failed_attack3");
        }
        let at = self.map_pos().await;
        if at.is_none_or(|at| at.distance(from) > STILL) {
            return self.cancel_jump("error_cpu_jump_cancelled_through_move");
        }
        if now < end {
            return;
        }
        let Some(j) = self.jump_cpu.running.take() else {
            return;
        };
        let game = self.game.clone();
        let map_id = self.here();
        let mut dest = j.dest;
        let mut arrive = None;
        if let Some(loot) = &j.loot {
            extras::use_extra(&game.items, &mut game.lock(), loot, 1);
            let stray = game.items.s()["jump_cpu"]["graveyard_chance"].as_f64();
            if map_id != GRAVEYARD
                && game.settings.switch("jump_deviation")
                && self.rng.random() < stray.unwrap_or(0.0)
            {
                dest = GRAVEYARD;
                game.log("   jump CPU strayed to the Cubikon Graveyard");
            } else {
                let fac = game.lock().d["pilot"]["factionId"].as_i64();
                let st = game.templates.station(&game.links, dest, fac);
                arrive = st.and_then(|s| Some((s["posX"].as_f64()?, s["posY"].as_f64()?)));
            }
        } else {
            if !self.pay_ajp(dest, map_id) {
                return self.reply(vec![
                    self.legacy("0|A|JCPU|S|-1|0"),
                    self.stm("jump_cpu_malfunction"),
                ]);
            }
            let _ = self.uridium_spent().await;
            let sec = game.items.s()["advanced_jump"]["cooldown_sec"].as_f64();
            let sec = sec.unwrap_or(0.0) * game.settings.multiplier("skill_cooldown", None);
            {
                let mut p = game.lock();
                p.d["ajp_ready"] = json!(now + sec);
                p.mark_dirty();
            }
            let (x, y) = game.links.random_arrival(dest, &mut self.rng);
            arrive = Some((x as f64, y as f64));
        }
        if let Some(link) = &self.map {
            let player = link.player;
            let _ = link.handle.try_send(lo_world::MapCmd::LetGo { player });
        }
        let at_portal = arrive.is_none();
        let (x, y) = arrive.unwrap_or_else(|| {
            let fac = game.lock().d["pilot"]["factionId"].as_i64();
            let (x, y) = game.links.arrival(map_id, dest, fac);
            (x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0))
        });
        self.change_map(dest, x, y, at_portal, now).await;
        self.reply(vec![self.stm("msg_cpu_jump_sequence_complete")]);
    }

    fn pay_ajp(&mut self, dest: i64, here: i64) -> bool {
        let game = self.game.clone();
        let voucher = game.items.s()["advanced_jump"]["voucher"].as_str();
        let voucher = voucher.unwrap_or("");
        let mut p = game.lock();
        if p.resource(voucher) > 0.0 {
            p.add_resource(voucher, -1);
            p.mark_dirty();
            let (n, m) = items::vouchers_msg(&game.items, &p);
            self.reply(vec![(n.to_string(), m)]);
            return true;
        }
        let price = items::ajp_price(&game.items, &game.links, &p, dest, here);
        if p.d["pilot"]["uridium"].as_i64().unwrap_or(0) < price {
            return false;
        }
        lo_game::ranks::gain_currency(&mut p, "uridium", -price, Some("buy_cpu_jump"), "");
        p.mark_dirty();
        let msgs = game.shop.money_msgs(&game.items, &p);
        self.reply(msgs);
        true
    }

    /// The space map's jump panel: `S|map` chooses, `J` jumps.
    pub(crate) async fn jcpu(&mut self, parts: &[&str]) {
        let game = self.game.clone();
        if self.map.is_none() || !items::has_ajp(&game.items, &mut game.lock()) {
            return;
        }
        let here = self.here();
        let price = |m: i64| items::ajp_price(&game.items, &game.links, &game.lock(), m, here);
        match parts.get(1).copied() {
            Some("S") => {
                let Some(m) = parts.get(2).and_then(|s| s.parse::<i64>().ok()) else {
                    return;
                };
                let known = game.links.names.contains_key(&m);
                let can = |map| {
                    items::jump_allowed(&game.items, &game.links, "equipment_extra_cpu_ajp-01", map)
                };
                let ok = m != here
                    && known
                    && can(m)
                    && can(here)
                    && !items::ajp_locked(
                        &game.items,
                        &game.links,
                        &game.settings,
                        &game.lock(),
                        m,
                    );
                let cost = if known { price(m) } else { 0 };
                self.jump_cpu.target = ok.then_some(m);
                self.reply(vec![
                    self.legacy(&format!("0|A|JCPU|C|{m}|{cost}|{}", ok as i64)),
                ]);
            }
            Some("J") => {
                let target = self.jump_cpu.target.filter(|_| self.can_fire());
                let target = target.filter(|m| {
                    let uridium = game.lock().d["pilot"]["uridium"].as_i64().unwrap_or(0);
                    self.jump_cpu.running.is_none() && uridium >= price(*m)
                });
                let Some(m) = target else {
                    return self.reply(vec![self.stm("jump_cpu_malfunction")]);
                };
                let now = lo_core::pytime::now();
                if !self.too_soon(now) {
                    self.start_jump(m, None, now).await;
                }
            }
            _ => {}
        }
    }

    pub(crate) async fn alien_cpu(&mut self, loot: &str, now: f64) {
        let game = self.game.clone();
        let c = &game.items.s()["alien_cpu"][loot];
        {
            let p = game.lock();
            if shot::ammo(&p, loot) <= 0 || !self.ready(&p, &c["cooldown_group"], now) {
                return;
            }
        }
        if !self.can_fire() {
            return;
        }
        let map_id = self.here();
        let (class, name) = (game.links.map_class(map_id), game.links.name(map_id));
        let mut maps = c["maps"].as_array().into_iter().flatten();
        if !maps.any(|m| *m == *class) && !name.starts_with("4-") {
            game.log(&format!("   {loot} cannot be used on this map ({name})"));
            return;
        }
        if self.in_peace() {
            return self.reply(vec![self.stm("msg_aliencpu_dmz")]);
        }
        if let Some(event) = c["event"].as_str()
            && !game.cal.is_active(event, now)
        {
            game.log(&format!("   {loot}: {event} event is not running"));
            return;
        }
        let kinds = c["kinds"].as_array().cloned().unwrap_or_default();
        if kinds.is_empty() {
            return;
        }
        let tip = self.rng.choice(&kinds);
        let tip = tip.as_str().unwrap_or("");
        let Some(mut kind) = game.all_alien_kinds().remove(tip) else {
            game.log(&format!("   {loot}: unknown alien {tip}"));
            return;
        };
        if c["counts_as_player"] == true {
            kind.data["saturn"] = json!(true);
            kind.data["saturn_look"] = kind.model.clone();
        }
        let alien = kind.name.clone();
        let angle = self.rng.random() * std::f64::consts::TAU;
        let limit = c["npc_limit"].as_u64().map_or(usize::MAX, |n| n as usize);
        let (w, h) = self.map_size;
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return;
        };
        let called = self
            .map_ask(|reply| lo_world::MapCmd::CallAlien {
                player,
                kind: Box::new(kind),
                angle,
                limit,
                size: (w as f64, h as f64),
                reply,
            })
            .await;
        match called {
            Some(Ok(())) => {}
            Some(Err(key)) if !key.is_empty() => return self.reply(vec![self.stm(key)]),
            _ => return,
        }
        let msgs = self.with_ctx(now, |s, c, p| {
            shot::use_ammo(p, c.settings, loot, 1);
            let mut msgs = s.ammo_msgs(p, loot, now);
            msgs.extend(s.cooldown(c, p, loot));
            msgs
        });
        self.reply(msgs);
        game.log(&format!("   {loot}: {alien} spawned"));
    }
}
