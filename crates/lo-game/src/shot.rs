//! The pilot's shots (`world.hero_laser`, `side_laser`, `laser_damage`, `rocket`): what one salvo costs, deals and shows. The session decides
//! when to fire and the map applies the damage.

use crate::bundles::Msg;
use crate::event_calendar::EventCalendar;
use crate::items::ItemData;
use crate::lasers::Lasers;
use crate::ship_ability;
use crate::skill_tree::SkillTree;
use crate::{combat_items, extras, stats, technology, tips, upgrades};
use lo_core::pyrandom::Random;
use lo_core::settings::{Settings, truthy};
use lo_save::Profile;
use lo_save::hangar::num;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// `COMBAT_OUT_OF_RANGE`, `COMBAT_CONTINUES` (`CombatStateCommand`).
pub const OUT_OF_RANGE: i64 = 0;
pub const CONTINUES: i64 = 1;
/// `AttackRangeExceededCommand.type`.
pub const RANGE_LASER: i64 = 0;
pub const RANGE_ROCKET: i64 = 1;
/// The allowance given to the client in the rocket cooldown, seconds (`ROCKET_ALLOWANCE`).
pub const ROCKET_ALLOWANCE: f64 = 0.25;
/// The rocket's cooldown group in the shortcut bar.
pub const ROCKET_GROUP: i64 = 4;
/// RSB-75: the client plays one volley per command, the salvo is four of them 0.5 s apart.
pub const RAPID_AMMO: &str = "ammunition_laser_rsb-75";
pub const RAPID_VOLLEYS: i64 = 4;
pub const RAPID_STEP: f64 = 0.5;
/// SL-01, Caucasus and Prometheus: their extra damage every 5 s (`lasers.OVERDRIVE_SEC`).
const OVERDRIVE_SEC: f64 = 5.0;
const XENOMIT: i64 = 3;
/// The order of the automatic change when the ammo runs out.
const AUTO_AMMO: [&str; 4] = [
    "ammunition_laser_ucb-100",
    "ammunition_laser_mcb-50",
    "ammunition_laser_mcb-25",
    "ammunition_laser_lcb-10",
];
/// The six basic ammo of the "laser show" achievement.
const AMMO_TYPE_IDS: [(&str, i64); 6] = [
    ("ammunition_laser_lcb-10", 1),
    ("ammunition_laser_mcb-25", 2),
    ("ammunition_laser_mcb-50", 3),
    ("ammunition_laser_ucb-100", 4),
    ("ammunition_laser_sab-50", 5),
    ("ammunition_laser_rsb-75", 6),
];

/// What the session remembers from one shot to the next.
#[derive(Default)]
pub struct Gun {
    /// The next salvo, and each slow ammo's own end of cooldown.
    pub next: f64,
    pub ready: HashMap<String, f64>,
    pub rocket_ready: f64,
    /// The end of each cooldown group's countdown: an older reset is skipped.
    pub timers: HashMap<i64, f64>,
    /// The ammo whose attack highlight the client shows.
    pub lit: Option<String>,
    /// The target the "out of range" was said for.
    pub warned: Option<i64>,
    combat_said: Option<(i64, f64)>,
    next_overdrive: f64,
    ramp: (f64, f64),
    fervor: (i64, f64),
    seen: HashMap<String, f64>,
    aim_warned: bool,
}

/// A salvo's damage: hull and shield together, shield only, and whether it is a critical hit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Damage {
    pub normal: i64,
    pub shield: i64,
    pub crit: bool,
}

/// The target as the damage rules see it; `data` is the alien's row (`None` for another player).
pub struct Target<'a> {
    pub name: &'a str,
    pub data: Option<&'a Value>,
    /// A pilot of the same company: no home advantage against a friend.
    pub friend: bool,
    /// A Clan Battle Station's module: neither an alien nor a pilot.
    pub structure: bool,
}

/// The game data a shot reads.
pub struct Ctx<'a> {
    pub items: &'a ItemData,
    pub lasers: &'a Lasers,
    pub skills: &'a SkillTree,
    pub settings: &'a Settings,
    pub cal: &'a EventCalendar,
    /// Every bonus of the ship (`Profile.mods`).
    pub mods: &'a Map<String, Value>,
    pub now: f64,
}

impl Ctx<'_> {
    fn m(&self, key: &str) -> f64 {
        self.mods.get(key).and_then(num).unwrap_or(0.0)
    }
}

pub fn ammo(p: &Profile, loot: &str) -> i64 {
    let n = p.d["ammunition"].get(loot).and_then(num);
    n.unwrap_or(0.0) as i64
}

/// `use_ammo`: whether there was enough; with infinite ammo nothing is taken but the quests still count it.
pub fn use_ammo(p: &mut Profile, settings: &Settings, loot: &str, n: i64) -> bool {
    let have = ammo(p, loot);
    if have < n {
        return false;
    }
    let used = if settings.switch("infinite_ammo") {
        0
    } else {
        n
    };
    p.d["ammunition"][loot] = json!(have - used);
    p.mark_dirty();
    p.ach("ammo", json!({"loot": loot, "count": n}));
    true
}

/// The ship's lasers, and the drones'.
pub fn ship_lasers(p: &Profile, lasers: &Lasers) -> Vec<String> {
    let all = p.d["equipment"]["laser"].as_array().into_iter().flatten();
    all.filter_map(Value::as_str)
        .filter(|l| lasers.has(l))
        .map(str::to_string)
        .collect()
}

pub fn drone_lasers(p: &Profile, lasers: &Lasers) -> Vec<String> {
    let drones = p.d["drone_equipment"].as_array().into_iter().flatten();
    drones
        .flat_map(|d| d[1].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .filter(|l| lasers.has(l))
        .map(str::to_string)
        .collect()
}

/// `laser_range`: the panel's multiplier, SL-01's penalty, Momentum's and Stockpile's charges.
pub fn laser_range(c: &Ctx, p: &mut Profile, base: f64) -> f64 {
    let mut all = ship_lasers(p, c.lasers);
    all.extend(drone_lasers(p, c.lasers));
    let k = c.settings.multiplier("weapon_range", None) * c.lasers.range_factor(&all);
    (base * k).trunc() + ship_ability::range_bonus(c.items, p, c.now)
}

/// `rocket_range`: per rocket.
pub fn rocket_range(settings: &Settings, npc: &Value, rocket: &str) -> f64 {
    let combat = &npc["combat"];
    let own = combat["rocket_ranges"].get(rocket).and_then(num);
    let base = own.or_else(|| num(&combat["rocket_range"]));
    (base.unwrap_or(525.0) * settings.multiplier("weapon_range", None)).trunc()
}

/// `laser_damage`.
pub fn laser_damage(
    c: &Ctx,
    p: &mut Profile,
    gun: &mut Gun,
    rng: &mut Random,
    ammo: &str,
    target: &Target,
) -> Damage {
    let pvp = target.data.is_none() && !target.structure;
    let name = target.data.is_some().then_some(target.name);
    let ship = ship_lasers(p, c.lasers);
    let drones = drone_lasers(p, c.lasers);
    let vlo = if technology::is_active(p, "tech_versus-laser-overdrive", c.now) {
        num(&c.items.e["technology"]["items"]["tech_versus-laser-overdrive"]["base_laser"])
            .unwrap_or(0.0)
    } else {
        0.0
    };
    // the upgrade levels go with the raw equipment list, unknown lasers included
    let levels = p.d["equipment_level"]["laser"].clone();
    let raw = p.d["equipment"]["laser"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut base = 0.0;
    for (i, l) in raw.iter().enumerate() {
        let Some(l) = l.as_str().filter(|l| c.lasers.has(l)) else {
            continue;
        };
        let lv = levels.get(i).and_then(Value::as_i64).unwrap_or(0);
        base += (c.lasers.hit(l, name, pvp, rng) + vlo)
            * upgrades::factor(c.items, l, lv, upgrades::LASER);
    }
    let fervor = c
        .lasers
        .fervor_bonus(&ship, &mut gun.fervor.0, gun.fervor.1, c.now);
    base *= 1.0 + c.lasers.set_bonus(&ship, pvp) + fervor;
    let crit = !ship.is_empty() && rng.random() < c.lasers.crit_chance(&ship);
    if crit {
        base += c.lasers.crit_damage(&ship);
    }
    let all: Vec<String> = ship.iter().chain(&drones).cloned().collect();
    let extra = c.lasers.overdrive(&all, name, pvp);
    if extra != 0.0 && c.now >= gun.next_overdrive {
        base += extra;
        gun.next_overdrive = c.now + OVERDRIVE_SEC;
    }
    let rows = p.d["drone_equipment"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let up = p.d["drone_equipment_level"].clone();
    for (k, row) in rows.iter().enumerate() {
        let level = row[0].as_i64().unwrap_or(1).max(1);
        let u = up.get(k).cloned().unwrap_or(Value::Null);
        let mut hits = 0.0;
        for (j, l) in row[1].as_array().into_iter().flatten().enumerate() {
            let Some(l) = l.as_str().filter(|l| c.lasers.has(l)) else {
                continue;
            };
            let lv = u[2].get(j).and_then(Value::as_i64).unwrap_or(0);
            hits += (c.lasers.hit(l, name, pvp, rng) + vlo)
                * upgrades::factor(c.items, l, lv, upgrades::LASER);
        }
        let own = num(&c.items.e["drone_levels"][level as usize - 1]["laser"]).unwrap_or(0.0);
        let drone = u[0].as_str().unwrap_or("");
        base += hits
            * (1.0 + own + c.m("drone_laser"))
            * upgrades::factor(
                c.items,
                drone,
                u[1].as_i64().unwrap_or(0),
                upgrades::DRONE_DAMAGE,
            );
    }
    let versus = if pvp {
        c.m("pvp_laser") + c.m("pvp_damage")
    } else {
        c.m("npc") + c.m("npc_laser")
    };
    let home = if target.friend {
        0.0
    } else {
        c.m("home_laser")
    };
    base *= (1.0 + c.m("laser") + home + versus) * (1.0 + stats::lab_bonus(c.items, p, 0));
    let a = &c.items.e["laser_ammo"][ammo];
    let (lo, hi) = (
        num(&c.items.e["damage_random"][0]).unwrap_or(0.76),
        num(&c.items.e["damage_random"][1]).unwrap_or(1.0),
    );
    let r = rng.uniform(lo, hi);
    let plain = a.get("multiplier").and_then(num).unwrap_or(1.0);
    let mut multiplier = if pvp {
        a.get("pvp_multiplier").and_then(num).unwrap_or(plain)
    } else {
        match crate::lasers::name_match_in(&a["target_multiplier"], name) {
            Some(special) => {
                let day = lo_core::pytime::from_timestamp(c.now)
                    .map_or(String::new(), |d| d.format("%m-%d").to_string());
                let day = a["day_multiplier"].get(&day).and_then(num);
                day.unwrap_or(if special != 0.0 { special } else { plain })
            }
            None => plain,
        }
    };
    // IDB-125: from x1, more with each hit, back to x1 after a pause
    if let Some(ramp) = a.get("ramp").filter(|r| truthy(r)) {
        let f = |k: &str| num(&ramp[k]).unwrap_or(0.0);
        multiplier = if c.now - gun.ramp.1 > f("reset_sec") {
            1.0
        } else {
            gun.ramp.0
        };
        gun.ramp = (f("maximum").min(multiplier + f("step")), c.now);
    }
    if let Some(data) = target.data {
        let tip = data
            .get("npc_id")
            .and_then(Value::as_i64)
            .map(|n| n.to_string());
        let active = |ev: &str| c.cal.is_active(ev, c.now);
        if let Some(m) = c.lasers.event_ammo(ammo, tip.as_deref(), name, &active)
            && m != 0.0
        {
            multiplier = m;
        }
        if let Some(m) = data["ammo_multiplier"].get(ammo).and_then(num) {
            multiplier = m;
        }
    }
    let flat = if multiplier != 0.0 && !target.structure {
        c.lasers.flat_extra(&all, pvp) as i64
    } else {
        0
    };
    let drain = a.get("shield_multiplier").and_then(num).unwrap_or(0.0);
    Damage {
        normal: (base * multiplier * r) as i64 + flat,
        shield: (base * drain * r) as i64,
        crit,
    }
}

/// Whether the salvo hits: the base chance, the hit bonuses and the panel, then the Targeting Guidance CPU -> (chance, messages).
pub fn laser_chance(c: &Ctx, p: &mut Profile, gun: &mut Gun, base: f64) -> (f64, Vec<Msg>) {
    let k = base * (1.0 + c.m("hit") + c.m("laser_hit_chance"));
    let chance = c.settings.chance("player_hit_chance", k, None);
    aim(c, p, gun, chance)
}

/// `aim`: AIM-01/02 cut the misses, each shot spends Xenomit.
fn aim(c: &Ctx, p: &mut Profile, gun: &mut Gun, chance: f64) -> (f64, Vec<Msg>) {
    let cfg = &c.items.s()["aim_cpu"];
    let props = extras::props(c.items, p, "aim", None);
    let r = props.iter().filter_map(|(_, v)| num(v)).fold(0.0, f64::max);
    let item = cfg["menu"].as_str().unwrap_or("").to_string();
    if r == 0.0 || !truthy(&combat_items::toggled(c.items, p, &item)) {
        return (chance, Vec::new());
    }
    let need = cfg["xenomit"].as_i64().unwrap_or(10);
    if p.ore_count(XENOMIT) < need as f64 {
        let first = !std::mem::replace(&mut gun.aim_warned, true);
        let warn = first.then(|| c.items.stm("aim_cpu_failed_xenomit", &[]));
        return (chance, warn.into_iter().collect());
    }
    gun.aim_warned = false;
    let totals = p.add_ores(&[(XENOMIT, -need)], c.settings);
    let msg = (
        "AttributeOreCountUpdateCommand".to_string(),
        json!({"oreCountList": totals}),
    );
    (1.0 - (1.0 - chance) * (1.0 - r), vec![msg])
}

/// `rocket_hit`.
pub fn rocket_chance(c: &Ctx, p: &mut Profile, rocket: &str, base: f64) -> f64 {
    if technology::is_active(p, "tech_precision-targeter", c.now) {
        return 1.0;
    }
    let own = c.items.e["rockets"][rocket].get("hit").and_then(num);
    let k = own.unwrap_or(base) * (1.0 + c.m("rocket_hit_chance") + c.m("hit")).max(0.0);
    c.settings.chance("player_hit_chance", k.min(1.0), None)
}

/// A rocket's damage; `foreign`: the target is not of the pilot's company.
pub fn rocket_damage(
    c: &Ctx,
    p: &Profile,
    rng: &mut Random,
    rocket: &str,
    npc: bool,
    foreign: bool,
    structure: bool,
) -> i64 {
    let r = &c.items.e["rockets"][rocket];
    let own = r.get("damage").and_then(num).unwrap_or(1000.0);
    let base = if npc || structure {
        own
    } else {
        r.get("pvp_damage").and_then(num).unwrap_or(own)
    };
    let enemy = if npc || foreign || structure {
        c.m("enemy_rocket")
    } else {
        0.0
    };
    let versus = if npc { c.m("npc") } else { 0.0 };
    (base
        * rng.uniform(0.85, 1.0)
        * (1.0 + c.m("rocket") + enemy + versus)
        * (1.0 + stats::lab_bonus(c.items, p, 1))) as i64
}

/// The rocket's reload in milliseconds; every pilot is Premium (half the time).
pub fn rocket_ms(c: &Ctx, p: &mut Profile, base_ms: f64) -> i64 {
    let k = 0.5
        * (1.0 + c.m("rocket_cooldown"))
        * extras::rocket_factor(c.items, p)
        * c.settings.multiplier("rocket_cooldown", None);
    let ms = (base_ms * k) as i64;
    // Tartarus' Rapid Fire
    let fast = ship_ability::effect(c.items, p, "rocket_cooldown_ms", c.now);
    fast.and_then(|v| num(&v)).map_or(ms, |f| ms.min(f as i64))
}

/// `rocket_msg`: `0|v|attacker|target|H/M|type|trail|homing`.
pub fn rocket_msg(c: &Ctx, p: &mut Profile, uid: i64, target: i64, hit: bool, rocket: &str) -> Msg {
    let kind = c.items.e["rockets"][rocket]
        .get("uid")
        .and_then(Value::as_i64);
    let trail = if technology::is_active(p, "tech_precision-targeter", c.now) {
        2
    } else {
        i64::from(c.skills.maxed(p, "6"))
    };
    let homing = i64::from(c.skills.level(p, "20") > 0);
    let (n, m) = c.items.legacy(&format!(
        "0|v|{uid}|{target}|{}|{}|{trail}|{homing}",
        if hit { "H" } else { "M" },
        kind.unwrap_or(1)
    ));
    (n.to_string(), m)
}

/// `AttackLaserRunCommand`: the beam, by the ammo or by a full set of the best lasers.
pub fn laser_run(c: &Ctx, p: &mut Profile, uid: i64, target: i64, ammo: &str) -> Msg {
    let colors = &c.items.e["laser_colors"];
    let full = &colors["full_set"];
    let lasers = ship_lasers(p, c.lasers);
    let cap = stats::ship_row(c.items, p, None)["laser"]
        .as_i64()
        .unwrap_or(0);
    let best = full["lasers"].as_array().cloned().unwrap_or_default();
    let set = !lasers.is_empty()
        && lasers.len() as i64 >= cap
        && lasers
            .iter()
            .all(|l| best.iter().any(|b| b.as_str() == Some(l)));
    let color = full["ammunition"]
        .get(ammo)
        .filter(|_| set)
        .or_else(|| colors["ammunition"].get(ammo))
        .cloned()
        .unwrap_or(json!(0));
    (
        "AttackLaserRunCommand".to_string(),
        json!({"attackerId": uid, "targetId": target, "laserColor": color, "isDiminishedBySkillShield": false,
               "skilledLaser": c.skills.maxed(p, "22b"), "visualType": 0}),
    )
}

/// The ammo's counter in the inventory (`ammo_msgs`, after its shortcut item).
pub fn count_msg(p: &Profile, loot: &str) -> Msg {
    (
        "InventoryItemUpdatedCommand".to_string(),
        json!({"item": {"_": "InventoryItemModule", "upgradeLevel": 0, "lootId": loot, "amount": ammo(p, loot),
                        "itemId": p.item_id_of(loot), "star": 0, "isNew": false, "hangarId": 0, "extAttributes": [],
                        "inventoryItemAttributes": []}}),
    )
}

pub fn range_msg(target: i64, range: f64, kind: i64) -> Msg {
    (
        "AttackRangeExceededCommand".to_string(),
        json!({"uid": target, "maxRange": range as i64, "type": kind}),
    )
}

pub fn missed_msg(target: i64, attack_type: i64) -> Msg {
    (
        "AttackMissedCommand".to_string(),
        json!({"attackType": {"_": "AttackTypeModule", "attackTypeValue": attack_type}, "targetUserId": target,
               "skillColorId": 0}),
    )
}

/// `timer_msg`: a cooldown group's countdown, or its end.
pub fn timer_msg(group: i64, ms: i64, cooling: bool) -> Msg {
    (
        "MenuItemCooldownGroupTimerCommand".to_string(),
        json!({"timerState": {"_": "TimerStateModule", "timerStateValue": if cooling { 2 } else { 0 }},
               "cooldownType": {"_": "CooldownTypeModule", "typeValue": group}, "maxTime": ms,
               "time": if cooling { ms } else { 0 }}),
    )
}

/// A laser ammo's own cooldown (RSB-75, RCB-140): its group and seconds.
pub fn slow(items: &ItemData, ammo: &str) -> Option<(i64, f64)> {
    let a = &items.e["laser_ammo"][ammo];
    let sec = a.get("interval_sec").and_then(num).filter(|s| *s != 0.0)?;
    Some((a["cooldown_group"].as_i64().unwrap_or(0), sec))
}

/// `other_ammo`: the strongest ordinary ammo in hand in place of the empty one.
pub fn other_ammo(
    items: &ItemData,
    p: &Profile,
    kind: &str,
    empty: &str,
    need: i64,
) -> Option<String> {
    let order: Vec<String> = if kind == "laser" {
        let own = p.d["ammunition"].as_object().into_iter().flatten();
        let mut rest: Vec<String> = own
            .map(|(k, _)| k.clone())
            .filter(|k| k.starts_with("ammunition_laser_") && !AUTO_AMMO.contains(&k.as_str()))
            .collect();
        rest.sort();
        AUTO_AMMO
            .iter()
            .map(|a| a.to_string())
            .chain(rest)
            .collect()
    } else {
        let all = items.e["rockets"].as_object().into_iter().flatten();
        let mut r: Vec<(String, f64)> = all
            .filter(|(_, v)| v.is_object() && !v.get("special").is_some_and(truthy))
            .map(|(k, v)| (k.clone(), v.get("damage").and_then(num).unwrap_or(0.0)))
            .collect();
        r.sort_by(|a, b| b.1.total_cmp(&a.1));
        r.into_iter().map(|(k, _)| k).collect()
    };
    order.into_iter().find(|a| a != empty && ammo(p, a) >= need)
}

/// `ammo_out`: the selected ammo ran out -> the new one if it was changed, and the messages after the shortcut items.
pub fn ammo_out(
    c: &Ctx,
    p: &mut Profile,
    kind: &str,
    empty: &str,
    need: i64,
    log: &dyn Fn(&str),
) -> (Option<String>, Vec<Msg>) {
    let sub = other_ammo(c.items, p, kind, empty, need);
    let code = if kind == "laser" { 'L' } else { 'R' };
    if let Some(sub) = &sub
        && p.gameplay("autoChangeAmmo")
    {
        p.d["selected"][kind] = json!(sub);
        p.mark_dirty();
        let name = sub.rsplit('_').next().unwrap_or("").to_uppercase();
        log(&format!(
            "   ammo ran out ({empty}): switched to {sub} ammo"
        ));
        let key = if code == 'L' { "chgbat" } else { "chgrok" };
        return (Some(sub.clone()), vec![c.items.stm(key, &[("%!", name)])]);
    }
    let what = if sub.is_some() {
        "other ammo in hand"
    } else {
        "none at all"
    };
    log(&format!("   ammo ran out ({empty}): {what}"));
    let text = if sub.is_some() {
        format!("0|W|{code}|0|1")
    } else {
        format!("0|W|{code}")
    };
    let (n, m) = c.items.legacy(&text);
    let mut msgs = vec![(n.to_string(), m)];
    if sub.is_none() {
        msgs.extend(tips::show(c.settings, p, tips::GET_MORE_AMMO, log));
    }
    (None, msgs)
}

impl Gun {
    /// `ammo_highlight`: the attack's highlight on the laser ammo in the shortcut bar.
    pub fn highlight(&mut self, ammo: &str, on: bool) -> Msg {
        self.lit = on.then(|| ammo.to_string());
        let mut f = json!({"itemId": ammo, "itemSource": {"_": "UiItemSourceModule", "itemSource": 0},
                           "highlightType": {"_": "HighlightTypeModule", "type": 6}});
        if on {
            f["soundModule"] = json!({"_": "SoundTriggerModule", "playSound": false, "soundId": 0});
            return ("UIItemAddHighlightCommand".to_string(), f);
        }
        ("UIItemRemoveHighlightCommand".to_string(), f)
    }

    /// The highlight moves to `ammo` (`laser_start`, `highlight_moves`).
    pub fn light(&mut self, ammo: &str) -> Vec<Msg> {
        let old = self.lit.clone().filter(|l| l != ammo);
        let mut msgs: Vec<Msg> = old.map(|l| self.highlight(&l, false)).into_iter().collect();
        msgs.push(self.highlight(ammo, true));
        msgs
    }

    /// `combat_state`: the same state is not repeated within 5 s.
    pub fn combat_state(&mut self, state: i64, now: f64) -> Option<Msg> {
        if self
            .combat_said
            .is_some_and(|(s, t)| s == state && now - t < 5.0)
        {
            return None;
        }
        self.combat_said = Some((state, now));
        Some((
            "CombatStateCommand".to_string(),
            json!({"combatState": state}),
        ))
    }

    /// The basic ammo fired within the last minute (the "laser show" achievement).
    pub fn types(&mut self, ammo: &str, now: f64) -> Vec<i64> {
        self.seen.insert(ammo.to_string(), now);
        let recent = |a: &str| self.seen.get(a).is_some_and(|t| now - t <= 60.0);
        let ids = AMMO_TYPE_IDS.iter().filter(|(a, _)| recent(a));
        ids.map(|(_, id)| *id).collect()
    }

    /// Asmodeus' Fervor grows with each kill.
    pub fn killed(&mut self, lasers: &Lasers, p: &Profile, now: f64) {
        let ship = ship_lasers(p, lasers);
        lasers.fervor_kill(&ship, &mut self.fervor.0, &mut self.fervor.1, now);
    }
}
