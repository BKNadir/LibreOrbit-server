//! Kristallon Apotheosis in a session (`apotheosis.py`): the week and the windows, the aliens to destroy on the X-2..X-8 maps, the portal, the
//! boss' map. The rules are `lo_game::apotheosis`; the fight runs as a mode's visit (`modes`).

use crate::Session;
use lo_core::EntityId;
use lo_game::apotheosis::{Apotheosis, BOSS};
use lo_game::apotheosis_run::Fight;
use lo_game::bundles::Msg;
use lo_game::mode_run::Act;
use lo_save::Profile;
use lo_world::MapCmd;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The mark on an alien of the collection: its number, its points.
const MARK: &str = "apotheosis";

/// The aliens to destroy on the map the pilot is on.
#[derive(Default)]
pub(crate) struct Harvest {
    ids: BTreeMap<i64, EntityId>,
    /// To come: when, type, points.
    again: Vec<(f64, String, i64)>,
    last: i64,
    /// The fight the pilot left, to go on with.
    pub(crate) saved: Option<Value>,
}

/// The fight under way: whether there is one, what is left of the boss.
#[derive(Default)]
struct Now {
    running: bool,
    left: Option<f64>,
}

impl Session {
    fn emperor_now(&self) -> Now {
        let visit = self.mode_visit.as_ref().filter(|v| v.emperor);
        let left = visit.and_then(|v| v.state()).or(self.harvest.saved.clone());
        Now {
            running: visit.is_some_and(|v| !v.over()),
            left: left.and_then(|s| s["ratio"].as_f64()),
        }
    }

    /// `ensure`. `quiet`: only what it gives, not the messages.
    fn emperor_ensure(&mut self, quiet: bool, now: f64) -> Vec<Act> {
        let game = self.game.clone();
        let running = self.emperor_now().running;
        let mut p = game.lock();
        let window = |p: &Profile| p.d["apotheosis"]["windowed"].clone();
        let before = window(&p);
        let acts = game.apotheosis.ensure(&mut p, &game.settings, running, now);
        if window(&p) != before {
            self.harvest.saved = None;
        }
        if !quiet {
            return acts;
        }
        for act in acts {
            match act {
                Act::Prize(loot, n) => drop(self.prize_from(&mut p, &loot, n, "mod", now)),
                Act::Log(line) => game.log(&line),
                _ => {}
            }
        }
        Vec::new()
    }

    /// `ApotheosisProgressRequest`.
    pub(crate) fn emperor_request(&mut self, now: f64) -> Vec<Msg> {
        self.emperor_ensure(true, now);
        let game = self.game.clone();
        let left = self.emperor_now().left;
        let p = game.lock();
        vec![
            game.apotheosis
                .progress_cmd(&p, &game.cal, &game.settings, left, now),
        ]
    }

    /// `portal_window`: to the boss' map while it is there.
    pub(crate) async fn emperor_portal(&mut self, now: f64) {
        self.emperor_ensure(true, now);
        let game = self.game.clone();
        let a = &game.apotheosis;
        let to = a.enter(&game.lock(), &game.cal, &mut self.rng, now);
        match to {
            Some(at) => self.mode_jump(a.map(), Some(at), now).await,
            None => {
                let line = "0|A|STM|kristallon_apotheosis_not_enabled";
                let (name, f) = game.items.legacy(line);
                self.reply(vec![(name.to_string(), f)]);
            }
        }
    }

    /// Its strength when the boss is about to come.
    pub(crate) fn emperor_power(&mut self, now: f64) -> f64 {
        let game = self.game.clone();
        self.power(BOSS, &game.world_data.cfg["types"][BOSS], now)
    }

    /// `attach`: what the week or the window changed; on the boss' map the fight, or the way home.
    pub(crate) fn emperor_enter(&mut self, map_id: i64, now: f64) -> (Vec<Act>, Option<Fight>) {
        self.harvest.ids.clear();
        self.harvest.again.clear();
        let game = self.game.clone();
        let a = &game.apotheosis;
        let mut acts = self.emperor_ensure(a.entry(&game.links, map_id), now);
        if map_id != a.map() {
            if Apotheosis::collecting(&game.lock()) && a.active(&game.cal, now) {
                self.harvest_all(map_id, now);
            }
            return (acts, None);
        }
        let power = self.emperor_power(now);
        let (w, h) = game.links.map_size(map_id);
        let saved = self.harvest.saved.take();
        let mut p = game.lock();
        let (cal, set) = (&game.cal, &game.settings);
        let size = (w as f64, h as f64);
        match a.arrive(&mut p, cal, set, size, saved, power, now) {
            Some((first, run)) => {
                acts.extend(first);
                (acts, Some(run))
            }
            None => {
                let faction = p.d["pilot"]["factionId"].as_i64();
                acts.push(Act::Home(lo_game::extra_portals::home_map(faction), 3.0));
                (acts, None)
            }
        }
    }

    // ------------------------------------------------------------ the collection
    fn harvest_all(&mut self, map_id: i64, now: f64) {
        let game = self.game.clone();
        let (rows, _) = game.apotheosis.harvest(&game.links, map_id);
        let rows = rows.into_iter().map(|(tip, points)| (now, tip, points));
        self.harvest.again.extend(rows);
    }

    async fn harvest_spawn(&mut self, now: f64) {
        let all = std::mem::take(&mut self.harvest.again);
        let (due, wait): (Vec<_>, Vec<_>) = all.into_iter().partition(|r| r.0 <= now);
        self.harvest.again = wait;
        if due.is_empty() {
            return;
        }
        let game = self.game.clone();
        let map_id = self.here();
        let (_, scale) = game.apotheosis.harvest(&game.links, map_id);
        let kinds = game.all_alien_kinds();
        for (_, tip, points) in due {
            let Some(mut kind) = kinds.get(&tip).cloned() else {
                continue;
            };
            crate::modes::strengthen(&mut kind, &scale);
            kind.respawn = 0.0;
            self.harvest.last += 1;
            let n = self.harvest.last;
            kind.data[MARK] = json!([n, points]);
            let pos = self.free_spot(700.0);
            let made = self.map_ask(|reply| MapCmd::WaveAlien {
                kind: Box::new(kind),
                pos,
                hold: now,
                ambush: None,
                reply,
            });
            if let Some(id) = made.await {
                self.harvest.ids.insert(n, id);
            }
        }
    }

    /// The aliens left go away.
    pub(crate) fn harvest_clear(&mut self) {
        self.harvest.again.clear();
        let ids = std::mem::take(&mut self.harvest.ids);
        if let Some(link) = &self.map {
            for id in ids.into_values() {
                let _ = link.handle.try_send(MapCmd::RemoveAlien { id });
            }
        }
    }

    /// `on_kill`: one of the collection's aliens.
    pub(crate) fn harvest_kill(&mut self, p: &mut Profile, alien: &Value, now: f64) -> Vec<Msg> {
        let mark = &alien[MARK];
        let (Some(n), Some(points)) = (mark[0].as_i64(), mark[1].as_i64()) else {
            return Vec::new();
        };
        if self.harvest.ids.remove(&n).is_none() {
            return Vec::new();
        }
        let game = self.game.clone();
        let c = game.apotheosis.collected(p, points, now);
        if let Some(sec) = c.again {
            let tip = alien["tip"].as_str().unwrap_or("").to_string();
            self.harvest.again.push((now + sec, tip, points));
        }
        if c.over {
            self.harvest.saved = None;
            self.harvest_clear();
        }
        self.emperor_say(c.acts)
    }

    /// The texts among the acts, in their order.
    pub(crate) fn emperor_say(&self, acts: Vec<Act>) -> Vec<Msg> {
        let game = &self.game;
        let mut msgs = Vec::new();
        for act in acts {
            match act {
                Act::Send(m) => msgs.extend(m),
                Act::Log(line) => game.log(&line),
                Act::Line(line) => {
                    let (name, f) = game.items.legacy(&format!("0|A|STM|{line}"));
                    msgs.push((name.to_string(), f));
                }
                _ => {}
            }
        }
        msgs
    }

    /// `tick`, once a second: the week, the windows, the aliens to come.
    pub(crate) async fn emperor_tick(&mut self, now: f64) {
        let game = self.game.clone();
        // the entry on a map looks at the week itself
        let ready = !self.map_pending && self.map.is_some();
        if !ready || !game.apotheosis.active(&game.cal, now) {
            return;
        }
        let before = Apotheosis::collecting(&game.lock());
        let acts = self.emperor_ensure(false, now);
        let after = Apotheosis::collecting(&game.lock());
        self.mode_acts(acts, now).await;
        if after && !before && self.mode_visit.is_none() {
            let here = self.here();
            self.harvest_all(here, now);
        } else if before && !after {
            self.harvest_clear();
        }
        self.harvest_spawn(now).await;
    }
}
