//! The calendar's events on the maps, for one session (`event_maps.MapEvents`): it tells the map which sections are open, writes the
//! indicator and the announcements, and gives the drops of the aliens its pilot destroyed. The map runs the rest.

use crate::pickup::Events;
use crate::{Hub, Session};
use lo_game::bundles::Msg;
use lo_game::event_maps::{self as rules, Open};
use lo_game::shop::Shop;
use lo_save::Profile;
use lo_world::events::{Counts, News, Plan, Rover, base, by_tip};
use lo_world::{MapCmd, Part, Pos};
use serde_json::{Value, json};
use std::sync::PoisonError;

/// Places drawn besides those of the events' aliens and boxes, for the groups and the motherships: only the session knows the walls.
const SPARE_SPOTS: i64 = 30;
/// How long the camera stays on the bosses.
const CAMERA_SEC: f64 = 3.0;

/// The events of the map the ship is on.
#[derive(Default)]
pub(crate) struct Here {
    next: f64,
    class: String,
    open: Vec<Open>,
    plan: Option<Plan>,
    counts: Counts,
    /// The indicator must go out with the map's next answer.
    due: bool,
}

impl Hub {
    /// When a mothership's route began: it starts with the first look at it.
    fn rover_start(&self, key: &str, now: f64) -> f64 {
        let mut all = self.rovers.lock().unwrap_or_else(PoisonError::into_inner);
        *all.entry(key.to_string()).or_insert(now)
    }
}

impl Session {
    fn open_here(&self) -> impl Iterator<Item = &Open> {
        let h = &self.events_here;
        h.open.iter().filter(|o| o.on(&h.class))
    }

    /// Once a second: what is open here now, for the map.
    pub(crate) fn map_events_tick(&mut self, now: f64) {
        if self.map_pending || self.map.is_none() || now < self.events_here.next {
            return;
        }
        let game = self.game.clone();
        let map_id = game.lock().d["position"]["mapId"].as_i64().unwrap_or(0);
        let h = &mut self.events_here;
        h.next = now + 1.0;
        h.class = game.links.map_class(map_id);
        h.open = rules::open(&game.cal, now);
        let class = h.class.clone();
        let sections: Vec<(String, Value)> = self
            .open_here()
            .map(|o| {
                (
                    o.event.clone(),
                    rules::plan(&o.section, &class, &game.settings),
                )
            })
            .collect();
        let name = game.links.name(map_id);
        let gates = self.gate_ctx.as_ref().map_or(&[][..], |g| &g.gates);
        let gate = |to: &str| rules::gate_to(&game.links, gates, to).map(|(x, y)| Pos::new(x, y));
        let rovers = rules::rovers(&game.cal, now)
            .into_iter()
            .map(|(key, g)| {
                let leg = rules::leg(&g, self.hub.rover_start(&key, now), now);
                let here = leg.at == name;
                Rover {
                    tip: g["type"].as_str().unwrap_or("").to_string(),
                    here,
                    from: gate(&leg.before).filter(|_| here),
                    to: gate(&leg.after).filter(|_| here),
                    until: if here { leg.until } else { 0.0 },
                    at: leg.at,
                    key,
                }
            })
            .collect();
        let plan = Plan { sections, rovers };
        let old = self.events_here.plan.as_ref();
        if old == Some(&plan) {
            return;
        }
        let new = old.is_none_or(|o| o.sections != plan.sections);
        let wanted = !plan.sections.is_empty() || plan.rovers.iter().any(|r| r.here);
        let spots = if wanted {
            let rows = |s: &Value, k: &str| s[k].as_array().cloned().unwrap_or_default();
            let need = plan.sections.iter().map(|(_, s)| {
                let aliens = rows(s, "spawns")
                    .iter()
                    .filter_map(|r| r[1].as_i64())
                    .sum::<i64>();
                let boxes = rows(s, "boxes")
                    .iter()
                    .filter_map(|b| b["count"].as_i64())
                    .sum::<i64>();
                aliens + boxes
            });
            let n = need.sum::<i64>() + SPARE_SPOTS;
            (0..n).map(|_| self.free_spot(700.0)).collect()
        } else {
            Vec::new()
        };
        let k = game.settings.multiplier("npc_respawn", None);
        let (a, b) = game.combat.respawn_sec;
        self.events_here.due |= new;
        self.events_here.plan = Some(plan.clone());
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(MapCmd::Events {
                player: link.player,
                plan: Box::new(plan),
                spots,
                respawn: (a * k, b * k),
            });
        }
    }

    /// The map's counters, and what happened there.
    pub(crate) fn map_event(&mut self, counts: Counts, news: News, now: f64) {
        let game = self.game.clone();
        let h = &mut self.events_here;
        let mut msgs = Vec::new();
        let info = h.due || h.counts != counts;
        h.due = false;
        h.counts = counts;
        let stm = |key: &str| {
            let (n, m) = game.items.legacy(&format!("0|A|STM|{key}"));
            (n.to_string(), m)
        };
        match news {
            News::Counted => {}
            News::Boss(event, at) => {
                msgs.extend(rules::boss_text(&h.open, &event, false).map(stm));
                self.camera(at);
            }
            News::BossFled(event) => msgs.extend(rules::boss_text(&h.open, &event, true).map(stm)),
            News::Rover(name) => {
                let map = game.lock().d["position"]["mapId"].as_i64().unwrap_or(0);
                let wild = [("NPC_NAME", name.as_str()), ("MAP", &game.links.name(map))];
                msgs.push(Shop::screen_key("msg_npc_spawned_map", true, &wild));
            }
            News::RoverLeft(name, to) => {
                let to = if to.is_empty() { "?" } else { &to };
                msgs.push(Shop::screen(&format!("{name} jumped to {to}.")));
            }
        }
        if info {
            let h = &self.events_here;
            msgs.extend(rules::info_msgs(
                &game.cal,
                &game.settings,
                &h.open,
                &h.class,
                &h.counts,
                now,
            ));
        }
        self.reply(msgs);
    }

    /// `cinematic`: the camera shows a place, then comes back to the ship.
    fn camera(&self, at: Pos) {
        let dead = self.game.lock().d["ship"]["hitPoints"]
            .as_f64()
            .unwrap_or(1.0)
            <= 0.0;
        if !self.game.settings.switch("cinematic") || dead || self.jump.is_some() {
            return;
        }
        let (game, tx) = (self.game.clone(), self.tx.clone());
        let look = json!({"x": at.x as i64, "y": at.y as i64, "duration": 1.0});
        self.reply(vec![("CameraLockToCoordinatesCommand".to_string(), look)]);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs_f64(CAMERA_SEC)).await;
            let back = ("CameraLockToHeroCommand".to_string(), json!({}));
            let _ = tx.send(game.encode_msgs(vec![back]));
        });
    }

    /// The look of an alien's cargo box during an event (`cargo_kind`).
    pub(crate) fn cargo_look(&self) -> Option<String> {
        let mut looks = self
            .open_here()
            .filter_map(|o| o.section["cargo_kind"].as_str());
        looks.next().map(str::to_string)
    }

    /// `on_kill`, the pilot's part: the alien's own box, the events' boxes and drops, a mothership's end.
    pub(crate) fn event_drops(
        &mut self,
        p: &mut Profile,
        data: &Value,
        (at, part): (Pos, Part),
        boosts: &[(String, f64)],
        events: &mut Events,
        now: f64,
    ) -> Vec<Msg> {
        let game = self.game.clone();
        let tip = data["tip"].as_str().unwrap_or("");
        let whole = part.whole();
        let chance = |v: &Value| {
            game.settings.chance(
                "drop",
                v["probability"].as_f64().unwrap_or(1.0),
                Some("event"),
            )
        };
        let own = &data["box"];
        if own.is_object() && self.rng.random() < chance(own) {
            self.event_box(own, at, whole);
        }
        let sections: Vec<Value> = self.open_here().map(|o| o.section.clone()).collect();
        let odds = sections
            .iter()
            .filter_map(|s| s["trick"][base(tip)].as_f64());
        let odds = odds.fold(0.0, f64::max);
        let trick = part.own && tip.starts_with("event_") && self.rng.random() < odds;
        if trick {
            self.trick(at);
        }
        let mut msgs = Vec::new();
        for s in &sections {
            let row = by_tip(&s["box_drop"], tip);
            if row.is_object() && !trick && self.rng.random() < chance(row) {
                for j in 0..row["count"].as_i64().unwrap_or(1) {
                    let pos = Pos::new(at.x + 60.0 * (j % 5) as f64, at.y + 60.0 * (j / 5) as f64);
                    self.event_box(row, pos, whole);
                }
            }
            let drops = by_tip(&s["drop"], tip);
            if tip.starts_with("event_") && drops.is_object() {
                msgs.extend(self.extra_drops(p, drops, boosts, events, now));
            }
        }
        for (key, g) in rules::rovers(&game.cal, now) {
            if part.own && g["type"] == tip {
                let wait = g["cooldown_sec"].as_f64().unwrap_or(1800.0);
                let mut all = self
                    .hub
                    .rovers
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                all.insert(key, now + wait);
                let name = data["name"].as_str().unwrap_or("");
                msgs.push(Shop::screen_key(
                    "msg_summoning_boss_killed",
                    true,
                    &[("NPC_NAME", name)],
                ));
                game.log(&format!("   roamer {name} destroyed"));
            }
        }
        msgs
    }

    /// Curcubitor's Trick: a mine instead of the chest, a moment later.
    fn trick(&self, at: Pos) {
        let Some(link) = self.map.clone() else {
            return;
        };
        let s = &self.game.items.e["combat_items"];
        let order = Box::new(lo_world::mines::MineOrder {
            player: lo_core::PlayerId(0),
            hash: String::new(),
            loot: rules::TRICK_MINE.to_string(),
            cfg: s["mines"][rules::TRICK_MINE].clone(),
            rule: s["mine"].clone(),
            damage: 1.0,
            radius: s["mine"]["explosion"].as_f64().unwrap_or(0.0),
            own: false,
            looks: (false, false),
        });
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs_f64(rules::TRICK_DELAY)).await;
            let mine = MapCmd::AlienMine {
                order,
                at,
                limit: usize::MAX,
            };
            let _ = link.handle.try_send(mine);
        });
    }

    /// A box whose contents are drawn when it is opened; `whole`: not a shared kill, everyone sees it.
    pub(crate) fn event_box(&self, spec: &Value, at: Pos, whole: bool) {
        let Some(link) = &self.map else {
            return;
        };
        let item = lo_world::Placed::Box {
            tip: spec["type"].as_str().unwrap_or("").to_string(),
            life: spec["lifetime_sec"].as_f64().unwrap_or(300.0),
            load: json!({"event": spec}),
            tag: None,
            only: (!whole).then_some(link.player),
        };
        let pos = Pos::new(at.x.trunc(), at.y.trunc());
        let _ = link.handle.try_send(MapCmd::Place {
            delay: 0.0,
            pos,
            item,
        });
    }

    /// What such a box gives; a hunt box comes back elsewhere while its event runs.
    pub(crate) fn open_event_box(
        &mut self,
        spec: &Value,
        tip: &str,
        now: f64,
    ) -> (Vec<Msg>, Events) {
        if spec["experiment"].is_object() {
            return (self.experiment_box(&spec["experiment"], now), Events::new());
        }
        let game = self.game.clone();
        let (mut msgs, mut events) = (Vec::new(), Events::new());
        {
            let mut p = game.lock();
            let mods = Value::Object(game.mods(&mut p, &mut self.rng, now));
            let got = lo_game::loot::roll(spec, &mods, &mut self.rng);
            for (loot, n) in &got {
                msgs.extend(self.grant_loot(&mut p, loot, *n, "box", now));
                if loot.starts_with("resource_collectable_") {
                    events.push(crate::pickup::event(
                        "loot",
                        json!({"loot": loot, "amount": n}),
                    ));
                }
            }
            let shown: Vec<String> = got.iter().map(|(l, n)| format!("{l} x{n}")).collect();
            game.log(&format!("   event box {tip}: {}", shown.join(", ")));
        }
        let every = &spec["renew_sec"];
        if let (Some(a), Some(b)) = (every[0].as_f64(), every[1].as_f64()) {
            let delay = self.rng.uniform(a, b) * game.settings.multiplier("box_respawn", None);
            let pos = self.free_spot(700.0);
            let item = lo_world::Placed::Box {
                tip: tip.to_string(),
                life: 0.0,
                load: json!({"event": spec}),
                tag: None,
                only: None,
            };
            if let Some(link) = &self.map {
                let _ = link.handle.try_send(MapCmd::Place { delay, pos, item });
            }
        }
        (msgs, events)
    }
}
