//! Ship abilities (OpenOrbit's `ship_ability.py`, data `ship_abilities.json`). The ship's
//! ability row, durations, timers, bonuses and the shortcut bar state; what they do in space is in `lo-net`'s `abilities`.

use crate::items::ItemData;
use crate::technology::{ACTIVE, COOLING, READY, Timer};
use lo_core::settings::{fmt_g, truthy};
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Map, Value, json};

fn abilities(items: &ItemData) -> &Value {
    &items.abilities["skills"]
}

/// Whether the menu item is a ship ability (`item in ABILITIES`).
pub fn is_ability(items: &ItemData, item: &str) -> bool {
    abilities(items).get(item).is_some()
}

/// The ship's ability row: the worn design's own row, otherwise the ship's (`row`).
pub fn row<'a>(items: &'a ItemData, p: &Profile) -> &'a Value {
    let ships = &items.abilities["ships"];
    let s = p.ship(None);
    let design = s
        .get("design")
        .and_then(Value::as_str)
        .filter(|d| !d.is_empty())
        .unwrap_or("");
    match ships.get(design).filter(|r| truthy(r)) {
        Some(r) => r,
        None => {
            static EMPTY: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
            s.get("lootId")
                .and_then(Value::as_str)
                .and_then(|l| ships.get(l))
                .unwrap_or_else(|| EMPTY.get_or_init(|| json!({})))
        }
    }
}

/// The active ship's abilities (`ship_items`).
pub fn ship_items(items: &ItemData, p: &Profile) -> Vec<String> {
    row(items, p)["skills"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

pub fn factor(items: &ItemData, p: &Profile, item: &str, key: &str) -> f64 {
    row(items, p)
        .get("multipliers")
        .and_then(|m| m.get(item))
        .and_then(|m| m.get(key))
        .and_then(num)
        .unwrap_or(1.0)
}

fn special<'a>(items: &'a ItemData, p: &Profile, item: &str) -> Option<&'a Value> {
    row(items, p).get("special").and_then(|s| s.get(item))
}

/// The ability itself (`ABILITIES[item]`).
pub fn row_of<'a>(items: &'a ItemData, item: &str) -> &'a Value {
    &abilities(items)[item]
}

/// `effect_def`: the ability's effect, with the ship's own values.
pub fn effect_def(items: &ItemData, p: &Profile, item: &str) -> Map<String, Value> {
    let mut e = abilities(items)[item]["effect"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let own = special(items, p, item).and_then(|o| o.get("effect"));
    e.extend(own.and_then(Value::as_object).cloned().unwrap_or_default());
    e
}

/// `cooldown` before the pilot's bonus and the panel's multiplier.
pub fn cooldown(items: &ItemData, p: &Profile, item: &str) -> f64 {
    let own = special(items, p, item).and_then(|o| o.get("cooldown_sec"));
    own.and_then(num).unwrap_or_else(|| {
        abilities(items)[item]["cooldown_sec"]
            .as_f64()
            .unwrap_or(0.0)
            * factor(items, p, item, "cooldown")
    })
}

/// The ability's record, created when it has none yet; the caller changes it.
pub fn state_of<'a>(p: &'a mut Profile, item: &str) -> &'a mut Map<String, Value> {
    p.mark_dirty();
    let row = state(p).entry(item.to_string()).or_insert(Value::Null);
    if !row.is_object() {
        *row = json!({});
    }
    row.as_object_mut().expect("ability")
}

/// `take`: an effect that applies once, to the next shot -> its value, or 0.
pub fn take(items: &ItemData, p: &mut Profile, key: &str) -> f64 {
    for item in ship_items(items, p) {
        if !effect_def(items, p, &item).contains_key(key) {
            continue;
        }
        let own = state(p).get_mut(&item).and_then(Value::as_object_mut);
        let Some(own) = own.filter(|s| s.get("pending").is_some_and(lo_save::truthy)) else {
            continue;
        };
        let value = own.shift_remove("pending");
        p.mark_dirty();
        return value.and_then(|v| v.as_f64()).unwrap_or(0.0);
    }
    0.0
}

/// `charge`: one more charge for the abilities filled by `kind` (`kills`, `chain`).
pub fn charge(items: &ItemData, p: &mut Profile, kind: &str, n: f64) {
    for item in ship_items(items, p) {
        let cargo = effect_def(items, p, &item).remove("cargo");
        let Some(cargo) = cargo.filter(|c| n > 0.0 && c["source"].as_str() == Some(kind)) else {
            continue;
        };
        let max = num(&cargo["maximum"]).unwrap_or(0.0);
        let s = state_of(p, &item);
        let new = (s.get("cargo").and_then(num).unwrap_or(0.0) + n).min(max);
        s.insert("cargo".into(), json!(new as i64));
    }
}

/// `mods`: the bonuses of the running abilities. `modules`: the bonuses of the fitted modules (Self Reversal).
pub fn mods(
    items: &ItemData,
    p: &mut Profile,
    now: f64,
    modules: impl Fn(&mut Profile) -> Map<String, Value>,
) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    let rows = |v: Option<&Value>| -> Vec<(String, f64)> {
        let all = v.and_then(Value::as_object).into_iter().flatten();
        all.map(|(k, v)| (k.clone(), num(v).unwrap_or(0.0)))
            .collect()
    };
    for item in ship_items(items, p) {
        if !is_active(items, p, &item, now) {
            continue;
        }
        let e = effect_def(items, p, &item);
        out.extend(rows(e.get("mods")));
        if let Some(rage) = e.get("rage_hp").and_then(num) {
            // Berserk: each percent of the hull lost gives one of laser damage
            let g = |k: &str| num(&p.d["ship"][k]).unwrap_or(0.0);
            let max = if g("hitMax") == 0.0 { 1.0 } else { g("hitMax") };
            let lost = (1.0 - g("hitPoints") / max).max(0.0);
            out.push(("laser".into(), lost * rage));
        }
        if let Some(c) = e.get("cargo") {
            // as much as the charges spent on it; each of Stockpile's is worth a little more than the one before
            let n = num(&p.d["ship_abilities"][&item]["spent"]).unwrap_or(0.0);
            out.extend(rows(c.get("mods")).into_iter().map(|(k, v)| (k, v * n)));
            let ramp = rows(c.get("ramp")).into_iter();
            out.extend(ramp.map(|(k, v)| (k, v * n * (n + 1.0) / 2.0)));
            if let Some(max) = c.get("max_speed").and_then(num) {
                out.push(("max_speed".into(), max));
            }
        }
        if let Some(r) = e.get("reverse") {
            let fitted = rows(Some(&Value::Object(modules(p)))).into_iter();
            let bad: Vec<(String, f64)> = fitted.filter(|(_, v)| *v < 0.0).collect();
            if bad.is_empty() {
                out.extend(rows(Some(r)));
            } else {
                out.extend(bad.into_iter().map(|(k, v)| (k, -2.0 * v)));
            }
        }
    }
    out
}

/// `timer_msg`.
pub fn timer_msg(items: &ItemData, p: &mut Profile, item: &str, now: f64) -> (String, Value) {
    let t = timer_fields(items, p, item, now);
    (
        "MenuItemTimerCommand".to_string(),
        json!({"activatable": t.activatable, "timerState": {"_": "TimerStateModule", "timerStateValue": t.state},
               "menuItemId": item, "maxTime": t.max_time, "time": t.time}),
    )
}

/// The ability's duration in seconds, with the ship's own value (`duration`).
pub fn duration(items: &ItemData, p: &Profile, item: &str) -> f64 {
    num(&duration_value(items, p, item)).unwrap_or(0.0)
}

/// [`duration`] with Python's number type (the ship's own value is kept as written: `0` stays an integer).
pub fn duration_value(items: &ItemData, p: &Profile, item: &str) -> Value {
    if let Some(d) = special(items, p, item)
        .and_then(|o| o.get("duration_sec"))
        .filter(|d| num(d).is_some())
    {
        return d.clone();
    }
    json!(
        abilities(items)[item]["duration_sec"]
            .as_f64()
            .unwrap_or(0.0)
            * factor(items, p, item, "duration")
    )
}

fn state(p: &mut Profile) -> &mut Map<String, Value> {
    p.d.as_object_mut()
        .expect("profile")
        .entry("ship_abilities")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("ship_abilities")
}

pub fn is_active(items: &ItemData, p: &mut Profile, item: &str, now: f64) -> bool {
    let Some(def) = abilities(items).get(item) else {
        return false;
    };
    let s = state(p).get(item).cloned().unwrap_or(json!({}));
    if def.get("toggle").is_some_and(truthy) {
        return s.get("on").is_some_and(truthy);
    }
    now < s.get("end_time").and_then(num).unwrap_or(0.0)
}

/// One effect of the running abilities, with the ship's own value (`effect`); `None` when none has it.
pub fn effect(items: &ItemData, p: &Profile, key: &str, now: f64) -> Option<Value> {
    let states = p.d.get("ship_abilities");
    ship_items(items, p).into_iter().find_map(|item| {
        let def = abilities(items).get(&item)?;
        let s = states.and_then(|s| s.get(&item));
        let active = if def.get("toggle").is_some_and(truthy) {
            s.and_then(|s| s.get("on")).is_some_and(truthy)
        } else {
            now < s
                .and_then(|s| s.get("end_time"))
                .and_then(num)
                .unwrap_or(0.0)
        };
        if !active {
            return None;
        }
        special(items, p, &item)
            .and_then(|o| o.get("effect"))
            .and_then(|e| e.get(key))
            .or_else(|| def["effect"].get(key))
            .cloned()
    })
}

/// `range_bonus`: Momentum's and Stockpile's charges lengthen the laser while the ability is off.
pub fn range_bonus(items: &ItemData, p: &mut Profile, now: f64) -> f64 {
    let mut sum = 0.0;
    for item in ship_items(items, p) {
        let own = special(items, p, &item).and_then(|o| o.get("effect"));
        let cargo = own.and_then(|e| e.get("cargo")).cloned();
        let cargo = cargo
            .or_else(|| abilities(items).get(&item)?["effect"].get("cargo").cloned())
            .unwrap_or(Value::Null);
        if cargo.is_null() || is_active(items, p, &item, now) {
            continue;
        }
        let charges = state(p)
            .get(&item)
            .and_then(|s| s.get("cargo"))
            .and_then(num);
        sum += cargo.get("range").and_then(num).unwrap_or(0.0) * charges.unwrap_or(0.0);
    }
    sum
}

/// Hidden now: the cloaking CPU, or Ultimate Cloaking still running (`Profile.cloaked`: a re-login within its 30 s).
pub fn cloaked(items: &ItemData, p: &Profile, now: f64) -> bool {
    p.d.get("cpu_hidden").is_some_and(truthy)
        || effect(items, p, "cloak", now).is_some_and(|v| truthy(&v))
}

/// The ability's timer (`timer_fields`).
pub fn timer_fields(items: &ItemData, p: &mut Profile, item: &str, now: f64) -> Timer {
    let s = state(p).get(item).cloned().unwrap_or(json!({}));
    let g = |k: &str| s.get(k).and_then(num).unwrap_or(0.0);
    if is_active(items, p, item, now) {
        if abilities(items)[item].get("toggle").is_some_and(truthy) {
            return Timer {
                activatable: now >= g("ready"),
                state: ACTIVE,
                max_time: json!(0),
                time: 0,
            };
        }
        return Timer {
            activatable: false,
            state: ACTIVE,
            max_time: s.get("duration_ms").cloned().unwrap_or(json!(0)),
            time: 0i64.max(((g("end_time") - now) * 1000.0) as i64),
        };
    }
    if now < g("ready") {
        return Timer {
            activatable: false,
            state: COOLING,
            max_time: s.get("cooldown_ms").cloned().unwrap_or(json!(0)),
            time: ((g("ready") - now) * 1000.0) as i64,
        };
    }
    Timer {
        activatable: true,
        state: READY,
        max_time: json!(0),
        time: 0,
    }
}

/// The ability on the shortcut bar: only the active ship's are visible; %DURATION% filled in (`menu_status`).
pub fn menu_status(
    items: &ItemData,
    p: &mut Profile,
    item: &str,
    mut st: Map<String, Value>,
    now: f64,
) -> Map<String, Value> {
    let owned = ship_items(items, p).iter().any(|i| i == item);
    let act = owned && timer_fields(items, p, item, now).activatable;
    st.insert("visible".into(), json!(owned));
    st.insert("available".into(), json!(owned));
    st.insert("activatable".into(), json!(act));
    if owned {
        let rep = json!({"_": "MessageWildcardReplacementModule", "wildcard": "%DURATION%",
                         "replacement": fmt_g(duration(items, p, item)),
                         "replacementType": {"_": "ReplacementTypeModule", "typeValue": 0}});
        for k in ["toolTipSlotBar", "toolTipItemBar"] {
            for line in st
                .get_mut(k)
                .and_then(|t| t.get_mut("commandList"))
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                line["wildCardReplacements"] = json!([rep.clone()]);
            }
        }
    }
    if owned
        && abilities(items)[item]
            .get("effect")
            .and_then(|e| e.get("last_stand"))
            .is_some_and(truthy)
    {
        let built = state(p)
            .get(item)
            .and_then(|s| s.get("built"))
            .is_some_and(truthy);
        st.insert("selected".into(), json!(built));
    }
    st
}
