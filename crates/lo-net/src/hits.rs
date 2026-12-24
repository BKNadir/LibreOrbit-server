//! The damage numbers a client is shown: only its own ship's and its target's, one number a second (`world.hit_shown`, `merge_hits`), and the
//! looks switched off before a ship goes (`drop_looks`).
use crate::Msg;
use serde_json::{Value, json};
use std::collections::HashMap;

const WINDOW: f64 = 1.0;
/// A miss on the pilot's own ship is pink, like the damage it takes.
const OWN_MISS: i64 = 1;

#[derive(Default)]
pub(crate) struct Hits {
    until: HashMap<i64, f64>,
    waiting: HashMap<i64, Value>,
    /// The looks each ship has on in the client.
    looks: HashMap<i64, Vec<Value>>,
}

fn int(f: &Value, k: &str) -> i64 {
    f[k].as_i64().unwrap_or(0)
}

const LOOK: &str = "VisualModifierCommand";

fn same_look(a: &Value, b: &Value) -> bool {
    let keys = ["userId", "modifier", "attribute", "additionalAttribute"];
    keys.iter().all(|k| a[*k] == b[*k])
}

impl Hits {
    /// Another map: the client has dropped every ship.
    pub fn new_map(&mut self) {
        self.looks.clear();
    }

    /// `drop_looks`: the client keeps a look still on when its ship is removed, and shows it on another ship later.
    fn drop_looks(&mut self, msgs: Vec<Msg>) -> Vec<Msg> {
        let mut out = Vec::new();
        for (name, f) in msgs {
            let id = int(&f, "userId");
            let gone = match name.as_str() {
                LOOK => {
                    let on = self.looks.entry(id).or_default();
                    on.retain(|v| !same_look(v, &f));
                    if f["activated"] == true {
                        on.push(f.clone());
                    }
                    Vec::new()
                }
                "ShipCreateCommand" => {
                    let new = f["modifier"].as_array().into_iter().flatten();
                    let new: Vec<Value> = new.filter(|v| v["activated"] == true).cloned().collect();
                    let mut old = self.looks.insert(id, new.clone()).unwrap_or_default();
                    old.retain(|v| !new.iter().any(|n| same_look(n, v)));
                    old
                }
                "ShipRemoveCommand" => self.looks.remove(&id).unwrap_or_default(),
                _ => Vec::new(),
            };
            for mut v in gone {
                if let Some(v) = v.as_object_mut() {
                    v.shift_remove("_");
                }
                v["activated"] = json!(false);
                out.push((LOOK.to_string(), v));
            }
            out.push((name, f));
        }
        out
    }

    /// The messages that go now; the hits within the window wait for `flush`.
    pub fn pass(
        &mut self,
        msgs: Vec<Msg>,
        me: i64,
        pet: i64,
        target: Option<i64>,
        now: f64,
    ) -> Vec<Msg> {
        let shown = |id: i64| id == 0 || id == me || id == pet || target == Some(id);
        let mut out = Vec::new();
        for (name, mut f) in self.drop_looks(msgs) {
            if name == "AttackMissedCommand" {
                let id = int(&f, "targetUserId");
                if !shown(id) {
                    continue;
                }
                if id == me && int(&f, "skillColorId") == 0 {
                    f["skillColorId"] = json!(OWN_MISS);
                }
            }
            if name != "AttackHitCommand" {
                out.push((name, f));
                continue;
            }
            let id = int(&f, "victimId");
            if !shown(id) {
                continue;
            }
            if id != me && target != Some(id) {
                out.push((name, f));
                continue;
            }
            let old = self.waiting.remove(&id);
            if let Some(old) = &old {
                f["damage"] = json!(int(old, "damage") + int(&f, "damage"));
            }
            let dead = int(&f, "victimHitpoints") <= 0;
            let quiet = now >= self.until.get(&id).copied().unwrap_or(0.0);
            if dead || (old.is_none() && quiet) {
                if dead && id != me {
                    self.until.remove(&id);
                } else {
                    self.until.insert(id, now + WINDOW);
                }
                out.push((name, f));
            } else {
                self.waiting.insert(id, f);
            }
        }
        out
    }

    /// The sums whose window is over.
    pub fn flush(&mut self, now: f64) -> Vec<Msg> {
        let over = |id: &i64| now >= self.until.get(id).copied().unwrap_or(0.0);
        let due: Vec<i64> = self.waiting.keys().copied().filter(over).collect();
        let mut out = Vec::new();
        for id in due {
            self.until.insert(id, now + WINDOW);
            if let Some(f) = self.waiting.remove(&id) {
                out.push(("AttackHitCommand".to_string(), f));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(victim: i64, damage: i64, hp: i64) -> Msg {
        (
            "AttackHitCommand".to_string(),
            json!({"victimId": victim, "damage": damage, "victimHitpoints": hp}),
        )
    }

    #[test]
    fn hits_within_a_second_go_as_one_number() {
        let mut h = Hits::default();
        assert_eq!(h.pass(vec![hit(5, 10, 90)], 1, 0, Some(5), 0.0).len(), 1);
        assert!(h.pass(vec![hit(5, 20, 70)], 1, 0, Some(5), 0.2).is_empty());
        assert!(h.pass(vec![hit(5, 30, 40)], 1, 0, Some(5), 0.4).is_empty());
        assert!(h.flush(0.9).is_empty());
        assert_eq!(h.flush(1.0), vec![hit(5, 50, 40)]);
        // the hit that destroys the ship brings what was waiting
        assert!(h.pass(vec![hit(5, 5, 35)], 1, 0, Some(5), 1.5).is_empty());
        let last = h.pass(vec![hit(5, 35, 0)], 1, 0, Some(5), 1.6);
        assert_eq!(last, vec![hit(5, 40, 0)]);
        assert!(h.flush(9.0).is_empty());
    }

    #[test]
    fn a_ship_goes_with_its_looks_off() {
        let mut h = Hits::default();
        let look = |on: bool| {
            let f = json!({"userId": 5, "modifier": 57, "attribute": 0, "additionalAttribute": "900", "activated": on});
            (LOOK.to_string(), f)
        };
        let gone = || ("ShipRemoveCommand".to_string(), json!({"userId": 5}));
        h.pass(vec![look(true)], 1, 0, None, 0.0);
        let out = h.pass(vec![gone()], 1, 0, None, 1.0);
        assert_eq!(out, vec![look(false), gone()]);
        assert_eq!(h.pass(vec![gone()], 1, 0, None, 2.0), vec![gone()]);
        h.pass(vec![look(true), look(false)], 1, 0, None, 3.0);
        assert_eq!(h.pass(vec![gone()], 1, 0, None, 4.0), vec![gone()]);
    }

    #[test]
    fn a_ship_that_is_not_the_target_shows_nothing() {
        let mut h = Hits::default();
        assert!(h.pass(vec![hit(6, 10, 90)], 1, 0, Some(5), 0.0).is_empty());
        let miss = |id: i64, color: i64| {
            let f = json!({"targetUserId": id, "skillColorId": color});
            vec![("AttackMissedCommand".to_string(), f)]
        };
        assert!(h.pass(miss(6, 0), 1, 0, None, 0.0).is_empty());
        assert_eq!(h.pass(miss(1, 0), 1, 0, None, 0.0), miss(1, 1));
        assert_eq!(h.pass(miss(1, 3), 1, 0, None, 0.0), miss(1, 3));
    }
}
