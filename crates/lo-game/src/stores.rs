//! The event stores (`stores.py`): the shop windows that run on uridium. Mileage Market (tokens from its packs take a discount off its
//! bundles), VIP Merchant Exchange (open once one of its packs is bought), Returnee Login (a campaign after a long absence) and the
//! Pre-Prometheus counter. Their packs are ordinary rows of the shop; [`Stores::bought`] counts them after the purchase.
//!
//! The Return of Hero / A New Hope actions stay silent: not ported yet.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::inventory;
use crate::items::ItemData;
use crate::login_markers::LoginMarkers;
use crate::shop::Shop;
use lo_core::settings::truthy;
use lo_data::GameData;
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

const DAY: f64 = 86400.0;

/// What a store needs from the session: `shop.reward` and `inventory.update_msgs`.
pub struct Session<'a> {
    pub reward: &'a mut dyn FnMut(&mut Profile, &str, i64) -> Vec<Msg>,
    pub update: &'a mut dyn FnMut(&mut Profile, &[String]) -> Vec<Msg>,
    pub log: &'a dyn Fn(&str),
}

pub struct Stores {
    /// `stores.json`.
    d: Value,
}

fn msg(name: &str, f: Value) -> Msg {
    (name.to_string(), f)
}

fn today(now: f64) -> String {
    lo_core::pytime::localtime(now as i64)
        .map(|t| t.at.date().to_string())
        .unwrap_or_default()
}

fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// `[[loot, amount], …]`.
fn pairs(v: &Value) -> Vec<(String, i64)> {
    rows(v)
        .filter_map(|r| Some((r[0].as_str()?.to_string(), num(&r[1])? as i64)))
        .collect()
}

fn int(st: &Map<String, Value>, key: &str) -> i64 {
    st.get(key).and_then(num).unwrap_or(0.0) as i64
}

fn has(st: &Map<String, Value>, list: &str, id: &str) -> bool {
    st.get(list)
        .is_some_and(|l| rows(l).any(|x| x.as_str() == Some(id)))
}

fn push(st: &mut Map<String, Value>, list: &str, id: &str) {
    if let Some(l) = st.entry(list).or_insert_with(|| json!([])).as_array_mut() {
        l.push(json!(id));
    }
}

fn sub<'a>(m: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let v = m.entry(key).or_insert_with(|| json!({}));
    if !v.is_object() {
        *v = json!({});
    }
    v.as_object_mut().expect("object")
}

/// The profile's `stores` record (`Stores.st`).
fn st(p: &mut Profile) -> &mut Map<String, Value> {
    sub(p.d.as_object_mut().expect("profile"), "stores")
}

impl Stores {
    pub fn load(data: &GameData) -> Result<Stores, String> {
        let mut d = data
            .raw("stores.json")
            .map_err(|e| format!("stores.json: {e}"))?;
        // the discount bundles are only in the window: their prices from the market balance
        let prices = data.raw("prices.json").unwrap_or(Value::Null);
        for r in d["mileage"]["discount_packages"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            let row = &prices["prices"][r["lootId"].as_str().unwrap_or("")];
            if row["currency"].as_str() == Some("U") {
                r["uridium"] = row["price"].clone();
            }
        }
        Ok(Stores { d })
    }

    pub fn handles(name: &str) -> bool {
        matches!(
            name,
            "MileageMarketEventBuyRequest"
                | "MileageMarketExchangeRequest"
                | "MileageMarketPackageBuyRequest"
                | "VIPMerchantExchangeBuyRequest"
                | "VIPMerchantExchangeRequest"
                | "ReturneeLoginRewardClaimRequest"
                | "ReturneeLoginBundleBuyRequest"
                | "ReturneeLoginHideUIItemRequest"
                | "EventReturnOfHeroActionRequest"
                | "EventANewHopeActionRequest"
        )
    }

    fn calendar(&self, store: &str) -> &str {
        self.d[store]["calendar"].as_str().unwrap_or("")
    }

    fn days(&self, key: &str) -> f64 {
        num(&self.d["returnee"][key]).unwrap_or(0.0) * DAY
    }

    /// Whether the store's shop packs contain this item (`MM_COIN`, `VIP_PKG`, ...).
    fn sells(&self, store: &str, list: &str, loot: &str) -> bool {
        rows(&self.d[store][list]).any(|r| r["lootId"].as_str() == Some(loot))
    }

    /// `part`: an event's section of the record, reset when the event's period changes.
    fn part<'a>(
        p: &'a mut Profile,
        cal: &EventCalendar,
        key: &str,
        event: &str,
        now: f64,
    ) -> &'a mut Map<String, Value> {
        let tag = match cal.period(event, now) {
            Some((start, _)) => format!("{}", start as i64),
            None if cal.is_active(event, now) => "on".to_string(),
            None => String::new(),
        };
        if sub(st(p), key).get("period").and_then(Value::as_str) != Some(tag.as_str()) {
            let s = sub(st(p), key);
            s.clear();
            s.insert("period".into(), json!(tag));
            p.mark_dirty();
        }
        sub(st(p), key)
    }

    /// The event's packs bought in this period (`part('alinan_' + event)`).
    fn bought_part<'a>(
        p: &'a mut Profile,
        cal: &EventCalendar,
        event: &str,
        now: f64,
    ) -> &'a mut Map<String, Value> {
        Self::part(p, cal, &format!("alinan_{event}"), event, now)
    }

    /// `bought`: after a shop purchase, the once-only rows and the stores' counters -> messages. `entry`: the row's `extra_entry`.
    #[allow(clippy::too_many_arguments)]
    pub fn bought(
        &self,
        items: &ItemData,
        p: &mut Profile,
        cal: &EventCalendar,
        entry: Option<&Value>,
        loot: &str,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let mileage = self.sells("mileage", "token_packages", loot);
        let vip = self.sells("vip", "packages", loot);
        let pre_bf = self.sells("pre_bf", "packages", loot);
        let row_event = entry
            .filter(|e| e.get("once").is_some_and(truthy))
            .and_then(|e| e.get("calendar"))
            .and_then(Value::as_str)
            .filter(|e| *e != "returnee");
        let event = if mileage {
            Some(self.calendar("mileage"))
        } else if vip {
            Some(self.calendar("vip"))
        } else if pre_bf {
            Some(self.calendar("pre_bf"))
        } else {
            row_event
        };
        if let Some(ev) = event {
            push(Self::bought_part(p, cal, ev, now), "entries", loot);
        } else if self.sells("returnee", "packages", loot)
            || self.sells("stellar", "packages", loot)
        {
            push(st(p), "one_time", loot);
        } else {
            return Vec::new();
        }
        p.mark_dirty();
        let mut msgs = Vec::new();
        if mileage && cal.is_active(self.calendar("mileage"), now) {
            msgs.push(self.mileage_info(items, p, cal, now));
        }
        if vip && cal.is_active(self.calendar("vip"), now) {
            let n = self.vip_bought(p, cal, now);
            msgs.push(msg(
                "VIPMerchantExchangePackageUpdateCommand",
                json!({"packagesBought": n}),
            ));
            msgs.push(self.vip_info(items, p, cal, now));
        }
        if pre_bf {
            msgs.push(self.pre_bf_info(p, cal, now));
        }
        log(&format!("   shop: {loot} bought"));
        msgs
    }

    // ------------------------------------------------------------ Mileage Market

    fn mileage_part<'a>(
        &self,
        p: &'a mut Profile,
        cal: &EventCalendar,
        now: f64,
    ) -> &'a mut Map<String, Value> {
        Self::part(p, cal, "mileage", self.calendar("mileage"), now)
    }

    fn token(&self) -> String {
        self.d["mileage"]["token"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }

    fn mileage_info(
        &self,
        items: &ItemData,
        p: &mut Profile,
        cal: &EventCalendar,
        now: f64,
    ) -> Msg {
        let mm = &self.d["mileage"];
        let part = self.mileage_part(p, cal, now).clone();
        let packs: Vec<Value> = rows(&mm["discount_packages"])
            .map(|r| {
                let id = r["id"].as_str().unwrap_or("");
                let steps = part.get("discount").and_then(|d| d.get(id)).and_then(num);
                // the client reads the price from the first number of the text and fills %PRICE% with the discounted value: the
                // invisible <link> carries the number
                json!({"_": "MileageMarketPackageModule",
                       "packagePrice": format!("<link={}>%PRICE% U.</link>", num(&r["uridium"]).unwrap_or(0.0) as i64),
                       "isBought": has(&part, "claimed", id), "imageKey": id, "maxDiscountSteps": mm["max_steps"],
                       "claimedDiscountSteps": steps.unwrap_or(0.0) as i64, "packageId": id,
                       "discountPerStep": num(&mm["step_percent"]).unwrap_or(0.0),
                       "priority": r.get("priority").and_then(num).unwrap_or(0.0) as i64})
            })
            .collect();
        let ids: Vec<&Value> = rows(&mm["token_packages"]).map(|r| &r["id"]).collect();
        msg(
            "MileageMarketInfoCommand",
            json!({"coinCount": inventory::count(items, p, &self.token()), "exchangePackages": packs, "packageList": ids,
                   "timeToEventEnd": cal.time_left(self.calendar("mileage"), now) as f64}),
        )
    }

    fn mileage_refused() -> Vec<Msg> {
        vec![msg("MileageMarketInsufficientResourcesCommand", json!({}))]
    }

    fn mileage_pack(&self, id: &str) -> Option<&Value> {
        rows(&self.d["mileage"]["discount_packages"]).find(|r| r["id"].as_str() == Some(id))
    }

    /// `mm_exchange`: tokens for a bundle's discount steps.
    fn mileage_exchange(
        &self,
        f: &Value,
        items: &ItemData,
        p: &mut Profile,
        cal: &EventCalendar,
        now: f64,
        s: &mut Session,
    ) -> Vec<Msg> {
        let id = f["packageId"].as_str().unwrap_or("").to_string();
        let steps = num(&f["claimedDiscountSteps"]).unwrap_or(0.0) as i64;
        let token = self.token();
        let max = num(&self.d["mileage"]["max_steps"]).unwrap_or(0.0) as i64;
        let part = self.mileage_part(p, cal, now);
        let used = int(sub(part, "discount"), &id) != 0 || has(part, "claimed", &id);
        if self.mileage_pack(&id).is_none()
            || used
            || !(1..=max.min(inventory::count(items, p, &token))).contains(&steps)
            || inventory::spend(
                items,
                p,
                &[(token.clone(), steps)],
                "buy_SPECIAL",
                "mileage",
            )
            .is_none()
        {
            return Self::mileage_refused();
        }
        sub(self.mileage_part(p, cal, now), "discount").insert(id.clone(), json!(steps));
        p.mark_dirty();
        (s.log)(&format!("   Mileage Market: {id}: {steps} tokens"));
        let mut out = vec![
            msg(
                "MileageMarketPackageUpdateCommand",
                json!({"isBought": false, "claimedDiscountSteps": steps, "packageID": id}),
            ),
            msg(
                "MileageMarketInfoUpdateCommand",
                json!({"coinCount": inventory::count(items, p, &token)}),
            ),
            self.mileage_info(items, p, cal, now),
        ];
        out.extend((s.update)(p, &[token]));
        out
    }

    /// `mm_buy`: a discounted bundle, once per event.
    #[allow(clippy::too_many_arguments)]
    fn mileage_buy(
        &self,
        f: &Value,
        shop: &Shop,
        items: &ItemData,
        p: &mut Profile,
        cal: &EventCalendar,
        now: f64,
        s: &mut Session,
    ) -> Vec<Msg> {
        let id = f["packageId"].as_str().unwrap_or("").to_string();
        let part = self.mileage_part(p, cal, now);
        let steps = int(sub(part, "discount"), &id);
        let claimed = has(part, "claimed", &id);
        let Some(r) = self.mileage_pack(&id).filter(|_| steps != 0 && !claimed) else {
            return Self::mileage_refused();
        };
        let percent = steps as f64 * num(&self.d["mileage"]["step_percent"]).unwrap_or(0.0);
        let cost = ((1.0 - percent / 100.0) * num(&r["uridium"]).unwrap_or(0.0)) as i64;
        let need = [("currency_uridium".to_string(), cost)];
        if inventory::spend(items, p, &need, "buy_SPECIAL", "mileage").is_none() {
            return Self::mileage_refused();
        }
        push(self.mileage_part(p, cal, now), "claimed", &id);
        p.mark_dirty();
        let mut out = Vec::new();
        for (loot, n) in pairs(&r["contents"]) {
            out.extend((s.reward)(p, &loot, n));
        }
        (s.log)(&format!(
            "   Mileage Market: {id} {cost} U ({percent}% discount)"
        ));
        out.push(msg(
            "MileageMarketPackageUpdateCommand",
            json!({"isBought": true, "claimedDiscountSteps": steps, "packageID": id}),
        ));
        out.push(self.mileage_info(items, p, cal, now));
        out.extend(shop.money_msgs(items, p));
        out
    }

    // ------------------------------------------------------------ VIP Merchant Exchange

    fn vip_bought(&self, p: &mut Profile, cal: &EventCalendar, now: f64) -> usize {
        Self::bought_part(p, cal, self.calendar("vip"), now)
            .get("entries")
            .map_or(0, |e| rows(e).count())
    }

    fn vip_info(&self, items: &ItemData, p: &mut Profile, cal: &EventCalendar, now: f64) -> Msg {
        let done = sub(
            Self::part(p, cal, "vip", self.calendar("vip"), now),
            "exchange",
        )
        .clone();
        let item = |loot: &str, n: i64| {
            json!({"_": "VIPMerchantExchangeItemModule", "amount": n, "lootId": loot,
                   "amountOwned": inventory::count(items, p, loot) as f64})
        };
        let list: Vec<Value> = rows(&self.d["vip"]["exchange"])
            .map(|r| {
                let loot = r["reward"][0].as_str().unwrap_or("");
                let costs: Vec<Value> = pairs(&r["charge"])
                    .iter()
                    .map(|(l, n)| item(l, *n))
                    .collect();
                json!({"_": "VIPMerchantExchangeModule", "claimLimit": r["cap"], "priority": r["order"],
                       "isSpecial": truthy(&r["special"]), "reward": item(loot, r["reward"][1].as_i64().unwrap_or(0)),
                       "costs": costs, "claimCount": int(&done, loot)})
            })
            .collect();
        let ids: Vec<&Value> = rows(&self.d["vip"]["packages"]).map(|r| &r["id"]).collect();
        msg(
            "VIPMerchantExchangeInfoCommand",
            json!({"timeToEventEnd": cal.time_left(self.calendar("vip"), now) as f64,
                   "packagesBought": self.vip_bought(p, cal, now), "exchangeList": list, "packageList": ids}),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn vip_exchange(
        &self,
        f: &Value,
        shop: &Shop,
        items: &ItemData,
        p: &mut Profile,
        cal: &EventCalendar,
        now: f64,
        s: &mut Session,
    ) -> Vec<Msg> {
        let loot = f["lootId"].as_str().unwrap_or("").to_string();
        let row = rows(&self.d["vip"]["exchange"]).find(|r| r["reward"][0].as_str() == Some(&loot));
        let event = self.calendar("vip");
        let done = int(
            sub(Self::part(p, cal, "vip", event, now), "exchange"),
            &loot,
        );
        let refused = || {
            vec![msg(
                "VIPMerchantExchangeInsufficientResourcesCommand",
                json!({}),
            )]
        };
        let Some(r) = row else {
            return refused();
        };
        let cap = r["cap"].as_i64().unwrap_or(0);
        let charge = pairs(&r["charge"]);
        if self.vip_bought(p, cal, now) == 0
            || (cap > 0 && done >= cap)
            || inventory::spend(items, p, &charge, "buy_SPECIAL", "vip_exchange").is_none()
        {
            return refused();
        }
        sub(Self::part(p, cal, "vip", event, now), "exchange")
            .insert(loot.clone(), json!(done + 1));
        p.mark_dirty();
        let n = r["reward"][1].as_i64().unwrap_or(0);
        let mut out = (s.reward)(p, &loot, n);
        (s.log)(&format!("   VIP exchange: {loot} x{n} ({})", r["charge"]));
        let paid: Vec<String> = charge.into_iter().map(|(l, _)| l).collect();
        out.extend((s.update)(p, &paid));
        out.extend(shop.money_msgs(items, p));
        out.push(self.vip_info(items, p, cal, now));
        out
    }

    // ------------------------------------------------------------ Returnee Login

    fn returnee(p: &Profile) -> &Value {
        p.d.get("stores")
            .and_then(|s| s.get("returnee"))
            .unwrap_or(&Value::Null)
    }

    fn returnee_mut(p: &mut Profile) -> &mut Map<String, Value> {
        sub(st(p), "returnee")
    }

    /// `returnee_active`: the campaign started, is not hidden and its time is not up.
    pub fn returnee_active(&self, p: &Profile, now: f64) -> bool {
        let s = Self::returnee(p);
        let start = num(&s["start"]).unwrap_or(0.0);
        start != 0.0 && !truthy(&s["off"]) && now < start + self.days("duration_days")
    }

    fn returnee_left(&self, p: &Profile, now: f64) -> f64 {
        let start = num(&Self::returnee(p)["start"]).unwrap_or(0.0);
        (start + self.days("duration_days") - now).max(0.0)
    }

    /// `returnee_check` at login: the campaign starts when the last session is old enough.
    pub fn returnee_check(&self, p: &mut Profile, now: f64, log: &dyn Fn(&str)) {
        if self.returnee_active(p, now) {
            return;
        }
        let last_seen = st(p).get("last_session").and_then(num).unwrap_or(0.0);
        let last = num(&Self::returnee(p)["last_campaign"]).unwrap_or(0.0);
        let level = p.d["pilot"].get("level").and_then(num).unwrap_or(1.0);
        if last_seen == 0.0
            || now - last_seen < self.days("wait_days")
            || now - last < self.days("repeat_days")
            || level < num(&self.d["returnee"]["min_level"]).unwrap_or(1.0)
        {
            return;
        }
        let record = st(p);
        record.insert(
            "returnee".into(),
            json!({"start": now, "welcome": false, "day": 0, "last_day": "", "off": false, "last_campaign": now}),
        );
        if let Some(l) = record.get_mut("one_time").and_then(Value::as_array_mut) {
            l.retain(|x| !self.sells("returnee", "packages", x.as_str().unwrap_or("")));
        }
        p.mark_dirty();
        log("   Returnee Login: campaign started");
    }

    fn returnee_claimable(&self, p: &Profile, now: f64) -> bool {
        let s = Self::returnee(p);
        let days = num(&self.d["returnee"]["calendar_days"]).unwrap_or(0.0) as usize;
        let n = rows(&self.d["returnee"]["calendar_reward"]).count();
        (num(&s["day"]).unwrap_or(0.0) as usize) < days.min(n)
            && s["last_day"].as_str() != Some(today(now).as_str())
    }

    fn returnee_msgs(&self, p: &Profile, now: f64) -> Vec<Msg> {
        let rl = &self.d["returnee"];
        let s = Self::returnee(p);
        let list = |v: &Value, n: usize| -> Vec<Value> {
            pairs(v)
                .into_iter()
                .take(n)
                .map(|(l, n)| json!({"_": "ReturneeLoginItemRewardModule", "amount": n, "lootId": l}))
                .collect()
        };
        let days = num(&rl["calendar_days"]).unwrap_or(0.0) as usize;
        let left = self.returnee_left(p, now);
        vec![
            msg(
                "ReturneeLoginInitialRewardInfoCommand",
                json!({"rewardList": list(&rl["welcome"], usize::MAX), "isClaimable": !truthy(&s["welcome"])}),
            ),
            msg(
                "ReturneeLoginRewardInfoCommand",
                json!({"daysClaimed": num(&s["day"]).unwrap_or(0.0) as i64, "rewardList": list(&rl["calendar_reward"], days),
                       "timeToEndEvent": left, "isClaimable": self.returnee_claimable(p, now)}),
            ),
            msg(
                "ReturneeLoginBundleInfoCommand",
                json!({"timeToEndEvent": left}),
            ),
        ]
    }

    fn returnee_claim(
        &self,
        f: &Value,
        shop: &Shop,
        items: &ItemData,
        p: &mut Profile,
        now: f64,
        s: &mut Session,
    ) -> Vec<Msg> {
        if !self.returnee_active(p, now) {
            return Vec::new();
        }
        let rl = &self.d["returnee"];
        let mut out = Vec::new();
        if !truthy(&f["isClaimDaily"]) {
            if truthy(&Self::returnee(p)["welcome"]) {
                return Vec::new();
            }
            Self::returnee_mut(p).insert("welcome".into(), json!(true));
            p.mark_dirty();
            for (loot, n) in pairs(&rl["welcome"]) {
                out.extend((s.reward)(p, &loot, n));
            }
            out.push(msg(
                "ReturneeLoginInitialRewardClaimableInfoCommand",
                json!({"isClaimable": false}),
            ));
        } else {
            if !self.returnee_claimable(p, now) {
                return Vec::new();
            }
            let day = int(Self::returnee_mut(p), "day");
            let Some((loot, n)) = pairs(&rl["calendar_reward"]).into_iter().nth(day as usize)
            else {
                return Vec::new();
            };
            let record = Self::returnee_mut(p);
            record.insert("day".into(), json!(day + 1));
            record.insert("last_day".into(), json!(today(now)));
            p.mark_dirty();
            out.extend((s.reward)(p, &loot, n));
            (s.log)(&format!("   Returnee Login: day {} {loot} x{n}", day + 1));
            out.push(msg(
                "ReturneeLoginRewardDayInfoCommand",
                json!({"daysClaimed": day + 1, "isClaimable": false}),
            ));
        }
        out.extend(shop.money_msgs(items, p));
        out
    }

    // ------------------------------------------------------------ Pre-Prometheus Day

    fn pre_bf_info(&self, p: &mut Profile, cal: &EventCalendar, now: f64) -> Msg {
        let n = Self::bought_part(p, cal, self.calendar("pre_bf"), now)
            .get("entries")
            .map_or(0, |e| {
                rows(e)
                    .filter_map(Value::as_str)
                    .collect::<HashSet<_>>()
                    .len()
            });
        msg(
            "PreBlackFridaySalesInfoCommand",
            json!({"packBought": n.min(5)}),
        )
    }

    // ------------------------------------------------------------ the session

    /// `login_msgs`: the running stores' windows. An ended Mileage Market takes its tokens back.
    pub fn login_msgs(
        &self,
        items: &ItemData,
        p: &mut Profile,
        cal: &EventCalendar,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let on = |store: &str| cal.is_active(self.calendar(store), now);
        let mut out = Vec::new();
        if on("mileage") {
            out.push(self.mileage_info(items, p, cal, now));
        } else {
            let token = self.token();
            let n = inventory::count(items, p, &token);
            if n > 0 {
                inventory::spend(items, p, &[(token, n)], "buy_SPECIAL", "mileage_ended");
                log(&format!("   Mileage Market ended: {n} tokens deleted"));
            }
        }
        if on("vip") {
            out.push(self.vip_info(items, p, cal, now));
        }
        if self.returnee_active(p, now) {
            out.extend(self.returnee_msgs(p, now));
        }
        if on("pre_bf") {
            out.push(self.pre_bf_info(p, cal, now));
        }
        out
    }

    /// `tick`: the session's last moment, once a minute (what the next login measures the absence from).
    pub fn tick(&self, p: &mut Profile, now: f64) {
        let last = st(p).get("last_session").and_then(num).unwrap_or(0.0);
        if now - last >= 60.0 {
            st(p).insert("last_session".into(), json!(now));
            p.mark_dirty();
        }
    }

    fn open_shop(text: &str) -> Vec<Msg> {
        vec![
            msg(
                "ExpeditionBuyTicketCommand",
                json!({
                    "result": false,
                    "stack": {"_": "BaseStackCommand", "type": 0, "enumBaseKey": 0,
                              "stringBasekey": "", "argsList": []},
                }),
            ),
            Shop::screen(text),
        ]
    }

    /// `stores.window_item`: the menu item's fields with the wanted visibility, none when the layout has no such item.
    fn window_item(
        markers: &LoginMarkers,
        cal: &EventCalendar,
        p: &Profile,
        now: f64,
        item_id: &str,
        visible: bool,
    ) -> Vec<Msg> {
        let ui = markers.ui_layout(p, cal, now, &|_| None, &HashSet::new());
        let item = rows(&ui["featureBars"])
            .flat_map(|bar| rows(&bar["featureBarItems"]))
            .find(|it| it["itemId"].as_str() == Some(item_id));
        let Some(item) = item else {
            return Vec::new();
        };
        let mut f = item.as_object().cloned().unwrap_or_default();
        f.remove("_");
        f.insert("visible".into(), json!(visible));
        f.insert("maximized".into(), json!(false));
        vec![msg("WindowItemCommand", Value::Object(f))]
    }

    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &self,
        name: &str,
        f: &Value,
        shop: &Shop,
        items: &ItemData,
        p: &mut Profile,
        cal: &EventCalendar,
        markers: &LoginMarkers,
        now: f64,
        s: &mut Session,
    ) -> Vec<Msg> {
        match name {
            "MileageMarketEventBuyRequest" => {
                Self::open_shop("Mileage Packs: Shop > Extras (uridium).")
            }
            "VIPMerchantExchangeBuyRequest" => {
                Self::open_shop("VIP Merchant Packs: Shop > Extras (uridium).")
            }
            "ReturneeLoginBundleBuyRequest" => {
                Self::open_shop("Returnee Bundles: Shop > Extras (uridium).")
            }
            "MileageMarketExchangeRequest" => self.mileage_exchange(f, items, p, cal, now, s),
            "MileageMarketPackageBuyRequest" => self.mileage_buy(f, shop, items, p, cal, now, s),
            "VIPMerchantExchangeRequest" => self.vip_exchange(f, shop, items, p, cal, now, s),
            "ReturneeLoginRewardClaimRequest" => self.returnee_claim(f, shop, items, p, now, s),
            // `returnee_hide`: the campaign's window is hidden (off) once its time is up; the menu item goes hidden
            "ReturneeLoginHideUIItemRequest" => {
                let started = num(&Self::returnee(p)["start"]).unwrap_or(0.0) != 0.0;
                if started && self.returnee_left(p, now) < 1.0 {
                    Self::returnee_mut(p).insert("off".into(), json!(true));
                    p.mark_dirty();
                }
                let visible = self.returnee_active(p, now);
                Self::window_item(markers, cal, p, now, "returnee_login", visible)
            }
            _ => Vec::new(),
        }
    }
}
