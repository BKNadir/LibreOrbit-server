//! Galaxy Gates (OpenOrbit's `galaxy_gates.py`). Ported so far: the profile's gate records (`d`, `fresh`), the
//! builder's window (`info_cmd`, from the recorded template with the profile's gate values and the period's timed
//! bonuses), the parts of a gate, the saved spin amount, buying a life and the spins (`spin`, with the draws,
//! multipliers, rewards and the ABG synchronisation), preparing a gate, buying its lives, and the portals of X-1 and the gate
//! maps. The waves are in `gate_run.rs`, the rewards of a completed gate in `lo-net/src/gates.rs`.

use crate::bundles::Msg;
use crate::extra_portals::{HOME_MAP, MAP_H, MAP_W, home_map};
use lo_core::settings::truthy;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};

static EMPTY: Vec<Value> = Vec::new();

/// The gates' portals: + uid in X-1, + 50 + uid home, + 100 + uid to the next wave.
const PORTAL_BASE: i64 = 150_900_000;
/// The shield absorption of a gate alien whose type has none.
pub(crate) const GATE_ABSORB: f64 = 0.5;

pub const ERR_NONE: i64 = 0;
pub const ERR_OTHER: i64 = 2;

/// One spin's result (`Kapilar.draw`).
enum Spin {
    Part {
        part_id: i64,
        duplicate: bool,
        current: i64,
        gate_id: i64,
        mult: i64,
    },
    Loot {
        kind: i64,
        item_id: i64,
        amount: i64,
        mult: i64,
    },
}

/// The storage name of a gate's loot (`LOOT_IDS`).
pub fn loot_id(k: &str) -> &str {
    match k {
        "abr" => "resource_collectable_axion-beam-regulator",
        "schism" => "resource_collectable_schism",
        "green_key" => "resource_booty-key",
        _ => k,
    }
}

pub struct Gates {
    /// `gates.json`: the gates and the builder's spin amounts.
    pub d: Value,
    /// gate uid -> gate key (`BY_ID`).
    pub by_id: Map<String, Value>,
}

impl Gates {
    pub fn load(data: &GameData) -> Result<Gates, String> {
        let d = data
            .raw("gates.json")
            .map_err(|e| format!("gates.json: {e}"))?;
        let by_id = d["gates"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((v["uid"].as_i64()?.to_string(), json!(k))))
            .collect();
        Ok(Gates { d, by_id })
    }

    /// The gate made of the others' parts (Kronos).
    pub fn kronos(&self) -> Option<&str> {
        let mut all = self.d["gates"].as_object()?.iter();
        all.find(|(_, g)| g.get("sources").is_some())
            .map(|(k, _)| k.as_str())
    }

    /// `kronos_part`: up to `n` parts for a completed gate -> `(new, total)`.
    pub fn kronos_part(&self, p: &mut Profile, key: &str, n: i64) -> Option<(i64, i64)> {
        let k = self.kronos()?;
        let most = self.d["gates"][k]["sources"][key].as_i64()?;
        let rec = &mut p.d["gates"]["gates"][k];
        let have = rec["source"][key].as_i64().unwrap_or(0);
        let got = n.min(most - have);
        if got <= 0 {
            return None;
        }
        rec["source"][key] = json!(have + got);
        let all = rec["source"].as_object().into_iter().flatten();
        let total: i64 = all.filter_map(|(_, v)| v.as_i64()).sum();
        rec["parts"] = (1..=total).collect();
        p.mark_dirty();
        Some((got, total))
    }

    /// `claim_bonus`: the period's bonus of this gate, once (`mark`) -> `(loot, count)`.
    pub fn claim_bonus(
        &self,
        p: &mut Profile,
        settings: &lo_core::settings::Settings,
        key: &str,
        mark: bool,
        now: f64,
    ) -> Option<(String, i64)> {
        let (period, _) = Self::bonus_period(settings, now);
        if p.d["gates"]["bonus"]["period"] != period {
            p.d["gates"]["bonus"] = json!({"period": period, "claimed": []});
            p.mark_dirty();
        }
        let row = self.bonus_selection(settings, now).get(key).cloned()?;
        let taken = p.d["gates"]["bonus"]["claimed"].as_array_mut()?;
        if taken.iter().any(|k| k == key) {
            return None;
        }
        if mark {
            taken.push(json!(key));
            p.mark_dirty();
        }
        Some((row[0].as_str()?.to_string(), row[1].as_i64()?))
    }

    /// The gate played on this map.
    pub fn on_map(&self, map_id: i64) -> Option<&str> {
        let mut all = self.d["gates"].as_object()?.iter();
        let here = |g: &Value| {
            g["maps"]
                .as_array()
                .is_some_and(|m| m.iter().any(|m| *m == map_id))
        };
        all.find(|(_, g)| here(g)).map(|(k, _)| k.as_str())
    }

    /// `wave_map`: the map of the wave (the last one's once all are done).
    pub fn wave_map(&self, key: &str, wave: i64) -> i64 {
        let waves = self.d["gates"][key]["waves"].as_array().unwrap_or(&EMPTY);
        let n = (wave.max(0) as usize).min(waves.len().saturating_sub(1));
        waves.get(n).and_then(|w| w["map"].as_i64()).unwrap_or(0)
    }

    pub fn map_size(&self, map_id: i64) -> (i64, i64) {
        let gate = self.on_map(map_id).unwrap_or("");
        let own = &self.d["gates"][gate]["sizes"][map_id.to_string()];
        (
            own[0].as_i64().unwrap_or(MAP_W),
            own[1].as_i64().unwrap_or(MAP_H),
        )
    }

    fn center(&self, map_id: i64) -> (i64, i64) {
        let (w, h) = self.map_size(map_id);
        (w / 2, h / 2)
    }

    /// `home_portals`: the prepared gates, in the company's X-1.
    pub fn home_portals(&self, p: &Profile, map_id: i64, station: Option<&Value>) -> Vec<Value> {
        let home = home_map(p.d["pilot"].get("factionId").and_then(Value::as_i64));
        if map_id != home {
            return Vec::new();
        }
        let ready = |k: &str| truthy(&p.d["gates"]["gates"][k]["ready"]);
        let all = self.d["gates"]
            .as_object()
            .into_iter()
            .flatten()
            .enumerate();
        all.filter(|(_, (k, _))| ready(k))
            .map(|(i, (k, _))| self.home_portal(p, k, i, home, station))
            .collect()
    }

    /// `home_portal`: beside the base towards the middle of the map, five to a circle, or at its known place.
    fn home_portal(
        &self,
        p: &Profile,
        key: &str,
        i: usize,
        home: i64,
        station: Option<&Value>,
    ) -> Value {
        let g = &self.d["gates"][key];
        let (cx, cy) = ((MAP_W / 2) as f64, (MAP_H / 2) as f64);
        let at = |k: &str, d: f64| station.and_then(|s| s[k].as_f64()).unwrap_or(d);
        let (sx, sy) = (at("posX", cx), at("posY", cy));
        let a = (cy - sy).atan2(cx - sx) + [-0.45, 0.0, 0.45, 0.9, -0.9][i % 5];
        let dist = self.d["portal_distance"].as_f64().unwrap_or(2200.0) + (i / 5) as f64 * 1400.0;
        let company = HOME_MAP.iter().find(|h| h.1 == home).map_or(0, |h| h.0);
        let fixed = &self.d["x1_position"][company.to_string()][key];
        let x = fixed[0].as_i64().unwrap_or((sx + a.cos() * dist) as i64);
        let y = fixed[1].as_i64().unwrap_or((sy + a.sin() * dist) as i64);
        let dest = self.wave_map(
            key,
            p.d["gates"]["gates"][key]["wave"].as_i64().unwrap_or(0),
        );
        let (ax, ay) = self.center(dest);
        json!({"gateId": PORTAL_BASE + g["uid"].as_i64().unwrap_or(0), "x": x, "y": y, "target": dest,
               "designId": g["portal"], "gate": key, "arrival": [ax, ay]})
    }

    /// `spread`: a group's places around a point, not on top of each other; the area grows with the group.
    pub fn spread(
        &self,
        rng: &mut lo_core::pyrandom::Random,
        at: (f64, f64),
        count: i64,
        size: (f64, f64),
    ) -> Vec<(f64, f64)> {
        let of = |v: &Value| v.as_f64().unwrap_or(0.0);
        let (radius, spacing) = (&self.d["group_radius"], of(&self.d["group_spacing"]));
        let r = of(&radius[0]) + of(&radius[1]) * (count.max(0) as f64).sqrt();
        let mut spots: Vec<(f64, f64)> = Vec::new();
        for _ in 0..count {
            let mut spot = at;
            for _ in 0..20 {
                let x = at.0 + rng.uniform(-r, r);
                let y = at.1 + rng.uniform(-r, r);
                spot = (
                    x.max(300.0).min(size.0 - 300.0),
                    y.max(300.0).min(size.1 - 300.0),
                );
                let clear = |p: &(f64, f64)| (spot.0 - p.0).hypot(spot.1 - p.1) >= spacing;
                if spots.iter().all(clear) {
                    break;
                }
            }
            spots.push(spot);
        }
        spots
    }

    /// `exit_portal`: home from the middle of the gate map, or beside the next wave's portal.
    pub fn exit_portal(&self, key: &str, map_id: i64, home: i64, side: bool) -> Value {
        let (x, y) = self.center(map_id);
        let id = PORTAL_BASE + 50 + self.d["gates"][key]["uid"].as_i64().unwrap_or(0);
        json!({"gateId": id, "x": if side { x + 700 } else { x }, "y": y, "target": home, "designId": 1,
               "gate": key, "exit": true, "arrival": "station"})
    }

    /// `next_portal`: to the next wave, on this map or the gate's next one.
    pub fn next_portal(&self, key: &str, map_id: i64, dest: i64) -> Value {
        let g = &self.d["gates"][key];
        let (x, y) = self.center(map_id);
        let (ax, ay) = self.center(dest);
        json!({"gateId": PORTAL_BASE + 100 + g["uid"].as_i64().unwrap_or(0), "x": x - 700, "y": y, "target": dest,
               "designId": g["portal"], "gate": key, "arrival": [ax, ay]})
    }

    /// `register_npcs`: the wave aliens as types of the world.
    pub fn register(&self, types: &mut Map<String, Value>) {
        for (key, g) in self.d["gates"].as_object().into_iter().flatten() {
            for (n, w) in g["waves"].as_array().into_iter().flatten().enumerate() {
                for (i, a) in w["alien_spawns"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    let mut t = json!({
                        "name": a["display_name"], "model": a["type"], "hp": a["hp"], "shield": a["shield"],
                        "damage": a["damage"], "speed": a["speed"], "aggressive": true, "reward": a["reward"],
                        "cargo": a["cargo"], "npc_id": a["npc_id"], "gate": key,
                        "shield_absorb": a.get("shield_absorb").cloned().unwrap_or(json!(GATE_ABSORB)),
                    });
                    if truthy(&a["behavior"]) {
                        t["behavior"] = a["behavior"].clone();
                    }
                    types.insert(crate::gate_run::npc_type(key, n as i64, i), t);
                }
            }
        }
    }

    /// `fresh`: a gate's record in the profile.
    pub fn fresh(&self, key: &str, old: Option<&Value>) -> Value {
        let g = &self.d["gates"][key];
        let next: Vec<Value> = old
            .and_then(|o| o.get("next"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut out = json!({
            "parts": next, "ready": false, "wave": 0,
            "hp": g["hp"].as_i64().unwrap_or(0), "lives_bought": 0,
            "done": old.and_then(|o| o.get("done")).cloned().unwrap_or(json!(0)),
        });
        if g.get("sources").is_some() {
            out["source"] = json!({});
        }
        out
    }

    /// `Gates.d`: the profile's gate section with every gate's record.
    pub fn ensure(&self, p: &mut Profile) {
        if !p.d["gates"].is_object() {
            p.d["gates"] = json!({"energy": 0, "multiplier": 0, "spin": 1,
                                  "log_disk": 0, "voucher": 0, "gates": {}});
        }
        if !p.d["gates"]["gates"].is_object() {
            p.d["gates"]["gates"] = json!({});
        }
        let keys: Vec<String> = self.d["gates"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            let have = p.d["gates"]["gates"].get(&key).is_some();
            if !have {
                let rec = self.fresh(&key, None);
                p.d["gates"]["gates"][&key] = rec;
                p.mark_dirty();
            } else if self.d["gates"][&key].get("sources").is_some()
                && !p.d["gates"]["gates"][&key]["source"].is_object()
            {
                p.d["gates"]["gates"][&key]["source"] = json!({});
            }
        }
    }

    /// `part_ids`: the parts a spin adds to, sorted (`parts_for`: the next gate while one is prepared).
    fn part_ids(&self, p: &Profile, key: Option<&str>) -> Vec<Value> {
        let Some(key) = key else {
            return Vec::new();
        };
        let mut parts: Vec<Value> = self.parts_for(p, key).clone();
        parts.sort_by(|a, b| match (a.as_i64(), b.as_i64()) {
            (Some(x), Some(y)) => x.cmp(&y),
            _ => a.to_string().cmp(&b.to_string()),
        });
        parts
    }

    /// `parts_cmd`: `GalaxyGateBuilderGetGatePartsRequest`.
    pub fn parts_cmd(&self, p: &Profile, f: &Value) -> Msg {
        let gid = f.get("gateId").and_then(Value::as_i64).unwrap_or(0);
        let key = self
            .by_id
            .get(&gid.to_string())
            .and_then(Value::as_str)
            .map(str::to_string);
        (
            "GalaxyGateBuilderGetGatePartsCommand".to_string(),
            json!({
                "gateId": gid,
                "gatePartIds": self.part_ids(p, key.as_deref()),
                "errorCode": if key.is_some() { ERR_NONE } else { ERR_OTHER },
            }),
        )
    }

    /// `life_price`: the next life's price (-1 while the gate is not ready).
    fn life_price(&self, p: &Profile, key: &str) -> i64 {
        let g = &p.d["gates"]["gates"][key];
        if !g["ready"].as_bool().unwrap_or(false) {
            return -1;
        }
        let pr = self.d["life_prices"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let n = g["lives_bought"].as_i64().unwrap_or(0) as usize;
        pr.get(n.min(pr.len().saturating_sub(1)))
            .and_then(Value::as_i64)
            .unwrap_or(-1)
    }

    /// `life_price` with the panel's `gate_price` multiplier.
    fn life_price_scaled(
        &self,
        p: &Profile,
        key: &str,
        settings: &lo_core::settings::Settings,
    ) -> i64 {
        let raw = self.life_price(p, key);
        if raw < 0 {
            -1
        } else {
            crate::upgrades::round_half_even(raw as f64 * settings.multiplier("gate_price", None))
        }
    }

    /// `buy_life`: `GalaxyGateBuilderBuyLifeRequest` (five lives at most, then the fork's refusal).
    #[allow(clippy::too_many_arguments)]
    pub fn buy_life(
        &self,
        shop: &crate::shop::Shop,
        items: &crate::items::ItemData,
        settings: &lo_core::settings::Settings,
        p: &mut Profile,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let gid = f.get("gateId").and_then(Value::as_i64).unwrap_or(0);
        let key = self
            .by_id
            .get(&gid.to_string())
            .and_then(Value::as_str)
            .map(str::to_string);
        let price = key
            .as_deref()
            .map_or(-1, |k| self.life_price_scaled(p, k, settings));
        let command = |p: &Profile, key: Option<&str>, err: i64, price: i64, lives: Value| {
            (
                "GalaxyGateBuilderBuyLifeCommand".to_string(),
                json!({
                    "samples": p.d["gates"]["energy"].clone(),
                    "multiplier": key.map_or(0, |k| self.mult(p, k)),
                    "gateId": gid,
                    "errorCode": err,
                    "lifePrice": price,
                    "money": p.d["pilot"].get("uridium").cloned().unwrap_or(json!(0)),
                    "gateMode": key.unwrap_or("").to_string(),
                    "livesLeft": lives,
                }),
            )
        };
        let Some(k) = key.clone() else {
            return vec![command(p, None, ERR_OTHER, -1, json!(-1))];
        };
        let max = self.d["life_prices"].as_array().map_or(0, Vec::len) as i64;
        let bought = p.d["gates"]["gates"][&k]["lives_bought"]
            .as_i64()
            .unwrap_or(0);
        if price >= 0 && bought >= max {
            return vec![
                crate::shop::Shop::screen("You cannot buy more lives for this gate."),
                command(
                    p,
                    Some(&k),
                    ERR_NONE,
                    price,
                    p.d["gates"]["gates"][&k]["hp"].clone(),
                ),
            ];
        }
        let money = p.d["pilot"]
            .get("uridium")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let err = if price < 0 {
            ERR_OTHER
        } else if money < price {
            1
        } else {
            ERR_NONE
        };
        let mut msgs: Vec<Msg> = Vec::new();
        if err == ERR_NONE {
            p.d["pilot"]["uridium"] = json!(money - price);
            p.d["gates"]["gates"][&k]["hp"] =
                json!(p.d["gates"]["gates"][&k]["hp"].as_i64().unwrap_or(0) + 1);
            p.d["gates"]["gates"][&k]["lives_bought"] = json!(bought + 1);
            p.mark_dirty();
            crate::ranks::money(p, "uridium", -price, "buy_SPECIAL", "", 0, Some(now));
            log(&format!(
                "   {} gate lives bought ({price} U), lives {}",
                self.d["gates"][&k]["name"].as_str().unwrap_or(&k),
                p.d["gates"]["gates"][&k]["hp"].as_i64().unwrap_or(0)
            ));
            msgs.extend(shop.money_msgs(items, p));
        }
        let reply_price = if err == ERR_NONE {
            self.life_price_scaled(p, &k, settings)
        } else {
            price
        };
        msgs.push(command(
            p,
            Some(&k),
            err,
            reply_price,
            p.d["gates"]["gates"][&k]["hp"].clone(),
        ));
        msgs
    }

    /// `setup`: `GalaxyGateBuilderSetupGateRequest`; the gate is prepared (its portal in X-1 is not added yet).
    #[allow(clippy::too_many_arguments)]
    pub fn setup(
        &self,
        tpl: &Value,
        p: &mut Profile,
        settings: &lo_core::settings::Settings,
        cal: &crate::event_calendar::EventCalendar,
        discount: f64,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> (Vec<Msg>, Option<String>) {
        let gid = f.get("gateId").and_then(Value::as_i64).unwrap_or(0);
        let key = self
            .by_id
            .get(&gid.to_string())
            .and_then(Value::as_str)
            .map(str::to_string);
        if key.as_deref().is_none_or(|k| !self.built(p, k)) {
            log(&format!("   gate could not be prepared: {gid}"));
            let cmd = self.info_cmd(tpl, p, settings, cal, discount, now);
            let seen = Self::seen(&cmd.1);
            return (vec![cmd], Some(seen));
        }
        let k = key.unwrap_or_default();
        if !p.d["gates"]["gates"][&k]["ready"]
            .as_bool()
            .unwrap_or(false)
        {
            let hp = settings.count(
                "gate_lives",
                self.d["gates"][&k]["hp"].as_i64().unwrap_or(0),
                None,
            );
            p.d["gates"]["gates"][&k]["ready"] = json!(true);
            p.d["gates"]["gates"][&k]["wave"] = json!(0);
            p.d["gates"]["gates"][&k]["hp"] = json!(hp);
            p.d["gates"]["gates"][&k]["lives_bought"] = json!(0);
        }
        p.mark_dirty();
        let hp = p.d["gates"]["gates"][&k]["hp"].as_i64().unwrap_or(0);
        log(&format!(
            "   {} gate ready: {hp} lives",
            self.d["gates"][&k]["name"].as_str().unwrap_or(&k)
        ));
        (
            vec![(
                "GalaxyGateBuilderSetupGateCommand".to_string(),
                json!({
                    "livesLeft": hp,
                    "lifePrice": self.life_price_scaled(p, &k, settings),
                    "id": gid,
                    "errorCode": 0,
                }),
            )],
            None,
        )
    }

    /// The gate's collected parts; while a built gate is on the map the new parts go to `next` (`Gates.parts`).
    fn parts_for<'a>(&self, p: &'a Profile, key: &str) -> &'a Vec<Value> {
        let g = &p.d["gates"]["gates"][key];
        let field = if g["ready"].as_bool().unwrap_or(false) {
            "next"
        } else {
            "parts"
        };
        g[field].as_array().unwrap_or(&EMPTY)
    }

    pub(crate) fn built(&self, p: &Profile, key: &str) -> bool {
        self.parts_for(p, key).len() >= self.d["gates"][key]["part"].as_i64().unwrap_or(0) as usize
    }

    /// `state`: 0 in progress, 1 finished (built and not prepared).
    fn state(&self, p: &Profile, key: &str) -> i64 {
        let ready = p.d["gates"]["gates"][key]["ready"]
            .as_bool()
            .unwrap_or(false);
        i64::from(self.built(p, key) && !ready)
    }

    fn mult(&self, p: &Profile, key: &str) -> i64 {
        if ["alpha", "beta", "gamma"].contains(&key) {
            p.d["gates"]["multiplier"].as_i64().unwrap_or(0)
        } else {
            p.d["gates"]["gates"][key]
                .get("multiplier")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        }
    }

    /// `sub_waves`: the client's wave counter after `n` main waves.
    pub(crate) fn sub_waves(&self, key: &str, n: i64) -> i64 {
        let waves = self.d["gates"][key]["waves"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        waves
            .iter()
            .take(n.max(0) as usize)
            .map(|w| {
                let sum: i64 = w
                    .get("group_counter")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_i64).sum())
                    .unwrap_or_else(|| w["groups"].as_array().map_or(0, |a| a.len() as i64));
                sum + i64::from(w["alien_spawns"].as_array().into_iter().flatten().any(|a| {
                    a.get("permanent")
                        .is_some_and(|v| v.as_bool().unwrap_or(false))
                }))
            })
            .sum()
    }

    /// The window's percentages (`percentages`: total 100, largest remainder).
    fn percentages(&self, settings: &lo_core::settings::Settings) -> Map<String, Value> {
        let f = settings.multiplier("gate_part", None);
        let raw: Vec<(i64, f64)> = self.d["probability"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let c = r[0].as_i64()?;
                let w = r[1].as_f64()? * if c == 4 { f } else { 1.0 };
                Some((c, w))
            })
            .collect();
        let tot: f64 = raw.iter().map(|(_, w)| w).sum();
        let tot = if tot == 0.0 { 1.0 } else { tot };
        let parts: Vec<(i64, f64)> = raw.iter().map(|(c, w)| (*c, 100.0 * w / tot)).collect();
        let mut out: Map<String, Value> = parts
            .iter()
            .map(|(c, v)| (c.to_string(), json!(*v as i64)))
            .collect();
        let given: i64 = out.values().filter_map(Value::as_i64).sum();
        let mut rest: Vec<(i64, f64)> = parts.iter().map(|(c, v)| (*c, v - v.floor())).collect();
        rest.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        for (c, _) in rest.into_iter().take((100 - given).max(0) as usize) {
            let n = out.get(&c.to_string()).and_then(Value::as_i64).unwrap_or(0) + 1;
            out.insert(c.to_string(), json!(n));
        }
        out
    }

    /// `bonus_period`: (index, end) of the timed bonuses, aligned to local midnight.
    pub fn bonus_period(settings: &lo_core::settings::Settings, now: f64) -> (i64, f64) {
        let hours = settings
            .get("gate_bonus_hours")
            .as_i64()
            .unwrap_or(24)
            .max(1);
        let span = (hours * 3600) as f64;
        let off = lo_core::pytime::utc_offset(now) as f64;
        let idx = ((now + off) / span).floor() as i64;
        (idx, (idx + 1) as f64 * span - off)
    }

    /// `bonus_selection`: this period's bonus gates -> {gate: (loot, count)}.
    pub fn bonus_selection(
        &self,
        settings: &lo_core::settings::Settings,
        now: f64,
    ) -> Map<String, Value> {
        let n = settings.get("gate_bonus_count").as_i64().unwrap_or(0);
        let gates: Vec<String> = self.d["bonus"]["gates"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|g| self.d["gates"].get(*g).is_some())
            .map(str::to_string)
            .collect();
        let pool: Vec<Value> = self.d["bonus"]["rewards"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if n <= 0 || gates.is_empty() || pool.is_empty() {
            return Map::new();
        }
        let (idx, _) = Self::bonus_period(settings, now);
        let hours = settings
            .get("gate_bonus_hours")
            .as_i64()
            .unwrap_or(24)
            .max(1);
        let mut rng =
            lo_core::pyrandom::Random::from_str_seed(&format!("kapi-bonus-{hours}-{idx}"));
        let pick = rng.sample(&gates, (n as usize).min(gates.len()));
        let loots = if pool.len() >= pick.len() {
            rng.sample(&pool, pick.len())
        } else {
            pick.iter()
                .map(|_| rng.choice(&pool).clone())
                .collect::<Vec<_>>()
        };
        let mult = settings.multiplier("gate_bonus_multiplier", None);
        let mut pick_iter = pick.into_iter();
        let mut out = Map::new();
        for row in loots {
            let Some(g) = pick_iter.next() else { break };
            let n = row[1]
                .as_i64()
                .or_else(|| {
                    row[1].as_array().map(|r| {
                        rng.randint(
                            r.first().and_then(Value::as_i64).unwrap_or(0),
                            r.get(1).and_then(Value::as_i64).unwrap_or(0),
                        )
                    })
                })
                .unwrap_or(1);
            let count = if n <= 1 || mult == 1.0 {
                n
            } else {
                1.max(crate::upgrades::round_half_even(n as f64 * mult))
            };
            out.insert(g, json!([row[0].as_str().unwrap_or("").to_string(), count]));
        }
        out
    }

    /// `bonus_modules`: the gate's timed bonus (or []).
    fn bonus_modules(
        &self,
        p: &Profile,
        key: &str,
        settings: &lo_core::settings::Settings,
        now: f64,
    ) -> Value {
        let sel = self.bonus_selection(settings, now);
        let Some(row) = sel.get(key) else {
            return json!([]);
        };
        let taken =
            p.d.get("gates")
                .and_then(|g| g.get("bonus"))
                .and_then(|b| b.get("claimed"))
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(key)));
        let (_, end) = Self::bonus_period(settings, now);
        json!([{
            "_": "GalaxyGateBuilderBonusGGRewardModule",
            "claimed": taken,
            "countdown": (end - now).max(0.0) as i64,
            "lootId": row[0],
            "amount": row[1],
        }])
    }

    /// The energy price and whether the gate weekend is on (`energy_price`).
    fn energy_price(
        &self,
        settings: &lo_core::settings::Settings,
        cal: &crate::event_calendar::EventCalendar,
        discount: f64,
        now: f64,
    ) -> (i64, bool) {
        let sale = cal.is_active("gate_weekend", now);
        let weekend = if sale {
            self.d["weekend_discount"].as_f64().unwrap_or(0.0)
        } else {
            0.0
        };
        let base = self.d["energy_price"].as_f64().unwrap_or(0.0);
        let f = (1.0 - discount - weekend) * settings.multiplier("gate_price", None);
        (crate::upgrades::round_half_even(base * f), sale)
    }

    /// `gate_module`: a template gate with the profile's values.
    #[allow(clippy::too_many_arguments)]
    fn gate_module(
        &self,
        tpl: &Value,
        key: &str,
        p: &Profile,
        settings: &lo_core::settings::Settings,
        now: f64,
    ) -> Value {
        let g = &self.d["gates"][key];
        let mut out = tpl.as_object().cloned().unwrap_or_default();
        if out
            .get("probabilityModules")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
            && settings.multiplier("gate_part", None) != 1.0
        {
            let pct = self.percentages(settings);
            let mods: Vec<Value> = out["probabilityModules"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| {
                    let mut m = m.as_object().cloned().unwrap_or_default();
                    let cat = m.get("category").and_then(Value::as_i64).unwrap_or(0);
                    let v = pct
                        .get(&cat.to_string())
                        .cloned()
                        .unwrap_or_else(|| m.get("percentage").cloned().unwrap_or(json!(0)));
                    m.insert("percentage".into(), v);
                    Value::Object(m)
                })
                .collect();
            out.insert("probabilityModules".into(), Value::Array(mods));
        }
        let prof = &p.d["gates"]["gates"][key];
        let wave = prof["wave"].as_i64().unwrap_or(0);
        let ready = prof["ready"].as_bool().unwrap_or(false);
        out.insert("currPart".into(), json!(self.parts_for(p, key).len()));
        out.insert("currWave".into(), json!(self.sub_waves(key, wave)));
        out.insert("state".into(), json!(self.state(p, key)));
        out.insert(
            "livesLeft".into(),
            if ready { prof["hp"].clone() } else { json!(-1) },
        );
        out.insert(
            "lifePrice".into(),
            json!(if ready {
                let pr = self.d["life_prices"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let n = prof["lives_bought"].as_i64().unwrap_or(0) as usize;
                let raw = pr
                    .get(n.min(pr.len().saturating_sub(1)))
                    .and_then(Value::as_i64)
                    .unwrap_or(-1);
                if raw < 0 {
                    -1
                } else {
                    crate::upgrades::round_half_even(
                        raw as f64 * settings.multiplier("gate_price", None),
                    )
                }
            } else {
                -1
            }),
        );
        out.insert("multiplier".into(), json!(self.mult(p, key)));
        out.insert("mode".into(), json!(key));
        out.insert("id".into(), g["uid"].clone());
        out.insert(
            "bonusGGRewardModules".into(),
            self.bonus_modules(p, key, settings, now),
        );
        if g.get("sources").is_some() {
            let source = prof.get("source").and_then(Value::as_object);
            let rows: Vec<Value> = g["sources"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, n)| {
                    json!({
                        "_": "GalaxyGateBuilderMultiGateProgressModule",
                        "total": n,
                        "current": source.and_then(|s| s.get(k)).and_then(Value::as_i64).unwrap_or(0),
                        "name": self.d["gates"][k]["name"].as_str().unwrap_or(k).replace(" Gate", ""),
                    })
                })
                .collect();
            out.insert("multiGateProgressModules".into(), Value::Array(rows));
            out.insert("probabilityModules".into(), json!([]));
        }
        Value::Object(out)
    }

    /// `seen`: the compared section of the info command (`Gates.seen`), without the bonus countdowns.
    pub fn seen(cmd: &Value) -> String {
        let mut gates = cmd["gates"].clone();
        for g in gates.as_array_mut().into_iter().flatten() {
            if let Some(list) = g
                .get_mut("bonusGGRewardModules")
                .and_then(Value::as_array_mut)
            {
                for m in list {
                    if let Some(o) = m.as_object_mut() {
                        o.shift_remove("countdown");
                    }
                }
            }
        }
        lo_core::pyjson::dumps_compact(&json!([gates, cmd["samples"]]))
    }

    /// `info_cmd`: `GalaxyGateBuilderInfoCommand` from the recorded template, values from the profile.
    #[allow(clippy::too_many_arguments)]
    pub fn info_cmd(
        &self,
        tpl: &Value,
        p: &Profile,
        settings: &lo_core::settings::Settings,
        cal: &crate::event_calendar::EventCalendar,
        discount: f64,
        now: f64,
    ) -> Msg {
        let mut t = tpl.clone();
        if let Some(o) = t.as_object_mut() {
            o.shift_remove("_m");
        }
        let (price, sale) = self.energy_price(settings, cal, discount, now);
        let mut gates: Vec<Value> = Vec::new();
        let mut have: std::collections::HashSet<String> = std::collections::HashSet::new();
        for m in t["gates"].as_array().into_iter().flatten() {
            let key = m
                .get("id")
                .and_then(Value::as_i64)
                .and_then(|id| self.by_id.get(&id.to_string()))
                .and_then(Value::as_str)
                .map(str::to_string);
            match key {
                Some(key) => {
                    gates.push(self.gate_module(m, &key, p, settings, now));
                    have.insert(key);
                }
                None => gates.push(m.clone()),
            }
        }
        let keys: Vec<String> = self.d["gates"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        for key in keys {
            if have.contains(&key) {
                continue;
            }
            let tpl = json!({
                "_": "GalaxyGateBuilderGateModule",
                "bonusGGRewardModules": [], "currWave": 0, "mode": key, "currPart": 0,
                "boosts": [], "state": 0, "probabilityModules": [], "lifePrice": -1, "id": 0,
                "multiplier": 0, "multiGateProgressModules": [], "livesLeft": -1,
            });
            gates.push(self.gate_module(&tpl, &key, p, settings, now));
        }
        let money = p.d["pilot"].get("uridium").cloned().unwrap_or(json!(0));
        let spin = p.d["gates"]["spin"].clone();
        if let Some(o) = t.as_object_mut() {
            o.insert("gates".into(), Value::Array(gates));
            o.insert("samples".into(), p.d["gates"]["energy"].clone());
            o.insert("money".into(), money);
            o.insert("energy_cost".into(), json!(price));
            o.insert("spinOnSale".into(), json!(sale));
            o.insert("spinamount_selected".into(), spin);
            o.insert("spinAmounts".into(), self.d["spin_amounts"].clone());
            o.insert(
                "galaxyGateDay".into(),
                json!(cal.is_active("gg_double_reward", now)),
            );
        }
        ("GalaxyGateBuilderInfoCommand".to_string(), t)
    }

    fn set_mult(&self, p: &mut Profile, key: &str, n: i64) {
        if ["alpha", "beta", "gamma"].contains(&key) {
            p.d["gates"]["multiplier"] = json!(n);
        } else {
            p.d["gates"]["gates"][key]["multiplier"] = json!(n);
        }
        p.mark_dirty();
    }

    /// `ammo_type`: the ammo result's client type (battery, rocket, mine).
    fn ammo_type(loot: &str) -> i64 {
        if loot.starts_with("ammunition_rocket_") {
            2
        } else if loot.starts_with("ammunition_mine_") {
            3
        } else {
            1
        }
    }

    /// `draw`: one spin -> result records (`Kapilar.draw`), updating the parts and multipliers.
    fn draw(
        &self,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        key: &str,
        use_mult: bool,
        grants: &mut std::collections::BTreeMap<String, i64>,
        settings: &lo_core::settings::Settings,
    ) -> Vec<Spin> {
        let mut key = key.to_string();
        let mut g = self.d["gates"][&key].clone();
        let abg = ["alpha", "beta", "gamma"];
        let mut wts: Vec<(i64, f64)> = self.d["probability"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| Some((r[0].as_i64()?, r[1].as_f64()?)))
            .map(|(c, w)| {
                (
                    c,
                    w * if c == 4 {
                        settings.multiplier("gate_part", None)
                    } else {
                        1.0
                    },
                )
            })
            .collect();
        let gm = &p.d["ship"];
        let nano = gm.get("nanoHull").and_then(Value::as_i64).unwrap_or(0);
        let max_nano = gm.get("maxNanoHull").and_then(Value::as_i64).unwrap_or(0);
        if nano + grants.get("nano").copied().unwrap_or(0) >= max_nano {
            wts.retain(|(c, _)| *c != 5);
        }
        let total: f64 = wts.iter().map(|(_, w)| w).sum();
        let mut r = rng.uniform(0.0, total);
        let mut cat = 1;
        for (c, w) in &wts {
            r -= w;
            if r < 0.0 {
                cat = *c;
                break;
            }
        }
        let mk = key.clone();
        if cat == 4 && abg.contains(&key.as_str()) {
            key = rng.choice(&abg).to_string();
            g = self.d["gates"][&key].clone();
        }
        let held = self.mult(p, &mk);
        let max_mult = self.d["max_multiplier"].as_i64().unwrap_or(5);
        if cat == 4 && held > 0 && (use_mult || held >= max_mult) {
            let mult = held + 1;
            let have: Vec<i64> = self
                .parts_for(p, &key)
                .iter()
                .filter_map(Value::as_i64)
                .collect();
            let part_n = g["part"].as_i64().unwrap_or(0);
            let missing: Vec<i64> = (1..=part_n).filter(|i| !have.contains(i)).collect();
            let take = (mult as usize).min(missing.len());
            let new = rng.sample(&missing, take);
            self.set_mult(p, &mk, 0);
            if let Some(a) = p.d["gates"]["gates"][&key]["parts"].as_array_mut() {
                a.extend(new.iter().map(|i| json!(i)));
            }
            p.mark_dirty();
            let base = have.len() as i64;
            let gid = g["uid"].as_i64().unwrap_or(0);
            let mut out: Vec<Spin> = new
                .iter()
                .enumerate()
                .map(|(i, pid)| Spin::Part {
                    part_id: *pid,
                    duplicate: false,
                    current: base + i as i64 + 1,
                    gate_id: gid,
                    mult,
                })
                .collect();
            let left = mult - new.len() as i64;
            if left > 0 {
                let row = rng
                    .choice(
                        self.d["ammunition"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or(&[]),
                    )
                    .clone();
                let loot = row[0].as_str().unwrap_or("").to_string();
                let amount = row[2].as_i64().unwrap_or(0) * left;
                *grants.entry(loot.clone()).or_insert(0) += amount;
                out.push(Spin::Loot {
                    kind: Self::ammo_type(&loot),
                    item_id: row[1].as_i64().unwrap_or(0),
                    amount,
                    mult: left,
                });
            }
            return out;
        }
        if cat == 4 {
            let part_n = g["part"].as_i64().unwrap_or(1);
            let mut pid = rng.randint(1, part_n);
            let have: Vec<i64> = self
                .parts_for(p, &key)
                .iter()
                .filter_map(Value::as_i64)
                .collect();
            let missing: Vec<i64> = (1..=part_n).filter(|i| !have.contains(i)).collect();
            let chance = settings.get("duplicate_to_missing").as_f64().unwrap_or(0.0) / 100.0;
            if have.contains(&pid) && !missing.is_empty() && rng.random() < chance {
                pid = *rng.choice(&missing);
            }
            let dup = have.contains(&pid);
            if dup {
                let n = max_mult.min(held + 1);
                self.set_mult(p, &mk, n);
            } else if let Some(a) = p.d["gates"]["gates"][&key]["parts"].as_array_mut() {
                a.push(json!(pid));
            }
            p.mark_dirty();
            let current = self.parts_for(p, &key).len() as i64;
            return vec![Spin::Part {
                part_id: pid,
                duplicate: dup,
                current,
                gate_id: g["uid"].as_i64().unwrap_or(0),
                mult: 1,
            }];
        }
        let mut mult = 1;
        if held > 0 && (use_mult || held >= max_mult) {
            mult = held + 1;
            self.set_mult(p, &mk, 0);
        }
        if cat == 1 {
            let row = rng
                .choice(
                    self.d["ammunition"]
                        .as_array()
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                )
                .clone();
            let loot = row[0].as_str().unwrap_or("").to_string();
            let amount = row[2].as_i64().unwrap_or(0) * mult;
            *grants.entry(loot.clone()).or_insert(0) += amount;
            return vec![Spin::Loot {
                kind: Self::ammo_type(&loot),
                item_id: row[1].as_i64().unwrap_or(0),
                amount,
                mult,
            }];
        }
        if cat == 2 {
            let lo = self.d["xenomit"][0].as_i64().unwrap_or(0);
            let hi = self.d["xenomit"][1].as_i64().unwrap_or(0);
            let amount = rng.randint(lo, hi) * mult;
            *grants.entry("xenomit".into()).or_insert(0) += amount;
            return vec![Spin::Loot {
                kind: 4,
                item_id: 4,
                amount,
                mult,
            }];
        }
        if cat == 3 {
            *grants.entry("voucher".into()).or_insert(0) += mult;
            return vec![Spin::Loot {
                kind: 5,
                item_id: 1,
                amount: mult,
                mult,
            }];
        }
        if cat == 5 {
            let lo = self.d["nano_hull"][0].as_i64().unwrap_or(0);
            let hi = self.d["nano_hull"][1].as_i64().unwrap_or(0);
            let amount = rng.randint(lo, hi) / 1000 * 1000 * mult;
            *grants.entry("nano".into()).or_insert(0) += amount;
            return vec![Spin::Loot {
                kind: 7,
                item_id: 1,
                amount,
                mult,
            }];
        }
        *grants.entry("log_disk".into()).or_insert(0) += mult;
        vec![Spin::Loot {
            kind: 8,
            item_id: 1,
            amount: mult,
            mult,
        }]
    }

    /// `merge`: the results as the client's log lines.
    fn merge(&self, results: &[Spin], p: &Profile, now: f64) -> Vec<Value> {
        let date = (now * 1000.0) as i64;
        let mut out: Vec<Value> = Vec::new();
        let mut order: Vec<(i64, i64, i64)> = Vec::new();
        let mut loot: Vec<Value> = Vec::new();
        let mut spins: Vec<i64> = Vec::new();
        for r in results {
            match r {
                Spin::Part {
                    part_id,
                    duplicate,
                    current,
                    gate_id,
                    mult,
                } => {
                    let key = self.by_id.get(&gate_id.to_string()).and_then(Value::as_str);
                    let done = key.is_some_and(|k| {
                        *current >= self.d["gates"][k]["part"].as_i64().unwrap_or(0)
                            && !p.d["gates"]["gates"][k]["ready"].as_bool().unwrap_or(false)
                    });
                    out.push(json!({
                        "_": "GalaxyGateBuilderPartItemModule",
                        "type": 6, "date": date, "livesLeft": -1, "gate_id": gate_id,
                        "state": i64::from(done), "multiplier_used": mult - 1,
                        "current": current, "part_id": part_id, "duplicate": duplicate,
                        "lifePrice": -1,
                    }));
                }
                Spin::Loot {
                    kind,
                    item_id,
                    amount,
                    mult,
                } => {
                    let k = (*kind, *item_id, *mult);
                    let idx = match order.iter().position(|x| *x == k) {
                        Some(i) => i,
                        None => {
                            order.push(k);
                            let cls = if *kind == 1 {
                                "GalaxyGateBuilderBatteryItemModule"
                            } else {
                                "GalaxyGateBuilderLootItemModule"
                            };
                            let mut m = json!({
                                "_": cls, "type": kind, "date": date,
                                "multiplier_used": mult - 1, "item_id": item_id,
                                "spins": 0, "multiplier_amount": if *mult > 1 { *mult } else { 0 },
                                "amount": 0,
                            });
                            if *kind == 1 {
                                m["defaultOutput"] = json!(false);
                            }
                            loot.push(m);
                            out.push(Value::Null);
                            spins.push(0);
                            order.len() - 1
                        }
                    };
                    spins[idx] += 1;
                    loot[idx]["amount"] = json!(loot[idx]["amount"].as_i64().unwrap_or(0) + amount);
                }
            }
        }
        let mut li = 0;
        for slot in out.iter_mut() {
            if slot.is_null() {
                let mut m = loot[li].clone();
                m["spins"] = json!(spins[li]);
                *slot = m;
                li += 1;
            }
        }
        out
    }

    /// `give`: the rewards into the profile -> client updates.
    #[allow(clippy::too_many_arguments)]
    pub fn give(
        &self,
        shop: &crate::shop::Shop,
        items: &crate::items::ItemData,
        modules: &crate::ship_module::ShipModules,
        settings: &lo_core::settings::Settings,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        menu: &Map<String, Value>,
        grants: &std::collections::BTreeMap<String, i64>,
    ) -> Vec<Msg> {
        let mut msgs: Vec<Msg> = Vec::new();
        for (loot, n) in grants {
            if loot.starts_with("ammunition_") {
                let total = p.add_ammo(loot, *n as f64).round() as i64;
                if let Some(st) = crate::shop::ammo_menu_status(items, p, menu, loot) {
                    msgs.push(("MenuItemStatusCommand".to_string(), Value::Object(st)));
                }
                let iid = shop.item_id(p, loot);
                msgs.push(shop.inv_item(p, iid, loot, total, 0, None));
                msgs.push(crate::shop::Shop::pack(vec![
                    shop.hangar_item(items, modules, p, rng, iid, loot, total, 0, None),
                ]));
                let (name, line) = crate::shop::loot_line(items, loot, *n);
                msgs.push((name.to_string(), line));
            }
        }
        let n = grants.get("xenomit").copied().unwrap_or(0);
        if n > 0 {
            let totals = p.add_ores(&[(3, n)], settings);
            msgs.push((
                "AttributeOreCountUpdateCommand".to_string(),
                json!({"oreCountList": totals}),
            ));
            msgs.push(shop.ore_pack(items, modules, p, rng, &[3]));
        }
        let voucher = grants.get("voucher").copied().unwrap_or(0);
        let log_disk = grants.get("log_disk").copied().unwrap_or(0);
        let energy = grants.get("energy").copied().unwrap_or(0);
        p.d["gates"]["voucher"] = json!(p.d["gates"]["voucher"].as_i64().unwrap_or(0) + voucher);
        p.d["gates"]["log_disk"] = json!(p.d["gates"]["log_disk"].as_i64().unwrap_or(0) + log_disk);
        p.d["gates"]["energy"] = json!(p.d["gates"]["energy"].as_i64().unwrap_or(0) + energy);
        p.mark_dirty();
        if let Some(n) = grants.get("nano").copied().filter(|n| *n > 0) {
            let gm = &mut p.d["ship"];
            let cur = gm.get("nanoHull").and_then(Value::as_i64).unwrap_or(0);
            let max = gm.get("maxNanoHull").and_then(Value::as_i64).unwrap_or(0);
            gm["nanoHull"] = json!(max.min(cur + n));
            msgs.push((
                "HitpointInfoCommand".to_string(),
                json!({
                    "hitpoints": gm.get("hitPoints").and_then(Value::as_i64).unwrap_or(0),
                    "hitpointsMax": gm.get("hitMax").and_then(Value::as_i64).unwrap_or(0),
                    "nanoHull": gm["nanoHull"],
                    "nanoHullMax": max,
                }),
            ));
            p.mark_dirty();
        }
        msgs
    }

    /// `spin`: `GalaxyGateBuilderMultiEnergyRequest`, free energy first then uridium.
    #[allow(clippy::too_many_arguments)]
    pub fn spin(
        &self,
        shop: &crate::shop::Shop,
        items: &crate::items::ItemData,
        modules: &crate::ship_module::ShipModules,
        settings: &lo_core::settings::Settings,
        cal: &crate::event_calendar::EventCalendar,
        discount: f64,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        menu: &Map<String, Value>,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let gid = f.get("gateId").and_then(Value::as_i64).unwrap_or(0);
        let n = f.get("spinAmount").and_then(Value::as_i64).unwrap_or(0);
        let key = self
            .by_id
            .get(&gid.to_string())
            .and_then(Value::as_str)
            .map(str::to_string);
        let abg = ["alpha", "beta", "gamma"];
        let reply =
            |p: &Profile, key: Option<&str>, items: Vec<Value>, err: i64, extra: Vec<Msg>| {
                let mut msgs = vec![(
                    "GalaxyGateBuilderMultiEnergyCommand".to_string(),
                    json!({
                        "gatePartIds": self.part_ids(p, key),
                        "items": items,
                        "spinamount_selected": n,
                        "errorCode": err,
                        "money": p.d["pilot"].get("uridium").cloned().unwrap_or(json!(0)),
                        "multiplier": key.map_or(0, |k| self.mult(p, k)),
                        "gateMode": key.unwrap_or("").to_string(),
                        "samples": p.d["gates"]["energy"].clone(),
                    }),
                )];
                msgs.extend(extra);
                msgs
            };
        let not_producible = key
            .as_deref()
            .is_some_and(|k| self.d["gates"][k].get("not_producible").is_some());
        if key.is_none() || n <= 0 || not_producible {
            log(&format!("   gate builder: no spin (gate {gid}, {n})"));
            return reply(p, key.as_deref(), Vec::new(), ERR_OTHER, Vec::new());
        }
        let key = key.unwrap_or_default();
        let group: Vec<String> = if abg.contains(&key.as_str()) {
            abg.iter().map(|k| k.to_string()).collect()
        } else {
            vec![key.clone()]
        };
        let was_built: Vec<bool> = group.iter().map(|k| self.built(p, k)).collect();
        let (price, _sale) = self.energy_price(settings, cal, discount, now);
        let energy = p.d["gates"]["energy"].as_i64().unwrap_or(0);
        let free = n.min(energy);
        let cost = (n - free) * price;
        let money = p.d["pilot"]
            .get("uridium")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if money < cost {
            log(&format!("   gate builder: not enough uridium ({cost} U)"));
            return reply(p, Some(&key), Vec::new(), 1, Vec::new());
        }
        let mut results: Vec<Spin> = Vec::new();
        let mut grants: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
        let mut used = 0i64;
        for _ in 0..n {
            let built_now = group
                .iter()
                .zip(&was_built)
                .any(|(k, was)| !was && self.built(p, k));
            if built_now {
                break;
            }
            used += 1;
            let use_mult = f.get("useMultiplier").is_some_and(truthy);
            results.extend(self.draw(p, rng, &key, use_mult, &mut grants, settings));
        }
        let free = used.min(p.d["gates"]["energy"].as_i64().unwrap_or(0));
        let cost = (used - free) * price;
        p.d["gates"]["energy"] = json!(p.d["gates"]["energy"].as_i64().unwrap_or(0) - free);
        let money = p.d["pilot"]
            .get("uridium")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        p.d["pilot"]["uridium"] = json!(money - cost);
        p.mark_dirty();
        crate::ranks::money(
            p,
            "uridium",
            -cost,
            "buy_SPECIAL",
            "",
            used - free,
            Some(now),
        );
        let mut msgs = shop.money_msgs(items, p);
        msgs.extend(self.give(shop, items, modules, settings, p, rng, menu, &grants));
        let merged = self.merge(&results, p, now);
        let parts: Vec<String> = group
            .iter()
            .map(|k| {
                format!(
                    "{k} {}/{}",
                    self.parts_for(p, k).len(),
                    self.d["gates"][k]["part"].as_i64().unwrap_or(0)
                )
            })
            .collect();
        let grant_s: Vec<String> = grants.iter().map(|(k, v)| format!("{k} {v}")).collect();
        log(&format!(
            "   gate builder {key}: {used} spins ({free} free, {cost} U), part {}, multiplier {}: {}",
            parts.join(", "),
            self.mult(p, &key),
            grant_s.join(", ")
        ));
        for (k, was) in group.iter().zip(&was_built) {
            if !was && self.built(p, k) {
                log(&format!(
                    "   {} gate built",
                    self.d["gates"][k]["name"].as_str().unwrap_or(k)
                ));
            }
        }
        let sync: Vec<Msg> = group
            .iter()
            .filter(|k| **k != key)
            .map(|k| {
                let pr = self.d["life_prices"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let n = p.d["gates"]["gates"][k]["lives_bought"]
                    .as_i64()
                    .unwrap_or(0) as usize;
                let ready = p.d["gates"]["gates"][k]["ready"].as_bool().unwrap_or(false);
                let raw = if ready {
                    pr.get(n.min(pr.len().saturating_sub(1)))
                        .and_then(Value::as_i64)
                        .unwrap_or(-1)
                } else {
                    -1
                };
                let life = if raw < 0 {
                    -1
                } else {
                    crate::upgrades::round_half_even(
                        raw as f64 * settings.multiplier("gate_price", None),
                    )
                };
                let lives = if p.d["gates"]["gates"][k]["ready"].as_bool().unwrap_or(false) {
                    p.d["gates"]["gates"][k]["hp"].clone()
                } else {
                    json!(-1)
                };
                (
                    "GalaxyGateBuilderBuyLifeCommand".to_string(),
                    json!({
                        "samples": p.d["gates"]["energy"].clone(),
                        "multiplier": self.mult(p, k),
                        "gateId": self.d["gates"][k]["uid"].clone(),
                        "errorCode": 0,
                        "lifePrice": life,
                        "money": p.d["pilot"].get("uridium").cloned().unwrap_or(json!(0)),
                        "gateMode": k,
                        "livesLeft": lives,
                    }),
                )
            })
            .collect();
        reply(p, Some(&key), merged, 0, {
            let mut all = msgs;
            all.extend(sync);
            all
        })
    }

    /// `save_spin`: the spin amount chosen in the builder (no reply).
    pub fn save_spin(&self, p: &mut Profile, f: &Value) {
        let n = f.get("spinAmount").cloned().unwrap_or(Value::Null);
        let allowed = self.d["spin_amounts"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|v| *v == n);
        if allowed {
            p.d["gates"]["spin"] = n;
            p.mark_dirty();
        }
    }
}
