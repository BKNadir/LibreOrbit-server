//! P.E.T. (OpenOrbit's `pet.py`). Ported so far: the login messages (the repair button when destroyed and the HEAT
//! gauge) and the heat cooling they read; the values are in `items.json` `pet`. Launch, gears, the escort in space and
//! the hangar come with the shop and the map simulation.

use crate::bundles::Msg;
use crate::items::ItemData;
use lo_core::settings::{Settings, truthy};
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Value, json};

/// `PetHeatUpdateCommand.heatState`: heating up, steady, cooling.
const HEATING: i64 = 0;
const STABLE: i64 = 1;
const COOLING: i64 = 2;

/// `Profile.premium` in OpenOrbit is a class attribute: every player is Premium (single-player rule, H72), so a P.E.T.
/// repair costs nothing.
fn premium() -> bool {
    true
}

fn pet(items: &ItemData) -> &Value {
    &items.e["pet"]
}

fn heat_rows(items: &ItemData) -> &[Value] {
    pet(items)["heat"]["levels"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// Whether the profile has a P.E.T. (`owned`).
pub fn owned(p: &Profile) -> bool {
    p.d.get("pet").is_some_and(truthy)
}

/// `rename`: a new P.E.T. name (`HangarShipRenamePetRequest`): 1-24 letters or digits, each rename its uridium price.
pub fn rename(
    items: &ItemData,
    shop: &crate::shop::Shop,
    settings: &Settings,
    p: &mut Profile,
    f: &Value,
    now: f64,
    log: &dyn Fn(&str),
) -> Vec<Msg> {
    let name = f["name"].as_str().unwrap_or("").trim().to_string();
    let price = settings.price(
        "service_price",
        pet(items)["rename_uridium"].as_i64().unwrap_or(0),
        Some("pet"),
    );
    let have = p.d["pilot"].get("uridium").and_then(num).unwrap_or(0.0) as i64;
    let err = if !owned(p) {
        None
    } else if name.is_empty() || name.chars().count() > 24 {
        Some("error_pet_name_length")
    } else if !name.chars().all(|c| c.is_alphanumeric()) {
        Some("error_pet_name_char")
    } else if have < price {
        Some("not_enough_uridium")
    } else {
        None
    };
    let ok = owned(p) && err.is_none();
    if ok {
        p.d["pilot"]["uridium"] = json!(have - price);
        p.d["pet"]["name"] = json!(name);
        p.mark_dirty();
        crate::ranks::money(p, "uridium", -price, "buy_SPECIAL", "", 0, Some(now));
        log(&format!("   P.E.T. name: {name} ({price} U)"));
    } else if let Some(e) = err {
        log(&format!("   P.E.T. rename failed: {name:?} ({e})"));
    }
    vec![(
        "HangarShipRenamePetCommand".to_string(),
        json!({
            "errorMessage": err.map_or(Value::Null, |e| shop.stack_msg(e)),
            "resultId": i64::from(ok),
            "newName": if ok { name } else { String::new() },
        }),
    )]
}

/// `unlock`: one more slot with uridium (`HangarShipUnlockSlotRequest`). Without a P.E.T. the prices are 0 and the
/// request is refused; the purchase itself needs the P.E.T.'s slot counts, which are not ported yet (`None` then).
pub fn unlock(
    items: &ItemData,
    settings: &Settings,
    p: &mut Profile,
    f: &Value,
    log: &dyn Fn(&str),
) -> Option<Vec<Msg>> {
    let slot = f["slotset"].as_str().unwrap_or("").to_lowercase();
    let reply = |items: &ItemData, p: &Profile, res: i64, err: Option<Value>| {
        let owned = owned(p);
        let price = |s: &str| {
            if !owned {
                return 0;
            }
            // only the profile's purchased slots are known here; the level's slots come with the P.E.T. port
            let prices = pet(items)["slot_prices"][s]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let n =
                p.d.get("pet")
                    .and_then(|pet| pet.get("slot"))
                    .and_then(|slots| slots.get(s))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
            prices
                .get(n.max(0) as usize)
                .and_then(Value::as_i64)
                .unwrap_or(0)
        };
        (
            "HangarShipUnlockSlotCommand".to_string(),
            json!({
                "nextGearsSlotUridium": price("gears"),
                "nextLasersSlotUridium": price("lasers"),
                "errorMessage": err,
                "nextGeneratorSlotUridium": price("generators"),
                "nextProtocolsSlotUridium": price("protocols"),
                "nextHeatSlotUridium": price("heat"),
                "resultId": res,
            }),
        )
    };
    let known = pet(items)["slot_prices"].get(&slot).is_some();
    if !owned(p) || !known {
        log(&format!("   P.E.T. slot not unlocked: '{slot}'"));
        return Some(vec![reply(items, p, 0, None)]);
    }
    let open = |items: &ItemData, p: &Profile, slot: &str| -> i64 {
        if slot == "visual" {
            return 1;
        }
        let owned_slots =
            p.d.get("pet")
                .and_then(|pet| pet.get("slot"))
                .and_then(|s| s.get(slot))
                .and_then(Value::as_i64)
                .unwrap_or(0);
        if slot == "generators" {
            let worn = p.d["ships"]
                .as_object()
                .into_iter()
                .flatten()
                .flat_map(|(_, s)| {
                    s.get("pet_config")
                        .and_then(Value::as_object)
                        .into_iter()
                        .flatten()
                })
                .flat_map(|(_, c)| {
                    c.get("generators")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                })
                .map(|_| 1)
                .sum::<i64>();
            return owned_slots.max(worn);
        }
        let level =
            p.d.get("pet")
                .and_then(|pet| pet.get("level"))
                .and_then(Value::as_i64)
                .unwrap_or(1)
                .max(0) as usize;
        let by_level = pet(items)["levels"]
            .get(level)
            .and_then(|r| r.get("slot"))
            .and_then(|s| s.get(slot))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        owned_slots.max(by_level)
    };
    let n = open(items, p, &slot);
    let prices = pet(items)["slot_prices"][&slot]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let max_slots = pet(items)["max_slots"][&slot].as_i64().unwrap_or(0);
    let price = if n < max_slots.min(prices.len() as i64) {
        settings_price(settings, &prices, n)
    } else {
        0
    };
    let have = p.d["pilot"].get("uridium").and_then(num).unwrap_or(0.0) as i64;
    if price <= 0 || have < price {
        log(&format!(
            "   P.E.T. slot not unlocked: {slot} (price {price}, uridium {have})"
        ));
        return Some(vec![reply(items, p, 0, None)]);
    }
    p.d["pilot"]["uridium"] = json!(have - price);
    let opened = open(items, p, &slot) + 1;
    if p.d
        .get("pet")
        .and_then(|pet| pet.get("slot"))
        .and_then(Value::as_object)
        .is_none()
    {
        p.d["pet"]["slot"] = json!({});
    }
    p.d["pet"]["slot"][&slot] = json!(opened);
    p.mark_dirty();
    crate::ranks::money(p, "uridium", -price, "buy_SPECIAL", "", 0, None);
    log(&format!(
        "   P.E.T. slot unlocked: {slot} {opened} ({price} U)"
    ));
    Some(vec![reply(items, p, 1, None)])
}

fn settings_price(settings: &Settings, prices: &[Value], n: i64) -> i64 {
    // `SET.price('service_price', prices[n], 'pet')`: the panel's service fees, at least 1
    let base = prices.get(n.max(0) as usize).and_then(num).unwrap_or(0.0) as i64;
    settings.price("service_price", base, Some("pet")).max(1)
}

/// `heat_level(points)`: the HEAT level, the largest threshold reached.
pub fn heat_level(rows: &[Value], points: f64) -> usize {
    rows.iter()
        .rposition(|r| points >= r["threshold"].as_f64().unwrap_or(0.0))
        .unwrap_or(0)
}

/// `heat_cap(points)`: the bar's maximum, the next threshold.
fn heat_cap(rows: &[Value], points: f64) -> f64 {
    if rows.is_empty() {
        return 0.0;
    }
    let next = (heat_level(rows, points) + 1).min(rows.len() - 1);
    rows[next]["threshold"].as_f64().unwrap_or(0.0)
}

/// The stored HEAT (`self.d.get('heat', 0)`).
fn stored_heat(p: &Profile) -> f64 {
    p.d["pet"].get("heat").and_then(num).unwrap_or(0.0)
}

/// `cool()`: cooling while inactive, once the level's delay ends (`heat_time` counts the time out of the game too).
/// `active`: the P.E.T. is in space (then only the clock is kept up to date).
pub fn cool(items: &ItemData, p: &mut Profile, now: f64, active: bool) {
    let Some(mut d) = p.d.get("pet").and_then(Value::as_object).cloned() else {
        return;
    };
    let mut t = d
        .get("heat_time")
        .and_then(num)
        .filter(|v| *v != 0.0)
        .unwrap_or(now);
    if active {
        d.insert("heat_time".into(), json!(now));
        p.d["pet"] = Value::Object(d);
        return;
    }
    let rate = pet(items)["heat"]["cooling_sec"].as_f64().unwrap_or(0.0);
    let rows = heat_rows(items);
    let before = d.get("heat").and_then(num).unwrap_or(0.0);
    while rate > 0.0 && !rows.is_empty() {
        let heat = d.get("heat").and_then(num).unwrap_or(0.0);
        if heat <= 0.0 || t >= now {
            break;
        }
        let start = d.get("heat_cooldown").and_then(num).unwrap_or(0.0);
        if start >= now {
            break;
        }
        t = t.max(start);
        let level = heat_level(rows, heat);
        let target = if level > 0 {
            (rows[level]["threshold"].as_f64().unwrap_or(0.0) - 1e-6).max(0.0)
        } else {
            0.0
        };
        let need = (heat - target) / rate;
        if t + need <= now {
            t += need;
            d.insert("heat".into(), json!(target));
            let cooldown = rows[heat_level(rows, target)]["cooldown_sec"]
                .as_f64()
                .unwrap_or(0.0);
            d.insert("heat_cooldown".into(), json!(t + cooldown));
        } else {
            d.insert("heat".into(), json!(heat - (now - t) * rate));
            t = now;
        }
    }
    d.insert("heat_time".into(), json!(now));
    let changed = d.get("heat").and_then(num).unwrap_or(0.0) != before;
    p.d["pet"] = Value::Object(d);
    if changed {
        p.mark_dirty();
    }
}

/// `heat()`: the current HEAT, cooled first.
pub fn heat(items: &ItemData, p: &mut Profile, now: f64) -> f64 {
    if !owned(p) {
        return 0.0;
    }
    cool(items, p, now, false);
    stored_heat(p)
}

/// `heat_state(now)`.
fn heat_state(items: &ItemData, p: &Profile, now: f64, active: bool) -> i64 {
    let heat = stored_heat(p);
    if active {
        let max = heat_rows(items)
            .last()
            .and_then(|r| r["threshold"].as_f64())
            .unwrap_or(0.0);
        return if heat < max { HEATING } else { STABLE };
    }
    let cooldown = p.d["pet"].get("heat_cooldown").and_then(num).unwrap_or(0.0);
    if heat > 0.0 && now >= cooldown {
        COOLING
    } else {
        STABLE
    }
}

/// Python's `round(x, 2)` as a float.
fn py_round2(x: f64) -> f64 {
    format!("{x:.2}").parse::<f64>().unwrap_or(x)
}

/// `heat_msg()`: the HEAT gauge of the P.E.T. window (sent even when inactive).
pub fn heat_msg(items: &ItemData, p: &mut Profile, now: f64) -> (String, Value) {
    heat_msg_for(items, p, now, false)
}

/// The HEAT gauge with the P.E.T.'s state (`active`: heating or steady, otherwise cooling or steady).
pub fn heat_msg_for(items: &ItemData, p: &mut Profile, now: f64, active: bool) -> (String, Value) {
    let h = heat(items, p, now);
    let rows = heat_rows(items);
    (
        "PetHeatUpdateCommand".to_string(),
        json!({
            "heatState": heat_state(items, p, now, active),
            "petHeatAmountMax": heat_cap(rows, h),
            "heatLevel": heat_level(rows, h) as i64,
            "petHeatAmount": py_round2(h),
        }),
    )
}

/// The stored HEAT (`d['heat']`), without cooling.
pub fn heat_now(p: &Profile) -> f64 {
    stored_heat(p)
}

/// `HEAT['combat_sec']`: how long after a fight the combat rate still applies.
pub fn heat_combat_sec(items: &ItemData) -> f64 {
    pet(items)["heat"]["combat_sec"].as_f64().unwrap_or(5.0)
}

/// `add_heat`: changes the HEAT within [0, max], stamps `heat_time`; true when its level changed.
pub fn add_heat(items: &ItemData, p: &mut Profile, now: f64, amount: f64) -> bool {
    let rows = heat_rows(items).to_vec();
    let max = rows
        .last()
        .and_then(|r| r["threshold"].as_f64())
        .unwrap_or(0.0);
    let before = stored_heat(p);
    let old = heat_level(&rows, before);
    let heat = (before + amount).clamp(0.0, max);
    if let Some(d) = p.d["pet"].as_object_mut() {
        d.insert("heat".into(), json!(heat));
        d.insert("heat_time".into(), json!(now));
    }
    p.mark_dirty();
    heat_level(&rows, heat) != old
}

/// `each_second`'s HEAT gain: the idle rate, the combat rate while fighting, the AI-AH protocol and the fitted
/// gears/protocols (10 % per part).
pub fn heat_gain(items: &ItemData, p: &mut Profile, fighting: bool) -> f64 {
    let heat = pet(items)["heat"].clone();
    let base = heat["gain_per_min"].as_f64().unwrap_or(0.0) / 60.0
        + if fighting {
            heat["combat_gain_sec"].as_f64().unwrap_or(0.0)
        } else {
            0.0
        };
    let lo = installed_gears(items, p);
    let gears = lo.len();
    let protocols = loadout_loots(items, p, "protocols").len();
    base * (1.0 + proto(items, p, "heat")) * (1.0 + 0.1 * (gears + protocols) as f64)
}

/// `ITEMS['out_of_combat_sec']`: the calm needed before repairs and shield regeneration.
pub fn out_of_combat_sec(items: &ItemData) -> f64 {
    items
        .e
        .get("out_of_combat_sec")
        .and_then(Value::as_f64)
        .unwrap_or(10.0)
}

/// `ITEMS['shield_regen_sec']`: the shield share regained per second out of combat.
pub fn shield_regen(items: &ItemData) -> f64 {
    items
        .e
        .get("shield_regen_sec")
        .and_then(Value::as_f64)
        .unwrap_or(0.02)
}

/// `shield_msg`: the P.E.T.'s shield.
pub fn shield_msg(items: &ItemData, p: &mut Profile, now: f64) -> Msg {
    (
        "PetShieldUpdateCommand".to_string(),
        json!({"petShieldNow": shield_now(p) as i64,
               "petShieldMax": shield_max_now(items, p, now)}),
    )
}

/// `hp_msg`: the P.E.T.'s hit points and whether the repair gear is on.
pub fn hp_msg(items: &ItemData, p: &mut Profile, now: f64) -> Msg {
    let gear = record(p)["gear"].as_i64().unwrap_or(2);
    (
        "PetHitpointsUpdateCommand".to_string(),
        json!({"hitpointsNow": hp_now(p) as i64, "hitpointsMax": hp_max(items, p, now),
               "useRepairGear": gear == 9}),
    )
}

/// `fuel_buy`: the shortcut's fuel and its uridium price (`service_price` of the panel).
pub fn fuel_buy(items: &ItemData, settings: &Settings) -> (i64, i64) {
    let f = &pet(items)["fuel_buy"];
    (
        f["count"].as_i64().unwrap_or(1000),
        settings.price(
            "service_price",
            f["uridium"].as_i64().unwrap_or(250),
            Some("pet"),
        ),
    )
}

/// `repair_cost()`: free with Premium (every player).
pub fn repair_cost_now(items: &ItemData, p: &Profile, settings: &Settings) -> i64 {
    repair_cost(items, p, settings)
}

/// `repair()`: the HP and shield a repaired P.E.T. returns with (`repair_hp` of its maximum).
pub fn repair_values(items: &ItemData, p: &mut Profile, now: f64) -> (i64, i64) {
    let ratio = pet(items)["repair_hp"].as_f64().unwrap_or(1.0);
    let hp = ((hp_max(items, p, now) as f64 * ratio) as i64).max(1);
    (hp, shield_max_now(items, p, now))
}

fn repair_cost(items: &ItemData, p: &Profile, settings: &Settings) -> i64 {
    if !owned(p) || premium() {
        return 0;
    }
    let level = p.d["pet"].get("level").and_then(num).unwrap_or(0.0) as usize;
    let n = pet(items)["levels"]
        .get(level)
        .and_then(|l| l.get("repair_uridium"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    settings.price("service_price", n, Some("pet"))
}

/// `repair_button()`: shown when the P.E.T. was destroyed.
pub fn repair_button(items: &ItemData, p: &Profile, settings: &Settings) -> (String, Value) {
    (
        "PetUIRepairButtonCommand".to_string(),
        json!({
            "enabled": owned(p) && p.d["pet"].get("destroyed").is_some_and(truthy),
            "repairCosts": repair_cost(items, p, settings),
        }),
    )
}

/// `login_msgs()`: after the map has loaded, the repair button if destroyed and the HEAT gauge.
pub fn login_msgs(items: &ItemData, settings: &Settings, p: &mut Profile, now: f64) -> Vec<Msg> {
    if !owned(p) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if p.d["pet"].get("destroyed").is_some_and(truthy) {
        out.push(repair_button(items, p, settings));
    }
    out.push(heat_msg(items, p, now));
    out
}

fn pet_levels(items: &ItemData) -> &[Value] {
    pet(items)["levels"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn level_row(items: &ItemData, level: i64) -> Value {
    pet_levels(items)
        .get(level.max(0) as usize)
        .cloned()
        .unwrap_or(json!({}))
}

/// The fitted item ids of a P.E.T. slot in the active config.
fn config_ids(p: &mut Profile, slot: &str) -> Vec<i64> {
    p.pet_config(None, None)
        .get(slot)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|i| num(i).map(|n| n as i64))
        .collect()
}

fn loadout_loots(_items: &ItemData, p: &mut Profile, slot: &str) -> Vec<String> {
    let ids = config_ids(p, slot);
    let mut out = Vec::new();
    for i in ids {
        if let Some(loot) = p.d["items"].get(i.to_string()).and_then(Value::as_str) {
            out.push(loot.to_string());
        }
    }
    out
}

/// `at_level`: an item's value at level `lv` (lists are the levels' values).
fn at_level_value(info: &Value, key: &str, lv: i64) -> f64 {
    match info.get(key) {
        Some(Value::Array(a)) => {
            let idx = (lv.max(1).min(a.len() as i64) - 1).max(0) as usize;
            a.get(idx).and_then(num).unwrap_or(0.0)
        }
        Some(v) => num(v).unwrap_or(0.0),
        None => 0.0,
    }
}

pub fn open_slots(items: &ItemData, p: &mut Profile, slot: &str) -> i64 {
    if slot == "visual" {
        return 1;
    }
    let bought = p.d["pet"]["slot"].get(slot).and_then(num).unwrap_or(0.0) as i64;
    if slot == "generators" {
        let mut worn = 0i64;
        for (_, s) in p.d["ships"].as_object().into_iter().flatten() {
            for (_, cfg) in s
                .get("pet_config")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                let n = cfg
                    .get(slot)
                    .and_then(Value::as_array)
                    .map_or(0, |a| a.len()) as i64;
                worn = worn.max(n);
            }
        }
        return bought.max(worn);
    }
    let level = p.d["pet"].get("level").and_then(num).unwrap_or(0.0) as i64;
    let row = level_row(items, level)["slot"]
        .get(slot)
        .and_then(num)
        .unwrap_or(0.0) as i64;
    bought.max(row)
}

fn slot_price(items: &ItemData, settings: &Settings, p: &mut Profile, slot: &str) -> i64 {
    let n = open_slots(items, p, slot) as usize;
    let petd = pet(items);
    let prices = petd["slot_prices"].get(slot).and_then(Value::as_array);
    let max = petd["max_slots"].get(slot).and_then(num).unwrap_or(0.0) as usize;
    match prices {
        Some(prices) if n < max.min(prices.len()) => settings
            .price(
                "service_price",
                prices[n].as_i64().unwrap_or(0),
                Some("pet"),
            )
            .max(1),
        _ => 0,
    }
}

fn rename_price(items: &ItemData, settings: &Settings) -> i64 {
    settings.price(
        "service_price",
        pet(items)["rename_uridium"].as_i64().unwrap_or(0),
        Some("pet"),
    )
}

fn next_xp(items: &ItemData, p: &Profile) -> Value {
    let level = p.d["pet"].get("level").and_then(num).unwrap_or(0.0) as usize;
    let rows = pet_levels(items);
    if level + 1 < rows.len() {
        rows[level + 1]["ep"].clone()
    } else {
        p.d["pet"].get("ep").cloned().unwrap_or(json!(0))
    }
}

/// `proto(key)`: the AI protocols' bonus (AI-HP, AI-SH; N.O.V.A. modifiers not ported).
pub fn proto(items: &ItemData, p: &mut Profile, key: &str) -> f64 {
    let ids = config_ids(p, "protocols");
    let protocols = pet(items)["protocols"].clone();
    let mut sum = 0.0;
    for iid in ids {
        let (loot, lv) = {
            let Some(loot) = p.d["items"].get(iid.to_string()).and_then(Value::as_str) else {
                continue;
            };
            let lv =
                p.d.get("item_level")
                    .and_then(|m| m.get(iid.to_string()))
                    .and_then(num)
                    .unwrap_or(0.0) as i64;
            (loot.to_string(), lv)
        };
        if let Some(info) = protocols.get(loot.as_str()) {
            sum += at_level_value(info, key, lv);
        }
    }
    sum
}

fn proto_hp(items: &ItemData, p: &mut Profile) -> f64 {
    proto(items, p, "hp")
}

fn per_heat(items: &ItemData, p: &Profile) -> f64 {
    let s = p.ship(None);
    let loot = s["lootId"].as_str().unwrap_or("");
    let design = s.get("design").and_then(Value::as_str).unwrap_or("");
    let row = &items.e["ships"][loot];
    items.e["designs"]
        .get(design)
        .and_then(|o| o.get("per_heat"))
        .or_else(|| row.get("per_heat"))
        .and_then(num)
        .unwrap_or(0.0)
}

fn heat_bonuses(items: &ItemData, p: &mut Profile, now: f64) -> serde_json::Map<String, Value> {
    let rows = heat_rows(items);
    let lv = heat_level(rows, heat(items, p, now));
    let mut out: serde_json::Map<String, Value> = serde_json::Map::new();
    for r in rows.iter().take(lv + 1).skip(1) {
        for (k, v) in r["bonus"].as_object().into_iter().flatten() {
            let cur = out.get(k).and_then(num).unwrap_or(0.0);
            out.insert(k.clone(), json!(cur + v.as_f64().unwrap_or(0.0)));
        }
    }
    let per = per_heat(items, p) * lv as f64;
    if per != 0.0 {
        for v in out.values_mut() {
            let cur = v.as_f64().unwrap_or(0.0);
            *v = json!(cur + per);
        }
        for k in [
            "npc",
            "pvp_damage",
            "hp",
            "shield_penetration",
            "hit",
            "evasion",
        ] {
            out.entry(k.to_string()).or_insert(json!(per));
        }
    }
    out
}

fn hp_max(items: &ItemData, p: &mut Profile, now: f64) -> i64 {
    let petd = pet(items);
    let base = petd["hp"].as_f64().unwrap_or(0.0)
        + petd["hp_upgrade"]["step"].as_f64().unwrap_or(0.0)
            * p.d["pet"].get("hp_upgrade").and_then(num).unwrap_or(0.0);
    let proto = proto_hp(items, p);
    let heat_hp = heat_bonuses(items, p, now)
        .get("hp")
        .and_then(num)
        .unwrap_or(0.0);
    (base * (1.0 + proto + heat_hp)) as i64
}

/// `view()`: `HangarShipsCommand.petView` (the P.E.T. panel).
/// `heat_lv`: the HEAT level of the current heat.
pub fn heat_lv(items: &ItemData, p: &mut Profile, now: f64) -> i64 {
    if !owned(p) {
        return 0;
    }
    let points = heat(items, p, now);
    let rows = pet(items)["heat"]["levels"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    heat_level(&rows, points) as i64
}

// ---------------------------------------------------------------- in space (`pet.py`: launch, stop, follow)

/// The profile's P.E.T. record (`self.d`).
fn record(p: &Profile) -> &Value {
    &p.d["pet"]
}

/// `grant_pet`: a new P.E.T. when there is none (`new_pet`), with its name and the fuel that waited in storage.
/// Whether one was given.
pub fn grant(items: &ItemData, p: &mut Profile, name: &str) -> bool {
    if owned(p) {
        return false;
    }
    let d = pet(items);
    let name = name.trim();
    let shown = if name.chars().count() >= 3 {
        json!(name.chars().take(20).collect::<String>())
    } else {
        d["name"].clone()
    };
    p.d["pet"] = json!({
        "uid": 7001, "name": shown, "level": 0, "ep": 0, "hp": d["hp"], "shield": 0,
        "fuel": d["start_fuel"], "destroyed": false, "gear": 1, "slot": d["start_slots"], "heat": 0.0,
        "hp_upgrade": 0,
    });
    let stored = p.resource("resource_pet-fuel") as i64;
    if stored > 0 {
        let room = (max_fuel(items) - fuel(p)) as i64;
        let add = stored.min(room).max(0);
        p.d["pet"]["fuel"] = json!(fuel(p) as i64 + add);
        p.add_resource("resource_pet-fuel", -add);
    }
    p.mark_dirty();
    true
}

/// `pid`: the P.E.T.'s entity id in space (7001; on a friend server each pilot's own).
pub fn uid(p: &Profile) -> i64 {
    if p.shared {
        return 160_000_000 + p.user_id().unwrap_or(0) % 10_000_000;
    }
    record(p)["uid"].as_i64().unwrap_or(7001)
}

pub fn name(p: &Profile) -> String {
    record(p)["name"].as_str().unwrap_or("P.E.T.").to_string()
}

pub fn level(p: &Profile) -> i64 {
    num(&record(p)["level"]).unwrap_or(0.0) as i64
}

pub fn fuel(p: &Profile) -> f64 {
    num(&record(p)["fuel"]).unwrap_or(0.0)
}

pub fn destroyed(p: &Profile) -> bool {
    truthy(&record(p)["destroyed"])
}

pub fn max_fuel(items: &ItemData) -> f64 {
    pet(items)["max_fuel"].as_f64().unwrap_or(0.0)
}

/// `speed()`: the P.E.T. follows at the ship's speed.
pub fn speed(p: &Profile) -> f64 {
    p.d["ship"]["speed"].as_f64().unwrap_or(300.0)
}

pub fn follow_distance(items: &ItemData) -> f64 {
    pet(items)["follow_distance"].as_f64().unwrap_or(150.0)
}

pub fn hp_now(p: &Profile) -> f64 {
    num(&record(p)["hp"]).unwrap_or(0.0)
}

pub fn shield_now(p: &Profile) -> f64 {
    num(&record(p)["shield"]).unwrap_or(0.0)
}

/// `hp_max()`: the base HP, its G-HP1 upgrades, the AI-HP protocol and HEAT's bonus.
pub fn hp_max_now(items: &ItemData, p: &mut Profile, now: f64) -> i64 {
    hp_max(items, p, now)
}

/// `shield_max()`: the generators' shield (HEAT's PX01 bonus and their upgrade levels), with the level's
/// shield share and the AI-SH protocol.
pub fn shield_max_now(items: &ItemData, p: &mut Profile, now: f64) -> i64 {
    let heat = heat_lv(items, p, now);
    let row = level_row(items, level(p));
    let ids = config_ids(p, "generators");
    let table = &items.e["shield_generators"];
    let px = pet(items)["heat"]["px01"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut total = 0.0;
    for iid in ids {
        let Some(loot) = p.d["items"]
            .get(iid.to_string())
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            continue;
        };
        let Some(g) = table.get(&loot) else {
            continue;
        };
        let base = g["shield"].as_f64().unwrap_or(0.0);
        let bonus = if heat >= 1 && loot.ends_with("-px01") {
            px.get((heat - 1) as usize).and_then(num).unwrap_or(0.0)
        } else {
            0.0
        };
        let ulv =
            p.d.get("upgrade_level")
                .and_then(|m| m.get(iid.to_string()))
                .and_then(num)
                .unwrap_or(0.0) as i64;
        total += base
            * (1.0 + bonus)
            * crate::upgrades::factor(items, &loot, ulv, crate::upgrades::SHIELD);
    }
    let proto_shield = proto(items, p, "shield");
    (total * (1.0 + row["shield"].as_f64().unwrap_or(0.0) + proto_shield)) as i64
}

/// `design()`: the equipped look.
fn design(items: &ItemData, p: &mut Profile) -> Option<String> {
    loadout_loots(items, p, "visual").into_iter().next()
}

/// `ship_type()`: the design's `game.xml` type, otherwise by level.
pub fn ship_type(items: &ItemData, p: &mut Profile) -> i64 {
    if let Some(d) = design(items, p)
        && let Some(t) = pet(items)["designs"].get(&d).and_then(Value::as_i64)
    {
        return t;
    }
    let lv = level(p);
    pet(items)["ship_type"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find(|r| {
            r.get(0)
                .and_then(Value::as_i64)
                .is_some_and(|need| lv >= need)
        })
        .and_then(|r| r.get(1).and_then(Value::as_i64))
        .unwrap_or(0)
}

/// `at_level`: the gear's values at level `lv` (lists are the levels' values).
fn at_level(info: &Value, lv: i64) -> Value {
    let mut out = serde_json::Map::new();
    if let Some(o) = info.as_object() {
        for (k, v) in o {
            let nv = match v {
                Value::Array(a) if !a.is_empty() => {
                    let idx = ((lv.max(1) as usize) - 1).min(a.len() - 1);
                    a[idx].clone()
                }
                other => other.clone(),
            };
            out.insert(k.clone(), nv);
        }
    }
    Value::Object(out)
}

/// `leveled('gears')`: the fitted gears with their upgrade level.
fn leveled(items: &ItemData, p: &mut Profile, slot: &str) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    for iid in config_ids(p, slot) {
        let Some(loot) = p.d["items"].get(iid.to_string()).and_then(Value::as_str) else {
            continue;
        };
        let lv =
            p.d.get("item_level")
                .and_then(|m| m.get(iid.to_string()))
                .and_then(num)
                .unwrap_or(1.0) as i64;
        out.push((loot.to_string(), lv));
    }
    let _ = items;
    out
}

/// The gear types that work in space (`WORKING`).
const WORKING_GEARS: [i64; 17] = [1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 20, 16, 18, 19, 17, 14];

/// `installed_gears`: gear type -> (lootId, its values at the level, level).
pub fn installed_gears(
    items: &ItemData,
    p: &mut Profile,
) -> std::collections::BTreeMap<i64, (String, Value, i64)> {
    let gears = pet(items)["gears"].clone();
    let mut out = std::collections::BTreeMap::new();
    for (loot, lv) in leveled(items, p, "gears") {
        if let Some(g) = gears.get(&loot) {
            let t = g["type"].as_i64().unwrap_or(0);
            out.entry(t).or_insert((loot.clone(), at_level(g, lv), lv));
        }
    }
    out
}

/// `ORE_DELAY`: the time the collector's beam takes (`items.json` `ores.harvest_sec`).
pub fn ore_delay(items: &ItemData) -> f64 {
    items
        .e
        .get("ores")
        .and_then(|o| o.get("harvest_sec"))
        .and_then(Value::as_f64)
        .unwrap_or(0.5)
}

/// One value of an installed gear at its level (``range``, ``hp_sec`` ...).
pub fn gear_value(items: &ItemData, p: &mut Profile, gear: i64, key: &str) -> f64 {
    installed_gears(items, p)
        .get(&gear)
        .and_then(|(_, values, _)| values.get(key))
        .and_then(num)
        .unwrap_or(0.0)
}

/// `gear_list`: the window's gears `(type, level, usable)`; passive and guard always.
pub fn gear_list(items: &ItemData, p: &mut Profile) -> Vec<(i64, i64, bool)> {
    let mut out = vec![(1i64, 1i64, true), (2, 1, true)];
    for (t, (_, values, lv)) in installed_gears(items, p) {
        let usable = WORKING_GEARS.contains(&t) && values.get("none").is_none();
        out.push((t, lv, usable));
    }
    out
}

/// `refresh`: P.E.T. equipment changed in the hangar while it is in space — its HP/shield are capped, the gear
/// falls back to guard when it is no longer usable, and the window gets `PetGearResetCommand`, the status and the
/// gears (the look's reload comes with a map respawn).
pub fn refresh_msgs(items: &ItemData, p: &mut Profile, now: f64) -> Vec<Msg> {
    let max_hp = hp_max(items, p, now);
    let max_shield = shield_max_now(items, p, now);
    let hp = hp_now(p).min(max_hp as f64);
    let shield = shield_now(p).min(max_shield as f64);
    p.d["pet"]["hp"] = json!(hp as i64);
    p.d["pet"]["shield"] = json!(shield as i64);
    let usable: Vec<i64> = gear_list(items, p)
        .into_iter()
        .filter(|(_, _, ok)| *ok)
        .map(|(t, _, _)| t)
        .collect();
    let gear = record(p)["gear"].as_i64().unwrap_or(2);
    if !usable.contains(&gear) {
        p.d["pet"]["gear"] = json!(2);
    }
    p.mark_dirty();
    let mut msgs = vec![("PetGearResetCommand".to_string(), json!({}))];
    msgs.push(status_msg(items, p, now));
    msgs.extend(gear_msgs(items, p));
    msgs
}

/// `gear_msgs`: `PetGearAddCommand` per gear of the window.
pub fn gear_msgs(items: &ItemData, p: &mut Profile) -> Vec<Msg> {
    gear_list(items, p)
        .into_iter()
        .map(|(t, lv, ok)| {
            (
                "PetGearAddCommand".to_string(),
                json!({"gearType": {"_": "PetGearTypeModule", "typeValue": t},
                       "level": lv, "amount": 0, "enabled": ok}),
            )
        })
        .collect()
}

/// `select_msg`: the selected gear, with the locator's chosen target.
pub fn select_msg_opt(p: &Profile, opt: Option<i64>) -> Msg {
    let t = record(p)["gear"].as_i64().unwrap_or(2);
    (
        "PetGearSelectCommand".to_string(),
        json!({"gearType": {"_": "PetGearTypeModule", "typeValue": t},
               "optionalParams": opt.map_or_else(Vec::new, |v| vec![json!(v)])}),
    )
}

pub fn select_msg(p: &Profile) -> Msg {
    select_msg_opt(p, None)
}

/// `release_visual`: Heat Release's visual above the P.E.T. (modifier 107).
pub fn release_visual(p: &Profile, on: bool) -> Msg {
    (
        "VisualModifierCommand".to_string(),
        json!({"userId": uid(p), "modifier": 107, "attribute": 0,
               "additionalAttribute": "", "count": 0, "activated": on}),
    )
}

/// `link_visual`: HP Link's visual above the P.E.T., its attribute the linked ship.
pub fn link_visual(p: &Profile, on: bool, ship: i64) -> Msg {
    (
        "VisualModifierCommand".to_string(),
        json!({"userId": uid(p), "modifier": 86, "attribute": ship,
               "additionalAttribute": "", "count": 0, "activated": on}),
    )
}

/// `locator_msgs`: a locator gear's selectable targets.
pub fn locator_msg(gear: i64, values: &[i64]) -> Msg {
    (
        "PetLocatorGearInitializationCommand".to_string(),
        json!({"locatorType": {"_": "PetGearTypeModule", "typeValue": gear},
               "possibleTargetValues": values}),
    )
}

/// `gain_xp`: the P.E.T. earns `ep_share` of the EP paid to the ship while it is in space (boosters and the panel's
/// `pet_ep` multiplier included); on a level-up the look and the status come again.
pub fn gain_xp(
    items: &ItemData,
    p: &mut Profile,
    ep: i64,
    active: bool,
    settings: &Settings,
    now: f64,
    mods: &[(String, f64)],
) -> (Vec<Msg>, Option<i64>) {
    if !active || ep <= 0 || !owned(p) {
        return (Vec::new(), None);
    }
    let share = pet(items)["ep_share"].as_f64().unwrap_or(0.0);
    let bonus = mods
        .iter()
        .find(|(k, _)| k == "pet_ep")
        .map_or(1.0, |(_, v)| 1.0 + v);
    let add = (ep as f64 * share * bonus * settings.multiplier("pet_ep", None)) as i64;
    if add == 0 {
        return (Vec::new(), None);
    }
    let (old, level, new_ep, next) = {
        let rows = pet_levels(items).to_vec();
        let d = p.d["pet"].as_object_mut().expect("pet");
        let ep = d.get("ep").and_then(num).unwrap_or(0.0) + add as f64;
        d.insert("ep".into(), json!(ep));
        let mut level = d.get("level").and_then(num).unwrap_or(0.0) as usize;
        while level + 1 < rows.len()
            && ep >= rows[level + 1]["ep"].as_f64().unwrap_or(f64::INFINITY)
        {
            level += 1;
        }
        let old = d.get("level").and_then(num).unwrap_or(0.0) as i64;
        d.insert("level".into(), json!(level));
        p.mark_dirty();
        let next = next_xp(items, p);
        (old, level as i64, ep as i64, next)
    };
    let mut msgs = vec![(
        "PetExperiencePointsUpdateCommand".to_string(),
        json!({"currentExperiencePoints": new_ep, "maxExperiencePoints": next}),
    )];
    let leveled = level > old;
    if leveled {
        let stype = ship_type(items, p);
        msgs.push((
            "PetLevelUpdateCommand".to_string(),
            json!({"petLevel": level, "petExperiencePointsUntilNextLevel": next,
                   "designId": stype, "expansionStage": 1}),
        ));
        msgs.push(status_msg(items, p, now));
    }
    (msgs, if leveled { Some(level) } else { None })
}

/// `laser_damage()`: the P.E.T.'s lasers' total damage (lasers' hit, the level's damage share, the AI-LA/AI-AL
/// protocols, the ammo multiplier and the damage roll; upgrades, PX01 and the flat extras come later).
pub fn laser_damage(
    items: &ItemData,
    lasers_table: &crate::lasers::Lasers,
    p: &mut Profile,
    target: Option<&str>,
    rng: &mut lo_core::pyrandom::Random,
    now: f64,
    cfg: &crate::combat::CombatCfg,
) -> i64 {
    let fitted = lasers(items, p, now);
    let base: f64 = fitted
        .iter()
        .map(|l| lasers_table.hit(l, target, false, rng))
        .sum();
    if base <= 0.0 {
        return 0;
    }
    let row = level_row(items, level(p));
    let mut factor = 1.0 + row["damage"].as_f64().unwrap_or(0.0);
    factor += proto(items, p, "laser");
    if target.is_some() {
        factor += proto(items, p, "alien");
    }
    let ammo = p.d["selected"]
        .get("laser")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mult = items
        .e
        .get("laser_ammo")
        .and_then(|a| a.get(ammo))
        .and_then(|a| a.get("multiplier"))
        .and_then(Value::as_f64)
        .unwrap_or(1.0);
    let roll = rng.uniform(cfg.damage_random.0, cfg.damage_random.1);
    (base * factor * mult * roll) as i64
}

/// `lasers()`: the fitted lasers and those in the HEAT slot (from its level on).
pub fn lasers(items: &ItemData, p: &mut Profile, now: f64) -> Vec<String> {
    let mut out = loadout_loots(items, p, "lasers");
    let heat = heat_lv(items, p, now);
    let slot_level = pet(items)["heat"]["slot_level"].as_i64().unwrap_or(4);
    if heat >= slot_level {
        let table = &items.e["lasers"];
        for loot in loadout_loots(items, p, "heat") {
            if loot.starts_with("equipment_weapon_laser_") && table.get(&loot).is_some() {
                out.push(loot);
            }
        }
    }
    out.retain(|l| items.e["lasers"].get(l).is_some());
    out
}

/// `fuel_msg()`: the fuel gauge.
pub fn fuel_msg(items: &ItemData, p: &Profile) -> Msg {
    (
        "PetFuelUpdateCommand".to_string(),
        json!({"petFuelNow": fuel(p) as i64, "petFuelMax": max_fuel(items) as i64}),
    )
}

/// `fuel_per_min()`: the level's rate, the AI-FU protocol, the HEAT level and the panel's multiplier (the gears'
/// multipliers come with the gears).
pub fn fuel_per_min(items: &ItemData, p: &mut Profile, now: f64, settings: &Settings) -> f64 {
    let row = level_row(items, level(p));
    let base = row["fuel_per_min"].as_f64().unwrap_or(0.0);
    let proto = proto(items, p, "fuel");
    let heat = heat_lv(items, p, now) as f64;
    base * (1.0 + proto) * (1.0 + 0.05 * heat) * settings.multiplier("pet_fuel", None)
}

pub fn next_xp_now(items: &ItemData, p: &Profile) -> Value {
    next_xp(items, p)
}

/// `init_msg`: the P.E.T. window's buttons.
pub fn init_msg(p: &Profile) -> Msg {
    let own = owned(p);
    (
        "PetInitializationCommand".to_string(),
        json!({"hasPet": own, "hasFuel": own && fuel(p) > 0.0, "petIsAlive": own && !destroyed(p)}),
    )
}

/// `status_msg`: the P.E.T. window's values.
pub fn status_msg(items: &ItemData, p: &mut Profile, now: f64) -> Msg {
    let pid = uid(p);
    let level = level(p);
    let max_hp = hp_max(items, p, now);
    let max_shield = shield_max_now(items, p, now);
    let next = next_xp(items, p);
    let (hp, shield, fuel_now, name, ep) = (
        hp_now(p),
        shield_now(p),
        fuel(p),
        name(p),
        num(&record(p)["ep"]).unwrap_or(0.0),
    );
    (
        "PetStatusCommand".to_string(),
        json!({
            "petId": pid, "petLevel": level, "petExperiencePoints": ep,
            "petExperiencePointsUntilNextLevel": next,
            "petHitPoints": hp as i64, "petHitPointsMax": max_hp,
            "petShieldEnergyNow": shield as i64, "petShieldEnergyMax": max_shield,
            "petCurrentFuel": fuel_now as i64, "petMaxFuel": max_fuel(items) as i64,
            "petSpeed": speed(p), "petName": name, "petLootId": "",
        }),
    )
}

/// `activation_msg`: the P.E.T. unit in space (`PetHeroActivationCommand`).
pub fn activation_msg(items: &ItemData, p: &mut Profile, x: f64, y: f64) -> Msg {
    let owner = p.user_id().unwrap_or(0).max(0);
    let (pid, lvl, nm, faction, stype) = (
        uid(p),
        level(p),
        name(p),
        p.d["pilot"]
            .get("factionId")
            .and_then(Value::as_i64)
            .unwrap_or(1),
        ship_type(items, p),
    );
    (
        "PetHeroActivationCommand".to_string(),
        json!({
            "ownerId": owner, "petId": pid, "shipType": stype, "expansionStage": 1,
            "petName": nm, "factionId": faction, "clanId": 0, "petLevel": lvl,
            "clanTag": "", "x": x as i64, "y": y as i64, "petSpeed": speed(p),
            "minimapStrategyModule": {"_": "MinimapStrategyModule", "minimapStrategy": 0},
        }),
    )
}

pub fn view(items: &ItemData, settings: &Settings, p: &mut Profile, now: f64) -> Value {
    let zeros: [(&str, Value); 25] = [
        ("petHeatSlotPrice", json!(0)),
        ("maxGearSlots", json!(0)),
        ("petGearsSlotPrice", json!(0)),
        ("rootId", json!("")),
        ("petProtocolsSlotPrice", json!(0)),
        ("maxFuel", json!(0)),
        ("maxLaserSlots", json!(0)),
        ("petRenamePrice", json!(0)),
        ("maxHeatSlots", json!(0)),
        ("expNextLevel", json!(0)),
        ("shieldGenerators", json!(0)),
        ("fuel", json!(0)),
        ("hitPoints", json!(0)),
        ("petGeneratorsSlotPrice", json!(0)),
        ("petLasersSlotPrice", json!(0)),
        ("exp", json!(0)),
        ("maxHitPoints", json!(0)),
        ("damageDistribution", json!(0)),
        ("level", json!(0)),
        ("maxDamageDistribution", json!(0)),
        ("maxProtocolSlots", json!(0)),
        ("lasers", json!(0)),
        ("maxGeneratorSlots", json!(0)),
        ("name", json!("")),
        ("maxLasers", json!(0)),
    ];
    let mut base: serde_json::Map<String, Value> =
        zeros.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    if owned(p) {
        let petd = pet(items);
        let lasers = loadout_loots(items, p, "lasers");
        let generators = loadout_loots(items, p, "generators");
        let hp = hp_max(items, p, now);
        let level = p.d["pet"].get("level").cloned().unwrap_or(json!(0));
        let hit = p.d["pet"].get("hp").and_then(num).unwrap_or(0.0) as i64;
        let fuel = p.d["pet"].get("fuel").and_then(num).unwrap_or(0.0) as i64;
        let mut set = |k: &str, v: Value| {
            base.insert(k.to_string(), v);
        };
        set("rootId", petd["loot"].clone());
        set("name", p.d["pet"].get("name").cloned().unwrap_or(json!("")));
        set("level", level);
        set("exp", p.d["pet"].get("ep").cloned().unwrap_or(json!(0)));
        set("expNextLevel", next_xp(items, p));
        set("hitPoints", json!(hit));
        set("maxHitPoints", json!(hp));
        set("fuel", json!(fuel));
        set("maxFuel", petd["max_fuel"].clone());
        set("lasers", json!(lasers.len() as i64));
        set("maxLasers", json!(open_slots(items, p, "lasers")));
        set("shieldGenerators", json!(generators.len() as i64));
        set("maxLaserSlots", json!(open_slots(items, p, "lasers")));
        set(
            "maxGeneratorSlots",
            json!(open_slots(items, p, "generators")),
        );
        set("maxGearSlots", json!(open_slots(items, p, "gears")));
        set("maxProtocolSlots", json!(open_slots(items, p, "protocols")));
        set(
            "petLasersSlotPrice",
            json!(slot_price(items, settings, p, "lasers")),
        );
        set(
            "petGeneratorsSlotPrice",
            json!(slot_price(items, settings, p, "generators")),
        );
        set(
            "petGearsSlotPrice",
            json!(slot_price(items, settings, p, "gears")),
        );
        set(
            "petProtocolsSlotPrice",
            json!(slot_price(items, settings, p, "protocols")),
        );
        set("maxHeatSlots", json!(open_slots(items, p, "heat")));
        set(
            "petHeatSlotPrice",
            json!(slot_price(items, settings, p, "heat")),
        );
        set("petRenamePrice", json!(rename_price(items, settings)));
    }
    base.insert("_".into(), json!("HangarShipPetView"));
    Value::Object(base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lo_data::GameData;
    use std::path::Path;

    fn items() -> ItemData {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        ItemData::load(&GameData::new(dir.canonicalize().expect("data"), None)).expect("items")
    }

    fn profile(pet: Value) -> Profile {
        Profile::from_value("x.json", json!({"pet": pet}))
    }

    #[test]
    fn no_pet_has_no_login_messages() {
        let items = items();
        let mut p = Profile::from_value("x.json", json!({}));
        assert!(login_msgs(&items, &Settings::unbound(), &mut p, 1000.0).is_empty());
    }

    #[test]
    fn the_space_messages_carry_the_pets_values() {
        let items = items();
        let mut p = Profile::from_value(
            "x.json",
            json!({
                "pet": {"uid": 7001, "name": "Rex", "level": 0, "ep": 0, "hp": 50000,
                        "shield": 0, "fuel": 100000, "destroyed": false, "gear": 1,
                        "slot": {}, "heat": 0.0, "heat_time": 1000.0},
                "pilot": {"userId": 7}, "active_ship": "1",
                "ships": {"1": {"lootId": "ship_goliath", "active_config": "1",
                                "pet_config": {"1": {}}}},
            }),
        );
        let (name, init) = init_msg(&p);
        assert_eq!(name, "PetInitializationCommand");
        assert_eq!(init["hasPet"], true);
        assert_eq!(init["hasFuel"], true);
        assert_eq!(init["petIsAlive"], true);
        let (name, status) = status_msg(&items, &mut p, 1000.0);
        assert_eq!(name, "PetStatusCommand");
        assert_eq!(status["petId"], 7001);
        assert_eq!(status["petName"], "Rex");
        assert_eq!(status["petHitPoints"], 50000);
        assert_eq!(status["petHitPointsMax"], 50000);
        assert_eq!(status["petCurrentFuel"], 100000);
        assert_eq!(status["petMaxFuel"], 100000);
        assert_eq!(
            status["petSpeed"],
            p.d["ship"]["speed"].as_f64().unwrap_or(300.0)
        );
        let (name, activation) = activation_msg(&items, &mut p, 1500.0, 2500.0);
        assert_eq!(name, "PetHeroActivationCommand");
        assert_eq!(activation["petId"], 7001);
        assert_eq!(activation["petName"], "Rex");
        assert_eq!(activation["x"], 1500);
        assert_eq!(activation["y"], 2500);
        // level 0 costs 5 fuel a minute, no protocol and no HEAT
        let rate = fuel_per_min(&items, &mut p, 1000.0, &Settings::unbound());
        assert_eq!(rate, 5.0);
        let (name, fuel) = fuel_msg(&items, &p);
        assert_eq!(name, "PetFuelUpdateCommand");
        assert_eq!(fuel["petFuelNow"], 100000);
        assert_eq!(fuel["petFuelMax"], 100000);
    }

    #[test]
    fn a_hangar_change_refreshes_the_pet() {
        let items = items();
        let mut p = Profile::from_value(
            "x.json",
            json!({
                "pet": {"uid": 7001, "level": 0, "hp": 999999, "shield": 0, "gear": 9,
                        "slot": {}, "heat": 0.0, "heat_time": 1000.0},
                "active_ship": "1",
                "ships": {"1": {"lootId": "ship_goliath", "active_config": "1",
                                "pet_config": {"1": {}}}},
            }),
        );
        let msgs = refresh_msgs(&items, &mut p, 1000.0);
        assert_eq!(msgs[0].0, "PetGearResetCommand");
        assert_eq!(msgs[1].0, "PetStatusCommand");
        assert_eq!(p.d["pet"]["hp"], 50000);
        // the repair gear is not fitted any more: back to guard
        assert_eq!(p.d["pet"]["gear"], 2);
    }

    #[test]
    fn the_shield_message_and_calm_rates() {
        let items = items();
        let mut p = Profile::from_value(
            "x.json",
            json!({
                "pet": {"uid": 7001, "level": 0, "hp": 50000, "shield": 0,
                        "slot": {}, "heat": 0.0, "heat_time": 1000.0},
                "active_ship": "1",
                "ships": {"1": {"lootId": "ship_goliath", "active_config": "1",
                                "pet_config": {"1": {}}}},
            }),
        );
        let (name, msg) = shield_msg(&items, &mut p, 1000.0);
        assert_eq!(name, "PetShieldUpdateCommand");
        assert_eq!(msg["petShieldNow"], 0);
        assert_eq!(msg["petShieldMax"], 0);
        assert_eq!(out_of_combat_sec(&items), 5.0);
        assert!((shield_regen(&items) - 0.04).abs() < 1e-9);
    }

    #[test]
    fn a_locator_selects_its_target() {
        let p = profile(json!({"uid": 7001, "level": 0, "gear": 6, "slot": {}}));
        let msg = select_msg_opt(&p, Some(71));
        assert_eq!(msg.0, "PetGearSelectCommand");
        assert_eq!(msg.1["gearType"]["typeValue"], 6);
        assert_eq!(msg.1["optionalParams"], serde_json::json!([71]));
        let loc = locator_msg(6, &[71, 84]);
        assert_eq!(loc.0, "PetLocatorGearInitializationCommand");
        assert_eq!(loc.1["locatorType"]["typeValue"], 6);
        assert_eq!(loc.1["possibleTargetValues"], serde_json::json!([71, 84]));
    }

    #[test]
    fn the_heat_rises_and_levels_up() {
        let items = items();
        let mut p = Profile::from_value(
            "x.json",
            json!({
                "pet": {"uid": 7001, "level": 0, "heat": 74.9, "heat_time": 1000.0,
                        "slot": {}},
                "active_ship": "1",
                "ships": {"1": {"lootId": "ship_goliath", "active_config": "1",
                                "pet_config": {"1": {}}}},
            }),
        );
        let gain = heat_gain(&items, &mut p, false);
        assert!((gain - 1.8957 / 60.0).abs() < 1e-9, "{gain}");
        assert!(add_heat(&items, &mut p, 1001.0, 0.2));
        assert_eq!(heat_lv(&items, &mut p, 1001.0), 1);
        assert!((heat_now(&p) - 75.1).abs() < 1e-9);
        assert!(!add_heat(&items, &mut p, 1002.0, 0.1));
    }

    #[test]
    fn a_pet_without_lasers_deals_no_damage() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let data = GameData::new(dir.canonicalize().expect("data"), None);
        let items = ItemData::load(&data).expect("items");
        let lasers = crate::lasers::Lasers::load(&data).expect("lasers");
        let mut p = Profile::from_value(
            "x.json",
            json!({
                "pet": {"uid": 7001, "level": 0, "slot": {}, "heat": 0.0, "heat_time": 1000.0},
                "active_ship": "1",
                "ships": {"1": {"lootId": "ship_goliath", "active_config": "1",
                                "pet_config": {"1": {}}}},
            }),
        );
        let mut rng = lo_core::pyrandom::Random::new(1);
        let cfg = crate::combat::CombatCfg::load(&json!({}), &json!({}));
        assert_eq!(
            laser_damage(
                &items,
                &lasers,
                &mut p,
                Some("Streuner"),
                &mut rng,
                1000.0,
                &cfg
            ),
            0
        );
    }

    #[test]
    fn the_fuel_shortcut_buys_a_thousand_units() {
        let items = items();
        assert_eq!(fuel_buy(&items, &Settings::unbound()), (1000, 250));
    }

    #[test]
    fn a_repaired_pet_returns_with_a_share_of_its_hp() {
        let items = items();
        let mut p = Profile::from_value(
            "x.json",
            json!({
                "pet": {"uid": 7001, "level": 0, "hp": 0, "shield": 0, "destroyed": true,
                        "slot": {}, "heat": 0.0, "heat_time": 1000.0},
                "active_ship": "1",
                "ships": {"1": {"lootId": "ship_goliath", "active_config": "1",
                                "pet_config": {"1": {}}}},
            }),
        );
        let (hp, shield) = repair_values(&items, &mut p, 1000.0);
        assert_eq!(hp, 2500);
        assert_eq!(shield, 0);
        assert_eq!(repair_cost_now(&items, &p, &Settings::unbound()), 0);
    }

    #[test]
    fn the_pet_earns_its_share_of_the_ep() {
        let items = items();
        let mut p = Profile::from_value(
            "x.json",
            json!({
                "pet": {"uid": 7001, "level": 0, "ep": 0, "slot": {}, "heat": 0.0, "heat_time": 1000.0},
                "active_ship": "1",
                "ships": {"1": {"lootId": "ship_goliath", "active_config": "1",
                                "pet_config": {"1": {}}}},
            }),
        );
        let (msgs, leveled) = gain_xp(
            &items,
            &mut p,
            10_000,
            true,
            &Settings::unbound(),
            1000.0,
            &[],
        );
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].0, "PetExperiencePointsUpdateCommand");
        assert_eq!(msgs[0].1["currentExperiencePoints"], 500);
        assert_eq!(msgs[0].1["maxExperiencePoints"], 8000);
        assert_eq!(leveled, None);
        // crossing the level 1's 8,000 EP: the level and the status come again
        let (msgs, leveled) = gain_xp(
            &items,
            &mut p,
            150_000,
            true,
            &Settings::unbound(),
            1001.0,
            &[],
        );
        assert_eq!(leveled, Some(1));
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[1].0, "PetLevelUpdateCommand");
        assert_eq!(msgs[1].1["petLevel"], 1);
        assert_eq!(msgs[2].0, "PetStatusCommand");
        assert_eq!(p.d["pet"]["level"], 1);
    }

    #[test]
    fn the_gear_list_has_passive_guard_and_the_fitted_gears() {
        let items = items();
        let mut p = Profile::from_value(
            "x.json",
            json!({
                "pet": {"uid": 7001, "level": 0, "slot": {}, "heat": 0.0, "heat_time": 1000.0},
                "items": {"5": "equipment_petgear_g-rep1"},
                "item_level": {"5": 0},
                "active_ship": "1",
                "ships": {"1": {"lootId": "ship_goliath", "active_config": "1",
                                "pet_config": {"1": {"gears": [5]}}}},
            }),
        );
        let list = gear_list(&items, &mut p);
        assert_eq!(list[0], (1, 1, true));
        assert_eq!(list[1], (2, 1, true));
        assert_eq!(list[2], (9, 0, true), "{list:?}");
        let msgs = gear_msgs(&items, &mut p);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[2].0, "PetGearAddCommand");
        assert_eq!(msgs[2].1["gearType"]["typeValue"], 9);
        assert_eq!(msgs[2].1["enabled"], true);
        assert_eq!(select_msg(&p).1["gearType"]["typeValue"], 2);
    }

    #[test]
    fn heat_gauge() {
        let items = items();
        let mut p = profile(json!({"level": 1, "heat": 0.0, "heat_time": 1000.0}));
        let (name, f) = heat_msg(&items, &mut p, 1000.0);
        assert_eq!(name, "PetHeatUpdateCommand");
        assert_eq!(f["heatState"], STABLE);
        assert_eq!(f["heatLevel"], 0);
        assert_eq!(f["petHeatAmountMax"], 75.0);
        assert_eq!(f["petHeatAmount"], 0.0);
    }

    #[test]
    fn heat_cools_at_the_series_rate() {
        let items = items();
        let mut p = profile(json!({"level": 1, "heat": 100.0, "heat_time": 999.0}));
        // one second at 0.5/s: still above the 75 threshold, so it simply drops by 0.5
        let (_, f) = heat_msg(&items, &mut p, 1000.0);
        assert_eq!(f["petHeatAmount"], 99.5);
        assert_eq!(f["heatLevel"], 1);
    }

    #[test]
    fn destroyed_pet_shows_the_repair_button() {
        let items = items();
        let mut p =
            profile(json!({"level": 1, "heat": 0.0, "heat_time": 1000.0, "destroyed": true}));
        let msgs = login_msgs(&items, &Settings::unbound(), &mut p, 1000.0);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].0, "PetUIRepairButtonCommand");
        assert_eq!(msgs[0].1["enabled"], true);
        assert_eq!(msgs[0].1["repairCosts"], 0);
        assert_eq!(msgs[1].0, "PetHeatUpdateCommand");
    }
}
