//! The profile's mutations (`player_profile.py`): a new equipment instance, a new ship or drone, the ammo counters.
//! They are what a purchase, a reward or a quest changes in the save; the messages the client receives are built by
//! the systems that call them (`shop.py`, `quest.py`).

use serde_json::{Map, Value, json};

use crate::Profile;

impl Profile {
    /// `add_ammo`: the account's ammo counter (`{'ammunition': {lootId: n}}`) -> the new count.
    pub fn add_ammo(&mut self, loot: &str, n: f64) -> f64 {
        let d = self.d.as_object_mut().expect("profile");
        let ammo = d
            .entry("ammunition")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("ammunition");
        let cur = ammo.get(loot).and_then(Value::as_f64).unwrap_or(0.0);
        let v = cur + n;
        ammo.insert(loot.to_string(), json!(v));
        self.mark_dirty();
        v
    }

    /// `_add_item`: a new equipment instance (`itemId`), the ids after those in the recording.
    pub fn add_item(&mut self, loot: &str) -> i64 {
        let d = self.d.as_object_mut().expect("profile");
        let next = d.get("next_id").and_then(Value::as_i64);
        let top = d
            .get("items")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(k, _)| k.parse::<i64>().ok())
            .max()
            .unwrap_or(99_000_000)
            .max(99_000_000);
        let iid = next.unwrap_or(top + 1);
        d.insert("next_id".into(), json!(iid + 1));
        d.entry("items")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("items")
            .insert(iid.to_string(), json!(loot));
        self.mark_dirty();
        iid
    }

    /// `new_item`: a new equipment instance with its level (P.E.T. gear and protocol tiers).
    pub fn new_item(&mut self, loot: &str, level: i64) -> i64 {
        let iid = self.add_item(loot);
        if level > 1 {
            let d = self.d.as_object_mut().expect("profile");
            d.entry("item_level")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .expect("item_level")
                .insert(iid.to_string(), json!(level));
        }
        iid
    }

    /// `add_ship`: a new ship with two empty configs -> shipId.
    pub fn add_ship(&mut self, loot: &str) -> i64 {
        let d = self.d.as_object_mut().expect("profile");
        let ships = d
            .entry("ships")
            .or_insert_with(|| json!({}))
            .as_object()
            .expect("ships");
        let top_ship = ships
            .keys()
            .filter_map(|k| k.parse::<i64>().ok())
            .max()
            .unwrap_or(0);
        let top_hangar = ships
            .values()
            .filter_map(|s| s.get("hangarId").and_then(Value::as_i64))
            .max()
            .unwrap_or(0);
        let sid = d
            .get("next_ship")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(top_ship + 1);
        let hid = d
            .get("next_hangar")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(top_hangar + 1);
        d.insert("next_ship".into(), json!(sid + 1));
        d.insert("next_hangar".into(), json!(hid + 1));
        d.get_mut("ships")
            .and_then(Value::as_object_mut)
            .expect("ships")
            .insert(
                sid.to_string(),
                json!({
                    "lootId": loot, "hangarId": hid, "configs": {"1": {}, "2": {}}, "active_config": 1,
                    "favorite": false, "drone_config": {"1": {}, "2": {}},
                }),
            );
        self.mark_dirty();
        sid
    }

    /// `add_drone`: a new level-1 drone -> drone id.
    pub fn add_drone(&mut self, loot: &str) -> i64 {
        let d = self.d.as_object_mut().expect("profile");
        let did = d.get("next_drone").and_then(Value::as_i64).unwrap_or(1);
        d.insert("next_drone".into(), json!(did + 1));
        d.entry("drones")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .expect("drones")
            .push(json!({"uid": did, "lootId": loot, "level": 1, "points": 0}));
        self.mark_dirty();
        did
    }

    /// `lab_due`: the minutes of an engine or shield upgrade passed since its clock, offline too -> how many to spend now.
    pub fn lab_due(&mut self, part: i64, minute: f64, now: f64) -> i64 {
        let key = part.to_string();
        let left = self.d["upgrades"][&key][1].as_i64();
        if !self.d["lab_clock"].is_object() {
            self.d["lab_clock"] = json!({});
        }
        let Some(left) = left else {
            if let Some(c) = self.d["lab_clock"].as_object_mut() {
                c.shift_remove(&key);
            }
            return 0;
        };
        let Some(t) = self.d["lab_clock"][&key].as_f64() else {
            self.d["lab_clock"][&key] = json!(now);
            self.mark_dirty();
            return 0;
        };
        let step = if minute > 0.0 { minute } else { 60.0 };
        let n = ((now - t) / step).floor() as i64;
        if n <= 0 {
            return 0;
        }
        self.d["lab_clock"][&key] = json!(t + n as f64 * step);
        self.mark_dirty();
        n.min(left)
    }

    /// `item_id`: the recorded id, otherwise a stable number derived from the lootId (Python's `zlib.crc32`).
    pub fn item_id_of(&self, loot: &str) -> i64 {
        if let Some(iid) = self.d["item_id"].get(loot).and_then(Value::as_i64) {
            return iid;
        }
        900_000_000 + i64::from(pycrc::crc32(loot.as_bytes())) % 90_000_000
    }

    /// `drone`: one drone record by its id.
    pub fn drone(&self, uid: i64) -> Option<&Value> {
        self.d["drones"]
            .as_array()?
            .iter()
            .find(|x| x.get("uid").and_then(Value::as_i64) == Some(uid))
    }

    /// `ship_by_hangar`: the ship id of a hangar id.
    pub fn ship_by_hangar(&self, hangar_id: i64) -> Option<String> {
        self.d["ships"].as_object().and_then(|ships| {
            ships.iter().find_map(|(sid, s)| {
                (s.get("hangarId").and_then(Value::as_i64) == Some(hangar_id)).then(|| sid.clone())
            })
        })
    }

    /// `configs` of a ship (`config(cid, sid)`): the active config when `cid` is absent, created empty.
    pub fn config_map(&mut self, cid: Option<&str>, sid: Option<&str>) -> &mut Map<String, Value> {
        let sid = sid
            .map(str::to_string)
            .unwrap_or_else(|| self.ship_id(None));
        let d = self.d.as_object_mut().expect("profile");
        let ship = d["ships"]
            .as_object_mut()
            .expect("ships")
            .get_mut(&sid)
            .expect("ship");
        let cid = cid.map(str::to_string).unwrap_or_else(|| {
            ship.get("active_config")
                .map(|v| v.as_i64().map_or_else(|| "1".into(), |c| c.to_string()))
                .unwrap_or_else(|| "1".into())
        });
        ship["configs"]
            .as_object_mut()
            .expect("configs")
            .entry(cid)
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("config")
    }
}

/// `zlib.crc32` for `item_id` (lo-core's own implementation; the standard library's would be an extra dependency).
pub mod pycrc {
    const TABLE: [u32; 256] = {
        let mut t = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 == 1 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
                k += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    };

    pub fn crc32(bytes: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in bytes {
            c = TABLE[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
        }
        c ^ 0xFFFF_FFFF
    }
}
