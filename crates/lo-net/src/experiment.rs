//! An encounter of Plutus' Experiments: the tower near the pilot, the shots it counts, the alien it calls, the box (`PlutusExperiment`).

use crate::{Session, tough};
use lo_core::EntityId;
use lo_game::bundles::Msg;
use lo_game::experiment::{BEACON, Experiment, type_name};
use lo_game::shop::Shop;
use lo_world::{AlienKind, Living, MapCmd, MapHandle, Pos};
use serde_json::{Value, json};
use std::f64::consts::PI;

/// How long a box stays.
const BOX_SEC: f64 = 900.0;

pub(crate) struct Encounter {
    risk: String,
    tower: EntityId,
    since: f64,
    first: Option<f64>,
    hint: bool,
    warned: bool,
    alien: Option<EntityId>,
    map: MapHandle,
}

/// The tower and the alien leave with the encounter: its end, another map, the pilot gone.
impl Drop for Encounter {
    fn drop(&mut self) {
        for id in [Some(self.tower), self.alien].into_iter().flatten() {
            let _ = self.map.try_send(MapCmd::RemoveAlien { id });
        }
    }
}

fn told(key: &str) -> Msg {
    Shop::screen_key(&format!("msg_npc_spawning_beacon_{key}"), false, &[])
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

impl Session {
    /// The risk of the map the pilot is on.
    fn risk_here(&self) -> Option<&str> {
        let map_id = self.here();
        let fac = self.game.lock().d["pilot"]["factionId"].as_i64();
        self.game.experiment.risk_of(&self.game.links, map_id, fac)
    }

    /// `attach`: how long until the next tower.
    pub(crate) fn experiment_attach(&self, now: f64) -> Option<Msg> {
        let game = &self.game;
        let p = &*game.lock();
        let x = &game.experiment;
        if !x.exists() || !x.active(&game.cal, now) {
            return None;
        }
        let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
        let risk = x.risk_of(&game.links, map_id, p.d["pilot"]["factionId"].as_i64())?;
        let left = x.cooldown_left(p, &game.settings, risk, now);
        (left > 0.0).then(|| Experiment::cooldown_msg(left))
    }

    /// Once a second.
    pub(crate) async fn experiment_tick(&mut self, now: f64) {
        if self.map_pending || self.map.is_none() || !self.game.experiment.exists() {
            return;
        }
        let game = self.game.clone();
        if !game.experiment.active(&game.cal, now) {
            self.encounter = None;
            return;
        }
        let dead = game.lock().d["ship"]["hitPoints"].as_f64().unwrap_or(1.0) <= 0.0;
        let Some(risk) = self.risk_here().filter(|_| !dead).map(str::to_string) else {
            return;
        };
        if self.encounter.is_some() {
            self.experiment_step(now).await;
            return;
        }
        let left = game
            .experiment
            .cooldown_left(&game.lock(), &game.settings, &risk, now);
        if left <= 0.0 {
            self.beacon(risk, now).await;
        }
    }

    fn take_away(&self, id: EntityId) {
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(MapCmd::RemoveAlien { id });
        }
    }

    fn experiment_kind(&self, tip: &str) -> Option<AlienKind> {
        let mut kind = self.game.all_alien_kinds().remove(tip)?;
        kind.respawn = 0.0;
        Some(kind)
    }

    /// `spawn_beacon`.
    async fn beacon(&mut self, risk: String, now: f64) {
        let Some(ship) = self.map_pos().await else {
            return;
        };
        let game = self.game.clone();
        let (w, h) = game.links.map_size(self.here());
        let a = self.rng.uniform(0.0, 2.0 * PI);
        let d = self.rng.uniform(500.0, 900.0);
        let x = (ship.x + a.cos() * d).max(500.0).min(w as f64 - 500.0);
        let y = (ship.y + a.sin() * d).max(500.0).min(h as f64 - 500.0);
        let Some(kind) = self.experiment_kind(BEACON).map(Box::new) else {
            return;
        };
        let pos = Pos::new(x, y);
        let made = self.map_ask(|reply| MapCmd::Summon { kind, pos, reply });
        let (made, link) = (made.await, self.map.as_ref());
        let (Some(tower), Some(map)) = (made, link.map(|l| l.handle.clone())) else {
            return;
        };
        game.experiment.started(&mut game.lock(), &risk, now);
        let name = game.experiment.risk(&risk)["name"].as_str().unwrap_or("");
        game.log(&format!(
            "   Plutus’ Experiments: {name} beacon tower spawned ({}, {})",
            x as i64, y as i64
        ));
        self.reply(vec![if risk == "high" {
            told("high_risk_spawn")
        } else {
            Shop::screen(&format!("A {name} beacon has spawned."))
        }]);
        self.encounter = Some(Encounter {
            risk,
            tower,
            since: now,
            first: None,
            hint: false,
            warned: false,
            alien: None,
            map,
        });
    }

    /// `step`: the tower waits for a first shot, then 45 s; the encounter ends with the alien.
    async fn experiment_step(&mut self, now: f64) {
        let Some(living) = self.map_ask(|reply| MapCmd::Living { reply }).await else {
            return;
        };
        let game = self.game.clone();
        let sec = |k: &str| game.experiment.d[k].as_f64().unwrap_or(0.0);
        let Some(e) = &mut self.encounter else {
            return;
        };
        let waited = e.alien.unwrap_or(e.tower);
        let Some(npc) = living.iter().find(|a| a.id == waited) else {
            self.encounter = None;
            return;
        };
        if e.alien.is_some() {
            return;
        }
        let Some(first) = e.first else {
            if npc.taken > 0 {
                e.first = Some(now);
                self.reply(vec![told("first_shot")]);
            } else if now >= e.since + sec("fire_sec") {
                self.encounter = None;
                self.reply(vec![told("escaped")]);
            }
            return;
        };
        let t = now - first;
        let mut msgs = Vec::new();
        if !e.hint && t >= sec("hint_sec") {
            e.hint = true;
            msgs.push(told("10_sec"));
        }
        if !e.warned && t >= sec("wave_sec") - 10.0 {
            e.warned = true;
            msgs.push(told("35_sec"));
        }
        self.reply(msgs);
        if t >= sec("wave_sec") {
            self.release(npc, now).await;
        }
    }

    /// `release`: the tower leaves, the alien it chose takes its place.
    async fn release(&mut self, tower: &Living, now: f64) {
        let Some(risk) = self.encounter.as_ref().map(|e| e.risk.clone()) else {
            return;
        };
        let game = self.game.clone();
        let i = game.experiment.stage(&risk, tower.taken);
        self.take_away(tower.id);
        let Some(mut kind) = self.experiment_kind(&type_name(&risk, i)) else {
            self.encounter = None;
            return;
        };
        kind.hunt = true;
        tough(&mut kind, &game.settings, "wave");
        let (pos, kind) = (tower.at, Box::new(kind));
        let alien = self
            .map_ask(|reply| MapCmd::WaveAlien {
                kind,
                pos,
                hold: now,
                ambush: None,
                reply,
            })
            .await;
        if let Some(e) = &mut self.encounter {
            e.alien = alien;
        }
        let name = &game.experiment.risk(&risk)["alien_spawns"][i]["name"];
        game.log(&format!(
            "   Plutus’ Experiments: tower took {} damage -> {}",
            tower.taken,
            name.as_str().unwrap_or("")
        ));
    }

    /// `on_kill`: the box of the damage dealt to the alien.
    pub(crate) fn experiment_kill(&mut self, data: &Value, at: Pos) {
        let game = self.game.clone();
        let tip = data["tip"].as_str().unwrap_or("");
        let Some(risk) = game.experiment.called_by(tip) else {
            return;
        };
        let of = |k: &str| data[k].as_i64().unwrap_or(0);
        let dealt = of("taken");
        let Some(t) = game
            .experiment
            .tier(risk, dealt.min(of("hp") + of("shield")))
        else {
            return;
        };
        self.event_box(
            &json!({"type": t["type"], "lifetime_sec": BOX_SEC, "experiment": t}),
            at,
            true,
        );
        game.log(&format!(
            "   Plutus’ Experiments: {} dropped ({dealt} damage)",
            t["type"].as_str().unwrap_or("")
        ));
    }

    /// `collect`: the sure items, the lucky ones, the progress points and what they reach.
    pub(crate) fn experiment_box(&mut self, t: &Value, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let mut p = game.lock();
        let mut give = |me: &mut Session, row: &Value| {
            let (loot, n) = (row[0].as_str().unwrap_or(""), row[1].as_i64().unwrap_or(0));
            me.grant_loot(&mut p, loot, n, "box", now)
        };
        let mut msgs = Vec::new();
        for row in list(&t["guaranteed"]) {
            msgs.extend(give(self, row));
        }
        for row in list(&t["chance"]) {
            let chance = row[2].as_f64().unwrap_or(0.0);
            if self.rng.random() < game.settings.chance("drop", chance, Some("event")) {
                msgs.extend(give(self, row));
            }
        }
        let n = t["pp"].as_i64().unwrap_or(0);
        let (total, due) = game.experiment.add_points(&mut p, n);
        msgs.push(Shop::screen(&format!("Progression points: +{n} ({total})")));
        for r in due {
            for row in list(&r["reward"]) {
                let (loot, n) = (row[0].as_str().unwrap_or(""), row[1].as_i64().unwrap_or(0));
                msgs.extend(self.grant_loot(&mut p, loot, n, "box", now));
            }
            let points = r["points"].as_i64().unwrap_or(0);
            msgs.push(Shop::screen_big(&format!(
                "Progression reward ({points} points) received."
            )));
            game.log(&format!("   Plutus’ Experiments: {points} point reward"));
        }
        msgs
    }
}
