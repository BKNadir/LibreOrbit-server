//! `world.check_assets`: the station objects (HQ, hangar, refinery, repair station) and the quest giver become
//! clickable near the ship (`MapAssetActionAvailableCommand`), and `QuestGiversAvailableCommand` follows the giver.
//!
//! The assets come from the map's entry messages (`load_assets`); an enemy base's objects are listed unusable.

use crate::bundles::Msg;
use crate::map_links;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

/// Repair coupons per instant repair (`world.REPAIR_VOUCHERS`).
pub const REPAIR_VOUCHERS: i64 = 10;

fn i(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn tip_for(kind: i64) -> Option<&'static str> {
    map_links::STATION_ASSETS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, tip)| *tip)
}

/// One map's usable station objects and quest givers.
#[derive(Debug, Default)]
pub struct StationAssets {
    /// `(assetId, x, y, tip)`.
    assets: Vec<(i64, f64, f64, &'static str)>,
    /// assetId -> `AssetCreateCommand.type.typeValue`.
    pub types: HashMap<i64, i64>,
    /// The enemy base's objects (no action).
    foreign: Vec<i64>,
    /// `(assetId, x, y)`.
    givers: Vec<(i64, f64, f64)>,
    /// The assets near the ship; `None` before the first check (everything is announced then).
    near: Option<BTreeSet<i64>>,
    /// The quest giver near the ship.
    near_giver: Option<i64>,
    /// The types of the objects just reached, for the quests.
    pub arrived: Vec<i64>,
}

impl StationAssets {
    /// `load_assets`: the map's entry messages, for the player's own company.
    pub fn build(entry: &[Msg], company: Option<i64>, own: Option<i64>) -> StationAssets {
        let mut out = StationAssets::default();
        for (name, a) in entry {
            if name != "AssetCreateCommand" {
                continue;
            }
            let kind = a["type"]["typeValue"].as_i64().unwrap_or(0);
            let faction = a.get("factionId").and_then(Value::as_i64);
            let id = i(&a["assetId"]);
            let pos = (f(&a["posX"]), f(&a["posY"]));
            if let Some(tip) = tip_for(kind) {
                if faction.is_none() || faction == Some(0) || faction == own {
                    out.assets.push((id, pos.0, pos.1, tip));
                    out.types.insert(id, kind);
                } else {
                    out.foreign.push(id);
                }
            }
            if kind == map_links::QUEST_GIVER {
                if company.is_none_or(|c| Some(c) == own) {
                    out.givers.push((id, pos.0, pos.1));
                } else {
                    out.foreign.push(id);
                }
            }
        }
        out
    }

    pub fn asset_msg(&self, a: i64, tip: &str, near: bool, vouchers: i64) -> Msg {
        if tip != "ttip_instant_repair" {
            let (n, m) = map_links::asset_available(&json!(a), tip, near, &[]);
            return (n.to_string(), m);
        }
        let (n, m) = if vouchers >= REPAIR_VOUCHERS {
            map_links::asset_available(
                &json!(a),
                tip,
                near,
                &[
                    ("%VOUCHERS_PRESENT%".to_string(), json!(vouchers)),
                    (
                        "%REPAIRS_POSSIBLE%".to_string(),
                        json!(vouchers / REPAIR_VOUCHERS),
                    ),
                ],
            )
        } else {
            map_links::asset_available(
                &json!(a),
                "ttip_instant_repair_not_available",
                near,
                &[
                    ("%VOUCHERS_PRESENT%".to_string(), json!(vouchers)),
                    ("%VOUCHERS_NEEDED%".to_string(), json!(REPAIR_VOUCHERS)),
                ],
            )
        };
        (n.to_string(), m)
    }

    /// An object with this hint within reach.
    pub fn near_tip(&self, x: f64, y: f64, tip: &str) -> Option<i64> {
        let near = |a: &&(i64, f64, f64, &str)| {
            a.3 == tip && (a.1 - x).hypot(a.2 - y) <= map_links::ASSET_RANGE
        };
        self.assets.iter().find(near).map(|a| a.0)
    }

    /// The quest giver near the ship (`world.near_giver`), if any.
    pub fn near_giver(&self) -> Option<i64> {
        self.near_giver
    }

    /// `check_assets`: on approaching/leaving a station object or the quest giver.
    pub fn check(&mut self, x: f64, y: f64, vouchers: i64) -> Vec<Msg> {
        let mut msgs = Vec::new();
        let giver = self
            .givers
            .iter()
            .find(|(_, gx, gy)| (gx - x).hypot(gy - y) <= map_links::ASSET_RANGE)
            .map(|(id, _, _)| *id);
        if giver != self.near_giver {
            self.near_giver = giver;
            let tip = json!({"_": "MessageKeyListWildcardCommand", "commandList": [
                {"_": "MessageKeyListWildcardModule", "wildCardReplacements": [], "baseKey": "ttip_quest_giver_company",
                 "baseKeyType": {"_": "ReplacementTypeModule", "typeValue": 5}, "textStyle": 0}]});
            let list: Vec<Value> = giver
                .map(|id| {
                    vec![json!({"_": "QuestGiverModule", "questGiverId": 1, "mapObjectId": id, "toolTip": tip})]
                })
                .unwrap_or_default();
            msgs.push((
                "QuestGiversAvailableCommand".to_string(),
                json!({"questGivers": list}),
            ));
        }
        if self.near.is_none() && !self.foreign.is_empty() {
            for a in &self.foreign {
                let (n, m) = map_links::asset_available(&json!(a), "", false, &[]);
                msgs.push((n.to_string(), m));
            }
        }
        let near: BTreeSet<i64> = self
            .assets
            .iter()
            .filter(|(_, ax, ay, _)| (ax - x).hypot(ay - y) <= map_links::ASSET_RANGE)
            .map(|(id, _, _, _)| *id)
            .collect();
        let first = self.near.is_none();
        let changed: BTreeSet<i64> = if first {
            self.assets.iter().map(|(id, _, _, _)| *id).collect()
        } else {
            near.symmetric_difference(self.near.as_ref().expect("near"))
                .copied()
                .collect()
        };
        let old = self.near.take().unwrap_or_default();
        self.arrived
            .extend(near.difference(&old).map(|a| self.types[a]));
        self.near = Some(near.clone());
        for (a, _, _, tip) in &self.assets {
            if changed.contains(a) {
                msgs.push(self.asset_msg(*a, tip, near.contains(a), vouchers));
            }
        }
        msgs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal entry with the four station objects of 1-1 and its quest giver.
    fn entry() -> Vec<Msg> {
        let a = |id: i64, x: i64, y: i64, kind: i64| {
            (
                "AssetCreateCommand".to_string(),
                json!({"assetId": id, "posX": x, "posY": y, "factionId": 1,
                       "type": {"_": "AssetTypeModule", "typeValue": kind}}),
            )
        };
        vec![
            a(151000111, 2000, 2000, 46),
            a(151000112, 3080, 2000, 48),
            a(151000113, 2000, 920, 53),
            a(151000114, 920, 2000, 50),
            a(151000115, 1999, 3080, 34),
        ]
    }

    #[test]
    fn an_object_counts_once_when_the_ship_arrives() {
        let mut assets = StationAssets::build(&entry(), Some(1), Some(1));
        assets.check(2000.0, 2000.0, 0);
        assert_eq!(std::mem::take(&mut assets.arrived), [46]);
        assets.check(2010.0, 2000.0, 0);
        assert!(assets.arrived.is_empty());
        assets.check(3080.0, 2000.0, 0);
        assert_eq!(assets.arrived, [48]);
        assert_eq!(
            assets.near_tip(3080.0, 2000.0, "ttip_hangar"),
            Some(151000112)
        );
        assert_eq!(assets.near_tip(3080.0, 2000.0, "ttip_ore_trade"), None);
    }

    #[test]
    fn the_first_check_announces_every_station_object() {
        let entry = entry();
        let mut assets = StationAssets::build(&entry, Some(1), Some(1));
        let msgs = assets.check(2000.0, 2000.0, 0);
        let names: Vec<&str> = msgs.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "MapAssetActionAvailableCommand",
                "MapAssetActionAvailableCommand",
                "MapAssetActionAvailableCommand",
                "MapAssetActionAvailableCommand",
            ]
        );
        assert_eq!(msgs[0].1["mapAssetId"].as_i64(), Some(151000111));
        assert_eq!(msgs[0].1["state"].as_i64(), Some(0));
        assert_eq!(msgs[1].1["state"].as_i64(), Some(1));
    }
}
