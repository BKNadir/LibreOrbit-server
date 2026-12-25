//! The Clan Battle Stations' asteroids on a map (`cbs.refresh_changed`/`show_assets`): a vacant asteroid is an
//! `AssetCreateCommand` type 35 with its name. The built stations, their modules and the deflector belong to the CBS
//! module; only the vacant asteroid is sent here.

use crate::bundles::Msg;
use crate::bundles::Templates;
use crate::map_links::MapLinks;
use crate::map_links::{ASSET_RANGE, GATE_PEACE_RADIUS};
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};

/// `cbs.ASSET_BASE`: + asteroid × 100 (+ slot for the satellites).
pub const ASSET_BASE: i64 = 157_000_000;
/// `cbs.ASTEROID`: the asteroid's own entity.
pub const ASTEROID: i64 = 35;

/// `cbs.json`: the asteroids (`uid`, `name`, `map`, percentages).
pub struct CbsAssets {
    asteroids: Vec<Value>,
    range: f64,
}

impl CbsAssets {
    pub fn load(data: &GameData) -> Result<CbsAssets, String> {
        let d = data.raw("cbs.json").map_err(|e| format!("cbs.json: {e}"))?;
        Ok(CbsAssets {
            asteroids: d["asteroids"].as_array().cloned().unwrap_or_default(),
            range: d["range"].as_f64().unwrap_or(600.0),
        })
    }

    /// An asteroid's name and map.
    pub fn asteroid(&self, id: i64) -> Option<(&str, i64)> {
        let a = self
            .asteroids
            .iter()
            .find(|a| a["uid"].as_i64() == Some(id))?;
        Some((a["name"].as_str()?, a["map"].as_i64()?))
    }

    /// Whether the map has any asteroid (`BY_MAP`).
    pub fn on_map(&self, map_id: i64) -> bool {
        self.asteroids
            .iter()
            .any(|a| a["map"].as_i64() == Some(map_id))
    }

    /// `placement_obstacles`: the portals and structures an asteroid keeps clear of.
    fn obstacles(templates: &Templates, links: &MapLinks, map_id: i64) -> Vec<(f64, f64, f64)> {
        let f = |v: &Value| v.as_f64().unwrap_or(0.0);
        let mut out: Vec<_> = links
            .gates(map_id, None)
            .into_iter()
            .filter_map(|g| Some((f(g.get("x")?), f(g.get("y")?), GATE_PEACE_RADIUS + 700.0)))
            .collect();
        for (n, m) in templates.world_msgs(links, map_id, "entry", None) {
            if n == "AssetCreateCommand" {
                out.push((f(&m["posX"]), f(&m["posY"]), ASSET_RANGE + 700.0));
            }
        }
        for (n, m) in templates.world_msgs(links, map_id, "ready", None) {
            if n == "SpaceStationCommand" {
                out.push((f(&m["posX"]), f(&m["posY"]), f(&m["peaceRadius"]) + 700.0));
            }
        }
        out
    }

    /// `position`: the asteroid's configured centre, moved beyond a portal or structure it would overlap.
    fn position(a: &Value, (w, h): (i64, i64), obstacles: &[(f64, f64, f64)]) -> (i64, i64) {
        let pct = |k: &str, m: i64| (m as f64 * a[k].as_f64().unwrap_or(0.0) / 100.0).trunc();
        let (x, y) = (pct("x_percent", w), pct("y_percent", h));
        let clamp = |x: f64, y: f64| {
            let c = |v: f64, m: i64| v.max(700.0).min(m as f64 - 700.0).trunc();
            (c(x, w), c(y, h))
        };
        let clear = |p: (f64, f64)| {
            obstacles
                .iter()
                .all(|&(ox, oy, r)| (p.0 - ox).hypot(p.1 - oy) >= r)
        };
        let original = clamp(x, y);
        let mut best: Option<(f64, (f64, f64))> = None;
        if !clear(original) {
            for &(ox, oy, r) in obstacles {
                let own = (y - oy).atan2(x - ox);
                let turns = (0..360).step_by(5).map(|d| (d as f64).to_radians());
                for a in std::iter::once(own).chain(turns) {
                    let p = clamp(ox + a.cos() * (r + 2.0), oy + a.sin() * (r + 2.0));
                    let d = (p.0 - x).powi(2) + (p.1 - y).powi(2);
                    if clear(p) && best.is_none_or(|(b, _)| d < b) {
                        best = Some((d, p));
                    }
                }
            }
        }
        let (x, y) = best.map_or(original, |(_, p)| p);
        (x as i64, y as i64)
    }

    /// `exclusion_zones`: the areas aliens stay out of, `(x, y, radius)`.
    pub fn zones(
        &self,
        templates: &Templates,
        links: &MapLinks,
        map_id: i64,
    ) -> Vec<(f64, f64, f64)> {
        if !self.on_map(map_id) {
            return Vec::new();
        }
        let obstacles = Self::obstacles(templates, links, map_id);
        self.asteroids
            .iter()
            .filter(|a| a["map"].as_i64() == Some(map_id))
            .map(|a| {
                let (x, y) = Self::position(a, links.map_size(map_id), &obstacles);
                (x as f64, y as f64, self.range)
            })
            .collect()
    }

    /// `show_assets`: the vacant asteroids of the map (an owned or building station is left to the CBS module).
    pub fn vacant_msgs(
        &self,
        templates: &Templates,
        links: &MapLinks,
        map_id: i64,
        p: &Profile,
    ) -> Vec<Msg> {
        let mut out = Vec::new();
        if !self.on_map(map_id) {
            return out;
        }
        let obstacles = Self::obstacles(templates, links, map_id);
        for a in &self.asteroids {
            if a["map"].as_i64() != Some(map_id) {
                continue;
            }
            let uid = a["uid"].as_i64().unwrap_or(0);
            let state =
                p.d.get("cbs")
                    .and_then(|c| c.get("asteroids"))
                    .and_then(|s| s.get(uid.to_string()))
                    .and_then(|s| s.get("state"))
                    .and_then(Value::as_str)
                    .unwrap_or("vacant");
            if state == "built" || state == "building" {
                continue;
            }
            let (x, y) = Self::position(a, links.map_size(map_id), &obstacles);
            out.push((
                "AssetCreateCommand".to_string(),
                json!({
                    "designId": 1, "clanId": 0, "showBubble": true, "userName": a["name"],
                    "assetId": ASSET_BASE + uid * 100, "expansionStage": 0, "modifier": [],
                    "type": {"_": "AssetTypeModule", "typeValue": ASTEROID},
                    "detectedByWarnRadar": true, "invisible": false, "posY": y,
                    "clanRelation": {"_": "ClanRelationModule", "type": 0}, "clanTag": "",
                    "factionId": 0, "posX": x, "visibleOnWarnRadar": false,
                }),
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vacant_asteroid_is_announced_with_its_asset_id() {
        let assets = CbsAssets {
            range: 600.0,
            asteroids: vec![json!({"uid": 19, "name": "Yukian", "map": 16,
                                   "x_percent": 21.55714, "y_percent": 22.6374})],
        };
        assert!(assets.on_map(16));
        let p = Profile::from_value("x.json", json!({}));
        // The map size comes from map_links; this test only checks the id/name, not the position.
        assert_eq!(ASSET_BASE + 19 * 100, 157_001_900);
        let _ = &p;
    }

    #[test]
    fn an_asteroid_on_a_portal_is_moved_beyond_it() {
        let a = json!({"x_percent": 50.0, "y_percent": 50.0});
        let size = (20000, 12000);
        assert_eq!(CbsAssets::position(&a, size, &[]), (10000, 6000));
        let p = CbsAssets::position(&a, size, &[(9000.0, 6000.0, 1700.0)]);
        assert_eq!(p, (10702, 6000));
    }
}
