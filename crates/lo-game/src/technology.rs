//! Technology items (OpenOrbit's `technology.py`, data `items.json` `technology`): counts and timers in the profile and
//! their shortcut bar state. What they do in space is in `lo-net`'s `tech`.

use crate::items::ItemData;
use lo_save::Profile;
use lo_save::hangar::{num, py_str};
use serde_json::{Map, Value, json};

/// The client's `TimerState`.
pub const READY: i64 = 0;
pub const ACTIVE: i64 = 1;
pub const COOLING: i64 = 2;

/// A shortcut item's timer: activatable, state, max time and time left (ms) (`timer_fields`).
#[derive(Debug, Clone, PartialEq)]
pub struct Timer {
    pub activatable: bool,
    pub state: i64,
    pub max_time: Value,
    pub time: i64,
}

pub fn is_item(items: &ItemData, item: &str) -> bool {
    items.e["technology"]["items"].get(item).is_some()
}

/// The count owned (`count`).
pub fn count(p: &Profile, item: &str) -> f64 {
    p.d.get("technology")
        .and_then(|t| t.get(item))
        .and_then(num)
        .unwrap_or(0.0)
}

fn state(p: &mut Profile) -> &mut Map<String, Value> {
    p.d.as_object_mut()
        .expect("profile")
        .entry("technology_state")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("technology_state")
}

pub fn is_active(p: &mut Profile, item: &str, now: f64) -> bool {
    now < state(p)
        .get(item)
        .and_then(|s| s.get("end_time"))
        .and_then(num)
        .unwrap_or(0.0)
}

pub fn timer_fields(p: &mut Profile, item: &str, now: f64) -> Timer {
    let s = state(p).get(item).cloned().unwrap_or(json!({}));
    let g = |k: &str| s.get(k).and_then(num).unwrap_or(0.0);
    if now < g("end_time") {
        return Timer {
            activatable: false,
            state: ACTIVE,
            max_time: s.get("duration_ms").cloned().unwrap_or(json!(0)),
            time: ((g("end_time") - now) * 1000.0) as i64,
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

/// Echoes in the Depths of Space: no technology there (`echoes_map`).
pub fn echoes_map(items: &ItemData, map_id: i64) -> bool {
    items.echoes_maps.contains(&map_id)
}

/// The technology item on the shortcut bar: visible if owned, the count on the counter (`menu_status`); `None` for
/// another item.
pub fn menu_status(
    items: &ItemData,
    p: &mut Profile,
    item: &str,
    mut st: Map<String, Value>,
    now: f64,
) -> Option<Map<String, Value>> {
    let def = items.e["technology"]["items"].get(item)?;
    let n = count(p, item);
    if n <= 0.0 {
        st.insert("visible".into(), json!(false));
        st.insert("available".into(), json!(false));
        st.insert("activatable".into(), json!(false));
        st.insert("counterValue".into(), json!(0));
        return Some(st);
    }
    let map_id = p.d["position"].get("mapId").cloned().unwrap_or(json!(0));
    let usable = match def.get("map_only").filter(|m| lo_core::settings::truthy(m)) {
        Some(maps) => maps
            .as_array()
            .is_some_and(|ms| ms.iter().any(|m| py_str(m) == py_str(&map_id))),
        None => true,
    };
    let usable = usable && !echoes_map(items, map_id.as_f64().map_or(0, |f| f as i64));
    let count_v = p.d["technology"][item].clone();
    let lines = json!([
        {"_": "MessageKeyListWildcardModule", "baseKey": item, "baseKeyType": {"_": "ReplacementTypeModule", "typeValue": 3},
         "textStyle": 0, "wildCardReplacements": []},
        {"_": "MessageKeyListWildcardModule", "baseKey": "ttip_count", "baseKeyType": {"_": "ReplacementTypeModule", "typeValue": 5},
         "textStyle": 0, "wildCardReplacements": [
            {"_": "MessageWildcardReplacementModule", "wildcard": "%COUNT%", "replacement": py_str(&count_v),
             "replacementType": {"_": "ReplacementTypeModule", "typeValue": 0}}]}
    ]);
    for k in ["toolTipSlotBar", "toolTipItemBar"] {
        st.insert(
            k.into(),
            json!({"_": "MessageKeyListWildcardCommand", "commandList": lines.clone()}),
        );
    }
    let act = usable && timer_fields(p, item, now).activatable;
    st.insert("visible".into(), json!(true));
    st.insert("available".into(), json!(usable));
    st.insert("activatable".into(), json!(act));
    st.insert("counterValue".into(), count_v);
    st.insert("counterStyle".into(), json!(0));
    Some(st)
}

/// `add`: the count changes, never below 0.
pub fn add(p: &mut Profile, item: &str, n: i64) {
    let new = (count(p, item) as i64 + n).max(0);
    if !p.d["technology"].is_object() {
        p.d["technology"] = json!({});
    }
    p.d["technology"][item] = json!(new);
    p.mark_dirty();
}

/// The items with a timer: `(item, end, ready)`.
pub fn timers(p: &Profile) -> Vec<(String, f64, f64)> {
    let all = p.d.get("technology_state").and_then(Value::as_object);
    let at = |s: &Value, k: &str| s.get(k).and_then(num).unwrap_or(0.0);
    all.into_iter()
        .flatten()
        .map(|(i, s)| (i.clone(), at(s, "end_time"), at(s, "ready")))
        .collect()
}

pub fn start_timer(p: &mut Profile, item: &str, sec: f64, cooldown: f64, now: f64) {
    let row = json!({
        "end_time": now + sec, "ready": now + sec + cooldown, "duration_ms": (sec * 1000.0) as i64,
        "cooldown_ms": (cooldown * 1000.0) as i64,
    });
    state(p).insert(item.to_string(), row);
    p.mark_dirty();
}

/// The effect stops, its cooldown goes on as planned.
pub fn end_now(p: &mut Profile, item: &str, now: f64) {
    if let Some(s) = state(p).get_mut(item) {
        s["end_time"] = json!(now);
    }
    p.mark_dirty();
}

/// The ship is destroyed: the effect stops and the cooldown starts now -> the share of the time that had passed.
pub fn cut(p: &mut Profile, item: &str, now: f64) -> f64 {
    let Some(s) = state(p).get_mut(item) else {
        return 1.0;
    };
    let g = |k: &str| s.get(k).and_then(num);
    let sec = g("duration_ms").unwrap_or(0.0) / 1000.0;
    let left = g("end_time").unwrap_or(now) - now;
    let ready = g("ready").unwrap_or(now) - left.max(0.0);
    s["end_time"] = json!(now);
    s["ready"] = json!(ready);
    p.mark_dirty();
    if sec > 0.0 { 1.0 - left / sec } else { 1.0 }
}

/// `timer_msg`.
pub fn timer_msg(p: &mut Profile, item: &str, now: f64) -> (String, Value) {
    let t = timer_fields(p, item, now);
    (
        "MenuItemTimerCommand".to_string(),
        json!({"activatable": t.activatable, "timerState": {"_": "TimerStateModule", "timerStateValue": t.state},
               "menuItemId": item, "maxTime": t.max_time, "time": t.time}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_destroyed_ship_starts_the_cooldown_at_once() {
        let mut p = Profile::from_value("", json!({"technology": {"t": 2}}));
        add(&mut p, "t", -3);
        assert_eq!(count(&p, "t"), 0.0);
        start_timer(&mut p, "t", 10.0, 60.0, 100.0);
        assert!(is_active(&mut p, "t", 109.0));
        assert_eq!(cut(&mut p, "t", 104.0), 0.4);
        assert_eq!(timers(&p), vec![("t".to_string(), 104.0, 164.0)]);
        assert_eq!(timer_fields(&mut p, "t", 105.0).state, COOLING);
    }
}
