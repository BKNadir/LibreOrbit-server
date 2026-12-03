//! Uridium Bank (OpenOrbit's `bank.py`, data `bank.json`): every uridium earned in the game is mirrored into the bank
//! (up to the maximum, the panel's "Uridium Bank maximum" setting `bank_maximum`, game value 34,500); the
//! accumulation is bought for credits once it reaches the minimum.

use crate::bundles::Msg;
use crate::items::ItemData;
use crate::shop::Shop;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::json;
use std::sync::Arc;

pub struct Bank {
    settings: Arc<Settings>,
    pub credit_price: i64,
    pub min_value: i64,
}

impl Bank {
    pub fn load(data: &GameData, settings: Arc<Settings>) -> Result<Bank, String> {
        let b = data
            .raw("bank.json")
            .map_err(|e| format!("bank.json: {e}"))?;
        Ok(Bank {
            settings,
            credit_price: b["credit_price"].as_i64().unwrap_or(0),
            min_value: b["min_value"].as_i64().unwrap_or(0),
        })
    }

    /// `maximum()`: the bank's maximum accumulation (the panel's Uridium Bank maximum).
    pub fn maximum(&self) -> i64 {
        self.settings.level("bank_maximum")
    }

    /// `value(p)`: the accumulation.
    pub fn value(p: &Profile) -> i64 {
        p.d.get("bank").and_then(num).unwrap_or(0.0) as i64
    }

    /// `accrue(p, n, reason)`: earned uridium also accumulates in the bank (the bank itself and selling do not).
    pub fn accrue(&self, p: &mut Profile, n: i64, reason: Option<&str>) {
        if n <= 0 || reason.is_some_and(|r| r.starts_with("uridium_bank") || r.starts_with("sell"))
        {
            return;
        }
        let v = (Self::value(p) + n).min(self.maximum());
        p.d["bank"] = json!(v);
        p.mark_dirty();
    }

    pub fn price(&self, p: &Profile) -> i64 {
        Self::value(p) * self.credit_price
    }

    /// `info_cmd`: the bank window's data.
    pub fn info_cmd(&self, p: &Profile) -> Msg {
        let v = Self::value(p);
        (
            "UridiumBankInfoCommand".to_string(),
            json!({
                "maxValue": self.maximum(), "textKey": "", "secondsLeft": -1,
                "price": if v >= self.min_value { format!("{} C", self.price(p)) } else { String::new() },
                "imgKey": "", "currentValue": v,
            }),
        )
    }

    /// `claim`: the accumulation turns into uridium and the bank empties (when the credits suffice).
    pub fn claim(
        &self,
        shop: &Shop,
        items: &ItemData,
        p: &mut Profile,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        let v = Self::value(p);
        let cost = self.price(p);
        let credits = p.d["pilot"].get("credits").and_then(num).unwrap_or(0.0) as i64;
        if v < self.min_value || credits < cost {
            log(&format!(
                "   Uridium Bank: could not claim (accumulated {v}, credits {credits} / {cost})"
            ));
            return vec![self.info_cmd(p)];
        }
        crate::ranks::gain_currency(p, "credits", -cost, Some("title_uridium_bank"), "");
        crate::ranks::gain_currency(p, "uridium", v, Some("title_uridium_bank"), "");
        p.d["bank"] = json!(0);
        p.mark_dirty();
        log(&format!("   Uridium Bank: {v} U claimed ({cost} credits)"));
        let mut msgs = shop.money_msgs(items, p);
        msgs.push(self.info_cmd(p));
        msgs
    }
}
