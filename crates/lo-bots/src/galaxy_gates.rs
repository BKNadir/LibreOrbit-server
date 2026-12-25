//! The Galaxy Gates (`bot/galaxy_gates.py`): the generator, whether the pilot can pass a gate, and the reward. The gate itself is not played:
//! its waves tell how long it takes and how often the ship is lost.

use crate::bot::{Bot, Gain};
use crate::catalog::{Catalog, Currency};
use crate::gear::list;
use crate::personality::clamp;
use crate::playstyle::Domain;
use crate::stock::{LCB, MCB25, MCB50, UCB};
use crate::{best_by, number};
use lo_save::truthy;
use serde_json::{Value, json};
use std::collections::HashMap;

pub const ENERGY: &str = "resource_extra-energy";
const KRONOS: &str = "kronos";
/// The generator shares the parts of these three.
const ABG: [&str; 3] = ["alpha", "beta", "gamma"];
const ORDER: [&str; 10] = [
    "alpha", "beta", "gamma", "lambda", "hades", "delta", "epsilon", "kappa", "zeta", "streuner",
];
const LEAST_LEVEL: i64 = 10;

/// Aliens that attack together: their speed, range and damage per second.
struct Threat {
    speed: f64,
    range: f64,
    dps: f64,
}

/// What a gate asks of a pilot.
#[derive(Default)]
pub(crate) struct Difficulty {
    waves: Vec<(f64, Vec<Threat>)>,
    /// What its aliens pay.
    kills: Gain,
}

pub(crate) fn difficulties(gates: &Value, npc: &Value) -> HashMap<String, Difficulty> {
    let combat = &npc["combat"];
    let interval = number(&combat["npc_attack_interval_sec"]);
    let difficulty = |g: &Value| {
        let mut out = Difficulty::default();
        for wave in list(&g["waves"]) {
            let (mut ehp, mut threats) = (0.0, Vec::new());
            for a in list(&wave["alien_spawns"]) {
                let n = a["count"].as_f64().unwrap_or(1.0);
                ehp += n * (number(&a["hp"]) + number(&a["shield"]));
                let kind = &npc["types"][a["type"].as_str().unwrap_or_default()];
                let speed = number(a.get("speed").unwrap_or(&kind["speed"]));
                let usual = if speed > 0.0 {
                    "npc_range"
                } else {
                    "npc_fixed_range"
                };
                let own = &kind["range"];
                threats.push(Threat {
                    speed,
                    range: number(if truthy(own) { own } else { &combat[usual] }),
                    dps: n.min(2.0)
                        * number(&a["damage"])
                        * number(&combat["npc_hit_chance"])
                        * 0.6
                        / interval,
                });
                out.kills.add(&a["reward"], n);
            }
            out.waves.push((ehp, threats));
        }
        out
    };
    let all = gates["gates"].as_object().into_iter().flatten();
    all.map(|(k, g)| (k.clone(), difficulty(g))).collect()
}

impl Catalog {
    fn gate(&self, key: &str) -> &Value {
        &self.gates["gates"][key]
    }

    fn gate_lives(&self, key: &str) -> f64 {
        number(&self.gate(key)["hp"])
    }

    fn gate_parts(&self, key: &str) -> i64 {
        self.gate(key)["part"].as_i64().unwrap_or(0)
    }
}

impl Bot {
    fn built(&self, gate: &str) -> bool {
        list(&self.k["gate"]["built"]).iter().any(|b| b == gate)
    }

    fn done_gate(&self, gate: &str) -> bool {
        list(&self.k["gate"]["done"]).iter().any(|b| b == gate)
    }

    fn gate_state(&mut self) -> &mut Value {
        if !self.k["gate"].is_object() {
            self.k["gate"] = json!({"part": {}, "built": [], "multiplier": 0, "kronos": 0});
        }
        &mut self.k["gate"]
    }

    fn build_gate(&mut self, gate: &str) {
        if let Some(all) = self.gate_state()["built"].as_array_mut() {
            all.push(json!(gate));
        }
    }

    /// The damage of its best laser ammunition against the usual one: in a gate and in the modes a pilot fires its best.
    pub(crate) fn best_multiplier(&self) -> f64 {
        let has = [UCB, MCB50, MCB25, LCB]
            .into_iter()
            .filter(|l| self.stock(l) > 1000);
        let all: Vec<f64> = has.map(|l| self.laser_multiplier(l)).collect();
        all.into_iter().reduce(f64::max).unwrap_or(1.0)
    }

    /// Seconds a gate would take, and the ships it would cost.
    pub fn estimate_gate(&mut self, gate: &str) -> (f64, f64) {
        let v = self.value();
        // 1.15: the rockets
        let dps = (v.dps * self.best_multiplier() * 1.15).max(1.0);
        let catalog = self.pack.catalog.clone();
        let distance = self.combat_distance(number(&catalog.combat()["laser_range"]));
        let skill = self.skill(Domain::Combat);
        let (mut duration, mut deaths) = (0.0, 0.0);
        let waves = catalog.difficulties.get(gate).map(|d| &d.waves);
        for (ehp, threats) in waves.into_iter().flatten() {
            // Faster and out of range: it circles around the wave.
            let taken: f64 = threats
                .iter()
                .map(|t| {
                    let avoids = v.speed >= t.speed && distance > t.range;
                    t.dps * if avoids { 1.0 - skill } else { 1.0 }
                })
                .sum();
            let t = ehp / dps;
            duration += t;
            deaths += t * taken / (v.ehp * 3.0).max(1.0);
        }
        (duration, deaths)
    }

    // ------------------------------------------------------------ the generator
    /// `n` spins, with energy first, then uridium -> how many were done.
    pub fn spin_gate(&mut self, gate: &str, n: i64) -> i64 {
        self.gate_state();
        let price = number(&self.catalog().gates["energy_price"]);
        let mut done = 0;
        for _ in 0..n {
            if self.stock(ENERGY) > 0 {
                self.stock_add(ENERGY, -1);
            } else {
                let price = price * self.pack.rules.multiplier("shop_price", None);
                if !self.pay(Currency::Uridium, price) {
                    break;
                }
            }
            done += 1;
            self.spin(gate);
            if self.built(gate) || ABG.contains(&gate) && ABG.iter().all(|g| self.built(g)) {
                break;
            }
        }
        if done > 0 {
            self.count("gate_draw", done);
        }
        done
    }

    fn spin(&mut self, gate: &str) {
        let catalog = self.pack.catalog.clone();
        let d = &catalog.gates;
        let rows = list(&d["probability"]);
        let kinds: Vec<i64> = rows.iter().map(|r| r[0].as_i64().unwrap_or(0)).collect();
        let weights: Vec<f64> = rows.iter().map(|r| number(&r[1])).collect();
        match self.r.choices(&kinds, &weights, 1)[0] {
            1 => {
                let row = self.r.choice(list(&d["ammunition"]));
                let (loot, n) = (row[0].as_str().unwrap_or_default(), number(&row[2]));
                self.restock(loot, n);
            }
            2 => {
                let range = &d["xenomit"];
                let (a, b) = (range[0].as_i64(), range[1].as_i64());
                let n = self.r.randint(a.unwrap_or(0), b.unwrap_or(0));
                self.add_xenomit(n);
            }
            3 => self.stock_add("resource_jumpvoucher", 1),
            4 => self.gate_part(gate),
            6 => self.stock_add("resource_logfile", 1),
            _ => {}
        }
    }

    /// Straight into the hold, even a full one.
    fn add_xenomit(&mut self, n: i64) {
        self.k["cargo"]["3"] = json!(self.cargo(3) + n);
    }

    fn gate_part(&mut self, gate: &str) {
        let catalog = self.pack.catalog.clone();
        let gate = if ABG.contains(&gate) {
            let left: Vec<&str> = ABG.into_iter().filter(|g| !self.built(g)).collect();
            if left.is_empty() {
                *self.r.choice(&[gate])
            } else {
                *self.r.choice(&left)
            }
        } else {
            gate
        };
        let all = catalog.gate_parts(gate);
        let has = self.k["gate"]["part"][gate].as_i64().unwrap_or(0);
        let multiplier = self.k["gate"]["multiplier"].as_i64().unwrap_or(0);
        let most = catalog.gates["max_multiplier"].as_i64().unwrap_or(5);
        let missing = (all - has) as f64 / all as f64;
        let new = self.r.random() < missing + (1.0 - missing) * 0.5 || multiplier >= most;
        if !new {
            self.k["gate"]["multiplier"] = json!((multiplier + 1).min(most));
            return;
        }
        let extra = if multiplier >= most { multiplier } else { 0 };
        if extra > 0 {
            self.k["gate"]["multiplier"] = json!(0);
        }
        let now_has = (has + 1 + extra).min(all);
        self.k["gate"]["part"][gate] = json!(now_has);
        if now_has >= all && !self.built(gate) {
            self.build_gate(gate);
            self.event("gate_set_up", json!({"gate": catalog.gate(gate)["name"]}));
        }
    }

    /// The gate it builds: one it can pass, the least often done first.
    pub fn target_gate(&mut self) -> Option<&'static str> {
        self.gate_state();
        let catalog = self.pack.catalog.clone();
        let mut order = ORDER;
        order.sort_by_key(|g| {
            let times = &self.k["gate_times"][*g];
            let known = times.is_object().then(|| times["number"].as_i64());
            let done = || i64::from(self.done_gate(g));
            known.flatten().unwrap_or_else(done)
        });
        order.into_iter().find(|g| {
            !self.built(g)
                && !truthy(&catalog.gate(g)["not_producible"])
                && self.estimate_gate(g).1 < catalog.gate_lives(g) * 1.5
        })
    }

    /// Spins with the energy it has; an ambitious and rich pilot adds uridium.
    pub fn use_generator(&mut self) -> i64 {
        if !self.may("gate") || self.level() < LEAST_LEVEL {
            return 0;
        }
        let Some(gate) = self.target_gate() else {
            return 0;
        };
        let price = number(&self.catalog().gates["energy_price"]);
        let mut n = self.stock(ENERGY);
        let uridium = self.uridium() as f64;
        if self.trait_of("ambition") + self.trait_of("rivalry") > 1.1
            && uridium > price * 300.0 * (1.0 + 2.0 * self.trait_of("frugality"))
        {
            n += crate::floor_div(uridium * 0.15, price) as i64;
        }
        if n == 0 {
            return 0;
        }
        self.spin_gate(gate, n.min(200))
    }

    // ------------------------------------------------------------ the run
    /// A gate that is built and that it can pass.
    pub fn ready_gate(&mut self) -> Option<String> {
        self.gate_state();
        let catalog = self.pack.catalog.clone();
        let built: Vec<String> = list(&self.k["gate"]["built"])
            .iter()
            .filter_map(|g| g.as_str().map(str::to_string))
            .collect();
        built
            .into_iter()
            .find(|g| self.estimate_gate(g).1 < catalog.gate_lives(g))
    }

    /// Does it pass, and in how many seconds?
    pub fn run_gate(&mut self, gate: &str) -> (bool, f64) {
        let (duration, deaths) = self.estimate_gate(gate);
        let deaths = self.r.gauss(deaths, 0.3 * deaths + 0.2);
        let passed = deaths < self.catalog().gate_lives(gate);
        (passed, duration * self.r.uniform(1.1, 1.6) + 120.0)
    }

    pub fn gate_reward(&mut self, gate: &str) {
        let catalog = self.pack.catalog.clone();
        let o = &catalog.gate(gate)["reward"];
        let kills = catalog.difficulties.get(gate).map(|d| d.kills);
        let mut g = kills.unwrap_or_default();
        g.ep += number(&o["ep"]);
        g.honor += number(&o["honor"]);
        g.uridium += number(&o["uridium"]);
        self.reward(Some("quest"), self.speed(), g);
        for (loot, n) in o["ammunition"].as_object().into_iter().flatten() {
            self.restock(loot, number(n));
        }
        let whole = |v: &Value| number(v) as i64;
        if truthy(&o["xenomit"]) {
            self.add_xenomit(whole(&o["xenomit"]));
        }
        for (loot, n) in [
            ("resource_logfile", &o["log_disk"]),
            ("resource_jumpvoucher", &o["voucher"]),
            ("resource_booty-key", &o["booty"]["green_key"]),
        ] {
            if truthy(n) {
                self.stock_add(loot, whole(n));
            }
        }
        self.gate_state();
        // The only lasers above those of the shop.
        for c in list(&o["chance"]) {
            let loot = c["item"].as_str().unwrap_or_default();
            if catalog.items["lasers"].get(loot).is_none() {
                continue;
            }
            let sure = truthy(&c["first_guaranteed"]) && !self.done_gate(gate);
            if sure || self.r.random() < number(&c["probability"]) {
                self.add_item(loot, c["count"].as_i64().unwrap_or(1));
            }
        }
        if gate != KRONOS {
            let all = catalog.gate_parts(KRONOS);
            let has = self.k["gate"]["kronos"].as_i64().unwrap_or(0);
            let has = (has + 1).min(all);
            self.k["gate"]["kronos"] = json!(has);
            if has >= all && !self.built(KRONOS) {
                self.build_gate(KRONOS);
            }
        }
        if !self.done_gate(gate) {
            if !self.k["gate"]["done"].is_array() {
                self.k["gate"]["done"] = json!([]);
            }
            if let Some(all) = self.k["gate"]["done"].as_array_mut() {
                all.push(json!(gate));
            }
        }
        self.count("gate_done", 1);
        self.event("gate_done", json!({"gate": catalog.gate(gate)["name"]}));
    }

    /// The time of a run, for the statistics.
    pub fn gate_time(&mut self, gate: &str, sec: f64) {
        let sec = sec.max(1.0) as i64;
        let d = &self.k["gate_times"][gate];
        let get = |k: &str| d[k].as_i64().unwrap_or(0);
        let best = match get("best") {
            0 => sec,
            best => best.min(sec),
        };
        let number = get("number") + 1;
        self.k["gate_times"][gate] = json!({"best": best, "last": sec, "number": number});
    }

    /// The gate is played: its parts are gone.
    pub fn use_gate(&mut self, gate: &str) {
        let st = self.gate_state();
        let built = st["built"].as_array_mut();
        if let Some(all) = built
            && let Some(i) = all.iter().position(|g| g == gate)
        {
            all.remove(i);
            if let Some(parts) = st["part"].as_object_mut() {
                parts.shift_remove(gate);
            }
        }
        if gate == KRONOS {
            st["kronos"] = json!(0);
        }
    }

    /// How dangerous an alien it takes on when it chooses a map.
    pub(crate) fn courage(&self) -> f64 {
        let confidence = self.mood.get(crate::personality::Emotion::Confidence);
        clamp(
            0.3 + 0.6 * self.trait_of("risk") + 0.2 * confidence - 0.3,
            0.0,
            1.0,
        )
    }
}

/// The best of the pass's exchanges, the parts of a team: `best_by` with an index.
pub(crate) fn best_index<T>(all: &[T], worth: impl Fn(&T) -> f64) -> Option<usize> {
    best_by(0..all.len(), |i| worth(&all[*i]))
}
