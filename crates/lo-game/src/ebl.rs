//! Eternal Black Light (`ebl.py`): the CPU and its portal on the company's X-BL, the endless waves, the checkpoints, the boosters, the
//! reward of the single life, the indicator and the Rank tab. The waves run in `mode_run`.

use crate::bundles::Msg;
use crate::map_links::MapLinks;
use crate::mode_run::{Act, After, Mode, Scale, Stage};
use crate::monthly_rankings as monthly;
use crate::rankings::Rankings;
use crate::shop::Shop;
use lo_core::pyrandom::Random;
use lo_core::settings::truthy;
use lo_data::GameData;
use lo_save::Profile;
use serde_json::{Map, Value, json};

/// + 0 the X-BL portal, + 1 continue, + 2 exit.
const PORTAL: i64 = 156_900_000;
/// The waves with a title of their own.
const TITLES: [i64; 5] = [51, 102, 255, 510, 612];
const NAME: &str = "Eternal Black Light";

pub struct Ebl {
    /// `pve_modes.json`'s `ebl`.
    d: Value,
}

/// What entering one of the mode's maps shows first, and the waves if some run there.
pub struct Arrival {
    pub acts: Vec<Act>,
    pub visit: Option<Visit>,
}

/// The waves left in this room.
pub struct Visit {
    d: Value,
    waves: Vec<Value>,
    /// The waves already done on entering.
    start: i64,
    rank: Value,
}

fn int(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_f64().map(|f| f as i64))
        .unwrap_or(0)
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// The profile's `pve.ebl`, made if missing.
fn record(p: &mut Profile) -> &mut Map<String, Value> {
    if !p.d["pve"].is_object() {
        p.d["pve"] = json!({});
    }
    if !p.d["pve"]["ebl"].is_object() {
        p.d["pve"]["ebl"] = json!({});
    }
    p.d["pve"]["ebl"].as_object_mut().expect("just made")
}

fn run(p: &Profile) -> &Value {
    &p.d["pve"]["ebl"]["run"]
}

fn run_mut(p: &mut Profile) -> &mut Value {
    &mut record(p)["run"]
}

/// `wave_in_lap`: the next wave (1-51) and the lap (1...) after `done` waves.
fn wave_in_lap(d: &Value, done: i64) -> (i64, i64) {
    let n = int(&d["type"]).max(1);
    (done % n + 1, done / n + 1)
}

/// `room_map`: the map of the next wave.
fn room_map(d: &Value, p: &Profile) -> i64 {
    let (w, _) = wave_in_lap(d, int(&run(p)["wave"]));
    let room = int(&d["waves"][w as usize - 1]["room"]);
    int(&d["maps"][room as usize - 1])
}

/// `mods`: the boosters' bonuses, only on the mode's maps.
pub fn mods(d: &Value, p: &Profile) -> Vec<(String, f64)> {
    let here = int(&p.d["position"]["mapId"]);
    let active = run(p)["active"].as_object();
    let Some(active) = active.filter(|_| list(&d["maps"]).iter().any(|m| int(m) == here)) else {
        return Vec::new();
    };
    let key = |t: &str| {
        let t: i64 = t.parse().ok()?;
        let b = list(&d["boosters"]).iter().find(|b| int(&b["type"]) == t)?;
        Some(text(&b["key"]).to_string())
    };
    let bonus = |v: &Value| v.as_f64().unwrap_or(0.0) / 100.0;
    active
        .iter()
        .filter_map(|(t, v)| Some((key(t)?, bonus(v))))
        .collect()
}

/// `roll`: three options, a type chosen before is rarer.
fn roll(d: &Value, run: &mut Value, rng: &mut Random) {
    let mut pool: Vec<Value> = list(&d["boosters"]).to_vec();
    let tiers: Vec<f64> = list(&d["booster_tier"])
        .iter()
        .filter_map(Value::as_f64)
        .collect();
    let mut out = Vec::new();
    for _ in 0..3 {
        let of = |b: &Value| run["weight"][b["type"].to_string()].as_f64().unwrap_or(1.0);
        let weights: Vec<f64> = pool.iter().map(of).collect();
        let at: Vec<usize> = (0..pool.len()).collect();
        let b = pool.remove(rng.choices(&at, &weights, 1)[0]);
        let values = list(&b["values"]);
        let n = values.len().min(tiers.len());
        let v = rng.choices(&values[..n], &tiers[..n], 1)[0].clone();
        out.push(json!([b["type"], v]));
    }
    run["option"] = json!(out);
}

fn exit_portal(p: &Profile, size: (f64, f64), side: bool) -> Value {
    let home = match int(&p.d["pilot"]["factionId"]) {
        2 => 307,
        3 => 308,
        _ => 306,
    };
    let x = (size.0 / 2.0).floor() as i64 + if side { 1200 } else { 0 };
    json!({"gateId": PORTAL + 2, "x": x, "y": (size.1 / 2.0).floor() as i64, "target": home, "designId": 1, "gate": "ebl",
           "exit": true})
}

/// `checkpoint_gates`: go on, or leave.
fn checkpoint_portals(d: &Value, p: &Profile, size: (f64, f64)) -> [Act; 2] {
    let (x, y) = ((size.0 / 2.0).floor() as i64, (size.1 / 2.0).floor() as i64);
    [
        Act::AddPortal(
            json!({"gateId": PORTAL + 1, "x": x - 1200, "y": y, "target": room_map(d, p), "designId": d["portal"],
                              "gate": "ebl", "arrival": [10500, 6550]}),
        ),
        Act::AddPortal(exit_portal(p, size, true)),
    ]
}

impl Mode for Visit {
    fn title(&self) -> &str {
        NAME
    }

    fn waves(&self) -> &[Value] {
        &self.waves
    }

    /// Stronger with every lap; the run's uridium has a limit.
    fn scale(&mut self, s: &mut Stage, i: usize, tip: &str) -> Option<Scale> {
        let (_, lap) = wave_in_lap(&self.d, self.start + i as i64);
        let of = |v: &Value| v.as_f64().unwrap_or(1.0);
        let k = of(&self.d["kind_multiplier"]).powf((lap - 1) as f64)
            * of(&self.waves[i]["multiplier"]);
        let mut extra = json!({});
        let reward = &s.ctx.kinds[tip]["reward"];
        let uridium = (reward["uridium"].as_f64().unwrap_or(0.0) * k) as i64;
        let r = run_mut(s.p);
        if int(&r["uridium"]) >= int(&self.d["uridium_limit"]) {
            let mut rest = reward.clone();
            for v in rest
                .as_object_mut()
                .into_iter()
                .flat_map(|m| m.values_mut())
            {
                *v = json!((v.as_f64().unwrap_or(0.0) * k) as i64);
            }
            rest["uridium"] = json!(0);
            extra["reward"] = rest;
        } else {
            r["uridium"] = json!(int(&r["uridium"]) + uridium);
        }
        Some(Scale {
            hp: k,
            damage: k,
            reward: k,
            extra,
        })
    }

    fn started(&mut self, s: &mut Stage, i: usize) {
        let done = self.start + i as i64;
        let (_, lap) = wave_in_lap(&self.d, done);
        let text = format!("{NAME} - Wave {} (lap {lap})", done + 1);
        s.send(vec![Shop::screen_big(&text)]);
    }

    fn done(&mut self, s: &mut Stage, _i: usize) -> After {
        let now = s.view.now;
        let done = int(&run(s.p)["wave"]) + 1;
        run_mut(s.p)["wave"] = json!(done);
        let best = done > int(&s.p.d["pve"]["ebl"]["best"]);
        if best {
            let r = record(s.p);
            r.insert("best".into(), json!(done));
            r.insert("best_at".into(), json!((now * 1000.0) as i64));
        }
        s.p.mark_dirty();
        s.p.ach("gate_wave", json!({"type": "ETERNAL_GATE", "wave": done}));
        monthly::record(s.p, "ebl", done, now);
        if TITLES.contains(&done) {
            let title = format!("title_achievement_eternalblacklight-wave{done}");
            crate::ranks::grant_title(s.p, &title);
        }
        if best {
            s.p.ach("record_ebl", json!({}));
        }
        let first = &self.d["erebus"];
        if first["wave"] == json!(done) && !truthy(&s.p.d["pve"]["ebl"]["erebus"]) {
            record(s.p).insert("erebus".into(), json!(true));
            s.acts.push(Act::Prize(text(&first["item"]).to_string(), 1));
            s.log("   EBL: first round finished, Erebus given".into());
        }
        s.send(vec![(
            "EternalBlacklightWaveInfoCommand".into(),
            wave_info(s.p),
        )]);
        let (w, _) = wave_in_lap(&self.d, done - 1);
        let points = int(&self.d["control"][w.to_string()]);
        if points == 0 {
            return After::Next;
        }
        let r = run_mut(s.p);
        r["points"] = json!(int(&r["points"]) + points);
        if list(&r["option"]).is_empty() {
            roll(&self.d, r, s.rng);
        }
        s.acts.extend(checkpoint_portals(&self.d, s.p, s.size));
        let more = if points > 1 { "s" } else { "" };
        let text = format!(
            "Checkpoint! +{points} booster point{more}. Continue or leave (your progress is kept)."
        );
        s.send(vec![
            Shop::screen_big(&text),
            booster_msg(s.p),
            info_cmd(&self.d, s.p),
            rank_cmd(s.p, &self.rank, now),
        ]);
        s.log(format!("   EBL checkpoint: wave {done}, +{points} points"));
        After::Halt
    }

    /// One life: the reward of the tier reached.
    fn on_death(&mut self, s: &mut Stage) -> i64 {
        if !truthy(run(s.p)) {
            return 0;
        }
        let d = &self.d;
        let done = int(&run(s.p)["wave"]);
        let within = |t: &&Value| int(&t["min_value"]) <= done && done <= int(&t["max_count"]);
        let tier = list(&d["death_reward"]).iter().find(within);
        let tier = tier.filter(|_| done > 0);
        let begin = s.acts.len();
        let mut won = "no reward".to_string();
        if let Some(t) = tier {
            let mut prize = |item: &Value, n: &Value| {
                s.acts.push(Act::Prize(text(item).to_string(), int(n)));
            };
            prize(&d["part"], &t["part"]);
            if truthy(&t["umbra"]) {
                prize(&d["umbra"], &t["umbra"]);
            }
            let chance = d["iac"][2].as_f64().unwrap_or(0.0);
            let chance = s.ctx.settings.chance("drop", chance, Some("mod"));
            if truthy(&t["iac"]) && s.rng.random() < chance {
                prize(&d["iac"][0], &d["iac"][1]);
            }
            won = format!("{} Blacklight Shard", t["part"]);
        }
        record(s.p).insert("run".into(), Value::Null);
        s.p.mark_dirty();
        let line = format!("   EBL ended: {done} waves; {won}");
        s.acts.insert(begin, Act::Log(line));
        s.acts.push(Act::Stats);
        s.send(vec![
            Shop::screen_big(&format!("{NAME} ended at wave {done}.")),
            info_cmd(d, s.p),
            rank_cmd(s.p, &self.rank, s.view.now),
        ]);
        0
    }
}

fn booster(t: i64, v: i64) -> Value {
    json!({"_": "EternalBlacklightBoosterCommand", "value": v, "boosterType": t})
}

fn wave_info(p: &Profile) -> Value {
    json!({"furthestWave": int(&p.d["pve"]["ebl"]["best"]), "currentWave": int(&run(p)["wave"])})
}

/// `booster_cmd`: the three options, the points and the active boosters.
fn booster_cmd(p: &Profile) -> Value {
    let r = run(p);
    let option = |i: usize| booster(int(&r["option"][i][0]), int(&r["option"][i][1]));
    let mut active: Vec<(&String, i64)> = r["active"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(t, v)| (t, int(v)))
        .collect();
    active.sort();
    let active: Vec<Value> = active
        .iter()
        .map(|(t, v)| booster(t.parse().unwrap_or(0), *v))
        .collect();
    json!({
        "option1": option(0),
        "option2": option(1),
        "option3": option(2),
        "skillPointInfo": {"_": "EternalBlacklightSkillPointInfoCommand", "skillPoint": int(&r["points"])},
        "currentBooster": active,
    })
}

fn booster_msg(p: &Profile) -> Msg {
    ("EternalBlacklightBoosterInfoCommand".into(), booster_cmd(p))
}

fn named(mut v: Value, name: &str) -> Value {
    v["_"] = json!(name);
    v
}

/// `EternalBlacklightInfoCommand`: the waves, the CPU count and the boosters.
fn info_cmd(d: &Value, p: &Profile) -> Msg {
    let cpus = p.ammo(text(&d["cpu"])) as i64;
    (
        "EternalBlacklightInfoCommand".into(),
        json!({
            "waveInfo": named(wave_info(p), "EternalBlacklightWaveInfoCommand"),
            "cpuInfoCommand": {"_": "EternalBlacklightCpuInfoCommand", "cpuCount": cpus},
            "boosterInfoCommand": named(booster_cmd(p), "EternalBlacklightBoosterInfoCommand"),
        }),
    )
}

/// `when`: the Rank tab's last update (`best_at`, ms or seconds).
fn when(p: &Profile) -> String {
    let t = p.d["pve"]["ebl"]["best_at"].as_f64().unwrap_or(0.0);
    if t == 0.0 {
        return String::new();
    }
    let secs = if t > 1e11 { t / 1000.0 } else { t };
    lo_core::pytime::from_timestamp(secs)
        .map(|d| d.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

/// `EternalBlacklightRankingEventInfoCommand`: the month's ranking (furthest wave).
fn rank_cmd(p: &Profile, ranges: &Value, now: f64) -> Msg {
    let row = |r: &monthly::Row| {
        let at = if r.3 { when(p) } else { String::new() };
        json!({"_": "EternalBlacklightRankModule", "waves": r.2, "name": r.1, "rank": r.0, "lastUpdateTime": at})
    };
    let (top, me) = monthly::table(p, "ebl", None, 10, now);
    (
        "EternalBlacklightRankingEventInfoCommand".into(),
        json!({
            "playerRankRanges": ranges,
            "rankInfoCommand": {"_": "EternalBlacklightRankInfoCommand",
                                "topRankers": top.iter().map(row).collect::<Vec<_>>(), "myRank": row(&me)},
            "isEventEnabled": true,
        }),
    )
}

impl Ebl {
    pub fn load(data: &GameData) -> Result<Ebl, String> {
        let d = data
            .raw("pve_modes.json")
            .map_err(|e| format!("pve_modes.json: {e}"))?;
        Ok(Ebl {
            d: d["ebl"].clone(),
        })
    }

    /// The CPU's item.
    pub fn cpu(&self) -> &str {
        text(&self.d["cpu"])
    }

    pub fn on_map(&self, map_id: i64) -> bool {
        list(&self.d["maps"]).iter().any(|m| int(m) == map_id)
    }

    /// The server's names are BL-1, BL-2, BL-3.
    fn own_bl(&self, links: &MapLinks, p: &Profile, map_id: i64) -> bool {
        links.name(map_id) == format!("BL-{}", int(&p.d["pilot"]["factionId"]))
    }

    /// `use_cpu`: the portal opens; `None`: not here, not now.
    pub fn use_cpu(
        &self,
        links: &MapLinks,
        settings: &lo_core::settings::Settings,
        p: &mut Profile,
        map_id: i64,
        log: &dyn Fn(&str),
    ) -> Option<Vec<Msg>> {
        let busy = truthy(&p.d["pve"]["ebl"]["gate"]) || truthy(run(p));
        let level = p.d["pilot"]["level"].as_i64().unwrap_or(1);
        if !self.own_bl(links, p, map_id)
            || busy
            || level < int(&self.d["level"])
            || !crate::shot::use_ammo(p, settings, self.cpu(), 1)
        {
            return None;
        }
        record(p).insert("gate".into(), json!(true));
        p.mark_dirty();
        log("   Eternal CPU: gate at X-BL");
        Some(vec![
            Shop::screen_big("The Eternal Black Light gate has opened."),
            self.info_cmd(p),
        ])
    }

    pub fn portals(&self, links: &MapLinks, p: &Profile, map_id: i64) -> Vec<Value> {
        let open = truthy(&p.d["pve"]["ebl"]["gate"]) || truthy(run(p));
        if !open || !self.own_bl(links, p, map_id) {
            return Vec::new();
        }
        let (w, h) = links.map_size(map_id);
        vec![
            json!({"gateId": PORTAL, "x": w / 2, "y": h / 2 - 1500, "target": 0, "designId": self.d["portal"],
                    "gate": "ebl", "windowed": "ebl"}),
        ]
    }

    /// `gate_jump`: a new run, or the room of the one that goes on -> its map.
    pub fn gate_jump(&self, p: &mut Profile, now: f64, log: &dyn Fn(&str)) -> i64 {
        if !truthy(run(p)) {
            let r = record(p);
            let fresh = json!({"wave": 0, "points": 0, "option": [], "weight": {}, "active": {}, "uridium": 0, "start": now});
            r.insert("run".into(), fresh);
            r.insert("gate".into(), json!(false));
            p.mark_dirty();
            log("   Eternal Black Light: run started");
        }
        room_map(&self.d, p)
    }

    /// `attach`: one of the mode's maps opens.
    pub fn arrive(
        &self,
        ranks: &Rankings,
        p: &Profile,
        map_id: i64,
        size: (f64, f64),
        now: f64,
    ) -> Arrival {
        if !truthy(run(p)) {
            return Arrival {
                acts: vec![Act::AddPortal(exit_portal(p, size, false))],
                visit: None,
            };
        }
        let mut shown = vec![self.info_cmd(p), booster_msg(p)];
        if room_map(&self.d, p) != map_id {
            // back at a checkpoint after leaving the game there: its portals, no wave
            shown.push(self.rank_cmd(p, ranks, now));
            let mut acts = checkpoint_portals(&self.d, p, size).to_vec();
            acts.push(Act::Send(shown));
            return Arrival { acts, visit: None };
        }
        let start = int(&run(p)["wave"]);
        let (w, _) = wave_in_lap(&self.d, start);
        let all = list(&self.d["waves"]);
        let room = &all[w as usize - 1]["room"];
        let left = |x: &&Value| {
            x["room"] == *room && text(&x["name"]).parse::<i64>().is_ok_and(|n| n >= w)
        };
        let visit = Visit {
            waves: all.iter().filter(left).cloned().collect(),
            d: self.d.clone(),
            start,
            rank: json!(ranks.ranges(7)),
        };
        Arrival {
            acts: vec![Act::Send(shown)],
            visit: Some(visit),
        }
    }

    pub fn info_cmd(&self, p: &Profile) -> Msg {
        info_cmd(&self.d, p)
    }

    pub fn rank_cmd(&self, p: &Profile, ranks: &Rankings, now: f64) -> Msg {
        rank_cmd(p, &json!(ranks.ranges(7)), now)
    }

    /// `choose`: one of the three boosters for a point -> chosen? (the ship's values change), the window's message.
    pub fn choose(
        &self,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        log: &dyn Fn(&str),
    ) -> (bool, Msg) {
        // the client may send 0-2 or 1-3
        let i = int(&f["choosenOption"]);
        let i = if (1..=3).contains(&i) { i - 1 } else { i };
        let r = run(p);
        let option = usize::try_from(i).ok().map(|i| r["option"][i].clone());
        let option = option.filter(|o| o.is_array() && int(&r["points"]) > 0);
        let Some(option) = option else {
            return (false, booster_msg(p));
        };
        let (t, v) = (option[0].to_string(), int(&option[1]));
        let r = run_mut(p);
        let total = int(&r["active"][t.as_str()]) + v;
        r["active"][t.as_str()] = json!(total);
        let w = r["weight"][t.as_str()].as_f64().unwrap_or(1.0);
        r["weight"][t.as_str()] = json!(w * self.d["booster_decay"].as_f64().unwrap_or(1.0));
        r["points"] = json!(int(&r["points"]) - 1);
        roll(&self.d, r, rng);
        p.mark_dirty();
        log(&format!("   EBL booster: type {t} +{v}% (total {total}%)"));
        (true, booster_msg(p))
    }
}
