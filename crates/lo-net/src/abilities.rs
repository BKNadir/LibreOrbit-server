//! The ship's abilities at work (`ship_ability.Engine`): activation, what they do while they run, their end and their cooldown.
//!
//! Bonuses are read by `stats::mods`; Revenge, Assimilate, Prismatic Reflecting, Volt Back-up and Last Stand by the map (`Defense`).
//! Not ported yet: the P.E.T. of Tartarus' full set.

use super::*;
use crate::fire::Later;
use lo_game::ship_ability as sa;
use lo_game::shot;
use lo_world::{Around, Near, Pos};
use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::atomic::{AtomicI64, Ordering};

const ATTACK_LASER: i32 = 1;
/// The look of an instant ability is taken away after this long.
const LOOK_SEC: f64 = 1.0;
/// Target Marker, Citadel's Travel Mode and Protection: drawn by the activation message.
const ACTIVATION_ONLY: [i64; 3] = [106, 107, 108];
const ULTIMATE_CLOAK: i64 = 103;
const WYVERN_DESIGN: &str = "ship_retiarus-plus_design_retiarus-plus-wyvern";
/// The abilities a second click ends.
const REPEAT_END: [&str; 2] = [
    "ability_retiarus-plus_chsp",
    "ability_solaris-plus_incinerate-plus",
];
const HECATE: [&str; 2] = [
    "ability_hecate_particle-beam",
    "ability_hecate-plus_particle-beam-plus",
];
const BEAM_SEC: f64 = 5.0;
const BEAM_FIRST: i64 = 8050;
const BEAM_MORE: i64 = 6000;
const BEAM_SLOW: f64 = 0.1;
const BEACON: &str = "experiment_beacon";
/// Hyperion's Anchor on a pilot.
const PVP_SLOW: f64 = 0.4;
static PODS: AtomicI64 = AtomicI64::new(980_001);

struct Beam {
    item: String,
    target: i64,
    start: f64,
    last: f64,
}

#[derive(Default)]
pub(crate) struct Abilities {
    /// Running ability -> its end.
    ending: Vec<(String, f64)>,
    /// Those cooling down.
    waiting: Vec<String>,
    /// Charge Shot: ability, target, start.
    charging: Vec<(String, i64, f64)>,
    beams: Vec<Beam>,
    /// The look sent for an ability, so that the same one is taken away: unit, attribute, extra.
    shown: HashMap<String, (i64, i64, String)>,
    /// Last Stand's look -> its end.
    flash: Vec<(String, f64)>,
    /// The group member an ability links to.
    mate: Option<i64>,
    pods: HashMap<String, i64>,
    next_second: f64,
    /// The sight the map knows (Recon).
    vision: f64,
    dead: bool,
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

impl Abilities {
    /// A new map: what was running goes on.
    pub fn new(game: &Player, now: f64) -> Abilities {
        let mut a = Abilities {
            vision: 1.0,
            ..Default::default()
        };
        let p = game.lock();
        for item in sa::ship_items(&game.items, &p) {
            let s = &p.d["ship_abilities"][&item];
            let toggle = truthy(&sa::row_of(&game.items, &item)["toggle"]);
            if !toggle && now < num(&s["end_time"]) {
                a.ending.push((item, num(&s["end_time"])));
            } else if now < num(&s["ready"]) {
                a.waiting.push(item);
            }
        }
        a
    }

    fn wait(&mut self, item: &str) {
        if !self.waiting.iter().any(|i| i == item) {
            self.waiting.push(item.to_string());
        }
    }
}

fn effect_msg(kind: &str, sec: f64, value: Value, item: &str, on: On) -> lo_world::MapCmd {
    let (player, alien) = match on {
        On::Alien(id) => (None, Some(id)),
        On::Pilot(p) => (Some(p), None),
    };
    lo_world::MapCmd::Effect {
        player,
        alien,
        kind: kind.into(),
        sec,
        value,
        source: Some(item.into()),
    }
}

#[derive(Clone, Copy)]
enum On {
    Alien(lo_core::EntityId),
    Pilot(lo_core::PlayerId),
}

impl Session {
    pub(crate) fn tell(&self, cmd: lo_world::MapCmd) {
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(cmd);
        }
    }

    fn effect_on(&self, on: On, kind: &str, sec: f64, value: Value, item: &str) {
        self.tell(effect_msg(kind, sec, value, item, on));
    }

    /// `stats_msgs`: the bonuses changed; the map learns the speed and the protection.
    fn ability_stats(&mut self, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let (msgs, speed) = {
            let mut p = game.lock();
            let msgs = self.ship_stats(&mut p, now);
            (msgs, p.d["ship"]["speed"].as_f64())
        };
        if let (Some(player), Some(speed)) = (self.map.as_ref().map(|l| l.player), speed) {
            self.tell(lo_world::MapCmd::Speed { player, speed });
        }
        msgs
    }

    /// `refresh`: the cloak, the sight and the protection follow the abilities.
    fn ability_refresh(&mut self, now: f64) {
        self.push_defense(now);
        // the others see the cloak at the next step
        self.next_look = 0.0;
        let vision = {
            let p = self.game.lock();
            let v = sa::effect(&self.game.items, &p, "vision", now);
            v.map_or(1.0, |v| num(&v))
        };
        if vision != self.abilities.vision
            && let Some(player) = self.map.as_ref().map(|l| l.player)
        {
            self.abilities.vision = vision;
            self.tell(lo_world::MapCmd::Vision {
                player,
                factor: vision,
            });
        }
    }

    fn ability_timer(&self, item: &str, now: f64) -> Msg {
        sa::timer_msg(&self.game.items, &mut self.game.lock(), item, now)
    }

    /// `line`: "... activated" or "... deactivated".
    pub(crate) fn ability_line(&self, item: &str, stop: bool) -> Vec<Msg> {
        let text = &sa::row_of(&self.game.items, item)["text"][usize::from(stop)];
        text.as_str().map(|k| self.stm(k)).into_iter().collect()
    }

    /// `appearance`: the client's `VisualModifier` of an ability.
    fn ability_look(&mut self, item: &str, target: Option<i64>, on: bool) -> Vec<Msg> {
        let look = sa::row_of(&self.game.items, item)["visual"].clone();
        let uid = self.uid();
        if on {
            let chosen = *self.selected.lock().unwrap_or_else(|e| e.into_inner());
            let target = target.or(chosen);
            let attr = match &look["attr"] {
                Value::String(s) if s == "target" => target.unwrap_or(0),
                // Shield Link: a group member near, otherwise the ship itself
                Value::String(_) => self.abilities.mate.unwrap_or(uid),
                v => v.as_i64().unwrap_or(0),
            };
            let unit = if look["on"].as_str() == Some("target") {
                target.unwrap_or(uid)
            } else {
                uid
            };
            let extra = if look["extra"].as_str() == Some("target") {
                target.unwrap_or(0).to_string()
            } else {
                String::new()
            };
            let shown = (unit, attr, extra);
            self.abilities.shown.insert(item.to_string(), shown);
        }
        let shown = if on {
            self.abilities.shown.get(item).cloned()
        } else {
            self.abilities.shown.remove(item)
        };
        let Some((unit, attr, extra)) = shown else {
            return Vec::new();
        };
        let mut kind = look["appearance"].as_i64().unwrap_or(0);
        if self.wyvern() {
            kind = match kind {
                147 => 149,
                148 => 150,
                k => k,
            };
        }
        vec![(
            "VisualModifierCommand".to_string(),
            json!({"userId": unit, "modifier": kind, "attribute": attr, "additionalAttribute": extra, "count": 0,
                   "activated": on}),
        )]
    }

    fn wyvern(&self) -> bool {
        self.game.lock().ship(None)["design"].as_str() == Some(WYVERN_DESIGN)
    }

    /// `visual_on` and `visual_off`.
    fn ability_visual(&mut self, item: &str, target: Option<i64>, on: bool, at: Pos) -> Vec<Msg> {
        let row = sa::row_of(&self.game.items, item).clone();
        let look = &row["visual"];
        let uid = self.uid();
        let whom = target.unwrap_or(uid);
        if !look["appearance"].is_null() {
            return self.ability_look(item, target, on);
        }
        if !look["entity"].is_null() {
            let kind = json!({"_": "AssetTypeModule", "typeValue": look["entity"]});
            if !on {
                let gone = self.abilities.pods.remove(item);
                let gone = gone.map(|id| {
                    let f = json!({"assetType": kind, "uid": id});
                    ("AssetRemoveCommand".to_string(), f)
                });
                return gone.into_iter().collect();
            }
            let id = PODS.fetch_add(1, Ordering::Relaxed);
            self.abilities.pods.insert(item.to_string(), id);
            let faction = self.game.lock().d["pilot"]["factionId"]
                .as_i64()
                .unwrap_or(0);
            return vec![(
                "AssetCreateCommand".to_string(),
                json!({"designId": 0, "clanId": 0, "showBubble": false, "userName": "", "assetId": id, "expansionStage": 0,
                       "modifier": [], "type": kind, "detectedByWarnRadar": false, "invisible": false, "posX": at.x as i64,
                       "posY": at.y as i64, "clanRelation": {"_": "ClanRelationModule", "type": 0}, "clanTag": "",
                       "factionId": faction, "visibleOnWarnRadar": false}),
            )];
        }
        if let Some(e) = look["effect"].as_i64() {
            let long = self.ability_sec(item) > 0.0 || row.get("toggle").is_some_and(truthy);
            // the client's own command draws only Solace; the others go with the old text
            if e != 1 {
                let to = target.map_or(String::new(), |t| format!("|{t}"));
                let (op, long) = if on { ("A", i64::from(long)) } else { ("D", 0) };
                return vec![self.legacy(&format!("0|n|SD|{op}|{e}|{long}|{uid}{to}"))];
            }
            return vec![if on {
                (
                    "AbilityEffectActivationCommand".to_string(),
                    json!({"selectedAbilityId": e, "activatorId": uid, "isPersistent": long, "targetIds": [whom]}),
                )
            } else {
                (
                    "AbilityEffectDeActivationCommand".to_string(),
                    json!({"selectedAbilityId": e, "activatorId": uid, "targetIds": [whom]}),
                )
            }];
        }
        let Some(id) = look["launch"].as_i64() else {
            return Vec::new();
        };
        let mut msgs = Vec::new();
        if on {
            msgs.push((
                "AbilityStartCommand".to_string(),
                json!({"selectedAbilityId": id, "activatorId": uid, "noStopCommand": false}),
            ));
            if ACTIVATION_ONLY.contains(&id) {
                msgs.push((
                    "AbilityEffectActivationCommand".to_string(),
                    json!({"selectedAbilityId": id, "activatorId": uid, "isPersistent": true, "targetIds": [whom]}),
                ));
            }
        } else {
            msgs.push((
                "AbilityStopCommand".to_string(),
                json!({"selectedAbilityId": id, "activatorId": uid, "targetIds": [whom]}),
            ));
        }
        // the stop uncloaks the ship: the cloak CPU may still hide it
        let cpu = || truthy(&self.game.lock().d["cpu_hidden"]);
        if id == ULTIMATE_CLOAK && (on || cpu()) {
            msgs.push(self.legacy(&format!("0|n|INV|{uid}|1")));
        }
        msgs
    }

    fn ability_sec(&self, item: &str) -> f64 {
        sa::duration(&self.game.items, &self.game.lock(), item)
    }

    /// `foes`: the pilots within reach that may be attacked.
    async fn foes(&mut self, near: &Around, radius: f64) -> Vec<(i64, lo_core::PlayerId)> {
        let mut out = Vec::new();
        for s in &near.ships {
            if s.at.distance(near.ship) > radius {
                continue;
            }
            let id = s.id.0 as i64;
            if let Some(aim) = self.aim_at(id).await
                && self.attack_error(id, &aim).is_none()
            {
                out.push((id, s.player));
            }
        }
        out
    }

    /// `player_combat._hit` by an ability.
    async fn hit_pilot(&mut self, id: i64, damage: i64, now: f64) {
        let Some(aim) = self.aim_at(id).await else {
            return;
        };
        if self.attack_error(id, &aim).is_some() {
            return;
        }
        let k = self.game.settings.multiplier("player_damage", Some("pvp"));
        let taken = aim.ship.as_ref().map_or(0.0, |s| s.laser_taken);
        let blow = lo_world::Blow {
            damage: (damage as f64 * k * (1.0 + taken).max(0.0)).round_ties_even() as i64,
            attack_type: ATTACK_LASER,
            ..Default::default()
        };
        self.strike(id, blow, None, now).await;
    }

    /// `activate`: a click on an ability.
    pub(crate) async fn ability_activate(&mut self, item: &str) {
        let now = lo_core::pytime::now();
        let game = self.game.clone();
        let row = sa::row_of(&game.items, item).clone();
        let toggle = truthy(&row["toggle"]);
        let (owned, running, ready, e, map_id) = {
            let mut p = game.lock();
            let owned = sa::ship_items(&game.items, &p).iter().any(|i| i == item);
            let running = sa::is_active(&game.items, &mut p, item, now);
            let ready = now >= num(&p.d["ship_abilities"][item]["ready"]);
            let e = sa::effect_def(&game.items, &p, item);
            let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
            (owned, running, ready, e, map_id)
        };
        if !owned {
            return game.log(&format!("   ability not on this ship: {item}"));
        }
        if running && REPEAT_END.contains(&item) {
            self.ability_end(item, now).await;
            return game.log(&format!("   ability ended early: {item}"));
        }
        let refuse = |s: &Session, why: &str| {
            s.reply(vec![s.ability_timer(item, now)]);
            game.log(&format!("   {why}: {item}"));
        };
        if !self.can_fire() || (running && !toggle) || !ready {
            return refuse(self, "ability unavailable (cooling down or active)");
        }
        if e.get("last_stand").is_some_and(truthy) {
            return self.arm_last_stand(item, now);
        }
        let charges = num(&game.lock().d["ship_abilities"][item]["cargo"]);
        if e.contains_key("cargo") && charges == 0.0 {
            return refuse(self, "no charge for ability");
        }
        let gate = lo_game::combat_items::gate_map(&game.items, map_id);
        if e.contains_key("phase_out") && (gate || game.links.name(map_id).starts_with("5-")) {
            return refuse(self, "ability does not work on this map");
        }
        let near = self.around().await;
        let mut target = None;
        if row.get("targeted").is_some_and(truthy) {
            let chosen = *self.selected.lock().unwrap_or_else(|e| e.into_inner());
            let n = near.aliens.iter().find(|n| Some(n.id.0 as i64) == chosen);
            let far = |n: &Near| n.at.distance(near.ship) > game.combat.laser_range;
            let jump = e.contains_key("teleport_to_target");
            target = n.filter(|n| jump || !far(n)).cloned();
            if target.is_none() {
                return refuse(self, "no target in range for ability");
            }
        }
        let cooldown = self.with_ctx(now, |_, c, p| {
            let own = c.mods.get("cooldown").map_or(0.0, num);
            sa::cooldown(c.items, p, item)
                * (1.0 - own).max(0.0)
                * c.settings.multiplier("skill_cooldown", Some("skill"))
        });
        let name = row["name"].as_str().unwrap_or("").to_string();
        if toggle {
            let on = {
                let mut p = game.lock();
                let s = sa::state_of(&mut p, item);
                let on = !s.get("on").is_some_and(truthy);
                s.insert("on".into(), json!(on));
                s.insert("ready".into(), json!(now + cooldown));
                s.insert("cooldown_ms".into(), json!((cooldown * 1000.0) as i64));
                if on {
                    p.ach("ability", json!({"type": row["achievement"]}));
                }
                on
            };
            let mut msgs = self.ability_visual(item, None, on, near.ship);
            msgs.push(self.ability_timer(item, now));
            msgs.extend(self.ability_line(item, !on));
            // when the pause between two clicks ends the button can be pressed again
            self.abilities.wait(item);
            msgs.extend(self.ability_stats(now));
            self.ability_refresh(now);
            self.reply(msgs);
            return game.log(&format!(
                "   ability {name}: {}",
                if on { "on" } else { "off" }
            ));
        }
        let sec = self.ability_sec(item);
        let tid = target.as_ref().map(|t| t.id.0 as i64);
        {
            let mut p = game.lock();
            let s = sa::state_of(&mut p, item);
            s.insert("end_time".into(), json!(now + sec));
            s.insert("ready".into(), json!(now + sec + cooldown));
            s.insert("duration_ms".into(), json!((sec * 1000.0) as i64));
            s.insert("cooldown_ms".into(), json!((cooldown * 1000.0) as i64));
            s.insert("target".into(), json!(tid));
            if e.contains_key("cargo") {
                let n = s.get("cargo").cloned().unwrap_or(json!(0));
                s.insert("spent".into(), n);
                s.insert("cargo".into(), json!(0));
            }
            if let Some(v) = e.get("next_gsp") {
                s.insert("pending".into(), v.clone());
            }
            p.ach("ability", json!({"type": row["achievement"]}));
        }
        let mates = self.mates_near(&near);
        self.abilities.mate = mates.first().copied();
        let mut msgs = self.ability_visual(item, tid, true, near.ship);
        msgs.push(self.ability_timer(item, now));
        msgs.extend(self.ability_line(item, false));
        if let Some(share) = e.get("hp_percent") {
            let (max, share) = {
                let p = game.lock();
                let factor = sa::factor(&game.items, &p, item, "effect");
                (num(&p.d["ship"]["hitMax"]), num(share) * factor)
            };
            msgs.extend(self.heal(max * share, 0.0));
            self.heal_mates(&near, &mates, crate::groups::Heal::Share(share));
        }
        if let Some(t) = &target {
            msgs.extend(self.ability_on_target(item, &e, t, sec, now).await);
        }
        self.ability_around(item, &e, &near, target.as_ref(), sec, now)
            .await;
        if e.contains_key("rocket_cooldown_ms") && self.fire.gun.rocket_ready > now {
            // Rapid Fire: the rocket is ready at once
            self.fire.gun.rocket_ready = now;
            self.fire.later.retain(
                |(_, l)| !matches!(l, Later::Timer { group, .. } if *group == shot::ROCKET_GROUP),
            );
            msgs.push(shot::timer_msg(shot::ROCKET_GROUP, 0, false));
        }
        if e.contains_key("mods") {
            msgs.extend(self.ability_stats(now));
        }
        let end = now + if sec > 0.0 { sec } else { LOOK_SEC };
        self.abilities.ending.retain(|(i, _)| i != item);
        self.abilities.ending.push((item.to_string(), end));
        self.ability_refresh(now);
        self.reply(msgs);
        let sec = if sec > 0.0 {
            format!("{sec:.1}")
        } else {
            "instant".to_string()
        };
        let to = target.map_or(String::new(), |t| {
            format!(" -> {}", t.data["name"].as_str().unwrap_or(""))
        });
        game.log(&format!(
            "   ability: {name} ({sec} s, cooldown {} s){to}",
            cooldown as i64
        ));
    }

    /// What an ability does to its target.
    async fn ability_on_target(
        &mut self,
        item: &str,
        e: &serde_json::Map<String, Value>,
        t: &Near,
        sec: f64,
        now: f64,
    ) -> Vec<Msg> {
        let on = On::Alien(t.id);
        let mut msgs = Vec::new();
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return msgs;
        };
        let afflict =
            |kind: &str, sec: f64, value: Value, extra: Value| lo_world::MapCmd::Afflict {
                player,
                alien: t.id,
                kind: kind.into(),
                sec,
                value,
                source: item.into(),
                extra: extra.as_object().cloned().unwrap_or_default(),
            };
        if let Some(v) = e.get("target_shield_damage") {
            self.effect_on(on, "shield_damage_taken", sec, v.clone(), item);
        }
        if e.get("teleport_to_target").is_some_and(truthy) {
            msgs.push(self.teleport(t.at));
        }
        if let Some(share) = e.get("target_shield_off") {
            let taken = self
                .map_ask(|reply| lo_world::MapCmd::ShieldOff {
                    alien: t.id,
                    share: num(share),
                    reply,
                })
                .await;
            let mut p = self.game.lock();
            sa::state_of(&mut p, item).insert("shut_off".into(), json!(taken.unwrap_or(0)));
        }
        if let Some(v) = e.get("target_fire_interval") {
            self.tell(afflict(
                "shot_disrupted",
                sec,
                json!(0),
                json!({"interval": v}),
            ));
        }
        if let Some(z) = e.get("poison") {
            let k = self.game.settings.multiplier("player_damage", Some("pve"));
            let f = |key: &str| num(&z[key]) * k;
            let extra = json!({"increase": f("increase"), "max_count": f("max_count"), "remaining": f("total"), "next": now});
            self.tell(afflict("poison", sec + 1.0, json!(f("first")), extra));
        }
        if let Some(v) = e.get("target_damage") {
            self.effect_on(on, "damage_bonus", sec, v.clone(), item);
            let id = t.id.0;
            msgs.push((
                "MarkTargetCommand".to_string(),
                json!({"userId": id, "targetId": id, "positionX": t.at.x as i64, "positionY": t.at.y as i64}),
            ));
        }
        if e.contains_key("reload") {
            let id = t.id.0 as i64;
            self.abilities.charging.retain(|(i, ..)| i != item);
            self.abilities.charging.push((item.to_string(), id, now));
        }
        if let Some(v) = e.get("target_freeze") {
            self.effect_on(on, "frozen", num(v), json!(1.0), item);
        }
        if let Some(v) = e.get("target_slow") {
            self.effect_on(on, "slow", sec, v.clone(), item);
        }
        msgs
    }

    /// The abilities that reach further than one target.
    async fn ability_around(
        &mut self,
        item: &str,
        e: &serde_json::Map<String, Value>,
        near: &Around,
        target: Option<&Near>,
        sec: f64,
        now: f64,
    ) {
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return;
        };
        if let Some(r) = e.get("draw_fire") {
            self.tell(lo_world::MapCmd::DrawFire {
                player,
                radius: num(r),
            });
        }
        if e.get("cloak").is_some_and(truthy) {
            self.tell(lo_world::MapCmd::LetGo { player });
        }
        let chosen = *self.selected.lock().unwrap_or_else(|e| e.into_inner());
        if HECATE.contains(&item)
            && let Some(target) = chosen
        {
            self.abilities.beams.retain(|b| b.item != item);
            self.abilities.beams.push(Beam {
                item: item.to_string(),
                target,
                start: now,
                last: now,
            });
        }
        let area = e.get("area_slow");
        let reach = area.map_or(0.0, |a| num(&a["radius"]));
        let reach = if reach == 0.0 && e.contains_key("target_slow") {
            self.game.combat.laser_range
        } else {
            reach
        };
        if reach > 0.0 {
            for (id, pilot) in self.foes(near, reach).await {
                if let Some(v) = e.get("target_slow").filter(|_| chosen == Some(id)) {
                    self.effect_on(On::Pilot(pilot), "slow", sec, v.clone(), item);
                }
                if area.is_some() {
                    self.effect_on(On::Pilot(pilot), "slow", sec, json!(PVP_SLOW), item);
                }
            }
        }
        if let Some(a) = area {
            let center = target.map_or(near.ship, |t| t.at);
            for n in near.within(center, num(&a["radius"])) {
                self.effect_on(On::Alien(n.id), "slow", sec, a["ratio"].clone(), item);
            }
        }
        if let (Some(z), Some(t)) = (e.get("chain_damage"), target) {
            let mut hit: Vec<&Near> = Vec::new();
            let mut damage = num(&z["first"]);
            let mut next = Some(t);
            while let Some(n) = next.filter(|_| hit.len() < num(&z["target"]) as usize) {
                hit.push(n);
                self.effect_on(On::Alien(n.id), "frozen", 1.0, json!(1.0), item);
                self.tech_hits(&[n], damage as i64, ATTACK_LASER, now).await;
                damage *= 1.0 + num(&z["increase"]);
                let rest = near.within(n.at, num(&z["range"])).into_iter();
                let rest = rest.filter(|m| !hit.iter().any(|h| h.id == m.id));
                next = rest.min_by(|a, b| a.at.distance(n.at).total_cmp(&b.at.distance(n.at)));
            }
            let jumps = hit.len() as f64 - 1.0;
            sa::charge(&self.game.items, &mut self.game.lock(), "chain", jumps);
        }
        if let (Some(u), Some(t)) = (e.get("triangle_blast"), target) {
            // three overlapping blasts in a triangle behind the target
            let d = t.at.distance(near.ship);
            let d = if d == 0.0 { 1.0 } else { d };
            let (ux, uy) = ((t.at.x - near.ship.x) / d, (t.at.y - near.ship.y) / d);
            let gap = num(&u["distance"]);
            for (along, side) in [(1.0, 0.0), (2.0, 1.0), (2.0, -1.0)] {
                let x = t.at.x + (along * ux - side * uy) * gap;
                let y = t.at.y + (along * uy + side * ux) * gap;
                let hits = near.within(Pos::new(x, y), num(&u["radius"]));
                self.tech_hits(&hits, num(&u["damage"]) as i64, ATTACK_LASER, now)
                    .await;
            }
        }
    }

    /// The ship is at once somewhere else.
    fn teleport(&self, to: Pos) -> Msg {
        let to = Pos::new(to.x.trunc(), to.y.trunc());
        if let Some(player) = self.map.as_ref().map(|l| l.player) {
            self.tell(lo_world::MapCmd::Teleport { player, to });
        }
        (
            "MoveCommand".to_string(),
            json!({"userId": self.uid(), "x": to.x as i64, "y": to.y as i64, "timeToTarget": 0}),
        )
    }

    /// Last Stand is set once and waits for the lethal hit; a second click turns it off.
    fn arm_last_stand(&mut self, item: &str, now: f64) {
        let game = self.game.clone();
        let (set, msgs) = {
            let mut p = game.lock();
            let s = sa::state_of(&mut p, item);
            let set = !s.get("built").is_some_and(truthy);
            s.insert("built".into(), json!(set));
            let what = if set { "activated" } else { "stopped" };
            let mut msgs = vec![self.stm(&format!("msg_last_stand_{what}"))];
            msgs.extend(self.menu_items(&mut p, &[item], now));
            (set, msgs)
        };
        self.push_defense(now);
        self.reply(msgs);
        let what = if set { "installed" } else { "turned off" };
        game.log(&format!("   Last Stand {what}"));
    }

    /// The map kept the ship from its end: Volt Back-up, or Last Stand.
    pub(crate) async fn saved(&mut self, last_stand: bool) {
        let now = lo_core::pytime::now();
        let game = self.game.clone();
        let key = if last_stand { "last_stand" } else { "undying" };
        let item = {
            let p = game.lock();
            let items = sa::ship_items(&game.items, &p);
            let mut items = items.into_iter();
            items.find(|i| {
                sa::effect_def(&game.items, &p, i)
                    .get(key)
                    .is_some_and(truthy)
            })
        };
        let Some(item) = item else {
            return;
        };
        if !last_stand {
            self.ability_end(&item, now).await;
            return game.log("   Volt Back-up: HP 1, invulnerable");
        }
        let cooldown = self.with_ctx(now, |_, c, p| {
            let own = c.mods.get("cooldown").map_or(0.0, num);
            sa::cooldown(c.items, p, &item)
                * (1.0 - own).max(0.0)
                * c.settings.multiplier("skill_cooldown", Some("skill"))
        });
        {
            let mut p = game.lock();
            let s = sa::state_of(&mut p, &item);
            s.insert("end_time".into(), json!(now));
            s.insert("ready".into(), json!(now + cooldown));
            s.insert("cooldown_ms".into(), json!((cooldown * 1000.0) as i64));
            s.insert("built".into(), json!(false));
        }
        self.abilities.wait(&item);
        let until = now + LOOK_SEC * 2.0;
        self.abilities.flash.push((item.clone(), until));
        let mut msgs = self.ability_look(&item, None, true);
        msgs.push(self.ability_timer(&item, now));
        msgs.push(self.stm("msg_last_stand_stopped"));
        msgs.extend(self.menu_items(&mut game.lock(), &[&item], now));
        self.push_defense(now);
        self.reply(msgs);
    }

    /// `finish`: the effect is over, its cooldown runs.
    async fn ability_finish(&mut self, item: &str, now: f64) {
        let game = self.game.clone();
        self.abilities.ending.retain(|(i, _)| i != item);
        let e = sa::effect_def(&game.items, &game.lock(), item);
        let mut msgs = Vec::new();
        if let Some(r) = e.get("phase_out").filter(|_| self.can_fire()) {
            // the ship comes back a little further, anywhere around
            let at = self.around().await.ship;
            let a = self.rng.uniform(0.0, TAU);
            let (w, h) = self.map_size();
            let x = (at.x + num(r) * a.cos()).max(0.0).min(w);
            let y = (at.y + num(r) * a.sin()).max(0.0).min(h);
            msgs.push(self.teleport(Pos::new(x, y)));
        }
        if let Some(i) = self.abilities.charging.iter().position(|(i, ..)| i == item) {
            let (_, target, start) = self.abilities.charging.remove(i);
            self.discharge(item, &e, target, start, now).await;
        }
        self.ability_close(item, &e, msgs, now);
    }

    /// The end of an ability but for what must ask the map.
    fn ability_close(
        &mut self,
        item: &str,
        e: &serde_json::Map<String, Value>,
        mut msgs: Vec<Msg>,
        now: f64,
    ) {
        let game = self.game.clone();
        self.abilities.ending.retain(|(i, _)| i != item);
        let (target, back) = {
            let mut p = game.lock();
            let s = sa::state_of(&mut p, item);
            let back = s.shift_remove("shut_off").map_or(0, |v| num(&v) as i64);
            (s.get("target").and_then(Value::as_i64), back)
        };
        msgs.extend(self.ability_visual(item, target, false, Pos::default()));
        if let Some(id) = target {
            let alien = lo_core::EntityId(id.max(0) as u64);
            if back > 0 {
                self.tell(lo_world::MapCmd::ShieldBack {
                    alien,
                    amount: back,
                });
            }
            self.tell(lo_world::MapCmd::Cure {
                alien,
                source: item.into(),
            });
        }
        let (dead, shield) = {
            let p = game.lock();
            let g = &p.d["ship"];
            (num(&g["hitPoints"]) <= 0.0, num(&g["shield"]))
        };
        if let Some(loss) = e.get("shield_loss").filter(|_| !dead) {
            // Weaken Shields costs the pilot some of his own
            msgs.extend(self.heal(0.0, -shield * num(loss)));
        }
        if self.ability_sec(item) > 0.0 {
            msgs.push(self.ability_timer(item, now));
            msgs.extend(self.ability_line(item, true));
        }
        if e.contains_key("mods") {
            msgs.extend(self.ability_stats(now));
        }
        self.abilities.wait(item);
        self.ability_refresh(now);
        self.reply(msgs);
    }

    fn map_size(&self) -> (f64, f64) {
        let map_id = self.game.lock().d["position"]["mapId"]
            .as_i64()
            .unwrap_or(1);
        let cfg = &self.game.world_data.cfg;
        let own = &cfg["maps"][map_id.to_string()]["size"];
        let size = if own.is_null() { &cfg["map_size"] } else { own };
        (num(&size[0]), num(&size[1]))
    }

    /// Charge Shot leaves; the Plus shares it among those around the target.
    async fn discharge(
        &mut self,
        item: &str,
        e: &serde_json::Map<String, Value>,
        target: i64,
        start: f64,
        now: f64,
    ) {
        let d = &e["reload"];
        let damage = (num(&d["per_second"]) * (now - start)).min(num(&d["maximum"]));
        let near = self.around().await;
        let aimed = near.aliens.iter().find(|n| n.id.0 as i64 == target);
        let Some(n) = aimed.filter(|_| damage > 0.0) else {
            return;
        };
        let mut hits = vec![n];
        if let Some(r) = d["split_radius"].as_f64() {
            let more = near.within(n.at, r).into_iter();
            hits.extend(more.filter(|m| m.id != n.id));
        }
        let look = &sa::row_of(&self.game.items, item)["visual"]["appearance"];
        if look.as_i64() == Some(147) {
            let (out, shot, hit) = if self.wyvern() {
                (15, 14, 16)
            } else {
                (12, 11, 13)
            };
            let play = |by: i64, to: Vec<i64>, what: i64| -> Msg {
                (
                    "PlayVisualEffectCommand".to_string(),
                    json!({"activatorId": by, "targetIds": to, "visualEffect": what}),
                )
            };
            let uid = self.uid();
            let mut msgs = vec![play(uid, vec![], out), play(uid, vec![target], shot)];
            msgs.extend(hits.iter().map(|m| play(m.id.0 as i64, vec![], hit)));
            self.reply(msgs);
        }
        let each = (damage / hits.len() as f64) as i64;
        self.tech_hits(&hits, each, ATTACK_LASER, now).await;
        self.game.log(&format!(
            "   Charge Shot: {} damage, {} targets",
            damage as i64,
            hits.len()
        ));
    }

    /// `end_now`: over before its time; the cooldown starts now.
    pub(crate) async fn ability_end(&mut self, item: &str, now: f64) {
        self.ability_cut(item, now);
        self.ability_finish(item, now).await;
    }

    fn ability_cut(&self, item: &str, now: f64) {
        let mut p = self.game.lock();
        let s = sa::state_of(&mut p, item);
        let end = s.get("end_time").map_or(0.0, num);
        if now < end {
            let ready = s.get("ready").map_or(now, num) - (end - now);
            s.insert("end_time".into(), json!(now));
            s.insert("ready".into(), json!(ready));
        }
    }

    /// `reveal`: attacking, collecting a box or jumping ends Ultimate Cloaking.
    pub(crate) fn ability_reveal(&mut self, now: f64) {
        let game = self.game.clone();
        let running: Vec<String> = {
            let mut p = game.lock();
            let items = sa::ship_items(&game.items, &p).into_iter();
            items
                .filter(|i| sa::is_active(&game.items, &mut p, i, now))
                .collect()
        };
        for item in running {
            let e = sa::effect_def(&game.items, &game.lock(), &item);
            if e.get("cloak").is_some_and(truthy) {
                self.ability_cut(&item, now);
                self.ability_close(&item, &e, Vec::new(), now);
                game.log("   cloaking ended");
            }
        }
    }

    /// Cyborg's Singularity II ends when another alien is selected.
    pub(crate) async fn ability_retarget(&mut self, target: i64) {
        const SINGULARITY: &str = "ability_venom";
        let chosen = *self.selected.lock().unwrap_or_else(|e| e.into_inner());
        if chosen.is_none_or(|c| c == target) {
            return;
        }
        let now = lo_core::pytime::now();
        let ends = {
            let mut p = self.game.lock();
            p.ship(None)["lootId"].as_str() == Some("ship_cyborg")
                && sa::is_active(&self.game.items, &mut p, SINGULARITY, now)
        };
        if ends {
            self.ability_end(SINGULARITY, now).await;
        }
    }

    /// `on_death`: everything ends, the charges are lost.
    async fn abilities_death(&mut self, now: f64) {
        let game = self.game.clone();
        self.abilities.charging.clear();
        self.abilities.beams.clear();
        for (item, _) in self.abilities.ending.clone() {
            self.ability_end(&item, now).await;
        }
        let items = sa::ship_items(&game.items, &game.lock());
        for item in items {
            let on = {
                let mut p = game.lock();
                let cargo = sa::effect_def(&game.items, &p, &item).contains_key("cargo");
                if cargo {
                    sa::state_of(&mut p, &item).insert("cargo".into(), json!(0));
                }
                let on = truthy(&p.d["ship_abilities"][&item]["on"]);
                if on {
                    sa::state_of(&mut p, &item).insert("on".into(), json!(false));
                }
                on
            };
            if on {
                let mut msgs = self.ability_visual(&item, None, false, Pos::default());
                msgs.push(self.ability_timer(&item, now));
                msgs.extend(self.ability_line(&item, true));
                self.ability_refresh(now);
                self.reply(msgs);
            }
        }
    }

    /// The step of the abilities.
    pub(crate) async fn ability_tick(&mut self, now: f64) {
        let game = self.game.clone();
        let dead = num(&game.lock().d["ship"]["hitPoints"]) <= 0.0;
        if dead && !self.abilities.dead {
            self.abilities_death(now).await;
        }
        self.abilities.dead = dead;
        let a = &self.abilities;
        if a.ending.is_empty() && a.waiting.is_empty() && a.flash.is_empty() && a.beams.is_empty() {
            return;
        }
        if now >= self.abilities.next_second {
            self.abilities.next_second = now + 1.0;
            let running: Vec<String> = {
                let mut p = game.lock();
                let items = sa::ship_items(&game.items, &p).into_iter();
                items
                    .filter(|i| sa::is_active(&game.items, &mut p, i, now))
                    .collect()
            };
            for item in running {
                self.ability_second(&item, dead, now).await;
            }
        }
        self.beam_tick(dead, now).await;
        let over = self.abilities.ending.iter().filter(|(_, end)| now >= *end);
        let over: Vec<String> = over.map(|(i, _)| i.clone()).collect();
        for item in over {
            self.ability_finish(&item, now).await;
        }
        let (gone, flash) = std::mem::take(&mut self.abilities.flash)
            .into_iter()
            .partition(|(_, end)| now >= *end);
        self.abilities.flash = flash;
        for (item, _) in gone {
            let msgs = self.ability_look(&item, None, false);
            self.reply(msgs);
        }
        let waiting = std::mem::take(&mut self.abilities.waiting);
        let mut msgs = Vec::new();
        for item in waiting {
            let (ready, owned) = {
                let p = game.lock();
                let ready = num(&p.d["ship_abilities"][&item]["ready"]);
                (ready, sa::ship_items(&game.items, &p).contains(&item))
            };
            if now < ready {
                self.abilities.waiting.push(item);
            } else if owned {
                msgs.push(self.ability_timer(&item, now));
            }
        }
        self.reply(msgs);
    }

    /// What works second by second: repairs, burning fields, the shield that melts, the charge of a Charge Shot.
    async fn ability_second(&mut self, item: &str, dead: bool, now: f64) {
        let game = self.game.clone();
        let (e, sec, factor) = {
            let p = game.lock();
            (
                sa::effect_def(&game.items, &p, item),
                sa::duration(&game.items, &p, item).max(1.0),
                sa::factor(&game.items, &p, item, "effect"),
            )
        };
        let area = e.get("area_damage").filter(|a| !a["per_second"].is_null());
        if let Some(a) = area.filter(|_| !dead) {
            let mut damage = num(&a["per_second"]);
            let share = num(&a["laser_share"]);
            if share != 0.0 {
                damage += share
                    * self.with_ctx(now, |s, c, p| {
                        let none = json!({});
                        let to = shot::Target {
                            name: "",
                            data: Some(&none),
                            friend: false,

                            structure: false,
                        };
                        shot::laser_damage(c, p, &mut s.fire.gun, &mut s.rng, "", &to).normal as f64
                    });
            }
            let near = self.around().await;
            let radius = num(&a["radius"]);
            let hits = near.within(near.ship, radius);
            self.tech_hits(&hits, damage as i64, ATTACK_LASER, now)
                .await;
            for (id, _) in self.foes(&near, radius).await {
                self.hit_pilot(id, damage as i64, now).await;
            }
        }
        if let Some(hp) = e.get("hp_repair").filter(|_| !dead) {
            let msgs = self.heal(num(hp) * factor / sec, 0.0);
            self.reply(msgs);
            let given = if item == "ability_aegis_hp-repair" {
                280_000.0
            } else {
                num(hp)
            };
            let near = self.around().await;
            let mates = self.mates_near(&near);
            self.heal_mates(&near, &mates, crate::groups::Heal::Hull(given / sec));
        }
        if let Some(share) = e.get("shield_melt").filter(|_| !dead) {
            let max = num(&game.lock().d["ship"]["shieldMax"]);
            let msgs = self.heal(0.0, -max * num(share));
            self.reply(msgs);
            let left = num(&game.lock().d["ship"]["shield"]);
            if left <= 0.0 && e.get("close_at_zero").is_some_and(truthy) {
                self.ability_end(item, now).await;
            }
        }
        let charging = self.abilities.charging.iter().find(|(i, ..)| i == item);
        if let (Some(d), Some((_, target, start))) = (e.get("reload"), charging.cloned()) {
            let near = self.around().await;
            let n = near.aliens.iter().find(|n| n.id.0 as i64 == target);
            let reach = n.is_some_and(|n| n.at.distance(near.ship) <= game.combat.laser_range);
            if !reach || num(&d["per_second"]) * (now - start) >= num(&d["maximum"]) {
                self.ability_end(item, now).await;
            }
        }
        if let Some(sh) = e.get("shield_repair").filter(|_| !dead) {
            let msgs = self.heal(0.0, num(sh) * factor / sec);
            self.reply(msgs);
            let given = if item == "ability_aegis_shield-repair" {
                125_000.0
            } else {
                num(sh)
            };
            let near = self.around().await;
            let mates = self.mates_near(&near);
            self.heal_mates(&near, &mates, crate::groups::Heal::Shield(given / sec));
        }
    }

    /// Hecate's Particle Beam, at pilots and at the experiments' beacons.
    async fn beam_tick(&mut self, dead: bool, now: f64) {
        for mut b in std::mem::take(&mut self.abilities.beams) {
            if dead || now - b.start > BEAM_SEC {
                continue;
            }
            if now - b.last >= 1.0 {
                b.last = now;
                let damage = BEAM_FIRST + BEAM_MORE * (now - b.start) as i64;
                let near = self.around().await;
                let slow = json!(BEAM_SLOW);
                let n = near.aliens.iter().find(|n| n.id.0 as i64 == b.target);
                if let Some(n) = n.filter(|n| n.tip == BEACON) {
                    self.tech_hits(&[n], damage, ATTACK_LASER, now).await;
                    self.effect_on(On::Alien(n.id), "slow", 1.5, slow.clone(), &b.item);
                }
                let s = near.ships.iter().find(|s| s.id.0 as i64 == b.target);
                if let Some(s) = s {
                    self.hit_pilot(b.target, damage, now).await;
                    self.effect_on(On::Pilot(s.player), "slow", 1.5, slow, &b.item);
                }
            }
            self.abilities.beams.push(b);
        }
    }
}
