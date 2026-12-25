//! `world.check_gates`: the portal, peace-zone and station state around the ship, and the messages it changes
//! (`BeaconCommand`, `EquipReadyCommand`, `MapAssetActionAvailableCommand`).
//!
//! The position comes from the map task (it owns the ships and their movement); this module only answers the questions
//! OpenOrbit's `World` asks about it, from data the session owns.

use crate::map_links::{self, MapLinks};
use serde_json::Value;
use std::collections::HashMap;

/// A peace zone `(x, y, radius)`.
pub type Zone = (f64, f64, f64);

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// `world.gates` and the zones `check_gates` and `in_station` read, for one map and one player.
#[derive(Debug, Clone, Default)]
pub struct GateContext {
    pub map_id: i64,
    /// The map's portals (the template's, plus the extras added at the world's start).
    pub gates: Vec<Value>,
    /// The map's station, whatever its company (`station_at` only counts the player's own).
    pub station: Option<Value>,
    /// The player's company's station (`home_station`).
    pub home: Option<Value>,
    /// The Clan Battle Station the ship is at (`docking_station`), looked up before each check.
    pub dock: Option<Value>,
    /// `map_layout.safe_zones`.
    pub safe: Vec<Zone>,
    /// The quest givers' demilitarized zones (`giver_zones`).
    pub givers: Vec<Zone>,
    /// The safe zones around the map's portals (`peace_gates`).
    pub gate_peace: Vec<Zone>,
    /// The panel's `portal_hangar`: any station works.
    pub portal_hangar: bool,
    /// The map's portal DMZ ends this long after entering (4-5's 15 s).
    pub dmz_after: Option<f64>,
    /// When the ship entered the map.
    pub entered: f64,
}

impl GateContext {
    /// Builds the context from the map's template and the player's company (`World.__init__`).
    pub fn build(
        templates: &crate::bundles::Templates,
        links: &MapLinks,
        settings: &lo_core::settings::Settings,
        map_id: i64,
        faction: Option<i64>,
        gates: Vec<Value>,
        entered: f64,
    ) -> GateContext {
        let station = templates.station(links, map_id, faction);
        let home = station
            .clone()
            .filter(|s| s.get("type").and_then(Value::as_i64) == faction);
        let safe = links.layout.safe_zones(map_id);
        // `giver_zones`: the pilot's own usable quest givers, outside the home station's zone.
        let mut givers = Vec::new();
        if links.giver_dmz(map_id) && links.company(map_id).is_none_or(|co| Some(co) == faction) {
            for (n, a) in templates.world_msgs(links, map_id, "entry", faction) {
                if n != "AssetCreateCommand"
                    || a["type"]["typeValue"].as_i64() != Some(map_links::QUEST_GIVER)
                {
                    continue;
                }
                let (x, y) = (f(&a["posX"]), f(&a["posY"]));
                let inside_home = home.as_ref().is_some_and(|s| {
                    (x - f(&s["posX"])).hypot(y - f(&s["posY"])) <= f(&s["peaceRadius"])
                });
                if !inside_home {
                    givers.push((x, y, map_links::GIVER_PEACE_RADIUS));
                }
            }
        }
        // `peace_gates`: the map's own portals (not gate maps' or hidden ones) on the company's maps and outside the
        // war maps; 4-5's lasts only `dmz_after` seconds after entering (applied in [`Self::near_gate_peace`]).
        let mut gate_peace = Vec::new();
        let name = links.name(map_id);
        let co = links.company(map_id);
        if !map_links::NO_DMZ_MAPS.contains(&name.as_str())
            && co.is_none_or(|co| Some(co) == faction)
        {
            let r = links
                .layout
                .gate_peace_radius(map_id, map_links::GATE_PEACE_RADIUS);
            for g in &gates {
                if !g.get("gate").is_some_and(lo_core::settings::truthy)
                    && !g.get("hidden").is_some_and(lo_core::settings::truthy)
                {
                    gate_peace.push((f(&g["x"]), f(&g["y"]), r));
                }
            }
        }
        GateContext {
            map_id,
            gates,
            station,
            home,
            dock: None,
            safe,
            givers,
            gate_peace,
            portal_hangar: settings.switch("portal_hangar"),
            dmz_after: map_links::DMZ_AFTER_JUMP_SEC
                .iter()
                .find(|(m, _)| *m == name)
                .map(|(_, t)| *t),
            entered,
        }
    }

    /// The nearest portal within [`map_links::JUMP_RADIUS`] (`check_gates`' `g`).
    pub fn near_gate(&self, x: f64, y: f64) -> Option<&Value> {
        self.gates
            .iter()
            .filter_map(|g| {
                let d = (f(&g["x"]) - x).hypot(f(&g["y"]) - y);
                (d <= map_links::JUMP_RADIUS).then_some((d, g))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, g)| g)
    }

    /// `near_gate_peace`: inside a portal's safe zone, while the map's DMZ lasts.
    pub fn near_gate_peace(&self, x: f64, y: f64, now: f64) -> bool {
        if self.dmz_after.is_some_and(|t| now > self.entered + t) {
            return false;
        }
        self.gate_peace
            .iter()
            .any(|&(zx, zy, r)| (x - zx).hypot(y - zy) <= r)
    }

    fn near_any(zones: &[Zone], x: f64, y: f64) -> bool {
        zones.iter().any(|&(zx, zy, r)| (x - zx).hypot(y - zy) <= r)
    }

    /// `near_giver_peace`.
    pub fn near_giver_peace(&self, x: f64, y: f64) -> bool {
        Self::near_any(&self.givers, x, y)
    }

    /// `ML.in_safe`.
    pub fn in_safe(&self, x: f64, y: f64) -> bool {
        Self::near_any(&self.safe, x, y)
    }

    /// `station_at`: the player's own company's station at this position, or the clan's or an ally's battle station (`dock`).
    pub fn station_at(&self, x: f64, y: f64) -> Option<&Value> {
        self.home
            .iter()
            .chain(&self.dock)
            .find(|s| (x - f(&s["posX"])).hypot(y - f(&s["posY"])) <= f(&s["peaceRadius"]))
    }

    /// `in_station`: can the equipment change here (before the combat delay is applied).
    pub fn in_station_here(&self, x: f64, y: f64, now: f64) -> bool {
        if self.portal_hangar {
            self.station_at(x, y).is_some()
                || self.near_gate_peace(x, y, now)
                || self.near_giver_peace(x, y)
                || self.in_safe(x, y)
        } else {
            self.station_at(x, y).is_some() || self.in_safe(x, y)
        }
    }

    /// The `BeaconCommand`'s `station` (`station_at` as the marker's fields).
    pub fn beacon_station(&self, x: f64, y: f64) -> Option<crate::login_markers::Station> {
        self.station_at(x, y)
            .and_then(crate::login_markers::Station::from_value)
    }
}

/// The portals currently on a map: the template's plus the systems' extra ones, keyed by `gateId` so an extra never
/// replaces a real portal (`add_gate` keeps the first).
#[derive(Debug, Clone, Default)]
pub struct WorldGates {
    pub gates: Vec<Value>,
    seen: HashMap<i64, usize>,
}

impl WorldGates {
    pub fn from_template(links: &MapLinks, map_id: i64, faction: Option<i64>) -> WorldGates {
        let mut w = WorldGates::default();
        for g in links.gates(map_id, faction) {
            w.add(Value::Object(g.clone()));
        }
        w
    }

    /// `add_gate`: adds the portal if its `gateId` is new.
    pub fn add(&mut self, gate: Value) {
        let id = gate.get("gateId").and_then(Value::as_i64).unwrap_or(0);
        if let Some(i) = self.seen.get(&id) {
            self.gates[*i] = gate;
            return;
        }
        self.seen.insert(id, self.gates.len());
        self.gates.push(gate);
    }

    pub fn gate(&self, id: i64) -> Option<&Value> {
        self.seen.get(&id).map(|i| &self.gates[*i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ctx() -> GateContext {
        GateContext {
            map_id: 5,
            gates: vec![
                json!({"gateId": 150000183, "x": 2000, "y": 2000, "target": 6}),
                json!({"gateId": 150000768, "x": 9000, "y": 2000, "target": 7}),
            ],
            home: Some(json!({"posX": 2000, "posY": 2000, "peaceRadius": 500, "type": 1})),
            gate_peace: vec![(2000.0, 2000.0, 1000.0)],
            entered: 0.0,
            ..Default::default()
        }
    }

    #[test]
    fn the_nearest_portal_within_the_radius_wins() {
        let c = ctx();
        assert_eq!(
            c.near_gate(2100.0, 2000.0).unwrap()["gateId"].as_i64(),
            Some(150000183)
        );
        assert_eq!(
            c.near_gate(8500.0, 2000.0).unwrap()["gateId"].as_i64(),
            Some(150000768)
        );
        assert!(c.near_gate(5000.0, 2000.0).is_none());
    }

    #[test]
    fn the_dmz_ends_after_entering() {
        let mut c = ctx();
        c.dmz_after = Some(15.0);
        assert!(c.near_gate_peace(2000.0, 2000.0, 10.0));
        assert!(!c.near_gate_peace(2000.0, 2000.0, 16.0));
    }

    #[test]
    fn an_extra_gate_keeps_the_first_record() {
        let mut w = WorldGates::default();
        w.add(json!({"gateId": 1, "x": 10}));
        w.add(json!({"gateId": 2, "x": 20}));
        w.add(json!({"gateId": 1, "x": 30}));
        assert_eq!(w.gates.len(), 2);
        assert_eq!(w.gate(1).unwrap()["x"], 30);
    }
}
