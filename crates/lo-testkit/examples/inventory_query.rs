//! Answers inventory, upgrades and skill tree queries, for `tools/inventory_diff` (the same queries go to OpenOrbit's
//! `inventory.py`, `upgrades.py` and `skill_tree.py`).
//!
//! `inventory_query <data dir> <queries.json>`: prints one JSON list of answers.

use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::event_calendar::EventCalendar;
use lo_game::inventory;
use lo_game::items::ItemData;
use lo_game::ship_module::ShipModules;
use lo_game::shop::Shop;
use lo_game::skill_tree::SkillTree;
use lo_game::upgrades;
use lo_save::Profile;
use serde_json::Value;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data_dir, queries] = args.as_slice() else {
        eprintln!("usage: inventory_query <data dir> <queries.json>");
        std::process::exit(2);
    };
    let qs: Value =
        serde_json::from_str(&std::fs::read_to_string(queries).expect(queries)).expect(queries);
    let data = GameData::from_env(data_dir);
    let items = ItemData::load(&data).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let tree = SkillTree::load(&data).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let shop = Shop::load(&data).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let settings = Settings::unbound();
    let links = lo_game::map_links::MapLinks::load(&data).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let markers = lo_game::login_markers::LoginMarkers::load(&data).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let modules = ShipModules::load(&data).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let cal =
        EventCalendar::load(&data, std::sync::Arc::new(Settings::unbound())).unwrap_or_else(|e| {
            eprintln!("{e}");
            std::process::exit(1)
        });
    let mut out = Vec::new();
    for q in qs.as_array().cloned().unwrap_or_default() {
        let mut p = Profile::from_value("x.json", q["profile"].clone());
        let str_of = |k: &str| q.get(k).and_then(Value::as_str).unwrap_or("");
        let ans = match q["op"].as_str().unwrap_or("") {
            "count" => serde_json::json!(inventory::count(&items, &p, str_of("loot"))),
            "client_count" => {
                serde_json::json!(inventory::client_count(&items, &p, str_of("loot")))
            }
            "free_items" => serde_json::json!(inventory::free_items(&p, str_of("loot"))),
            "spare_ships" => serde_json::json!(inventory::spare_ships(&p, str_of("loot"))),
            "client_ok" => {
                let out: Vec<Value> = q["loots"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|loot| serde_json::json!(inventory::client_item_ok(&items, loot)))
                    .collect();
                Value::Array(out)
            }
            "item_level" => {
                serde_json::json!(upgrades::item_level(&p, q["iid"].as_i64().unwrap_or(0)))
            }
            "max_level" => serde_json::json!(upgrades::max_level(&items, str_of("loot"))),
            "factor" => serde_json::json!(upgrades::factor(
                &items,
                str_of("loot"),
                q["level"].as_i64().unwrap_or(0),
                str_of("kind")
            )),
            "badge" => serde_json::json!(upgrades::badge(
                &items,
                str_of("loot"),
                q["level"].as_i64().unwrap_or(0)
            )),
            "busy" => serde_json::json!(upgrades::busy(
                &p,
                q["tid"].as_i64().unwrap_or(0),
                q["drone"].as_bool().unwrap_or(false)
            )),
            "shield" => {
                let (name, f) = tree.shield_cmd(&mut p);
                serde_json::json!([name, f])
            }
            "spend" => {
                let need: Vec<(String, i64)> = q["need"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, v)| (k.clone(), v.as_i64().unwrap_or(0)))
                    .collect();
                let reason = q
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("buy_SPECIAL");
                let detail = q.get("detail").and_then(Value::as_str).unwrap_or("");
                let removed = inventory::spend(&items, &mut p, &need, reason, detail);
                serde_json::json!([removed, p.d])
            }
            "item_id" => serde_json::json!(shop.item_id(&p, str_of("loot"))),
            "inv_item" => {
                let (name, f) = shop.inv_item(
                    &p,
                    q["iid"].as_i64().unwrap_or(0),
                    str_of("loot"),
                    q["amount"].as_i64().unwrap_or(0),
                    q["hangar"].as_i64().unwrap_or(0),
                    q.get("level").and_then(Value::as_i64),
                );
                serde_json::json!([name, f])
            }
            "drone_item" => {
                let drone = q.get("drone").cloned().unwrap_or(Value::Null);
                let (name, f) = shop.drone_item(&p, &drone);
                serde_json::json!([name, f])
            }
            "drone_msgs" => Value::Array(
                shop.drone_msgs(&items, &p)
                    .into_iter()
                    .map(|(n, f)| serde_json::json!([n, f]))
                    .collect(),
            ),
            "count_msgs" => Value::Array(
                shop.count_msgs(&items, &settings, &p)
                    .into_iter()
                    .map(|(n, f)| serde_json::json!([n, f]))
                    .collect(),
            ),
            "discount" => {
                serde_json::json!(shop.discount(&items, &p, q["now"].as_f64().unwrap_or(0.0)))
            }
            "price" => shop
                .price(&items, &p, str_of("loot"), q["level"].as_i64().unwrap_or(1))
                .map_or(Value::Null, |(c, v)| serde_json::json!([c, v])),
            "buy_price" => shop
                .buy_price(
                    &items,
                    &settings,
                    &p,
                    str_of("loot"),
                    q["level"].as_i64().unwrap_or(1),
                    q["now"].as_f64().unwrap_or(0.0),
                )
                .map_or(Value::Null, |(c, v)| serde_json::json!([c, v])),
            "quick_buy_msgs" => {
                let menu = q
                    .get("menu")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                Value::Array(
                    shop.quick_buy_msgs(
                        &items,
                        &settings,
                        &p,
                        &menu,
                        None,
                        q["now"].as_f64().unwrap_or(0.0),
                    )
                    .into_iter()
                    .map(|(n, f)| serde_json::json!([n, f]))
                    .collect(),
                )
            }
            "login_msgs" => {
                let menu = q
                    .get("menu")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                Value::Array(
                    shop.login_msgs(
                        &items,
                        &settings,
                        &cal,
                        &tree,
                        &menu,
                        &mut p,
                        &mut Default::default(),
                        q["now"].as_f64().unwrap_or(0.0),
                    )
                    .into_iter()
                    .map(|(n, f)| serde_json::json!([n, f]))
                    .collect(),
                )
            }
            "money_msgs" => Value::Array(
                shop.money_msgs(&items, &p)
                    .into_iter()
                    .map(|(n, f)| serde_json::json!([n, f]))
                    .collect(),
            ),
            "hangar_item" => {
                let mut rng = lo_core::pyrandom::Random::new(q["seed"].as_i64().unwrap_or(0));
                shop.hangar_item(
                    &items,
                    &modules,
                    &mut p,
                    &mut rng,
                    q["iid"].as_i64().unwrap_or(0),
                    str_of("loot"),
                    q["count"].as_i64().unwrap_or(0),
                    q["hangar"].as_i64().unwrap_or(0),
                    q.get("level").and_then(Value::as_i64),
                )
            }
            "ship_count_msgs" => {
                let loots: Vec<String> = q["loots"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                Value::Array(
                    shop.ship_count_msgs(&items, &p, &loots)
                        .into_iter()
                        .map(|(n, f)| serde_json::json!([n, f]))
                        .collect(),
                )
            }
            "ore_pack" => {
                let types: Vec<i64> = q["types"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64)
                    .collect();
                let mut rng = lo_core::pyrandom::Random::new(q["seed"].as_i64().unwrap_or(0));
                let (name, f) = shop.ore_pack(&items, &modules, &mut p, &mut rng, &types);
                serde_json::json!([name, f])
            }
            "designs" => Value::Array(shop.designs(&p, None)),
            "drone_views" => Value::Array(shop.drone_views(&items, &p)),
            "inventory_items" => {
                let mut rng = lo_core::pyrandom::Random::new(q["seed"].as_i64().unwrap_or(0));
                Value::Array(shop.inventory_items(&items, &modules, &mut p, &mut rng))
            }
            "pet_view" => {
                lo_game::pet::view(&items, &settings, &mut p, q["now"].as_f64().unwrap_or(0.0))
            }
            "detail_cmd" => {
                let sid = q.get("sid").and_then(Value::as_str);
                let mut rng = lo_core::pyrandom::Random::new(q["seed"].as_i64().unwrap_or(0));
                shop.detail_cmd(
                    &items,
                    &modules,
                    &tree,
                    &settings,
                    &mut p,
                    &mut rng,
                    sid,
                    q["now"].as_f64().unwrap_or(0.0),
                    Some(&cal),
                )
                .map_or(Value::Null, |(n, f)| serde_json::json!([n, f]))
            }
            "equipment_cmd" => {
                let sid = q.get("sid").and_then(Value::as_str);
                shop.equipment_cmd(&items, &modules, &mut p, sid)
                    .map_or(Value::Null, |(n, f)| serde_json::json!([n, f]))
            }
            "stats" => {
                let mut rng = lo_core::pyrandom::Random::new(q["seed"].as_i64().unwrap_or(0));
                let sid = q.get("sid").and_then(Value::as_str);
                let s = lo_game::stats::stats(
                    &items,
                    &modules,
                    &tree,
                    &settings,
                    &mut p,
                    &mut rng,
                    sid,
                    q["now"].as_f64().unwrap_or(0.0),
                    Some(&cal),
                );
                serde_json::json!({
                    "display": s.display, "speed": s.speed, "shield_max": s.shield_max,
                    "absorb": s.absorb, "lasers": s.lasers, "speed_gens": s.speed_gens,
                    "shield_gens": s.shield_gens, "hp_max": s.hp_max,
                })
            }
            "mods" => {
                let mut rng = lo_core::pyrandom::Random::new(q["seed"].as_i64().unwrap_or(0));
                serde_json::Value::Object(lo_game::stats::mods(
                    &items,
                    &modules,
                    &tree,
                    &settings,
                    &mut p,
                    &mut rng,
                    q["now"].as_f64().unwrap_or(0.0),
                    Some(&cal),
                ))
            }
            "ships_cmd" => {
                let mut rng = lo_core::pyrandom::Random::new(q["seed"].as_i64().unwrap_or(0));
                let (name, f) = shop.ships_cmd(
                    &items,
                    &modules,
                    &settings,
                    &mut p,
                    &mut rng,
                    q["now"].as_f64().unwrap_or(0.0),
                );
                serde_json::json!([name, f])
            }
            "favourite" => {
                let f = q.get("f").cloned().unwrap_or(Value::Null);
                let mut rng = lo_core::pyrandom::Random::new(q["seed"].as_i64().unwrap_or(0));
                Value::Array(
                    shop.favourite(
                        &items,
                        &modules,
                        &settings,
                        &mut p,
                        &mut rng,
                        &f,
                        q["now"].as_f64().unwrap_or(0.0),
                    )
                    .into_iter()
                    .map(|(n, f)| serde_json::json!([n, f]))
                    .collect(),
                )
            }
            "contents" => {
                match shop.contents(
                    &items,
                    &p,
                    str_of("loot"),
                    q["amount"].as_i64().unwrap_or(1),
                ) {
                    Some(v) => Value::Array(
                        v.into_iter()
                            .map(|(l, n)| serde_json::json!([l, n]))
                            .collect(),
                    ),
                    None => Value::Null,
                }
            }
            "owned_unique" => {
                serde_json::json!(shop.owned_unique(&items, &settings, &p, str_of("loot")))
            }
            "drone_slots" => serde_json::json!(shop.drone_slots(&items, &p, str_of("loot"))),
            "gate_ok" => serde_json::json!(shop.gate_ok(&settings, str_of("loot"))),
            "shop_list" => shop
                .shop_list(
                    &items,
                    &settings,
                    &p,
                    str_of("category"),
                    q["now"].as_f64().unwrap_or(0.0),
                    None,
                )
                .map_or(Value::Null, |(n, f)| serde_json::json!([n, f])),
            "update_msgs" => {
                let now = q["now"].as_f64().unwrap_or(0.0);
                let menu_map = q
                    .get("menu")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let menu = lo_game::templates::MenuState {
                    status_cache: menu_map,
                    sent: std::collections::HashMap::new(),
                    cpu_init_sent: None,
                };
                let hook = |_: &str| None;
                let ctx = lo_game::templates::Ctx {
                    items: &items,
                    maps: &links,
                    markers: &markers,
                    cal: &cal,
                    settings: &settings,
                    now,
                    hook: &hook,
                    daily: None,
                };
                let loots: Vec<String> = q["loots"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                let removed: Vec<i64> = q["removed"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_i64)
                    .collect();
                let mut rng = lo_core::pyrandom::Random::new(q["seed"].as_i64().unwrap_or(0));
                Value::Array(
                    lo_game::inventory::update_msgs(
                        &shop, &modules, &ctx, &menu, &mut p, &mut rng, &loots, &removed,
                    )
                    .into_iter()
                    .map(|(n, f)| serde_json::json!([n, f]))
                    .collect(),
                )
            }
            other => {
                eprintln!("unknown op {other:?}");
                std::process::exit(2);
            }
        };
        out.push(ans);
    }
    println!(
        "{}",
        serde_json::to_string(&Value::Array(out)).expect("json")
    );
}
