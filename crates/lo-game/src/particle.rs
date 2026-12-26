//! Particle weapons and Singularity Drive (`particle.py`): the profile side — the cannons', breakers', drives' and
//! lenses' instances (rolls, sub-attributes, rerolls, recycling) and the Restabilize and LockAttribute windows.
//! The flight side (`Shot`: slugs, GSP, the visual effects) comes with the world.

use crate::inventory;
use crate::items::ItemData;
use crate::ship_module::{ShipModules, py_round2};
use crate::upgrades;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};

/// The client's attack types.
pub const CANNON_ATTACK: i64 = 21;
pub const DRIVE_ATTACK: i64 = 22;
/// VisualEffectType / VisualModifier of the cannons.
pub const VE_THERMAL: i64 = 8;
pub const VE_ELECTRO: i64 = 9;
pub const VM_CORROSIVE: i64 = 146;
/// CooldownType (the shortcut bar's groups).
pub const COOLDOWN_CANNON: i64 = 60;
pub const COOLDOWN_DRIVE: i64 = 61;
/// The automatic-fire CPUs (`equipment_extra_cpu_rg-sl`, `equipment_extra_cpu_ags-x`).
pub const CPU_CANNON: &str = "equipment_extra_cpu_rg-sl";
pub const CPU_DRIVE: &str = "equipment_extra_cpu_ags-x";
/// The ship fields the drives and lenses change.
pub const DRIVE_SHIP_KEYS: [(&str, &str); 6] = [
    ("drive_experience", "ep"),
    ("drive_honour", "honor"),
    ("drive_evasion", "evasion"),
    ("experience", "ep"),
    ("honour", "honor"),
    ("hitpoints", "hp"),
];

/// `slot_of`: the ship slot an item's loot id belongs to.
pub fn slot_of(loot: &str) -> Option<&'static str> {
    for (prefix, slot) in [
        ("equipment_weapon_cannon_", "cannon"),
        ("equipment_cannon_shield_", "cannonShield"),
        ("equipment_weapon_drive_", "drive"),
        ("equipment_lens_", "lens"),
    ] {
        if loot.starts_with(prefix) {
            return Some(slot);
        }
    }
    None
}

/// What a ship's drives do together: how many, the damage of a second, the field's radius, the best one's look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrivePower {
    pub count: i64,
    pub damage: f64,
    pub area: f64,
    pub best: i64,
}

/// A Singularity Drive's field once the Strike Resonator changed it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    pub sec: f64,
    pub damage: f64,
    pub area: f64,
    pub slow: f64,
    pub follows: bool,
    /// Aftershock: the damage at the end, and its reach.
    pub after: Option<(f64, f64)>,
}

/// `resonate`: `strike` has the resonator's values in percent, by name.
pub fn resonate(damage: f64, area: f64, sec: f64, strike: &[(String, f64)]) -> Field {
    let get = |k: &str| strike.iter().find(|a| a.0 == k).map(|a| a.1);
    let mut f = Field {
        sec,
        damage,
        area,
        slow: 0.0,
        follows: false,
        after: None,
    };
    if strike.is_empty() {
        return f;
    }
    let own = get("damage").unwrap_or(0.0) + get("ship").unwrap_or(0.0);
    let mut total = 1.0 + own / 100.0;
    if let Some(v) = get("collapse") {
        (f.sec, total) = (sec * 0.9, total * (1.0 + v / 100.0));
    } else if let Some(v) = get("evernight") {
        (f.sec, total) = (sec * 1.5, total * (1.0 + v / 100.0));
    } else if let Some(v) = get("aftershock") {
        total *= 1.0 + v / 100.0;
    }
    f.damage = damage * total * sec / f.sec;
    f.area = area * (1.0 + get("expansion").unwrap_or(0.0) / 100.0);
    if get("aftershock").is_some() {
        f.after = Some((f.damage * 0.25 * f.sec, f.area * 1.5));
        f.damage *= 0.75;
    }
    f.slow = get("stagnation").unwrap_or(0.0) / 100.0;
    if let Some(v) = get("adhesion") {
        f.follows = true;
        f.damage *= 1.0 - v / 100.0;
    }
    f
}

/// `is_item`: a cannon, breaker, drive or lens.
pub fn is_item(loot: &str) -> bool {
    slot_of(loot).is_some()
}

/// `SHIP_SLOTS`: the client's ship field holding the slot count.
fn ship_slot_field(slot: &str) -> &'static str {
    match slot {
        "cannon" => "cannons",
        "cannonShield" => "cannon_shields",
        "drive" => "drives",
        _ => "lenses",
    }
}

/// The particle data (`particle.json`) and its profile-facing functions.
pub struct Particle {
    /// `particle.json` (`D`).
    pub d: Value,
}

fn keys_sorted(m: &Map<String, Value>) -> Vec<String> {
    let mut out: Vec<String> = m.keys().cloned().collect();
    out.sort();
    out
}

/// Python's `round(x, 2)` (the ties-to-even of the decimal formatting).
pub(crate) fn round2(x: f64) -> f64 {
    py_round2(x)
}

impl Particle {
    pub fn load(data: &GameData) -> Result<Particle, String> {
        let d = data
            .raw("particle.json")
            .map_err(|e| format!("particle.json: {e}"))?;
        Ok(Particle { d })
    }

    fn row(&self, loot: &str) -> Option<&Value> {
        self.d["cannons"]
            .get(loot)
            .or_else(|| self.d["breakers"].get(loot))
    }

    /// `slots`: the ship's slot count (`client_items.json`).
    pub fn slots(&self, items: &ItemData, ship_loot: &str, slot: &str) -> i64 {
        items.client_items["items"]
            .get(ship_loot)
            .and_then(|i| i.get("slots"))
            .and_then(|s| s.get(ship_slot_field(slot)))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    /// `state`: the instance's record in the profile.
    pub fn state<'a>(&self, p: &'a Profile, iid: i64) -> Option<&'a Map<String, Value>> {
        p.d.get("particle")?.get(iid.to_string())?.as_object()
    }

    /// `tier`: the quality order (cannon 0-6, breaker 0-5, drive/lens 0).
    pub fn tier(&self, loot: &str) -> i64 {
        self.row(loot)
            .and_then(|r| r.get("order"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    /// `pool`: the attribute pool of a cannon or breaker.
    fn pool(&self, loot: &str) -> Option<&Map<String, Value>> {
        let cannons = self.d["cannons"].get(loot).is_some();
        let e = self.row(loot)?.get("element")?.as_str()?;
        if cannons {
            self.d["attributes"]["top"].get(e)?.as_object()
        } else {
            self.d["attributes"]["breaker"].get(e)?.as_object()
        }
    }

    /// `roll`: the extra attributes (count and range by quality, without repeats).
    pub fn roll(&self, loot: &str, rng: &mut Random, n: Option<usize>) -> Vec<(String, f64)> {
        let Some(pl) = self.pool(loot) else {
            return Vec::new();
        };
        let count = n.unwrap_or_else(|| {
            self.row(loot)
                .and_then(|r| r.get("extra"))
                .and_then(Value::as_i64)
                .unwrap_or(0) as usize
        });
        let names = keys_sorted(pl);
        let picked = rng.sample(&names, count.min(names.len()));
        let t = self.tier(loot) as usize;
        picked
            .into_iter()
            .map(|a| {
                let range = pl[&a]
                    .get(t)
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let lo_ = range.first().and_then(Value::as_f64).unwrap_or(0.0);
                let hi = range.get(1).and_then(Value::as_f64).unwrap_or(0.0);
                (a, round2(rng.uniform(lo_, hi)))
            })
            .collect()
    }

    /// `rerolls`: the reroll allowance of a cannon or breaker.
    pub fn rerolls(&self, loot: &str) -> i64 {
        if self.row(loot).is_some() {
            self.d["renewal"]["right"]
                .get(self.tier(loot) as usize)
                .and_then(Value::as_i64)
                .unwrap_or(0)
        } else {
            0
        }
    }

    /// `create`: a new instance with its extra attributes rolled -> itemId.
    pub fn create(&self, p: &mut Profile, loot: &str, rng: &mut Random, star: i64) -> i64 {
        let iid = p.new_item(loot, 1);
        let attrs = self.roll(loot, rng, None);
        let st = json!({
            "attribute": attrs.iter().map(|(a, v)| json!([a, v])).collect::<Vec<_>>(),
            "right": self.rerolls(loot),
            "star": star,
        });
        if p.d.get("particle").and_then(Value::as_object).is_none() {
            p.d["particle"] = json!({});
        }
        if let Some(m) = p.d["particle"].as_object_mut() {
            m.insert(iid.to_string(), st);
        }
        p.mark_dirty();
        iid
    }

    /// `level`: the upgrade level as the client shows it (1-20).
    pub fn level(p: &Profile, iid: i64) -> i64 {
        upgrades::item_level(p, iid) + 1
    }

    /// `ensure`: the drive's/lens's sub-attributes, one at each of the levels 5/10/15/20 (at most 4).
    pub fn ensure(&self, p: &mut Profile, iid: i64, rng: &mut Random) {
        let Some(loot) = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return;
        };
        let known = self.state(p, iid).is_some();
        if !known && is_item(&loot) {
            let attrs = self.roll(&loot, rng, None);
            if p.d.get("particle").and_then(Value::as_object).is_none() {
                p.d["particle"] = json!({});
            }
            if let Some(m) = p.d["particle"].as_object_mut() {
                m.insert(
                    iid.to_string(),
                    json!({
                        "attribute": attrs.iter().map(|(a, v)| json!([a, v])).collect::<Vec<_>>(),
                        "right": self.rerolls(&loot),
                        "star": 0,
                    }),
                );
            }
            p.mark_dirty();
        }
        let max_right = self.rerolls(&loot);
        if let Some(st) = p.d["particle"]
            .get(iid.to_string())
            .and_then(Value::as_object)
        {
            if st.get("right").and_then(Value::as_i64).unwrap_or(0) > max_right {
                if let Some(st) = p.d["particle"][iid.to_string()].as_object_mut() {
                    st.insert("right".into(), json!(max_right));
                }
                p.mark_dirty();
            }
        }
        let drive = self.d["drives"].get(&loot).is_some() || self.d["lenses"].get(&loot).is_some();
        if !drive {
            return;
        }
        let need = self.d["lock"]["levels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|lv| Self::level(p, iid) >= lv.as_i64().unwrap_or(0))
            .count();
        loop {
            let used: Vec<String> = p.d["particle"]
                .get(iid.to_string())
                .and_then(|st| st.get("attribute"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|pair| pair.get(0)?.as_str().map(str::to_string))
                .collect();
            if used.len() >= need {
                break;
            }
            let pl = self.d["attributes"]["drive"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            let free: Vec<String> = keys_sorted(&pl)
                .into_iter()
                .filter(|a| !a.starts_with('_') && !used.contains(a))
                .collect();
            if free.is_empty() {
                break;
            }
            let a = rng.choice(&free).clone();
            let range = pl[&a].as_array().cloned().unwrap_or_default();
            let lo_ = range.first().and_then(Value::as_f64).unwrap_or(0.0);
            let hi = range.get(1).and_then(Value::as_f64).unwrap_or(0.0);
            let v = round2(rng.uniform(lo_, hi));
            if let Some(st) = p.d["particle"][iid.to_string()].as_object_mut() {
                st.entry("attribute")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .expect("attributes")
                    .push(json!([a, v]));
            }
            p.mark_dirty();
        }
    }

    /// `attrs`: name -> value of the instance's attributes.
    pub fn attrs(&self, p: &mut Profile, iid: i64, rng: &mut Random) -> Vec<(String, f64)> {
        self.ensure(p, iid, rng);
        self.state(p, iid)
            .and_then(|st| st.get("attribute"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|pair| Some((pair.get(0)?.as_str()?.to_string(), pair.get(1)?.as_f64()?)))
            .collect()
    }

    /// `modifiers_str`: the hangar tooltip's rows ("NAME,value;…").
    pub fn modifiers_str(&self, p: &mut Profile, iid: i64, rng: &mut Random) -> String {
        self.attrs(p, iid, rng)
            .iter()
            .map(|(a, v)| format!("{},{}", a.to_uppercase(), v.round_ties_even() as i64))
            .collect::<Vec<_>>()
            .join(";")
    }

    /// `base_damage`: the cannon's base damage (with the UL cannon's own ship).
    pub fn base_damage(
        &self,
        items: &ItemData,
        p: &Profile,
        iid: i64,
        ship_loot: Option<&str>,
    ) -> f64 {
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("");
        if items.client_items["items"].get(loot).is_none() || self.d["cannons"].get(loot).is_none()
        {
            return 0.0;
        }
        let row = &self.d["cannons"][loot];
        let star = self.attrs_star(p, iid);
        let stars = self.d["cannon_common"]["star"]
            .get(star as usize)
            .and_then(Value::as_f64)
            .unwrap_or(1.0);
        let mut dmg = row["base"].as_f64().unwrap_or(0.0) * stars;
        if row
            .get("ship")
            .and_then(Value::as_str)
            .is_some_and(|s| Some(s) == ship_loot)
        {
            dmg *= self.d["cannon_common"]["ship_specific"]
                .as_f64()
                .unwrap_or(1.0);
        }
        dmg
    }

    fn attrs_star(&self, p: &Profile, iid: i64) -> i64 {
        self.state(p, iid)
            .and_then(|st| st.get("star"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    /// `hangar_fields`: the fields the hangar's equipment item gets.
    pub fn hangar_fields(
        &self,
        modules: &ShipModules,
        p: &mut Profile,
        iid: i64,
        loot: &str,
        rng: &mut Random,
    ) -> Map<String, Value> {
        self.ensure(p, iid, rng);
        let mut f = Map::new();
        f.insert("modifiers".into(), json!(self.modifiers_str(p, iid, rng)));
        let star = self.attrs_star(p, iid);
        f.insert("star".into(), json!(star));
        if self.d["cannons"].get(loot).is_some() {
            let stars = self.d["cannon_common"]["star"]
                .get(star as usize)
                .and_then(Value::as_f64)
                .unwrap_or(1.0);
            let percent = (100.0 * (stars - 1.0)).round_ties_even() as i64;
            f.insert(
                "extAttributes".into(),
                json!([{"_": "TupleTwoModule", "param0": "baseDamage", "param1": percent.to_string()}]),
            );
            if let Some(ship) = self.d["cannons"][loot].get("ship").and_then(Value::as_str) {
                f.insert("ships".into(), json!(modules.ship_ids(&[ship.to_string()])));
            }
        }
        f
    }

    /// `equip_allowed`: one cannon of each type on the ship.
    pub fn equip_allowed(
        &self,
        p: &Profile,
        iid: i64,
        slot: &str,
        current: &[i64],
    ) -> Option<String> {
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("");
        if slot == "cannon" {
            let kind = self.d["cannons"].get(loot)?.get("type")?.as_str()?;
            for i in current.iter().filter(|i| **i != iid) {
                let other = p.d["items"]
                    .get(i.to_string())
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if self.d["cannons"]
                    .get(other)
                    .and_then(|c| c.get("type"))
                    .and_then(Value::as_str)
                    == Some(kind)
                {
                    return Some(format!("the ship already has a {kind} cannon"));
                }
            }
        }
        None
    }

    /// `equipped`: the item ids of a ship config's slot.
    pub fn equipped(p: &mut Profile, slot: &str, sid: Option<&str>, cid: Option<&str>) -> Vec<i64> {
        p.config(cid, sid)
            .get(slot)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .filter(|i| p.d["items"].get(i.to_string()).is_some())
            .collect()
    }

    /// What the breakers and lenses of the ship keep off a bot's particle weapons (`player_defense`, `player_lens_defense`): for each
    /// element its points and its chance to evade, then the lenses' points.
    pub fn shell<const N: usize>(
        &self,
        p: &mut Profile,
        elements: [&str; N],
    ) -> ([f64; N], [f64; N], f64) {
        let (mut points, mut evasion, mut lens) = ([0.0; N], [0.0; N], 0.0);
        for iid in Self::equipped(p, "cannonShield", None, None) {
            let loot = p.d["items"][iid.to_string()].as_str().unwrap_or_default();
            let row = &self.d["breakers"][loot];
            let attrs = self.state(p, iid).and_then(|s| s.get("attribute"));
            let attrs = attrs.and_then(Value::as_array);
            let attr = |name: String| {
                let mut all = attrs.into_iter().flatten();
                let found = all.find(|a| a[0] == name.as_str());
                found.and_then(|a| a[1].as_f64()).unwrap_or(0.0) / 100.0
            };
            for (n, e) in elements.iter().enumerate() {
                if row["element"] == *e {
                    let own = row["defense"].as_f64().unwrap_or(0.0);
                    points[n] += own * (1.0 + attr(format!("cannon_def_bonus_{e}")));
                }
                evasion[n] += attr(format!("cannon_evasion_{e}"));
            }
        }
        for iid in Self::equipped(p, "lens", None, None) {
            let loot = p.d["items"][iid.to_string()].as_str().unwrap_or_default();
            lens += self.d["lenses"][loot]["defense"].as_f64().unwrap_or(0.0);
        }
        (points, evasion.map(|e: f64| e.min(0.5)), lens)
    }

    /// `cannon_for`: the equipped cannon of an element.
    pub fn cannon_for(&self, p: &mut Profile, element: &str) -> Option<i64> {
        Self::equipped(p, "cannon", None, None)
            .into_iter()
            .find(|i| {
                p.d["items"]
                    .get(i.to_string())
                    .and_then(Value::as_str)
                    .and_then(|loot| self.d["cannons"].get(loot))
                    .and_then(|c| c.get("element"))
                    .and_then(Value::as_str)
                    == Some(element)
            })
    }

    /// The roll of `fire_cannon`: the damage of a shot that hits, before the target's defense, and whether it is a critical one. `bonus`:
    /// the ship's own (`cannon_hit`, `top`).
    pub fn cannon_shot(
        &self,
        items: &ItemData,
        p: &mut Profile,
        iid: i64,
        slug: &str,
        bonus: (f64, f64),
        rng: &mut Random,
    ) -> Option<(f64, bool)> {
        let c = &self.d["cannon_common"];
        let num = |v: &Value| v.as_f64().unwrap_or(0.0);
        let element = self.d["slugs"][slug]["element"].as_str().unwrap_or("");
        let attrs = self.attrs(p, iid, rng);
        let attr = |name: String| {
            let found = attrs.iter().rev().find(|a| a.0 == name);
            found.map_or(0.0, |a| a.1)
        };
        let chance = 1.0 + attr(format!("cannon_hit_chance_{element}")) / 100.0 + bonus.0;
        if rng.random() >= num(&c["hit"]) * chance {
            return None;
        }
        let ship = p.ship(None)["lootId"].as_str().map(str::to_string);
        let level = 1.0 + 0.005 * (Self::level(p, iid) - 1) as f64;
        let own = match element {
            "corrosive" => "cannon_corrosive_damage",
            "electro" => "cannon_electro_damage",
            "aurum" => "cannon_damage_aurum",
            _ => "cannon_damage_thermal",
        };
        // drawn before the breakers' own attributes, which may be rolled here
        let range = &c["damage_range"];
        let luck = rng.uniform(num(&range[0]), num(&range[1]));
        let more = attr(own.to_string())
            + attr(format!("cannon_damage_npc_{element}"))
            + self.shield_npc(p, element, rng);
        let mut damage = self.base_damage(items, p, iid, ship.as_deref())
            * level
            * num(&self.d["slugs"][slug]["multiplier"])
            * (luck * (1.0 + more / 100.0))
            * (1.0 + bonus.1);
        let strike = num(&c["crit"]) + attr(format!("cannon_strike_{element}")) / 100.0;
        let crit = rng.random() < strike;
        if crit {
            let more = attr(format!("cannon_strike_damage_{element}")) / 100.0;
            damage *= 1.0 + num(&c["crit_damage"]) + more;
        }
        Some((damage, crit))
    }

    /// `drive_power`: the fitted drives together.
    pub fn drive_power(&self, p: &mut Profile, rng: &mut Random) -> DrivePower {
        let num = |v: &Value| v.as_f64().unwrap_or(0.0);
        let rules = &self.d["drive_common"];
        let ids = Self::equipped(p, "drive", None, None);
        let row = |p: &Profile, iid: i64| {
            let loot = p.d["items"][iid.to_string()].as_str().unwrap_or("");
            self.d["drives"][loot].clone()
        };
        let rows: Vec<(i64, Value)> = ids.iter().map(|i| (*i, row(p, *i))).collect();
        let big = |r: &Value| num(&r["shot"]) >= 2.0;
        let n = rows.iter().filter(|r| big(&r.1)).count() as f64;
        let mut out = DrivePower {
            count: ids.len() as i64,
            damage: 0.0,
            area: num(&rules["area"]),
            best: 1,
        };
        let mut set = 1.0;
        for s in rules["set"].as_array().into_iter().flatten() {
            if n >= num(&s[0]) {
                (set, out.area) = (num(&s[1]), num(&s[2]));
            }
        }
        for (iid, r) in &rows {
            let attrs = self.attrs(p, *iid, rng);
            let own = attrs.iter();
            let own = own.filter(|a| a.0 == "drive_damage" || a.0 == "drive_damage_npc");
            let more: f64 = own.map(|a| a.1).sum();
            let level = 1.0 + 0.005 * (Self::level(p, *iid) - 1) as f64;
            let damage = num(&r["damage"]) * level * (1.0 + more / 100.0);
            out.damage += damage * if big(r) { set } else { 1.0 };
            out.best = out.best.max(r["shot"].as_i64().unwrap_or(1));
        }
        out
    }

    /// `shield_npc`: the equipped breakers' damage bonus against aliens of an element.
    pub fn shield_npc(&self, p: &mut Profile, element: &str, rng: &mut Random) -> f64 {
        Self::equipped(p, "cannonShield", None, None)
            .into_iter()
            .map(|i| {
                self.attrs(p, i, rng)
                    .into_iter()
                    .find(|(a, _)| a == &format!("cannon_damage_npc_{element}"))
                    .map_or(0.0, |(_, v)| v)
            })
            .sum()
    }

    /// `mods`: the effects of the equipped drives and lenses on the ship.
    pub fn mods(
        &self,
        p: &mut Profile,
        cfg: &Map<String, Value>,
        rng: &mut Random,
    ) -> Map<String, Value> {
        let mut out = Map::new();
        for slot in ["drive", "lens", "cannonShield"] {
            for iid in cfg
                .get(slot)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
            {
                if p.d["items"].get(iid.to_string()).is_none() {
                    continue;
                }
                for (a, v) in self.attrs(p, iid, rng) {
                    for (key, ship_field) in DRIVE_SHIP_KEYS {
                        if a == key {
                            let cur = out.get(ship_field).and_then(Value::as_f64).unwrap_or(0.0);
                            out.insert(ship_field.into(), json!(cur + v / 100.0));
                        }
                    }
                }
            }
        }
        out
    }

    /// `migrate`: cannons, breakers, drives and lenses kept in storage -> inventory instances.
    pub fn migrate(&self, items: &ItemData, p: &mut Profile, rng: &mut Random) -> i64 {
        let stored = p.d.get("other_items").cloned().unwrap_or(json!({}));
        let mut moved = 0;
        for (loot, n) in stored.as_object().into_iter().flatten() {
            let n = n.as_f64().unwrap_or(0.0) as i64;
            if is_item(loot) && items.client_items["items"].get(loot).is_some() && n > 0 {
                for _ in 0..n {
                    self.create(p, loot, rng, 0);
                }
                crate::ranks::add_resource(items, p, loot, -n);
                moved += n;
            }
        }
        moved
    }

    /// `restabilizable`: a cannon or breaker.
    pub fn restabilizable(&self, loot: &str) -> bool {
        self.d["cannons"].get(loot).is_some() || self.d["breakers"].get(loot).is_some()
    }

    /// `upgrade_returns`: the share of the upgrade material.
    pub fn upgrade_returns(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &Profile,
        iid: i64,
        share: f64,
    ) -> Vec<(String, i64)> {
        upgrades::spent(items, settings, p, iid)
            .into_iter()
            .filter_map(|(k, v)| {
                let n = (v as f64 * share) as i64;
                (n > 0).then_some((k, n))
            })
            .collect()
    }

    /// `attr_mods`: the attributes of the Restabilize and Update lists.
    fn attr_mods(&self, p: &Profile, iid: i64) -> Vec<Value> {
        self.state(p, iid)
            .and_then(|st| st.get("attribute"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|pair| {
                Some(json!({
                    "_": "UnstableAttributeModule",
                    "attribute": pair.get(0)?.as_str()?.to_uppercase(),
                    "boostValue": pair.get(1)?.as_f64()?,
                }))
            })
            .collect()
    }

    /// `module_msg`: the Restabilize list's row of a cannon or breaker.
    pub fn module_msg(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        iid: i64,
        rng: &mut Random,
    ) -> Value {
        self.ensure(p, iid, rng);
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let t = self.tier(&loot);
        let back = self.upgrade_returns(
            items,
            settings,
            p,
            iid,
            self.d["renewal"]["refund"].as_f64().unwrap_or(0.0),
        );
        let right = self
            .state(p, iid)
            .and_then(|st| st.get("right"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let ship = self.d["cannons"][&loot]
            .get("ship")
            .and_then(Value::as_str)
            .map(|s| json!([s]))
            .unwrap_or_else(|| json!([]));
        json!({
            "_": "CannonUnstableModuleModule",
            "recycleReturns": self.d["renewal"]["chip"].get(t as usize).cloned().unwrap_or(json!(0)),
            "rerollsMax": self.rerolls(&loot),
            "rerollCost": self.d["renewal"]["charge"].get(t as usize).cloned().unwrap_or(json!(0)),
            "rerollsLeft": right,
            "retainCost": [],
            "attributes": self.attr_mods(p, iid),
            "shipDesigns": ship,
            "itemId": iid,
            "lootId": loot,
            "upgradeReturns": back.iter().map(|(k, v)| json!({"_": "LootModule", "lootId": k, "amount": v, "modifier": ""})).collect::<Vec<_>>(),
            "upgradeLevel": Self::level(p, iid),
        })
    }

    /// `modules`: the Restabilize list's rows (the cannons and breakers of the inventory).
    pub fn modules(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        rng: &mut Random,
    ) -> Vec<Value> {
        let mut ids: Vec<(i64, String)> = p.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.parse::<i64>().ok()?, v.as_str()?.to_string())))
            .collect();
        ids.sort_by_key(|(i, _)| *i);
        ids.into_iter()
            .filter(|(_, loot)| self.restabilizable(loot))
            .map(|(iid, _)| self.module_msg(items, settings, p, iid, rng))
            .collect()
    }

    /// `reroll`: the attributes re-rolled with an OptiGrad Chip -> (old row, new row) or an error key.
    pub fn reroll(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        iid: i64,
        rng: &mut Random,
    ) -> Result<(Value, Value), String> {
        self.ensure(p, iid, rng);
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !self.restabilizable(&loot) || self.state(p, iid).is_none() {
            return Err("msg_reroll_error_item".into());
        }
        let right = self
            .state(p, iid)
            .and_then(|st| st.get("right"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if right <= 0 {
            return Err("msg_reroll_error_item".into());
        }
        let cost = self.d["renewal"]["charge"]
            .get(self.tier(&loot) as usize)
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let chip = self.d["renewal"]["chip_item"]
            .as_str()
            .unwrap_or("")
            .to_string();
        if inventory::spend(items, p, &[(chip, cost)], "buy_SPECIAL", "cannon_reroll").is_none() {
            return Err("msg_reroll_error_shards".into());
        }
        let old = self.module_msg(items, settings, p, iid, rng);
        let rolled = self.roll(&loot, rng, None);
        if let Some(st) = p.d["particle"][iid.to_string()].as_object_mut() {
            st.insert(
                "previous".into(),
                st.get("attribute").cloned().unwrap_or(json!([])),
            );
            st.insert(
                "attribute".into(),
                json!(
                    rolled
                        .iter()
                        .map(|(a, v)| json!([a, v]))
                        .collect::<Vec<_>>()
                ),
            );
            st.insert("right".into(), json!(right - 1));
        }
        p.mark_dirty();
        let new = self.module_msg(items, settings, p, iid, rng);
        Ok((old, new))
    }

    /// `revert`: the attributes from before the reroll.
    pub fn revert(&self, p: &mut Profile, iid: i64) -> bool {
        let Some(previous) = self
            .state(p, iid)
            .and_then(|st| st.get("previous"))
            .cloned()
            .filter(|v| !v.is_null())
        else {
            return false;
        };
        if let Some(st) = p.d["particle"][iid.to_string()].as_object_mut() {
            st.insert("attribute".into(), previous);
            st.remove("previous");
        }
        p.mark_dirty();
        true
    }

    /// `recycle`: the materials back (None when the item is equipped).
    pub fn recycle(
        &self,
        items: &ItemData,
        settings: &Settings,
        p: &mut Profile,
        iid: i64,
    ) -> Option<Vec<(String, i64)>> {
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !self.restabilizable(&loot) || p.equipped_ids().contains(&iid) {
            return None;
        }
        let mut got = self.upgrade_returns(
            items,
            settings,
            p,
            iid,
            self.d["renewal"]["refund"].as_f64().unwrap_or(0.0),
        );
        let chips = self.d["renewal"]["chip"]
            .get(self.tier(&loot) as usize)
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if chips > 0 {
            let chip_item = self.d["renewal"]["chip_item"]
                .as_str()
                .unwrap_or("")
                .to_string();
            match got.iter_mut().find(|(k, _)| *k == chip_item) {
                Some(row) => row.1 += chips,
                None => got.push((chip_item, chips)),
            }
        }
        if let Some(m) = p.d["items"].as_object_mut() {
            m.shift_remove(&iid.to_string());
        }
        if let Some(m) = p.d.get_mut("particle").and_then(Value::as_object_mut) {
            m.shift_remove(&iid.to_string());
        }
        p.mark_dirty();
        Some(got)
    }

    /// `lock_module`: the Singularity Drive window's row of a drive or lens.
    pub fn lock_module(&self, p: &mut Profile, iid: i64, rng: &mut Random) -> Value {
        self.ensure(p, iid, rng);
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        json!({
            "_": "LockAttributeItemModule",
            "upgradeLevel": Self::level(p, iid),
            "lockCostLootAmounts": self.d["lock"]["lock"],
            "lockCostLoot": self.d["lock"]["lock_item"],
            "restabilizeCostLootAmounts": self.d["lock"]["renewal"],
            "restabilizeCostLoot": self.d["lock"]["renewal_item"],
            "lootId": loot,
            "lockAttributeLevels": self.d["lock"]["levels"],
            "attributes": self.attr_mods(p, iid),
            "itemId": iid,
        })
    }

    /// `lock_list_cmd`: `LockAttributeItemListCommand`.
    pub fn lock_list_cmd(&self, p: &mut Profile, rng: &mut Random) -> (String, Value) {
        let mut ids: Vec<(i64, String)> = p.d["items"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.parse::<i64>().ok()?, v.as_str()?.to_string())))
            .collect();
        ids.sort_by_key(|(i, _)| *i);
        let list: Vec<Value> = ids
            .into_iter()
            .filter(|(_, loot)| {
                self.d["drives"].get(loot).is_some() || self.d["lenses"].get(loot).is_some()
            })
            .map(|(iid, _)| self.lock_module(p, iid, rng))
            .collect();
        (
            "LockAttributeItemListCommand".to_string(),
            json!({"remove": false, "moduleList": list}),
        )
    }

    /// `lock_reroll`: the sub-attributes that are not locked, again (Horizon Shard, Containment Node).
    pub fn lock_reroll(
        &self,
        items: &ItemData,
        p: &mut Profile,
        iid: i64,
        locks: &[i64],
        rng: &mut Random,
    ) -> bool {
        self.ensure(p, iid, rng);
        let loot = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let drive = self.d["drives"].get(&loot).is_some() || self.d["lenses"].get(&loot).is_some();
        let count = self
            .state(p, iid)
            .and_then(|st| st.get("attribute"))
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        if !drive || count == 0 {
            return false;
        }
        let mut locks: Vec<usize> = locks
            .iter()
            .filter(|i| **i >= 0 && (**i as usize) < count)
            .map(|i| *i as usize)
            .collect();
        locks.sort_unstable();
        locks.dedup();
        if locks.len() >= count {
            return false;
        }
        let k = locks
            .len()
            .min(self.d["lock"]["renewal"].as_array().map_or(0, Vec::len) - 1);
        let mut need = vec![(
            self.d["lock"]["renewal_item"]
                .as_str()
                .unwrap_or("")
                .to_string(),
            self.d["lock"]["renewal"]
                .get(k)
                .and_then(Value::as_i64)
                .unwrap_or(0),
        )];
        let lk = locks
            .len()
            .min(self.d["lock"]["lock"].as_array().map_or(0, Vec::len) - 1);
        let lock_cost = self.d["lock"]["lock"]
            .get(lk)
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if lock_cost > 0 {
            need.push((
                self.d["lock"]["lock_item"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
                lock_cost,
            ));
        }
        if inventory::spend(items, p, &need, "buy_SPECIAL", "drive_refine").is_none() {
            return false;
        }
        let pl = self.d["attributes"]["drive"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        let mut keep: Vec<String> = locks
            .iter()
            .filter_map(|i| {
                p.d["particle"][iid.to_string()]
                    .get("attribute")
                    .and_then(|a| a.get(*i))
                    .and_then(|pair| pair.get(0))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect();
        for i in 0..count {
            if locks.contains(&i) {
                continue;
            }
            let free: Vec<String> = keys_sorted(&pl)
                .into_iter()
                .filter(|a| !a.starts_with('_') && !keep.contains(a))
                .collect();
            if free.is_empty() {
                break;
            }
            let a = rng.choice(&free).clone();
            keep.push(a.clone());
            let range = pl[&a].as_array().cloned().unwrap_or_default();
            let lo_ = range.first().and_then(Value::as_f64).unwrap_or(0.0);
            let hi = range.get(1).and_then(Value::as_f64).unwrap_or(0.0);
            let v = round2(rng.uniform(lo_, hi));
            if let Some(pair) = p.d["particle"][iid.to_string()]["attribute"]
                .as_array_mut()
                .and_then(|a| a.get_mut(i))
                .and_then(Value::as_array_mut)
            {
                pair.clear();
                pair.push(json!(a));
                pair.push(json!(v));
            }
        }
        p.mark_dirty();
        true
    }
}
