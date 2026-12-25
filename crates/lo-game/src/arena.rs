//! Voyagers' Ascent and Trinity Trials (`arena.py`): their portals and windows, the entries of the day, the run's difficulty, stars,
//! milestones and rewards. The waves are `mode_run`'s, the passes `mode_passes`'.

use crate::bundles::Msg;
use crate::mode_run::{Act, After, Mode, Stage};
use crate::shop::Shop;
use chrono::Datelike;
use lo_core::pyrandom::Random;
use lo_core::settings::{Settings, truthy};
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Arc as Shared;

const PORTAL_BASE: i64 = 153_900_000;

pub struct Arena {
    /// `pve_modes.json`.
    d: Shared<Value>,
}

/// Which of the two modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Voyagers,
    Trinity,
}

impl Which {
    pub fn key(self) -> &'static str {
        match self {
            Which::Voyagers => "voyagers",
            Which::Trinity => "trinity",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Which::Voyagers => "Voyagers' Ascent",
            Which::Trinity => "Trinity Trials",
        }
    }

    fn slot(self) -> i64 {
        match self {
            Which::Voyagers => 1,
            Which::Trinity => 2,
        }
    }

    fn pass_cmd(self) -> &'static str {
        match self {
            Which::Voyagers => "VoyagersPassCommand",
            Which::Trinity => "TrinityTrialsPassCommand",
        }
    }
}

/// A visit that was paid for: from the entry window to the end of the waves.
#[derive(Debug)]
pub struct Visit {
    d: Shared<Value>,
    pub which: Which,
    pub map: i64,
    difficulty: usize,
    /// The map of the entry portal: the free entries are counted by it.
    entry: String,
    free: bool,
    start: Option<f64>,
    wave: usize,
    arena: i64,
    /// Voidmare: when each may fire its next missile.
    missiles: HashMap<u64, f64>,
    over: bool,
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

/// `int(f.get(k) or 1)`.
fn or_one(v: &Value) -> i64 {
    match int(v) {
        0 => 1,
        n => n,
    }
}

/// `fmt`: minutes and seconds.
fn clock(sec: i64) -> String {
    format!("{}:{:02}", sec.div_euclid(60), sec.rem_euclid(60))
}

fn today(now: f64) -> String {
    lo_core::pytime::localtime(now as i64)
        .map(|t| t.at.date().to_string())
        .unwrap_or_default()
}

/// `Arena.st`: the mode's part of the save; a new day clears its entries.
fn state(p: &mut Profile, which: Which, now: f64) -> &mut Map<String, Value> {
    let (key, day) = (which.key(), today(now));
    if !p.d["pve"][key].is_object() {
        if !p.d["pve"].is_object() {
            p.d["pve"] = json!({});
        }
        p.d["pve"][key] = json!({});
    }
    if p.d["pve"][key]["day"] != day.as_str() {
        p.d["pve"][key]["day"] = json!(day);
        p.d["pve"][key]["entries"] = json!({});
        p.mark_dirty();
    }
    p.d["pve"][key].as_object_mut().expect("arena")
}

fn bonus(p: &mut Profile, which: Which, now: f64) -> i64 {
    state(p, which, now).get("bonus").map_or(0, int)
}

fn free_max(d: &Value, p: &Profile, which: Which) -> i64 {
    let d = &d[which.key()];
    let vip = p.resource(text(&d["vip"])) > 0.0;
    int(&d["free"]) + if vip { int(&d["vip_extra"]) } else { 0 }
}

fn free_used(p: &mut Profile, which: Which, entry: &str, set: &Settings, now: f64) -> i64 {
    if set.switch("no_entry_limit") {
        return 0;
    }
    let st = state(p, which, now);
    st.get("entries").map_or(0, |e| int(&e[entry]))
}

/// The way home from the middle of the mode's map.
pub fn exit_portal(which: Which, size: (f64, f64), faction: Option<i64>) -> Value {
    json!({"gateId": PORTAL_BASE + 50 + which.slot(), "x": size.0 as i64 / 2, "y": size.1 as i64 / 2,
           "target": crate::extra_portals::home_map(faction), "designId": 1, "gate": which.key(), "exit": true,
           "arrival": "station"})
}

impl Arena {
    pub fn load(data: &GameData) -> Result<Arena, String> {
        let d = data
            .raw("pve_modes.json")
            .map_err(|e| format!("pve_modes.json: {e}"))?;
        Ok(Arena { d: Shared::new(d) })
    }

    /// The modes' alien types (`game.py`: `CFG['types'].update(kinds)`).
    pub fn register(&self, types: &mut Map<String, Value>) {
        for (tip, d) in self.d["kinds"].as_object().into_iter().flatten() {
            types.insert(tip.clone(), d.clone());
        }
    }

    pub fn handles(name: &str) -> bool {
        matches!(
            name,
            "VoyagersGateEnterRequest" | "TrinityTrialsGateEnterRequest"
        )
    }

    /// The mode whose waves are on this map.
    pub fn on_map(&self, map_id: i64) -> Option<Which> {
        if int(&self.d["voyagers"]["map"]) == map_id {
            return Some(Which::Voyagers);
        }
        let maps = self.d["trinity"]["maps"].as_object()?;
        let mut all = maps.values().flat_map(list);
        all.any(|m| int(m) == map_id).then_some(Which::Trinity)
    }

    /// `Arena.portals`: the mode's portal in the company's X-1/X-8 (voyagers then trinity).
    pub fn portals(
        &self,
        links: &crate::map_links::MapLinks,
        p: &Profile,
        map_id: i64,
        station: Option<&Value>,
    ) -> Vec<Value> {
        use crate::extra_portals::{MAP_H, MAP_W};
        let fac = p.d["pilot"].get("factionId").and_then(Value::as_i64);
        let cls = links.map_class(map_id);
        if links.company(map_id) != fac {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (key, slot) in [("voyagers", 1i64), ("trinity", 2i64)] {
            let d = &self.d[key];
            let mut entry = d["entry"].as_array().into_iter().flatten();
            if !entry.any(|e| e.as_str() == Some(cls.as_str())) {
                continue;
            }
            let x = MAP_W / 2 + 200 - (2 - slot) * 1400;
            let mut y = 3000i64;
            if let Some(s) = station {
                let (sx, sy) = (
                    s["posX"].as_f64().unwrap_or(0.0),
                    s["posY"].as_f64().unwrap_or(0.0),
                );
                if (x as f64 - sx).hypot(y as f64 - sy) < 2500.0 {
                    y = MAP_H - y;
                }
            }
            out.push(json!({
                "gateId": 153_900_000 + slot, "x": x, "y": y, "target": 0,
                "designId": d["portal"], "gate": key, "windowed": key, "entry": cls,
            }));
        }
        out
    }

    fn free_left(&self, p: &mut Profile, w: Which, entry: &str, set: &Settings, now: f64) -> i64 {
        let left = free_max(&self.d, p, w) - free_used(p, w, entry, set, now);
        left.max(0) + bonus(p, w, now)
    }

    fn tokens(&self, p: &Profile, which: Which) -> i64 {
        p.resource(text(&self.d[which.key()]["token"])) as i64
    }

    fn loot_prob(loot: &str, a: &Value) -> Value {
        let (lo, hi) = a
            .as_array()
            .map(|r| {
                (
                    r.first().and_then(Value::as_i64).unwrap_or(0),
                    r.get(1).and_then(Value::as_i64).unwrap_or(0),
                )
            })
            .unwrap_or_else(|| {
                let n = a.as_i64().unwrap_or(0);
                (n, n)
            });
        json!({"_": "LootProbabilityModule", "lootId": loot, "minLootAmount": lo,
               "maxLootAmount": hi, "probabilityPercentage": 100.0})
    }

    /// The entry window (`window`).
    pub fn window(
        &self,
        which: Which,
        p: &mut Profile,
        entry: &str,
        set: &Settings,
        now: f64,
    ) -> Msg {
        match which {
            Which::Voyagers => self.voyagers_window(p, entry, set, now),
            Which::Trinity => self.trinity_window(p, entry, set, now),
        }
    }

    fn voyagers_opened(&self, p: &mut Profile, now: f64) -> i64 {
        let on = state(p, Which::Voyagers, now).get("on").map_or(1, int);
        on.min(list(&self.d["voyagers"]["difficulties"]).len() as i64)
            .max(1)
    }

    fn voyagers_window(&self, p: &mut Profile, entry: &str, set: &Settings, now: f64) -> Msg {
        let d = &self.d["voyagers"];
        let rows = |z: &Value, star: &str| -> Vec<Value> {
            let rows = list(&z["rewards"][star]).iter();
            rows.map(|r| Self::loot_prob(text(&r[0]), &r[1])).collect()
        };
        let stars: Vec<Value> = list(&d["difficulties"])
            .iter()
            .enumerate()
            .map(|(i, z)| {
                json!({"_": "VoyagersGateStarRewardCommand", "instanceLevel": i + 1,
                       "star1Loots": rows(z, "1"), "star2Loots": rows(z, "2"), "star3Loots": rows(z, "3")})
            })
            .collect();
        let sec = &d["star_sec"];
        (
            "VoyagersGateWindowCommand".to_string(),
            json!({
                "maxOpenLevel": self.voyagers_opened(p, now),
                "Star1Seconds": sec[2], "Star2Seconds": sec[1], "Star3Seconds": sec[0],
                "curLootAmount": self.tokens(p, Which::Voyagers),
                "lootId": d["token"],
                "maxFreeNum": free_max(&self.d, p, Which::Voyagers) + bonus(p, Which::Voyagers, now),
                "freeChallengedNum": free_used(p, Which::Voyagers, entry, set, now),
                "starRewardLoots": stars,
            }),
        )
    }

    fn arenas_today(&self, now: f64) -> Vec<i64> {
        let Some(t) = lo_core::pytime::localtime(now as i64) else {
            return Vec::new();
        };
        let wd = t.at.date().weekday().num_days_from_monday() as i64;
        let mut out: Vec<i64> = self.d["trinity"]["days"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, days)| {
                days.as_array()
                    .into_iter()
                    .flatten()
                    .any(|d| d.as_i64() == Some(wd))
            })
            .filter_map(|(k, _)| k.parse().ok())
            .collect();
        out.sort_unstable();
        out
    }

    fn trinity_opened(&self, os_level: i64) -> i64 {
        self.d["trinity"]["difficulties"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, z)| os_level >= z["os_level"].as_i64().unwrap_or(1))
            .map(|(i, _)| i as i64 + 1)
            .max()
            .unwrap_or(1)
    }

    fn trinity_window(&self, p: &mut Profile, entry: &str, set: &Settings, now: f64) -> Msg {
        let today = self.arenas_today(now);
        let free = self.free_left(p, Which::Trinity, entry, set, now) > 0;
        let os = self.os_level(p);
        (
            "TrinityTrialsGateWindowCommand".to_string(),
            json!({
                "isFree": free,
                "curLootAmount": self.tokens(p, Which::Trinity),
                "lootId": self.d["trinity"]["token"],
                "attributeType": today.first().copied().unwrap_or(1),
                "openDifficulty": self.trinity_opened(os),
                "openAttributes": today.iter().map(|a| json!({
                    "_": "TupleTwoModule", "param0": a.to_string(),
                    "param1": if free { "1" } else { "0" },
                })).collect::<Vec<_>>(),
            }),
        )
    }

    fn os_level(&self, p: &Profile) -> i64 {
        p.d["pve"]["trinity_os"]["level"].as_i64().unwrap_or(1)
    }

    /// The window's entry request: the visit, or why not. The caller has completed the OS module's upgrade (`ModePasses::os_level`).
    #[allow(clippy::too_many_arguments)]
    pub fn enter(
        &self,
        name: &str,
        p: &mut Profile,
        f: &Value,
        entry: &str,
        set: &Settings,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Result<Visit, Vec<Msg>> {
        let visit = |which: Which, difficulty: i64, free: bool, map: i64, arena: i64| {
            log(&format!(
                "   {}: difficulty {difficulty} ({entry}, {})",
                which.name(),
                if free { "free" } else { "token" }
            ));
            Visit {
                d: self.d.clone(),
                which,
                map,
                difficulty: difficulty as usize,
                entry: entry.to_string(),
                free,
                start: None,
                wave: 0,
                arena,
                missiles: HashMap::new(),
                over: false,
            }
        };
        if name == "VoyagersGateEnterRequest" {
            let which = Which::Voyagers;
            let (lvl, free) = (or_one(&f["instanceLevel"]), truthy(&f["isFree"]));
            let opened = self.voyagers_opened(p, now);
            let can = if free {
                self.free_left(p, which, entry, set, now) > 0
            } else {
                self.tokens(p, which) > 0
            };
            if !(1..=opened).contains(&lvl) || !can {
                log(&format!(
                    "   Voyagers: cannot enter (difficulty {lvl} / open {opened}, {})",
                    if free { "free" } else { "token" }
                ));
                return Err(vec![
                    self.voyagers_window(p, entry, set, now),
                    Shop::screen("You cannot enter this difficulty right now."),
                ]);
            }
            return Ok(visit(which, lvl, free, int(&self.d["voyagers"]["map"]), 0));
        }
        let which = Which::Trinity;
        let (attr, lvl) = (or_one(&f["attributeType"]), or_one(&f["difficulty"]));
        let today = self.arenas_today(now);
        let opened = self.trinity_opened(self.os_level(p));
        let free = self.free_left(p, which, entry, set, now) > 0;
        let can = free || self.tokens(p, which) > 0;
        if !today.contains(&attr) || !(1..=opened).contains(&lvl) || !can {
            log(&format!(
                "   Trinity: cannot enter (arena {attr} today {today:?}, difficulty {lvl} / {opened})"
            ));
            return Err(vec![
                self.trinity_window(p, entry, set, now),
                Shop::screen("This arena or difficulty is not available right now."),
            ]);
        }
        let map = int(&self.d["trinity"]["maps"][attr.to_string()][(lvl - 1) as usize]);
        let v = visit(which, lvl, free, map, attr);
        v.use_entry(p, set, now); // here the entry is spent on entering
        Ok(v)
    }
}

impl Visit {
    /// `use_entry`: the day's free entry, else one that was won, else a token.
    fn use_entry(&self, p: &mut Profile, set: &Settings, now: f64) {
        if !self.free {
            let token = self.d[self.which.key()]["token"].clone();
            p.add_resource(text(&token), -1);
            return;
        }
        let used = free_used(p, self.which, &self.entry, set, now);
        let max = free_max(&self.d, p, self.which);
        let st = state(p, self.which, now);
        if used < max {
            st["entries"][&self.entry] = json!(used + 1);
        } else {
            let left = st.get("bonus").map_or(0, int) - 1;
            st.insert("bonus".into(), json!(left.max(0)));
        }
        p.mark_dirty();
    }

    fn row<'a>(&self, d: &'a Value) -> &'a Value {
        &d[self.which.key()]["difficulties"][self.difficulty - 1]
    }

    /// `complete` of Voyagers' Ascent: the stars by the time taken, their rewards, the next difficulty.
    fn voyage_over(&mut self, s: &mut Stage) {
        let d = self.d.clone();
        let (z, now, which) = (self.row(&d), s.view.now, self.which);
        let sec = (now - self.start.unwrap_or(now)) as i64;
        let limits = list(&d["voyagers"]["star_sec"]);
        let stars = limits.iter().position(|l| sec <= int(l));
        let stars = stars.map_or(0, |i| 3 - i as i64);
        self.use_entry(s.p, s.ctx.settings, now);
        let faction = s.p.d["pilot"]["factionId"].as_i64();
        s.acts
            .push(Act::AddPortal(exit_portal(which, s.size, faction)));
        let mut got = Vec::new();
        let star = stars.to_string();
        if stars > 0 {
            for r in list(&z["rewards"][&star]) {
                let n = match list(&r[1]) {
                    [a, b, ..] => s.rng.randint(int(a), int(b)),
                    _ => int(&r[1]),
                };
                got.push(format!("{} x{n}", text(&r[0])));
                s.acts.push(Act::Grant(text(&r[0]).to_string(), n));
            }
            let points = int(&z["points"][&star]);
            s.ctx.passes.add(s.p, which.key(), points, now);
        }
        let last = list(&d["voyagers"]["difficulties"]).len();
        let st = state(s.p, which, now);
        let best = st.entry("best").or_insert_with(|| json!({}));
        let own = self.difficulty.to_string();
        if stars > int(&best[&own]) {
            best[&own] = json!(stars);
        }
        if stars == 3 {
            let more = st.get("bonus").map_or(0, int) + 1;
            st.insert("bonus".into(), json!(more));
            if self.difficulty as i64 == st.get("on").map_or(1, int) && self.difficulty < last {
                st.insert("on".into(), json!(self.difficulty + 1));
            }
        }
        s.p.mark_dirty();
        s.p.ach("gate", json!({"type": "VOYAGERS_GATE"}));
        let name = text(&z["name"]);
        let pass = s.ctx.passes.cmd(s.p, which.key(), which.pass_cmd(), now);
        s.send(vec![
            Shop::screen_key("log_msg_gg_completed_voyagersascentrial", true, &[]),
            Shop::screen(&format!(
                "Voyagers' Ascent {name} completed in {}: {stars} star{}",
                clock(sec),
                if stars == 1 { "" } else { "s" }
            )),
            pass,
        ]);
        s.log(format!(
            "   Voyagers {name}: {sec} s, {stars} stars; {}",
            or_dash(&got, "-")
        ));
        self.over = true;
    }

    /// `drop`: the weapon parts of a finished Trinity Trial.
    fn drop(&self, p: &Profile, rng: &mut Random) -> Vec<String> {
        let d = &self.d["trinity"];
        let rows = list(&self.row(&self.d)["drop"]);
        let counts: Vec<i64> = rows.iter().map(|r| int(&r[0])).collect();
        let weights: Vec<f64> = rows.iter().map(|r| r[1].as_f64().unwrap_or(0.0)).collect();
        let n = if weights.iter().sum::<f64>() >= 100.0 {
            rng.choices(&counts, &weights, 1)[0]
        } else if rng.random() * 100.0 < weights[0] {
            counts[0]
        } else {
            0
        };
        let os = p.d["pve"]["trinity_os"]["level"].as_i64().unwrap_or(1);
        let rarity = list(&d["os"][(os - 1).max(0) as usize]["rarity"]);
        let rarity: Vec<f64> = rarity.iter().map(|v| v.as_f64().unwrap_or(0.0)).collect();
        let eq = &d["items"][self.arena.to_string()];
        let ranks: Vec<usize> = (0..7).collect();
        (0..n)
            .map(|_| {
                let r = rng.choices(&ranks, &rarity, 1)[0];
                let loot = if rng.random() < d["cannon_share"].as_f64().unwrap_or(0.0) {
                    &eq["top"][r]
                } else {
                    &eq["breaker"][r.min(list(&eq["breaker"]).len() - 1)]
                };
                text(loot).to_string()
            })
            .collect()
    }

    /// `Trinity.wave_done`: Quantum Prism, Xyralith and pass points every five waves, then the weapon parts.
    fn trial_wave(&mut self, s: &mut Stage, i: usize) -> After {
        let d = self.d.clone();
        let (z, now, which, n) = (self.row(&d), s.view.now, self.which, i + 1);
        let last = n >= self.waves().len();
        if last {
            let faction = s.p.d["pilot"]["factionId"].as_i64();
            s.acts
                .push(Act::AddPortal(exit_portal(which, s.size, faction)));
        }
        let begin = s.acts.len();
        let mut msgs = Vec::new();
        let k = &z["milestones"][n.to_string()];
        if k.is_object() {
            for item in ["qp", "xy"] {
                let loot = text(&d["trinity"][item]).to_string();
                s.acts.push(Act::Grant(loot, int(&k[item])));
            }
            if truthy(&k["points"]) {
                s.ctx.passes.add(s.p, which.key(), int(&k["points"]), now);
            }
            msgs.push(Shop::screen(&format!(
                "Wave {n} reward: {} Quantum Prism, {} Xyralith, {} pass points",
                k["qp"], k["xy"], k["points"]
            )));
        }
        if !last {
            s.send(msgs);
            return if n % 5 == 0 {
                After::Pause
            } else {
                After::Next
            };
        }
        let got = self.drop(s.p, s.rng);
        if !got.is_empty() {
            s.send(std::mem::take(&mut msgs));
        }
        for loot in &got {
            s.acts.push(Act::Grant(loot.clone(), 1));
        }
        s.p.ach("gate", json!({"type": "TRINITY_GATE"}));
        let name = text(&z["name"]);
        msgs.push(Shop::screen_key(
            "log_msg_gg_completed_trinitytrials",
            true,
            &[],
        ));
        msgs.push(Shop::screen(&format!(
            "Trinity Trials {name} completed! Equipment: {}",
            got.len()
        )));
        msgs.push(s.ctx.passes.cmd(s.p, which.key(), which.pass_cmd(), now));
        // it logs, then sends all at once
        let line = format!(
            "   Trinity {name} finished: {}",
            or_dash(&got, "no equipment")
        );
        s.acts.insert(begin, Act::Log(line));
        s.send(msgs);
        self.over = true;
        After::Halt
    }
}

fn or_dash(all: &[String], none: &str) -> String {
    if all.is_empty() {
        none.to_string()
    } else {
        all.join(", ")
    }
}

impl Mode for Visit {
    fn title(&self) -> &str {
        self.which.name()
    }

    fn waves(&self) -> &[Value] {
        let z = self.row(&self.d);
        match self.which {
            Which::Voyagers => list(&z["waves"]),
            Which::Trinity => list(&z["arenas"][self.arena.to_string()]),
        }
    }

    fn started(&mut self, s: &mut Stage, i: usize) {
        if i == 0 && self.start.is_none() {
            self.start = Some(s.view.now);
        }
        self.wave = i;
        let n = self.waves().len();
        s.send(vec![Shop::screen_big(&format!(
            "{} - Wave {}/{n}",
            self.which.name(),
            i + 1
        ))]);
    }

    fn done(&mut self, s: &mut Stage, i: usize) -> After {
        if self.which == Which::Trinity {
            return self.trial_wave(s, i);
        }
        if i + 1 < self.waves().len() {
            return After::Next;
        }
        self.voyage_over(s);
        After::Halt
    }

    /// Voidmare: left alone for five seconds, it fires at a pilot nearby every second.
    fn tick(&mut self, s: &mut Stage) {
        if self.which != Which::Voyagers {
            return;
        }
        let (now, ship) = (s.view.now, s.view.ship);
        for (unit, foe) in &s.view.alive {
            let kind = s.tips.get(unit).and_then(|tip| s.ctx.kinds.get(tip));
            let Some(v) = kind.map(|k| &k["behavior"]["fuse_if_untouched"]) else {
                continue;
            };
            if !truthy(v) || !foe.engaged {
                continue;
            }
            let of = |k: &str| v[k].as_f64().unwrap_or(0.0);
            let far = (ship.0 - foe.at.0).hypot(ship.1 - foe.at.1) > of("range");
            if now - foe.last_hit.max(now - 10.0) < of("sec") || far {
                continue;
            }
            if now < self.missiles.get(unit).copied().unwrap_or(0.0) {
                continue;
            }
            self.missiles.insert(*unit, now + 1.0);
            let hull = s.p.d["ship"]["hitMax"].as_f64().unwrap_or(0.0);
            s.acts
                .push(Act::Missile(*unit, (hull * of("ratio")) as i64));
        }
    }

    /// The visit ends: the next one has to be paid for.
    fn on_death(&mut self, s: &mut Stage) -> i64 {
        let wave = if self.over { 1 } else { self.wave + 1 };
        s.log(format!(
            "   {}: player destroyed, run over (wave {wave})",
            self.which.name()
        ));
        self.over = true;
        0
    }
}
