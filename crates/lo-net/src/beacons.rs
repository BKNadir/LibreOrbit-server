//! Capture the Beacon and Spaceball on the player's side: the beacon carried, the bots' raids on the player's X-2, the ball shared with them.

use crate::bots::Order;
use crate::{Msg, Session};
use lo_bots::ship::tactics::beacon::{RaidNews, RaidPlan};
use lo_core::EntityId;
use lo_game::ctb::CtbData;
use lo_game::deathmatch::company;
use lo_world::{MapCmd, Pos};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::mpsc;

const SOURCE: &str = "ctb";
/// The carrier's ship is slowed until it loses the beacon.
const CARRY_SEC: f64 = 24.0 * 3600.0;
/// The client needs a moment to build the ship that carries it.
const SHOW_SEC: f64 = 1.5;

pub(crate) type Hits = Arc<Mutex<VecDeque<(f64, i64, i64)>>>;

/// A player's ball, for the bots of its map: where their hits count, by company.
pub(crate) struct SharedBall {
    pub id: u64,
    pub map: i64,
    pub owner: i64,
    pub hits: Weak<Mutex<VecDeque<(f64, i64, i64)>>>,
}

/// The session's part of the beacons.
#[derive(Default)]
pub(crate) struct Beacons {
    raid: Option<Raid>,
    next_raid: f64,
    /// The beacon the bots and the map know the player carries.
    told: Option<i64>,
    show_at: Option<f64>,
    /// The ball the bots know of, and the company it heads for.
    ball: Option<(u64, i64)>,
}

/// A raid of the bots: it ends when this is dropped.
struct Raid {
    beacon: i64,
    map: i64,
    thieves: i64,
    news: mpsc::UnboundedReceiver<RaidNews>,
    /// Who carries the beacon.
    held: Option<i64>,
}

fn name(company: i64) -> &'static str {
    match company {
        1 => "MMO",
        2 => "EIC",
        _ => "VRU",
    }
}

impl Session {
    /// `CaptureBeacon.attach`: on a new map the last raid is over and a carried beacon goes along; `again`: the same map, shown again.
    pub(crate) fn beacons_attach(&mut self, again: bool, now: f64) {
        let carries = self.ctb.carrying.is_some() && self.game.ctb.active(&self.game.cal, now);
        self.beacons.show_at = carries.then_some(now + SHOW_SEC);
        if again {
            return;
        }
        if let Some(r) = self.beacons.raid.take() {
            self.ctb.where_.insert(r.beacon, 0);
        }
        let (a, b) = self.game.ctb.raid_sec(true);
        self.beacons.next_raid = now + self.rng.uniform(a, b);
        self.beacons.told = None;
        let hero = self.uid();
        let beacon = None;
        self.order(Order::Carries { hero, beacon });
        if carries {
            self.beacon_carried();
        }
    }

    fn slow(&self, sec: f64) {
        let Some(link) = &self.map else { return };
        let _ = link.handle.try_send(MapCmd::Effect {
            player: Some(link.player),
            alien: None,
            kind: "slow".to_string(),
            sec,
            value: json!(self.game.ctb.carrier_slow()),
            source: Some(SOURCE.to_string()),
        });
    }

    /// The map slows the carrier, the bots learn who carries what.
    fn beacon_carried(&mut self) {
        let new = self.ctb.carrying;
        if new == self.beacons.told {
            return;
        }
        self.beacons.told = new;
        self.slow(if new.is_some() { CARRY_SEC } else { 0.0 });
        let own = company(&self.game.lock());
        self.order(Order::Carries {
            hero: self.uid(),
            beacon: new.map(|b| (CtbData::parts(b).0, own)),
        });
    }

    /// `capture_beacon.CaptureBeacon.tick`: the clicked beacon taken on arrival, the delivery in the zone, the hour's simulated deliveries,
    /// a carrier's death, the raids.
    pub(crate) async fn ctb_tick(&mut self, now: f64) {
        if self.map_pending || self.map.is_none() {
            return;
        }
        let Some(pos) = self.map_pos().await else {
            return;
        };
        let game = self.game.clone();
        let map_id = self.here();
        let harvest = game.combat.harvest_distance;
        let active = game.ctb.active(&game.cal, now);
        let jumping = self.jump.is_some();
        let thieves = *self.hub.thieves.lock().unwrap_or_else(|e| e.into_inner());
        let mut msgs = self.raid_heard(now);
        let dead = {
            let mut p = game.lock();
            let hull = p.d["ship"].get("hitPoints").and_then(Value::as_f64);
            let dead = hull.unwrap_or(1.0) <= 0.0;
            if dead && self.ctb.carrying.is_some() {
                let b = self.ctb.carrying.unwrap_or(0);
                game.log(&format!("   CTB: the carrier died, beacon {b} goes home"));
                msgs.extend(self.ctb.hero_killed(&mut p));
            }
            let had = self.ctb.carrying;
            msgs.extend(self.ctb.tick(
                &game.ctb,
                active,
                &mut p,
                &mut self.rng,
                map_id,
                pos.x,
                pos.y,
                now,
                harvest,
                dead,
                jumping,
                thieves,
            ));
            if let Some(b) = had.filter(|_| active && self.ctb.carrying.is_none()) {
                game.log(&format!("   CTB: beacon {b} delivered"));
            }
            dead
        };
        if self.ctb.carrying != self.beacons.told {
            if let Some(b) = self.ctb.carrying {
                // the cloak is switched off
                self.reveal(now);
                game.log(&format!("   CTB: beacon {b} taken"));
            }
            self.beacon_carried();
        }
        if self.beacons.show_at.is_some_and(|t| now >= t) {
            self.beacons.show_at = None;
            if let Some(b) = self.ctb.carrying {
                msgs.push((
                    "CTBBeaconCapturedCommand".to_string(),
                    json!({"userId": self.uid(), "beaconId": b}),
                ));
            }
        }
        if !active {
            if let Some(r) = self.beacons.raid.take()
                && let Some(uid) = r.held
            {
                let mut p = game.lock();
                let back = (r.beacon, uid);
                let rng = &mut self.rng;
                msgs.extend(self.ctb.back_home(&game.ctb, &mut p, rng, back, None, now));
            }
        } else if !dead {
            self.raid_due(map_id, now);
        }
        self.reply(msgs);
    }

    /// `ctb_start_raid`: now and then bots of an enemy company come for the beacon of their colour on the player's X-2.
    fn raid_due(&mut self, map: i64, now: f64) {
        let game = self.game.clone();
        let own = company(&game.lock());
        let idle = self.beacons.raid.is_none() && now >= self.beacons.next_raid;
        if !idle || CtbData::x2(own) != Some(map) {
            return;
        }
        let (a, b) = game.ctb.raid_sec(false);
        self.beacons.next_raid = now + self.rng.uniform(a, b);
        let foes: Vec<i64> = (1..=3).filter(|c| *c != own).collect();
        let thieves = *self.rng.choice(&foes);
        let beacon = CtbData::beacon(own, thieves);
        if self.ctb.where_.get(&beacon).is_some_and(|m| *m != 0) {
            return;
        }
        let (x, y) = game.ctb.zone(beacon);
        let (tell, news) = mpsc::unbounded_channel();
        let sent = self.order(Order::Raid {
            hero: self.uid(),
            plan: RaidPlan {
                map,
                beacon,
                thieves,
                at: Pos::new(x, y),
                radius: game.ctb.zone_radius(),
                slow: game.ctb.carrier_slow(),
                min_level: game.ctb.min_level(),
                sec: game.ctb.raid_max_sec(),
            },
            tell,
        });
        self.beacons.raid = sent.then_some(Raid {
            beacon,
            map,
            thieves,
            news,
            held: None,
        });
    }

    /// What the raiders did.
    fn raid_heard(&mut self, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let mut msgs = Vec::new();
        let Some(mut r) = self.beacons.raid.take() else {
            return msgs;
        };
        loop {
            let news = match r.news.try_recv() {
                Ok(n) => n,
                Err(mpsc::error::TryRecvError::Empty) => {
                    self.beacons.raid = Some(r);
                    break;
                }
                // no bot could come, or the pack stopped
                Err(mpsc::error::TryRecvError::Disconnected) => break,
            };
            let b = r.beacon;
            match news {
                RaidNews::Began { name: who, escorts } => game.log(&format!(
                    "   CTB: {who} ({}) raids for beacon {b} with {escorts} escorts",
                    name(r.thieves)
                )),
                RaidNews::Taken { uid, name } => {
                    r.held = Some(uid);
                    msgs.extend(self.ctb.stolen(b, uid, r.map));
                    game.log(&format!("   CTB: {name} took beacon {b}"));
                }
                RaidNews::Freed { uid, name, escaped } => {
                    r.held = None;
                    let to = escaped.then_some(r.thieves);
                    let mut p = game.lock();
                    let rng = &mut self.rng;
                    let back = self
                        .ctb
                        .back_home(&game.ctb, &mut p, rng, (b, uid), to, now);
                    msgs.extend(back);
                    if escaped {
                        game.log(&format!("   CTB: {name} escaped with beacon {b}"));
                    }
                }
                RaidNews::Over => break,
            }
        }
        msgs
    }

    /// Those who escort the player fire at their target.
    pub(crate) fn share_aim(&mut self) {
        let id = *self.selected.lock().unwrap_or_else(|e| e.into_inner());
        let new = (id, id.is_some() && id == self.attacking());
        let Some(link) = self.map.as_ref().filter(|_| new != self.aim_told) else {
            return;
        };
        self.aim_told = new;
        let _ = link.handle.try_send(MapCmd::Selects {
            player: link.player,
            target: id.and_then(|id| u64::try_from(id).ok()).map(EntityId),
            firing: new.1,
        });
    }

    /// The bots of 4-4 learn where the ball is and whom it heads for.
    pub(crate) fn share_ball(&mut self, map: i64) {
        let id = *self.ball_id.lock().unwrap_or_else(|e| e.into_inner());
        let new = id.map(|id| (id, self.spaceball.owner));
        if new == self.beacons.ball {
            return;
        }
        self.beacons.ball = new;
        let ball = new.map(|(id, owner)| SharedBall {
            id,
            map,
            owner,
            hits: Arc::downgrade(&self.ball_hits),
        });
        self.order(Order::Ball {
            hero: self.uid(),
            ball,
        });
    }
}

/// Is this the ball of one of the players?
pub(crate) fn hit(balls: &[(i64, SharedBall)], target: u64, company: i64, damage: i64, now: f64) {
    for (_, b) in balls.iter().filter(|b| b.1.id == target && damage > 0) {
        if let Some(hits) = b.hits.upgrade() {
            let mut hits = hits.lock().unwrap_or_else(|e| e.into_inner());
            hits.push_back((now, company, damage));
        }
    }
}

/// The ball as an alien of its map.
pub(crate) fn alien(b: &SharedBall) -> EntityId {
    EntityId(b.id)
}
