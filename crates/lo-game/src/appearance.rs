//! A player's ship in the other players' clients (`game.Session.appearance`).

use crate::bundles::Msg;
use crate::{
    achievement::Achievement, admin_mode, items::ItemData, login_markers, ship_module::ShipModules,
    shop::Shop, stats,
};
use lo_core::settings::Settings;
use lo_save::Profile;
use serde_json::{Value, json};

/// The ship, its title, drones and modules; the place is filled in by the map. `host`: the server's own player, the only one
/// admin mode is for.
#[allow(clippy::too_many_arguments)]
pub fn appearance(
    items: &ItemData,
    modules: &ShipModules,
    settings: &Settings,
    achievement: &Achievement,
    shop: &Shop,
    p: &mut Profile,
    host: bool,
    cloaked: bool,
) -> Vec<Msg> {
    let admin = host && admin_mode::is_open(settings);
    let look = admin.then(|| admin_mode::admin_ship(settings)).flatten();
    let (pl, ship) = (&p.d["pilot"], &p.d["ship"]);
    let or = |v: &Value, k: &str, d: Value| v.get(k).cloned().unwrap_or(d);
    let create = json!({
        "userId": p.user_id().unwrap_or(0),
        "typeId": look.map_or_else(|| or(ship, "typeId", json!("ship_liberator")), |l| json!(l)),
        "expansionStage": p.d.get("expansion_stage").cloned().unwrap_or(json!(1)),
        "clanTag": or(pl, "clanTag", json!("")),
        "userName": or(pl, "userName", json!("")),
        "x": 0, "y": 0,
        "factionId": or(pl, "factionId", json!(0)),
        "clanId": or(pl, "clanId", json!(0)),
        "dailyRank": if admin { json!(admin_mode::BADGE) } else { or(pl, "dailyRank", json!(0)) },
        "warnBox": false,
        "clanDiplomacy": {"_": "ClanRelationModule", "type": 0},
        "galaxyGatesDone": login_markers::rings(p),
        "useSystemFont": or(pl, "useSystemFont", json!(true)),
        "npc": false,
        "cloaked": cloaked,
        "motherShipId": 0, "positionIndex": 0, "designSet": "", "modifier": [],
        "minimapStrategyModule": {"_": "MinimapStrategyModule", "minimapStrategy": 0},
        "specialNpcType": "",
    });
    let mut out = vec![("ShipCreateCommand".to_string(), create)];
    out.extend(achievement.title_msgs(p, items));
    out.extend(shop.drone_msgs(items, p));
    out.push(stats::module_update(items, modules, p));
    out
}
