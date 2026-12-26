//! Mimesis Mutiny in a session (`mimesis.py`, `mimesis_chest.py`): its portal, its map, the second-by-second state and the effects of the
//! Mimesis boxes. The rules are `lo_game::mimesis`; the escort itself runs as a mode's visit (`modes`).

use crate::Session;
use crate::groups::Heal;
use lo_game::bundles::Msg;
use lo_game::mimesis::{self, Clock, Escort, Pilot};
use lo_game::mode_run::Act;
use lo_game::{ship_ability as sa, shot, technology};
use lo_save::Profile;
use lo_world::MapCmd;
use serde_json::{Value, json};
use std::sync::atomic::Ordering::SeqCst;

const UCB: &str = "ammunition_laser_ucb-100";
const CHEST: &str = "mimesis_chest";

/// What the session keeps of Mimesis Mutiny.
#[derive(Default)]
pub(crate) struct Mutiny {
    clock: Clock,
    /// On the escort's map, with a run.
    inside: bool,
    /// Abilities a chest gave -> their end.
    skills: Vec<(String, f64)>,
    /// A chest's Frost Field: its item, its end, its next second.
    frost: Option<(String, f64, f64)>,
}

impl Session {
    /// The map is an escort's this time, not the labyrinth's zone of the same number.
    pub(crate) fn escort_due(&self, map_id: i64, now: f64) -> bool {
        let m = &self.game.mimesis;
        m.on_map(map_id) && m.active(&self.game.cal, now) && self.mutiny.clock.booked()
    }

    fn mimesis_info(&self, p: &mut Profile, now: f64) -> Msg {
        let g = &self.game;
        g.mimesis
            .info_cmd(p, &g.rankings, &g.settings, self.mutiny.inside, now)
    }

    /// The window's content while the event runs (`login_msgs`, `window`).
    pub(crate) fn mimesis_window(&self, now: f64) -> Vec<Msg> {
        let active = self.game.mimesis.active(&self.game.cal, now);
        let info = || self.mimesis_info(&mut self.game.lock(), now);
        active.then(info).into_iter().collect()
    }

    /// `portal_window`: a key opens the way to the freighter.
    pub(crate) async fn escort_portal(&mut self, now: f64) {
        let game = self.game.clone();
        let always = game.settings.switch("session_always_open");
        let (acts, to) = {
            let mut p = game.lock();
            let clock = &mut self.mutiny.clock;
            game.mimesis
                .enter(&mut p, &game.cal, &game.links, always, clock, now)
        };
        self.mode_acts(acts, now).await;
        if let Some((map, at)) = to {
            self.mode_jump(map, Some(at), now).await;
        }
    }

    /// `world_boss.scale`: the pilot's strength against this alien.
    pub(crate) fn power(&mut self, name: &str, data: &Value, now: f64) -> f64 {
        let hits: Vec<i64> = self.with_ctx(now, |s, c, p| {
            let to = shot::Target {
                name,
                data: Some(data),
                friend: false,

                structure: false,
            };
            (0..6)
                .map(|_| shot::laser_damage(c, p, &mut s.fire.gun, &mut s.rng, UCB, &to).normal)
                .collect()
        });
        self.game.mimesis.power(&hits)
    }

    /// `attach`: the escort begins, or the pilot who has none goes home. -> the first messages, the run.
    pub(crate) fn escort_enter(&mut self, map_id: i64, now: f64) -> (Vec<Act>, Option<Escort>) {
        (self.mutiny.skills, self.mutiny.frost) = (Vec::new(), None);
        let game = self.game.clone();
        let m = &game.mimesis;
        if self.escort_due(map_id, now) {
            let power = self.power("", &json!({}), now);
            let kinds = game.world_data.cfg["types"].as_object();
            let empty = serde_json::Map::new();
            let run = m.arrive(
                &mut game.lock(),
                &mut self.rng,
                kinds.unwrap_or(&empty),
                (&game.cal, &game.links, &game.rankings, &game.settings),
                map_id,
                &mut self.mutiny.clock,
                power,
                now,
            );
            if let Some((acts, run)) = run {
                self.mutiny.inside = true;
                return (acts, Some(run));
            }
        }
        let mut acts = Vec::new();
        if m.on_map(map_id) {
            if !game.labyrinth.open(&game.cal, now) {
                // outside its event this map is no labyrinth
                self.visit = None;
            }
            if self.visit.is_none() {
                let faction = game.lock().d["pilot"]["factionId"].as_i64();
                let home = lo_game::extra_portals::home_map(faction);
                acts.push(Act::Home(home, 3.0));
            }
        }
        if std::mem::take(&mut self.mutiny.inside) {
            acts.push(Act::Send(vec![self.mimesis_info(&mut game.lock(), now)]));
        }
        (acts, None)
    }

    /// Once a second: the event's state, the daily key, the chest's effects.
    pub(crate) async fn escort_tick(&mut self, now: f64) {
        let Some(at) = self.map_pos().await else {
            return;
        };
        let game = self.game.clone();
        let running = self.mode_visit.as_ref().is_some_and(|v| v.escort());
        let acts = {
            let mut p = game.lock();
            let pilot = Pilot {
                at: (at.x, at.y),
                dead: p.d["ship"]["hitPoints"].as_f64().unwrap_or(1.0) <= 0.0,
                radiation: self.radiation_since.is_some(),
            };
            game.mimesis.tick(
                &mut p,
                &game.cal,
                &game.rankings,
                &game.settings,
                &mut self.mutiny.clock,
                &pilot,
                (running, self.mutiny.inside),
                now,
            )
        };
        self.mode_acts(acts, now).await;
        self.chest_tick(now).await;
    }

    /// `on_kill` of the mode's own rules, where the alien fell. The save is locked by the caller: what needs it comes at the next step.
    pub(crate) fn mode_kill(
        &mut self,
        p: &mut Profile,
        alien: &Value,
        at: (f64, f64),
        now: f64,
    ) -> Vec<Msg> {
        let game = self.game.clone();
        let (Some(v), Some(tip)) = (&mut self.mode_visit, alien["tip"].as_str()) else {
            return Vec::new();
        };
        let mut msgs = Vec::new();
        let acts = v
            .rules()
            .kill(tip, at, p, &mut self.rng, &game.settings, now);
        for act in acts {
            match act {
                Act::Send(m) => msgs.extend(m),
                Act::Log(line) => game.log(&line),
                Act::Resource(loot, n) => msgs.extend(self.resource_now(p, &loot, n)),
                act => self.mode_todo.push(act),
            }
        }
        msgs
    }

    /// A resource's count after `n` more.
    pub(crate) fn resource_now(&mut self, p: &mut Profile, loot: &str, n: i64) -> Vec<Msg> {
        let game = self.game.clone();
        let (total, rng) = (p.resource(loot) as i64, &mut self.rng);
        let (items, modules) = (&game.items, &game.ship_modules);
        game.shop
            .resource_msgs(items, modules, p, rng, loot, total, n)
    }

    // ------------------------------------------------------------ the boxes
    /// `mimesis_chest.roll`: what a Mimesis box does on top of its reward.
    pub(crate) async fn mimesis_chest(&mut self, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let Some(e) = mimesis::chest(&game.mimesis, &mut self.rng) else {
            return Vec::new();
        };
        let name = e["name"].as_str().unwrap_or("");
        game.log(&format!("   Mimesis Chest effect: {name}"));
        let of = |k: &str| e[k].as_f64().unwrap_or(0.0);
        match e["type"].as_str().unwrap_or("") {
            "hp" => self.chest_heal(of("hp"), 0.0),
            "shield" => self.chest_heal(0.0, of("shield")),
            "hp_field" => {
                if self.game.group.load(SeqCst) != 0 {
                    let near = self.around().await;
                    let mates = self.mates_within(&near, of("radius"));
                    self.heal_mates(&near, &mates, Heal::Hull(of("hp")));
                }
                self.chest_heal(of("hp"), 0.0)
            }
            "speed" => {
                let value = json!({"mods": {"speed": e["speed"]}});
                self.chest_effect("flux", of("duration_sec"), value);
                Vec::new()
            }
            "skill" => {
                let item = e["skill"].as_str().unwrap_or("");
                if sa::is_active(&game.items, &mut game.lock(), item, now) {
                    return Vec::new();
                }
                let sec = of("duration_sec");
                self.chest_effect(item, sec, sa::row_of(&game.items, item)["effect"].clone());
                self.mutiny.skills.retain(|(i, _)| i != item);
                self.mutiny.skills.push((item.into(), now + sec + 0.1));
                self.ability_line(item, false)
            }
            "tech" => {
                let item = e["tech"].as_str().unwrap_or("");
                if technology::is_active(&mut game.lock(), item, now) {
                    return Vec::new();
                }
                let sec = &game.items.e["technology"]["items"][item]["duration_sec"];
                let end = now + sec.as_f64().unwrap_or(0.0);
                if let Some(f) = &mut self.mutiny.frost {
                    f.1 = end;
                    return Vec::new();
                }
                self.mutiny.frost = Some((item.into(), end, now + 1.0));
                self.tech_look(item, true)
            }
            _ => Vec::new(),
        }
    }

    fn chest_heal(&mut self, hp: f64, shield: f64) -> Vec<Msg> {
        let dead = self.game.lock().d["ship"]["hitPoints"].as_f64() <= Some(0.0);
        if dead {
            return Vec::new();
        }
        self.heal(hp, shield)
    }

    fn chest_effect(&self, name: &str, sec: f64, value: Value) {
        if let Some(link) = &self.map {
            self.tell(MapCmd::Effect {
                player: Some(link.player),
                alien: None,
                kind: "skill".into(),
                sec,
                value,
                source: Some(format!("{CHEST}:{name}")),
            });
        }
    }

    async fn chest_tick(&mut self, now: f64) {
        let skills = std::mem::take(&mut self.mutiny.skills);
        let (over, on): (Vec<_>, Vec<_>) = skills.into_iter().partition(|(_, end)| now >= *end);
        self.mutiny.skills = on;
        for (item, _) in over {
            let line = self.ability_line(&item, true);
            self.reply(line);
        }
        let Some((item, end, next)) = self.mutiny.frost.clone() else {
            return;
        };
        let dead = self.game.lock().d["ship"]["hitPoints"].as_f64() <= Some(0.0);
        if dead || now >= end {
            self.mutiny.frost = None;
            let look = self.tech_look(&item, false);
            self.reply(look);
        } else if now >= next {
            self.mutiny.frost = Some((item.clone(), end, next + 1.0));
            self.tech_second(&item, now).await;
        }
    }
}
