//! The auction (OpenOrbit's `auction.py`): the lots, their periods and the player's bids. Ported so far: the list
//! (with virtual rivals off, as the default setting) and the confirmation-mail flag. Bidding, instant buy and the
//! settlement of ended periods come with the shop's payment paths.

use crate::bundles::Msg;
use crate::items::ItemData;
use crate::shop::Shop;
use lo_data::GameData;
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard};

/// The confirmation mail closure: `(profile, loot, type, amount, msgType) -> messages`.
pub type Mail<'a> = dyn FnMut(&mut Profile, &str, &str, i64, i64) -> Vec<Msg> + 'a;

/// A lot: loot, group, type, count, instant buy, price.
pub type Lot = (String, String, String, i64, bool, i64);

/// A pilot's bid.
#[derive(Clone, Debug)]
pub struct Offer {
    pub bid: i64,
    pub time: i64,
    pub name: String,
    pub uid: i64,
}

#[derive(Default)]
struct Bidder {
    name: String,
    /// By `type|loot`: the bid, its period's end, its time.
    bids: HashMap<String, (i64, i64, i64)>,
    won: Vec<Value>,
}

/// What everybody on the server bids.
#[derive(Default)]
struct Hall {
    bidders: BTreeMap<i64, Bidder>,
    /// The best pilot of an ended period, decided once.
    results: HashMap<(String, i64), Offer>,
    bots: bool,
}

/// How long a period lasts.
pub fn span(kind: &str) -> i64 {
    match kind {
        "hour" => 3600,
        "day" => 86400,
        _ => 7 * 86400,
    }
}

pub struct Auction {
    /// `social.json` `auction`: lots, periods, minimum bid, increase.
    pub d: Value,
    hall: Mutex<Hall>,
}

impl Auction {
    pub fn load(data: &GameData) -> Result<Auction, String> {
        let social = data
            .raw("social.json")
            .map_err(|e| format!("social.json: {e}"))?;
        Ok(Auction {
            d: social["auction"].clone(),
            hall: Mutex::default(),
        })
    }

    fn hall(&self) -> MutexGuard<'_, Hall> {
        self.hall.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// While the world's bots bid there is no virtual rival.
    pub fn bots_bid(&self, yes: bool) {
        self.hall().bots = yes;
    }

    /// A pilot's `auction` record, for the others to see.
    pub fn post(&self, uid: i64, name: &str, record: &Value) {
        let n = |b: &Value, k: &str| b[k].as_i64().unwrap_or(0);
        let bids = record["bids"].as_object().into_iter().flatten();
        let bids = bids.map(|(k, b)| (k.clone(), (n(b, "bid"), n(b, "end_time"), n(b, "time"))));
        let won = record["history"].as_array().into_iter().flatten();
        let own = Bidder {
            name: name.to_string(),
            bids: bids.collect(),
            won: won.filter(|h| h["who"] == uid).cloned().collect(),
        };
        self.hall().bidders.insert(uid, own);
    }

    fn post_player(&self, p: &Profile) {
        let name = p.d["pilot"]["userName"].as_str().unwrap_or("");
        self.post(p.user_id().unwrap_or(0), name, &p.d["auction"]);
    }

    /// The best bid of this period, but for this pilot's; on a tie the first one.
    pub fn best(&self, lot: &Lot, end: i64, skip: i64) -> Option<Offer> {
        let key = format!("{}|{}", lot.2, lot.0);
        let hall = self.hall();
        let mut best: Option<Offer> = None;
        for (uid, x) in hall.bidders.iter().filter(|(uid, _)| **uid != skip) {
            let Some(&(bid, _, time)) = x.bids.get(&key).filter(|b| b.1 == end) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|o| (bid, -time) > (o.bid, -o.time))
            {
                let name = x.name.clone();
                best = Some(Offer {
                    bid,
                    time,
                    name,
                    uid: *uid,
                });
            }
        }
        best
    }

    pub fn lot(&self, kind: &str, loot: &str) -> Option<Lot> {
        self.lots().into_iter().find(|l| l.2 == kind && l.0 == loot)
    }

    pub fn lots(&self) -> Vec<Lot> {
        // loot, group, type, count, instant, price
        self.d["lots"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| {
                let a = l.as_array()?;
                Some((
                    a.first()?.as_str()?.to_string(),
                    a.get(1)?.as_str()?.to_string(),
                    a.get(2)?.as_str()?.to_string(),
                    a.get(3)?.as_i64()?,
                    a.get(4)?.as_bool()?,
                    a.get(5)?.as_i64()?,
                ))
            })
            .collect()
    }

    /// `period_end`: the end of the hour, day or week period (UTC seconds).
    pub fn period_end(&self, kind: &str, now: f64) -> i64 {
        let b = &self.d["end_time"];
        let t = now as i64;
        if kind == "hour" {
            let end = t - t % 3600 + b["hour_min"].as_i64().unwrap_or(0) * 60;
            return if end > t { end } else { end + 3600 };
        }
        let mut end = t - t % 86400 + b["day_sec"].as_i64().unwrap_or(0);
        if end <= t {
            end += 86400;
        }
        if kind == "day" {
            return end;
        }
        let weekday = b["weekday"].as_i64().unwrap_or(0);
        use chrono::Datelike;
        let wd = |u: i64| {
            chrono::DateTime::from_timestamp(u, 0)
                .map(|d| i64::from(d.weekday().num_days_from_monday()))
                .unwrap_or(0)
        };
        while wd(end) != weekday {
            end += 86400;
        }
        end
    }

    /// `unit_price`: the instant-buy price (a drone's rises with the ones owned).
    /// `rival_level`: the level of the virtual rivals (the panel's `auction_rivals`), 0 when the bots bid.
    pub fn rival_level(&self, settings: &lo_core::settings::Settings) -> i64 {
        if self.hall().bots {
            return 0;
        }
        settings.get("auction_rivals").as_f64().unwrap_or(0.0) as i64
    }

    /// `plan`: the virtual rival's plan for this period (`None` when there is none).
    pub fn plan(&self, lot: &Lot, end: i64, level: i64) -> Option<Plan> {
        let cfg = self.d["rivals"]["levels"].get(level.to_string())?;
        let (loot, _, kind, _, instant, price) = lot;
        let seed = format!("{kind}|{loot}|{end}|{level}");
        let mut r = lo_core::pyrandom::Random::from_str_seed(&seed);
        if r.random() >= cfg.get("interest").and_then(Value::as_f64).unwrap_or(0.0) {
            return None;
        }
        let pair = |k: &str| {
            let a = cfg.get(k).and_then(Value::as_array);
            (
                a.and_then(|a| a.first())
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                a.and_then(|a| a.get(1))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
            )
        };
        let budget = if *instant && *price != 0 {
            let (lo, hi) = pair("multiplier");
            *price as f64 * r.uniform(lo, hi)
        } else {
            let (lo, hi) = pair("unpriced");
            r.uniform(lo, hi)
        };
        let least = self.d["min_bid"].as_i64().unwrap_or(0);
        let step = self.d["increase"].as_i64().unwrap_or(0);
        let budget = (least + step).max(round4(budget));
        let (lo, hi) = pair("last");
        let last = round4(budget as f64 * r.uniform(lo, hi));
        let final_ = least.max(last.min(budget - step));
        let span = match kind.as_str() {
            "hour" => 3600.0,
            "day" => 86400.0,
            _ => 7.0 * 86400.0,
        };
        let steps_max = cfg.get("step").and_then(Value::as_i64).unwrap_or(1);
        let mut times: Vec<f64> = (0..r.randint(1, steps_max))
            .map(|_| end as f64 - span + span * r.uniform(0.0, 0.95))
            .collect();
        times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mut fracs: Vec<f64> = times
            .iter()
            .take(times.len().saturating_sub(1))
            .map(|_| r.uniform(0.2, 1.0))
            .collect();
        fracs.push(1.0);
        fracs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mut steps: Vec<(f64, i64)> = Vec::new();
        let mut last_bid = 0;
        for (t, fr) in times.into_iter().zip(fracs) {
            let a = least.max(round4(final_ as f64 * fr));
            if a > last_bid {
                steps.push((t, a));
                last_bid = a;
            }
        }
        let names = self.d["rivals"]["names"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let attach = self.d["rivals"]["attachments"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let name = format!(
            "{}{}",
            names
                .get(r.randbelow(names.len() as u64) as usize)
                .and_then(Value::as_str)
                .unwrap_or(""),
            attach
                .get(r.randbelow(attach.len() as u64) as usize)
                .and_then(Value::as_str)
                .unwrap_or("")
        );
        Some(Plan {
            budget,
            steps,
            name,
            id: 900_000 + r.randbelow(100_000) as i64,
            seed,
            outbids: cfg.get("outbids").is_some_and(lo_core::settings::truthy),
            reaction: pair("reaction"),
        })
    }

    /// `rival`: the rival's bid at `now` -> `(bid, name, id)`; `(0, "", 0)` without a rival.
    pub fn rival(
        &self,
        lot: &Lot,
        end: i64,
        now: f64,
        bid: Option<(i64, i64)>,
        level: i64,
    ) -> (i64, String, i64) {
        if level == 0 {
            return (0, String::new(), 0);
        }
        let Some(plan) = self.plan(lot, end, level) else {
            return (0, String::new(), 0);
        };
        let at = |t: f64| {
            plan.steps
                .iter()
                .filter(|(s, _)| *s <= t)
                .map(|(_, a)| *a)
                .max()
                .unwrap_or(0)
        };
        let mut v = at(now);
        if let Some((price, t0)) = bid
            && price > 0
        {
            if !plan.outbids {
                v = v.min(at(t0 as f64));
            } else if price < plan.budget {
                let mut r =
                    lo_core::pyrandom::Random::from_str_seed(&format!("{}|{t0}", plan.seed));
                let span = match lot.2.as_str() {
                    "hour" => 3600.0,
                    "day" => 86400.0,
                    _ => 7.0 * 86400.0,
                };
                let delay = span * r.uniform(plan.reaction.0, plan.reaction.1);
                let answer_at = (t0 as f64 + delay).min(end as f64 - LAST_SEC as f64);
                if now >= answer_at {
                    v = v.max(
                        plan.budget
                            .min(price + self.d["increase"].as_i64().unwrap_or(0)),
                    );
                }
            }
        }
        if v > 0 {
            (v, plan.name, plan.id)
        } else {
            (0, String::new(), 0)
        }
    }

    fn unit_price(
        &self,
        shop: &Shop,
        items: &ItemData,
        p: &Profile,
        loot: &str,
        price: i64,
    ) -> Value {
        if items.e["drones"].get(loot).is_some()
            && let Some((cur, v)) = shop.drone_price(items, p, loot)
            && cur == "uridium"
        {
            return v;
        }
        json!(price)
    }

    /// `owned`: a unique lot the player has, or a drone with no room left.
    fn owned(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &lo_core::settings::Settings,
        p: &Profile,
        loot: &str,
    ) -> bool {
        shop.owned_unique(items, settings, p, loot)
            || (items.e["drones"].get(loot).is_some() && shop.drone_slots(items, p, loot) <= 0)
    }

    fn data(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &lo_core::settings::Settings,
        p: &Profile,
        lot: &Lot,
        now: f64,
    ) -> Value {
        let (loot, group, kind, count, instant, price) = lot;
        let rec = self.bid_time(p, kind, loot, now);
        let mine = rec.map_or(0, |r| r.0);
        let end = self.period_end(kind, now);
        let (mut riv, mut rname, mut rid) =
            self.rival(lot, end, now, rec, self.rival_level(settings));
        let other = self.best(lot, end, p.user_id().unwrap_or(0));
        if let Some(o) = other
            && o.bid > riv
            && (o.bid > mine || o.bid == mine && rec.is_some_and(|r| o.time < r.1))
        {
            (riv, rname, rid) = (o.bid, o.name, o.uid);
        }
        let lead = mine > 0 && mine > riv;
        let name = if lead {
            p.d["pilot"].get("userName").cloned().unwrap_or(json!(""))
        } else {
            json!(rname)
        };
        let uid = if lead {
            json!(p.user_id().unwrap_or(0))
        } else {
            json!(rid)
        };
        json!({
            "_": "AuctionDataCommand", "instantBuy": instant,
            "price": self.unit_price(shop, items, p, loot, *price),
            "highestBid": mine.max(riv), "highestBidderName": name, "id": loot, "myBid": mine,
            "type": kind, "highestBidderId": uid, "group": group, "amount": count,
        })
    }

    fn bid_time(&self, p: &Profile, kind: &str, loot: &str, now: f64) -> Option<(i64, i64)> {
        let key = format!("{kind}|{loot}");
        let b = &p.d["auction"]["bids"][&key];
        if b.get("end_time").and_then(num) == Some(self.period_end(kind, now) as f64) {
            Some((
                b.get("bid").and_then(Value::as_i64).unwrap_or(0),
                b.get("time").and_then(Value::as_i64).unwrap_or(0),
            ))
        } else {
            None
        }
    }

    /// `quick`: `AuctionQuickBuyRequest`, the lot at once with uridium.
    #[allow(clippy::too_many_arguments)]
    pub fn quick(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &lo_core::settings::Settings,
        modules: &crate::ship_module::ShipModules,
        skills: &crate::skill_tree::SkillTree,
        cal: Option<&crate::event_calendar::EventCalendar>,
        p: &mut Profile,
        rng: &mut lo_core::pyrandom::Random,
        menu: &serde_json::Map<String, Value>,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let kind = f.get("type").and_then(Value::as_str).unwrap_or("");
        let loot = f.get("lootId").and_then(Value::as_str).unwrap_or("");
        let lot = self
            .lots()
            .into_iter()
            .find(|(l, _, t, _, _, _)| l == loot && t == kind);
        let fail = |key: &str| {
            vec![(
                "AuctionQuickBuyCommand".to_string(),
                json!({"success": false, "stack": shop.stack_msg(key)}),
            )]
        };
        let Some(lot) = lot else {
            return fail("auction_buy_instant_invalid");
        };
        if !lot.4 || lot.5 == 0 {
            return fail("auction_buy_instant_invalid");
        }
        if self.owned(shop, items, settings, p, loot) {
            return fail(if items.e["drones"].get(loot).is_some() {
                "drone_have_max"
            } else {
                "items_shop_error_ship_contains_ship"
            });
        }
        let price = self
            .unit_price(shop, items, p, loot, lot.5)
            .as_i64()
            .unwrap_or(0);
        let need = [("currency_uridium".to_string(), price)];
        if crate::inventory::spend(items, p, &need, "buy_SPECIAL", loot).is_none() {
            return fail("not_enough_uridium");
        }
        log(&format!(
            "   auction instant buy: {loot} x{} ({price} U)",
            lot.3
        ));
        if let Some(old) = self.bid_time(p, kind, loot, now)
            && old.0 > 0
        {
            if let Some(b) = p.d["auction"]["bids"].as_object_mut() {
                b.shift_remove(&format!("{kind}|{loot}"));
                p.mark_dirty();
            }
            self.post_player(p);
            crate::ranks::gain_currency(p, "credits", old.0, Some("auction_bookMoneyBack"), loot);
        }
        let mut msgs: Vec<Msg> = vec![(
            "AuctionQuickBuyCommand".to_string(),
            json!({"success": true, "stack": shop.stack_msg("empty")}),
        )];
        // the quick-buy reply carries the lot list only (Auction.list_cmd, not the flag)
        msgs.extend(
            self.list_cmd(shop, items, settings, p, now)
                .into_iter()
                .take(1),
        );
        msgs.extend(shop.money_msgs(items, p));
        msgs.extend(
            shop.reward(
                items, modules, skills, settings, cal, p, rng, menu, loot, lot.3, 1, now, log,
            )
            .unwrap_or_default(),
        );
        msgs
    }

    /// `bid`: `AuctionBidRequest` (virtual rivals off: the lot's top is the player's own bid).
    #[allow(clippy::too_many_arguments)]
    pub fn bid(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &lo_core::settings::Settings,
        p: &mut Profile,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let kind = f.get("type").and_then(Value::as_str).unwrap_or("");
        let loot = f.get("lootId").and_then(Value::as_str).unwrap_or("");
        let lot = self
            .lots()
            .into_iter()
            .find(|(l, _, t, _, _, _)| l == loot && t == kind);
        let empty = json!({
            "_": "AuctionDataCommand", "instantBuy": false, "price": 0, "highestBid": 0,
            "highestBidderName": "", "id": "", "myBid": 0, "type": "", "highestBidderId": 0,
            "group": "", "amount": 0,
        });
        let fail = |stack: Value, p: &Profile| -> Vec<Msg> {
            let mut out = vec![(
                "AuctionBidCommand".to_string(),
                json!({"success": false, "myBid": empty, "curBid": empty, "stack": stack}),
            )];
            out.extend(self.list_cmd(shop, items, settings, p, now));
            out
        };
        let Some(lot) = lot else {
            return fail(shop.stack_msg("auction_error_generic"), p);
        };
        let rec = self.bid_time(p, kind, loot, now);
        if self.owned(shop, items, settings, p, loot) && rec.is_none() {
            let key = if items.e["drones"].get(loot).is_some() {
                "drone_have_max"
            } else {
                "items_shop_error_ship_contains_ship"
            };
            return fail(shop.stack_msg(key), p);
        }
        let price = f.get("price").and_then(num).unwrap_or(0.0) as i64;
        let mine = rec.map_or(0, |r| r.0);
        let min_bid = self.d["min_bid"].as_i64().unwrap_or(0);
        let increase = self.d["increase"].as_i64().unwrap_or(0);
        let end = self.period_end(kind, now);
        let top = mine.max(
            self.rival(&lot, end, now, rec, self.rival_level(settings))
                .0,
        );
        let other = self.best(&lot, end, p.user_id().unwrap_or(0));
        let top = top.max(other.map_or(0, |o| o.bid));
        if price < min_bid || price <= top || (mine > 0 && price < mine + increase) {
            let shown = thousands(increase);
            let stack = shop.stack_msg_args(
                "auction_bid_minBid_not_reached",
                &[("_MINIMUM_BID_", &shown)],
            );
            return fail(stack, p);
        }
        let need = [("currency_credits".to_string(), price - mine)];
        if crate::inventory::spend(items, p, &need, "buy_SPECIAL", loot).is_none() {
            return fail(shop.stack_msg("auction_bid_credits_to_little"), p);
        }
        {
            if !p.d["auction"].is_object() {
                p.d["auction"] = json!({});
            }
            if !p.d["auction"]["bids"].is_object() {
                p.d["auction"]["bids"] = json!({});
            }
            p.d["auction"]["bids"][format!("{kind}|{loot}")] = json!({
                "bid": price, "end_time": self.period_end(kind, now), "time": now as i64,
            });
            p.mark_dirty();
            self.post_player(p);
        }
        log(&format!("   auction bid: {kind} {loot} {price} credits"));
        let cur = self.data(shop, items, settings, p, &lot, now);
        let mut out = vec![(
            "AuctionBidCommand".to_string(),
            json!({"success": true, "myBid": cur, "curBid": cur,
                   "stack": shop.stack_msg("auction_bid_saved")}),
        )];
        out.extend(self.list_cmd(shop, items, settings, p, now));
        out.extend(shop.money_msgs(items, p));
        out
    }

    /// `history`: what was won and lost, then (rivals on) the rival winners of the last ended periods.
    fn history(&self, settings: &lo_core::settings::Settings, p: &Profile, now: f64) -> Vec<Value> {
        let mut out: Vec<Value> = p.d["auction"]
            .get("history")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut seen: std::collections::HashSet<(String, String, String)> = out
            .iter()
            .filter_map(|h| {
                Some((
                    h["type"].as_str()?.to_string(),
                    h["loot"].as_str()?.to_string(),
                    h["date"].as_str()?.to_string(),
                ))
            })
            .collect();
        let me = p.user_id().unwrap_or(0);
        for (_, x) in self.hall().bidders.iter().filter(|(uid, _)| **uid != me) {
            for h in &x.won {
                let text = |k: &str| h[k].as_str().unwrap_or("").to_string();
                if seen.insert((text("type"), text("loot"), text("date"))) {
                    out.push(h.clone());
                }
            }
        }
        let level = self.rival_level(settings);
        if level > 0 {
            for (kind, span) in [("hour", 3600_i64), ("day", 86400), ("week", 7 * 86400)] {
                let end = self.period_end(kind, now) - span;
                let date = stamp(end - span);
                for lot in self.lots() {
                    if lot.2 != kind
                        || seen.contains(&(kind.to_string(), lot.0.clone(), date.clone()))
                    {
                        continue;
                    }
                    let (v, name, rid) = self.rival(&lot, end, end as f64, None, level);
                    if v > 0 {
                        seen.insert((kind.to_string(), lot.0.clone(), date.clone()));
                        out.push(json!({"group": lot.1, "who": rid, "bid": v, "date": date,
                                        "loot": lot.0, "type": kind, "name": name}));
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            b["date"]
                .as_str()
                .unwrap_or("")
                .cmp(a["date"].as_str().unwrap_or(""))
        });
        let limit = self.d["history_limit"].as_i64().unwrap_or(20) as usize;
        out.truncate(limit);
        out
    }

    /// The profile's auction sections (`Auction.__init__`).
    /// `Auction.mail`: the confirmation messages are on (the profile's switch; the mailer is always there).
    fn mail_on(p: &Profile) -> bool {
        p.d["auction"]
            .get("confirm_mail")
            .is_some_and(lo_core::settings::truthy)
    }

    fn ensure(p: &mut Profile) {
        if p.d.get("auction").and_then(Value::as_object).is_none() {
            p.d["auction"] = json!({});
        }
        for (k, v) in [
            ("bids", json!({})),
            ("history", json!([])),
            ("confirm_mail", json!(false)),
            ("auto", json!({})),
            ("alarms", json!({})),
            ("events", json!([])),
        ] {
            if p.d["auction"].get(k).is_none() {
                p.d["auction"][k] = v;
            }
        }
    }

    /// `top`: the lot's highest bid and whether the player leads.
    pub fn top(
        &self,
        settings: &lo_core::settings::Settings,
        p: &Profile,
        lot: &Lot,
        now: f64,
    ) -> (i64, bool) {
        let rec = self.bid_time(p, &lot.2, &lot.0, now);
        let mine = rec.map_or(0, |r| r.0);
        let end = self.period_end(&lot.2, now);
        let other = self.rival(lot, end, now, rec, self.rival_level(settings)).0;
        let best = self.best(lot, end, p.user_id().unwrap_or(0));
        let other = other.max(best.map_or(0, |o| o.bid));
        (mine.max(other), mine > 0 && mine > other)
    }

    /// `next_bid`: the lowest valid bid (`bid`'s rules).
    pub fn next_bid(
        &self,
        settings: &lo_core::settings::Settings,
        p: &Profile,
        lot: &Lot,
        now: f64,
    ) -> i64 {
        let rec = self.bid_time(p, &lot.2, &lot.0, now);
        let mine = rec.map_or(0, |r| r.0);
        let top = self.top(settings, p, lot, now).0;
        let increase = self.d["increase"].as_i64().unwrap_or(0);
        self.d["min_bid"]
            .as_i64()
            .unwrap_or(0)
            .max(top + increase)
            .max(if mine > 0 { mine + increase } else { 0 })
    }

    /// `event`: the panel's event record and, for an alarm or an auto-bid limit, the on-screen message.
    #[allow(clippy::too_many_arguments)]
    fn event(
        &self,
        p: &mut Profile,
        tip: &str,
        lot: &Lot,
        screen: bool,
        mut extra: serde_json::Map<String, Value>,
        lang: &str,
        now: f64,
    ) -> Vec<Msg> {
        let no = p.d["auction"]["events"]
            .as_array()
            .and_then(|a| a.first())
            .and_then(|e| e.get("no"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            + 1;
        extra.insert("no".into(), json!(no));
        extra.insert("time".into(), json!(now as i64));
        extra.insert("tip".into(), json!(tip));
        extra.insert("type".into(), json!(lot.2));
        extra.insert("loot".into(), json!(lot.0));
        if let Some(a) = p.d["auction"]["events"].as_array_mut() {
            a.insert(0, Value::Object(extra.clone()));
            a.truncate(60);
        }
        p.mark_dirty();
        if !screen || !["outbid", "ending", "auto_limit"].contains(&tip) {
            return Vec::new();
        }
        let tr = lang.starts_with("tr");
        let name = lot.0.rsplit('_').next().unwrap_or("").to_uppercase();
        let text = match tip {
            "outbid" => {
                if tr {
                    format!("Açık artırma: {name} teklifin geçildi.")
                } else {
                    format!("Auction: you were outbid on {name}.")
                }
            }
            "ending" => {
                let min = extra.get("min").and_then(Value::as_i64).unwrap_or(0);
                if tr {
                    format!("Açık artırma: {name} için {min} dakika kaldı.")
                } else {
                    format!("Auction: {min} minutes left for {name}.")
                }
            }
            _ => {
                if tr {
                    format!("Açık artırma: {name} otomatik teklif sınırına ulaştı.")
                } else {
                    format!("Auction: {name} reached the auto-bid limit.")
                }
            }
        };
        vec![Shop::screen(&text)]
    }

    /// `auto`: the auto bids and the end alarms (the session's tick).
    #[allow(clippy::too_many_arguments)]
    pub fn auto(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &lo_core::settings::Settings,
        p: &mut Profile,
        now: f64,
        lang: &str,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        Self::ensure(p);
        let mut msgs = Vec::new();
        let alarms = p.d["auction"]["alarms"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (key, a) in alarms {
            let (kind, loot) = key.split_once('|').unwrap_or((key.as_str(), ""));
            let Some(lot) = self.lots().into_iter().find(|l| l.2 == kind && l.0 == loot) else {
                continue;
            };
            let end = self.period_end(kind, now);
            let min = a.get("min").and_then(Value::as_i64).unwrap_or(0);
            if min > 0
                && (end as f64 - now) <= (min * 60) as f64
                && a.get("last").and_then(Value::as_i64) != Some(end)
            {
                p.d["auction"]["alarms"][key.as_str()]["last"] = json!(end);
                p.mark_dirty();
                let mut extra = serde_json::Map::new();
                extra.insert("min".into(), json!(1.max((end as f64 - now) as i64 / 60)));
                msgs.extend(self.event(p, "ending", &lot, true, extra, lang, now));
            }
        }
        let autos = p.d["auction"]["auto"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (key, r) in autos {
            let (kind, loot) = key.split_once('|').unwrap_or((key.as_str(), ""));
            let Some(lot) = self.lots().into_iter().find(|l| l.2 == kind && l.0 == loot) else {
                continue;
            };
            if self.owned(shop, items, settings, p, loot)
                && self.bid_time(p, kind, loot, now).is_none()
            {
                continue;
            }
            let end = self.period_end(kind, now);
            if (end as f64 - now) <= LAST_SEC as f64 || self.top(settings, p, &lot, now).1 {
                continue;
            }
            let price = self.next_bid(settings, p, &lot, now);
            let maximum = r.get("maximum").and_then(Value::as_i64).unwrap_or(0);
            if price > maximum {
                if r.get("reported").and_then(Value::as_i64) != Some(end) {
                    p.d["auction"]["auto"][key.as_str()]["reported"] = json!(end);
                    p.mark_dirty();
                    let mut extra = serde_json::Map::new();
                    extra.insert("maximum".into(), json!(maximum));
                    extra.insert("required".into(), json!(price));
                    msgs.extend(self.event(p, "auto_limit", &lot, true, extra, lang, now));
                }
                continue;
            }
            let f = json!({"type": kind, "lootId": loot, "price": price});
            let out = self.bid(shop, items, settings, p, &f, now, log);
            let success = out.first().is_some_and(|(n, f)| {
                n == "AuctionBidCommand" && f["success"].as_bool() == Some(true)
            });
            if success {
                log(&format!(
                    "   auction auto bid: {loot} {price} (maximum {maximum})"
                ));
                let mut extra = serde_json::Map::new();
                extra.insert("price".into(), json!(price));
                msgs.extend(self.event(p, "auto_bid", &lot, false, extra, lang, now));
                msgs.extend(out.into_iter().skip(1));
            }
        }
        msgs
    }

    /// `outbid`: the bids outbid during the period are refunded at once and their record dropped.
    #[allow(clippy::too_many_arguments)]
    pub fn outbid(
        &self,
        settings: &lo_core::settings::Settings,
        p: &mut Profile,
        now: f64,
        gain: &mut dyn FnMut(&mut Profile, &str, i64),
        mail: &mut Mail<'_>,
        lang: &str,
        log: &dyn Fn(&str),
    ) -> (Vec<Msg>, bool) {
        Self::ensure(p);
        let me = p.user_id().unwrap_or(0);
        let mut msgs = Vec::new();
        let mut back = false;
        let bids = p.d["auction"]["bids"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (key, b) in bids {
            let (kind, loot) = key.split_once('|').unwrap_or((key.as_str(), ""));
            let Some(lot) = self.lots().into_iter().find(|l| l.2 == kind && l.0 == loot) else {
                continue;
            };
            let end_time = b.get("end_time").and_then(Value::as_i64).unwrap_or(0);
            if (end_time as f64) <= now {
                continue;
            }
            let bid = b.get("bid").and_then(Value::as_i64).unwrap_or(0);
            let time = b.get("time").and_then(Value::as_i64).unwrap_or(0);
            let riv = self
                .rival(
                    &lot,
                    end_time,
                    now,
                    Some((bid, time)),
                    self.rival_level(settings),
                )
                .0;
            let other = self.best(&lot, end_time, me);
            let first = other.is_some_and(|o| o.bid > bid || o.bid == bid && o.time < time);
            if riv <= bid && !first {
                continue;
            }
            p.d["auction"]["bids"]
                .as_object_mut()
                .expect("bids")
                .shift_remove(&key);
            p.mark_dirty();
            gain(p, "credits", bid);
            log(&format!(
                "   auction bid outbid: {loot} ({bid} credits back)"
            ));
            if Self::mail_on(p) {
                msgs.extend(mail(p, loot, kind, bid, 1));
            }
            let screen = p.d["auction"]["alarms"]
                .get(&key)
                .and_then(|a| a.get("when_outbid"))
                .is_some_and(lo_core::settings::truthy);
            let mut extra = serde_json::Map::new();
            extra.insert("price".into(), json!(bid));
            extra.insert(
                "auto".into(),
                json!(p.d["auction"]["auto"].get(&key).is_some()),
            );
            msgs.extend(self.event(p, "outbid", &lot, screen, extra, lang, now));
            back = true;
        }
        (msgs, back)
    }

    /// `settle`: the ended periods' bids (won item, lost bid) and the outbid refunds.
    #[allow(clippy::too_many_arguments)]
    pub fn settle(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &lo_core::settings::Settings,
        p: &mut Profile,
        now: f64,
        reward: &mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
        gain: &mut dyn FnMut(&mut Profile, &str, i64),
        money: &mut dyn FnMut(&Profile) -> Vec<Msg>,
        mail: &mut Mail<'_>,
        lang: &str,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        self.post_player(p);
        let (mut msgs, back) = self.outbid(settings, p, now, gain, mail, lang, log);
        let me = p.user_id().unwrap_or(0);
        let bids = p.d["auction"]["bids"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        for (key, b) in bids {
            let end_time = b.get("end_time").and_then(Value::as_i64).unwrap_or(0);
            if (end_time as f64) > now {
                continue;
            }
            let (kind, loot) = key.split_once('|').unwrap_or((key.as_str(), ""));
            let lot = self.lots().into_iter().find(|l| l.2 == kind && l.0 == loot);
            p.d["auction"]["bids"]
                .as_object_mut()
                .expect("bids")
                .shift_remove(&key);
            p.mark_dirty();
            let bid = b.get("bid").and_then(Value::as_i64).unwrap_or(0);
            let time = b.get("time").and_then(Value::as_i64).unwrap_or(0);
            let Some(lot) = lot else {
                gain(p, "credits", bid);
                continue;
            };
            let span = span(kind);
            let (mut riv, mut rname, mut rid) = self.rival(
                &lot,
                end_time,
                end_time as f64,
                Some((bid, time)),
                self.rival_level(settings),
            );
            // the best pilot, once per period
            let won = self.hall().results.get(&(key.clone(), end_time)).cloned();
            let won = won.unwrap_or_else(|| {
                let name = p.d["pilot"]["userName"].as_str().unwrap_or("").to_string();
                let own = Offer {
                    bid,
                    time,
                    name,
                    uid: me,
                };
                let other = self.best(&lot, end_time, me);
                let first = other
                    .filter(|o| (o.bid, -o.time) >= (bid, -time))
                    .unwrap_or(own);
                let mut hall = self.hall();
                hall.results.insert((key.clone(), end_time), first.clone());
                first
            });
            if won.uid != me && won.bid > riv {
                (riv, rname, rid) = (won.bid, won.name, won.uid);
            }
            if bid <= riv || won.uid != me {
                gain(p, "credits", bid);
                let date = stamp(end_time - span);
                if let Some(h) = p.d["auction"]["history"].as_array_mut() {
                    h.insert(
                        0,
                        json!({"group": lot.1, "who": rid, "bid": riv, "date": date,
                               "loot": loot, "type": kind, "name": rname}),
                    );
                    let limit = self.d["history_limit"].as_i64().unwrap_or(20) as usize;
                    h.truncate(limit);
                }
                p.mark_dirty();
                log(&format!(
                    "   auction lost: {loot} ({rname} {riv} credits; {bid} of the bid back)"
                ));
                if Self::mail_on(p) {
                    msgs.extend(mail(p, loot, kind, bid, 1));
                }
                let mut extra = serde_json::Map::new();
                extra.insert("price".into(), json!(riv));
                extra.insert("name".into(), json!(rname));
                msgs.extend(self.event(p, "lost", &lot, false, extra, lang, now));
                continue;
            }
            if self.owned(shop, items, settings, p, loot) {
                gain(p, "credits", bid);
                log(&format!(
                    "   auction won but already owned: {loot} ({bid} credits back)"
                ));
                if Self::mail_on(p) {
                    msgs.extend(mail(p, loot, kind, bid, 1));
                }
                continue;
            }
            let name = p.d["pilot"]
                .get("userName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let date = stamp(end_time - span);
            let uid = p.user_id().unwrap_or(0);
            if let Some(h) = p.d["auction"]["history"].as_array_mut() {
                h.insert(
                    0,
                    json!({"group": lot.1, "who": uid, "bid": bid,
                           "date": date, "loot": loot, "type": kind, "name": name}),
                );
                let limit = self.d["history_limit"].as_i64().unwrap_or(20) as usize;
                h.truncate(limit);
            }
            p.mark_dirty();
            log(&format!(
                "   auction won: {loot} x{} ({bid} credits)",
                lot.3
            ));
            msgs.extend(reward(p, loot, lot.3));
            if Self::mail_on(p) {
                msgs.extend(mail(p, loot, kind, bid, 2));
            }
            let mut extra = serde_json::Map::new();
            extra.insert("price".into(), json!(bid));
            msgs.extend(self.event(p, "won", &lot, false, extra, lang, now));
        }
        if !msgs.is_empty() || back {
            self.post_player(p);
            msgs.extend(money(p));
        }
        msgs
    }

    /// `list_cmd`: `AuctionListCommand`, then the confirmation-mail flag.
    pub fn list_cmd(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &lo_core::settings::Settings,
        p: &Profile,
        now: f64,
    ) -> Vec<Msg> {
        let lots = self.lots();
        let list: Vec<Value> = lots
            .iter()
            .filter(|l| !self.owned(shop, items, settings, p, &l.0))
            .map(|l| self.data(shop, items, settings, p, l, now))
            .collect();
        let my_bids: Vec<Value> = lots
            .iter()
            .filter(|l| self.bid_of(p, &l.2, &l.0, now) > 0)
            .map(|l| self.data(shop, items, settings, p, l, now))
            .collect();
        let flag = p.d["auction"]
            .get("confirm_mail")
            .is_some_and(lo_core::settings::truthy);
        let history: Vec<Value> = self
            .history(settings, p, now)
            .iter()
            .map(|h| {
                json!({"_": "AuctionHistoryCommand", "group": h["group"],
                       "winnerId": h["who"], "currendBid": h["bid"],
                       "auctionStartTime": h["date"], "lootId": h["loot"],
                       "type": h["type"], "winnerName": h["name"]})
            })
            .collect();
        vec![
            (
                "AuctionListCommand".to_string(),
                json!({
                    "weekSubSec": self.period_end("week", now) - now as i64,
                    "hourSubSec": self.period_end("hour", now) - now as i64,
                    "daySubSec": self.period_end("day", now) - now as i64,
                    "historyList": history,
                    "myBidList": my_bids,
                    "auctionList": list,
                }),
            ),
            ("GetNamFlagCommand".to_string(), json!({"open": flag})),
        ]
    }

    /// `panel_channel.auction`: the panel's Auction page.
    pub fn panel(
        &self,
        shop: &Shop,
        items: &ItemData,
        settings: &lo_core::settings::Settings,
        p: &mut Profile,
        now: f64,
    ) -> Value {
        Self::ensure(p);
        let p = &*p;
        let mut lots = Vec::new();
        for lot in self.lots() {
            let (loot, group, kind, count, instant, price) = &lot;
            if self.owned(shop, items, settings, p, loot)
                && self.bid_time(p, kind, loot, now).is_none()
            {
                continue;
            }
            let d = self.data(shop, items, settings, p, &lot, now);
            let key = format!("{kind}|{loot}");
            lots.push(json!({
                "type": kind, "loot": loot, "group": group, "count": count, "instant": *instant && *price != 0,
                "price": self.unit_price(shop, items, p, loot, *price), "highest": d["highestBid"],
                "highest_name": d["highestBidderName"], "mine": d["myBid"], "leading": self.top(settings, p, &lot, now).1,
                "next": self.next_bid(settings, p, &lot, now), "auto": p.d["auction"]["auto"].get(&key),
                "alarm": p.d["auction"]["alarms"].get(&key),
            }));
        }
        let left = |kind: &str| self.period_end(kind, now) - now as i64;
        let events = p.d["auction"]["events"].as_array();
        json!({
            "lots": lots, "remaining": {"hour": left("hour"), "day": left("day"), "week": left("week")},
            "increase": self.d["increase"], "min_value": self.d["min_bid"],
            "history": self.history(settings, p, now).into_iter().take(30).collect::<Vec<_>>(),
            "events": events.map(|e| &e[..e.len().min(30)]).unwrap_or_default(),
            "rival": self.rival_level(settings), "uid": p.user_id(),
        })
    }

    /// A lot's lowest valid bid, or `None` when it is unknown or the player leads (`panel_channel.all_`).
    pub fn to_join(
        &self,
        settings: &lo_core::settings::Settings,
        p: &Profile,
        kind: &str,
        loot: &str,
        now: f64,
    ) -> Option<i64> {
        let lot = self
            .lots()
            .into_iter()
            .find(|l| l.2 == kind && l.0 == loot)?;
        let leads = self.top(settings, p, &lot, now).1;
        (!leads).then(|| self.next_bid(settings, p, &lot, now))
    }

    /// `panel_channel.rule`: an auto-bid (`auto`) or alarm (`alarms`) rule of a lot; `false` for an unknown lot.
    pub fn set_rule(&self, p: &mut Profile, area: &str, b: &Value) -> bool {
        let text = |k: &str| b[k].as_str().unwrap_or("");
        let (kind, loot) = (text("type"), text("loot"));
        if !self.lots().iter().any(|l| l.2 == kind && l.0 == loot) {
            return false;
        }
        let number = |k: &str| num(&b[k]).unwrap_or(0.0) as i64;
        let rule = if area == "auto" {
            let maximum = number("maximum").max(0);
            (maximum >= self.d["min_bid"].as_i64().unwrap_or(0))
                .then(|| json!({"maximum": maximum}))
        } else {
            let outbid = lo_core::settings::truthy(&b["when_outbid"]);
            let min = number("min").clamp(0, 10080);
            (outbid || min > 0).then(|| json!({"when_outbid": outbid, "min": min}))
        };
        Self::ensure(p);
        let key = format!("{kind}|{loot}");
        if let Some(rules) = p.d["auction"][area].as_object_mut() {
            match rule {
                Some(r) => {
                    rules.insert(key, r);
                }
                None => {
                    rules.shift_remove(&key);
                }
            }
        }
        p.mark_dirty();
        true
    }

    /// `GET /auction/events`: the events after this number.
    pub fn events_after(p: &Profile, last: i64) -> Vec<Value> {
        let all = p.d["auction"].get("events").and_then(Value::as_array);
        let new = |e: &&Value| e["no"].as_i64().unwrap_or(0) > last;
        all.into_iter().flatten().filter(new).cloned().collect()
    }

    /// `bid_rec`/`bid_of`: the player's bid in this period (0 when none).
    pub fn bid_of(&self, p: &Profile, kind: &str, loot: &str, now: f64) -> i64 {
        let key = format!("{kind}|{loot}");
        let b = &p.d["auction"]["bids"][&key];
        if b.get("end_time").and_then(num) == Some(self.period_end(kind, now) as f64) {
            b.get("bid").and_then(Value::as_i64).unwrap_or(0)
        } else {
            0
        }
    }
}

/// `'{:,}'.format(n)`: thousands separators.
fn thousands(n: i64) -> String {
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// A rival's plan for a period (`auction.plan`).
pub struct Plan {
    pub budget: i64,
    pub steps: Vec<(f64, i64)>,
    pub name: String,
    pub id: i64,
    pub seed: String,
    outbids: bool,
    reaction: (f64, f64),
}

/// The rival answers at the latest this long before the period ends.
const LAST_SEC: i64 = 5;

/// Python's `round(v, -4)`: to the nearest ten thousand (ties to even).
fn round4(v: f64) -> i64 {
    (v / 10000.0).round_ties_even() as i64 * 10000
}

/// `stamp`: the UTC time text of the history (`time.gmtime`).
pub fn stamp(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|d| d.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}
