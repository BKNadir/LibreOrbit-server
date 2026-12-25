//! `panel.py`'s `/api/worlds` and `/api/world`: the World Editor's store (`worlds.py`) — the standard world (with the
//! draft's patches) and the custom worlds in `save/worlds/`. The editor's writes and sections come next.

use base64::Engine;
use lo_core::Layout;
use serde_json::{Map, Value, json};

pub const STANDARD: &str = "standard";
const COVERS: [&str; 8] = [
    "standard", "nebula", "crimson", "ice", "mining", "crystal", "toxic", "void",
];
const SECTIONS: [(&str, &[(&str, &str)]); 10] = [
    (
        "maps",
        &[
            ("npc.json", "/maps/"),
            ("map_layout.json", "/maps/"),
            ("items.json", "/ores/"),
        ],
    ),
    ("alien_spawns", &[("npc.json", "/types/")]),
    (
        "quests",
        &[
            ("quests.json", "/quests/"),
            ("quest_extras.json", "/quests/"),
        ],
    ),
    ("shop", &[("shop", "/products/")]),
    ("auction", &[("social.json", "/auction/")]),
    (
        "boxes",
        &[("npc.json", "/bonus_box"), ("boxes.json", "/boxes/")],
    ),
    ("gates", &[("gates.json", "/gates/")]),
    ("events", &[("events.json", "/events/")]),
    (
        "economy",
        &[("levels.json", "/levels"), ("ranks.json", "/")],
    ),
    (
        "assembly",
        &[("recipes.json", "/recipes/"), ("upgrades", "/")],
    ),
];

fn folder(layout: &Layout) -> std::path::PathBuf {
    layout.save.join("worlds")
}

fn valid(did: &str) -> bool {
    !did.is_empty()
        && did.len() <= 40
        && did
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn read_file(p: &std::path::Path) -> Option<Map<String, Value>> {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
}

pub(crate) fn patches_of(layout: &Layout, did: &str) -> Map<String, Value> {
    if did == STANDARD {
        return read_file(&folder(layout).join("_draft.json"))
            .and_then(|d| d.get("patches").and_then(Value::as_object).cloned())
            .unwrap_or_default();
    }
    read_file(&folder(layout).join(format!("{did}.json")))
        .and_then(|d| d.get("patches").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

fn counts(patches: &Map<String, Value>) -> Map<String, Value> {
    let mut out: Map<String, Value> = SECTIONS
        .iter()
        .map(|(k, _)| ((*k).to_string(), json!(0)))
        .collect();
    for (file, rows) in patches {
        let Some(rows) = rows.as_object() else {
            continue;
        };
        for route in rows.keys() {
            for (section, prefixes) in SECTIONS {
                if prefixes
                    .iter()
                    .any(|(f, p)| f == file && route.starts_with(p))
                {
                    let n = out[section].as_i64().unwrap_or(0) + 1;
                    out.insert(section.to_string(), json!(n));
                    break;
                }
            }
        }
    }
    out
}

/// `world_users`: world id -> the saves that use it (the standard world when unset or missing).
fn world_users(layout: &Layout) -> std::collections::HashMap<String, Vec<Value>> {
    let mut out: std::collections::HashMap<String, Vec<Value>> = std::collections::HashMap::new();
    for e in crate::saves_api::list(layout) {
        let w = e.get("world").and_then(Value::as_str).unwrap_or(STANDARD);
        let world =
            if w == STANDARD || (valid(w) && folder(layout).join(format!("{w}.json")).is_file()) {
                w.to_string()
            } else {
                STANDARD.to_string()
            };
        out.entry(world).or_default().push(json!({
            "id": e["id"], "name": e["name"], "pilot": e["pilot"],
        }));
    }
    out
}

/// `summary`.
fn summary(layout: &Layout, did: &str) -> Result<Value, String> {
    let p = patches_of(layout, did);
    let users = world_users(layout);
    let mine = users.get(did).cloned().unwrap_or_default();
    if did == STANDARD {
        let n = counts(&p);
        let total: i64 = n.values().filter_map(Value::as_i64).sum();
        return Ok(json!({
            "id": STANDARD,
            "name": "Standard world",
            "description": "The game's own content. It can't be edited: save your changes as a new world.",
            "cover": "standard",
            "standard": true,
            "created": Value::Null,
            "update": Value::Null,
            "changes": total,
            "sections": n,
            "users": mine,
        }));
    }
    let d = read_file(&folder(layout).join(format!("{did}.json")))
        .ok_or_else(|| "World not found.".to_string())?;
    let n = counts(&p);
    let total: i64 = n.values().filter_map(Value::as_i64).sum();
    let cover = d
        .get("cover")
        .and_then(Value::as_str)
        .filter(|c| COVERS.contains(c))
        .unwrap_or("nebula");
    Ok(json!({
        "id": did,
        "name": d.get("name").and_then(Value::as_str).unwrap_or(did),
        "description": d.get("description").and_then(Value::as_str).unwrap_or(""),
        "cover": cover,
        "standard": false,
        "created": d.get("created").cloned().unwrap_or(Value::Null),
        "update": d.get("update").cloned().unwrap_or(Value::Null),
        "changes": total,
        "sections": n,
        "users": mine,
    }))
}

/// `entries`: the standard world first, then the custom ones by update time.
fn entries(layout: &Layout) -> Vec<Value> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(folder(layout)) {
        let mut custom: Vec<(String, Value)> = Vec::new();
        for e in rd.filter_map(Result::ok) {
            let Some(name) = e.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let Some(did) = name.strip_suffix(".json") else {
                continue;
            };
            if did.starts_with('_') || !valid(did) {
                continue;
            }
            if let Ok(v) = summary(layout, did) {
                let update = v
                    .get("update")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                custom.push((update, v));
            }
        }
        custom.sort_by(|a, b| b.0.cmp(&a.0));
        out.extend(custom.into_iter().map(|(_, v)| v));
    }
    if let Ok(std) = summary(layout, STANDARD) {
        out.insert(0, std);
    }
    out
}

/// `/api/worlds`.
pub fn worlds(layout: &Layout) -> Value {
    let saves: Vec<Value> = crate::saves_api::list(layout)
        .into_iter()
        .map(|s| {
            let w = s.get("world").and_then(Value::as_str).unwrap_or(STANDARD);
            let world = if w == STANDARD || valid(w) {
                w
            } else {
                STANDARD
            };
            json!({"id": s["id"], "name": s["name"], "pilot": s["pilot"], "company": s["company"],
                   "level": s["level"], "world": world, "active": s["active"]})
        })
        .collect();
    json!({"entries": entries(layout), "covers": COVERS, "server_running": false,
           "server_world": Value::Null, "saves": saves})
}

fn clean_name(name: &str) -> Result<String, String> {
    let n: String = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(40)
        .collect();
    if n.is_empty() {
        return Err("Give the world a name.".into());
    }
    Ok(n)
}

/// `_new_id`: a folder id from the name, avoiding `standard`.
fn new_world_id(layout: &Layout, name: &str) -> String {
    let tr: Vec<char> = "çğıöşüâîûÇĞİÖŞÜ".chars().collect();
    let to: Vec<char> = "cgiosuaiuCGIOSU".chars().collect();
    let mut k: String = name
        .chars()
        .map(|c| tr.iter().position(|x| *x == c).map(|i| to[i]).unwrap_or(c))
        .collect::<String>()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    while k.contains("__") {
        k = k.replace("__", "_");
    }
    let k = k.trim_matches('_').chars().take(30).collect::<String>();
    let k = if k.is_empty() || k == STANDARD {
        "world".to_string()
    } else {
        k
    };
    let mut did = k.clone();
    let mut n = 2;
    while folder(layout).join(format!("{did}.json")).exists() {
        let head: String = k.chars().take(27).collect();
        did = format!("{head}_{n}");
        n += 1;
    }
    did
}

fn now_text() -> String {
    crate::saves_api::now_text_public()
}

fn read_world(layout: &Layout, did: &str) -> Result<Map<String, Value>, String> {
    if did == STANDARD {
        let mut d = read_file(&folder(layout).join("_draft.json")).unwrap_or_default();
        d.entry("name".to_string())
            .or_insert_with(|| json!("Standard world"));
        d.entry("description".to_string()).or_insert_with(|| {
            json!("The game's own content. It can't be edited: save your changes as a new world.")
        });
        d.entry("cover".to_string())
            .or_insert_with(|| json!("standard"));
        d.insert("id".into(), json!(STANDARD));
        return Ok(d);
    }
    read_file(&folder(layout).join(format!("{did}.json")))
        .ok_or_else(|| "World not found.".to_string())
}

fn write_world(layout: &Layout, did: &str, d: &Map<String, Value>) {
    let path = if did == STANDARD {
        folder(layout).join("_draft.json")
    } else {
        folder(layout).join(format!("{did}.json"))
    };
    let mut out = d.clone();
    out.remove("id");
    out.remove("standard");
    if did != STANDARD {
        out.insert("update".into(), json!(now_text()));
    }
    out.insert("version".into(), json!(1));
    let _ = std::fs::create_dir_all(folder(layout));
    let _ = std::fs::write(
        &path,
        serde_json::to_string(&Value::Object(out)).unwrap_or_default(),
    );
}

/// `_prune_spawns`: spawn rows of alien types the world no longer has.
fn prune_spawns(layout: &Layout, patches: &mut Map<String, Value>) {
    let raw = std::fs::read_to_string(layout.data.join("npc.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("types").and_then(Value::as_object).cloned())
        .unwrap_or_default();
    let mut types: std::collections::HashSet<String> = raw.keys().cloned().collect();
    let Some(npc) = patches.get_mut("npc.json").and_then(Value::as_object_mut) else {
        return;
    };
    for (y, v) in npc.iter() {
        let parts: Vec<&str> = y.trim_start_matches('/').split('/').collect();
        if parts.len() == 2 && parts[0] == "types" {
            let delete = v.as_object().is_some_and(|o| o.contains_key("$delete"));
            if delete {
                types.remove(parts[1]);
            } else {
                types.insert(parts[1].to_string());
            }
        }
    }
    for (y, v) in npc.iter_mut() {
        let parts: Vec<&str> = y.trim_start_matches('/').split('/').collect();
        if parts.len() == 3
            && parts[0] == "maps"
            && parts[2] == "npc"
            && let Some(list) = v.as_array_mut()
        {
            list.retain(|g| {
                g.get("tip")
                    .and_then(Value::as_str)
                    .is_some_and(|t| types.contains(t))
            });
        }
    }
}

pub(crate) fn save_patches(layout: &Layout, did: &str, patches: Map<String, Value>) {
    let mut d = read_world(layout, did).unwrap_or_default();
    let mut p = patches;
    prune_spawns(layout, &mut p);
    if p.is_empty() {
        d.remove("patches");
    } else {
        d.insert("patches".into(), Value::Object(p));
    }
    write_world(layout, did, &d);
}

fn set_meta_world(layout: &Layout, sid: &str, did: Option<&str>) {
    let meta = layout.slot_dir(sid).join("slot.json");
    let mut m = read_file(&meta).unwrap_or_default();
    m.insert("world".into(), did.map_or(Value::Null, |d| json!(d)));
    let _ = std::fs::write(
        &meta,
        serde_json::to_string(&Value::Object(m)).unwrap_or_default(),
    );
}

/// `/api/world/create`.
pub fn create_world(layout: &Layout, body: &Value) -> Result<Value, String> {
    let name = clean_name(body.get("name").and_then(Value::as_str).unwrap_or(""))?;
    let mut world_patches = Map::new();
    let from_draft = body
        .get("from_draft")
        .is_some_and(lo_core::settings::truthy);
    if from_draft {
        world_patches = patches_of(layout, STANDARD);
    } else if let Some(src) = body.get("source").and_then(Value::as_str)
        && src != STANDARD
        && valid(src)
        && folder(layout).join(format!("{src}.json")).is_file()
    {
        world_patches = patches_of(layout, src);
    }
    let did = new_world_id(layout, &name);
    let cover = body
        .get("cover")
        .and_then(Value::as_str)
        .filter(|c| COVERS[1..].contains(c))
        .unwrap_or("nebula");
    let d = json!({
        "name": name,
        "description": body.get("description").and_then(Value::as_str).unwrap_or("")
            .chars().take(240).collect::<String>(),
        "cover": cover,
        "created": now_text(),
        "patches": world_patches,
    });
    write_world(layout, &did, d.as_object().expect("world"));
    if from_draft {
        let _ = std::fs::remove_file(folder(layout).join("_draft.json"));
    }
    if let Some(rec) = body.get("record").and_then(Value::as_str)
        && crate::saves_api::slots(layout).iter().any(|s| s == rec)
    {
        set_meta_world(layout, rec, Some(&did));
    }
    let mut out = worlds(layout);
    if let Some(m) = out.as_object_mut() {
        m.insert("new".into(), json!(did));
    }
    Ok(out)
}

/// `/api/world/update`.
pub fn update_world(layout: &Layout, body: &Value) -> Result<Value, String> {
    let did = body.get("id").and_then(Value::as_str).unwrap_or("");
    if did == STANDARD {
        return Err("The standard world can't be changed.".into());
    }
    let mut d = read_world(layout, did)?;
    if let Some(name) = body.get("name").and_then(Value::as_str) {
        d.insert("name".into(), json!(clean_name(name)?));
    }
    if let Some(desc) = body.get("description").and_then(Value::as_str) {
        d.insert(
            "description".into(),
            json!(desc.chars().take(240).collect::<String>()),
        );
    }
    if let Some(cover) = body.get("cover").and_then(Value::as_str)
        && COVERS[1..].contains(&cover)
    {
        d.insert("cover".into(), json!(cover));
    }
    write_world(layout, did, &d);
    Ok(worlds(layout))
}

/// `/api/world/delete`: to `save/worlds/_trash/`, and the saves using it go back to standard.
pub fn delete_world(layout: &Layout, body: &Value) -> Result<Value, String> {
    let did = body.get("id").and_then(Value::as_str).unwrap_or("");
    if did == STANDARD {
        return Err("The standard world can't be deleted.".into());
    }
    if !valid(did) || !folder(layout).join(format!("{did}.json")).is_file() {
        return Err("World not found.".into());
    }
    let trash = folder(layout).join("_trash");
    let _ = std::fs::create_dir_all(&trash);
    let stamp = lo_core::pytime::localtime(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
    )
    .map(|t| t.at.format("%Y%m%d%H%M%S").to_string())
    .unwrap_or_default();
    let _ = std::fs::rename(
        folder(layout).join(format!("{did}.json")),
        trash.join(format!("{did}_{stamp}.json")),
    );
    for s in crate::saves_api::slots(layout) {
        if crate::saves_api::world_of(layout, &s) == did {
            set_meta_world(layout, &s, None);
        }
    }
    Ok(worlds(layout))
}

/// `/api/world/copy`.
pub fn copy_world(layout: &Layout, body: &Value) -> Result<Value, String> {
    let did = body.get("id").and_then(Value::as_str).unwrap_or("");
    let given = body
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let status = worlds(layout);
    if did == STANDARD {
        let name = if given.is_empty() { "New world" } else { given };
        let created = create_world(
            layout,
            &json!({"name": name, "description": "", "cover": "nebula"}),
        )?;
        let mut out = status;
        if let Some(m) = out.as_object_mut() {
            m.insert("new".into(), created["new"].clone());
        }
        return Ok(out);
    }
    let d = read_world(layout, did)?;
    let name = if given.is_empty() {
        format!(
            "{} (copy)",
            d.get("name").and_then(Value::as_str).unwrap_or(did)
        )
        .chars()
        .take(40)
        .collect::<String>()
    } else {
        given.to_string()
    };
    let created = create_world(
        layout,
        &json!({"name": name,
                "description": d.get("description").cloned().unwrap_or_else(|| json!("")),
                "cover": d.get("cover").cloned().unwrap_or_else(|| json!("nebula")),
                "source": did}),
    )?;
    let mut out = status;
    if let Some(m) = out.as_object_mut() {
        m.insert("new".into(), created["new"].clone());
    }
    Ok(out)
}

/// `/api/world/discard_draft`.
pub fn discard_draft(layout: &Layout) -> Value {
    let _ = std::fs::remove_file(folder(layout).join("_draft.json"));
    worlds(layout)
}

/// `data_signature`: the first 12 hex digits of each standard file's SHA-1 (the real files only, not "shop").
fn data_signature(layout: &Layout, patches: &Map<String, Value>) -> Value {
    use sha1::{Digest, Sha1};
    let mut out = Map::new();
    for f in patches.keys() {
        let p = layout.data.join(f);
        if !p.is_file() {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&p) {
            let mut h = Sha1::new();
            h.update(&bytes);
            let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
            out.insert(f.clone(), json!(&hex[..12]));
        }
    }
    Value::Object(out)
}

/// `export`: the world to share (name, description, cover, the data it was prepared with, section counts, patches).
fn world_export(layout: &Layout, did: &str) -> Result<Value, String> {
    let d = read_world(layout, did)?;
    let p = patches_of(layout, did);
    Ok(json!({
        "openorbit_world": 1,
        "name": d.get("name").cloned().unwrap_or(Value::Null),
        "description": d.get("description").cloned().unwrap_or_else(|| json!("")),
        "cover": d.get("cover").cloned().unwrap_or_else(|| json!("nebula")),
        "date": now_text(),
        "data": data_signature(layout, &p),
        "sections": counts(&p),
        "patches": Value::Object(p),
    }))
}

/// `/api/world/code`: the share code (`OODUNYA1:` + base64url(zlib(export))).
pub fn code(layout: &Layout, body: &Value) -> Result<Value, String> {
    let did = body
        .get("world")
        .and_then(Value::as_str)
        .filter(|w| !w.is_empty())
        .unwrap_or(STANDARD);
    if did != STANDARD && !(valid(did) && folder(layout).join(format!("{did}.json")).is_file()) {
        return Err("World not found.".into());
    }
    let export = world_export(layout, did)?;
    let raw = serde_json::to_string(&export).unwrap_or_default();
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write;
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
    let _ = enc.write_all(raw.as_bytes());
    let z = enc.finish().unwrap_or_default();
    let code = format!(
        "OODUNYA1:{}",
        base64::engine::general_purpose::URL_SAFE.encode(z)
    );
    Ok(json!({"code": code}))
}

/// `/api/world/undo`: revert one change or a whole section.
pub fn undo(layout: &Layout, body: &Value) -> Result<Value, String> {
    let did = body
        .get("world")
        .and_then(Value::as_str)
        .filter(|w| !w.is_empty())
        .unwrap_or(STANDARD);
    if did != STANDARD && !(valid(did) && folder(layout).join(format!("{did}.json")).is_file()) {
        return Err("World not found.".into());
    }
    let file = body.get("file").and_then(Value::as_str);
    let route = body.get("route").and_then(Value::as_str);
    let section = body.get("section").and_then(Value::as_str);
    let mut world_patches = patches_of(layout, did);
    let section_of = |f: &str, y: &str| -> Option<&'static str> {
        SECTIONS
            .iter()
            .find(|(_, ps)| ps.iter().any(|(d, p)| *d == f && y.starts_with(p)))
            .map(|(s, _)| *s)
    };
    let files: Vec<String> = world_patches.keys().cloned().collect();
    for f in files {
        if let Some(rows) = world_patches.get_mut(&f).and_then(Value::as_object_mut) {
            let routes: Vec<String> = rows.keys().cloned().collect();
            for y in routes {
                let hit = section.is_some_and(|s| section_of(&f, &y) == Some(s))
                    || (Some(f.as_str()) == file && Some(y.as_str()) == route);
                if hit {
                    rows.remove(&y);
                }
            }
        }
        if world_patches
            .get(&f)
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty)
        {
            world_patches.remove(&f);
        }
    }
    save_patches(layout, did, world_patches);
    world(layout, &format!("world={did}"))
}

/// `/api/saves/world`: the save's default world (PLAY opens with it; the standard world clears it).
pub fn set_save_world(layout: &Layout, body: &Value) -> Result<Value, String> {
    let sid = body.get("id").and_then(Value::as_str).unwrap_or("");
    let did = body
        .get("world")
        .and_then(Value::as_str)
        .unwrap_or(STANDARD);
    if !crate::saves_api::slots(layout).iter().any(|s| s == sid) {
        return Err("Save not found.".into());
    }
    if did != STANDARD && !(valid(did) && folder(layout).join(format!("{did}.json")).is_file()) {
        return Err("World not found.".into());
    }
    let meta = layout.slot_dir(sid).join("slot.json");
    let mut m = read_file(&meta).unwrap_or_default();
    // `set_meta(world=None)` keeps the key with null for the standard world.
    m.insert(
        "world".into(),
        if did == STANDARD {
            Value::Null
        } else {
            json!(did)
        },
    );
    let _ = std::fs::write(
        &meta,
        serde_json::to_string(&Value::Object(m)).unwrap_or_default(),
    );
    Ok(worlds(layout))
}

fn escape(part: &str) -> String {
    part.replace('~', "~0").replace('/', "~1")
}

fn build_path(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|p| format!("/{}", escape(p)))
        .collect::<String>()
}

fn company(name: &str) -> &'static str {
    let c: Vec<char> = name.chars().collect();
    if c.len() == 3 && "123".contains(c[0]) && c[1] == '-' && c[2].is_ascii_digit() {
        match c[0] {
            '1' => "mmo",
            '2' => "eic",
            _ => "vru",
        }
    } else if name.starts_with("BL") {
        "bl"
    } else if name.starts_with("5-") {
        "pirate"
    } else if name.starts_with("4-") {
        "combat"
    } else {
        "other"
    }
}

/// The world's file (the standard world's draft, or the custom world), for `GameData`.
fn world_file(layout: &Layout, did: &str) -> Option<std::path::PathBuf> {
    let p = if did == STANDARD {
        folder(layout).join("_draft.json")
    } else {
        folder(layout).join(format!("{did}.json"))
    };
    p.is_file().then_some(p)
}

/// `/api/world/section?section=maps`: the maps of a world (`worlds.maps`).
pub fn section(layout: &Layout, query: &str) -> Result<Value, String> {
    let q = |k: &str| {
        query
            .split('&')
            .find_map(|p| p.strip_prefix(&format!("{k}=")))
            .map(str::to_string)
    };
    let did = q("world")
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| STANDARD.to_string());
    if did != STANDARD && !(valid(&did) && folder(layout).join(format!("{did}.json")).is_file()) {
        return Err("World not found.".into());
    }
    let section = q("section").unwrap_or_default();
    let file = world_file(layout, &did);
    let data = lo_data::GameData::new(layout.data.clone(), file.clone());
    if section == "shop" {
        let products = data
            .load("shop")
            .map_err(|e| e.to_string())?
            .get("products")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut cats = lo_game::shop_catalog::catalog(layout);
        if let Some(m) = cats.as_object_mut() {
            for (_, rows) in m.iter_mut() {
                for it in rows.as_array_mut().into_iter().flatten() {
                    let loot = it.get("lootId").and_then(Value::as_str).unwrap_or("");
                    let world = products.get(loot).cloned().unwrap_or(Value::Null);
                    if let Some(o) = it.as_object_mut() {
                        o.insert("world".into(), world);
                    }
                }
            }
        }
        return Ok(json!({"categories": cats, "visual": false}));
    }
    if section == "gates" {
        let g = data.load("gates.json").map_err(|e| e.to_string())?;
        let base = data.raw("gates.json").map_err(|e| e.to_string())?;
        let rewards = ["ep", "honor", "uridium", "xenomit", "log_disk", "voucher"];
        let mut out = Vec::new();
        for (key, gate) in g["gates"].as_object().into_iter().flatten() {
            let o = &gate["reward"];
            let kept = || {
                let mut m = Map::new();
                for k in rewards {
                    if let Some(v) = o.get(k) {
                        m.insert(k.to_string(), v.clone());
                    }
                }
                Value::Object(m)
            };
            let chances: Vec<Value> = o["chance"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| {
                    let item = x.get("item").and_then(Value::as_str).unwrap_or("");
                    json!({"item": item, "count": x.get("count"),
                           "probability": x.get("probability").cloned().unwrap_or(json!(0)),
                           "package": item == "ore_pack"})
                })
                .collect();
            let std = base["gates"].get(key).map(|b| {
                let br = &b["reward"];
                let mut m = Map::new();
                for k in rewards {
                    if let Some(v) = br.get(k) {
                        m.insert(k.to_string(), v.clone());
                    }
                }
                json!({"part": b.get("part"), "hp": b.get("hp"), "reward": Value::Object(m)})
            });
            let waves: Vec<Value> = gate["waves"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(n, w)| {
                    let spawns: Vec<Value> = w["alien_spawns"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .map(|(i, a)| {
                            let tip = a.get("type").and_then(Value::as_str).unwrap_or("");
                            let model = tip.to_string();
                            let icon = if model.chars().all(|c| c.is_ascii_digit()) {
                                json!(format!("npc_{model}_icon"))
                            } else {
                                Value::Null
                            };
                            let permanent =
                                a.get("permanent").is_some_and(lo_core::settings::truthy);
                            let fixed = permanent || tip == "player";
                            let changed_kind = base["gates"].get(key).is_some_and(|b| {
                                b["waves"]
                                    .get(n)
                                    .and_then(|bw| bw["alien_spawns"].as_array())
                                    .and_then(|l| l.get(i))
                                    .and_then(|ba| ba.get("type").and_then(Value::as_str))
                                    .is_some_and(|t| t != tip)
                            });
                            let min_value = w["groups"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .map(|grp| {
                                    grp.as_array()
                                        .into_iter()
                                        .flatten()
                                        .filter(|pair| {
                                            pair.get(0).and_then(Value::as_i64) == Some(i as i64)
                                        })
                                        .count()
                                })
                                .sum::<usize>();
                            json!({
                                "type": tip,
                                "name": a.get("display_name").or_else(|| a.get("name")),
                                "count": a.get("count"),
                                "hp": a.get("hp"),
                                "changed_kind": changed_kind,
                                "fixed": fixed,
                                "shield": a.get("shield"),
                                "damage": a.get("damage"),
                                "speed": a.get("speed"),
                                "permanent": permanent,
                                "min_value": min_value,
                                "icon": icon,
                            })
                        })
                        .collect();
                    json!({"name": w.get("name"), "alien_spawns": spawns})
                })
                .collect();
            out.push(json!({
                "key": key,
                "name": gate.get("name"),
                "part": gate.get("part"),
                "hp": gate.get("hp"),
                "changed": Some(gate) != base["gates"].get(key),
                "reward": kept(),
                "ammunition": o.get("ammunition").cloned().unwrap_or_else(|| json!({})),
                "chance": chances,
                "standard": std,
                "waves": waves,
            }));
        }
        return Ok(json!({"gates": out}));
    }
    if section == "quests" {
        let all = all_quests(&data)?;
        let patches = patches_of(layout, &did);
        let mut out: Vec<Value> = all
            .iter()
            .map(|(qid, (file, q))| quest_summary(qid, q, file, &patches))
            .collect();
        out.sort_by_key(|g| {
            (
                g["level"].as_i64().unwrap_or(1),
                g["id"].as_i64().unwrap_or(0),
            )
        });
        return Ok(json!({"quests": out}));
    }
    if section == "alien_spawns" {
        let npc = data.load("npc.json").map_err(|e| e.to_string())?;
        let base = data.raw("npc.json").map_err(|e| e.to_string())?;
        let types = npc["types"].as_object().cloned().unwrap_or_default();
        let base_types = base["types"].as_object().cloned().unwrap_or_default();
        let names = crate::saves_api::map_names(layout);
        // Insertion order matters (`_kinds` propagation appends in that order): a JSON map keeps it.
        let mut used_in: Map<String, Value> = Map::new();
        for (mid, m) in npc["maps"].as_object().into_iter().flatten() {
            let name = crate::saves_api::map_name(&names, mid.parse().unwrap_or(0));
            for list in ["npc", "scheduled"] {
                for g in m[list].as_array().into_iter().flatten() {
                    if let Some(tip) = g.get("tip").and_then(Value::as_str) {
                        let e = used_in
                            .entry(tip.to_string())
                            .or_insert_with(|| json!([]))
                            .as_array_mut()
                            .expect("list");
                        if !e.iter().any(|x| x.as_str() == Some(name.as_str())) {
                            e.push(json!(name));
                        }
                    }
                }
            }
        }
        // `alien.of`: the npc_id's abilities plus the type's own behavior (None turns it off).
        let skills = std::fs::read_to_string(layout.data.join("alien_abilities.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.get("skills").and_then(Value::as_object).cloned())
            .unwrap_or_default();
        let behaviour = |t: &Value| -> Value {
            let mut out: Map<String, Value> = Map::new();
            if let Some(sk) = t
                .get("npc_id")
                .and_then(Value::as_i64)
                .and_then(|id| skills.get(&id.to_string()))
                .and_then(Value::as_object)
            {
                for (k, v) in sk {
                    if !k.starts_with('_') {
                        out.insert(k.clone(), v.clone());
                    }
                }
            }
            if let Some(b) = t.get("behavior").and_then(Value::as_object) {
                for (k, v) in b {
                    if !v.is_null() {
                        out.insert(k.clone(), v.clone());
                    }
                }
            }
            Value::Object(out)
        };
        fn kinds(x: &Value) -> Vec<String> {
            match x {
                Value::Object(m) => {
                    let mut out = Vec::new();
                    if let Some(t) = m.get("type").and_then(Value::as_str) {
                        out.push(t.to_string());
                    }
                    for v in m.values() {
                        out.extend(kinds(v));
                    }
                    out
                }
                Value::Array(a) => a.iter().flat_map(kinds).collect(),
                _ => Vec::new(),
            }
        }
        let mut order: Vec<String> = used_in.keys().cloned().collect();
        let get = |m: &Map<String, Value>, k: &str| -> Vec<String> {
            m.get(k)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut i = 0;
        while i < order.len() {
            let tip = order[i].clone();
            let beh = types.get(&tip).map(behaviour).unwrap_or(Value::Null);
            for sub in kinds(&beh) {
                if !types.contains_key(&sub) {
                    continue;
                }
                let have = get(&used_in, &sub);
                let missing: Vec<String> = get(&used_in, &tip)
                    .into_iter()
                    .filter(|m| !have.contains(m))
                    .collect();
                if !missing.is_empty() {
                    let e = used_in
                        .entry(sub.clone())
                        .or_insert_with(|| json!([]))
                        .as_array_mut()
                        .expect("list");
                    for m in missing {
                        e.push(json!(m));
                    }
                    order.push(sub);
                }
            }
            i += 1;
        }
        let patch_count: std::collections::HashSet<String> = patches_of(layout, &did)
            .get("npc.json")
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        let mut out = Vec::new();
        for (tip, t) in &types {
            let model = t
                .get("model")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_else(|| tip.clone());
            let icon = if model.chars().all(|c| c.is_ascii_digit()) {
                json!(format!("npc_{model}_icon"))
            } else {
                Value::Null
            };
            let event =
                t.get("event").is_some_and(lo_core::settings::truthy) || tip.starts_with("event_");
            let standard = if base_types.contains_key(tip) {
                let b = &base_types[tip];
                Some(json!({
                    "name": b.get("name"), "hp": b.get("hp"), "shield": b.get("shield"),
                    "damage": b.get("damage"), "speed": b.get("speed"),
                    "aggressive": b.get("aggressive"), "reward": b.get("reward"), "cargo": b.get("cargo"),
                }))
            } else {
                None
            };
            out.push(json!({
                "tip": tip,
                "name": t.get("name"),
                "hp": t.get("hp"), "shield": t.get("shield"), "damage": t.get("damage"),
                "speed": t.get("speed"), "aggressive": t.get("aggressive"),
                "reward": t.get("reward").cloned().unwrap_or_else(|| json!({})),
                "cargo": t.get("cargo").cloned().unwrap_or_else(|| json!({})),
                "icon": icon, "model": t.get("model"), "npc_id": t.get("npc_id"),
                "event": event,
                "used_in": used_in.get(tip).cloned().unwrap_or_else(|| json!([])),
                "changed": patch_count.contains(&build_path(&["types", tip])),
                "new": !base_types.contains_key(tip),
                "standard": standard,
                "full": t,
            }));
        }
        return Ok(json!({"alien_spawns": out}));
    }
    if section == "assembly" {
        return crate::assembly_api::section(&data);
    }
    if section == "auction" {
        let lot = data.load("social.json").map_err(|e| e.to_string())?["auction"]["lots"].clone();
        let base = data.raw("social.json").map_err(|e| e.to_string())?["auction"]["lots"].clone();
        let rows: Vec<Value> = lot
            .as_array()
            .into_iter()
            .flatten()
            .map(|l| {
                let a = l.as_array().cloned().unwrap_or_default();
                let g = |n: usize| a.get(n).cloned().unwrap_or(Value::Null);
                json!({"loot": g(0), "group": g(1), "type": g(2), "count": g(3),
                       "instant": g(4), "price": g(5)})
            })
            .collect();
        return Ok(json!({"lots": rows, "changed": lot != base,
                         "default_count": base.as_array().map_or(0, Vec::len)}));
    }
    if section == "events" {
        let e = data.load("events.json").map_err(|e| e.to_string())?;
        let raw_e = data.raw("events.json").map_err(|e| e.to_string())?;
        let npc = data.load("npc.json").map_err(|e| e.to_string())?;
        let types = npc["types"].as_object().cloned().unwrap_or_default();
        let mut out = Vec::new();
        for (key, x) in e["events"].as_object().into_iter().flatten() {
            let h = x.get("map").cloned().unwrap_or(Value::Null);
            let game_map = if h.is_object() {
                let kinds: Vec<String> = h["alien_spawns"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.get("type").and_then(Value::as_str).map(str::to_string))
                    .chain(
                        h.get("boss")
                            .and_then(|b| b.get("kinds"))
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(|k| k.as_str().map(str::to_string)),
                    )
                    .collect();
                let selectable: Vec<Value> = (1..=8)
                    .map(|n| format!("X-{n}"))
                    .filter(|m| {
                        let suffix = m.trim_start_matches("X-");
                        kinds
                            .iter()
                            .all(|t| types.contains_key(&t.replace("{x}", &format!("x{suffix}"))))
                    })
                    .map(|m| json!(m))
                    .collect();
                let spawns: Vec<Value> = h["alien_spawns"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|a| {
                        let tip = a.get("type").and_then(Value::as_str).unwrap_or("");
                        let t = types
                            .get(&tip.replace("{x}", "x2"))
                            .or_else(|| types.get(&tip.replace("{x}", "x3")))
                            .cloned()
                            .unwrap_or_else(|| json!({}));
                        // The icon comes from the x2 type only (`npc_icon(a['type'], types.get(x2) or {})`).
                        let icon_t = types
                            .get(&tip.replace("{x}", "x2"))
                            .cloned()
                            .unwrap_or_else(|| json!({}));
                        let model = icon_t
                            .get("model")
                            .map(|v| match v {
                                Value::String(s) => s.clone(),
                                other => other.to_string(),
                            })
                            .unwrap_or_else(|| tip.to_string());
                        let icon = if model.chars().all(|c| c.is_ascii_digit()) {
                            json!(format!("npc_{model}_icon"))
                        } else {
                            Value::Null
                        };
                        json!({"type": a.get("type"), "count": a.get("count"),
                               "name": t.get("name").cloned().unwrap_or_else(|| json!(tip)),
                               "icon": icon})
                    })
                    .collect();
                let boss = h.get("boss").filter(|b| b.is_object()).map(|b| {
                    let mut m = Map::new();
                    for k in ["count", "duration_sec"] {
                        if let Some(v) = b.get(k) {
                            m.insert(k.to_string(), v.clone());
                        }
                    }
                    Value::Object(m)
                });
                let mut m = Map::new();
                m.insert(
                    "maps".into(),
                    h.get("maps").cloned().unwrap_or_else(|| json!([])),
                );
                m.insert(
                    "quota".into(),
                    h.get("quota").cloned().unwrap_or_else(|| json!({})),
                );
                m.insert("alien_spawns".into(), Value::Array(spawns));
                m.insert("boss".into(), boss.unwrap_or(Value::Null));
                m.insert("selectable".into(), Value::Array(selectable));
                Some(Value::Object(m))
            } else {
                None
            };
            let has_periods = x.get("periods").is_some();
            let kind = if game_map.is_some() {
                "map"
            } else if has_periods {
                "yearly"
            } else {
                "weekly"
            };
            let periods: Value = if has_periods {
                json!(
                    x["periods"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|r| {
                            json!(
                                r.as_array()
                                    .into_iter()
                                    .flatten()
                                    .take(2)
                                    .cloned()
                                    .collect::<Vec<_>>()
                            )
                        })
                        .collect::<Vec<_>>()
                )
            } else {
                Value::Null
            };
            out.push(json!({
                "key": key,
                "name": x.get("name").cloned().unwrap_or_else(|| json!(key)),
                "type": kind,
                "periods": periods,
                "days": x.get("days").cloned().unwrap_or(Value::Null),
                "hours": x.get("hours").cloned().unwrap_or(Value::Null),
                "world_status": x.get("world_status").cloned().unwrap_or_else(|| json!("calendar")),
                "map": game_map,
                "changed": Some(x) != raw_e["events"].get(key),
            }));
        }
        let order = |x: &Value| -> (i32, String) {
            let r = match x["type"].as_str() {
                Some("map") => 0,
                Some("yearly") => 1,
                _ => 2,
            };
            (r, x["name"].as_str().unwrap_or("").to_lowercase())
        };
        out.sort_by_key(order);
        return Ok(
            json!({"events": out, "classes": (1..=8).map(|n| format!("X-{n}")).collect::<Vec<_>>()}),
        );
    }
    if section == "boxes" {
        let npc = data.load("npc.json").map_err(|e| e.to_string())?;
        let base = data.raw("npc.json").map_err(|e| e.to_string())?;
        let k = data.load("boxes.json").map_err(|e| e.to_string())?;
        let kb = data.raw("boxes.json").map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for (kind, b) in k["boxes"].as_object().into_iter().flatten() {
            if !b.get("reward").is_some_and(lo_core::settings::truthy) {
                continue;
            }
            let standard = kb["boxes"].get(kind);
            let maps = b.get("maps").cloned().unwrap_or_else(|| json!([]));
            let count = b.get("count").cloned().unwrap_or(json!(0));
            let spawns =
                maps.as_array().is_some_and(|a| !a.is_empty()) && count.as_i64().unwrap_or(0) != 0;
            out.push(json!({
                "type": kind,
                "name": b.get("name").cloned().unwrap_or(Value::Null),
                "key": b.get("key").cloned().unwrap_or(Value::Null),
                "maps": maps,
                "count": count,
                "renew_sec": b.get("renew_sec").cloned().unwrap_or(Value::Null),
                "calendar": b.get("calendar").cloned().unwrap_or(Value::Null),
                "reward": b.get("reward").cloned().unwrap_or(Value::Null),
                "changed": Some(b) != standard,
                "spawns": spawns,
            }));
        }
        let classes: Vec<Value> = kb["maps"]
            .as_object()
            .map(|m| m.keys().map(|k| json!(k)).collect())
            .unwrap_or_default();
        return Ok(json!({
            "bonus": npc["bonus_boxes"], "bonus_4x": npc["bonus_box_4x"],
            "bonus_changed": npc["bonus_boxes"] != base["bonus_boxes"],
            "bonus_4x_changed": npc["bonus_box_4x"] != base["bonus_box_4x"],
            "boxes": out, "classes": classes,
        }));
    }
    if section == "economy" {
        let levels = data.load("levels.json").map_err(|e| e.to_string())?;
        let raw_levels = data.raw("levels.json").map_err(|e| e.to_string())?;
        let ranks = data.load("ranks.json").map_err(|e| e.to_string())?;
        let raw_ranks = data.raw("ranks.json").map_err(|e| e.to_string())?;
        let names: Vec<Value> = ranks["ranks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r.get("name").cloned())
            .collect();
        return Ok(json!({
            "levels": levels["levels"], "levels_default": raw_levels["levels"],
            "formula": ranks["formula"], "formula_default": raw_ranks["formula"],
            "thresholds": ranks["thresholds"], "thresholds_default": raw_ranks["thresholds"],
            "ranks": names,
        }));
    }
    if section != "maps" {
        return Err("Unknown section.".into());
    }
    let npc = data.load("npc.json").map_err(|e| e.to_string())?;
    let patches = patches_of(layout, &did);
    let npc_patch: std::collections::HashSet<String> = patches
        .get("npc.json")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let layout_patch: std::collections::HashSet<String> = patches
        .get("map_layout.json")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let ores: std::collections::HashSet<String> = patches
        .get("items.json")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let names = crate::saves_api::map_names(layout);
    let mut out = Vec::new();
    for (mid, m) in npc["maps"].as_object().into_iter().flatten() {
        let name = crate::saves_api::map_name(&names, mid.parse().unwrap_or(0));
        let base_npc = build_path(&["maps", mid, "npc"]);
        let base_bonus = build_path(&["maps", mid, "bonus_boxes"]);
        let base_layout = format!("~{}", build_path(&["maps", mid]));
        let base_ores = build_path(&["ores", "maps", &name]);
        let changed = npc_patch.contains(&base_npc)
            || npc_patch.contains(&base_bonus)
            || layout_patch.contains(&base_layout)
            || ores.contains(&base_ores);
        let list = m
            .get("npc")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let alien: i64 = list
            .iter()
            .map(|g| g.get("count").and_then(Value::as_i64).unwrap_or(0))
            .sum();
        out.push(json!({
            "id": mid, "name": name, "company": company(&name),
            "alien": alien, "type": list.len(),
            "bonus_boxes": m.get("bonus_boxes").and_then(Value::as_i64).unwrap_or(0),
            "changed": changed,
        }));
    }
    let order = |x: &Value| -> (i32, String) {
        let c = x["company"].as_str().unwrap_or("other");
        let r = match c {
            "mmo" => 0,
            "eic" => 1,
            "vru" => 2,
            "combat" => 3,
            "pirate" => 4,
            "bl" => 5,
            _ => 6,
        };
        (r, x["name"].as_str().unwrap_or("").to_string())
    };
    out.sort_by_key(order);
    Ok(json!({"maps": out}))
}

fn farthest_corner(gates: &[&lo_game::map_links::Gate]) -> (f64, f64) {
    let dist = |c: (f64, f64), g: &lo_game::map_links::Gate| {
        let (x, y) = (
            g.get("x").and_then(Value::as_f64).unwrap_or(0.0),
            g.get("y").and_then(Value::as_f64).unwrap_or(0.0),
        );
        (c.0 - x).hypot(c.1 - y)
    };
    let mut best = lo_game::map_links::CORNERS[0];
    let mut best_min = -1.0;
    for c in lo_game::map_links::CORNERS {
        let m = gates
            .iter()
            .map(|g| dist(c, g))
            .fold(f64::INFINITY, f64::min);
        let m = if m.is_finite() { m } else { 0.0 };
        if m > best_min {
            best_min = m;
            best = c;
        }
    }
    best
}

/// The quest's condition leaves (`conditions`): id, type, display, matches, target, sub-conditions.
fn condition_list(root: &Value) -> Vec<Value> {
    fn walk(case: &Value, out: &mut Vec<Value>) {
        for el in case
            .get("modifier")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(c) = el.get("condition").filter(|c| c.is_object())
                && c.get("id").is_some_and(lo_core::settings::truthy)
            {
                let sub: Vec<Value> = c["subConditions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| {
                        json!({"type": s.get("type"),
                               "matches": s.get("matches").and_then(Value::as_array).cloned().unwrap_or_default()})
                    })
                    .collect();
                out.push(json!({
                    "id": c.get("id"),
                    "type": c.get("type"),
                    "display": c.get("displayType").cloned().unwrap_or_else(|| c.get("type").cloned().unwrap_or(Value::Null)),
                    "matches": c.get("matches").and_then(Value::as_array).cloned().unwrap_or_default(),
                    "target": c.get("targetValue").cloned().unwrap_or(json!(0)),
                    "sub": sub,
                }));
            }
            if let Some(q) = el.get("questCase").filter(|q| q.is_object())
                && q.get("id").is_some_and(lo_core::settings::truthy)
            {
                walk(q, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out
}

/// One quest: id, (file, record).
type QuestRow = (String, (String, Value));

/// The world's alien types (`world_data(did, 'npc.json')['types']`).
pub(crate) fn patched_types(layout: &Layout, did: &str) -> std::collections::HashSet<String> {
    let data = lo_data::GameData::new(layout.data.clone(), world_file(layout, did));
    data.load("npc.json")
        .ok()
        .and_then(|v| v.get("types").and_then(Value::as_object).cloned())
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default()
}

/// The world's alien types as a map (`world_data(did, 'npc.json')['types']`).
pub(crate) fn patched_types_map(layout: &Layout, did: &str) -> Map<String, Value> {
    let data = lo_data::GameData::new(layout.data.clone(), world_file(layout, did));
    data.load("npc.json")
        .ok()
        .and_then(|v| v.get("types").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

/// `_all_quests`: quests.json then quest_extras.json (an extra row with the same id wins).
fn all_quests(data: &lo_data::GameData) -> Result<Vec<QuestRow>, String> {
    let mut out: Vec<QuestRow> = Vec::new();
    for file in ["quests.json", "quest_extras.json"] {
        let d = data.load(file).map_err(|e| e.to_string())?;
        for (qid, q) in d["quests"].as_object().into_iter().flatten() {
            if let Some(row) = out.iter_mut().find(|(id, _)| id == qid) {
                row.1 = (file.to_string(), q.clone());
            } else {
                out.push((qid.clone(), (file.to_string(), q.clone())));
            }
        }
    }
    Ok(out)
}

fn quest_summary(qid: &str, q: &Value, file: &str, patches: &Map<String, Value>) -> Value {
    let conds = condition_list(q.get("root").unwrap_or(&Value::Null));
    let short: Vec<Value> = conds
        .iter()
        .map(|c| {
            json!({"type": c["type"],
                   "target": c["target"],
                   "matches": c["matches"].as_array().map(|a| a.iter().take(3).cloned().collect::<Vec<_>>()).unwrap_or_default()})
        })
        .collect();
    let changed = patches
        .get(file)
        .and_then(Value::as_object)
        .is_some_and(|m| m.contains_key(&build_path(&["quests", qid])));
    let id: i64 = qid.parse().unwrap_or(0);
    json!({
        "id": id,
        "name": q.get("name").cloned().unwrap_or_else(|| json!(qid)),
        "level": q.get("level").cloned().unwrap_or(json!(1)),
        "kinds": q.get("kinds").cloned().unwrap_or_else(|| json!([])),
        "source": if file == "quests.json" { "main" } else { "extra" },
        "conditions": short,
        "rewards": q.get("rewards").cloned().unwrap_or_else(|| json!([])),
        "off": q.get("off").is_some_and(lo_core::settings::truthy),
        "new": id >= 900000,
        "changed": changed,
        "event": q.get("event").is_some_and(lo_core::settings::truthy),
        "pool": q.get("pool").is_some_and(lo_core::settings::truthy),
    })
}

fn map_match(x: &str) -> String {
    if x.starts_with('@') || x.chars().all(|c| c.is_ascii_digit()) {
        x.to_string()
    } else {
        format!("@{x}")
    }
}

fn sub_map(cid: i64, maps: &[Value]) -> Value {
    let id = if cid * 10 + 7 < 2i64.pow(31) {
        cid * 10 + 7
    } else {
        cid + 50
    };
    json!({"_": "QuestConditionModule", "id": id,
           "matches": maps.iter().map(|m| map_match(&match m {
               Value::String(s) => s.clone(),
               other => other.to_string(),
           })).collect::<Vec<_>>(),
           "type": 77})
}

fn condition(cid: i64, kind: i64, matches: &[Value], target: i64, maps: Option<&[Value]>) -> Value {
    json!({
        "_": "QuestElementModule",
        "questCase": {"_": "QuestCaseModule", "id": 0, "active": false, "mandatory": false,
                      "ordered": false, "mandatoryCount": 0, "modifier": []},
        "condition": {"_": "QuestConditionModule", "id": cid,
                      "matches": matches.iter().map(|m| match m {
                          Value::String(s) => s.clone(),
                          other => other.to_string(),
                      }).collect::<Vec<_>>(),
                      "type": kind, "displayType": kind, "targetValue": target, "mandatory": true,
                      "state": {"_": "QuestConditionStateModule", "currentValue": 0,
                                "active": true, "completed": false},
                      "subConditions": maps.map(|m| vec![sub_map(cid, m)]).unwrap_or_default()},
    })
}

/// `loot_ids`: the ids a reward row may name (the item picker's and every id the standard data gives).
fn loot_ids(layout: &Layout) -> std::collections::HashSet<String> {
    let mut out: std::collections::HashSet<String> =
        std::fs::read_to_string(layout.data.join("client_items.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.get("items").and_then(Value::as_object).cloned())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
    for c in [
        "currency_credits",
        "currency_uridium",
        "currency_honour",
        "currency_experience",
    ] {
        out.insert(c.to_string());
    }
    let load = |f: &str| {
        std::fs::read_to_string(layout.data.join(f))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .unwrap_or(Value::Null)
    };
    let push_rows = |out: &mut std::collections::HashSet<String>, rows: Option<&Value>| {
        for r in rows.and_then(Value::as_array).into_iter().flatten() {
            if let Some(x) = r.get(0) {
                out.insert(match x {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                });
            }
        }
    };
    for f in ["quests.json", "quest_extras.json"] {
        let d = load(f);
        for q in d["quests"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(_, q)| q)
        {
            push_rows(&mut out, q.get("rewards"));
        }
    }
    let npc = load("npc.json");
    push_rows(&mut out, npc.get("bonus_boxes"));
    push_rows(&mut out, npc.get("bonus_box_4x"));
    for b in load("boxes.json")["boxes"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, b)| b)
    {
        push_rows(&mut out, b.get("reward"));
    }
    for g in load("gates.json")["gates"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, g)| g)
    {
        for l in g["reward"]["ammunition"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(l, _)| l)
        {
            out.insert(l.clone());
        }
    }
    for l in load("social.json")["auction"]["lots"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(x) = l.get(0) {
            out.insert(match x {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            });
        }
    }
    out
}

fn int_clamp(v: Option<&Value>, lo: i64, hi: i64) -> i64 {
    v.and_then(|x| x.as_i64())
        .unwrap_or(1)
        .clamp(lo, hi)
        .max(if lo == 0 { 0 } else { 1 })
}

/// `/api/world/quest` POST (`save_quest`): level, prerequisites, rewards, off, texts, condition targets/matches/maps.
pub fn save_quest(layout: &Layout, body: &Value) -> Result<Value, String> {
    let did = body
        .get("world")
        .and_then(Value::as_str)
        .filter(|w| !w.is_empty())
        .unwrap_or(STANDARD);
    if did != STANDARD && !(valid(did) && folder(layout).join(format!("{did}.json")).is_file()) {
        return Err("World not found.".into());
    }
    let qid = body.get("id").and_then(Value::as_str).unwrap_or("");
    let d = body.get("changes").cloned().unwrap_or_else(|| json!({}));
    let file = world_file(layout, did);
    let data = lo_data::GameData::new(layout.data.clone(), file);
    let all = all_quests(&data)?;
    let Some((_, (src, record))) = all.iter().find(|(id, _)| id == qid) else {
        return Err("Quest not found.".into());
    };
    let src = src.clone();
    let base = data.raw(&src).map_err(|e| e.to_string())?["quests"]
        .get(qid)
        .cloned();
    let mut q = match &base {
        Some(b) => b.clone(),
        None => record.clone(),
    };
    if let Some(given) = d.get("conditions").and_then(Value::as_array) {
        // The changed leaves (by id) on the quest's tree.
        let by_id: std::collections::HashMap<String, &Value> = given
            .iter()
            .filter_map(|c| Some((c.get("id")?.to_string(), c)))
            .collect();
        fn walk(case: &mut Value, by_id: &std::collections::HashMap<String, &Value>) {
            if let Some(list) = case.get_mut("modifier").and_then(Value::as_array_mut) {
                for el in list.iter_mut() {
                    if let Some(c) = el.get_mut("condition").and_then(Value::as_object_mut) {
                        if let Some(id) = c.get("id").map(|v| v.to_string())
                            && let Some(y) = by_id.get(&id)
                        {
                            if y.get("target").is_some() {
                                c.insert(
                                    "targetValue".into(),
                                    json!(int_clamp(y.get("target"), 0, 1_000_000_000)),
                                );
                            }
                            if let Some(es) = y.get("matches").and_then(Value::as_array) {
                                let kind = c.get("type").and_then(Value::as_i64).unwrap_or(0);
                                if matches!(kind, 6 | 34 | 52 | 67) {
                                    let maps = kind == 34;
                                    let list: Vec<Value> = es
                                        .iter()
                                        .filter(|x| !x.is_null())
                                        .map(|x| {
                                            let t = match x {
                                                Value::String(s) => s.clone(),
                                                other => other.to_string(),
                                            };
                                            json!(if maps { map_match(&t) } else { t })
                                        })
                                        .collect();
                                    if !list.is_empty() {
                                        c.insert("matches".into(), Value::Array(list));
                                    }
                                }
                            }
                            if let Some(maps) = y.get("map") {
                                let own: Vec<Value> = c
                                    .get("subConditions")
                                    .and_then(Value::as_array)
                                    .into_iter()
                                    .flatten()
                                    .filter(|s| s.get("type").and_then(Value::as_i64) == Some(77))
                                    .cloned()
                                    .collect();
                                let keep: Vec<Value> = c
                                    .get("subConditions")
                                    .and_then(Value::as_array)
                                    .into_iter()
                                    .flatten()
                                    .filter(|s| s.get("type").and_then(Value::as_i64) != Some(77))
                                    .cloned()
                                    .collect();
                                let mut subs = keep;
                                if let Some(list) = maps.as_array().filter(|a| !a.is_empty()) {
                                    let cid = c.get("id").and_then(Value::as_i64).unwrap_or(0);
                                    subs.push(sub_map(cid, list));
                                }
                                let _ = own;
                                c.insert("subConditions".into(), Value::Array(subs));
                            }
                        }
                    }
                    if let Some(q2) = el.get_mut("questCase") {
                        walk(q2, by_id);
                    }
                }
            }
        }
        if let Some(root) = q.get_mut("root") {
            walk(root, &by_id);
        }
    }
    // level, rewards and name
    if let Some(level) = d.get("level") {
        q["level"] = json!(int_clamp(Some(level), 0, 40));
    }
    if let Some(rewards) = d.get("rewards") {
        let loots = loot_ids(layout);
        let list: Vec<Value> = rewards
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let pair = r.as_array()?;
                let id = match pair.first()? {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                if !loots.contains(&id) {
                    return None;
                }
                let n = pair
                    .get(1)
                    .and_then(Value::as_i64)
                    .unwrap_or(1.clamp(1, 1_000_000_000));
                Some(json!([id, n.clamp(1, 1_000_000_000)]))
            })
            .collect();
        q["rewards"] = Value::Array(list);
    }
    if d.get("off").is_some_and(lo_core::settings::truthy) {
        q["off"] = json!(true);
    } else if d.get("off").is_some() {
        if let Some(m) = q.as_object_mut() {
            m.remove("off");
        }
    }
    if let Some(name) = d.get("name").and_then(Value::as_str)
        && qid.parse::<i64>().unwrap_or(0) >= 900000
    {
        let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if !n.is_empty() {
            q["name"] = json!(n.chars().take(60).collect::<String>());
        }
    }
    for (k, n) in [("title", 80usize), ("description", 600)] {
        if let Some(t) = d.get(k).and_then(Value::as_str) {
            let t = if k == "title" {
                t.split_whitespace().collect::<Vec<_>>().join(" ")
            } else {
                t.trim().to_string()
            };
            if t.is_empty() {
                if let Some(m) = q.as_object_mut() {
                    m.remove(k);
                }
            } else {
                q[k] = json!(t.chars().take(n).collect::<String>());
            }
        }
    }
    // prerequisites: known, not itself, no cycle
    if let Some(prev) = d.get("previous").and_then(Value::as_array) {
        let qid_n = qid.parse::<i64>().unwrap_or(0);
        let mut list: Vec<i64> = Vec::new();
        for x in prev {
            if let Some(n) = x
                .as_i64()
                .or_else(|| x.as_str().and_then(|s| s.parse().ok()))
                && n != qid_n
                && all.iter().any(|(k, _)| k.parse::<i64>() == Ok(n))
                && !list.contains(&n)
            {
                list.push(n);
            }
        }
        let mut after: std::collections::HashMap<i64, Vec<i64>> = all
            .iter()
            .filter_map(|(k, (_, q))| {
                Some((
                    k.parse().ok()?,
                    q.get("previous")?
                        .as_array()?
                        .iter()
                        .filter_map(|p| p.as_i64())
                        .collect(),
                ))
            })
            .collect();
        after.insert(qid_n, list.clone());
        let mut todo = list.clone();
        let mut seen = std::collections::HashSet::new();
        while let Some(x) = todo.pop() {
            if x == qid_n {
                return Err("A quest can't require itself through its prerequisites.".into());
            }
            if seen.insert(x) {
                todo.extend(after.get(&x).cloned().unwrap_or_default());
            }
        }
        q["previous"] = json!(list);
    }
    let mut p = patches_of(layout, did);
    let rows = p
        .entry(src.clone())
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("patches");
    rows.insert(build_path(&["quests", qid]), q);
    save_patches(layout, did, p);
    quest(layout, &format!("world={did}&id={qid}"))
}

/// `/api/world/new_quest`: a new quest in `quest_extras.json` (its id above 900000), its detail returned.
pub fn new_quest(layout: &Layout, body: &Value) -> Result<Value, String> {
    let did = body
        .get("world")
        .and_then(Value::as_str)
        .filter(|w| !w.is_empty())
        .unwrap_or(STANDARD);
    if did != STANDARD && !(valid(did) && folder(layout).join(format!("{did}.json")).is_file()) {
        return Err("World not found.".into());
    }
    let targets = body
        .get("targets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if targets.is_empty() {
        return Err("Add at least one objective to the quest.".into());
    }
    let file = world_file(layout, did);
    let data = lo_data::GameData::new(layout.data.clone(), file);
    let all = all_quests(&data)?;
    let mut used: std::collections::BTreeSet<i64> = all
        .iter()
        .filter_map(|(id, _)| id.parse::<i64>().ok())
        .filter(|n| *n >= 900000)
        .collect();
    for p in ["", "_trash"] {
        if let Ok(rd) = std::fs::read_dir(folder(layout).join(p)) {
            for e in rd.filter_map(Result::ok) {
                let Some(m) = read_file(&e.path()) else {
                    continue;
                };
                for f in ["quests.json", "quest_extras.json"] {
                    for y in m
                        .get("patches")
                        .and_then(|p| p.get(f))
                        .and_then(Value::as_object)
                        .into_iter()
                        .flat_map(|o| o.keys())
                    {
                        if let Some(n) = y.rsplit('/').next().and_then(|x| x.parse::<i64>().ok())
                            && n >= 900000
                        {
                            used.insert(n);
                        }
                    }
                }
            }
        }
    }
    let qid = used
        .iter()
        .next_back()
        .copied()
        .unwrap_or(899999)
        .max(899999)
        + 1;
    let root_id = 1_900_000_000 + (qid - 900000) * 100;
    let kind_of = |t: &str| -> Option<(i64, bool, bool)> {
        // (condition type, needs matches, matches are maps)
        Some(match t {
            "hunt" => (6, true, false),
            "collect" => (67, true, false),
            "exploring" => (34, true, true),
            "sell" => (52, true, false),
            "box" => (55, false, false),
            "cargo" => (51, false, false),
            _ => return None,
        })
    };
    let mut mods = Vec::new();
    for (i, x) in targets.iter().take(8).enumerate() {
        let Some((kind, needs, is_map)) = x.get("type").and_then(Value::as_str).and_then(kind_of)
        else {
            return Err("Unknown quest objective.".into());
        };
        let mut es: Vec<Value> = x
            .get("matches")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if needs && es.is_empty() {
            return Err("Choose what to do for each objective.".into());
        }
        if is_map {
            es = es
                .iter()
                .map(|m| match m {
                    Value::String(s) => json!(map_match(s)),
                    other => json!(map_match(&other.to_string())),
                })
                .collect();
        }
        let target = x
            .get("target")
            .and_then(Value::as_i64)
            .unwrap_or(1)
            .clamp(1, 10_000_000);
        let maps = x.get("map").and_then(Value::as_array).cloned();
        mods.push(condition(
            root_id + 1 + i as i64,
            kind,
            &es,
            target,
            maps.as_deref(),
        ));
    }
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .map(|n| {
            n.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(60)
                .collect::<String>()
        })
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "New quest".to_string());
    let level = body
        .get("level")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .clamp(1, 40);
    let q = json!({
        "name": name, "level": level, "priority": 500, "kinds": [2], "icon": 0,
        "previous": [], "source": "world", "pvp": false,
        "root": {"_": "QuestCaseModule", "id": root_id, "active": false, "mandatory": true,
                 "ordered": false, "mandatoryCount": mods.len(), "modifier": mods},
        "rewards": [], "title": name,
    });
    let loots = loot_ids(layout);
    let rewards: Vec<Value> = body
        .get("rewards")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let pair = r.as_array()?;
            let id = pair.first()?;
            let id_text = match id {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            if !loots.contains(&id_text) {
                return None;
            }
            let n = pair
                .get(1)
                .and_then(Value::as_i64)
                .unwrap_or(1)
                .clamp(1, 1_000_000_000);
            Some(json!([id_text, n]))
        })
        .collect();
    let mut q = q;
    if let Some(m) = q.as_object_mut() {
        m.insert("rewards".into(), Value::Array(rewards));
    }
    let mut p = patches_of(layout, did);
    let rows = p
        .entry("quest_extras.json".to_string())
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .expect("patches");
    rows.insert(build_path(&["quests", &qid.to_string()]), q);
    save_patches(layout, did, p);
    quest(layout, &format!("world={did}&id={qid}"))
}

/// `/api/world/quest?id=`: one quest's detail.
pub fn quest(layout: &Layout, query: &str) -> Result<Value, String> {
    let q = |k: &str| {
        query
            .split('&')
            .find_map(|p| p.strip_prefix(&format!("{k}=")))
            .map(str::to_string)
    };
    let did = q("world")
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| STANDARD.to_string());
    if did != STANDARD && !(valid(&did) && folder(layout).join(format!("{did}.json")).is_file()) {
        return Err("World not found.".into());
    }
    let qid = q("id").unwrap_or_default();
    let file = world_file(layout, &did);
    let data = lo_data::GameData::new(layout.data.clone(), file);
    let all = all_quests(&data)?;
    let Some((_, (src, quest))) = all.iter().find(|(id, _)| *id == qid) else {
        return Err("Quest not found.".into());
    };
    let mut out = quest_summary(&qid, quest, src, &patches_of(layout, &did));
    let base = data.raw(src).map_err(|e| e.to_string())?["quests"]
        .get(&qid)
        .cloned();
    let names: Map<String, Value> = quest
        .get("previous")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let id = x.as_i64()?.to_string();
            let name = all
                .iter()
                .find(|(k, _)| *k == id)
                .and_then(|(_, (_, q))| q.get("name").cloned())
                .unwrap_or_else(|| json!(id));
            Some((id, name))
        })
        .collect();
    let standard = base.map(|b| {
        json!({"level": b.get("level"),
               "rewards": b.get("rewards").cloned().unwrap_or_else(|| json!([])),
               "previous": b.get("previous").cloned().unwrap_or_else(|| json!([])),
               "conditions": condition_list(b.get("root").unwrap_or(&Value::Null))})
    });
    if let Some(m) = out.as_object_mut() {
        m.insert(
            "previous".into(),
            quest.get("previous").cloned().unwrap_or_else(|| json!([])),
        );
        m.insert(
            "conditions".into(),
            Value::Array(condition_list(quest.get("root").unwrap_or(&Value::Null))),
        );
        m.insert(
            "duration_sec".into(),
            quest.get("duration_sec").cloned().unwrap_or(Value::Null),
        );
        m.insert(
            "title".into(),
            quest.get("title").cloned().unwrap_or_else(|| json!("")),
        );
        m.insert(
            "description".into(),
            quest
                .get("description")
                .cloned()
                .unwrap_or_else(|| json!("")),
        );
        m.insert("standard".into(), standard.unwrap_or(Value::Null));
        m.insert("names".into(), Value::Object(names));
    }
    Ok(out)
}

/// `/api/world/map?id=`: the map editor's canvas (size, spawns, portals, station, layout, ores).
pub fn game_map(layout: &Layout, query: &str) -> Result<Value, String> {
    let q = |k: &str| {
        query
            .split('&')
            .find_map(|p| p.strip_prefix(&format!("{k}=")))
            .map(str::to_string)
    };
    let did = q("world")
        .filter(|w| !w.is_empty())
        .unwrap_or_else(|| STANDARD.to_string());
    if did != STANDARD && !(valid(&did) && folder(layout).join(format!("{did}.json")).is_file()) {
        return Err("World not found.".into());
    }
    let mid = q("id").unwrap_or_default();
    let map_id: i64 = mid.parse().map_err(|_| "Map not found.".to_string())?;
    let file = world_file(layout, &did);
    let data = lo_data::GameData::new(layout.data.clone(), file.clone());
    let npc = data.load("npc.json").map_err(|e| e.to_string())?;
    let Some(m) = npc["maps"].get(&mid) else {
        return Err("Map not found.".into());
    };
    let raw_npc = data.raw("npc.json").map_err(|e| e.to_string())?;
    let base = raw_npc["maps"]
        .get(&mid)
        .cloned()
        .unwrap_or_else(|| json!({}));
    let layout_w = data.load("map_layout.json").map_err(|e| e.to_string())?;
    let layout0_w = data.raw("map_layout.json").map_err(|e| e.to_string())?;
    let lay = layout_w["maps"]
        .get(&mid)
        .cloned()
        .unwrap_or_else(|| json!({}));
    let lay0 = layout0_w["maps"]
        .get(&mid)
        .cloned()
        .unwrap_or_else(|| json!({}));
    let links = lo_game::map_links::MapLinks::load(&data).map_err(|e| e.to_string())?;
    let (w, h) = links.map_size(map_id);
    let gs = links.gates(map_id, None);
    let mut portals = Vec::new();
    for g in &gs {
        let key = g.get("key").and_then(Value::as_i64).unwrap_or(0);
        let p = lay
            .get("portals")
            .and_then(|o| o.get(key.to_string()))
            .and_then(Value::as_array)
            .cloned();
        let (x, y) = p
            .as_ref()
            .filter(|a| a.len() >= 2)
            .map(|a| (a[0].clone(), a[1].clone()))
            .unwrap_or_else(|| (g["x"].clone(), g["y"].clone()));
        let moved = p.is_some()
            && p.as_ref()
                != lay0
                    .get("portals")
                    .and_then(|o| o.get(key.to_string()))
                    .and_then(Value::as_array);
        let target = g.get("target").and_then(Value::as_i64).unwrap_or(0);
        portals.push(json!({
            "key": key, "x": x, "y": y,
            "target": crate::saves_api::map_name(&crate::saves_api::map_names(layout), target),
            "company": g.get("only_company").cloned().unwrap_or(Value::Null),
            "moved": moved,
        }));
    }
    let company_type = lo_game::map_links::STATION_MAPS
        .iter()
        .find(|(m, _)| *m == map_id)
        .map(|(_, t)| *t);
    let station = company_type.map(|_| {
        let pos = lo_game::map_links::STATION_POS
            .iter()
            .find(|(m, _)| *m == map_id)
            .map(|(_, p)| (p.0, p.1))
            .unwrap_or_else(|| farthest_corner(&gs));
        json!([pos.0, pos.1])
    });
    let types = npc["types"].as_object().cloned().unwrap_or_default();
    let name = crate::saves_api::map_name(&crate::saves_api::map_names(layout), map_id);
    let npcs: Vec<Value> = m
        .get("npc")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|g| {
            let tip = g.get("tip").and_then(Value::as_str).unwrap_or("");
            let t = types.get(tip).cloned().unwrap_or_else(|| json!({}));
            let model = t
                .get("model")
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
                .unwrap_or_else(|| tip.to_string());
            let icon = if model.chars().all(|c| c.is_ascii_digit()) {
                json!(format!("npc_{model}_icon"))
            } else {
                Value::Null
            };
            let mut row = g.as_object().cloned().unwrap_or_default();
            row.insert(
                "name".into(),
                t.get("name").cloned().unwrap_or_else(|| json!(tip)),
            );
            row.insert("icon".into(), icon);
            row.insert(
                "aggressive".into(),
                t.get("aggressive").cloned().unwrap_or(json!(false)),
            );
            Value::Object(row)
        })
        .collect();
    let ores_c = data.load("items.json").map_err(|e| e.to_string())?["ores"].clone();
    let ores_raw = data.raw("items.json").map_err(|e| e.to_string())?["ores"].clone();
    let klass = links.map_class(map_id);
    let special = if name != klass {
        ores_c["maps"].get(&name).cloned()
    } else {
        None
    };
    let count = special.clone().unwrap_or_else(|| {
        ores_c["maps"]
            .get(&klass)
            .cloned()
            .unwrap_or_else(|| json!({}))
    });
    let obstacles: Vec<Value> = lay
        .get("obstacles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            e.as_array()
                .map(|a| json!(a.iter().skip(1).take(4).cloned().collect::<Vec<_>>()))
        })
        .collect();
    Ok(json!({
        "id": mid, "name": name, "company": company(&name), "size": [w, h],
        "npc": npcs,
        "bonus_boxes": m.get("bonus_boxes").and_then(Value::as_i64).unwrap_or(0),
        "portals": portals,
        "station": station,
        "structure": lay.get("structure").cloned().unwrap_or(Value::Null),
        "safe": lay.get("safe").cloned().unwrap_or_else(|| json!([])),
        "lairs": lay.get("lairs").cloned().unwrap_or_else(|| json!({})),
        "obstacles": obstacles,
        "layout": lay,
        "standard": {"npc": base.get("npc").cloned().unwrap_or_else(|| json!([])),
                     "bonus_boxes": base.get("bonus_boxes").cloned().unwrap_or(json!(0)),
                     "layout": lay0},
        "changed": {"npc": m.get("npc").cloned().unwrap_or_else(|| json!([])) != base.get("npc").cloned().unwrap_or_else(|| json!([])),
                    "bonus_boxes": m.get("bonus_boxes").cloned().unwrap_or(json!(0)) != base.get("bonus_boxes").cloned().unwrap_or(json!(0)),
                    "layout": lay != lay0},
        "ore": {"count": count, "special": special.is_some(), "class_name": klass, "name": name,
                "kinds": ores_c["kinds"], "renew_sec": ores_c["respawn_sec"],
                "respawn_default": ores_raw["respawn_sec"],
                "route": build_path(&["ores", "maps", &name])},
    }))
}

/// `/api/world/items`: the item picker's list (the client's items plus the currencies).
pub fn items(layout: &Layout) -> Value {
    let mut set: std::collections::BTreeSet<String> =
        std::fs::read_to_string(layout.data.join("client_items.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.get("items").and_then(Value::as_object).cloned())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
    for c in [
        "currency_credits",
        "currency_uridium",
        "currency_honour",
        "currency_experience",
    ] {
        set.insert(c.to_string());
    }
    json!({"items": set.into_iter().collect::<Vec<_>>()})
}

/// `/api/world?world=`.
pub fn world(layout: &Layout, query: &str) -> Result<Value, String> {
    let did = query
        .split('&')
        .find_map(|p| p.strip_prefix("world="))
        .filter(|w| !w.is_empty())
        .unwrap_or(STANDARD)
        .to_string();
    if did != STANDARD && !(valid(&did) && folder(layout).join(format!("{did}.json")).is_file()) {
        return Err("World not found.".into());
    }
    let mut v = summary(layout, &did)?;
    if let Some(m) = v.as_object_mut() {
        m.insert("server_in_this_world".into(), json!(false));
        m.insert("restart_needed".into(), json!(false));
    }
    Ok(v)
}
