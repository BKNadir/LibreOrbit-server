//! The modes and the event gates (`bot/modes.py`): which ones a pilot can enter, how far it gets and what it wins, and the Dispatch. A run is
//! not played: its waves tell how long it takes and how often the ship is lost. The matches between pilots are in `matches`.

use crate::best_by;
use crate::bot::{Bot, Gain};
use crate::catalog::{Catalog, Currency};
use crate::galaxy_gates::best_index;
use crate::gear::list;
use crate::number;
use chrono::{Datelike, NaiveDateTime, Timelike};
use lo_core::pytime;
use lo_data::GameData;
use lo_game::event_portals::EventPortals;
use lo_game::monthly_rankings;
use lo_save::truthy;
use serde_json::{Map, Value, json};

/// Aliens that come together: their effective hit points, what they deal in a second, what they pay.
#[derive(Clone, Copy, Debug, Default)]
struct Wave {
    ehp: f64,
    dps: f64,
    reward: Gain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    EventGate,
    Voyagers,
    Trinity,
    Astral,
    BlackLight,
    Echoes,
    Low,
    Vortex,
    Mimesis,
    WorldBoss,
    Apotheosis,
    Labyrinth,
}

pub struct Mode {
    pub uid: String,
    pub name: String,
    /// Where the pilot is meanwhile; 0: it stays.
    pub map: i64,
    kind: Kind,
    lives: f64,
    level: i64,
    time_limit: Option<f64>,
    /// Its data.
    d: Value,
    /// One list of waves for each difficulty, level or rift.
    waves: Vec<Vec<Wave>>,
}

/// A run: the waves passed, their number, its seconds, what the aliens pay.
#[derive(Clone, Copy, Debug, Default)]
pub struct Run {
    pub reached: usize,
    pub total: usize,
    pub duration: f64,
    pub reward: Gain,
}

/// What reads the aliens of the modes.
struct Aliens<'a> {
    pve: &'a Value,
    npc: &'a Value,
}

impl Aliens<'_> {
    fn wave(&self, groups: &Value, health: f64, damage: f64, own: &Value) -> Wave {
        let combat = &self.npc["combat"];
        let mut out = Wave::default();
        for x in list(groups).iter().flat_map(list) {
            let tip = match &x[0] {
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            let tables = [own, &self.pve["kinds"], &self.npc["types"]];
            let Some(v) = tables
                .iter()
                .find_map(|t| t.get(&tip).filter(|v| truthy(v)))
            else {
                continue;
            };
            let n = number(&x[1]);
            out.ehp += n * (number(&v["hp"]) + number(&v["shield"])) * health;
            out.dps += n.min(2.0)
                * number(&v["damage"])
                * damage
                * number(&combat["npc_hit_chance"])
                * 0.6
                / number(&combat["npc_attack_interval_sec"]);
            out.reward.add(&v["reward"], n);
        }
        out
    }

    fn waves(&self, rows: &Value, scale: impl Fn(&Value) -> f64) -> Vec<Wave> {
        let one = |d: &Value| self.wave(&d["groups"], scale(d), scale(d), &Value::Null);
        list(rows).iter().map(one).collect()
    }

    /// `[{hp, shield, damage, count, reward}]`, as in the event gates.
    fn own(&self, aliens: &Value) -> Wave {
        let mut table = Map::new();
        let mut group = Vec::new();
        for (i, a) in list(aliens).iter().enumerate() {
            table.insert(i.to_string(), a.clone());
            group.push(json!([i.to_string(), a["count"].as_f64().unwrap_or(1.0)]));
        }
        self.wave(&json!([group]), 1.0, 1.0, &Value::Object(table))
    }
}

fn combined(waves: &[Wave]) -> Wave {
    let mut out = Wave::default();
    for w in waves {
        out.ehp += w.ehp;
        out.dps = out.dps.max(w.dps);
        out.reward.sum(&w.reward);
    }
    out
}

fn first_map(v: &Value) -> i64 {
    let v = match v {
        Value::Array(a) => a.first(),
        Value::Object(o) => o.values().next(),
        v => Some(v),
    };
    match v {
        Some(Value::Array(a)) => a.first().and_then(Value::as_i64).unwrap_or(0),
        Some(v) => v.as_i64().unwrap_or(0),
        None => 0,
    }
}

/// Every mode, in OpenOrbit's order: the first of equal ones is chosen.
pub(crate) fn load(data: &GameData, npc: &Value) -> Result<Vec<Mode>, String> {
    let get = |f: &str| data.raw(f).map_err(|e| format!("{f}: {e}"));
    let pve = get("pve_modes.json")?;
    let major = get("major_content.json")?;
    let low = get("low.json")?;
    let labyrinth = get("event_gates.json")?["labyrinth"].take();
    let read = Aliens { pve: &pve, npc };
    let null = Value::Null;
    let mut out: Vec<Mode> = EventPortals::load(data)?
        .all()
        .map(|(key, g)| Mode {
            uid: format!("egate_{key}"),
            name: g["name"].as_str().unwrap_or_default().to_string(),
            map: first_map(&g["maps"]),
            kind: Kind::EventGate,
            lives: g["hp"].as_f64().unwrap_or(1.0).min(50.0),
            level: g["rule"]["level"].as_i64().unwrap_or(1),
            time_limit: None,
            waves: vec![
                list(&g["waves"])
                    .iter()
                    .map(|w| read.own(&w["alien_spawns"]))
                    .collect(),
            ],
            d: json!({"event": g["event"], "rule": g["rule"], "reward": g["reward"]}),
        })
        .collect();
    let mut mode = |uid: &str, name: &str, kind, map, level, d: &Value, waves| {
        out.push(Mode {
            uid: uid.to_string(),
            name: name.to_string(),
            map,
            kind,
            lives: 1.0,
            level,
            time_limit: None,
            d: d.clone(),
            waves,
        });
    };
    let same = |_: &Value| 1.0;

    let d = &pve["voyagers"];
    let waves = list(&d["difficulties"]).iter();
    let waves = waves.map(|z| read.waves(&z["waves"], same)).collect();
    mode(
        "voyagers",
        "Voyagers' Ascent",
        Kind::Voyagers,
        first_map(&d["map"]),
        8,
        d,
        waves,
    );

    let d = &pve["trinity"];
    // Two arenas for each difficulty.
    let arena = |z: &Value, a: &str| {
        let all = z["arenas"].as_object();
        let own = all.and_then(|all| {
            all.get(a)
                .filter(|v| truthy(v))
                .or_else(|| all.values().next())
        });
        read.waves(own.unwrap_or(&null), same)
    };
    let waves = list(&d["difficulties"]).iter();
    let waves = waves.flat_map(|z| [arena(z, "1"), arena(z, "2")]).collect();
    mode(
        "trinity",
        "Trinity Trials",
        Kind::Trinity,
        first_map(&d["maps"]),
        8,
        d,
        waves,
    );

    let d = &pve["astral"];
    let scale = &d["scale"];
    let rift = |(i, r): (usize, &Value)| {
        let n = (i + 1) as f64;
        let boss = |k: &str| scale[k][(i + 1).to_string()].as_f64().unwrap_or(1.0);
        let health = (1.0 + number(&scale["rift_hp"]) * n) * boss("boss_hp");
        let damage = (1.0 + number(&scale["rift_damage"]) * n) * boss("boss_damage");
        let set = |s: &Value| {
            let all: Vec<Wave> = list(s)
                .iter()
                .map(|w| read.wave(&w["groups"], health, damage, &null))
                .collect();
            combined(&all)
        };
        list(&r["sets"]).iter().map(set).collect::<Vec<Wave>>()
    };
    let waves = list(&d["rifts"]).iter().enumerate().map(rift).collect();
    mode(
        "astral",
        "Astral Ascension",
        Kind::Astral,
        first_map(&d["maps"]),
        12,
        d,
        waves,
    );

    let d = &pve["ebl"];
    let more = number(&d["kind_multiplier"]);
    // Three laps at most: most pilots fall in the first one.
    let waves = (0..3)
        .flat_map(|lap| {
            read.waves(&d["waves"], |w| {
                w["multiplier"].as_f64().unwrap_or(1.0) * more.powi(lap)
            })
        })
        .collect();
    let level = d["level"].as_i64().unwrap_or(17);
    mode(
        "ebl",
        "Eternal Black Light",
        Kind::BlackLight,
        first_map(&d["maps"]),
        level,
        d,
        vec![waves],
    );

    let d = &pve["echoes"];
    let waves = list(&d["levels"]).iter();
    let waves = waves
        .map(|s| {
            let k = 1.0 + number(&d["scale_level"]) * number(&s["level"]);
            read.waves(&s["waves"], |_| k)
        })
        .collect();
    let level = d["level_requirement"].as_i64().unwrap_or(15);
    mode(
        "echoes",
        "Deep Space Echoes",
        Kind::Echoes,
        first_map(&d["maps"]),
        level,
        d,
        waves,
    );

    let one = |t: &Value, n: &Value| read.wave(&json!([[[t, n]]]), 1.0, 1.0, &null);
    let waves = list(&low["waves"]).iter().map(|w| one(&w[0], &w[1]));
    let waves = waves.chain([one(&low["boss"], &json!(1))]).collect();
    mode(
        "low",
        "Battle of LoW",
        Kind::Low,
        first_map(&low["map"]),
        10,
        &null,
        vec![waves],
    );

    let d = &major["vortex"];
    let group: Vec<Value> = d["alien_spawns"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| json!([k, v["count"].as_f64().unwrap_or(3.0).max(1.0)]))
        .collect();
    let wave = read.wave(&json!([group]), 1.0, 1.0, &d["alien_spawns"]);
    let n = number(&d["session_sec"]) / number(&d["wave_sec"]).max(1.0);
    let level = d["level"].as_i64().unwrap_or(13);
    mode(
        "vog",
        "Vortex of Greed",
        Kind::Vortex,
        first_map(&d["map"]),
        level,
        d,
        vec![vec![wave; n as usize]],
    );

    let d = &major["mimesis"];
    let points = list(&d["waves"]["waypoints"]).iter();
    let waves = [&d["waves"]["start"]]
        .into_iter()
        .chain(points)
        .map(|g| read.wave(&json!([g]), 1.0, 1.0, &d["kinds"]))
        .collect();
    mode(
        "mimesis",
        "Mimesis Mutiny",
        Kind::Mimesis,
        first_map(&d["maps"]["1"]),
        10,
        d,
        vec![waves],
    );

    let d = &major["world_boss"];
    let all = d["npcs"].as_object();
    let boss = all.and_then(|a| a.get("dreadfyre_fortress").or_else(|| a.values().next()));
    let boss = boss.unwrap_or(&null);
    // Its share of the damage on a crowded server.
    let wave = Wave {
        ehp: (number(&boss["hp"]) + number(&boss["shield"])) * 0.02,
        ..Wave::default()
    };
    mode(
        "world_boss",
        "World Boss",
        Kind::WorldBoss,
        first_map(&d["map"]),
        12,
        d,
        vec![vec![wave]],
    );

    let d = &major["kristallon_apotheosis"];
    let (boss, combat) = (&d["boss"], &npc["combat"]);
    let wave = Wave {
        ehp: (number(&boss["hp"]) + number(&boss["shield"])) * 0.03,
        dps: number(&boss["damage"]) * 0.6 * number(&combat["npc_hit_chance"])
            / number(&combat["npc_attack_interval_sec"]),
        ..Wave::default()
    };
    mode(
        "apotheosis",
        "Kristallon Apotheosis",
        Kind::Apotheosis,
        first_map(&d["map"]),
        12,
        d,
        vec![vec![wave]],
    );

    let d = &labyrinth;
    let aliens = d["alien_spawns"].as_object();
    let group: Vec<Value> = aliens
        .into_iter()
        .flatten()
        .map(|(k, v)| json!([k, v["count"].as_f64().unwrap_or(5.0)]))
        .collect();
    let wave = read.wave(&json!([group]), 1.0, 1.0, &null);
    mode(
        "labyrinth",
        "Frozen Labyrinth",
        Kind::Labyrinth,
        first_map(&d["start"]),
        12,
        d,
        vec![vec![wave; 4]],
    );

    for m in &mut out {
        m.time_limit = match m.kind {
            Kind::Echoes | Kind::Mimesis => m.d["duration_sec"].as_f64(),
            Kind::Vortex => m.d["session_sec"].as_f64(),
            _ => None,
        };
    }
    Ok(out)
}

fn local(now: f64) -> NaiveDateTime {
    pytime::from_timestamp(now).unwrap_or_default()
}

fn stamp(now: f64, format: &str) -> String {
    local(now).format(format).to_string()
}

fn day(now: f64) -> String {
    stamp(now, "%Y-%m-%d")
}

fn hour(now: f64) -> String {
    stamp(now, "%Y-%m-%d %H")
}

/// Within one of the `["09:00", "09:30"]` windows?
fn within(windows: &Value, now: f64) -> bool {
    let t = stamp(now, "%H:%M");
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    list(windows)
        .iter()
        .any(|w| text(&w[0]) <= t && t < text(&w[1]))
}

impl Mode {
    fn event(&self) -> Option<&str> {
        self.d["event"].as_str().filter(|e| !e.is_empty())
    }

    pub fn is_open(&self, c: &Catalog, now: f64) -> bool {
        if self.event().is_some_and(|e| !c.calendar.is_active(e, now)) {
            return false;
        }
        let t = local(now);
        let in_hours = |all: &Value| list(all).iter().any(|h| *h == t.hour());
        match self.kind {
            Kind::EventGate => {
                let periods = &self.d["rule"]["period"];
                let md = stamp(now, "%m-%d");
                let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
                !truthy(periods)
                    || list(periods).iter().any(|p| {
                        let (a, b) = (text(&p[0]), text(&p[1]));
                        if a <= b {
                            a <= md && md <= b
                        } else {
                            md >= a || md <= b
                        }
                    })
            }
            Kind::Vortex => {
                let minutes = i64::from(t.hour() * 60 + t.minute());
                let length = self.d["session_sec"].as_i64().unwrap_or(0) / 60;
                list(&self.d["sessions"]).iter().any(|s| {
                    let (h, m) = s
                        .as_str()
                        .and_then(|s| s.split_once(':'))
                        .unwrap_or_default();
                    let part = |x: &str| x.parse::<i64>().unwrap_or(0);
                    (0..length).contains(&(minutes - part(h) * 60 - part(m)))
                })
            }
            Kind::Mimesis => in_hours(&self.d["hours"]),
            Kind::WorldBoss | Kind::Apotheosis => within(&self.d["windows"], now),
            // The hours are pairs, which no hour equals: OpenOrbit's bots never enter the labyrinth.
            Kind::Labyrinth => {
                let weekend = t.weekday().num_days_from_monday() >= 5;
                let all = &self.d[if weekend { "hours_weekend" } else { "hours" }];
                !truthy(all) || in_hours(all)
            }
            _ => true,
        }
    }
}

impl Bot {
    fn mode_state(&self, uid: &str) -> &Value {
        &self.k["modes"][uid]
    }

    /// Has it the ticket, or the uridium for it?
    fn can_get(&self, loot: &str, price: Option<f64>) -> bool {
        self.stock(loot) > 0 || self.ticket_price(loot, price).is_some()
    }

    /// The uridium for a ticket, when it is a small part of what it has.
    fn ticket_price(&self, loot: &str, price: Option<f64>) -> Option<f64> {
        let sold = self.catalog().price(loot, 0);
        let sold = sold.filter(|p| p.0 == Currency::Uridium).map(|p| p.1);
        let price = price.filter(|p| *p != 0.0).or(sold).filter(|p| *p != 0.0)?;
        let price = price * self.pack.rules.multiplier("shop_price", None);
        let spare = 3.0 + 3.0 * self.trait_of("frugality");
        (self.may("shop") && self.uridium() as f64 >= price * spare).then_some(price)
    }

    fn use_ticket(&mut self, loot: &str, price: Option<f64>) -> bool {
        if self.stock(loot) > 0 {
            self.stock_add(loot, -1);
            return true;
        }
        match self.ticket_price(loot, price) {
            Some(p) => self.pay(Currency::Uridium, p),
            None => false,
        }
    }

    /// `[[item, count or [least, most]], ...]`.
    pub(crate) fn give_rows(&mut self, rows: &Value) {
        for r in list(rows) {
            let n = lo_game::loot::amount(&r[1], &mut self.r);
            if n != 0 {
                self.give(r[0].as_str().unwrap_or_default(), n);
            }
        }
    }

    fn give_reward(&mut self, o: &Value) {
        let g = Gain::of(o);
        if g != Gain::default() {
            self.reward(Some("quest"), 1.0, g);
        }
        self.give_rows(&o["items"]);
        for r in list(&o["chance"]) {
            if self.r.random() < number(&r[2]) {
                self.give_rows(&json!([[r[0], r[1]]]));
            }
        }
        let one_of = list(&o["one_of"]);
        if !one_of.is_empty() {
            let weights: Vec<f64> = one_of
                .iter()
                .map(|r| r[2].as_f64().unwrap_or(1.0))
                .collect();
            let row = self.r.choices(one_of, &weights, 1).remove(0);
            self.give_rows(&json!([[row[0], row[1]]]));
        }
    }

    fn can_enter_mode(&self, m: &Mode, now: f64) -> bool {
        let (c, st) = (self.catalog(), self.mode_state(&m.uid));
        if self.level() < m.level {
            return false;
        }
        let since = now - number(&st["last"]);
        let has_or_sold = |loot: &str| self.stock(loot) > 0 || c.price(loot, 0).is_some();
        match m.kind {
            Kind::EventGate => {
                let rule = &m.d["rule"];
                let group = rule["group"].as_str().unwrap_or(&m.uid);
                let played = &self.mode_state(&format!("group_{group}"))["day"];
                rule.get("max_level")
                    // A null one stops OpenOrbit's bots: they never enter the last Invasion gates.
                    .is_none_or(|l| l.as_i64().is_some_and(|l| self.level() <= l))
                    && (!truthy(&rule["company"]) || rule["company"] == self.company())
                    && !(truthy(&rule["once"]) && truthy(&st["number"]))
                    && !(truthy(&rule["daily"]) && *played == day(now))
                    && !(truthy(&rule["yearly"]) && st["year"] == stamp(now, "%Y"))
                    && !(truthy(&rule["cooldown_sec"]) && since < number(&rule["cooldown_sec"]))
                    && (!truthy(&rule["quest"]) || self.k["quest"]["id"] == rule["quest"])
                    && rule["cpu"].as_str().is_none_or(has_or_sold)
            }
            Kind::Astral | Kind::BlackLight => has_or_sold(m.d["cpu"].as_str().unwrap_or_default()),
            // Now and then.
            Kind::Low => since > 6.0 * 3600.0,
            Kind::Vortex => st["session"] != hour(now),
            Kind::Mimesis => st["hour"] != hour(now),
            Kind::WorldBoss | Kind::Apotheosis => st["windowed"] != hour(now),
            Kind::Labyrinth => since > 3600.0,
            _ => true,
        }
    }

    /// The ticket of a mode, and its price when the data gives one.
    fn ticket(m: &Mode) -> Option<(&str, Option<f64>)> {
        let of = |ticket: &str, price: &str| Some((m.d[ticket].as_str()?, m.d[price].as_f64()));
        match m.kind {
            Kind::EventGate => Some((m.d["rule"]["cpu"].as_str()?, None)),
            Kind::Voyagers | Kind::Trinity => of("token", ""),
            Kind::Astral | Kind::BlackLight => of("cpu", ""),
            Kind::Echoes => of("ticket", "ticket_price"),
            Kind::Mimesis => of("key", "key_uridium"),
            _ => None,
        }
    }

    fn free_today(&self, m: &Mode, now: f64) -> bool {
        matches!(m.kind, Kind::Voyagers | Kind::Trinity)
            && self.mode_state(&m.uid)["free"] != day(now)
    }

    fn can_afford(&self, m: &Mode, now: f64) -> bool {
        self.free_today(m, now) || Bot::ticket(m).is_none_or(|(loot, p)| self.can_get(loot, p))
    }

    /// Pays the entry.
    pub fn enter_mode(&mut self, m: &Mode, now: f64) -> bool {
        if self.free_today(m, now) {
            self.k["modes"][&m.uid]["free"] = json!(day(now));
            return true;
        }
        Bot::ticket(m).is_none_or(|(loot, p)| self.use_ticket(loot, p))
    }

    /// The difficulty of Voyagers' Ascent: the one after those won with three stars.
    fn voyagers_difficulty(&self, m: &Mode) -> usize {
        let stars = &self.mode_state(&m.uid)["star"];
        let mut d = 0;
        while d + 1 < m.waves.len() && stars[d.to_string()].as_i64().unwrap_or(0) >= 3 {
            d += 1;
        }
        d
    }

    fn trinity_difficulty(&self, m: &Mode) -> i64 {
        ((m.waves.len() / 2) as i64 - 1).min((self.level() / 6 - 1).max(0))
    }

    fn echoes_level(&self, m: &Mode) -> usize {
        let cleared = self.mode_state(&m.uid)["cleared"].as_u64().unwrap_or(0);
        (cleared as usize).min(m.waves.len().saturating_sub(1))
    }

    fn mode_waves(&mut self, m: &Mode) -> Vec<Wave> {
        let row = match m.kind {
            Kind::Voyagers => self.voyagers_difficulty(m),
            Kind::Trinity => {
                let today = local(self.now()).weekday().num_days_from_monday();
                let mut days = m.d["days"].as_object().into_iter().flatten();
                let open = days.find(|(_, d)| list(d).iter().any(|x| *x == today));
                let second = open.is_some_and(|(a, _)| a != "1");
                self.trinity_difficulty(m) as usize * 2 + usize::from(second)
            }
            Kind::Echoes => self.echoes_level(m),
            Kind::Astral => {
                return m.waves.iter().map(|sets| *self.r.choice(sets)).collect();
            }
            _ => 0,
        };
        m.waves.get(row).cloned().unwrap_or_default()
    }

    /// How far it would get.
    fn estimate_mode(&mut self, m: &Mode, waves: &[Wave]) -> Run {
        let v = self.value();
        let dps = (v.dps * self.best_multiplier() * 1.15).max(1.0);
        let mut out = Run {
            total: waves.len(),
            ..Run::default()
        };
        let mut deaths = 0.0;
        for w in waves {
            let t = w.ehp / dps;
            if m.time_limit
                .is_some_and(|l| l != 0.0 && out.duration + t > l)
            {
                break;
            }
            deaths += t * w.dps / (v.ehp * 3.0).max(1.0);
            if deaths >= m.lives {
                break;
            }
            out.duration += t;
            out.reached += 1;
            out.reward.sum(&w.reward);
        }
        out
    }

    /// Roughly the credits an hour of a mode; nothing for one it does not get halfway through.
    fn mode_worth(&mut self, m: &Mode) -> f64 {
        let waves = self.mode_waves(m);
        let run = self.estimate_mode(m, &waves);
        let (reached, total) = (run.reached as f64, run.total as f64);
        let gives_on_the_way = matches!(m.kind, Kind::Trinity | Kind::Voyagers);
        if run.reached == 0 || !gives_on_the_way && reached < total * 0.5 {
            return 0.0;
        }
        let g = run.reward;
        let v = g.credits + g.uridium * 100.0 + g.ep * 0.3 + g.honor * 3.0;
        (v + 200_000.0 * reached / total) / run.duration.max(600.0) * 3600.0
    }

    /// The best mode it can enter now, by its place in the catalog.
    pub fn best_mode(&mut self, now: f64) -> Option<usize> {
        if !self.may("modes") {
            return None;
        }
        let catalog = self.pack.catalog.clone();
        let open: Vec<usize> = (0..catalog.modes.len())
            .filter(|i| {
                let m = &catalog.modes[*i];
                m.is_open(&catalog, now)
                    && self.can_enter_mode(m, now)
                    && self.can_afford(m, now)
                    && self.mode_worth(m) > 0.0
            })
            .collect();
        let worth: Vec<f64> = open
            .iter()
            .map(|i| self.mode_worth(&catalog.modes[*i]))
            .collect();
        best_index(&worth, |w| *w).map(|i| open[i])
    }

    /// The run itself, with some luck.
    pub fn run_mode(&mut self, m: &Mode) -> Run {
        let waves = self.mode_waves(m);
        let mut run = self.estimate_mode(m, &waves);
        if run.reached < run.total && self.r.random() < 0.3 {
            run.reached += 1;
        }
        run.duration = run.duration * self.r.uniform(1.1, 1.5) + 90.0;
        run
    }

    /// The end of a run: what its aliens paid, the mode's reward, and its record.
    pub fn settle_mode(&mut self, m: &Mode, run: &Run) {
        self.reward(Some("npc"), self.speed(), run.reward);
        self.mode_reward(m, run);
        self.mode_played(m, run.reached as i64);
        self.count("mode_run", 1);
        let progress = format!("{}/{}", run.reached, run.total);
        self.event("mode_done", json!({"mod": m.name, "progress": progress}));
    }

    fn mode_reward(&mut self, m: &Mode, run: &Run) {
        let now = self.now();
        let (uid, d) = (m.uid.as_str(), &m.d);
        let reached = run.reached as i64;
        let won = run.reached >= run.total;
        let in_row = |table: &Value| {
            let mut rows = list(table).iter();
            rows.find(|r| {
                r["min_value"].as_i64().unwrap_or(0) <= reached
                    && reached <= r["max_count"].as_i64().unwrap_or(i64::MAX)
            })
            .cloned()
        };
        let whole = |v: &Value| number(v) as i64;
        match m.kind {
            Kind::EventGate if won => self.give_reward(&d["reward"]),
            Kind::Voyagers if won => {
                let sec = &d["star_sec"];
                let star = match run.duration {
                    t if t <= number(&sec[0]) => 3,
                    t if t <= number(&sec[1]) => 2,
                    _ => 1,
                };
                let row = self.voyagers_difficulty(m);
                let key = row.to_string();
                let had = self.mode_state(uid)["star"][&key].as_i64().unwrap_or(0);
                self.k["modes"][uid]["star"][&key] = json!(had.max(star));
                self.give_rows(&d["difficulties"][row]["rewards"][star.to_string()]);
            }
            Kind::Trinity => {
                // Every five waves.
                let n = reached / 5;
                if n > 0 {
                    let difficulty = self.trinity_difficulty(m) + 1;
                    self.give_rows(&json!([[d["qp"], n], [d["xy"], n * 10 * difficulty]]));
                }
            }
            Kind::Astral => {
                if let Some(r) = in_row(&d["reward"]) {
                    self.give_rows(&json!([
                        ["resource_collectable_astralite", whole(&r["astralite"])],
                        ["resource_collectable_salvage-core", whole(&r["salvage"])],
                        ["resource_booty-key-astral", whole(&r["key"])],
                    ]));
                }
            }
            Kind::BlackLight => {
                let last = list(&d["death_reward"]).last();
                let beyond = last.filter(|r| reached > r["max_count"].as_i64().unwrap_or(i64::MAX));
                if let Some(r) = in_row(&d["death_reward"]).or_else(|| beyond.cloned()) {
                    let shards = whole(&r["part"]);
                    self.give_rows(&json!([["resource_collectable_blacklight-shard", shards]]));
                }
            }
            Kind::Echoes if won => {
                let i = self.echoes_level(m);
                let s = &d["levels"][i];
                let cleared = self.mode_state(uid)["cleared"].as_u64().unwrap_or(0);
                if cleared as usize <= i {
                    self.give_rows(&s["first"]);
                    self.k["modes"][uid]["cleared"] = json!(i + 1);
                }
                let level = whole(&s["level"]);
                if s["type"] == "boss" {
                    self.echo_chest(level);
                }
                let again = &d["repeat"];
                let of = |a: &str, b: &str| whole(&again[a]) + whole(&again[b]) * level;
                self.give_rows(&json!([
                    ["currency_uridium", of("uridium_base", "uridium_level")],
                    ["ammunition_laser_ucb-100", of("ucb_base", "ucb_level")],
                ]));
            }
            Kind::Vortex => {
                let week = stamp(now, "%Y-%W");
                let st = &mut self.k["modes"][uid];
                st["session"] = json!(hour(now));
                if st["week"] != week {
                    st["week"] = json!(week);
                    st["coin"] = json!(0);
                }
                let had = st["coin"].as_i64().unwrap_or(0);
                // It collects a part of the boxes, then leaves.
                let coins = reached as f64 * number(&d["wave_box"]) * number(&d["box_sc"]) * 0.4;
                let coins = (coins as i64).min(whole(&d["weekly_limit"]) - had);
                if coins > 0 {
                    st["coin"] = json!(had + coins);
                    self.give(d["currency"].as_str().unwrap_or_default(), coins);
                }
            }
            Kind::Mimesis => {
                self.k["modes"][uid]["hour"] = json!(hour(now));
                let bonus = if won { whole(&d["arrival_bonus"]) } else { 0 };
                let points = reached * whole(&d["waypoint_points"]) + bonus;
                let mut tiers = list(&d["trip_tiers"]).iter().rev();
                if let Some(r) = tiers.find(|r| points >= whole(&r["from_"])) {
                    self.give_rows(&r["rewards"]);
                }
            }
            Kind::WorldBoss => {
                self.k["modes"][uid]["windowed"] = json!(hour(now));
                let tiers = list(&d["tier"]);
                if reached > 0 && !tiers.is_empty() {
                    let i = (self.value().power / 25.0).floor() as usize;
                    self.give_rows(&tiers[i.min(tiers.len() - 1)]["rewards"]);
                }
            }
            Kind::Apotheosis => {
                self.k["modes"][uid]["windowed"] = json!(hour(now));
                let rows = list(&d["participation"]);
                if !rows.is_empty() {
                    let i = (self.value().power / 30.0) as usize;
                    self.give_rows(&rows[i.min(rows.len() - 1)]);
                }
            }
            Kind::Labyrinth => {
                let aliens = d["alien_spawns"].as_object().into_iter().flatten();
                let keys: f64 = aliens
                    .map(|(_, a)| number(&a["key"]) * a["count"].as_f64().unwrap_or(5.0) * 0.3)
                    .sum();
                let n = (keys * reached as f64) as i64;
                self.give_rows(&json!([["resource_key_labyrinth", n]]));
            }
            _ => {}
        }
    }

    /// The limits of the next entries.
    fn mode_played(&mut self, m: &Mode, reached: i64) {
        let now = self.now();
        let times = self.mode_state(&m.uid)["number"].as_i64().unwrap_or(0);
        let st = &mut self.k["modes"][&m.uid];
        st["last"] = json!(now);
        st["day"] = json!(day(now));
        st["number"] = json!(times + 1);
        match m.kind {
            Kind::EventGate => {
                let rule = &m.d["rule"];
                if truthy(&rule["yearly"]) {
                    st["year"] = json!(stamp(now, "%Y"));
                }
                if truthy(&rule["daily"]) {
                    let group = rule["group"].as_str().unwrap_or(&m.uid);
                    self.k["modes"][format!("group_{group}")]["day"] = json!(day(now));
                }
            }
            Kind::Astral | Kind::BlackLight => {
                if let Some(st) = st.as_object_mut() {
                    monthly_rankings::record_bot(st, &m.uid, reached, now);
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ what runs by itself
    /// The Dispatch: what the last collector brings, and the next one.
    pub fn use_dispatch(&mut self, now: f64) {
        if !self.may("modes") || self.level() < 10 {
            return;
        }
        let catalog = self.pack.catalog.clone();
        let d = &catalog.dispatch;
        let st = self.mode_state("dispatch");
        let end = number(&st["end_time"]);
        if end != 0.0 && now < end {
            return;
        }
        if end != 0.0 {
            let t = &d["collectors"][st["type"].as_str().unwrap_or_default()];
            let all = list(&d["rewards"][t["code"].as_str().unwrap_or_default()]);
            let tier = t["tier"].as_f64().unwrap_or(1.0) - 1.0;
            let mut more = 1.0 + tier * d["tier_increase"].as_f64().unwrap_or(0.5);
            if catalog.calendar.is_active("dispatch_day", now) {
                more *= d["dispatch_day_multiplier"].as_f64().unwrap_or(2.0);
            }
            let n = d["reward_count"].as_u64().unwrap_or(0) as usize;
            for loot in self.r.sample(all, n.min(all.len())) {
                let n = d["base_count"][loot.as_str().unwrap_or_default()].as_f64();
                let n = n.unwrap_or(1.0);
                let single = list(&d["single"]).contains(&loot);
                let n = if single { n } else { n * more };
                self.give_rows(&json!([[loot, n as i64]]));
            }
            if let Some(st) = self.k["modes"]["dispatch"].as_object_mut() {
                st.shift_remove("end_time");
            }
            self.count("dispatch", 1);
        }
        let spare = 3.0 + 3.0 * self.trait_of("frugality");
        let in_uridium = |p: &str| p == "currency_uridium";
        let fits = |t: &Value| {
            let mut fee = t["fee"].as_object().into_iter().flatten();
            fee.all(|(p, n)| {
                let has = if in_uridium(p) {
                    self.uridium()
                } else {
                    self.credits()
                };
                has as f64 > number(n) * spare
            })
        };
        let all = d["collectors"].as_object().into_iter().flatten();
        let best = best_by(all.filter(|(_, t)| fits(t)), |(_, t)| {
            t["tier"].as_f64().unwrap_or(1.0)
        });
        let Some((key, t)) = best else { return };
        for (p, n) in t["fee"].as_object().into_iter().flatten() {
            let credits = p == "currency_credits";
            let currency = if credits {
                Currency::Credits
            } else {
                Currency::Uridium
            };
            self.pay(currency, number(n));
        }
        let end = now + number(&t["duration_sec"]);
        self.k["modes"]["dispatch"]["type"] = json!(key);
        self.k["modes"]["dispatch"]["end_time"] = json!(end);
    }

    /// The Galaxy Trek's keys of the day. OpenOrbit's bots look for their rewards under names its data does not use: they win nothing.
    pub fn use_galaxy_trek(&mut self, now: f64) {
        let catalog = self.pack.catalog.clone();
        if !self.may("modes") || !catalog.calendar.is_active("galaxy_trek", now) {
            return;
        }
        if self.mode_state("galaxy_trek")["day"] == day(now) {
            return;
        }
        self.k["modes"]["galaxy_trek"]["day"] = json!(day(now));
        let g = &catalog.trek;
        let rows = list(&g["events"]);
        let times = g["daily"].as_i64().unwrap_or(10) / g["cost"].as_i64().unwrap_or(1).max(1);
        for _ in 0..times {
            if rows.is_empty() {
                break;
            }
            let r = self.r.choice(rows);
            let named = ["rewards", "items"].into_iter().map(|k| &r[k]);
            let rewards = named.into_iter().find(|v| truthy(v)).cloned();
            self.give_rows(&rewards.unwrap_or(Value::Null));
        }
        self.count("galaxy_trek", 1);
    }
}
