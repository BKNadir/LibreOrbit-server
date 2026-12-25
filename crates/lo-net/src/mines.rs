//! What the pilot leaves on the map (`combat_items`: mines, fireworks, sprays) and the status effects on his ship (`world.hero_effect`,
//! `effect_stats_msgs`, `mine_effect_msgs`): their bonuses, the ship's speed and what the client shows.

use super::*;
use crate::fire::Later;
use lo_core::status_effects::Effects;
use lo_game::{combat_items as items, extras, shot};
use std::sync::atomic::{AtomicI64, Ordering};

const FIREWORKS: [(&str, i64); 5] = [
    ("ammunition_firework_fwx-s", 31),
    ("ammunition_firework_fwx-m", 32),
    ("ammunition_firework_fwx-l", 33),
    ("ammunition_firework_fwx-com", 34),
    ("ammunition_firework_fwx-rz", 35),
];
const FIREWORK_LIMIT: usize = 5;
const IGNITE: &str = "ammunition_firework_ignite";
/// Laid by aliens only.
const EVENT_MINES: [&str; 2] = ["curcubitor_mayini", "ammunition_mine_ice-01"];
const SPRAY_PREFIX: &str = "ammunition_specialammo_spray_";
/// The client's `spray_<n>` patterns, in its order.
const SPRAYS: [&str; 28] = [
    "cross",
    "hearts",
    "ko",
    "like",
    "skull",
    "eggle",
    "space-bunny",
    "eggtopia",
    "easter-eggs",
    "shoot",
    "heartbreak",
    "watchingyou",
    "strong",
    "biohazard",
    "healing",
    "wash-hands",
    "celebrate",
    "peace",
    "question",
    "crown",
    "fist-bump",
    "hand-shake",
    "batman",
    "hand",
    "turkeydinner",
    "frozen-hand",
    "snowflake",
    "yeti",
];
const SPRAY_ASSET: i64 = 69;
const SPRAY_GROUP: i64 = 57;
const SPRAY_SEC: f64 = 30.0;
const SPRAY_OFFSET: (i64, i64) = (-200, -400);
/// Unique on the server: the other pilots of the map see the sprays too.
static SPRAY_SEQ: AtomicI64 = AtomicI64::new(970_001);

/// The effects the ship carries and the looks shown for them, with their end.
#[derive(Default)]
pub(crate) struct HeroEffects {
    now: Effects,
    infection: f64,
    slowed: f64,
}

fn end(e: &Value) -> f64 {
    e["end_time"].as_f64().unwrap_or(0.0)
}

impl Session {
    pub(crate) async fn lay(&mut self, item: &str, now: f64) -> bool {
        if self.game.items.s()["mines"].get(item).is_some() && !EVENT_MINES.contains(&item) {
            self.lay_mine(item, now).await;
        } else if let Some((loot, kind)) = FIREWORKS.iter().find(|(l, _)| *l == item) {
            self.firework(loot, *kind, now).await;
        } else if item == IGNITE {
            let boxes = std::mem::take(&mut self.gear.fireworks);
            if !boxes.is_empty() {
                let fired = self.legacy(&format!("0|n|FWG|{}", boxes.join("|")));
                self.reply(vec![fired]);
                self.game
                    .log(&format!("   fireworks fired: {}", boxes.len()));
            }
        } else if let Some(name) = item.strip_prefix(SPRAY_PREFIX) {
            self.spray(item, name, now).await;
        } else {
            return false;
        }
        true
    }

    /// `place_mine`.
    async fn lay_mine(&mut self, loot: &str, now: f64) {
        let game = self.game.clone();
        let s = game.items.s();
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return;
        };
        let can = self.can_fire();
        let order = self.with_ctx(now, |me, c, p| {
            let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            let group = items::item_cooldown(c.items, loot)?.0;
            if !can
                || game.links.map_class(map_id) == "X-1"
                || shot::ammo(p, loot) <= 0
                || !me.ready(p, &group, now)
            {
                return None;
            }
            let m = |k: &str| c.mods.get(k).and_then(Value::as_f64).unwrap_or(0.0);
            let radius = s["mine"]["explosion"].as_f64().unwrap_or(0.0);
            me.gear.seq += 1;
            Some(lo_world::mines::MineOrder {
                player,
                hash: format!("M{}_{}", p.user_id().unwrap_or(0), me.gear.seq),
                loot: loot.to_string(),
                cfg: s["mines"][loot].clone(),
                rule: s["mine"].clone(),
                damage: (1.0 + m("mine") + m("mine_lance")).max(0.0),
                radius: radius * (1.0 + m("mine_radius")).max(0.0),
                own: s["mine"]["self_damage"] == true && c.settings.switch("own_mine"),
                looks: (c.skills.maxed(p, "1"), c.skills.maxed(p, "5b")),
            })
        });
        let Some(order) = order else {
            game.log(&format!("   mine not placed: {loot}"));
            return;
        };
        if self.in_peace() {
            game.log("   mine not placed: safe zone");
            return;
        }
        let shown = order.clone();
        let order = Box::new(order);
        let laid = self
            .map_ask(|reply| lo_world::MapCmd::LayMine { order, reply })
            .await;
        let at = match laid {
            Some(Ok(at)) => at,
            Some(Err(key)) if !key.is_empty() => return self.reply(vec![self.stm(key)]),
            _ => return,
        };
        let msgs = self.with_ctx(now, |me, c, p| {
            shot::use_ammo(p, c.settings, loot, 1);
            p.ach("shot", json!({"weapon": "MINE"}));
            let mut msgs = me.ammo_msgs(p, loot, now);
            msgs.push(("AddMineCommand".to_string(), shown.shown(at)));
            msgs.extend(me.cooldown(c, p, loot));
            msgs
        });
        self.reply(msgs);
        let (x, y) = (at.x as i64, at.y as i64);
        game.log(&format!("   mine: {loot} ({x}, {y})"));
    }

    /// `place_firework`: each digit of the color is a stage's.
    async fn firework(&mut self, loot: &str, kind: i64, now: f64) {
        let game = self.game.clone();
        let at = self.map_pos().await.filter(|_| self.can_fire());
        let ready = at.filter(|_| {
            self.gear.fireworks.len() < FIREWORK_LIMIT && shot::ammo(&game.lock(), loot) > 0
        });
        let Some(at) = ready else {
            game.log(&format!("   firework not placed: {loot}"));
            return;
        };
        let (x, y) = (at.x as i64, at.y as i64);
        let colour = (0..3).fold(0, |c, _| c * 10 + self.rng.choice(&[1i64, 2, 3]));
        let msgs = self.with_ctx(now, |me, c, p| {
            shot::use_ammo(p, c.settings, loot, 1);
            me.gear.seq += 1;
            let hash = format!("F{}_{}", p.user_id().unwrap_or(0), me.gear.seq);
            me.gear.fireworks.push(hash.clone());
            let mut msgs = me.ammo_msgs(p, loot, now);
            msgs.push((
                "AddFireworkBoxCommand".to_string(),
                json!({"hash": hash, "x": x, "y": y, "colourCode": colour, "typeId": kind, "eventModifier": ""}),
            ));
            msgs
        });
        self.reply(msgs);
        game.log(&format!("   firework: {loot} ({x}, {y})"));
    }

    /// `spray`: a picture on the ground for 30 s.
    async fn spray(&mut self, loot: &str, name: &str, now: f64) {
        let game = self.game.clone();
        let Some(design) = SPRAYS.iter().position(|s| *s == name) else {
            return;
        };
        let Some(at) = self.map_pos().await.filter(|_| self.can_fire()) else {
            return;
        };
        let (x, y) = (at.x as i64, at.y as i64);
        let uid = SPRAY_SEQ.fetch_add(1, Ordering::Relaxed);
        let kind = json!({"_": "AssetTypeModule", "typeValue": SPRAY_ASSET});
        let msgs = self.with_ctx(now, |me, c, p| {
            if !me.ready(p, &json!(SPRAY_GROUP), now) || !shot::use_ammo(p, c.settings, loot, 1) {
                return Vec::new();
            }
            let mut msgs = me.ammo_msgs(p, loot, now);
            msgs.extend(me.cooldown(c, p, loot));
            msgs.push((
                "AssetCreateCommand".to_string(),
                json!({"designId": design, "clanId": 0, "showBubble": false, "userName": "", "assetId": uid,
                       "expansionStage": 0, "modifier": [], "type": kind, "detectedByWarnRadar": false, "invisible": false,
                       "posX": x + SPRAY_OFFSET.0, "posY": y + SPRAY_OFFSET.1,
                       "clanRelation": {"_": "ClanRelationModule", "type": 0}, "clanTag": "", "factionId": 0,
                       "visibleOnWarnRadar": false}),
            ));
            msgs
        });
        if msgs.is_empty() {
            return;
        }
        self.reply(msgs);
        let gone = (
            "AssetRemoveCommand".to_string(),
            json!({"assetType": kind, "uid": uid}),
        );
        let gone = Later::Say(vec![gone]);
        self.fire.later.push((now + SPRAY_SEC, gone));
        game.log(&format!("   sprey: {loot} ({x}, {y})"));
    }

    /// An infection mine: a Serum CPU with a dose left cures it at once (`serum_cure`).
    pub(crate) fn infected(&mut self, sec: f64, source: &str) {
        let game = self.game.clone();
        let now = lo_core::pytime::now();
        let cure = {
            let mut p = game.lock();
            let fitted = extras::props(&game.items, &mut p, "serum", None);
            let dose = fitted
                .into_iter()
                .map(|(l, _)| l)
                .find(|l| extras::uses(&game.items, &mut p, l) > 0);
            dose.filter(|_| now >= self.gear.serum_next).map(|loot| {
                let left = extras::use_extra(&game.items, &mut p, &loot, 1);
                (loot, left)
            })
        };
        if let Some((loot, left)) = cure {
            let sec = &game.items.extras()[loot.as_str()]["cooldown_sec"];
            self.gear.serum_next = now + sec.as_f64().unwrap_or(0.0);
            game.log(&format!(
                "   Serum CPU cured the infection ({loot}, {left} left)"
            ));
            return;
        }
        self.infect(sec, source);
    }

    fn infect(&self, sec: f64, source: &str) {
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(lo_world::MapCmd::Effect {
                player: Some(link.player),
                alien: None,
                kind: "infection".into(),
                sec,
                value: json!(1.0),
                source: Some(source.into()),
            });
        }
    }

    /// Another map: only an infection goes along, with the time it has left.
    pub(crate) fn carry_infection(&mut self) {
        let now = lo_core::pytime::now();
        let old = std::mem::take(&mut self.hero_effects).now;
        self.pair = Default::default();
        self.game.lock().world_mods = Default::default();
        if let Some(e) = old.get("infection", now).first() {
            self.infect(end(e) - now, e["source"].as_str().unwrap_or(""));
        }
    }

    /// `all_mods`: the status effects and the pairing within the group.
    fn world_mods(&self, effects: &Effects, now: f64) -> serde_json::Map<String, Value> {
        // Sibelon's damage capsules: the map lowers the shots itself
        let mut felt = effects.clone();
        felt.remove(Some("weakness"), None);
        let mut mods = felt.mods(now);
        for (k, add) in &self.pair {
            let old = mods.get(*k).and_then(Value::as_f64).unwrap_or(0.0);
            mods.insert((*k).to_string(), json!(old + add));
        }
        mods
    }

    /// Once a second: a group member's design on the map gives this ship its bonus, or no longer does.
    pub(crate) fn pair_tick(&mut self, now: f64) {
        let pair = self.pair_mods();
        if pair == self.pair {
            return;
        }
        self.pair = pair;
        let mods = self.world_mods(&self.hero_effects.now, now);
        let game = self.game.clone();
        let msgs = {
            let mut p = game.lock();
            p.world_mods = mods;
            self.ship_stats(&mut p, now)
        };
        self.reply(msgs);
        self.push_defense(now);
    }

    /// `effect_stats_msgs` and `mine_effect_msgs`: the map says which effects the ship carries now.
    pub(crate) fn effects_changed(&mut self, effects: Effects) {
        let now = lo_core::pytime::now();
        let game = self.game.clone();
        let mods = self.world_mods(&effects, now);
        let (mut msgs, speed) = {
            let mut p = game.lock();
            p.world_mods = mods;
            let msgs = self.ship_stats(&mut p, now);
            (msgs, p.d["ship"]["speed"].as_f64())
        };
        let last = |rows: Vec<&Value>| rows.into_iter().map(end).fold(0.0, f64::max);
        let ill = last(effects.get("infection", now));
        let mined = |e: &&Value| {
            let from = e["source"].as_str().unwrap_or("");
            game.items.s()["mines"].get(from).is_some() || from.starts_with("slow_")
        };
        let mut slow = effects.get("slow", now);
        slow.extend(effects.get("speed_limit", now));
        let slow = last(slow.into_iter().filter(mined).collect());
        let uid = self.uid();
        let infection = |on: bool| {
            let left = (ill - now).ceil().max(0.0) as i64;
            let left = if on { left.to_string() } else { String::new() };
            (
                "VisualModifierCommand".to_string(),
                json!({"userId": uid, "modifier": 57, "attribute": 0, "additionalAttribute": left, "count": 0, "activated": on}),
            )
        };
        let slowed = |on: bool| {
            let what = if on { "start" } else { "end" };
            self.legacy(&format!("0|n|fx|{what}|SABOTEUR_DEBUFF|{uid}"))
        };
        let shown = &self.hero_effects;
        if shown.infection != 0.0 && shown.infection != ill {
            msgs.push(infection(false));
        }
        if ill != 0.0 && shown.infection != ill {
            msgs.push(infection(true));
        }
        if shown.slowed != 0.0 && shown.slowed != slow {
            msgs.push(slowed(false));
        }
        if slow != 0.0 && shown.slowed != slow {
            msgs.push(slowed(true));
        }
        self.hero_effects = HeroEffects {
            now: effects,
            infection: ill,
            slowed: slow,
        };
        self.reply(msgs);
        if let (Some(link), Some(speed)) = (&self.map, speed) {
            let player = link.player;
            let _ = link
                .handle
                .try_send(lo_world::MapCmd::Speed { player, speed });
        }
    }
}
