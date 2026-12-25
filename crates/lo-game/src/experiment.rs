//! Plutus' Experiments (`plutus_experiments.py`): a beacon tower comes near the pilot; the damage it takes chooses an alien, the damage
//! the alien takes chooses its box. The rules; the encounter itself is `lo-net::experiment`.

use crate::event_calendar::EventCalendar;
use crate::map_links::MapLinks;
use crate::shop::Shop;
use lo_core::settings::{Settings, truthy};
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};

type Msg = crate::bundles::Msg;

/// The types of the aliens the tower calls.
const PREFIX: &str = "experiment_";
pub const BEACON: &str = "experiment_beacon";

pub struct Experiment {
    pub d: Value,
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

/// The type of the risk's alien.
pub fn type_name(risk: &str, i: usize) -> String {
    format!("{PREFIX}{risk}_{i}")
}

impl Experiment {
    pub fn load(data: &GameData) -> Result<Experiment, String> {
        let all = data.raw("event_gates.json");
        let all = all.map_err(|e| format!("event_gates.json: {e}"))?;
        Ok(Experiment {
            d: all["experiment"].clone(),
        })
    }

    pub fn register(&self, types: &mut Map<String, Value>) {
        let mut tower = self.d["beacon"].clone();
        if let Some(t) = tower.as_object_mut() {
            t.shift_remove("type");
            t.insert("unbreakable".into(), json!(true));
        }
        types.insert(BEACON.to_string(), tower);
        for (risk, r) in self.d["risks"].as_object().into_iter().flatten() {
            for (i, a) in list(&r["alien_spawns"]).iter().enumerate() {
                types.insert(type_name(risk, i), crate::event_gates::kind(a, None, true));
            }
        }
    }

    pub fn risk(&self, risk: &str) -> &Value {
        &self.d["risks"][risk]
    }

    /// The calendar's own event if it has one, else the Gauntlet of Plutus.
    pub fn active(&self, cal: &EventCalendar, now: f64) -> bool {
        let own = "plutus_experiment";
        let shared = self.d["event"].as_str().unwrap_or("plutus");
        let event = if cal.event(own).is_some() {
            own
        } else {
            shared
        };
        cal.is_active(event, now)
    }

    /// The risk of this map: the pilot's own X-1 and X-5, 4-4.
    pub fn risk_of(&self, links: &MapLinks, map_id: i64, faction: Option<i64>) -> Option<&str> {
        let mut all = self.d["risks"].as_object()?.iter();
        let here = |want: &str| {
            if want == "4-4" {
                links.name(map_id) == want
            } else {
                links.map_class(map_id) == want && links.company(map_id) == faction
            }
        };
        all.find(|(_, r)| here(r["map_class"].as_str().unwrap_or("")))
            .map(|(k, _)| k.as_str())
    }

    /// The box for this much damage: none under the lowest bound.
    pub fn tier(&self, risk: &str, dealt: i64) -> Option<&Value> {
        let mut boxes = list(&self.risk(risk)["boxes"]).iter();
        boxes.rfind(|t| dealt >= int(&t["from_"]))
    }

    /// The alien for this much damage to the tower: the strongest whose threshold is passed.
    pub fn stage(&self, risk: &str, dealt: i64) -> usize {
        let all = list(&self.risk(risk)["alien_spawns"]);
        all.iter()
            .rposition(|a| int(&a["threshold"]) <= dealt)
            .unwrap_or(0)
    }

    /// The risk of an alien the tower called.
    pub fn called_by<'a>(&self, tip: &'a str) -> Option<&'a str> {
        if tip == BEACON {
            return None;
        }
        Some(tip.strip_prefix(PREFIX)?.rsplit_once('_')?.0)
    }

    pub fn cooldown_left(&self, p: &Profile, settings: &Settings, risk: &str, now: f64) -> f64 {
        if settings.switch("no_entry_limit") {
            return 0.0;
        }
        let last = p.d["plutus_experiment"]["last"][risk].as_f64();
        let wait = self.risk(risk)["cooldown_sec"].as_f64().unwrap_or(0.0);
        (last.unwrap_or(0.0) + wait - now).max(0.0)
    }

    pub fn cooldown_msg(left: f64) -> Msg {
        let (key, name, n) = if left >= 60.0 {
            ("min", "MINUTES", left / 60.0)
        } else {
            ("sec", "SECONDS", left)
        };
        let n = (n.ceil() as i64).to_string();
        let key = format!("msg_npc_spawning_beacon_cd_{key}");
        Shop::screen_key(&key, false, &[(name, &n)])
    }

    fn state<'a>(&self, p: &'a mut Profile) -> &'a mut Value {
        if !p.d["plutus_experiment"].is_object() {
            p.d["plutus_experiment"] = json!({"last": {}, "pp": 0, "claimed": []});
        }
        &mut p.d["plutus_experiment"]
    }

    /// A tower came: the cooldown runs, whether it is shot at or not.
    pub fn started(&self, p: &mut Profile, risk: &str, now: f64) {
        self.state(p)["last"][risk] = json!(now);
        p.mark_dirty();
    }

    /// `add_points`: -> the new total and the rows reached for the first time.
    pub fn add_points(&self, p: &mut Profile, n: i64) -> (i64, Vec<&Value>) {
        let st = self.state(p);
        let total = int(&st["pp"]) + n;
        st["pp"] = json!(total);
        let mut due = Vec::new();
        for r in list(&self.d["point_exchange"]) {
            let given = list(&st["claimed"]).contains(&r["points"]);
            if total >= int(&r["points"]) && !given {
                due.push(r);
            }
        }
        if let Some(c) = st["claimed"].as_array_mut() {
            c.extend(due.iter().map(|r| r["points"].clone()));
        }
        p.mark_dirty();
        (total, due)
    }

    /// Whether the data has the event at all.
    pub fn exists(&self) -> bool {
        truthy(&self.d)
    }
}
