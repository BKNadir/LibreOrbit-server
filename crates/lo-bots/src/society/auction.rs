//! The bots at the auction (`society.auction`): defending a bid, picking a lot, and what a finished period gives.

use crate::bot::{Bot, Gain};
use crate::catalog::Currency;
use crate::crowd::Crowd;
use crate::number;
use crate::personality::Emotion;
use lo_game::admin_mode::MOD_SHIPS;
use lo_game::auction::{Auction, Lot, span, stamp};
use lo_save::truthy;
use serde_json::{Value, json};

/// The player's own result is settled before the bots'.
const SETTLE_SEC: f64 = 120.0;

/// A lot it would like: how much, until when, and its bid there.
struct Wish {
    importance: i64,
    lot: Lot,
    end: i64,
    own: i64,
}

fn whole(v: &Value) -> i64 {
    number(v) as i64
}

impl Crowd {
    /// The bots bid at this auction instead of its virtual rivals.
    pub fn open_auction(&mut self, auction: std::sync::Arc<Auction>) {
        auction.bots_bid(!self.bots.is_empty() && self.may("auction"));
        for b in self.bots.iter().filter(|b| b.registered()) {
            auction.post(b.uid(), b.name(), &b.k["auction"]);
        }
        self.auction = Some(auction);
    }

    pub(super) fn bid(&mut self, i: usize, now: f64) {
        let Some(auction) = self.auction.clone() else {
            return;
        };
        let b = &mut self.bots[i];
        if !b.k["auction"]["bids"].is_object() {
            b.k["auction"]["bids"] = json!({});
        }
        b.settle_lots(&auction, now);
        b.bid_at(&auction, now);
        auction.post(b.uid(), b.name(), &b.k["auction"]);
    }
}

impl Bot {
    /// 0: not wanted; 1 ordinary; 2 equipment; 3 a CPU or module it lacks; 4 a better ship; 5 the one it saves for.
    fn lot_importance(&self, lot: &Lot) -> i64 {
        let (loot, group) = (lot.0.as_str(), lot.1.as_str());
        let items = &self.pack.catalog.items;
        if loot.starts_with("ship_") {
            if MOD_SHIPS.contains(&loot) {
                return 0;
            }
            let size = |s: &Value| {
                number(&s["hp"]) + 20000.0 * (number(&s["laser"]) + number(&s["generators"]))
            };
            let ship = &items["ships"][loot];
            // a design that is only a look is not a ship
            if !truthy(&ship["hp"]) || size(ship) <= size(&items["ships"][self.ship()]) {
                return 0;
            }
            return if self.k["savings"] == loot { 5 } else { 4 };
        }
        if matches!(group, "extra" | "module") {
            return if self.has_extra(loot) { 0 } else { 3 };
        }
        let gear = ["lasers", "shield_generators", "drones"];
        if group == "generator" || gear.iter().any(|t| items[t].get(loot).is_some()) {
            return 2;
        }
        let small = loot.starts_with("ammunition_") || matches!(group, "booster" | "special");
        i64::from(small || self.archetype() == "trader")
    }

    fn lot_value(&self, lot: &Lot) -> i64 {
        match (lot.5 as f64 * self.pack.catalog.exchange_rate) as i64 {
            0 => 1_000_000,
            v => v,
        }
    }

    fn bid_at(&mut self, auction: &Auction, now: f64) {
        let browse = self.play.auction == Some(true) && self.r.random() <= 0.15;
        let has_bids = self.k["auction"]["bids"]
            .as_object()
            .is_some_and(|b| !b.is_empty());
        if !browse && !has_bids {
            return;
        }
        let free = self.credits() as f64 * (1.0 - self.reserve().0) - self.clan_savings();
        let (least, step) = (whole(&auction.d["min_bid"]), whole(&auction.d["increase"]));
        if free < 3.0 * least as f64 {
            return;
        }
        let me = self.uid();
        let mut all = Vec::new();
        for lot in auction.lots() {
            let importance = self.lot_importance(&lot);
            if importance != 0 {
                let end = auction.period_end(&lot.2, now);
                let own = &self.k["auction"]["bids"][format!("{}|{}", lot.2, lot.0)];
                let own = if whole(&own["end_time"]) == end {
                    whole(&own["bid"])
                } else {
                    0
                };
                all.push(Wish {
                    importance,
                    lot,
                    end,
                    own,
                });
            }
        }
        let rival = |w: &Wish| auction.best(&w.lot, w.end, me).map_or(0, |o| o.bid);
        let lost = |w: &&Wish| w.own != 0 && w.own <= rival(w);
        let beaten = crate::best_by(all.iter().filter(lost), |w| w.importance as f64);
        let trader = self.archetype() == "trader";
        let wish = match beaten {
            Some(w) => w,
            None => {
                let eager = if trader { 0.6 } else { 0.2 };
                let p = eager
                    * (0.5 + self.trait_of("rivalry"))
                    * (0.6 + 0.8 * self.trait_of("ambition"));
                if !browse || all.is_empty() || self.r.random() > p {
                    return;
                }
                let worth =
                    |w: &Wish| w.importance.pow(3) as f64 * (1.0 + w.lot.5 as f64 / 50000.0);
                let weights: Vec<f64> = all.iter().map(worth).collect();
                let at: Vec<usize> = (0..all.len()).collect();
                let w = &all[self.r.choices(&at, &weights, 1)[0]];
                if w.own != 0 {
                    return; // already in the lead
                }
                w
            }
        };
        let (lot, important) = (&wish.lot, wish.importance >= 3);
        let value = self.lot_value(lot);
        let left = ((wish.end as f64 - now) / span(&lot.2) as f64).max(0.0);
        let ambition = self.trait_of("ambition");
        let mut cap = value as f64
            * (0.35 + 0.4 * self.trait_of("rivalry") + 0.25 * (1.0 - left))
            * (0.7 + 0.3 * f64::from(u8::from(trader)));
        if important {
            cap *= 1.0 + ambition + 0.25 * (wish.importance - 3) as f64;
        }
        cap = cap.min(free * (0.5 + if important { 0.45 * ambition } else { 0.0 }));
        let top = rival(wish);
        let mut bid = least.max((top as f64 * self.r.uniform(1.05, 1.25)) as i64 + step);
        if top == 0 {
            // nobody yet: it opens at a market price
            bid = bid.max((value as f64 * self.r.uniform(0.3, 0.55)) as i64);
        }
        if bid as f64 > cap && (top + step) as f64 <= cap {
            bid = cap as i64;
        }
        if bid as f64 > cap || !self.pay(Currency::Credits, (bid - wish.own) as f64) {
            return;
        }
        let key = format!("{}|{}", lot.2, lot.0);
        self.k["auction"]["bids"][key] =
            json!({"bid": bid, "end_time": wish.end, "time": now as i64});
        self.event_at("auction_bid", now, json!({"item": lot.0, "bid": bid}));
    }

    /// A real auction has bidders it never sees.
    fn outbid_unseen(&mut self, lot: &Lot, bid: i64) -> bool {
        let p = (bid as f64 / self.lot_value(lot) as f64 - 0.15) / 0.75;
        if self.r.random() < p.clamp(0.08, 0.95) {
            return false;
        }
        self.event("auction_lost", json!({"item": lot.0}));
        true
    }

    /// The finished periods: the item, or the credits back.
    fn settle_lots(&mut self, auction: &Auction, now: f64) {
        let bids = self.k["auction"]["bids"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (key, b) in bids {
            let (end, bid) = (whole(&b["end_time"]), whole(&b["bid"]));
            if end as f64 + SETTLE_SEC > now {
                continue;
            }
            let (kind, loot) = key.split_once('|').unwrap_or((&key, ""));
            let lot = auction.lot(kind, loot);
            let first = lot.as_ref().and_then(|l| auction.best(l, end, 0));
            if let Some(all) = self.k["auction"]["bids"].as_object_mut() {
                all.shift_remove(&key);
            }
            let won = first.is_some_and(|o| o.uid == self.uid());
            let Some(lot) = lot.filter(|l| won && !self.outbid_unseen(l, bid)) else {
                self.earn(Gain {
                    credits: bid as f64,
                    ..Gain::default()
                });
                continue;
            };
            let entry = json!({"group": lot.1, "who": self.uid(), "bid": bid, "date": stamp(end - span(kind)),
                               "loot": loot, "type": kind, "name": self.name()});
            if !self.k["auction"]["history"].is_array() {
                self.k["auction"]["history"] = json!([]);
            }
            if let Some(h) = self.k["auction"]["history"].as_array_mut() {
                h.insert(0, entry);
                h.truncate(whole(&auction.d["history_limit"]) as usize);
            }
            if !self.add_item(loot, lot.3) {
                self.earn(Gain {
                    credits: (bid / 2) as f64,
                    ..Gain::default()
                });
            }
            self.event_at("auction_won", now, json!({"item": loot}));
            self.mood.push(Emotion::Morale, 0.15);
        }
    }
}
