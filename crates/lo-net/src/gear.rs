//! The combat items of the shortcut bar (`combat_items.Items`): rocket launcher, special rockets, Smart Bomb, Insta-Shield, EMP,
//! Ghostifier, cloak CPU and the on/off CPUs.
//!
//! Mines, fireworks and sprays are in `mines`, the jump and alien CPUs in `jumps`. Not ported yet: the EMP does not stop other pilots' P.E.T.s.

use super::*;
use crate::fire::Later;
use lo_game::{combat_items as items, extras, shot, upgrades};

const LAUNCHER_COOLDOWN: f64 = 3.0;
/// Reloading starts a second after the cooldown.
const RELOAD_GAP: f64 = 1.0;
/// The whole salvo lands as one hit.
const LAUNCHER_FLIGHT: f64 = 1.9;
const RANGE_LAUNCHER: i64 = 2;
const XENOMIT: i64 = 8;
/// Blacklight Space: the BL maps and the Eternal Black Light rooms.
const BLACKLIGHT_MAPS: [i64; 9] = [306, 307, 308, 460, 461, 462, 463, 464, 465];

#[derive(Default)]
pub(crate) struct Gear {
    /// The launcher's next load and the end of its cooldown.
    next_load: f64,
    launcher_cd: f64,
    /// Cooldown group -> its end (a "ready" message); read from the profile at the first tick.
    waiting: Option<Vec<(i64, f64)>>,
    ghost_end: f64,
    next_dependent: f64,
    /// The number in the hashes of what the pilot lays, his firework boxes, the end of a Serum CPU's cooldown.
    pub(crate) seq: u64,
    pub(crate) fireworks: Vec<String>,
    pub(crate) serum_next: f64,
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn selected(p: &Profile, kind: &str) -> String {
    text(&p.d["selected"], kind).to_string()
}

fn store(p: &mut Profile, ammo: &str, n: i64) {
    p.d["launcher_loaded"] = json!([ammo, n]);
    p.mark_dirty();
}

fn loaded(p: &Profile) -> (String, i64) {
    let (ammo, n) = items::loaded(p);
    (ammo.as_str().unwrap_or("").to_string(), n as i64)
}

/// Notes a cooldown group's end in the profile -> its milliseconds.
fn set_timer(p: &mut Profile, group: i64, now: f64, sec: f64) -> i64 {
    let ms = (sec * 1000.0) as i64;
    if !p.d[items::TIMERS].is_object() {
        p.d[items::TIMERS] = json!({});
    }
    p.d[items::TIMERS][group.to_string()] = json!([now + sec, ms]);
    p.mark_dirty();
    ms
}

/// `cooldown`: starts the item's cooldown group -> its group, end and message.
fn start_cooldown(c: &shot::Ctx, p: &mut Profile, loot: &str) -> Option<(i64, f64, Msg)> {
    let (group, sec) = items::item_cooldown(c.items, loot)?;
    let s = c.items.s();
    let mined = [&s["smart_bomb"]["menu"], &s["insta_shield"]["menu"]];
    let mut sec = num(&sec);
    if mined.iter().any(|m| m.as_str() == Some(loot)) || s["mines"].get(loot).is_some() {
        let own = c.mods.get("mine_cooldown").map_or(0.0, num);
        sec *= extras::mine_factor(c.items, p) * (1.0 + own).max(0.0);
    }
    sec *= c.settings.multiplier("skill_cooldown", Some("item"));
    let group = group.as_i64().unwrap_or(0);
    let ms = set_timer(p, group, c.now, sec);
    Some((group, c.now + sec, shot::timer_msg(group, ms, true)))
}

/// `launcher_type`, `launcher_upgrade` and `blacklight` of the fitted launchers: the highest counts.
fn launcher(c: &shot::Ctx, p: &Profile, map_id: i64) -> (i64, f64, f64) {
    let kinds = &c.items.s()["launcher"]["kinds"];
    let own = items::launchers(c.items, p);
    let kind = own.iter().map(|l| kinds[l]["type"].as_i64().unwrap_or(0));
    let black = own
        .iter()
        .map(|l| kinds[l]["blacklight_multiplier"].as_f64().unwrap_or(1.0));
    let levels = &p.d["equipment_level"]["rocket"];
    let up = p.d["equipment"]["rocket"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, l)| Some((i, l.as_str().filter(|l| kinds.get(l).is_some())?)))
        .map(|(i, l)| {
            let lv = levels.get(i).and_then(Value::as_i64).unwrap_or(0);
            upgrades::factor(c.items, l, lv, upgrades::ROCKET)
        });
    let black = if BLACKLIGHT_MAPS.contains(&map_id) {
        black.reduce(f64::max).unwrap_or(1.0)
    } else {
        1.0
    };
    (
        kind.max().unwrap_or(0),
        up.reduce(f64::max).unwrap_or(1.0),
        black,
    )
}

/// Rapid Fire fills the launcher at once.
fn rapid(items: &lo_game::items::ItemData, p: &Profile, now: f64) -> bool {
    lo_game::ship_ability::effect(items, p, "rocket_cooldown_ms", now).is_some()
}

fn refill_sec(c: &shot::Ctx) -> f64 {
    let own = c.mods.get("launcher_cooldown").map_or(0.0, num);
    num(&c.items.s()["launcher"]["refill_sec"])
        * (1.0 + own).max(0.1)
        * c.settings.multiplier("rocket_cooldown", None)
}

impl Session {
    pub(crate) fn cooldown(&mut self, c: &shot::Ctx, p: &mut Profile, loot: &str) -> Option<Msg> {
        let (group, end, msg) = start_cooldown(c, p, loot)?;
        let waiting = self.gear.waiting.get_or_insert_default();
        waiting.retain(|(g, _)| *g != group);
        waiting.push((group, end));
        Some(msg)
    }

    /// `particle.cool`: a cooldown group without an item of its own.
    pub(crate) fn particle_cool(
        &mut self,
        c: &shot::Ctx,
        p: &mut Profile,
        group: i64,
        sec: f64,
    ) -> Msg {
        let sec = sec * c.settings.multiplier("skill_cooldown", Some("particle"));
        let ms = set_timer(p, group, c.now, sec);
        let waiting = self.gear.waiting.get_or_insert_default();
        waiting.retain(|(g, _)| *g != group);
        waiting.push((group, c.now + sec));
        shot::timer_msg(group, ms, true)
    }

    pub(crate) fn ready(&self, p: &Profile, group: &Value, now: f64) -> bool {
        now >= items::ready_at(p, &group.to_string())
    }

    pub(crate) fn legacy(&self, s: &str) -> Msg {
        let (n, m) = self.game.items.legacy(s);
        (n.to_string(), m)
    }

    /// `pay_mines`: the Smart Bomb and the Insta-Shield cost ACM-01 and Xenomit.
    fn pay_mines(&mut self, c: &shot::Ctx, p: &mut Profile, cfg: &Value) -> Option<Vec<Msg>> {
        if items::mine_uses(p, cfg) < 1.0 {
            return None;
        }
        let mine = text(cfg, "mine");
        shot::use_ammo(p, c.settings, mine, cfg["mine_count"].as_i64().unwrap_or(0));
        let need = cfg["xenomit"].as_i64().unwrap_or(0);
        let totals = p.add_ores(&[(XENOMIT, -need)], c.settings);
        let mut msgs = self.ammo_msgs(p, mine, c.now);
        msgs.push((
            "AttributeOreCountUpdateCommand".to_string(),
            json!({"oreCountList": totals}),
        ));
        msgs.push(self.ore_pack(p, &[XENOMIT]));
        Some(msgs)
    }

    /// `Items.menu` -> whether the item is one of this module's.
    pub(crate) async fn use_item(&mut self, item: &str) -> bool {
        let now = lo_core::pytime::now();
        let game = self.game.clone();
        let s = game.items.s();
        let is = |k: &str| s[k]["menu"].as_str() == Some(item);
        if item.starts_with("tech_") {
            self.tech_activate(item).await;
        } else if item.starts_with("ability_") {
            self.ability_activate(item).await;
        } else if s["on_off"].get(item).is_some() {
            self.toggle(item, now);
        } else if is("launcher") {
            self.launcher_fire(now, None).await;
        } else if is("smart_bomb") {
            self.smart_bomb(now);
        } else if is("insta_shield") {
            self.insta_shield(now);
        } else if is("emp") {
            self.emp(now).await;
        } else if is("ghost") {
            self.ghostify(now);
        } else if is("cloak_cpu") {
            self.cloak(now);
        } else if is("advanced_jump") {
            // the target is chosen on the space map's jump panel
            let msgs = game.windows(&game.lock(), ["spacemap"].into_iter(), true, now);
            self.reply(msgs);
        } else if is("jump_cpu") {
            self.jump_home(now).await;
        } else if s["alien_cpu"].get(item).is_some() {
            self.alien_cpu(item, now).await;
        } else if item.starts_with(crate::event_gates::GATE_CPU) {
            self.gate_cpu(item, now);
        } else {
            return self.lay(item, now).await;
        }
        true
    }

    fn toggle(&mut self, item: &str, now: f64) {
        let game = self.game.clone();
        let msgs = {
            let mut p = game.lock();
            let key = text(&game.items.s()["on_off"], item);
            if !extras::has(&game.items, &mut p, key, None) {
                return;
            }
            let on = !truthy(&items::toggled(&game.items, &mut p, item));
            if !p.d["cpu_on"].is_object() {
                p.d["cpu_on"] = json!({});
            }
            p.d["cpu_on"][item] = json!(on);
            p.mark_dirty();
            game.log(&format!("   {item} {}", if on { "on" } else { "off" }));
            self.menu_items(&mut p, &[item], now)
        };
        self.reply(msgs);
    }

    fn effect(&self, kind: &str, sec: f64, source: &str) {
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(lo_world::MapCmd::Effect {
                player: Some(link.player),
                alien: None,
                kind: kind.into(),
                sec,
                value: json!(1),
                source: Some(source.into()),
            });
        }
    }

    fn smart_bomb(&mut self, now: f64) {
        let game = self.game.clone();
        let cfg = &game.items.s()["smart_bomb"];
        let (bomb, shield) = (
            text(cfg, "menu"),
            text(&game.items.s()["insta_shield"], "menu"),
        );
        if !self.can_fire() {
            return;
        }
        let blast = self.with_ctx(now, |s, c, p| {
            let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            if !extras::has(c.items, p, "smart_bomb", None)
                || game.links.map_class(map_id) == "X-1"
                || items::gate_map(c.items, map_id)
                || !s.ready(p, &cfg["cooldown_group"], now)
            {
                return None;
            }
            let Some(paid) = s.pay_mines(c, p, cfg) else {
                game.log("   Smart Bomb: not enough mines or Xenomit");
                return None;
            };
            let uid = p.user_id().unwrap_or(0);
            let mut after = paid;
            after.extend(s.cooldown(c, p, bomb));
            after.extend(s.menu_items(p, &[bomb, shield], now));
            p.ach("shot", json!({"weapon": "MINE"}));
            let m = |k: &str| c.mods.get(k).map_or(0.0, num);
            let radius = num(&cfg["radius"]) * (1.0 + m("mine_radius"));
            Some((
                s.legacy(&format!("0|n|SMB|{uid}")),
                after,
                radius,
                (1.0 + m("mine")).max(0.0),
            ))
        });
        let Some((first, after, radius, f)) = blast else {
            return;
        };
        self.reply(vec![first]);
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(lo_world::MapCmd::Bomb {
                player: link.player,
                radius,
                shield: num(&cfg["shield"]) * f,
                hp: num(&cfg["hp"]) * f,
            });
        }
        self.reply(after);
        game.log("   Smart Bomb exploded");
    }

    fn insta_shield(&mut self, now: f64) {
        let game = self.game.clone();
        let cfg = &game.items.s()["insta_shield"];
        let (shield, bomb) = (
            text(cfg, "menu"),
            text(&game.items.s()["smart_bomb"], "menu"),
        );
        let msgs = self.with_ctx(now, |s, c, p| {
            if num(&p.d["ship"]["hitPoints"]) <= 0.0
                || !extras::has(c.items, p, "insta_shield", None)
                || !s.ready(p, &cfg["cooldown_group"], now)
            {
                return Vec::new();
            }
            let Some(paid) = s.pay_mines(c, p, cfg) else {
                game.log("   Insta-Shield: not enough mines or Xenomit");
                return Vec::new();
            };
            let uid = p.user_id().unwrap_or(0);
            let mut msgs = vec![s.legacy(&format!("0|n|ISH|{uid}"))];
            msgs.extend(paid);
            msgs.extend(s.cooldown(c, p, shield));
            msgs.extend(s.menu_items(p, &[shield, bomb], now));
            msgs
        });
        if msgs.is_empty() {
            return;
        }
        self.effect("immune_until", num(&cfg["duration_sec"]), shield);
        self.reply(msgs);
        let sec = &cfg["duration_sec"];
        game.log(&format!("   Insta-Shield: {sec} s no damage"));
    }

    async fn emp(&mut self, now: f64) {
        let game = self.game.clone();
        let cfg = &game.items.s()["emp"];
        let loot = text(cfg, "menu");
        let peace = self.in_peace();
        if !self.can_fire() {
            return;
        }
        let msgs = self.with_ctx(now, |s, c, p| {
            if shot::ammo(p, loot) <= 0 || !s.ready(p, &cfg["cooldown_group"], now) {
                return Vec::new();
            }
            if peace {
                game.log("   EMP not used: safe zone");
                return Vec::new();
            }
            shot::use_ammo(p, c.settings, loot, 1);
            let uid = p.user_id().unwrap_or(0);
            let mut msgs = vec![s.legacy(&format!("0|n|EMP|{uid}"))];
            msgs.extend(s.ammo_msgs(p, loot, now));
            msgs.extend(s.cooldown(c, p, loot));
            msgs
        });
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return;
        };
        if msgs.is_empty() {
            return;
        }
        let sec = num(&cfg["daze_sec"]);
        let reset = self
            .map_ask(|reply| lo_world::MapCmd::Emp { player, sec, reply })
            .await;
        self.reply(msgs);
        let reset = reset.unwrap_or(0);
        game.log(&format!("   EMP: {reset} aliens had their target reset"));
    }

    fn ghost_msg(&self, on: bool) -> Msg {
        let look = &self.game.items.s()["ghost"]["visual"];
        (
            "VisualModifierCommand".to_string(),
            json!({"userId": self.uid(), "modifier": look, "attribute": 0, "additionalAttribute": "", "count": 0,
                   "activated": on}),
        )
    }

    fn ghostify(&mut self, now: f64) {
        let game = self.game.clone();
        let cfg = &game.items.s()["ghost"];
        let loot = text(cfg, "menu");
        let mut msgs = self.with_ctx(now, |s, c, p| {
            if num(&p.d["ship"]["hitPoints"]) <= 0.0
                || !s.ready(p, &cfg["cooldown_group"], now)
                || !shot::use_ammo(p, c.settings, loot, 1)
            {
                return Vec::new();
            }
            let mut msgs = s.ammo_msgs(p, loot, now);
            msgs.extend(s.cooldown(c, p, loot));
            msgs
        });
        if msgs.is_empty() {
            return;
        }
        self.gear.ghost_end = now + num(&cfg["duration_sec"]);
        msgs.push(self.ghost_msg(true));
        self.reply(msgs);
        game.log(&format!("   Ghostifier: {} sn", cfg["duration_sec"]));
    }

    fn cloak(&mut self, now: f64) {
        let game = self.game.clone();
        let msgs = {
            let mut p = game.lock();
            let dead = num(&p.d["ship"]["hitPoints"]) <= 0.0;
            let Some(loot) = items::cloak_loot(&game.items, &mut p) else {
                return;
            };
            if dead || p.d.get("cpu_hidden").is_some_and(truthy) {
                return;
            }
            if extras::uses(&game.items, &mut p, &loot) <= 0 {
                vec![game.items.stm("cloak_cpu_failed_generic", &[])]
            } else {
                let left = extras::use_extra(&game.items, &mut p, &loot, 1);
                p.ach("spend", json!({"loot": loot, "count": 1}));
                p.d["cpu_hidden"] = json!(true);
                p.mark_dirty();
                let uid = p.user_id().unwrap_or(0);
                let mut msgs = vec![self.legacy(&format!("0|n|INV|{uid}|1"))];
                let menu = text(&game.items.s()["cloak_cpu"], "menu");
                msgs.extend(self.menu_items(&mut p, &[menu], now));
                game.log(&format!("   cloaked ({loot}, {left} left)"));
                msgs
            }
        };
        // an Ultimate Cloaking still running ends, the CPU takes over
        self.ability_reveal(now);
        self.reply(msgs);
    }

    /// The items' own clocks: cooldowns that end, the launcher's load, the counters that depend on mines and Xenomit.
    pub(crate) fn gear_tick(&mut self, now: f64) {
        let game = self.game.clone();
        let mut msgs = Vec::new();
        {
            let p = game.lock();
            let timers = &p.d[items::TIMERS];
            let waiting = self.gear.waiting.get_or_insert_with(|| {
                let all = timers.as_object().into_iter().flatten();
                all.filter_map(|(g, t)| Some((g.parse().ok()?, t[0].as_f64()?)))
                    .filter(|(_, end)| *end > now)
                    .collect()
            });
            for (g, _) in waiting.iter().filter(|(_, end)| now >= *end) {
                let ms = timers[g.to_string()][1].as_i64().unwrap_or(0);
                msgs.push(shot::timer_msg(*g, ms, false));
            }
            waiting.retain(|(_, end)| now < *end);
        }
        if now >= self.gear.next_dependent {
            self.gear.next_dependent = now + 1.0;
            let mut p = game.lock();
            for k in ["smart_bomb", "insta_shield", "aim_cpu"] {
                let id = text(&game.items.s()[k], "menu").to_string();
                for m in self.menu_items(&mut p, &[&id], now) {
                    // only what changed; the first state came with the login
                    let old = self.gear_shown.insert(id.clone(), m.1.clone());
                    if old.is_some_and(|o| o != m.1) {
                        msgs.push(m);
                    }
                }
            }
        }
        if self.gear.ghost_end != 0.0 && now >= self.gear.ghost_end {
            self.gear.ghost_end = 0.0;
            msgs.push(self.ghost_msg(false));
        }
        if self.gear.launcher_cd != 0.0 && now >= self.gear.launcher_cd {
            self.gear.launcher_cd = 0.0;
            msgs.push(self.launcher_timer(0, true));
        }
        msgs.extend(self.launcher_load(now));
        self.reply(msgs);
    }

    fn launcher_timer(&self, ms: i64, ready: bool) -> Msg {
        let menu = &self.game.items.s()["launcher"]["menu"];
        (
            "MenuItemTimerCommand".to_string(),
            json!({"activatable": ready, "timerState": {"_": "TimerStateModule", "timerStateValue": if ready { 0 } else { 2 }},
                   "maxTime": ms, "time": ms, "menuItemId": menu}),
        )
    }

    /// `launcher_tick`: one rocket at a time goes into the launcher; another ammo selected gives the loaded ones back.
    fn launcher_load(&mut self, now: f64) -> Vec<Msg> {
        {
            // most ticks have nothing to load
            let p = self.game.lock();
            let cap = items::capacity(&self.game.items, &p) as i64;
            let sel = selected(&p, "launcher");
            let (ammo, n) = loaded(&p);
            let rapid = rapid(&self.game.items, &p, now);
            let full =
                n >= cap || (!rapid && now < self.gear.next_load) || shot::ammo(&p, &sel) <= 0;
            let dead = num(&p.d["ship"]["hitPoints"]) <= 0.0;
            if cap == 0 || dead || ((n == 0 || ammo == sel) && (sel.is_empty() || full)) {
                return Vec::new();
            }
        }
        self.with_ctx(now, |s, c, p| {
            let cap = items::capacity(c.items, p) as i64;
            let sel = selected(p, "launcher");
            let (ammo, mut n) = loaded(p);
            let mut msgs = Vec::new();
            if n > 0 && ammo != sel {
                if !c.settings.switch("infinite_ammo") {
                    p.add_ammo(&ammo, n as f64);
                }
                msgs = s.ammo_msgs(p, &ammo, now);
                n = 0;
                store(p, &sel, 0);
            }
            let rapid = rapid(c.items, p, now);
            if sel.is_empty() || n >= cap || (!rapid && now < s.gear.next_load) {
                return msgs;
            }
            let add = if rapid {
                (cap - n).min(shot::ammo(p, &sel))
            } else {
                1
            };
            if add <= 0 || !shot::use_ammo(p, c.settings, &sel, add) {
                return msgs;
            }
            n += add;
            store(p, &sel, n);
            s.gear.next_load = now + refill_sec(c);
            msgs.extend(s.ammo_msgs(p, &sel, now));
            let cfg = &c.items.s();
            msgs.extend(s.menu_items(p, &[text(&cfg["launcher"], "menu")], now));
            let uid = cfg["launcher_ammo"][&sel]["uid"].as_i64().unwrap_or(7);
            let kind = launcher(c, p, 0).0;
            msgs.push(s.legacy(&format!("0|RL|S|{kind}|{uid}|{n}")));
            msgs
        })
    }

    /// RL-LB1: the launcher fires by itself once it is full.
    pub(crate) async fn auto_launcher(&mut self, target: i64, now: f64) {
        let full = {
            let game = &self.game;
            let mut p = game.lock();
            let cap = items::capacity(&game.items, &p) as i64;
            cap > 0
                && loaded(&p).1 >= cap
                && truthy(&items::toggled(
                    &game.items,
                    &mut p,
                    "equipment_extra_cpu_rllb-x",
                ))
        };
        if full {
            self.launcher_fire(now, Some(target)).await;
        }
    }

    /// `launcher_fire`: the whole load at the target (an alien; the launcher does not fire at pilots).
    async fn launcher_fire(&mut self, now: f64, target: Option<i64>) {
        if now < self.gear.launcher_cd {
            return;
        }
        let game = self.game.clone();
        let s = game.items.s();
        let (cap, (ammo, count)) = {
            let p = game.lock();
            (items::capacity(&game.items, &p), loaded(&p))
        };
        if target.is_none() && cap <= 0.0 {
            self.reply(vec![game.items.stm("hellstorm_launcher_not_equipped", &[])]);
            return;
        }
        let chosen = *self.selected.lock().unwrap_or_else(|e| e.into_inner());
        let Some(target) = target.or(chosen) else {
            return;
        };
        let cfg = &s["launcher_ammo"][&ammo];
        if count <= 0 || !cfg.is_object() || !self.can_fire() {
            return;
        }
        let Some(aim) = self.target_at(target).await else {
            return;
        };
        let module = self.at_module(target);
        if module && let Some(denied) = self.station_denied(target).await {
            self.reply(denied);
            return;
        }
        if aim.data.is_none() && !module {
            return;
        }
        let k = game.settings.multiplier("weapon_range", None);
        let range = (num(&s["launcher"]["range"]) * k).trunc();
        if aim.distance > range {
            self.reply(vec![shot::range_msg(target, range, RANGE_LAUNCHER)]);
            return;
        }
        self.reveal(now);
        self.gear.launcher_cd = now + LAUNCHER_COOLDOWN;
        let timer = self.launcher_timer((LAUNCHER_COOLDOWN * 1000.0) as i64, false);
        self.reply(vec![timer]);
        let flight = num(&game.world_data.cfg["combat"]["rocket_flight_sec"]);
        let (msgs, blow) = self.with_ctx(now, |s, c, p| {
            let hit = s.rng.random() < cfg["hit"].as_f64().unwrap_or(1.0);
            store(p, &ammo, 0);
            let mut count = count;
            let extra = num(&stats::ship_row(c.items, p, None)["extra_rocket_chance"]);
            if s.rng.random() < extra {
                count += 1;
            }
            s.gear.next_load = now + LAUNCHER_COOLDOWN + RELOAD_GAP + refill_sec(c);
            p.ach("shot", json!({"weapon": "ROCKET_LAUNCHER"}));
            let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            let (kind, up, black) = launcher(c, p, map_id);
            let uid = p.user_id().unwrap_or(0);
            let mut msgs = vec![
                (
                    "HellstormAttackCommand".to_string(),
                    json!({"attackerId": uid, "targetId": target, "hit": hit, "currentLoad": count,
                           "rocketType": {"_": "AmmunitionTypeModule", "typeValue": cfg["type"]}}),
                ),
                s.legacy(&format!("0|RL|S|{kind}|{}|0", cfg["uid"])),
            ];
            let menu = text(&c.items.s()["launcher"], "menu");
            msgs.extend(s.menu_items(p, &[menu], now));
            let miss = if hit { "" } else { " (miss)" };
            game.log(&format!("   launcher: {count} x {ammo}{miss}"));
            let lab = stats::lab_bonus(c.items, p, 1);
            if lab != 0.0 {
                msgs.extend(s.lab_spend(p, 1, count));
            }
            if !hit {
                return (msgs, None);
            }
            let m = |k: &str| c.mods.get(k).map_or(0.0, num);
            // Rocket Fusion does not boost the launcher
            let skills = c.skills.mods(p);
            let fusion = skills.iter().find(|(k, _)| k.as_str() == "rocket");
            let fusion = fusion.map_or(0.0, |(_, v)| *v);
            let (versus, black) = if module {
                (0.0, 1.0)
            } else {
                (m("npc"), black)
            };
            let base = num(&cfg["damage"]);
            let sum: f64 = (0..count).map(|_| base * s.rng.uniform(0.85, 1.0)).sum();
            let bonus = 1.0 + m("rocket") - fusion + versus + m("launcher_damage");
            let damage = (sum * bonus * (1.0 + lab) * up * black) as i64;
            let k = if module {
                1.0
            } else {
                c.settings.multiplier("player_damage", Some("pve"))
            };
            let drain = num(&cfg["shield_drain"]) * count as f64;
            let blow = lo_world::Blow {
                damage: (damage as f64 * k) as i64,
                shield: (drain * k) as i64,
                attack_type: cfg["attack_at"].as_i64().unwrap_or(0) as i32,
                ammo: ammo.clone(),
                ..Default::default()
            };
            (msgs, Some(blow))
        });
        self.reply(msgs);
        self.fighting(now, LAUNCHER_COOLDOWN + flight);
        if let Some(blow) = blow {
            let impact = Later::Impact {
                target,
                hit: true,
                blow,
                npc: aim.data,
            };
            self.fire.later.push((now + LAUNCHER_FLIGHT, impact));
        }
    }

    /// `fire_special`: a special rocket at an alien; each kind has its own cooldown group.
    pub(crate) async fn special_rocket(&mut self, rocket: &str, target: i64, now: f64) {
        let game = self.game.clone();
        let cfg = &game.world_data.cfg;
        let row = &game.items.e["rockets"][rocket];
        let flight = num(&cfg["combat"]["rocket_flight_sec"]);
        let shot = self.with_ctx(now, |s, c, p| {
            if !s.ready(p, &row["cooldown_group"], now) || !shot::use_ammo(p, c.settings, rocket, 1)
            {
                return None;
            }
            p.ach("shot", json!({"weapon": "ROCKET_LAUNCHER"}));
            let base = cfg["combat"]["rocket_hit_chance"].as_f64().unwrap_or(0.8);
            let hit = s.rng.random() < shot::rocket_chance(c, p, rocket, base);
            let uid = p.user_id().unwrap_or(0);
            let mut msgs = s.ammo_msgs(p, rocket, now);
            msgs.push(shot::rocket_msg(c, p, uid, target, hit, rocket));
            msgs.extend(s.cooldown(c, p, rocket));
            Some((msgs, hit))
        });
        let Some((msgs, hit)) = shot else {
            return;
        };
        self.reveal(now);
        self.fighting(now, flight);
        self.reply(msgs);
        game.log(&format!("   special rocket: {rocket}"));
        let then = if hit {
            Later::Special {
                target,
                rocket: rocket.to_string(),
            }
        } else {
            Later::Say(vec![shot::missed_msg(target, 0)])
        };
        self.fire.later.push((now + flight, then));
    }

    /// `special_hit` on a Clan Battle Station's module: the damage and the stolen shield only.
    async fn special_on_module(&mut self, target: i64, rocket: &str, now: f64) {
        let game = self.game.clone();
        let row = &game.items.e["rockets"][rocket];
        let Some(aim) = self.target_at(target).await.filter(|_| self.can_fire()) else {
            return;
        };
        if self.refused(target, &aim).await.is_some() {
            return;
        }
        let base = num(&row["damage"]);
        if base > 0.0 {
            let damage = self.with_ctx(now, |s, c, _| {
                let more = c.mods.get("rocket").map_or(0.0, num);
                (base * s.rng.uniform(0.85, 1.0) * (1.0 + more)) as i64
            });
            let blow = lo_world::Blow {
                damage,
                hull_only: truthy(&row["hull_only"]),
                ammo: rocket.to_string(),
                ..Default::default()
            };
            self.strike(target, blow, None, now).await;
        }
        let steal = num(&row["shield_damage"]);
        if steal > 0.0 {
            let blow = lo_world::Blow {
                shield: steal as i64,
                lost: 1.0 - num(&row["shield_steal"]),
                ammo: rocket.to_string(),
                ..Default::default()
            };
            self.strike(target, blow, None, now).await;
            self.self_slow(row, rocket);
        }
    }

    /// The rocket slows the ship that fired it.
    fn self_slow(&self, row: &Value, rocket: &str) {
        if let (Some(link), Some(sec)) = (&self.map, row["self_slow"][1].as_f64()) {
            let _ = link.handle.try_send(lo_world::MapCmd::Effect {
                player: Some(link.player),
                alien: None,
                kind: "slow".into(),
                sec,
                value: row["self_slow"][0].clone(),
                source: Some(rocket.into()),
            });
        }
    }

    /// `special_hit`: the rocket's damage, then what it does to the alien.
    pub(crate) async fn special_hit(&mut self, target: i64, rocket: &str, now: f64) {
        if self.at_module(target) {
            return self.special_on_module(target, rocket, now).await;
        }
        let Some(aim) = self.aim_at(target).await else {
            return;
        };
        let Some(npc) = aim.data.clone().filter(|_| self.can_fire()) else {
            return;
        };
        let game = self.game.clone();
        let row = &game.items.e["rockets"][rocket];
        let name = Some(aim.name.as_str());
        let special = lo_game::lasers::name_match_in(&row["target_multiplier"], name);
        let base = num(&row["damage"]) * special.filter(|m| *m != 0.0).unwrap_or(1.0);
        let k = game.settings.multiplier("player_damage", Some("pve"));
        if base > 0.0 {
            let dmg = self.with_ctx(now, |s, c, _| {
                let m = |k: &str| c.mods.get(k).map_or(0.0, num);
                (base * s.rng.uniform(0.85, 1.0) * (1.0 + m("rocket") + m("npc"))) as i64
            });
            let blow = lo_world::Blow {
                damage: (dmg as f64 * k) as i64,
                hull_only: truthy(&row["hull_only"]),
                ammo: rocket.to_string(),
                ..Default::default()
            };
            self.strike(target, blow, Some(&npc), now).await;
        }
        let steal = num(&row["shield_damage"]);
        if steal > 0.0 {
            let blow = lo_world::Blow {
                shield: (steal * k) as i64,
                lost: 1.0 - num(&row["shield_steal"]),
                ammo: rocket.to_string(),
                ..Default::default()
            };
            self.strike(target, blow, Some(&npc), now).await;
            self.self_slow(row, rocket);
        }
        if self.aim_at(target).await.is_none() {
            return;
        }
        let mut longest: f64 = 0.0;
        let look = num(&row["look_sec"]);
        if look > 0.0 {
            let model = self.other_look(row, &npc, now);
            let msg = |on: bool| {
                (
                    "VisualModifierCommand".to_string(),
                    json!({"userId": target, "modifier": 25, "attribute": 0, "additionalAttribute": model, "count": 0,
                           "activated": on}),
                )
            };
            self.reply(vec![msg(true)]);
            let off = Later::Say(vec![msg(false)]);
            self.fire.later.push((now + look, off));
        }
        let id = lo_core::EntityId(target.max(0) as u64);
        for (kind, v) in row["effect"].as_object().into_iter().flatten() {
            let sec = num(&v[1]);
            longest = longest.max(sec);
            if let Some(link) = &self.map {
                let _ = link.handle.try_send(lo_world::MapCmd::Effect {
                    player: None,
                    alien: Some(id),
                    kind: kind.clone(),
                    sec,
                    value: v[0].clone(),
                    source: Some(rocket.into()),
                });
            }
        }
        if let Some(fx) = row["fx"].as_str() {
            self.reply(vec![self.legacy(&format!("0|n|fx|start|{fx}|{target}"))]);
            let end = Later::Say(vec![self.legacy(&format!("0|n|fx|end|{fx}|{target}"))]);
            self.fire.later.push((now + longest, end));
        }
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(lo_world::MapCmd::Provoke {
                player: link.player,
                alien: id,
            });
        }
    }

    /// WIZ-X: the look of another ship; the events have their own.
    fn other_look(&mut self, row: &Value, npc: &Value, now: f64) -> String {
        let game = self.game.clone();
        let on = |k: &str| game.cal.is_active(k, now);
        let id = |v: &Value| match v {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        let event = row["look_event"].as_object().into_iter().flatten();
        if let Some((_, m)) = event.into_iter().find(|(k, _)| on(k)) {
            return id(m);
        }
        let chances = row["look_chances"].as_object().into_iter().flatten();
        let pool: Vec<String> = chances
            .filter(|(k, _)| on(k))
            .flat_map(|(_, ms)| ms.as_array().into_iter().flatten().map(id))
            .collect();
        if !pool.is_empty() && self.rng.random() < row["look_chance"].as_f64().unwrap_or(1.0) {
            return self.rng.choice(&pool).clone();
        }
        let types = game.world_data.cfg["types"].as_object();
        let number = |k: &str, t: &Value| t.get("model").map_or(k.to_string(), id).parse().ok();
        let own: Option<i64> = npc.get("model").and_then(|m| id(m).parse().ok());
        let models: std::collections::BTreeSet<i64> = types
            .into_iter()
            .flatten()
            .filter_map(|(k, t)| number(k, t))
            .filter(|m| Some(*m) != own)
            .collect();
        let models: Vec<i64> = models.into_iter().collect();
        if models.is_empty() {
            return String::new();
        }
        self.rng.choice(&models).to_string()
    }
}
