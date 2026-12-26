//! Capture the Beacon (`capture_beacon.py`): the two enemy beacons at rest on each company's X-2, the pilot carrying
//! one of their colour to the matching zone on their own X-2, the hourly scores.
//!
//! Not ported yet: the carrier's slow effect (status effects), the enemy bots' raids (`bot/tactics.py`) and the cloak
//! reveal (abilities/items). The rest follows the fork, including the hourly simulated deliveries.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use lo_core::pyrandom::Random;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub const EVENT: &str = "capture_the_beacon";
const COMPANIES: [i64; 3] = [1, 2, 3];
/// `world.COLLECT_WAIT_SEC`: a clicked beacon is taken if the ship arrives within this many seconds.
const COLLECT_WAIT_SEC: f64 = 8.0;

fn i(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

/// The event's data (`extra_events.json`'s `capture_the_beacon`).
pub struct CtbData {
    d: Value,
}

impl CtbData {
    pub fn load(data: &GameData) -> Result<CtbData, String> {
        let d = data
            .raw("extra_events.json")
            .map_err(|e| format!("extra_events.json: {e}"))?
            .get("capture_the_beacon")
            .cloned()
            .unwrap_or(Value::Null);
        Ok(CtbData { d })
    }

    pub fn active(&self, cal: &EventCalendar, now: f64) -> bool {
        !self.d.is_null() && cal.is_active(EVENT, now)
    }

    /// `beacon(home, thief)`: 1xy, x the company whose X-2 it rests in, y the company that steals it.
    pub fn beacon(home: i64, thief: i64) -> i64 {
        100 + 10 * home + thief
    }

    pub fn parts(b: i64) -> (i64, i64) {
        ((b / 10) % 10, b % 10)
    }

    /// `X2`: company -> its X-2 map.
    pub fn x2(company: i64) -> Option<i64> {
        match company {
            1 => Some(2),
            2 => Some(6),
            3 => Some(10),
            _ => None,
        }
    }

    fn owner(&self, map_id: i64) -> Option<i64> {
        COMPANIES.into_iter().find(|c| Self::x2(*c) == Some(map_id))
    }

    pub fn zone(&self, b: i64) -> (f64, f64) {
        let (home, thief) = Self::parts(b);
        let z = self.d["zones"][home.to_string()][thief.to_string()]
            .as_array()
            .cloned()
            .unwrap_or_default();
        (
            z.first().map(f).unwrap_or(0.0),
            z.get(1).map(f).unwrap_or(0.0),
        )
    }

    pub fn hash(b: i64) -> String {
        format!("CTB-{b}")
    }

    pub fn min_level(&self) -> i64 {
        i(&self.d["min_level"])
    }

    pub fn zone_radius(&self) -> f64 {
        f(&self.d["zone_radius"])
    }

    /// How long until the first raid on a player's X-2, and between two of them.
    pub fn raid_sec(&self, first: bool) -> (f64, f64) {
        let every = &self.d[if first { "raid_first_sec" } else { "raid_sec" }];
        let v = |i: usize| every[i].as_f64().unwrap_or(0.0);
        (v(0), v(1))
    }

    /// How long a raid lasts at most.
    pub fn raid_max_sec(&self) -> f64 {
        self.d["raid_max_sec"].as_f64().unwrap_or(0.0)
    }

    pub fn carrier_slow(&self) -> f64 {
        f(&self.d["carrier_slow"])
    }

    fn sim_sec(&self) -> (f64, f64) {
        self.d["sim_sec"]
            .as_array()
            .filter(|a| a.len() >= 2)
            .map(|a| (a[0].as_f64().unwrap_or(0.0), a[1].as_f64().unwrap_or(0.0)))
            .unwrap_or((300.0, 900.0))
    }

    /// `state`: ensures this hour's scores and the next simulated delivery.
    fn ensure(&self, p: &mut Profile, rng: &mut Random, now: f64) {
        let cur = format!("{}", (now / 3600.0) as i64);
        let Some(d) = p.d.as_object_mut() else {
            return;
        };
        let st = d
            .entry("ctb")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("ctb state");
        if st.get("slot").and_then(Value::as_str) == Some(cur.as_str()) {
            return;
        }
        let sc = st.get("scores").cloned().unwrap_or_else(|| json!({}));
        if sc.as_object().is_some_and(|o| !o.is_empty()) {
            let mut top = 0;
            let mut leaders = Vec::new();
            for c in COMPANIES {
                let v = i(sc.get(c.to_string()).unwrap_or(&Value::Null));
                if v > top {
                    top = v;
                    leaders = vec![c];
                } else if v == top && v > 0 {
                    leaders.push(c);
                }
            }
            let winner = if top > 0 && leaders.len() == 1 {
                leaders[0]
            } else {
                0
            };
            st.insert("winner".into(), json!(winner));
            st.insert(
                "prize_until".into(),
                json!(((now / 3600.0).floor() as i64 + 1) * 3600),
            );
        }
        st.insert("slot".into(), json!(cur));
        st.insert("scores".into(), json!({"1": 0, "2": 0, "3": 0}));
        let (lo, hi) = self.sim_sec();
        st.insert("sim_next".into(), json!(now + rng.uniform(lo, hi)));
        p.mark_dirty();
    }

    fn score_value(&self, p: &Profile) -> Value {
        let sc = p.d.get("ctb").and_then(|s| s.get("scores"));
        let get = |k: &str| sc.and_then(|s| s.get(k)).map(i).unwrap_or(0);
        json!({"score_MMO": get("1"), "score_EIC": get("2"), "score_VRU": get("3")})
    }

    pub fn score_cmd(&self, p: &mut Profile, rng: &mut Random, now: f64) -> Msg {
        self.ensure(p, rng, now);
        ("CTBScoreUpdateCommand".to_string(), self.score_value(p))
    }

    fn bump(&self, p: &mut Profile, company: i64) {
        if let Some(sc) =
            p.d.get_mut("ctb")
                .and_then(|s| s.get_mut("scores"))
                .and_then(Value::as_object_mut)
        {
            let k = company.to_string();
            let v = i(sc.get(&k).unwrap_or(&Value::Null));
            sc.insert(k, json!(v + 1));
        }
        p.mark_dirty();
    }
}

/// One session's Capture the Beacon state.
#[derive(Debug, Default)]
pub struct Ctb {
    pub carrying: Option<i64>,
    /// beacon -> the map it is on (0: at home).
    pub where_: BTreeMap<i64, i64>,
    /// The beacons at rest the client of the current map holds.
    pub shown: BTreeSet<i64>,
    /// A beacon clicked while the ship was still on its way: (beacon, until).
    pub wish: Option<(i64, f64)>,
    /// The present map's client knows the beacon places (`setup`).
    ready: bool,
}

impl Ctb {
    pub fn new() -> Ctb {
        Ctb::default()
    }

    fn positions(&self) -> Vec<Msg> {
        let mut out = Vec::new();
        for h in COMPANIES {
            for t in COMPANIES {
                if h == t {
                    continue;
                }
                let b = CtbData::beacon(h, t);
                out.push((
                    "CTBBeaconPositionCommand".to_string(),
                    json!({"beaconId": b, "mapId": self.where_.get(&b).copied().unwrap_or(0)}),
                ));
            }
        }
        out
    }

    /// `login_msgs`: the hour's score and the six beacons' positions (the ready bundle).
    pub fn login_msgs(
        &self,
        data: &CtbData,
        active: bool,
        p: &mut Profile,
        rng: &mut Random,
        now: f64,
    ) -> Vec<Msg> {
        if !active {
            return Vec::new();
        }
        let mut out = vec![data.score_cmd(p, rng, now)];
        out.extend(self.positions());
        out
    }

    fn zone_msgs(&self, data: &CtbData, map_id: i64) -> Vec<Msg> {
        let Some(owner) = data.owner(map_id) else {
            return Vec::new();
        };
        COMPANIES
            .into_iter()
            .filter(|t| *t != owner)
            .map(|t| {
                let b = CtbData::beacon(owner, t);
                let (x, y) = data.zone(b);
                (
                    "CTBSetHomeZonesCommand".to_string(),
                    json!({"beaconId": b, "x": x, "y": y}),
                )
            })
            .collect()
    }

    /// `beacon_msgs`: the beacons at rest this map's client should hold (added, removed, brought back).
    fn beacon_msgs(&mut self, data: &CtbData, active: bool, map_id: i64) -> Vec<Msg> {
        let want: BTreeSet<i64> = match (active, data.owner(map_id)) {
            (true, Some(owner)) => COMPANIES
                .into_iter()
                .filter(|t| *t != owner)
                .map(|t| CtbData::beacon(owner, t))
                .filter(|b| self.where_.get(b).copied().unwrap_or(0) == 0)
                .collect(),
            _ => BTreeSet::new(),
        };
        let mut msgs = Vec::new();
        for b in want.difference(&self.shown) {
            let (x, y) = data.zone(*b);
            msgs.push((
                "AddBeaconCommand".to_string(),
                json!({"hash": CtbData::hash(*b), "x": x, "y": y, "beaconId": b}),
            ));
        }
        for b in self.shown.difference(&want) {
            msgs.push((
                "RemoveCollectableCommand".to_string(),
                json!({"collected": self.where_.get(b).copied().unwrap_or(0) != 0,
                       "hash": CtbData::hash(*b)}),
            ));
        }
        self.shown = want;
        msgs
    }

    /// `attach`: the map's beacon zones, the score and the beacons at rest; a carried beacon goes along.
    #[allow(clippy::too_many_arguments)]
    pub fn attach(
        &mut self,
        data: &CtbData,
        active: bool,
        p: &mut Profile,
        rng: &mut Random,
        map_id: i64,
        now: f64,
    ) -> Vec<Msg> {
        self.shown.clear();
        self.wish = None;
        self.ready = active;
        if !active {
            self.carrying = None;
            return Vec::new();
        }
        let mut msgs = self.zone_msgs(data, map_id);
        if let Some(b) = self.carrying {
            self.where_.insert(b, map_id);
            msgs.push((
                "CTBBeaconPositionCommand".to_string(),
                json!({"beaconId": b, "mapId": map_id}),
            ));
        }
        msgs.push(data.score_cmd(p, rng, now));
        msgs.extend(self.beacon_msgs(data, active, map_id));
        msgs
    }

    /// `resend`: the client cleared the map (reload): zones and the beacons at rest.
    pub fn resend(&mut self, data: &CtbData, active: bool, map_id: i64) -> Vec<Msg> {
        self.shown.clear();
        let mut msgs = self.zone_msgs(data, map_id);
        msgs.extend(self.beacon_msgs(data, active, map_id));
        msgs
    }

    fn near(data: &CtbData, b: i64, x: f64, y: f64, harvest: f64) -> bool {
        let (zx, zy) = data.zone(b);
        (x - zx).hypot(y - zy) <= harvest
    }

    /// `collect`: `CollectBoxRequest` on a beacon (level, colour, not carrying, near enough or on arrival).
    #[allow(clippy::too_many_arguments)]
    pub fn collect(
        &mut self,
        data: &CtbData,
        active: bool,
        p: &mut Profile,
        map_id: i64,
        hash: &str,
        x: f64,
        y: f64,
        now: f64,
        harvest: f64,
        dead: bool,
        jumping: bool,
    ) -> Vec<Msg> {
        if !active {
            return Vec::new();
        }
        let Some(b) = self
            .shown
            .iter()
            .copied()
            .find(|b| CtbData::hash(*b) == hash)
        else {
            return Vec::new();
        };
        let company = i(p.d["pilot"].get("factionId").unwrap_or(&Value::Null));
        let level = i(p.d["pilot"].get("level").unwrap_or(&Value::Null));
        if self.carrying.is_some()
            || dead
            || jumping
            || CtbData::parts(b).1 != company
            || level < data.min_level()
        {
            return Vec::new();
        }
        if !Self::near(data, b, x, y, harvest) {
            self.wish = Some((b, now + COLLECT_WAIT_SEC));
            return Vec::new();
        }
        self.wish = None;
        let mut msgs = self.take(p, b, map_id);
        msgs.extend(self.beacon_msgs(data, active, map_id));
        msgs
    }

    /// `take`: the carrier holds the beacon; the client attaches it to its ship.
    fn take(&mut self, p: &mut Profile, b: i64, map_id: i64) -> Vec<Msg> {
        self.carrying = Some(b);
        self.where_.insert(b, map_id);
        vec![
            (
                "CTBBeaconCapturedCommand".to_string(),
                json!({"userId": p.user_id().unwrap_or(0), "beaconId": b}),
            ),
            (
                "CTBBeaconPositionCommand".to_string(),
                json!({"beaconId": b, "mapId": map_id}),
            ),
        ]
    }

    /// `drop`: the beacon goes home (death, event end, delivery).
    fn drop(&mut self, p: &mut Profile) -> Vec<Msg> {
        let uid = p.user_id().unwrap_or(0);
        let Some(b) = self.carrying.take() else {
            return Vec::new();
        };
        self.where_.insert(b, 0);
        vec![
            (
                "CTBBeaconReleasedCommand".to_string(),
                json!({"userId": uid, "beaconId": b}),
            ),
            (
                "CTBBeaconPositionCommand".to_string(),
                json!({"beaconId": b, "mapId": 0}),
            ),
        ]
    }

    /// `deliver`: the carrier reached the matching zone on its own X-2; one point for its company.
    fn deliver(&mut self, data: &CtbData, p: &mut Profile, rng: &mut Random, now: f64) -> Vec<Msg> {
        if self.carrying.is_none() {
            return Vec::new();
        }
        data.ensure(p, rng, now);
        let company = i(p.d["pilot"].get("factionId").unwrap_or(&Value::Null));
        data.bump(p, company);
        let mut msgs = self.drop(p);
        msgs.push(("CTBScoreUpdateCommand".to_string(), data.score_value(p)));
        msgs
    }

    /// `tick`: the simulated deliveries of the hour, the clicked beacon taken on arrival, the delivery in the zone,
    /// the carrier's death and an event end.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        data: &CtbData,
        active: bool,
        p: &mut Profile,
        rng: &mut Random,
        map_id: i64,
        x: f64,
        y: f64,
        now: f64,
        harvest: f64,
        dead: bool,
        jumping: bool,
        thieves: Option<[i64; 3]>,
    ) -> Vec<Msg> {
        if !active {
            let mut msgs = self.drop(p);
            if !self.shown.is_empty() {
                msgs.extend(self.beacon_msgs(data, active, map_id));
            }
            return msgs;
        }
        data.ensure(p, rng, now);
        let mut msgs = Vec::new();
        let sim_next = p.d["ctb"]
            .get("sim_next")
            .and_then(Value::as_f64)
            .unwrap_or(f64::INFINITY);
        if now >= sim_next {
            let (lo, hi) = data.sim_sec();
            if let Some(st) = p.d.get_mut("ctb").and_then(Value::as_object_mut) {
                st.insert("sim_next".into(), json!(now + rng.uniform(lo, hi)));
            }
            if let Some(c) = deliverer(thieves, rng) {
                data.bump(p, c);
                msgs.push(("CTBScoreUpdateCommand".to_string(), data.score_value(p)));
            }
        }
        if !self.ready && data.owner(map_id).is_some() {
            // the event began while the pilot is there
            self.ready = true;
            msgs.extend(self.zone_msgs(data, map_id));
            msgs.push(("CTBScoreUpdateCommand".to_string(), data.score_value(p)));
            msgs.extend(self.positions());
        }
        if dead || jumping {
            return msgs;
        }
        let company = i(p.d["pilot"].get("factionId").unwrap_or(&Value::Null));
        if self.carrying.is_none() {
            if let Some((b, until)) = self.wish {
                if now > until || !self.shown.contains(&b) {
                    self.wish = None;
                } else if Self::near(data, b, x, y, harvest) {
                    self.wish = None;
                    msgs.extend(self.collect(
                        data,
                        active,
                        p,
                        map_id,
                        &CtbData::hash(b),
                        x,
                        y,
                        now,
                        harvest,
                        dead,
                        jumping,
                    ));
                }
            }
        } else if CtbData::x2(company) == Some(map_id) {
            let b = self.carrying.unwrap_or(0);
            let (home, _) = CtbData::parts(b);
            let (zx, zy) = data.zone(CtbData::beacon(company, home));
            if (x - zx).hypot(y - zy) <= data.zone_radius() {
                msgs.extend(self.deliver(data, p, rng, now));
            }
        }
        msgs.extend(self.beacon_msgs(data, active, map_id));
        msgs
    }

    /// A raider took this beacon.
    pub fn stolen(&mut self, b: i64, uid: i64, map_id: i64) -> Vec<Msg> {
        self.where_.insert(b, map_id);
        vec![
            (
                "CTBBeaconCapturedCommand".to_string(),
                json!({"userId": uid, "beaconId": b}),
            ),
            (
                "CTBBeaconPositionCommand".to_string(),
                json!({"beaconId": b, "mapId": map_id}),
            ),
        ]
    }

    /// The raider's beacon goes home; `scorer`: the company it was delivered for.
    pub fn back_home(
        &mut self,
        data: &CtbData,
        p: &mut Profile,
        rng: &mut Random,
        (b, uid): (i64, i64),
        scorer: Option<i64>,
        now: f64,
    ) -> Vec<Msg> {
        self.where_.insert(b, 0);
        let mut msgs = vec![
            (
                "CTBBeaconReleasedCommand".to_string(),
                json!({"userId": uid, "beaconId": b}),
            ),
            (
                "CTBBeaconPositionCommand".to_string(),
                json!({"beaconId": b, "mapId": 0}),
            ),
        ];
        if let Some(c) = scorer {
            data.ensure(p, rng, now);
            data.bump(p, c);
            msgs.push(("CTBScoreUpdateCommand".to_string(), data.score_value(p)));
        }
        msgs
    }

    /// `hero_killed`: a carrier who dies loses the beacon.
    pub fn hero_killed(&mut self, p: &mut Profile) -> Vec<Msg> {
        self.drop(p)
    }
}

/// `raiders_company`: the company of a simulated delivery, by how many of its bots could steal a beacon now; without bots, any.
fn deliverer(thieves: Option<[i64; 3]>, rng: &mut Random) -> Option<i64> {
    let Some(n) = thieves else {
        return Some(COMPANIES[rng.randint(0, COMPANIES.len() as i64 - 1) as usize]);
    };
    let total: i64 = n.iter().sum();
    if total == 0 {
        return None;
    }
    let mut x = rng.random() * total as f64;
    let pick = COMPANIES.into_iter().zip(n).find(|(_, n)| {
        x -= *n as f64;
        x < 0.0
    });
    Some(pick.map_or(COMPANIES[2], |p| p.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> CtbData {
        CtbData {
            d: json!({
                "sim_sec": [300, 900],
                "min_level": 13,
                "zone_radius": 450,
                "carrier_slow": 0.25,
                "zones": {
                    "1": {"2": [4500, 9500], "3": [16500, 9500]},
                    "2": {"1": [4500, 4000], "3": [16500, 9500]},
                    "3": {"1": [4500, 9500], "2": [16500, 4000]}
                }
            }),
        }
    }

    fn profile(level: i64) -> Profile {
        Profile::from_value(
            "x.json",
            json!({"pilot": {"factionId": 1, "level": level, "userId": 7}}),
        )
    }

    fn names(msgs: &[Msg]) -> Vec<&str> {
        msgs.iter().map(|(n, _)| n.as_str()).collect()
    }

    #[test]
    fn beacons_and_parts_match_the_fork() {
        assert_eq!(CtbData::beacon(1, 2), 112);
        assert_eq!(CtbData::beacon(2, 1), 121);
        assert_eq!(CtbData::parts(121), (2, 1));
        assert_eq!(CtbData::parts(312), (1, 2));
    }

    #[test]
    fn an_enemy_x2_shows_the_two_beacons_at_rest() {
        let data = data();
        let mut ctb = Ctb::new();
        let mut p = profile(13);
        let mut rng = Random::default();
        let msgs = ctb.attach(&data, true, &mut p, &mut rng, 6, 1000.0);
        assert_eq!(
            names(&msgs),
            vec![
                "CTBSetHomeZonesCommand",
                "CTBSetHomeZonesCommand",
                "CTBScoreUpdateCommand",
                "AddBeaconCommand",
                "AddBeaconCommand",
            ]
        );
        assert_eq!(ctb.shown, BTreeSet::from([121, 123]));
    }

    #[test]
    fn a_beacon_is_taken_and_delivered_on_its_own_x2() {
        let data = data();
        let mut ctb = Ctb::new();
        let mut p = profile(13);
        let mut rng = Random::default();
        ctb.attach(&data, true, &mut p, &mut rng, 6, 1000.0);
        // 121 rests on 2-2 at (4500, 4000); the pilot's colour is 1.
        let taken = ctb.collect(
            &data, true, &mut p, 6, "CTB-121", 4500.0, 4000.0, 1001.0, 250.0, false, false,
        );
        assert_eq!(
            names(&taken),
            vec![
                "CTBBeaconCapturedCommand",
                "CTBBeaconPositionCommand",
                "RemoveCollectableCommand",
            ]
        );
        assert_eq!(ctb.carrying, Some(121));
        // The pilot flies back to 1-2; the map's client gets its own zones and beacons.
        ctb.attach(&data, true, &mut p, &mut rng, 2, 1001.5);
        // Delivered in 1-2's zone for the beacon of the pilot's colour: beacon(1, 2) = 112.
        let delivered = ctb.tick(
            &data, true, &mut p, &mut rng, 2, 4500.0, 9500.0, 1002.0, 250.0, false, false, None,
        );
        assert_eq!(
            names(&delivered),
            vec![
                "CTBBeaconReleasedCommand",
                "CTBBeaconPositionCommand",
                "CTBScoreUpdateCommand",
            ]
        );
        assert_eq!(p.d["ctb"]["scores"]["1"], 1);
        assert!(ctb.carrying.is_none());
    }

    #[test]
    fn a_low_level_pilot_cannot_take_a_beacon() {
        let data = data();
        let mut ctb = Ctb::new();
        let mut p = profile(12);
        let mut rng = Random::default();
        ctb.attach(&data, true, &mut p, &mut rng, 6, 1000.0);
        assert!(
            ctb.collect(
                &data, true, &mut p, 6, "CTB-121", 4500.0, 4000.0, 1001.0, 250.0, false, false
            )
            .is_empty()
        );
    }
}
