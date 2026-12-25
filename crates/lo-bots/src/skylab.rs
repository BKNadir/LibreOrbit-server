//! The bots' Skylab (`bot/skylab.py`): the player's tables and rules, worked out when the bot needs it. `k.skylab` = `{mod: {module: level},
//! storage: {ore: count}, last, build: [module, end], transport}`.

use crate::bot::Bot;
use crate::catalog::{Catalog, Currency};
use crate::gear::list;
use crate::number;
use serde_json::{Value, json};

/// The order the modules get their energy in, and are upgraded.
const ORDER: [&str; 8] = [
    "PROMETIUM_COLLECTOR",
    "ENDURIUM_COLLECTOR",
    "TERBIUM_COLLECTOR",
    "PROMETID_REFINERY",
    "DURANIUM_REFINERY",
    XENO,
    "PROMERIUM_REFINERY",
    "SEPROM_REFINERY",
];
const REFINERIES: [&str; 4] = [
    "PROMETID_REFINERY",
    "DURANIUM_REFINERY",
    "PROMERIUM_REFINERY",
    "SEPROM_REFINERY",
];
const XENO: &str = "XENO_MODULE";
const BASE: &str = "BASE_MODULE";
const SOLAR: &str = "SOLAR_MODULE";
const STORAGE: &str = "STORAGE_MODULE";
/// Prometium, Endurium, Terbium: what an upgrade takes.
const RESOURCES: [&str; 3] = ["1", "2", "3"];
/// The ores the ship takes first.
const VALUABLE: [&str; 8] = ["14", "13", "4", "11", "12", "3", "2", "1"];
const STEP_SEC: f64 = 1800.0;
const DAY: f64 = 86400.0;

/// A Skylab with the game's tables.
struct Lab<'a> {
    tables: &'a Value,
    st: &'a mut Value,
}

impl Lab<'_> {
    fn row(&self, level: i64) -> &Value {
        let rows = list(&self.tables["levels"]);
        &rows[level.clamp(1, rows.len() as i64) as usize - 1]
    }

    fn level(&self, m: &str) -> i64 {
        self.st["mod"][m].as_i64().unwrap_or(0)
    }

    fn stored(&self, ore: &str) -> f64 {
        number(&self.st["storage"][ore])
    }

    fn energy(&self, m: &str) -> f64 {
        match self.level(m) {
            level if level > 0 && m != SOLAR => number(&self.row(level)["energy"]),
            _ => 0.0,
        }
    }

    fn solar(&self) -> f64 {
        number(&self.row(self.level(SOLAR))["solar"])
    }

    /// The modules there is energy for.
    fn running(&self) -> Vec<&'static str> {
        let solar = self.solar();
        let mut spent = self.energy(BASE) + self.energy(STORAGE);
        let mut out = Vec::new();
        for m in ORDER {
            let e = self.energy(m);
            if self.level(m) > 0 && spent + e <= solar {
                out.push(m);
                spent += e;
            }
        }
        out
    }

    fn capacity(&self, ore: &str) -> f64 {
        let column = self.tables["ores"][ore][1].as_str().unwrap_or_default();
        number(&self.row(self.level(STORAGE))["storage"][column])
    }

    /// What a module makes in an hour.
    fn production(&self, m: &str) -> f64 {
        let level = self.level(m);
        let column = if self.tables["collectors"].get(m).is_some() {
            Some("raw")
        } else if m == XENO {
            self.tables["xeno"]["column"].as_str()
        } else {
            self.tables["refineries"][m][2].as_str()
        };
        match column {
            Some(c) if level > 0 => number(&self.row(level)["production"][c]),
            _ => 0.0,
        }
    }

    fn put(&mut self, ore: &str, n: f64) {
        let v = (self.stored(ore) + n).min(self.capacity(ore));
        self.st["storage"][ore] = json!(v);
    }

    fn produce(&mut self, hours: f64, multiplier: f64) {
        let tables = self.tables;
        let on = self.running();
        for (m, ore) in tables["collectors"].as_object().into_iter().flatten() {
            if on.contains(&m.as_str()) {
                let n = self.production(m) * hours * multiplier;
                self.put(ore.as_str().unwrap_or_default(), n);
            }
        }
        if on.contains(&XENO) {
            let n = self.production(XENO) * hours * multiplier;
            self.put(tables["xeno"]["ore"].as_str().unwrap_or_default(), n);
        }
        for m in REFINERIES.into_iter().filter(|m| on.contains(m)) {
            let rule = &tables["refineries"][m];
            let product = rule[0].as_str().unwrap_or_default();
            let parts = || rule[1].as_object().into_iter().flatten();
            let room = self.capacity(product) - self.stored(product);
            let n = parts()
                .map(|(o, k)| self.stored(o) / number(k))
                .fold(self.production(m) * hours * multiplier, f64::min)
                .min(room);
            if n <= 0.0 {
                continue;
            }
            for (o, k) in parts() {
                let left = (self.stored(o) - n * number(k)).max(0.0);
                self.st["storage"][o] = json!(left);
            }
            self.put(product, n);
        }
    }

    fn cost(&self, m: &str) -> Option<&Value> {
        let info = &self.tables["modules"][m];
        let level = self.level(m);
        let group = info["group"].as_str()?;
        if level >= info["maximum"].as_i64().unwrap_or(0) {
            return None;
        }
        self.tables["costs"][group].get(level as usize)
    }

    fn upgradable(&self, m: &str) -> bool {
        self.cost(m).is_some()
            && self.st["build"].is_null()
            && (m == BASE || self.level(m) < self.level(BASE))
            && (m != "PROMERIUM_REFINERY" || self.level(m) < self.level(XENO))
    }

    /// The player's order: energy, storage, the base, then the lowest module.
    fn next_up(&self) -> Option<&'static str> {
        let modules = self.st["mod"].as_object().into_iter().flatten();
        let need: f64 = modules.map(|(m, _)| self.energy(m)).sum();
        if need > self.solar() * 0.9 && self.upgradable(SOLAR) {
            return Some(SOLAR);
        }
        let mut stored = self.st["storage"].as_object().into_iter().flatten();
        let full = stored.any(|(o, n)| number(n) > 0.9 * self.capacity(o));
        if full && self.upgradable(STORAGE) {
            return Some(STORAGE);
        }
        let later = |m: &str| REFINERIES.contains(&m) || m == XENO;
        let lowest = ORDER
            .into_iter()
            .filter(|m| self.upgradable(m))
            .min_by_key(|m| self.level(m) + if later(m) { 2 } else { 0 });
        let base = self.upgradable(BASE).then_some(BASE);
        match lowest {
            Some(m) if self.level(m) < self.level(BASE) => Some(m),
            m => base.or(m),
        }
    }
}

fn start(c: &Catalog, now: f64) -> Value {
    let s = &c.skylab["start"];
    let mut out = json!({"mod": {}, "storage": {}, "last": now, "build": null, "transport": now});
    for (m, v) in s["modules"].as_object().into_iter().flatten() {
        out["mod"][m] = v[0].clone();
    }
    for (o, n) in s["storage"].as_object().into_iter().flatten() {
        out["storage"][o] = json!(number(n));
    }
    out
}

impl Bot {
    /// What was made since the last time, a day at most, and the finished upgrades.
    pub fn advance_skylab(&mut self, now: f64) {
        let catalog = self.pack.catalog.clone();
        if !self.k["skylab"].is_object() {
            self.k["skylab"] = start(&catalog, now);
        }
        let multiplier = self.pack.rules.multiplier("skylab_production", None);
        let mut lab = Lab {
            tables: &catalog.skylab,
            st: &mut self.k["skylab"],
        };
        let mut t = number(&lab.st["last"]).max(now - DAY);
        let mut done = Vec::new();
        while t < now {
            let end = lab.st["build"][1].as_f64();
            let next = now
                .min(t + STEP_SEC)
                .min(end.filter(|e| *e > t).unwrap_or(now));
            lab.produce((next - t) / 3600.0, multiplier);
            t = next;
            if end.is_some_and(|e| e <= t) {
                let m = lab.st["build"][0].as_str().unwrap_or_default().to_string();
                let level = lab.level(&m) + 1;
                lab.st["mod"][&m] = json!(level);
                lab.st["build"] = Value::Null;
                done.push(json!({"module": m, "level": level}));
            }
        }
        lab.st["last"] = json!(now);
        for fields in done {
            self.event("skylab", fields);
        }
    }

    /// Starts the next upgrade when its price is a small part of the credits and the ores are there.
    pub fn invest_skylab(&mut self, now: f64) {
        if !self.may("skylab") || self.level() < 3 {
            return;
        }
        if self.r.random() > self.interest("skylab") {
            return;
        }
        self.advance_skylab(now);
        let catalog = self.pack.catalog.clone();
        let lab = Lab {
            tables: &catalog.skylab,
            st: &mut self.k["skylab"],
        };
        let Some(m) = lab.next_up() else { return };
        let Some(cost) = lab.cost(m).cloned() else {
            return;
        };
        let source = number(&cost["source"]);
        let enough = RESOURCES.iter().all(|o| lab.stored(o) >= source);
        let credits =
            number(&cost["credits"]) * self.pack.rules.multiplier("service_price", Some("skylab"));
        let budget = 2.5 - self.trait_of("frugality") - 0.5 * self.trait_of("patience");
        if (self.credits() as f64) < credits * budget
            || !enough
            || !self.pay(Currency::Credits, credits)
        {
            return;
        }
        let st = &mut self.k["skylab"];
        for o in RESOURCES {
            st["storage"][o] = json!(number(&st["storage"][o]) - source);
        }
        st["build"] = json!([m, now + number(&cost["duration_sec"])]);
        self.count("skylab_upgrade", 1);
    }

    /// At a station: the ores the transport had time for come to the ship.
    pub fn skylab_carry(&mut self, now: f64, most: i64) {
        if !self.may("skylab") {
            return;
        }
        self.advance_skylab(now);
        let catalog = self.pack.catalog.clone();
        let unit = number(&catalog.skylab["transport"]["unit_sec"]);
        let st = &mut self.k["skylab"];
        let since = st["transport"].as_f64().unwrap_or(now);
        let mut left = (most as f64).min((now - since) / unit);
        st["transport"] = json!(now);
        let mut ores: Vec<String> = st["storage"]
            .as_object()
            .map(|all| all.keys().cloned().collect())
            .unwrap_or_default();
        ores.sort_by_key(|o| {
            let at = VALUABLE.iter().position(|v| v == o);
            at.unwrap_or(9)
        });
        let mut total = 0;
        for ore in ores {
            let st = &mut self.k["skylab"]["storage"][&ore];
            let n = left.min(number(st)) as i64;
            if n <= 0 {
                continue;
            }
            *st = json!(number(st) - n as f64);
            left -= n as f64;
            let kind = catalog.skylab["ores"][&ore][2].as_i64().unwrap_or(0);
            let has = self.cargo(kind);
            self.k["cargo"][kind.to_string()] = json!(has + n);
            total += n;
        }
        if total > 0 {
            self.count("skylab_transport", total);
        }
    }
}
