//! What an alien leaves behind and what fits in the hold (`world.cargo_of`, `extra_loot`, `player_profile.refine_ores`, `cargo_take`).

use crate::kill::Amounts;
use crate::map_links::MapLinks;
use lo_core::pyrandom::Random;
use lo_core::settings::Settings;
use lo_save::{CARGO_ORES, Profile};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// `{ore type: count}`.
pub type Ores = BTreeMap<i64, i64>;
/// `[(product, {input: count})]`.
pub type Recipes = Vec<(i64, Ores)>;

/// The looks of an alien's cargo box.
pub const CARGO_BOXES: [&str; 3] = ["FROM_SHIP", "CANDY_CARGO", "TURKEY_CARGO"];
/// Someone else's cargo box, as the client draws it.
pub const BLOCKED_BOX: &str = "FROM_SHIP_BLOCKED";
/// The resources with a box of their own next to the cargo.
pub const RESOURCE_BOXES: [(&str, &str); 6] = [
    ("resource_collectable_mucosum", "MUCOSUM"),
    ("resource_collectable_scrapium", "SCRAPIUM"),
    ("resource_collectable_prismatium", "PRISMATIUM"),
    ("resource_collectable_aurus", "AURUS_BOX"),
    ("resource_collectable_boltrum", "BOLTRUM"),
    ("resource_collectable_bifenon", "BIFENON"),
];

pub fn is_cargo(tip: &str) -> bool {
    CARGO_BOXES.contains(&tip)
}

pub fn is_resource(tip: &str) -> bool {
    RESOURCE_BOXES.iter().any(|(_, t)| *t == tip)
}

/// The ores of a JSON object with string keys.
pub fn ores(v: &Value) -> Ores {
    let rows = v.as_object().into_iter().flatten();
    rows.filter_map(|(k, n)| Some((k.parse().ok()?, n.as_f64()? as i64)))
        .collect()
}

/// `refine_recipes`: Prometid, Duranium and Promerium, in this order.
pub fn recipes(items: &Value) -> Recipes {
    [4, 5, 6]
        .iter()
        .map(|t| (*t, ores(&items["lab"]["recipes"][t.to_string()])))
        .filter(|(_, r)| !r.is_empty())
        .collect()
}

/// `refine_ores`: one unit at a time in turn, so the products share what they both need -> the counts after, and what was made.
pub fn refine_ores(have: &Ores, recipes: &Recipes) -> (Ores, Vec<(i64, i64)>) {
    let mut have = have.clone();
    let mut made: Vec<(i64, i64)> = Vec::new();
    loop {
        let mut more = false;
        for (t, r) in recipes {
            if !r
                .iter()
                .all(|(k, v)| have.get(k).copied().unwrap_or(0) >= *v)
            {
                continue;
            }
            for (k, v) in r {
                *have.entry(*k).or_default() -= v;
            }
            *have.entry(*t).or_default() += 1;
            match made.iter_mut().find(|(m, _)| m == t) {
                Some(m) => m.1 += 1,
                None => made.push((*t, 1)),
            }
            more = true;
        }
        if !more {
            return (have, made);
        }
    }
}

/// `cargo_take`: how much of a cargo box fits once refined: the largest equal share of every ore, then each one topped up.
pub fn cargo_take(cargo: &Ores, want: &Ores, capacity: i64, recipes: &Recipes) -> Ores {
    let space: Vec<i64> = want
        .iter()
        .filter(|(t, n)| CARGO_ORES.contains(t) && **n > 0)
        .map(|(t, _)| *t)
        .collect();
    let mut take: Ores = want
        .iter()
        .filter(|(t, _)| !CARGO_ORES.contains(t))
        .map(|(t, n)| (*t, *n))
        .collect();
    let fits = |extra: &Ores| {
        let mut have = cargo.clone();
        for (t, n) in take.iter().chain(extra) {
            *have.entry(*t).or_default() += n;
        }
        if !recipes.is_empty() {
            have = refine_ores(&have, recipes).0;
        }
        let used: i64 = have
            .iter()
            .filter(|(t, _)| CARGO_ORES.contains(t))
            .map(|(_, n)| n)
            .sum();
        used <= capacity
    };
    let largest = |mut lo: i64, mut hi: i64, extra: &dyn Fn(i64) -> Ores| {
        if fits(&extra(hi)) {
            return hi;
        }
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if fits(&extra(mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    };
    if space.is_empty() || !fits(&Ores::new()) {
        return take;
    }
    let top = space.iter().map(|t| want[t]).max().unwrap_or(1);
    let share = |s: i64| -> Ores { space.iter().map(|t| (*t, want[t] * s / top)).collect() };
    let mut got = share(largest(0, top, &share));
    for _ in 0..2 {
        for t in &space {
            let n = largest(got[t], want[t], &|n| {
                let mut g = got.clone();
                g.insert(*t, n);
                g
            });
            got.insert(*t, n);
        }
    }
    take.extend(got.into_iter().filter(|(_, n)| *n > 0));
    take
}

/// `extra_count`: a number, `[min, max]` or `{count, probability}`.
pub fn extra_count(spec: &Value, chance: f64, rng: &mut Random) -> i64 {
    let mut spec = spec;
    let one = json!(1);
    if spec.is_object() {
        if rng.random() >= spec["probability"].as_f64().unwrap_or(1.0) * chance {
            return 0;
        }
        spec = spec.get("count").unwrap_or(&one);
    }
    let n = |v: &Value| v.as_f64().unwrap_or(0.0) as i64;
    match spec.as_array() {
        Some(a) if a.len() > 1 => rng.randint(n(&a[0]), n(&a[1])),
        _ => n(spec),
    }
}

/// `cargo_of`: the ores of an alien's box; fewer at a high level on the X-1 maps.
#[allow(clippy::too_many_arguments)]
pub fn cargo_of(
    npc: &Value,
    cargo_bonus: f64,
    cfg: &Value,
    links: &MapLinks,
    map_id: i64,
    settings: &Settings,
    p: &Profile,
    rng: &mut Random,
) -> Ores {
    let mut out = ores(&npc["cargo"]);
    for n in out.values_mut() {
        let boosted = (*n as f64 * (1.0 + cargo_bonus)) as i64;
        *n = settings.amount("collecting", boosted, Some("cargo"), rng);
    }
    if links.map_class(map_id) == "X-1" && settings.switch("x1_cargo") {
        let k = step(&cfg["x1_cargo"], p);
        out.values_mut().for_each(|n| *n = (*n as f64 * k) as i64);
    }
    out.retain(|_, n| *n > 0);
    out
}

/// The last row of a `[[level, factor]…]` table the pilot has reached; 1 below the first.
fn step(table: &Value, p: &Profile) -> f64 {
    let level = p.d["pilot"].get("level").and_then(Value::as_f64);
    let level = level.unwrap_or(1.0);
    let rows = table.as_array().into_iter().flatten().rev();
    rows.filter(|r| level >= r[0].as_f64().unwrap_or(0.0))
        .find_map(|r| r[1].as_f64())
        .unwrap_or(1.0)
}

/// `x1_reward`: the factor of the rewards on the pilot's own X-1 map.
pub fn x1_reward(
    cfg: &Value,
    links: &MapLinks,
    map_id: i64,
    settings: &Settings,
    p: &Profile,
) -> f64 {
    let own = p.d["pilot"].get("factionId").and_then(Value::as_i64);
    if links.map_class(map_id) != "X-1"
        || links.company(map_id) != own
        || !settings.switch("x1_cargo")
    {
        return 1.0;
    }
    step(&cfg["x1_reward"], p)
}

/// What a destroyed alien drops besides its ores (`extra_reward`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra {
    /// Given at once: equipment, ammo, log files, P.E.T. fuel, extra energy.
    pub now: Vec<(String, i64)>,
    pub palladium: i64,
    /// In a box, collected later.
    pub boxed: Vec<(String, i64)>,
}

/// `extra_loot`: draws the extra rewards of an alien.
pub fn extra_loot(
    npc: &Value,
    boosts: &[(String, f64)],
    special: &Value,
    settings: &Settings,
    rng: &mut Random,
) -> Extra {
    let b = |k: &str| {
        let own = boosts.iter().find(|(n, _)| n == k);
        1.0 + own.map_or(0.0, |(_, v)| *v)
    };
    let mut out = Extra::default();
    for (loot, spec) in npc["extra_reward"].as_object().into_iter().flatten() {
        let rare = special
            .as_array()
            .into_iter()
            .flatten()
            .any(|s| s.as_str() == Some(loot));
        let chance = if rare { b("special_chance") } else { 1.0 };
        let mut n = extra_count(
            spec,
            chance * settings.multiplier("drop", Some("extra")),
            rng,
        );
        if rare {
            n = (n as f64 * b("special_amount")) as i64;
        }
        if loot == "resource_collectable_agate-splinter" {
            n = (n as f64 * b("agate_amount")) as i64;
        }
        if n <= 0 {
            continue;
        }
        let direct = ["equipment_", "ammunition_", "tech_"]
            .iter()
            .any(|s| loot.starts_with(s))
            || matches!(
                loot.as_str(),
                "resource_extra-energy" | "resource_logfile" | "resource_pet-fuel"
            );
        if direct {
            out.now.push((loot.clone(), n));
            continue;
        }
        n = settings.amount("collecting", n, Some("extra"), rng);
        if n <= 0 {
            continue;
        }
        if loot == "resource_ore_palladium" {
            out.palladium += n;
        } else {
            out.boxed.push((loot.clone(), n));
        }
    }
    out
}

/// `cargo_penalty`: the honor lost for a box of the same company, doubled each time that day.
pub fn theft(p: &mut Profile, day: &str) -> Amounts {
    let d = &mut p.d["cargo_theft"];
    if d["day"].as_str() != Some(day) {
        *d = json!({"day": day, "n": 0});
    }
    let n = d["n"].as_i64().unwrap_or(0);
    d["n"] = json!(n + 1);
    p.mark_dirty();
    Amounts {
        honor: -10 * (1 << n.clamp(0, 16)),
        ..Amounts::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn o(rows: &[(i64, i64)]) -> Ores {
        rows.iter().copied().collect()
    }

    fn lab() -> Recipes {
        vec![
            (4, o(&[(0, 20), (1, 10)])),
            (5, o(&[(1, 10), (2, 20)])),
            (6, o(&[(3, 1), (4, 10), (5, 10)])),
        ]
    }

    // The expected values were computed by OpenOrbit's `player_profile` (`refine_ores`, `cargo_take`).
    #[test]
    fn refining_and_taking_match_openorbit() {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("../tests/data/cargo.json")).unwrap();
        assert!(cases.len() > 100);
        for c in &cases {
            let recipes = if c["refine"] == true {
                lab()
            } else {
                Vec::new()
            };
            let (cargo, want) = (ores(&c["cargo"]), ores(&c["want"]));
            let got = cargo_take(&cargo, &want, c["capacity"].as_i64().unwrap(), &recipes);
            assert_eq!(got, ores(&c["take"]), "{c}");
            let (after, made) = refine_ores(&want, &lab());
            assert_eq!(after, ores(&c["after"]), "{c}");
            assert_eq!(made.into_iter().collect::<Ores>(), ores(&c["made"]), "{c}");
        }
    }

    #[test]
    fn the_same_company_s_box_costs_more_each_time() {
        let mut p = Profile::from_value("x.json", json!({"pilot": {}}));
        assert_eq!(theft(&mut p, "a").honor, -10);
        assert_eq!(theft(&mut p, "a").honor, -20);
        assert_eq!(theft(&mut p, "b").honor, -10);
    }
}
