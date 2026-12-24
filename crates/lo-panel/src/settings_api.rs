//! `panel.py`'s game-settings endpoints: `/api/settings` (read and save), reset, presets, copy from another save and
//! the user templates (save/delete). The text codes and the file dialogs come next.
//!
//! The panel's language is `en` here (the schema's own English names); the other languages' texts are not translated yet.

use base64::Engine;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use lo_core::Layout;
use lo_core::settings::{self, schema};
use serde_json::{Map, Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The schema keys of the save's admin settings (`settings.py` group `manager`).
fn admin_keys() -> Vec<String> {
    schema()
        .settings
        .iter()
        .filter(|s| s.raw.get("group").and_then(Value::as_str) == Some("manager"))
        .map(|s| s.key.clone())
        .collect()
}

pub(crate) fn is_admin(key: &str) -> bool {
    admin_keys().iter().any(|k| k == key)
}

/// The active save's settings file (`SAV.settings`); the old shared file without a save.
fn settings_path(layout: &Layout) -> PathBuf {
    let Some(slot) = layout.active_slot() else {
        return layout.settings_file();
    };
    let p = layout.settings_path(Some(&slot));
    // The save's own file, created from the old shared one (or empty) when it is missing (`SAV.settings`).
    if !p.is_file() && layout.slot_dir(&slot).is_dir() {
        let shared = layout.settings_file();
        if shared.is_file() {
            let _ = std::fs::copy(&shared, &p);
        } else {
            let _ = std::fs::write(&p, "{}");
        }
    }
    p
}

/// Another save's settings file, without the copy-from-legacy behaviour.
fn save_settings_path(layout: &Layout, slot: &str) -> PathBuf {
    layout.settings_path(Some(slot))
}

/// The active save's game settings (`game_settings`).
pub(crate) fn game_values(layout: &Layout) -> Value {
    values(&settings_path(layout))
}

/// The file's values (`SET.read`), as the panel shows them.
pub(crate) fn values(path: &Path) -> Value {
    settings::read(path).to_json()
}

/// `SET.DEFAULTS`.
fn defaults() -> Map<String, Value> {
    schema()
        .settings
        .iter()
        .map(|s| (s.key.clone(), s.default.clone()))
        .collect()
}

/// `read_json(TEMPLATES, {})`.
fn templates(path: &Path) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn write_templates(path: &Path, v: &Value) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(
        path,
        serde_json::to_string(v).unwrap_or_else(|_| "{}".into()),
    )
}

fn templates_path(layout: &Layout) -> PathBuf {
    layout.save.join("settings_templates.json")
}

/// `SAV.slots()`: the folders with a profile, in order.
pub fn slots(layout: &Layout) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(layout.slots())
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter_map(|e| e.file_name().to_str().map(str::to_string))
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 40
                        && s.chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                        && layout.slot_dir(s).join("profile.json").is_file()
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// `SAV.meta(slot)`: the save's `slot.json`.
fn meta(layout: &Layout, slot: &str) -> Value {
    std::fs::read_to_string(layout.slot_dir(slot).join("slot.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn save_name(layout: &Layout, slot: &str) -> String {
    meta(layout, slot)
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(slot)
        .to_string()
}

/// `api_settings`: the schema, groups, values, defaults, presets and the save's own data.
pub fn api_settings(layout: &Layout) -> Value {
    let admin = admin_keys();
    let rows: Vec<Value> = schema()
        .settings
        .iter()
        .filter(|s| !admin.contains(&s.key))
        .map(|s| s.raw.clone())
        .collect();
    let groups: Vec<Value> = schema()
        .raw
        .get("groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|g| g.get(0).and_then(Value::as_str) != Some("manager"))
        .map(|g| json!({"key": g.get(0), "name": g.get(1)}))
        .collect();
    let slot = layout.active_slot();
    let saves: Vec<Value> = slots(layout)
        .into_iter()
        .filter(|s| Some(s) != slot.as_ref())
        .map(|s| json!({"id": s, "name": save_name(layout, &s)}))
        .collect();
    json!({
        "schema": rows,
        "groups": groups,
        "values": values(&settings_path(layout)),
        "default": Value::Object(defaults()),
        "ready": schema().raw.get("presets").cloned().unwrap_or_else(|| json!({})),
        "templates": templates(&templates_path(layout)),
        "server_running": false,
        "record": slot,
        "save_name": slot.as_deref().map(|s| save_name(layout, s)),
        "saves": saves,
    })
}

/// `/api/saves/admin`: the save's admin settings (character editor); with `values`, those keys are written first.
pub fn save_admin(
    layout: &Layout,
    slot: &str,
    new_values: Option<&Value>,
) -> Result<Value, String> {
    if slot.is_empty()
        || slot.len() > 40
        || !slot
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        || !layout.slot_dir(slot).join("profile.json").is_file()
    {
        return Err("Save not found.".into());
    }
    let path = layout.settings_path(Some(slot));
    if !path.is_file() && layout.slot_dir(slot).is_dir() {
        let shared = layout.settings_file();
        if shared.is_file() {
            let _ = std::fs::copy(&shared, &path);
        } else {
            let _ = std::fs::write(&path, "{}");
        }
    }
    if let Some(given) = new_values.and_then(Value::as_object) {
        let mut vals = values(&path);
        if let Some(map) = vals.as_object_mut() {
            for (k, v) in given {
                if is_admin(k) {
                    map.insert(k.clone(), v.clone());
                }
            }
        }
        let _ = settings::write(&path, &vals);
    }
    let vals = values(&path);
    let rows: Vec<Value> = schema()
        .settings
        .iter()
        .filter(|s| is_admin(&s.key))
        .map(|s| s.raw.clone())
        .collect();
    let defs = defaults();
    let mut out = Map::new();
    for st in schema().settings.iter().filter(|s| is_admin(&s.key)) {
        let v = vals
            .get(&st.key)
            .cloned()
            .unwrap_or_else(|| defs.get(&st.key).cloned().unwrap_or(Value::Null));
        out.insert(st.key.clone(), v);
    }
    Ok(json!({"schema": rows, "values": Value::Object(out), "in_use": false}))
}

/// `/api/settings`: the body's values are written over the file's (`SET.write` cleans them).
pub fn save(layout: &Layout, body: &Value) -> Value {
    let path = settings_path(layout);
    let mut vals = values(&path);
    let map = vals.as_object_mut();
    if let (Some(map), Some(given)) = (map, body.get("values").and_then(Value::as_object)) {
        for (k, v) in given {
            if schema().get(k).is_some() {
                map.insert(k.clone(), v.clone());
            }
        }
    }
    let _ = settings::write(&path, &vals);
    api_settings(layout)
}

/// `/api/settings/reset`: the default of each given key (or of every non-admin key).
pub fn reset(layout: &Layout, body: &Value) -> Value {
    let path = settings_path(layout);
    let mut vals = values(&path);
    let keys: Vec<String> = body
        .get("keys")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_else(|| {
            schema()
                .settings
                .iter()
                .filter(|s| !is_admin(&s.key))
                .map(|s| s.key.clone())
                .collect()
        });
    if let Some(map) = vals.as_object_mut() {
        for k in keys {
            map.remove(&k);
        }
    }
    let _ = settings::write(&path, &vals);
    api_settings(layout)
}

/// `/api/settings/presets`: a preset's values over the file's (event choices and admin settings stay).
pub fn preset(layout: &Layout, body: &Value) -> Result<Value, String> {
    let name = body.get("name").and_then(Value::as_str).unwrap_or("");
    let presets = schema().raw.get("presets").cloned().unwrap_or(Value::Null);
    let user = templates(&templates_path(layout));
    let values_of = presets
        .get(name)
        .or_else(|| user.get(name))
        .and_then(|p| p.get("values"))
        .cloned();
    let Some(preset) = values_of else {
        return Err("Preset not found.".into());
    };
    let path = settings_path(layout);
    let mut vals = values(&path);
    if let Some(map) = vals.as_object_mut() {
        // event choices and admin settings stay
        map.retain(|k, _| schema().get(k).is_none() || is_admin(k));
        if let Some(p) = preset.as_object() {
            for (k, v) in p {
                if !is_admin(k) {
                    map.insert(k.clone(), v.clone());
                }
            }
        }
    }
    let _ = settings::write(&path, &vals);
    Ok(api_settings(layout))
}

/// `/api/settings/copy`: another save's settings (event choices included) to the active one; its admin settings stay.
pub fn copy(layout: &Layout, body: &Value) -> Result<Value, String> {
    let Some(slot) = layout.active_slot() else {
        return Err("No save.".into());
    };
    let source = body.get("source").and_then(Value::as_str).unwrap_or("");
    if !slots(layout).iter().any(|s| s == source) {
        return Err("Save not found.".into());
    }
    let target = save_settings_path(layout, &slot);
    let vals = values(&target);
    let keep: Map<String, Value> = vals
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, _)| is_admin(k))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    let src = std::fs::read_to_string(save_settings_path(layout, source))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({}));
    let mut copy = settings::Values::clean(&src).to_json();
    if let Some(map) = copy.as_object_mut() {
        for (k, v) in &keep {
            map.insert(k.clone(), v.clone());
        }
    }
    let _ = settings::write(&target, &copy);
    Ok(api_settings(layout))
}

/// `/api/settings/save_template`: the current values that differ from the default, under a name.
pub fn save_template(layout: &Layout, body: &Value) -> Result<Value, String> {
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .take(40)
        .collect::<String>();
    if name.is_empty() {
        return Err("Give the template a name.".into());
    }
    let defs = defaults();
    let vals = values(&settings_path(layout));
    let mut own = Map::new();
    if let Some(map) = vals.as_object() {
        for (k, v) in map {
            if schema().get(k).is_some() && !is_admin(k) && defs.get(k) != Some(v) {
                own.insert(k.clone(), v.clone());
            }
        }
    }
    let path = templates_path(layout);
    let mut user = templates(&path);
    if let Some(map) = user.as_object_mut() {
        map.insert(
            name.clone(),
            json!({"name": name,
                   "description": body.get("description").and_then(Value::as_str).unwrap_or("Your own settings"),
                   "values": own}),
        );
    }
    let _ = write_templates(&path, &user);
    Ok(api_settings(layout))
}

/// `/api/settings/delete_template`.
pub fn delete_template(layout: &Layout, body: &Value) -> Value {
    let path = templates_path(layout);
    let mut user = templates(&path);
    if let (Some(map), Some(name)) = (
        user.as_object_mut(),
        body.get("name").and_then(Value::as_str),
    ) {
        map.remove(name);
    }
    let _ = write_templates(&path, &user);
    api_settings(layout)
}

/// `template_source`: a user template by name, or the current settings (`current`).
fn template_source(layout: &Layout, body: &Value) -> Result<(String, Map<String, Value>), String> {
    let defs = defaults();
    if body.get("current").is_some_and(settings::truthy) {
        let vals = values(&settings_path(layout));
        let mut out = Map::new();
        if let Some(map) = vals.as_object() {
            for (k, v) in map {
                if schema().get(k).is_some() && defs.get(k) != Some(v) {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
        return Ok(("Shared settings".into(), out));
    }
    let name = body.get("name").and_then(Value::as_str).unwrap_or("");
    let user = templates(&templates_path(layout));
    let Some(p) = user.get(name).filter(|p| p.is_object()) else {
        return Err("Template not found.".into());
    };
    let mut out = Map::new();
    if let Some(map) = p.get("values").and_then(Value::as_object) {
        for (k, v) in map {
            if schema().get(k).is_some() {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Ok((
        p.get("name")
            .and_then(Value::as_str)
            .unwrap_or(name)
            .to_string(),
        out,
    ))
}

/// `template_code`: `OOT1.` + base64url(zlib(compact JSON {n, v})), without padding.
fn template_code(name: &str, values: &Map<String, Value>) -> String {
    let raw = serde_json::to_string(&json!({"n": name, "v": values})).unwrap_or_default();
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    let _ = enc.write_all(raw.as_bytes());
    let z = enc.finish().unwrap_or_default();
    format!(
        "OOT1.{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(z)
    )
}

fn template_name(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(40)
        .collect()
}

/// `read_template_code`: `{name, values, dropped, clamped, refused}` or the reason.
fn read_template_code(code: &str) -> Result<Value, String> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if code.is_empty() {
        return Err("Paste a settings code first.".into());
    }
    if code.len() > 8000 {
        return Err("This code is too long to be a settings template.".into());
    }
    let Some(rest) = code.strip_prefix("OOT") else {
        return Err("This is not an OpenOrbit settings code (it starts with OOT1.).".into());
    };
    let Some((version, payload)) = rest.split_once('.') else {
        return Err("This is not an OpenOrbit settings code (it starts with OOT1.).".into());
    };
    if version != "1" {
        return Err(format!(
            "This code was made by a newer panel (format {version}): update the panel to import it."
        ));
    }
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .map_err(|_| "The code is incomplete or damaged: copy it again in full.".to_string())?;
    let mut z = flate2::read::ZlibDecoder::new(decoded.as_slice());
    let mut raw = Vec::new();
    let _ = z.by_ref().take(32769).read_to_end(&mut raw);
    if raw.len() > 32768 {
        return Err("This code is too long to be a settings template.".into());
    }
    let Some(d) = serde_json::from_slice::<Value>(&raw)
        .ok()
        .filter(Value::is_object)
    else {
        return Err("The code is incomplete or damaged: copy it again in full.".into());
    };
    let Some(v) = d.get("v").filter(|v| v.is_object()) else {
        return Err("The code is incomplete or damaged: copy it again in full.".into());
    };
    let mut vals = Map::new();
    let mut dropped = Vec::new();
    let mut clamped = Vec::new();
    let mut refused = Vec::new();
    for (k, value) in v.as_object().into_iter().flatten() {
        let Some(setting) = schema().get(k) else {
            dropped.push(k.chars().take(60).collect::<String>());
            continue;
        };
        let ok = match setting.kind {
            settings::Kind::Bool => matches!(value, Value::Bool(_)),
            settings::Kind::Level => value.as_f64().is_some_and(|x| x.fract() == 0.0),
            settings::Kind::List => value
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string)),
            _ => value.as_f64().is_some_and(f64::is_finite),
        };
        if !ok {
            refused.push(k.clone());
            continue;
        }
        let mut one = Map::new();
        one.insert(k.clone(), value.clone());
        let cleaned = settings::Values::clean(&Value::Object(one)).to_json();
        let used = cleaned.get(k).cloned().unwrap_or(Value::Null);
        if &used != value && !value.is_boolean() {
            clamped.push(json!([k, value, used]));
        }
        vals.insert(k.clone(), used);
    }
    dropped.sort();
    let name = template_name(d.get("n").and_then(Value::as_str).unwrap_or(""));
    Ok(json!({
        "name": if name.is_empty() { "Imported settings".to_string() } else { name },
        "values": vals,
        "dropped": dropped,
        "clamped": clamped,
        "refused": refused,
    }))
}

/// `/api/settings/export_code`: a template (or the current settings) as a code.
pub fn export_code(layout: &Layout, body: &Value) -> Result<Value, String> {
    let (name, values) = template_source(layout, body)?;
    let code = template_code(&name, &values);
    Ok(json!({"name": name, "code": code, "count": values.len()}))
}

/// `/api/settings/import_check`: what a pasted code would import.
pub fn import_check(layout: &Layout, body: &Value) -> Result<Value, String> {
    let code = body.get("code").and_then(Value::as_str).unwrap_or("");
    let mut r = read_template_code(code)?;
    let name = r
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let user = templates(&templates_path(layout));
    let count = r
        .get("values")
        .and_then(Value::as_object)
        .map_or(0, Map::len);
    if let Some(map) = r.as_object_mut() {
        map.insert(
            "code".into(),
            json!(
                code.chars()
                    .filter(|c| !c.is_whitespace())
                    .collect::<String>()
            ),
        );
        map.insert("count".into(), json!(count));
        map.insert("exists".into(), json!(user.get(&name).is_some()));
    }
    Ok(r)
}

/// `/api/settings/import_template`: a checked code saved as a user template.
pub fn import_template(layout: &Layout, body: &Value) -> Result<Value, String> {
    let code = body.get("code").and_then(Value::as_str).unwrap_or("");
    let r = read_template_code(code)?;
    let given = body.get("name").and_then(Value::as_str).unwrap_or("");
    let mut name = template_name(given);
    if name.is_empty() {
        name = r
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
    }
    let path = templates_path(layout);
    let mut user = templates(&path);
    let exists = user.get(&name).is_some();
    if exists && !body.get("overwrite").is_some_and(settings::truthy) {
        return Err(format!("A template named \"{name}\" already exists."));
    }
    let values = r.get("values").cloned().unwrap_or_else(|| json!({}));
    if let Some(map) = user.as_object_mut() {
        map.insert(
            name.clone(),
            json!({"name": name, "description": "Imported settings", "values": values}),
        );
    }
    let _ = write_templates(&path, &user);
    let mut out = api_settings(layout);
    if let Some(map) = out.as_object_mut() {
        map.insert("imported".into(), json!(name));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_admin_keys_are_the_manager_group() {
        let keys = admin_keys();
        assert!(keys.iter().all(|k| schema().get(k).is_some()));
    }

    #[test]
    fn a_template_code_round_trips() {
        let mut values = Map::new();
        values.insert("npc_damage".into(), json!(0.5));
        values.insert("credits".into(), json!(2.0));
        let code = template_code("Mine", &values);
        assert!(code.starts_with("OOT1."));
        let r = read_template_code(&code).expect("code");
        assert_eq!(r["name"], "Mine");
        assert_eq!(r["values"], Value::Object(values));
    }
}
