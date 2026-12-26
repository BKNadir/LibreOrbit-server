//! Answers particle cannon and drive cases, for `tools/shot_diff/particle_compare.py` (the same cases go to OpenOrbit's `particle.Shot`).
//!
//! `particle_query <data dir> <queries.json>` prints one JSON list of answers (see `tools/shot_diff/particle_oracle.py`).

use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_data::GameData;
use lo_game::items::ItemData;
use lo_game::particle::{Particle, resonate};
use lo_game::resonator::Resonator;
use lo_game::shot;
use lo_save::Profile;
use serde_json::{Value, json};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [data_dir, queries] = args.as_slice() else {
        eprintln!("usage: particle_query <data dir> <queries.json>");
        std::process::exit(2);
    };
    let text = std::fs::read_to_string(queries).expect("queries");
    let queries: Vec<Value> = serde_json::from_str(&text).expect("queries");
    let data = GameData::from_env(data_dir);
    let items = ItemData::load(&data).expect("items");
    let particle = Particle::load(&data).expect("particle");
    let resonator = Resonator::load(&data).expect("resonator");
    let settings = Settings::unbound();
    let mut out = Vec::new();
    for q in &queries {
        let mut p = Profile::from_value("x.json", q["profile"].clone());
        let [slug, gsp] = ["slug", "gsp"].map(|k| q[k].as_str().expect("ammo"));
        let element = particle.d["slugs"][slug]["element"].as_str().expect("slug");
        let more = |k: &str| q["mods"][k].as_f64().unwrap_or(0.0);
        let mut rng = Random::new(q["seed"].as_i64().expect("seed"));
        let mut shots = Vec::new();
        for _ in 0..6 {
            let cannon = particle.cannon_for(&mut p, element);
            let Some(iid) = cannon.filter(|_| shot::ammo(&p, slug) > 0) else {
                shots.push(json!([false, null]));
                continue;
            };
            shot::use_ammo(&mut p, &settings, slug, 1);
            let bonus = (more("cannon_hit"), more("top"));
            let hit = particle.cannon_shot(&items, &mut p, iid, slug, bonus, &mut rng);
            shots.push(json!([true, hit.map(|(n, crit)| json!([n as i64, crit]))]));
        }
        let rules = &particle.d["drive_common"];
        let drive = particle.drive_power(&mut p, &mut rng);
        let zone = (drive.count > 0 && shot::ammo(&p, gsp) >= drive.count).then(|| {
            shot::use_ammo(&mut p, &settings, gsp, drive.count);
            let strike = resonator.strike_mods(&mut p, &mut rng);
            let power = particle.d["gsp"][gsp].as_f64().expect("gsp");
            let sec = rules["duration_sec"].as_f64().expect("duration");
            let f = resonate(drive.damage * power, drive.area, sec, &strike);
            json!([f.sec, f.damage, f.area, f.slow, f.follows, f.after])
        });
        out.push(json!({"shots": shots, "zone": zone, "left": shot::ammo(&p, gsp)}));
    }
    println!("{}", Value::Array(out));
}
