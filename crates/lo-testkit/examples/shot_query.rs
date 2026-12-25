//! Answers shot cases, for `tools/shot_diff` (the same cases go to OpenOrbit's `World.laser_damage`).
//!
//! `shot_query <data dir> <queries.json>` prints one JSON list of answers (see `tools/shot_diff/oracle.py`).

use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::event_calendar::EventCalendar;
use lo_game::items::ItemData;
use lo_game::lasers::Lasers;
use lo_game::shot::{self, Ctx, Gun, Target};
use lo_game::skill_tree::SkillTree;
use lo_save::Profile;
use serde_json::{Value, json};
use std::sync::Arc;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data_dir, queries] = args.as_slice() else {
        eprintln!("usage: shot_query <data dir> <queries.json>");
        std::process::exit(2);
    };
    let text = std::fs::read_to_string(queries).expect("queries");
    let queries: Vec<Value> = serde_json::from_str(&text).expect("queries");
    let data = GameData::from_env(data_dir);
    let items = ItemData::load(&data).expect("items");
    let lasers = Lasers::load(&data).expect("lasers");
    let skills = SkillTree::load(&data).expect("skills");
    let settings = Arc::new(Settings::unbound());
    let cal = EventCalendar::load(&data, settings.clone()).expect("calendar");
    let mut out = Vec::new();
    for q in &queries {
        let mut p = Profile::from_value("x.json", q["profile"].clone());
        let mods = q["mods"].as_object().expect("mods");
        let ammo = q["ammo"].as_str().expect("ammo");
        let need = q["need"].as_i64().expect("need");
        let mut rng = Random::new(q["seed"].as_i64().expect("seed"));
        let mut gun = Gun::default();
        let target = Target {
            name: q["npc"]["name"].as_str().unwrap_or(""),
            data: (!q["pvp"].as_bool().unwrap_or(false)).then_some(&q["npc"]),
            friend: false,

            structure: false,
        };
        let mut shots = Vec::new();
        let mut ctx = Ctx {
            items: &items,
            lasers: &lasers,
            skills: &skills,
            settings: &settings,
            cal: &cal,
            mods,
            now: 0.0,
        };
        for i in 0..6 {
            ctx.now = q["now"].as_f64().expect("now") + i as f64 * 1.1;
            let d = shot::laser_damage(&ctx, &mut p, &mut gun, &mut rng, ammo, &target);
            shots.push(json!([d.normal, d.shield, d.crit]));
        }
        let (_, run) = shot::laser_run(&ctx, &mut p, 1, 2, ammo);
        let mut all = shot::ship_lasers(&p, &lasers);
        all.extend(shot::drone_lasers(&p, &lasers));
        out.push(json!({
            "shots": shots, "color": run["laserColor"], "range": lasers.range_factor(&all),
            "laser": shot::other_ammo(&items, &p, "laser", ammo, need),
            "rocket": shot::other_ammo(&items, &p, "rocket", "ammunition_rocket_r-310", need),
        }));
    }
    println!("{}", Value::Array(out));
}
