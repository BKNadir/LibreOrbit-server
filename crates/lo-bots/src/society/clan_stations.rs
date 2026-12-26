//! The battle stations of the bots' clans (`bot/clan_stations.py`): the leader, or whoever may build, picks an asteroid and calls members there;
//! they fit the modules the treasury pays for, and the first clan with all ten builds. A built station is repaired, raised level by level and
//! defended.
//!
//! Not ported: what the language model is told of the stations and its choice of an asteroid.

use super::clan_management::is_due;
use super::clans::{Office, clan_company, size, whole};
use crate::bot::Bot;
use crate::crowd::Crowd;
use crate::gear::list;
use crate::goals::{Crew, Goal};
use crate::number;
use lo_game::cbs::{Cbs, SLOTS, stock};
use lo_game::clan;
use lo_save::truthy;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;

const WEAPONS: [&str; 5] = [
    "module_ltm-lr",
    "module_ltm-mr",
    "module_ltm-hr",
    "module_ram-la",
    "module_ram-ma",
];
const BOOSTERS: [&str; 3] = ["module_honm-1", "module_xpm-1", "module_dmgm-1"];
const TOP_LEVEL: i64 = 15;

/// Builders called to an asteroid, and members to cover them when another clan races for it.
const CREW_MIN: usize = 2;
const CREW_MAX: usize = 4;
const ESCORTS: usize = 2;
const CREW_CALL_SEC: f64 = 60.0;
/// How long a call holds.
const CREW_SEC: f64 = 1800.0;

/// The members sent as soon as the attack starts, then in each wave.
const DEFENSE_FIRST: usize = 2;
const DEFENSE_WAVE: usize = 1;
const DEFENSE_GAP_SEC: f64 = 75.0;
/// No hit for so long: the attack is over.
const DEFENSE_LAST_SEC: f64 = 90.0;
/// How long a member stays that an order sent somewhere.
const GO_SEC: f64 = 1800.0;
const SWEEP_SEC: f64 = 60.0;
const QUIET_SEC: f64 = 600.0;

/// The most members sent in one attack.
fn defense_quota(attackers: usize) -> i64 {
    (5 + 3 * (attackers.max(1) as i64 - 1)).min(12)
}

/// The clan's notes about its stations.
fn camp(k: &mut Value) -> &mut Value {
    stock(k);
    &mut k["cbs"]
}

fn modules(a: &Value) -> impl Iterator<Item = (&String, &Value)> {
    let slots = a["slots"].as_object().into_iter().flatten();
    slots
        .map(|(s, y)| (s, &y["module"]))
        .filter(|(_, m)| truthy(m))
}

/// The clans that race for an asteroid.
fn race(a: &Value) -> impl Iterator<Item = (i64, &Value)> {
    let all = a["race"].as_object().into_iter().flatten();
    all.filter_map(|(id, r)| Some((id.parse().ok()?, r)))
}

fn fitted(r: &Value) -> usize {
    list(&r["modules"]).len()
}

/// What is left of the plan without these modules.
fn missing<'a>(plan: &Value, have: impl Iterator<Item = &'a Value>) -> Vec<String> {
    let plan = list(plan).iter().filter_map(Value::as_str);
    let mut left: Vec<String> = plan.map(str::to_string).collect();
    for m in have {
        if let Some(at) = left.iter().position(|l| m["loot"] == l.as_str()) {
            left.remove(at);
        }
    }
    left
}

/// The slot of the module to raise next: the lowest one; an aggressive leader puts weapons first, a cautious one the centre.
fn to_raise(cbs: &Cbs, a: &Value, b: Option<&Bot>) -> Option<String> {
    let all = modules(a).filter(|(_, m)| number(&m["hp"]) > 0.0 && whole(&m["level"]) < TOP_LEVEL);
    let weighed = all.map(|(s, m)| {
        let md = m["loot"].as_str().and_then(|l| cbs.module(l));
        let md = md.unwrap_or(&Value::Null);
        let first = b.map_or(0.0, |b| {
            let weapon = 0.6 * b.trait_of("aggression");
            let centre = 0.6 * (1.0 - b.trait_of("risk"));
            (if truthy(&md["weapon"]) { weapon } else { 0.0 })
                + (if truthy(&md["center"]) { centre } else { 0.0 })
        });
        (number(&m["level"]) - first, s.parse::<i64>().unwrap_or(0))
    });
    let low = weighed.min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    low.map(|(_, s)| s.to_string())
}

impl Office<'_> {
    fn asteroid(&self, aid: i64) -> Value {
        let all = self.yard.as_ref();
        all.map_or(Value::Null, |y| y.asteroid(aid).clone())
    }

    /// The asteroids it builds on or holds.
    fn held(&self, id: i64) -> Vec<(i64, Value)> {
        let Some(y) = &self.yard else {
            return Vec::new();
        };
        let all = y.held_by(id).into_iter();
        all.map(|aid| (aid, y.asteroid(aid).clone())).collect()
    }

    /// The names of its built stations.
    pub(super) fn stations(&self, id: i64) -> Vec<String> {
        let Some(y) = &self.yard else {
            return Vec::new();
        };
        let built = self.held(id).into_iter();
        built
            .filter(|(_, a)| a["state"] == "built")
            .map(|(aid, _)| y.cbs.station_name(aid).to_string())
            .collect()
    }

    /// What its next step costs: the modules it lacks, or a level more.
    pub(super) fn station_need(&self, id: i64) -> i64 {
        let Some(y) = &self.yard else { return 0 };
        if let Some((_, a)) = self.held(id).first() {
            let Some(m) = to_raise(y.cbs, a, None).map(|s| &a["slots"][s]["module"]) else {
                return 0;
            };
            let loot = m["loot"].as_str().unwrap_or_default();
            return y.cbs.bot_price(loot, whole(&m["level"]) + 1);
        }
        let s = &self.clan(id)["cbs"];
        let own = y.asteroid(whole(&s["target"]));
        let raced = &own["race"][id.to_string()]["modules"];
        let have = list(&s["stock"]).iter().chain(list(raced));
        let left = missing(&s["plan"], have);
        left.iter().map(|l| y.cbs.bot_price(l, 0)).sum()
    }
}

impl Crowd {
    /// The map of a clan's station, built or on its way.
    pub(crate) fn base_map(&mut self, id: i64) -> Option<i64> {
        let mut found = None;
        self.at_clans(self.now, |_, o| {
            let held = o.held(id).into_iter();
            let mut raised =
                held.filter(|(_, a)| a["state"] == "built" || a["state"] == "building");
            let map = |aid: i64| o.yard.as_ref().map(|y| y.cbs.map_of(aid));
            found = raised.next().and_then(|(aid, _)| map(aid));
        });
        found
    }

    /// The bots' clans build at these asteroids.
    pub fn open_stations(&mut self, asteroids: Arc<Cbs>) {
        self.asteroids = Some(asteroids);
    }

    /// `is_open`: the stations are the clans' own, without virtual rivals.
    pub fn builds_stations(&self) -> bool {
        self.may("clan") && self.may("clan_cbs")
    }

    /// The stations of clans that are no more, even when no bot looks after its clan.
    pub(super) fn sweep(&mut self, now: f64) {
        if now < self.swept {
            return;
        }
        let people = self.people.1.clone();
        self.at_records(&people, |c, o| {
            if let Some(y) = &mut o.yard {
                c.swept = now + SWEEP_SEC;
                y.clean_up(o.book, o.cx);
            }
        });
    }

    /// Whoever may build: defence, news, the race, then the built stations.
    pub(super) fn stations_round(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        let may = clan::right(o.clan(id), &self.bots[i].key(), "battle_station_build");
        if !self.builds_stations() || !may || o.yard.is_none() {
            return;
        }
        let clean = is_due(o, id, "cbs_cleanup", 600.0, now);
        let mut back = Vec::new();
        if let Some(y) = &mut o.yard {
            if clean {
                y.clean_up(o.book, o.cx);
            }
            back = y.returned(id);
        }
        o.edit(id, |k| {
            if !back.is_empty() {
                stock(k).append(&mut back);
            }
        });
        self.defend(i, id, now, o);
        self.station_news(i, id, now, o);
        self.race_step(i, id, now, o);
        self.develop(i, id, now, o);
    }

    // ------------------------------------------------------------ decisions

    /// 4-x first, where every company meets, then X-BL, X-5 to X-7, X-3 and X-4; its own company's maps before the others'.
    fn asteroid_value(&self, map: i64, k: &Value) -> f64 {
        let links = &self.pack.catalog.links;
        let name = links.name(map);
        let (first, last) = name.split_once('-').unwrap_or((&name, ""));
        let v = match last {
            _ if first == "4" => 3.0,
            _ if last.eq_ignore_ascii_case("BL") => 2.5,
            "5" | "6" | "7" => 2.0,
            _ => 1.2,
        };
        match links.company(map).filter(|c| *c != 0) {
            Some(c) if c == clan_company(k) => v + 0.5,
            Some(_) => v - 0.6,
            None => v,
        }
    }

    /// Where it builds next; not where somebody is too far ahead.
    fn pick_asteroid(&mut self, id: i64, o: &mut Office) -> Option<i64> {
        let k = o.clan(id);
        let large = size(k) >= 20 && whole(&k["treasury"]) > 40_000_000;
        let y = o.yard.as_ref()?;
        if y.held_by(id).len() > usize::from(large) {
            return None;
        }
        let mut all = Vec::new();
        for (aid, map) in y.cbs.places() {
            if !y.shared.vacant(aid) {
                continue;
            }
            let a = y.asteroid(aid);
            let (own, others): (Vec<_>, Vec<_>) = race(a).partition(|r| r.0 == id);
            let own = own.first().map_or(0, |r| fitted(r.1));
            let others = others.iter().map(|r| fitted(r.1)).max().unwrap_or(0);
            let ahead = others.max(a["slots"].as_object().map_or(0, serde_json::Map::len));
            if ahead >= 6 && own < ahead {
                continue;
            }
            let value = self.asteroid_value(map, k) - 0.12 * ahead as f64;
            all.push((value + self.r.uniform(0.0, 0.4), aid));
        }
        let best = all
            .into_iter()
            .max_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)))?;
        o.edit(id, |k| camp(k)["target"] = json!(best.1));
        Some(best.1)
    }

    /// The treasury's share for the stations pays, or not.
    fn pay_station(&mut self, i: usize, id: i64, cost: i64, o: &mut Office) -> bool {
        let k = o.clan(id);
        let share = whole(&k["treasury"]) as f64 * number(&k["budget"]["cbs"]);
        if cost <= 0 || (share as i64) < cost {
            return false;
        }
        let date = clan::stamp(o.cx.now);
        o.edit(id, |k| {
            k["treasury"] = json!(whole(&k["treasury"]) - cost);
            let line = json!({"balanceUserId": 0, "credits": -cost, "insertDate": date, "toName": "", "fromName": "",
                              "moneyType": "cbs", "reason": "battle station"});
            if let Some(log) = k["treasury_log"].as_array_mut() {
                log.insert(0, line);
                log.truncate(200);
            }
        });
        self.clan_changed(i, id, o);
        true
    }

    // ------------------------------------------------------------ the race

    /// The members called to the asteroid.
    fn crew(&self, id: i64, aid: i64) -> Vec<usize> {
        let called = |b: &&Bot| {
            b.clan() == id
                && b.online
                && b.goal == Some(Goal::Station)
                && b.plan.crew.is_some_and(|c| c.asteroid == aid)
        };
        self.bots.iter().filter(called).map(|b| b.slot).collect()
    }

    /// Enough builders on their way or at work, the leader first.
    fn call_crew(&mut self, i: usize, id: i64, aid: i64, now: f64, o: &mut Office) {
        if now - number(&o.clan(id)["cbs"]["crew_t"]) < CREW_CALL_SEC {
            return;
        }
        o.edit(id, |k| camp(k)["crew_t"] = json!(now));
        let have = self.crew(id, aid);
        let Some(y) = o.yard.as_mut() else { return };
        let map = y.cbs.map_of(aid);
        let a = y.asteroid(aid);
        let contested =
            race(a).any(|(c, r)| c != id && (fitted(r) > 0 || number(&r["crew"]) > 0.0));
        let all = size(o.book.get(id).unwrap_or(&Value::Null));
        let mut want = all.min(CREW_MAX + if contested { ESCORTS } else { 0 });
        if all >= CREW_MIN {
            want = want.max(CREW_MIN);
        }
        let own = id.to_string();
        // each clan has its row beside the asteroid
        let row = y.edit(aid, |a| {
            let r = &mut a["race"];
            if !r.is_object() {
                *r = json!({});
            }
            if r.get(&own).is_none() {
                r[&own] = json!({"modules": [], "t": 0});
            }
            r[&own]["crew"] = json!(have.len());
            let rows = r.as_object().into_iter().flatten();
            rows.into_iter().position(|(c, _)| *c == own).unwrap_or(0)
        });
        let seat = |x: &usize| self.bots[*x].plan.crew.map_or(0, |c| c.seat);
        let mut seats: HashSet<i64> = have.iter().map(seat).collect();
        let free = |b: &&Bot| {
            b.clan() == id
                && b.online
                && b.dead_until <= now
                && !have.contains(&b.slot)
                && !b.goal.is_some_and(Goal::is_run)
                && self.reaches(b.slot, map)
        };
        let mut pool: Vec<usize> = self.bots.iter().filter(free).map(|b| b.slot).collect();
        pool.sort_by(|x, y| {
            let help = |x: &usize| self.bots[*x].trait_of("helpfulness");
            (*x != i).cmp(&(*y != i)).then(help(y).total_cmp(&help(x)))
        });
        for x in pool.into_iter().take(want.saturating_sub(have.len())) {
            let seat = (0..).find(|s| !seats.contains(s)).unwrap_or(0);
            seats.insert(seat);
            let plan = json!({"map": map, "asteroid": aid, "seat": seat, "row": row, "clan": id});
            self.bots[x].force("station", 1.8, CREW_SEC, plan, now);
        }
    }

    /// The clan's next step at its asteroid: a module, or the building once all ten are there.
    fn race_step(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        let mut aid = whole(&o.clan(id)["cbs"]["target"]);
        let Some(y) = o.yard.as_mut() else { return };
        let cbs = y.cbs;
        let links = self.pack.catalog.links.clone();
        if aid != 0 && !y.has(aid) {
            y.edit(aid, |_| ());
        }
        if aid == 0 || !y.shared.vacant(aid) {
            if aid != 0 {
                if whole(&y.asteroid(aid)["clan"]) == id {
                    return;
                }
                let e = json!({"station": cbs.station_name(aid)});
                self.bots[i].event_at("cbs_lost", now, e);
            }
            o.edit(id, |k| camp(k)["target"] = Value::Null);
            let Some(next) = self.pick_asteroid(id, o) else {
                return;
            };
            aid = next;
            if let Some(y) = o.yard.as_mut().filter(|y| !y.has(aid)) {
                y.edit(aid, |_| ());
            }
            let plan = self.bots[i].build_plan();
            o.edit(id, |k| camp(k)["plan"] = json!(plan));
            let (station, map) = (cbs.station_name(aid), links.name(cbs.map_of(aid)));
            let fields = [("station", station), ("map", &*map)];
            self.announce(i, o, "clan_announce_cbs_race", &fields);
            self.bots[i].event_at("cbs_target", now, json!({"station": station}));
        }
        self.call_crew(i, id, aid, now, o);
        let there = |x: &usize| self.bots[*x].on_site(now);
        let here = self.crew(id, aid).iter().filter(|x| there(x)).count();
        if here == 0 {
            return;
        }
        let r = o.asteroid(aid)["race"][id.to_string()].take();
        if !truthy(&o.clan(id)["cbs"]["plan"]) {
            let plan = self.bots[i].build_plan();
            o.edit(id, |k| camp(k)["plan"] = json!(plan));
        }
        let plan = &o.clan(id)["cbs"]["plan"];
        let Some(loot) = missing(plan, list(&r["modules"]).iter()).into_iter().next() else {
            let (low, high) = cbs.bot_minutes();
            let minutes = self.bots[i].r.randint(low, high);
            let Some(y) = o.yard.as_mut() else { return };
            if y.build(o.book, o.cx, aid, id, minutes) {
                o.edit(id, |k| camp(k)["target"] = Value::Null);
                let e = json!({"station": cbs.station_name(aid)});
                self.bots[i].event_at("cbs_building", now, e);
            }
            return;
        };
        if now - number(&r["t"]) < cbs.install_sec() / here.min(CREW_MAX) as f64 {
            return;
        }
        let stored = list(&o.clan(id)["cbs"]["stock"]);
        let m = match stored.iter().position(|m| m["loot"] == loot.as_str()) {
            None => {
                if !self.pay_station(i, id, cbs.bot_price(&loot, 0), o) {
                    return;
                }
                cbs.new_module(&loot)
            }
            Some(at) => {
                let mut m = Value::Null;
                o.edit(id, |k| m = stock(k).remove(at));
                if number(&m["hp"]) <= 0.0 {
                    // it was destroyed
                    if !self.pay_station(i, id, repair_price(cbs, &loot), o) {
                        o.edit(id, |k| stock(k).push(m));
                        return;
                    }
                    cbs.renew(&mut m);
                }
                m
            }
        };
        let Some(y) = o.yard.as_mut() else { return };
        y.edit(aid, |a| {
            let r = &mut a["race"][id.to_string()];
            if let Some(all) = r["modules"].as_array_mut() {
                all.push(m);
            }
            r["t"] = json!(now);
            a["version"] = json!(whole(&a["version"]) + 1);
        });
        y.raced();
    }

    // ------------------------------------------------------------ the built stations

    /// A destroyed module comes back, or one goes up a level; one step a look.
    fn develop(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        let Some(cbs) = o.yard.as_ref().map(|y| y.cbs) else {
            return;
        };
        let changed = |o: &mut Office, aid: i64, slot: &str, f: &dyn Fn(&mut Value)| {
            if let Some(y) = o.yard.as_mut() {
                y.edit(aid, |a| {
                    f(&mut a["slots"][slot]["module"]);
                    a["version"] = json!(whole(&a["version"]) + 1);
                });
            }
        };
        for (aid, a) in o.held(id) {
            if a["state"] != "built" || now - number(&a["attack_at"]) < QUIET_SEC {
                continue;
            }
            for (slot, m) in modules(&a).filter(|(_, m)| number(&m["hp"]) <= 0.0) {
                let loot = m["loot"].as_str().unwrap_or_default();
                if self.pay_station(i, id, repair_price(cbs, loot), o) {
                    return changed(o, aid, slot, &|m| cbs.renew(m));
                }
            }
            let last = number(&o.clan(id)["cbs"]["last_upgrade"]);
            if now - last < cbs.bot_rule("upgrade_sec") {
                continue;
            }
            let Some(slot) = to_raise(cbs, &a, Some(&self.bots[i])) else {
                continue;
            };
            let m = &a["slots"][&slot]["module"];
            let level = whole(&m["level"]) + 1;
            let loot = m["loot"].as_str().unwrap_or_default();
            if !self.pay_station(i, id, cbs.bot_price(loot, level), o) {
                continue;
            }
            changed(o, aid, &slot, &|m| cbs.raise(m));
            o.edit(id, |k| camp(k)["last_upgrade"] = json!(now));
            let e = json!({"module": loot, "level": level});
            return self.bots[i].event_at("cbs_upgraded", now, e);
        }
    }

    /// The next members of the queue leave for the station.
    fn wave(&mut self, i: usize, id: i64, st: &mut Value, map: i64, n: usize, now: f64) -> usize {
        let mut out = 0;
        while out < n && whole(&st["sent"]) < whole(&st["quota"]) {
            let Some(all) = st["queued"].as_array_mut().filter(|a| !a.is_empty()) else {
                break;
            };
            let name = all.remove(0);
            let found = self.find(&name.as_str().unwrap_or_default().to_lowercase());
            let ready = |x: &usize| {
                let b = &self.bots[*x];
                b.online && b.dead_until <= now && b.clan() == id
            };
            let Some(x) = found.filter(ready) else {
                continue;
            };
            if self.will_obey(x, i, now) && self.sent_to(x, i, map, now) {
                out += 1;
                st["sent"] = json!(whole(&st["sent"]) + 1);
            }
        }
        out
    }

    /// `clan_orders.will_obey` for a leader's order.
    fn will_obey(&mut self, x: usize, by: usize, now: f64) -> bool {
        let by = self.bots[by].name().to_string();
        let b = &mut self.bots[x];
        let known = b.memory.relation(&by, now);
        let tired = b.mood.get(crate::personality::Emotion::Fatigue);
        let p = 0.45 + 0.4 * b.trait_of("loyalty") + 0.4 * known + 0.15 - 0.25 * tired;
        b.r.random() < p
    }

    /// `clan_orders.apply` of `git`: to that map -> is it coming?
    fn sent_to(&mut self, x: usize, by: usize, map: i64, now: f64) -> bool {
        if !self.reaches(x, map) {
            return false;
        }
        let by = self.bots[by].name().to_string();
        let b = &mut self.bots[x];
        let plan = json!({"map": map, "name": by});
        b.force("assist", 1.6, GO_SEC, plan, now);
        b.memory.event(&by, "i_helped", now, 1.0);
        true
    }

    /// Under attack: news, a mail to all, and the members come in waves, more against several attackers.
    fn defend(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        o.edit(id, |k| {
            let s = camp(k);
            if !s["defense"].is_object() {
                s["defense"] = json!({});
            }
        });
        for (aid, a) in o.held(id) {
            let Some(cbs) = o.yard.as_ref().map(|y| y.cbs) else {
                return;
            };
            let (key, map) = (aid.to_string(), cbs.map_of(aid));
            let under_attack = now - number(&a["last_player"]) <= DEFENSE_LAST_SEC;
            let who = a["last_attacker"].as_str().unwrap_or_default().to_string();
            let mut st = o.clan(id)["cbs"]["defense"][&key].clone();
            if !st.is_null() {
                if !under_attack {
                    o.edit(id, |k| {
                        let all = camp(k)["defense"].as_object_mut();
                        all.map(|m| m.shift_remove(&key));
                    });
                    continue;
                }
                let known = list(&st["attackers"]);
                if !who.is_empty() && !known.iter().any(|a| *a == who.as_str()) {
                    let quota = defense_quota(known.len() + 1);
                    if let Some(all) = st["attackers"].as_array_mut() {
                        all.push(json!(who));
                    }
                    st["quota"] = json!(whole(&st["quota"]).max(quota));
                }
                if now >= number(&st["next"]) && !list(&st["queued"]).is_empty() {
                    st["next"] = json!(now + DEFENSE_GAP_SEC);
                    self.wave(i, id, &mut st, map, DEFENSE_WAVE, now);
                }
                o.edit(id, |k| camp(k)["defense"][&key] = st);
                continue;
            }
            let last = number(&o.clan(id)["cbs"]["last_defense"]);
            if !under_attack || now - last < cbs.bot_rule("defense_sec") {
                continue;
            }
            o.edit(id, |k| camp(k)["last_defense"] = json!(now));
            let (station, name) = (cbs.station_name(aid), self.pack.catalog.links.name(map));
            if !who.is_empty() {
                self.bots[i].memory.event(&who, "insult", now, 1.0);
            }
            let fields = [("station", station), ("map", &*name)];
            self.announce(i, o, "clan_announce_cbs_attack", &fields);
            if clan::right(o.clan(id), &self.bots[i].key(), "roundmail") {
                self.mail_all(i, o, "clan_mail_cbs", &fields);
            }
            let ready = |b: &&Bot| b.clan() == id && b.online && b.dead_until <= now;
            let all = self.bots.iter().filter(ready);
            let mut all: Vec<String> = all.map(|b| b.name().to_string()).collect();
            self.r.shuffle(&mut all);
            let by: &[&str] = if who.is_empty() { &[] } else { &[&who] };
            let mut st = json!({"map": name, "queued": all, "sent": 0, "quota": defense_quota(1), "attackers": by,
                                "next": now + DEFENSE_GAP_SEC});
            let sent = self.wave(i, id, &mut st, map, DEFENSE_FIRST, now);
            (o.cx.log)(&format!(
                "   bots: [{}] {station} station under attack ({}), {sent} members to defense ({} left in stages)",
                o.clan(id)["tag"].as_str().unwrap_or_default(),
                if who.is_empty() { "?" } else { &who },
                list(&st["queued"]).len()
            ));
            o.edit(id, |k| camp(k)["defense"][&key] = st);
            let e = json!({"station": station, "attacker": who});
            return self.bots[i].event_at("cbs_defense", now, e);
        }
    }

    /// Built or destroyed since the last look.
    fn station_news(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        let Some(cbs) = o.yard.as_ref().map(|y| y.cbs) else {
            return;
        };
        let held = o.held(id).into_iter();
        let current: serde_json::Map<String, Value> = held
            .map(|(aid, a)| (aid.to_string(), a["state"].clone()))
            .collect();
        let seen = &o.clan(id)["cbs"]["seen"];
        let seen = seen.as_object().cloned().unwrap_or_default();
        let is_built = |m: &serde_json::Map<String, Value>, aid: &str| {
            m.get(aid).is_some_and(|s| s == "built")
        };
        let new = current
            .keys()
            .filter(|a| is_built(&current, a) && !is_built(&seen, a));
        let gone = seen
            .keys()
            .filter(|a| is_built(&seen, a) && !current.contains_key(*a));
        let news = new
            .map(|a| (a, "built"))
            .chain(gone.map(|a| (a, "destroyed")));
        for (aid, what) in news.collect::<Vec<_>>() {
            let aid = aid.parse().unwrap_or(0);
            let station = cbs.station_name(aid);
            if station.is_empty() {
                continue;
            }
            let map = self.pack.catalog.links.name(cbs.map_of(aid));
            let fields = [("station", station), ("map", &*map)];
            self.announce(i, o, &format!("clan_announce_cbs_{what}"), &fields);
            let e = json!({"station": station});
            self.bots[i].event_at(&format!("cbs_{what}"), now, e);
        }
        o.edit(id, |k| camp(k)["seen"] = current.into());
    }

    // ------------------------------------------------------------ at the asteroid

    /// Where a crew member waits: side by side, each clan in its row, the first below the asteroid, the next above.
    pub(crate) fn crew_spot(&self, c: Crew) -> Option<(f64, f64)> {
        const SPACING: i64 = 150;
        const STAND_OFF: i64 = 450;
        let cbs = self.asteroids.as_ref()?;
        let (x, y) = cbs.place(c.asteroid, 0);
        let (w, h) = self.pack.catalog.links.map_size(cbs.map_of(c.asteroid));
        let side = if c.row % 2 == 0 { 1 } else { -1 };
        let far = STAND_OFF + c.row / 2 * SPACING * 2;
        let off = (c.seat + 1) / 2 * SPACING * if c.seat % 2 != 0 { 1 } else { -1 };
        let inside = |v: i64, max: i64| v.max(400).min(max - 400) as f64;
        Some((inside(x as i64 + off, w), inside(y as i64 + side * far, h)))
    }

    /// Crews of two companies at the same asteroid fight -> did they?
    pub(crate) fn crew_fight(&mut self, a: usize, live: &[usize], now: f64) -> bool {
        const CHANCE: f64 = 0.25;
        let b = &self.bots[a];
        let at = |b: &Bot| {
            let there = b.goal == Some(Goal::Station) && b.en_route.is_empty();
            b.plan.crew.filter(|_| there).map(|c| c.asteroid)
        };
        let Some(aid) = at(b) else { return false };
        let rivals: Vec<usize> = live
            .iter()
            .copied()
            .filter(|o| {
                let h = &self.bots[*o];
                h.company() != b.company()
                    && h.dead_until <= now
                    && at(h) == Some(aid)
                    && !b.same_clan(h)
                    && !(b.has_clan() && matches!(self.society.relation(b.clan(), h.clan()), 1 | 2))
            })
            .collect();
        if rivals.is_empty() || self.bots[a].r.random() >= CHANCE {
            return false;
        }
        let target = *self.bots[a].r.choice(&rivals);
        self.encounter(a, target, now);
        true
    }
}

fn repair_price(cbs: &Cbs, loot: &str) -> i64 {
    (cbs.bot_price(loot, 0) as f64 * cbs.bot_rule("repair_ratio")) as i64
}

impl Bot {
    /// Ten modules in the leader's style: weapons for an aggressive one, boosters for an ambitious one at peace, a repair module for a cautious one.
    fn build_plan(&mut self) -> Vec<&'static str> {
        let [aggression, ambition, risk] =
            ["aggression", "ambition", "risk"].map(|t| self.trait_of(t));
        let mut out = Vec::new();
        if self.r.random() < 0.35 + 0.45 * (1.0 - risk) {
            out.push("module_repm-1");
        }
        for x in BOOSTERS {
            if self.r.random() < 0.12 + 0.55 * ambition * (1.0 - aggression) {
                out.push(x);
            }
        }
        let weights = [
            2.0 + 3.0 * aggression,
            2.0 + aggression,
            1.0 + aggression,
            1.0 + 2.0 * (1.0 - risk),
            1.5,
        ];
        while out.len() < SLOTS as usize - 2 {
            out.push(self.r.choices(&WEAPONS, &weights, 1)[0]);
        }
        self.r.shuffle(&mut out);
        [&["module_hulm-1", "module_defm-1"][..], &out].concat()
    }

    /// At its clan's asteroid: on the map, alive, not on its way.
    fn on_site(&self, now: f64) -> bool {
        self.goal == Some(Goal::Station)
            && self.plan.crew.is_some()
            && Some(self.map()) == self.plan.map
            && self.en_route.is_empty()
            && self.dead_until <= now
    }
}
