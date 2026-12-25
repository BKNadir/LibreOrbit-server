//! The event gates' rules (`event_gate.EventGates`): a gate's record, entering, the order of the waves, the end, event points and the
//! Gauntlet of Plutus window. The waves are `gate_run`'s, the entry portals `event_portals`'.

use crate::event_calendar::EventCalendar;
use crate::event_portals::{EventPortals, PORTAL_BASE, center};
use crate::kill::Amounts;
use crate::map_links::MapLinks;
use crate::rankings::Rankings;
use lo_core::pyrandom::Random;
use lo_core::settings::{Settings, truthy};
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// The window's line: finished today, open, running.
const DONE: i64 = 1;
const OPEN: i64 = 2;
const RUNNING: i64 = 3;
/// `rankings.PLUTUS`.
const RANKS: i64 = 2;

type Msg = crate::bundles::Msg;

fn i(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

pub fn npc_type(key: &str, wave: i64, i: usize) -> String {
    format!("eg_{key}_{wave}_{i}")
}

/// `fmt_time`.
pub fn fmt_time(sec: i64) -> String {
    let (m, s) = (sec / 60, sec % 60);
    if m >= 60 {
        format!("{}:{:02}:{s:02}", m / 60, m % 60)
    } else {
        format!("{m}:{s:02}")
    }
}

/// `time_score`: no points over an hour.
pub fn time_score(sec: i64) -> i64 {
    ((1000.0 * (3600 - sec) as f64 / 3600.0).round_ties_even() as i64).max(0)
}

pub(crate) fn kind(a: &Value, key: Option<&str>, aggressive: bool) -> Value {
    let mut d = json!({
        "name": a["display_name"], "model": match &a["type"] {
            Value::String(s) => json!(s),
            v => json!(v.to_string()),
        },
        "hp": a["hp"], "shield": a["shield"], "damage": a["damage"], "speed": a["speed"],
        "aggressive": a.get("aggressive").cloned().unwrap_or(json!(aggressive)), "reward": a["reward"],
        "cargo": a.get("cargo").cloned().unwrap_or(json!({})), "npc_id": a["npc_id"],
    });
    if let Some(key) = key {
        d["gate"] = json!(key);
    }
    for k in [
        "box",
        "behavior",
        "key",
        "drop",
        "renew_sec",
        "points",
        "extra_reward",
        "cpu_increase",
        "radioactive",
        "range",
        "hit",
        "shield_absorb",
        "fugitive",
        "empower",
    ] {
        if truthy(&a[k]) {
            d[k] = a[k].clone();
        }
    }
    d
}

impl EventPortals {
    pub fn gate(&self, key: &str) -> &Value {
        &self.gates[key]
    }

    fn keys(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.gates.as_object().into_iter().flatten()
    }

    /// The event gate played on this map.
    pub fn on_map(&self, map_id: i64) -> Option<&str> {
        let here = |g: &Value| list(&g["maps"]).iter().any(|m| *m == map_id);
        // a dictionary by map keeps the last gate
        self.keys()
            .filter(|(_, g)| here(g))
            .last()
            .map(|(k, _)| k.as_str())
    }

    /// Trial of Terrors: the flashlight.
    pub fn is_dark(&self, map_id: i64) -> bool {
        self.keys()
            .any(|(_, g)| truthy(&g["dark"]) && list(&g["maps"]).iter().any(|m| *m == map_id))
    }

    /// The gate a CPU opens.
    pub fn of_cpu(&self, item: &str) -> Option<&str> {
        self.keys()
            .find(|(_, g)| g["rule"]["cpu"] == item)
            .map(|(k, _)| k.as_str())
    }

    /// `register_npcs`: the waves' aliens and the helpers they call.
    pub fn register(&self, types: &mut Map<String, Value>) {
        for (key, g) in self.keys() {
            let mut add = |tip: String, a: &Value| {
                let mut d = kind(a, Some(key), true);
                if d.get("shield_absorb").is_none() {
                    d["shield_absorb"] = json!(crate::gates::GATE_ABSORB);
                }
                types.insert(tip, d);
            };
            for (n, w) in list(&g["waves"]).iter().enumerate() {
                for (k, a) in list(&w["alien_spawns"]).iter().enumerate() {
                    add(npc_type(key, n as i64, k), a);
                }
            }
            for (name, a) in g["extra_kinds"].as_object().into_iter().flatten() {
                add(format!("eg_{key}_ek_{name}"), a);
            }
        }
    }

    // ------------------------------------------------------------ the record
    /// The gate's record, made on the first look.
    pub fn record<'a>(&self, p: &'a mut Profile, key: &str) -> &'a mut Value {
        if !p.d["event_gates"].is_object() {
            p.d["event_gates"] = json!({});
        }
        let hp = self.gates[key]["hp"].clone();
        let all = p.d["event_gates"].as_object_mut().expect("made above");
        all.entry(key)
            .or_insert_with(|| json!({"ready": false, "wave": 0, "hp": hp, "done": 0}))
    }

    /// The gates that share a rule (Gauntlet of Plutus: Easy and Normal).
    fn group(&self, key: &str) -> Vec<&str> {
        let of = |k: &str| {
            self.gates[k]["rule"]["group"]
                .as_str()
                .unwrap_or(k)
                .to_string()
        };
        let mine = of(key);
        self.keys()
            .map(|(k, _)| k.as_str())
            .filter(|k| of(k) == mine)
            .collect()
    }

    /// `running`, as Python asks it: an unfinished run of an ended event, or of an earlier day, is closed.
    pub fn close_stale(
        &self,
        p: &mut Profile,
        cal: &EventCalendar,
        key: &str,
        now: f64,
        log: &dyn Fn(&str),
    ) -> bool {
        if !truthy(&self.record(p, key)["ready"]) {
            return false;
        }
        if self.running(key, p, cal, now) {
            return true;
        }
        let last = self.record(p, key)["last_end"].as_f64().unwrap_or(0.0);
        self.end(p, key, last);
        log(&format!(
            "   {}: the unfinished run of an ended event (or an earlier day) is closed",
            self.gates[key]["name"].as_str().unwrap_or("")
        ));
        false
    }

    /// The records of the gates entered on this map, before their portals are asked for.
    pub fn settle(
        &self,
        links: &MapLinks,
        p: &mut Profile,
        cal: &EventCalendar,
        map_id: i64,
        now: f64,
        log: &dyn Fn(&str),
    ) {
        let mut keys: Vec<String> = self.keys().map(|(k, _)| k.clone()).collect();
        keys.sort();
        for key in keys {
            let g = &self.gates[&key];
            let entry = g["entry"].as_str().unwrap_or("X-1");
            if !truthy(&g["rule"]["windowed"]) && self.is_here(entry, links, p, map_id) {
                self.close_stale(p, cal, &key, now, log);
            }
        }
    }

    /// `reset_passed`: a daily gate's run of an earlier day.
    pub fn reset_passed(&self, p: &Profile, key: &str, now: f64) -> bool {
        let st = &p.d["event_gates"][key];
        truthy(&self.gates[key]["rule"]["daily"])
            && truthy(&st["ready"])
            && st["last_day"]
                .as_str()
                .is_some_and(|d| d != Self::today(now))
    }

    pub fn order(&self, p: &Profile, key: &str) -> Vec<i64> {
        match p.d["event_gates"][key]["order"].as_array() {
            Some(a) if !a.is_empty() => a.iter().map(i).collect(),
            _ => (0..list(&self.gates[key]["waves"]).len() as i64).collect(),
        }
    }

    /// `enter`: a gate that is not running is set up (lives, the waves' order, the time).
    #[allow(clippy::too_many_arguments)]
    pub fn enter(
        &self,
        p: &mut Profile,
        rng: &mut Random,
        cal: &EventCalendar,
        settings: &Settings,
        key: &str,
        now: f64,
        log: &dyn Fn(&str),
    ) {
        if self.close_stale(p, cal, key, now, log) {
            return;
        }
        let g = &self.gates[key];
        let waves = list(&g["waves"]);
        // one of the waves that exclude each other
        let mut options: Vec<(&str, Vec<usize>)> = Vec::new();
        for (n, w) in waves.iter().enumerate() {
            if let Some(o) = w["option"].as_str().filter(|o| !o.is_empty()) {
                match options.iter_mut().find(|x| x.0 == o) {
                    Some(x) => x.1.push(n),
                    None => options.push((o, vec![n])),
                }
            }
        }
        let picked: Vec<(&str, usize)> =
            options.iter().map(|(o, v)| (*o, *rng.choice(v))).collect();
        let mut order: Vec<usize> = (0..waves.len())
            .filter(|n| {
                let o = waves[*n]["option"].as_str().filter(|o| !o.is_empty());
                o.is_none_or(|o| picked.contains(&(o, *n)))
            })
            .collect();
        if truthy(&g["rule"]["random"]) {
            let mut by_map: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
            for n in order {
                by_map.entry(i(&waves[n]["map"])).or_default().push(n);
            }
            let mut maps: Vec<i64> = by_map.keys().copied().collect();
            maps.sort_by_key(|m| by_map[m].iter().min().copied());
            if truthy(&g["rule"]["portals"])
                && let Some(last) = maps.pop()
            {
                rng.shuffle(&mut maps);
                maps.push(last);
            }
            order = Vec::new();
            for m in maps {
                let (fixed, mut rest): (Vec<usize>, Vec<usize>) = by_map[&m]
                    .iter()
                    .partition(|n| truthy(&waves[**n]["fixed"]));
                rng.shuffle(&mut rest);
                order.extend(rest);
                order.extend(fixed);
            }
        }
        let today = Self::today(now);
        let event = g["event"].as_str();
        let period = event.and_then(|e| cal.period(e, now)).map(|(s, _)| s);
        let hp = settings.count("gate_lives", i(&g["hp"]), None);
        let st = self.record(p, key);
        for (k, v) in [
            ("ready", json!(true)),
            ("wave", json!(0)),
            ("hp", json!(hp)),
            ("order", json!(order)),
            ("start", json!(now)),
            ("last_day", json!(today)),
            ("last_year", json!(&today[..4])),
            ("period", json!(period)),
        ] {
            st[k] = v;
        }
        p.mark_dirty();
        log(&format!(
            "   {} set up ({} waves, {hp} lives)",
            g["name"].as_str().unwrap_or(""),
            order.len()
        ));
    }

    /// `end`: the gate closes; the cooldown starts.
    pub fn end(&self, p: &mut Profile, key: &str, now: f64) {
        let hp = self.gates[key]["hp"].clone();
        let st = self.record(p, key);
        for (k, v) in [
            ("ready", json!(false)),
            ("wave", json!(0)),
            ("hp", hp),
            ("last_end", json!(now)),
        ] {
            st[k] = v;
        }
        if let Some(st) = st.as_object_mut() {
            for k in ["order", "cpu_increase", "cleared"] {
                st.shift_remove(k);
            }
        }
        p.mark_dirty();
    }

    // ------------------------------------------------------------ portals
    pub fn exit_portal(
        &self,
        links: &MapLinks,
        key: &str,
        map_id: i64,
        home: i64,
        side: bool,
    ) -> Value {
        let (w, h) = links.map_size(map_id);
        let x = if side { w / 2 - 1500 } else { w / 2 };
        json!({"gateId": PORTAL_BASE + 50 + i(&self.gates[key]["uid"]), "x": x, "y": h / 2, "target": home,
               "designId": 1, "gate": key, "exit": true, "arrival": "station"})
    }

    /// `next_portals`: Trial of Terrors shows three, all to the same map.
    pub fn next_portals(&self, links: &MapLinks, key: &str, map_id: i64, dest: i64) -> Vec<Value> {
        let g = &self.gates[key];
        let (w, h) = links.map_size(map_id);
        let n = g["rule"]["portals"].as_i64().unwrap_or(1);
        let one = |j: i64| {
            let y = (h / 2) as f64 + (j as f64 - (n - 1) as f64 / 2.0) * 1400.0;
            json!({"gateId": PORTAL_BASE + 100 + i(&g["uid"]) + 200 * j, "x": w / 2, "y": y, "target": dest,
                   "designId": g["portal"], "gate": key, "arrival": center(links, dest)})
        };
        (0..n).map(one).collect()
    }

    // ------------------------------------------------------------ event points
    /// `score`: the points of the event's current edition.
    pub fn score<'a>(
        &self,
        p: &'a mut Profile,
        cal: &EventCalendar,
        key: &str,
        now: f64,
    ) -> &'a mut Value {
        let ev = self.gates[key]["event"].as_str().unwrap_or(key).to_string();
        let edition = cal
            .event(&ev)
            .and_then(|_| cal.period(&ev, now))
            .map(|(s, _)| s as i64);
        if !p.d["event_gates"]["points"].is_object() {
            if !p.d["event_gates"].is_object() {
                p.d["event_gates"] = json!({});
            }
            p.d["event_gates"]["points"] = json!({});
        }
        let rec = &mut p.d["event_gates"]["points"][&ev];
        // after the event a run goes on in its own edition
        let period = edition.or(rec["period"].as_i64()).unwrap_or(0);
        if rec["period"].as_i64() != Some(period) {
            *rec = json!({"period": period, "points": 0});
        }
        rec
    }

    /// `add_points`: an alien's event points -> the window's score.
    pub fn add_points(
        &self,
        p: &mut Profile,
        cal: &EventCalendar,
        key: &str,
        n: i64,
        now: f64,
    ) -> Vec<Msg> {
        let rec = self.score(p, cal, key, now);
        let total = i(&rec["points"]) + n;
        rec["points"] = json!(total);
        p.mark_dirty();
        if self.gates[key]["event"] == "plutus" {
            p.ach(
                "event_score",
                json!({"event": "GauntletOfPlutus", "value": total}),
            );
        }
        let records = self.records(p, key);
        vec![(
            "PlutusPointsUpdateCommand".to_string(),
            json!({"scoreEntriesList": records, "score": total}),
        )]
    }

    /// `records`: the group's five best times.
    fn records(&self, p: &mut Profile, key: &str) -> Vec<Value> {
        let mut all: Vec<i64> = Vec::new();
        for k in self.group(key) {
            all.extend(list(&self.record(p, k)["durations"]).iter().map(i));
        }
        all.sort_unstable();
        all.truncate(5);
        let row = |s: &i64| json!({"_": "PlutusScoreEntryModule", "score": time_score(*s), "timeInSeconds": s});
        all.iter().map(row).collect()
    }

    /// `plutus_cmds`: the Gauntlet of Plutus window; nothing for the other gates.
    pub fn plutus_cmds(
        &self,
        p: &mut Profile,
        cal: &EventCalendar,
        ranks: &Rankings,
        key: &str,
        now: f64,
    ) -> Vec<Msg> {
        let g = &self.gates[key];
        if !truthy(&g["rule"]["duration"]) {
            return Vec::new();
        }
        let today = Self::today(now);
        let mut done = false;
        for k in self.group(key) {
            let st = self.record(p, k);
            done |= st["last_day"] == today.as_str() && !truthy(&st["ready"]);
        }
        let st = self.record(p, key).clone();
        let (mode, t) = if truthy(&st["ready"]) && truthy(&st["start"]) {
            (RUNNING, now - st["start"].as_f64().unwrap_or(now))
        } else if done {
            (DONE, Self::reset_in(now))
        } else {
            {
                let left = cal.time_left(g["event"].as_str().unwrap_or(""), now);
                (OPEN, left as f64)
            }
        };
        let left = ((t.max(0.0) * 1000.0) as i64).min(i64::from(i32::MAX));
        let points = i(&self.score(p, cal, key, now)["points"]);
        let records = self.records(p, key);
        vec![(
            "PlutusInfoCommand".to_string(),
            json!({"playerPoints": points, "scoreEntriesList": records,
                   "status": {"_": "PlutusStatusCommand", "lifes": st["hp"], "mode": mode, "timeLeft": left},
                   "playerRanges": ranks.ranges(RANKS), "filename": ""}),
        )]
    }

    /// `Run.points`: this gate's alien died: a draw of its event points; an Aura Dun Jig makes the Bountiful Alien CPU likelier.
    #[allow(clippy::too_many_arguments)]
    pub fn kill_points(
        &self,
        p: &mut Profile,
        rng: &mut Random,
        cal: &EventCalendar,
        key: &str,
        alien: &Value,
        now: f64,
    ) -> Vec<Msg> {
        if alien["gate"] != key || !truthy(&alien["points"]) {
            return Vec::new();
        }
        if let Some(more) = alien["cpu_increase"].as_f64() {
            let st = self.record(p, key);
            st["cpu_increase"] = json!(st["cpu_increase"].as_f64().unwrap_or(0.0) + more);
        }
        let n = rng.randint(i(&alien["points"][0]), i(&alien["points"][1]));
        self.add_points(p, cal, key, n, now)
    }

    /// The first half of `finish`: what the last wave gives, the money and the items. `table`: another
    /// drop table than the gate's own.
    pub fn rewards(
        &self,
        p: &mut Profile,
        rng: &mut Random,
        set: &Settings,
        key: &str,
        table: Option<&Value>,
    ) -> (Amounts, Vec<(String, i64)>) {
        let g = &self.gates[key];
        let r = table.unwrap_or(&g["reward"]);
        let much = |rng: &mut Random, v: &Value| match v.as_array() {
            Some(a) => rng.randint(i(&a[0]), i(&a[1])),
            None => i(v),
        };
        let hit = |rng: &mut Random, v: f64| rng.random() < set.chance("drop", v, Some("gate"));
        let more = |p: &Profile, k: &str, n: i64| (n as f64 * (1.0 + p.cbs_mod(k))) as i64;
        let boosted = [
            ("ep", more(p, "ep", i(&r["ep"]))),
            ("honor", more(p, "honor", i(&r["honor"]))),
        ];
        let of = |k: &str| boosted.iter().find(|b| b.0 == k).map_or(i(&r[k]), |b| b.1);
        let mut money = |k: &str| match of(k) {
            0 => 0,
            n => set.amount(k, n, Some("gate"), rng),
        };
        let sums = Amounts {
            ep: money("ep"),
            honor: money("honor"),
            credits: money("credits"),
            uridium: money("uridium"),
        };
        let name = |v: &Value| v.as_str().unwrap_or("").to_string();
        let mut out = Vec::new();
        for row in list(&r["items"]) {
            let n = much(rng, &row[1]);
            if n > 0 {
                out.push((name(&row[0]), n));
            }
        }
        let one = list(&r["one_of"]);
        if !one.is_empty() {
            let weights: Vec<f64> = one.iter().map(|r| r[2].as_f64().unwrap_or(0.0)).collect();
            let row = rng.choices(one, &weights, 1).remove(0);
            let n = much(rng, &row[1]);
            out.push((name(&row[0]), n));
        }
        for row in list(&r["chance"]) {
            if hit(rng, row[2].as_f64().unwrap_or(0.0)) {
                out.push((name(&row[0]), i(&row[1])));
            }
        }
        if truthy(&r["rolls"]) {
            let mut n = 0;
            for row in list(&r["rolls"][1]) {
                if hit(rng, row[1].as_f64().unwrap_or(0.0)) {
                    n += much(rng, &row[0]);
                }
            }
            if n > 0 {
                out.push((name(&r["rolls"][0]), n));
            }
        }
        let pack = &r["big_pack"];
        if truthy(pack) && hit(rng, pack["probability"].as_f64().unwrap_or(0.0)) {
            for row in list(&pack["items"]) {
                if row[0] == "premium_30" {
                    p.d["pilot"]["premium"] = json!(true);
                } else {
                    out.push((name(&row[0]), i(&row[1])));
                }
            }
        }
        let cpu = &g["cpu"];
        if truthy(cpu) {
            let more = self.record(p, key)["cpu_increase"].as_f64().unwrap_or(0.0);
            if hit(rng, cpu["base"].as_f64().unwrap_or(0.0) + more) {
                out.push((name(&cpu["item"]), 1));
            }
        }
        (sums, out)
    }

    /// The end of `finish`: the time, the records -> the seconds, and whether it is a new personal record.
    pub fn close(&self, p: &mut Profile, key: &str, now: f64, log: &dyn Fn(&str)) -> i64 {
        let g = &self.gates[key];
        let st = self.record(p, key);
        let sec = (now - st["start"].as_f64().unwrap_or(now)) as i64;
        let best = st["best_sec"].as_i64();
        st["done"] = json!(i(&st["done"]) + 1);
        if truthy(&g["rule"]["duration"]) && g["mod"] != "easy" && sec <= 3600 {
            if best.is_none_or(|b| sec < b) {
                st["best_sec"] = json!(sec);
            }
            let mut all: Vec<i64> = list(&st["durations"]).iter().map(i).collect();
            all.push(sec);
            all.sort_unstable();
            all.truncate(5);
            st["durations"] = json!(all);
        }
        let record = st["best_sec"].as_i64() == Some(sec) && best != Some(sec);
        self.end(p, key, now);
        let kind = g["gate_kind"].as_str().map(str::to_string);
        let kind = kind.unwrap_or_else(|| format!("{}_GATE", key.to_uppercase()));
        p.ach("gate", json!({"type": kind}));
        if record {
            p.ach("record_plutus", json!({}));
        }
        log(&format!(
            "   {} completed: {}{}",
            g["name"].as_str().unwrap_or(""),
            fmt_time(sec),
            if record { " (new record)" } else { "" }
        ));
        sec
    }
}
