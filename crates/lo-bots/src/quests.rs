//! The quests a bot can do (`bot/goals/quest.py`): aliens or pilots to destroy, maps to visit, Palladium to collect. The goal that chases
//! them is in `goals`.

use crate::bot::{Bot, Gain};
use crate::catalog::{Catalog, home, roamed};
use crate::gear::list;
use crate::palladium::{FIELDS, LOOT};
use crate::personality::Emotion;
use lo_game::map_links::MapLinks;
use lo_game::quest::QuestData;
use lo_save::truthy;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestKind {
    Aliens,
    Pilots,
    Visit,
    Home,
    Collect,
}

/// The condition types of a quest.
const ON_MAP: i64 = 77;
const COORDINATES: i64 = 11;

impl QuestKind {
    fn of(kind: i64) -> Option<QuestKind> {
        Some(match kind {
            6 => QuestKind::Aliens,
            28 => QuestKind::Pilots,
            34 => QuestKind::Visit,
            62 => QuestKind::Home,
            67 => QuestKind::Collect,
            _ => return None,
        })
    }
}

pub(crate) struct Condition {
    id: String,
    kind: QuestKind,
    target: i64,
    matches: Vec<String>,
    /// Where it counts, for each company; empty: everywhere.
    maps: [Vec<i64>; 3],
}

pub(crate) struct Quest {
    pub name: Value,
    pub level: i64,
    previous: Vec<i64>,
    ordered: bool,
    conditions: Vec<Condition>,
    rewards: Vec<(String, i64)>,
}

/// The next thing to do for its quest.
#[derive(Clone, Debug, PartialEq)]
pub struct Objective {
    pub condition: String,
    pub kind: QuestKind,
    /// The aliens' types.
    pub types: Vec<String>,
    pub maps: Vec<i64>,
}

pub(crate) struct QuestBook {
    pub quests: BTreeMap<i64, Quest>,
    /// The client's number of an alien -> its types.
    types: HashMap<String, Vec<String>>,
}

fn texts(v: &Value) -> Vec<String> {
    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    list(v).iter().map(text).collect()
}

fn condition(c: &Value, data: &QuestData, links: &MapLinks) -> Option<Condition> {
    let kind = QuestKind::of(c["type"].as_i64()?)?;
    let matches = texts(&c["matches"]);
    if kind == QuestKind::Collect && (matches.is_empty() || matches.iter().any(|m| m != LOOT)) {
        return None;
    }
    let under = list(&c["subConditions"]);
    // "Visit 10700/6700 on 5-3": entering the map is enough.
    let fits =
        |s: &Value| s["type"] == ON_MAP || kind == QuestKind::Visit && s["type"] == COORDINATES;
    if !under.iter().all(fits) {
        return None;
    }
    let on_map = under.iter().filter(|s| s["type"] == ON_MAP);
    let named = match kind {
        QuestKind::Visit => matches.clone(),
        _ => on_map.flat_map(|s| texts(&s["matches"])).collect(),
    };
    let maps = |company: i64| -> Vec<i64> {
        if kind == QuestKind::Home {
            return vec![home(company)];
        }
        let all = named
            .iter()
            .flat_map(|spec| data.maps_for(links, spec.trim_start_matches('@'), company));
        all.filter_map(|m| m.as_i64())
            .filter(|m| roamed(*m))
            .collect()
    };
    Some(Condition {
        id: c["id"].to_string(),
        kind,
        target: c["targetValue"].as_i64().unwrap_or(1),
        maps: [maps(1), maps(2), maps(3)],
        matches,
    })
}

impl QuestBook {
    pub fn load(data: &QuestData, links: &MapLinks, npc: &Value) -> QuestBook {
        let mut types: HashMap<String, Vec<String>> = HashMap::new();
        for (tip, t) in npc["types"].as_object().into_iter().flatten() {
            let id = match &t["npc_id"] {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            types.entry(id).or_default().push(tip.clone());
        }
        let quest = |q: &Value| -> Option<Quest> {
            if q["kinds"] != json!([2]) || truthy(&q["duration_sec"]) {
                return None;
            }
            let parts = list(&q["root"]["modifier"]).iter();
            let conditions: Option<Vec<Condition>> = parts
                .map(|e| condition(&e["condition"], data, links))
                .collect();
            let level = q["level"].as_i64().unwrap_or(0);
            let rewards: Vec<(String, i64)> = list(&q["rewards"])
                .iter()
                .map(|r| {
                    (
                        r[0].as_str().unwrap_or_default().to_string(),
                        crate::number(&r[1]) as i64,
                    )
                })
                .collect();
            // The welcome packages: a bot starts from nothing like everyone.
            let package = rewards.iter().any(|(l, n)| {
                l.starts_with("ship_") || l == "currency_uridium" && *n >= 10000 && level < 10
            });
            Some(Quest {
                name: q["name"].clone(),
                level,
                previous: list(&q["previous"])
                    .iter()
                    .filter_map(Value::as_i64)
                    .collect(),
                ordered: truthy(&q["root"]["ordered"]),
                conditions: conditions.filter(|c| !c.is_empty() && !package)?,
                rewards,
            })
        };
        QuestBook {
            quests: data
                .quests
                .iter()
                .filter_map(|(id, q)| Some((*id, quest(q)?)))
                .collect(),
            types,
        }
    }
}

impl Catalog {
    /// The types behind the client's number of an alien.
    fn numbered(&self, id: &str) -> &[String] {
        self.quests.types.get(id).map_or(&[], Vec::as_slice)
    }
}

impl Bot {
    fn quest_id(&self) -> Option<i64> {
        self.k["quest"]["id"].as_i64()
    }

    fn quest_progress(&self, condition: &str) -> i64 {
        self.k["quest"]["conditions"][condition]
            .as_i64()
            .unwrap_or(0)
    }

    /// The quests it can take, those nearest to its level first.
    pub fn open_quests(&self) -> Vec<i64> {
        let done: std::collections::HashSet<i64> = list(&self.k["done"])
            .iter()
            .filter_map(Value::as_i64)
            .collect();
        let book = &self.catalog().quests.quests;
        let level = self.level();
        let mut out: Vec<(i64, i64)> = book
            .iter()
            .filter(|(id, q)| {
                let put_off = self.k["deferred"][id.to_string()].as_i64().unwrap_or(0);
                !done.contains(id)
                    && put_off < level
                    && q.level <= level
                    && q.previous
                        .iter()
                        .all(|p| done.contains(p) || !book.contains_key(p))
            })
            .map(|(id, q)| (-q.level, *id))
            .collect();
        out.sort_unstable();
        out.into_iter().map(|q| q.1).collect()
    }

    pub fn next_objective(&mut self) -> Option<Objective> {
        let id = self.quest_id()?;
        let catalog = self.pack.catalog.clone();
        let Some(q) = catalog.quests.quests.get(&id) else {
            self.k["quest"] = Value::Null;
            return None;
        };
        let (company, level) = (self.company(), self.level());
        let mut left = q.conditions.iter();
        let c = left.find(|c| self.quest_progress(&c.id) < c.target)?;
        let mut maps = c.maps[(company - 1).clamp(0, 2) as usize].clone();
        let types: Vec<String> = match c.kind {
            QuestKind::Aliens => {
                let all = c.matches.iter().flat_map(|m| catalog.numbered(m));
                all.cloned().collect()
            }
            _ => Vec::new(),
        };
        let enters = |m: &i64| catalog.can_enter(*m, company, level);
        if maps.is_empty() && c.kind == QuestKind::Collect {
            maps = FIELDS.iter().map(|f| f.0).collect();
        } else if maps.is_empty() && c.kind == QuestKind::Aliens {
            let lives = |m: &i64| {
                let mut all = catalog.map_aliens(*m).iter();
                all.any(|(a, _)| types.contains(&a.tip))
            };
            maps = crate::catalog::maps()
                .filter(enters)
                .filter(lives)
                .collect();
            // Its company's maps, or else nobody's.
            for owner in [Some(company), None] {
                let own: Vec<i64> = maps
                    .iter()
                    .copied()
                    .filter(|m| catalog.links.company(*m) == owner)
                    .collect();
                if !own.is_empty() {
                    maps = own;
                    break;
                }
            }
        }
        maps.retain(enters);
        Some(Objective {
            condition: c.id.clone(),
            kind: c.kind,
            types,
            maps,
        })
    }

    /// Something that counts for a quest: `what` is the alien's number or the item -> is the quest done?
    pub fn advance_quest(&mut self, kind: QuestKind, n: i64, what: Option<&str>) -> bool {
        let Some(id) = self.quest_id() else {
            return false;
        };
        let catalog = self.pack.catalog.clone();
        let Some(q) = catalog.quests.quests.get(&id) else {
            return false;
        };
        let (map, company) = (self.map(), (self.company() - 1).clamp(0, 2) as usize);
        for c in &q.conditions {
            let has = self.quest_progress(&c.id);
            if has >= c.target {
                continue;
            }
            if c.kind != kind {
                if q.ordered {
                    break;
                }
                continue;
            }
            let named = |w: &str| c.matches.iter().any(|m| m == w);
            let fits = match kind {
                QuestKind::Aliens => what.is_none_or(named),
                QuestKind::Collect => what.is_some_and(named),
                _ => true,
            };
            let maps = &c.maps[company];
            if !fits || !maps.is_empty() && !maps.contains(&map) {
                continue;
            }
            self.k["quest"]["conditions"][&c.id] = json!((has + n).min(c.target));
            if q.ordered {
                break;
            }
        }
        let mut all = q.conditions.iter();
        let done = all.all(|c| self.quest_progress(&c.id) >= c.target);
        if done {
            self.finish_quest(id, q);
        }
        done
    }

    fn finish_quest(&mut self, id: i64, q: &Quest) {
        let mut g = Gain::default();
        for (loot, n) in &q.rewards {
            let v = *n as f64;
            match loot.as_str() {
                "currency_credits" => g.credits += v,
                "currency_experience" => g.ep += v,
                "currency_uridium" => g.uridium += v,
                "currency_honour" => g.honor += v,
                _ => {
                    self.add_item(loot, *n);
                }
            }
        }
        self.reward(Some("quest"), self.speed(), g);
        if let Some(done) = self.k["done"].as_array_mut() {
            done.push(json!(id));
        }
        self.k["quest"] = Value::Null;
        self.count("quest", 1);
        self.mood.push(Emotion::Morale, 0.15);
        self.mood.push(Emotion::Boredom, -0.2);
        self.event("quest_done", json!({"name": q.name}));
    }

    /// Aliens it destroyed.
    pub fn aliens_destroyed(&mut self, tip: &str, n: i64) {
        let id = &self.catalog().npc["types"][tip]["npc_id"];
        let id = match id {
            Value::Null => return,
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        self.advance_quest(QuestKind::Aliens, n, Some(&id));
    }
}
