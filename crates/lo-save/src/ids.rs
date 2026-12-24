//! Player ids inside a save (`multiplayer.convert_ids`): a player who shares the server's id gets a temporary one in memory.

use serde_json::Value;

const USER_ID_KEYS: [&str; 7] = [
    "who",
    "uid",
    "sender_id",
    "recipient_ids",
    "alici_idler",
    "memberId",
    "newLeaderId",
];

/// Replaces the player id `old` by `new` in the fields that hold a player id: map, company, clan and quest ids are not touched.
pub fn convert_ids(x: &mut Value, old: i64, new: i64) {
    let same = |v: &Value| v.as_i64() == Some(old) || v.as_f64() == Some(old as f64);
    match x {
        Value::Object(m) => {
            for (k, v) in m.iter_mut() {
                let low = k.to_lowercase();
                let has_id = USER_ID_KEYS.contains(&k.as_str())
                    || low.ends_with("userid")
                    || low.ends_with("userids");
                if has_id && same(v) {
                    *v = Value::from(new);
                    continue;
                }
                if has_id && let Value::Array(a) = v {
                    for e in a.iter_mut().filter(|e| same(e)) {
                        *e = Value::from(new);
                    }
                }
                convert_ids(v, old, new);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|e| convert_ids(e, old, new)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_player_ids_change() {
        let mut d = json!({"pilot": {"userId": 7, "clanId": 7}, "position": {"mapId": 7}, "mail": [{"sender_id": 7, "recipient_ids": [7, 8]}],
                           "news": [{"who": 7, "text": "7"}], "auction": {"balanceUserId": 7}});
        let first = d.clone();
        convert_ids(&mut d, 7, 9);
        assert_eq!(
            d,
            json!({"pilot": {"userId": 9, "clanId": 7}, "position": {"mapId": 7}, "mail": [{"sender_id": 9, "recipient_ids": [9, 8]}],
                   "news": [{"who": 9, "text": "7"}], "auction": {"balanceUserId": 9}})
        );
        convert_ids(&mut d, 9, 7);
        assert_eq!(d, first);
    }
}
