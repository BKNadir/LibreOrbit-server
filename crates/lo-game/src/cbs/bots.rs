//! What the bots' clans do to the shared asteroids (`cbs.bot_build`, `cbs.refund_race`, the records `bot/clan_stations.py` works on). Their
//! modules belong to the clan itself: they lie in the race for an asteroid, in a slot, or in the clan's own stock.

use super::{Cbs, Cx, DEFLECTOR, HULL, SHARED_ITEM, SLOTS, Shared, View, int, level_value, text};
use crate::bank::Bank;
use crate::clan::{self, Book};
use lo_core::pyrandom::Random;
use lo_save::Profile;
use serde_json::{Map, Value, json};

/// The owner of a clan's modules, before its id.
const CLAN: &str = "@klan:";

impl Cbs {
    /// The asteroids: id and map.
    pub fn places(&self) -> impl Iterator<Item = (i64, i64)> {
        self.asteroids.iter().map(|a| (a.uid, a.map))
    }

    pub fn map_of(&self, aid: i64) -> i64 {
        self.row(aid).map_or(0, |a| a.map)
    }

    pub fn station_name(&self, aid: i64) -> &str {
        self.name(aid)
    }

    /// A number of the bots' part of `cbs.json`.
    pub fn bot_rule(&self, key: &str) -> f64 {
        super::f(&self.d["bot_clan"][key])
    }

    /// Minutes a bot clan builds: least and most.
    pub fn bot_minutes(&self) -> (i64, i64) {
        let m = &self.d["bot_clan"]["build_min"];
        (super::f(&m[0]) as i64, super::f(&m[1]) as i64)
    }

    /// Seconds one pilot needs for a module.
    pub fn install_sec(&self) -> f64 {
        super::f(&self.d["install_sec"])
    }

    /// What a bot clan pays for a new module, or for the next level of one.
    pub fn bot_price(&self, loot: &str, level: i64) -> i64 {
        let price = self.d["bot_clan"]["price"].get(loot);
        let price = price.map_or(1e6, super::f);
        if level <= 0 {
            price as i64
        } else {
            (price * self.bot_rule("level_multiplier") * level as f64) as i64
        }
    }

    /// Hull and shield as good as new; the base values, which the panel's multiplier scales again.
    pub fn renew(&self, m: &mut Value) {
        let hp = level_value(&self.md(text(m, "loot"))["hp"], int(m, "level"));
        self.base(m, hp, 1.0);
    }

    pub fn new_module(&self, loot: &str) -> Value {
        let mut m = json!({"loot": loot, "level": 0});
        self.renew(&mut m);
        m
    }

    /// One level more, as damaged as before.
    pub fn raise(&self, m: &mut Value) {
        let left = super::field(m, "hp") / self.full(m).0.max(1) as f64;
        m["level"] = json!(int(m, "level") + 1);
        let hp = level_value(&self.md(text(m, "loot"))["hp"], int(m, "level"));
        self.base(m, hp, left.min(1.0));
    }

    fn base(&self, m: &mut Value, hp: f64, part: f64) {
        m["hp"] = json!((hp * part) as i64);
        m["shield"] = json!((hp * super::f(&self.d["shield_ratio"]) * part) as i64);
        if let Some(m) = m.as_object_mut() {
            m.shift_remove("cbs");
        }
    }
}

impl Shared {
    /// Whether the bots' clans build stations: no virtual rival then.
    pub fn let_bots(&mut self, on: bool) {
        self.bots = on;
    }

    /// Nobody builds or holds the asteroid.
    pub fn vacant(&self, aid: i64) -> bool {
        matches!(text(self.asteroid(aid), "state"), "" | "vacant")
    }

    /// One of the shared records, as it is written.
    pub fn record(&self, key: &str) -> &Value {
        &self.d[key]
    }

    pub fn asteroid(&self, aid: i64) -> &Value {
        &self.d["asteroids"][aid.to_string()]
    }
}

/// `refund_race`: the modules of a clan that lost the race go to its stock.
pub(super) fn refund(book: &mut Book, clan: &str, modules: &Value) {
    let Some(k) = clan.parse().ok().and_then(|id| book.get_mut(id)) else {
        return;
    };
    let Some(modules) = modules.as_array().filter(|m| !m.is_empty()) else {
        return;
    };
    stock(k).extend(modules.iter().cloned());
}

/// A clan's own modules.
pub fn stock(k: &mut Value) -> &mut Vec<Value> {
    if !k["cbs"].is_object() {
        k["cbs"] = json!({});
    }
    let all = &mut k["cbs"]["stock"];
    if !all.is_array() {
        *all = json!([]);
    }
    all.as_array_mut().expect("just made")
}

/// The shared asteroids while a bot is at the clans' records.
pub struct Yard<'a> {
    pub cbs: &'a Cbs,
    pub bank: &'a Bank,
    pub shared: &'a mut Shared,
}

impl Yard<'_> {
    pub fn asteroid(&self, aid: i64) -> &Value {
        self.shared.asteroid(aid)
    }

    pub fn has(&self, aid: i64) -> bool {
        self.asteroid(aid).is_object()
    }

    pub fn edit<R>(&mut self, aid: i64, f: impl FnOnce(&mut Value) -> R) -> R {
        let all = &mut self.shared.d["asteroids"];
        let key = aid.to_string();
        if !all[&key].is_object() {
            all[&key] = json!({"state": "vacant", "slots": {}});
        }
        self.shared.changed = true;
        f(&mut all[&key])
    }

    /// A bots' clan has raced: the asteroids stay shared from now on.
    pub fn raced(&mut self) {
        self.shared.d["bot_clans"] = json!(true);
        self.shared.changed = true;
    }

    /// The asteroids a clan builds on or holds, in the order of the save.
    pub fn held_by(&self, clan: i64) -> Vec<i64> {
        let all = self.shared.d["asteroids"].as_object().into_iter().flatten();
        all.filter(|(_, a)| {
            int(a, "clan") == clan && matches!(text(a, "state"), "building" | "built")
        })
        .filter_map(|(id, _)| id.parse().ok())
        .collect()
    }

    /// The modules that came back from a destroyed station.
    pub fn returned(&mut self, clan: i64) -> Vec<Value> {
        let all = self.shared.d.get_mut("pending");
        let all = all.and_then(Value::as_object_mut);
        let own = all.and_then(|m| m.shift_remove(&format!("{CLAN}{clan}")));
        let Some(Value::Object(own)) = own else {
            return Vec::new();
        };
        self.shared.changed = true;
        own.into_iter().map(|(_, m)| m).collect()
    }

    /// The station's rules without a pilot.
    fn alone<R>(&mut self, book: &mut Book, cx: &clan::Cx, f: impl FnOnce(&mut Cx) -> R) -> R {
        let mut nobody = Profile::from_value(
            "bot.json",
            json!({"pilot": {"userName": "", "userId": 0}, "cbs": {"modules": {}}}),
        );
        f(&mut Cx {
            cbs: self.cbs,
            book,
            shared: Some(&mut *self.shared),
            host: true,
            p: &mut nobody,
            view: &mut View::default(),
            here: None,
            shop: cx.shop,
            items: cx.items,
            links: cx.links,
            bank: self.bank,
            people: &[],
            now: cx.now,
            attack_interval: 1.0,
            rng: &mut Random::default(),
            log: cx.log,
            posts: Vec::new(),
        })
    }

    /// `bot_build`: the clan that fitted everything first builds; the others get their modules back -> did it start?
    pub fn build(&mut self, book: &mut Book, cx: &clan::Cx, aid: i64, id: i64, min: i64) -> bool {
        let Some(tag) = book.get(id).map(|k| k["tag"].clone()) else {
            return false;
        };
        let cbs = self.cbs;
        self.alone(book, cx, |c| {
            let a = c.get(aid);
            if text(&a, "state") != "vacant" {
                return false;
            }
            let now = c.now;
            let own = id.to_string();
            let mut slots = Map::new();
            let mut free = DEFLECTOR + 1..SLOTS;
            for m in a["race"][&own]["modules"].as_array().into_iter().flatten() {
                let md = cbs.md(text(m, "loot"));
                let slot = match lo_save::truthy(&md["center"]) {
                    true if int(md, "type") == 2 => Some(HULL),
                    true => Some(DEFLECTOR),
                    false => free.next(),
                };
                let Some(slot) = slot.map(|s| s.to_string()) else {
                    continue;
                };
                if slots.contains_key(&slot) {
                    continue;
                }
                let Some(h) = c.shared.as_deref_mut() else {
                    return false;
                };
                let seq = int(&h.d, "shared_seq") + 1;
                h.d["shared_seq"] = json!(seq);
                let y = json!({"iid": SHARED_ITEM + seq, "module": m, "owner": format!("{CLAN}{id}"), "owner_name": tag,
                               "install_end": now, "install_sec": 0, "installed": true});
                slots.insert(slot, y);
            }
            let r = c.ast(aid);
            r["state"] = json!("building");
            r["build_end"] = json!(now + (min * 60) as f64);
            r["build_sec"] = json!(min * 60);
            r["owner"] = json!("bot");
            r["clan"] = json!(id);
            r["slots"] = Value::Object(slots);
            if let Some(r) = r.as_object_mut() {
                for k in ["race", "rival", "rival_progress"] {
                    r.shift_remove(k);
                }
            }
            c.bump(aid);
            if let Some(h) = c.shared.as_deref_mut() {
                h.d["bot_clans"] = json!(true);
                h.changed = true;
            }
            for (_, y) in Cx::slots(&a) {
                c.give_back(&y);
            }
            for (other, r) in a["race"].as_object().into_iter().flatten() {
                if *other != own {
                    refund(c.book, other, &r["modules"]);
                }
            }
            c.note(aid, "BUILD_START", json!({"buildSeconds": min * 60}));
            (c.log)(&format!(
                "   CBS: [{}] {} is building the station ({min} min)",
                tag.as_str().unwrap_or_default(),
                cbs.name(aid)
            ));
            true
        })
    }

    /// `clean_up`: nothing is left to a clan that is no more.
    pub fn clean_up(&mut self, book: &mut Book, cx: &clan::Cx) {
        let all = self.shared.d["asteroids"].as_object().into_iter().flatten();
        let mut fallen = Vec::new();
        let mut races = Vec::new();
        for (key, a) in all {
            let Ok(aid) = key.parse::<i64>() else {
                continue;
            };
            let held = matches!(text(a, "state"), "building" | "built");
            if text(a, "owner") == "bot" && held && book.get(int(a, "clan")).is_none() {
                fallen.push(aid);
            }
            for (clan, _) in a["race"].as_object().into_iter().flatten() {
                if clan.parse().is_ok_and(|id| book.get(id).is_none()) {
                    races.push((aid, clan.clone()));
                }
            }
        }
        for aid in fallen {
            self.alone(book, cx, |c| c.destroy(aid, "clan disbanded"));
        }
        for (aid, clan) in races {
            self.edit(aid, |a| {
                if let Some(race) = a["race"].as_object_mut() {
                    race.shift_remove(&clan);
                }
                a["version"] = json!(int(a, "version") + 1);
            });
        }
        let pending = self.shared.d.get_mut("pending");
        if let Some(pending) = pending.and_then(Value::as_object_mut) {
            let before = pending.len();
            pending.retain(|who, _| {
                let clan = who.strip_prefix(CLAN).and_then(|id| id.parse().ok());
                clan.is_none_or(|id| book.get(id).is_some())
            });
            self.shared.changed |= pending.len() != before;
        }
    }
}
