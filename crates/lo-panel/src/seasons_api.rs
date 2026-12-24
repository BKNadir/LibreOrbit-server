//! `panel.py`'s `/api/seasons`: the Season Pass seasons of the active save (`season.py`'s catalog and switch; the
//! panel switches the season with a `before` backup while the game is closed).

use lo_core::Layout;
use lo_core::settings::schema;
use lo_data::GameData;
use lo_game::season::Season;
use serde_json::{Map, Value, json};

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn default_of(key: &str) -> Value {
    schema().get(key).map_or(Value::Null, |s| s.default.clone())
}

fn season_state(layout: &Layout, slot: &str) -> Value {
    std::fs::read_to_string(layout.slot_dir(slot).join("profile.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|p| p.get("season").cloned())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn length(layout: &Layout) -> f64 {
    let days = crate::settings_api::game_values(layout)
        .get("season_duration")
        .cloned()
        .unwrap_or_else(|| default_of("season_duration"))
        .as_f64()
        .unwrap_or(90.0);
    days.max(1.0) * 86400.0
}

fn page(layout: &Layout, slot: &str, st: &Value, season: &Season, now: f64) -> Value {
    let mut r = season.catalog(st, now, length(layout));
    // The banner is served from the CDN copy once the game's download put it there.
    let have = |name: &str| -> Option<String> {
        let p = layout
            .root
            .join("cdn/do_img/global/events/seasonPass")
            .join(format!("{name}.jpg"));
        p.is_file().then(|| format!("/season_banner/{name}.jpg"))
    };
    if let Some(list) = r["seasons"].as_array_mut() {
        for x in list {
            let banner = x["banner"].as_str().map(str::to_string);
            let path = banner
                .as_deref()
                .and_then(have)
                .map(Value::from)
                .unwrap_or(Value::Null);
            if let Some(m) = x.as_object_mut() {
                m.insert("banner".into(), path);
            }
        }
    }
    let _ = slot;
    json!({"seasons": r["seasons"], "max_level": r["max_level"], "busy": false,
           "how": Value::Null, "banners_loading": false})
}

/// `/api/seasons`: the active save's seasons (the running one, paused ones, the rest).
pub fn seasons(layout: &Layout, switch: Option<&str>) -> Result<Value, String> {
    let Some(slot) = crate::saves_api::active(layout) else {
        return Err("No saves yet: create a new save on the Saves page.".into());
    };
    let data = GameData::new(layout.data.clone(), None);
    let season = Season::load(&data).map_err(|e| e.to_string())?;
    let t = now();
    let mut st = season_state(layout, &slot);
    let Some(target) = switch.filter(|s| !s.is_empty()) else {
        return Ok(page(layout, &slot, &st, &season, t));
    };
    let mut current = season.catalog(&st, t, length(layout));
    let row = current["seasons"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|x| x["id"].as_str() == Some(target))
        .cloned();
    let Some(row) = row else {
        return Err("Season not found.".into());
    };
    match row["state"].as_str() {
        Some("running") => return Err("This season is already running.".into()),
        Some("finished") => {
            return Err(format!(
                "{} is over for this save: its time ran out.",
                row["name"].as_str().unwrap_or(target)
            ));
        }
        _ => {}
    }
    crate::saves_api::guard(layout, &slot, "edit it")?;
    crate::saves_api::backup_before_switch(layout, &slot)?;
    let how = season.switch_state(&mut st, target, t)?;
    // `profile_tool.py season`: json.dump(indent=1, ensure_ascii=False), atomic replace.
    let path = layout.slot_dir(&slot).join("profile.json");
    let mut profile: Map<String, Value> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    profile.insert("season".into(), st);
    let tmp = path.with_extension("json.tmp");
    let _ = std::fs::write(
        &tmp,
        lo_core::pyjson::dumps_with(&Value::Object(profile), false, Some(1)),
    );
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    let _ = &mut current;
    let mut out = page(layout, &slot, &season_state(layout, &slot), &season, t);
    if let Some(m) = out.as_object_mut() {
        m.insert("how".into(), json!(how));
    }
    Ok(out)
}
