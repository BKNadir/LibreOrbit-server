//! Event systems outside their events or without their state: Galactic Trek's search window and the urgent mission's
//! acceptance are silent, a ship warp to a ship that is not a favourite is refused, and the N.O.V.A. roster and the
//! Hyperforge list answer their empty data.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};

pub struct EventSystems {
    /// `new_systems.json`'s `nova.chip` (the N.O.V.A. resource).
    chip: String,
    /// `particle.json`'s drives and lenses (the items the lock request works on).
    drives: Vec<String>,
}

impl EventSystems {
    pub fn load(data: &GameData) -> Result<EventSystems, String> {
        let d = data
            .raw("new_systems.json")
            .map_err(|e| format!("new_systems.json: {e}"))?;
        let particle = data.raw("particle.json").unwrap_or(Value::Null);
        let mut drives: Vec<String> = particle["drives"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, _)| k.clone())
            .collect();
        drives.extend(
            particle["lenses"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, _)| k.clone()),
        );
        Ok(EventSystems {
            chip: d["nova"]["chip"]
                .as_str()
                .unwrap_or("resource_collectable_evocation-chip")
                .to_string(),
            drives,
        })
    }

    pub fn handles(name: &str) -> bool {
        matches!(
            name,
            "SpaceSearchRequest" | "DiminishingQuestAcceptQuestRequest"
        )
    }

    /// The ships a warp can target (`ship_warp.ships`): the inactive favourites.
    pub fn warp_ships(p: &Profile) -> Vec<String> {
        let active =
            p.d.get("active_ship")
                .and_then(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .or_else(|| v.as_i64().map(|i| i.to_string()))
                })
                .unwrap_or_default();
        let mut out: Vec<String> = p
            .d
            .get("ships")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(sid, s)| {
                sid.as_str() != active && s.get("favorite").is_some_and(lo_core::settings::truthy)
            })
            .map(|(sid, _)| sid.clone())
            .collect();
        out.sort_by_key(|s| s.parse::<i64>().unwrap_or(0));
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &self,
        name: &str,
        f: &Value,
        p: &mut Profile,
        cal: &EventCalendar,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        match name {
            // outside the event the window answers nothing (`galaxy_trek.handle`)
            "SpaceSearchRequest" => {
                if cal.is_active("galaxy_trek", now) {
                    return None;
                }
                Some(Vec::new())
            }
            // without a pending urgent mission the acceptance answers nothing (`urgent_quests.handle`)
            "DiminishingQuestAcceptQuestRequest" => {
                let pending =
                    p.d.get("urgent_quest")
                        .and_then(|q| q.get("quest"))
                        .is_some_and(|q| !q.is_null());
                if pending {
                    return None;
                }
                Some(Vec::new())
            }
            "CaptainActionRequest" => {
                match f.get("command").and_then(Value::as_str).unwrap_or("") {
                    "getRosterList" => {
                        let roster: Vec<Value> =
                            p.d.get("nova")
                                .and_then(|n| n.get("roster"))
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                        Some(vec![(
                            "CaptainRosterListCommand".to_string(),
                            json!({"captainList": roster}),
                        )])
                    }
                    "getResources" => Some(vec![(
                        "CaptainGetResourcesBackCommand".to_string(),
                        json!({"amount": p.resource(&self.chip) as i64, "lootId": self.chip}),
                    )]),
                    _ => None,
                }
            }
            "QuantumFluidCoreRequest" => {
                let iid = f
                    .get("ItemId")
                    .or_else(|| f.get("itemId"))
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        other => other.as_i64().map(|i| i.to_string()).unwrap_or_default(),
                    })
                    .unwrap_or_default();
                let known = p.d.get("items").and_then(|i| i.get(&iid)).is_some()
                    && p.d.get("qfc").and_then(|q| q.get(&iid)).is_some();
                if known {
                    return None;
                }
                log(&format!("   Hyperforge: no such QFC ({iid})"));
                Some(vec![(
                    "QuantumFluidCoreDataListCommand".to_string(),
                    json!({"allModules": []}),
                )])
            }
            // a drive or lens in the inventory needs its own record and attributes (particle.py): not ported
            "LockAttributeItemRerollRequest" => {
                let has_drive =
                    p.d.get("items")
                        .and_then(Value::as_object)
                        .into_iter()
                        .flatten()
                        .any(|(_, l)| {
                            l.as_str()
                                .is_some_and(|l| self.drives.iter().any(|d| d == l))
                        });
                if has_drive {
                    return None;
                }
                let iid = f
                    .get("targetItemId")
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        other => other.as_i64().map(|i| i.to_string()).unwrap_or_default(),
                    })
                    .unwrap_or_default();
                let loot =
                    p.d.get("items")
                        .and_then(|i| i.get(&iid))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| "None".to_string());
                log(&format!("   Singularity Drive re-roll: {loot} failed"));
                Some(vec![
                    (
                        "LockAttributeItemRerollCommand".to_string(),
                        json!({"result": false}),
                    ),
                    (
                        "LockAttributeItemListCommand".to_string(),
                        json!({"remove": false, "moduleList": []}),
                    ),
                ])
            }
            _ => None,
        }
    }
}
