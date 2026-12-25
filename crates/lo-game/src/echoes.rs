//! Deep Space Echoes (`echoes.py`), the levels themselves: the roster, the order inside a block, the waves, the ship to protect or to escort,
//! the reward. The windows and the state of the month are in `expedition`. The waves run in `mode_run`.

use crate::bundles::Msg;
use crate::expedition::Expedition;
use crate::extra_portals::home_map;
use crate::items::ItemData;
use crate::map_links::MapLinks;
use crate::mode_run::{Act, After, Ctx, Lair, Mode, Scale, Stage};
use crate::shop::Shop;
use lo_core::pyrandom::Random;
use lo_core::settings::truthy;
use lo_save::Profile;
use serde_json::{Value, json};
use std::sync::Arc;

const PORTAL: i64 = 155_900_000;
/// Where the pilot lands in the Command Hall.
pub const HALL_ARRIVAL: (f64, f64) = (10000.0, 6300.0);
/// The hall's building where the ships are chosen (`HALL_SHIPS`, `HANGAR_ASSET`).
const HALL_SHIPS: (i64, i64) = (9910, 6840);
const HANGAR_ASSET: i64 = 74;
/// `ExpeditionShowUiCommand`: what the client opens, or closes (3 the roster's window, 4 the start's).
pub const UI_TICKET: i64 = 1;
pub const UI_LEAVE: i64 = 5;
const UI_CLOSE_ROSTER: i64 = 3;
const UI_CLOSE_START: i64 = 4;
const UI_SELECT_ERR: i64 = 6;
/// The friendly ship holds this long against the level's strongest wave.
const ALLY_SURVIVE_SEC: f64 = 180.0;
const ESCORT_SPEED: f64 = 90.0;

/// The level that was started; it is played on the next map.
#[derive(Clone, Debug)]
pub struct Level {
    /// Its number in the run, and the one whose waves it has.
    pub no: i64,
    row: Value,
    ship: i64,
}

/// A level being played.
pub struct Visit {
    level: Level,
    waves: Vec<Value>,
    /// `map_layout`'s waiting places, on a destroy level.
    lairs: Value,
    center: (f64, f64),
    start: f64,
    end: f64,
    /// Where the escorted ship goes, and when it takes its next step.
    goal: (f64, f64),
    next_move: f64,
    over: bool,
    me: Arc<Expedition>,
}

/// What entering one of the mode's maps shows first, and the level if one starts there.
pub struct Arrival {
    pub acts: Vec<Act>,
    pub visit: Option<Visit>,
}

fn int(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_f64().map(|f| f as i64))
        .unwrap_or(0)
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.0)
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn holds(v: &Value, n: i64) -> bool {
    list(v).iter().any(|x| int(x) == n)
}

pub fn show_ui(kind: i64) -> Msg {
    (
        "ExpeditionShowUiCommand".into(),
        json!({"type": kind, "param0": "", "param1": ""}),
    )
}

fn push(v: &mut Value, x: Value) {
    if let Some(a) = v.as_array_mut() {
        a.push(x);
    }
}

fn hall_portal(hall: &Value, center: (f64, f64)) -> Act {
    Act::AddPortal(
        json!({"gateId": PORTAL + 4, "x": center.0 as i64, "y": center.1 as i64 + 1500, "target": hall, "designId": 301,
               "gate": "echoes", "arrival": [HALL_ARRIVAL.0 as i64, HALL_ARRIVAL.1 as i64]}),
    )
}

fn grant(s: &mut Stage, loot: &Value, amount: &Value) {
    let n = match amount.as_array() {
        Some(a) => s.rng.randint(int(&a[0]), int(&a[1])),
        None => int(amount),
    };
    s.acts.push(Act::Grant(text(loot).to_string(), n));
}

impl Visit {
    fn kind(&self) -> &str {
        text(&self.level.row["type"])
    }

    /// The level's strengthening, without its own hull factor.
    fn factor(&self) -> f64 {
        let power = self.level.row["power"].as_f64().unwrap_or(1.0);
        (1.0 + num(&self.me.d["scale_level"]) * (self.level.no - 1) as f64) * power
    }

    /// `toughen_ally`: the friendly ship's hull and shield, by the firepower of the level's strongest wave.
    fn ally(&self, ctx: &Ctx, shot_sec: f64) -> (i64, i64) {
        let row = |r: &Value| {
            let kind = ctx.kinds.get(text(&r[0]));
            num(&r[1]) * kind.map_or(0.0, |k| num(&k["damage"]))
        };
        let wave = |w: &Value| -> f64 {
            let groups = list(&w["groups"]).iter();
            groups.flat_map(list).map(row).sum()
        };
        let dps = self.waves.iter().map(wave).fold(0.0, f64::max);
        let dps = dps * self.factor() * 0.5 * 0.85 / shot_sec;
        let need = dps * ALLY_SURVIVE_SEC;
        let least = &self.me.d["friendly"];
        (
            num(&least["hp"]).max(need * 2.0 / 3.0) as i64,
            num(&least["shield"]).max(need / 3.0) as i64,
        )
    }

    fn end(&mut self, s: &mut Stage) {
        self.over = true;
        s.over = true;
        if s.view.ally.is_some() {
            s.acts.push(Act::AllyGone);
        }
    }

    fn win(&mut self, s: &mut Stage) {
        let now = s.view.now;
        let secs = (now - self.start) as i64;
        let n = self.level.no;
        let begin = s.acts.len();
        let d = &self.me.d;
        if !holds(&s.p.d["pve"]["echoes"]["first"], n) {
            let row = list(&d["levels"]).iter().find(|l| int(&l["level"]) == n);
            for r in row.map_or(&[][..], |l| list(&l["first"])) {
                grant(s, &r[0], &r[1]);
            }
            push(&mut s.p.d["pve"]["echoes"]["first"], json!(n));
        }
        let t = &d["repeat"];
        for (loot, base, more) in [
            ("currency_uridium", "uridium_base", "uridium_level"),
            ("ammunition_laser_ucb-100", "ucb_base", "ucb_level"),
        ] {
            let n = int(&t[base]) + int(&t[more]) * n;
            s.acts.push(Act::Grant(loot.into(), n));
        }
        let st = &mut s.p.d["pve"]["echoes"];
        st["level"] = json!(n + 1);
        st["highest"] = json!(int(&st["highest"]).max(n));
        st["duration"] = json!(int(&st["duration"]) + secs);
        s.p.mark_dirty();
        s.p.ach("gate", json!({"type": "EXPEDITION_GATE"}));
        let rewards = s.acts.split_off(begin);
        let boss = self.kind() == "boss";
        self.end(s);
        s.acts.push(hall_portal(&self.me.d["hall"], self.center));
        let chest = &self.me.d["echo_level"][n.to_string()];
        if boss && chest.is_string() {
            let (x, y) = s.view.ship;
            let mut near = |v: f64| (v + s.rng.uniform(-150.0, 150.0)).trunc();
            let at = (near(x), near(y));
            s.acts
                .push(Act::KeyedBox(text(chest).to_string(), at, None));
        }
        s.acts.extend(rewards);
        let time = format!("{}:{:02}", secs / 60, secs % 60);
        let info = self.me.info_cmd(s.p, now);
        s.send(vec![
            Shop::screen_key("log_msg_gg_completed_expedition", true, &[]),
            Shop::screen(&format!("Level {n} cleared in {time}!")),
            info,
        ]);
        s.log(format!("   Echoes level {n} finished: {secs} s"));
    }

    fn fail(&mut self, s: &mut Stage, why: &str) {
        self.end(s);
        s.acts.push(Act::Clear);
        s.acts.push(hall_portal(&self.me.d["hall"], self.center));
        let n = self.level.no;
        s.send(vec![Shop::screen_big(&format!("Level {n} failed: {why}"))]);
        s.log(format!("   Echoes level {n} lost: {why}"));
    }
}

impl Mode for Visit {
    fn title(&self) -> &str {
        "Deep Space Echoes"
    }

    fn waves(&self) -> &[Value] {
        &self.waves
    }

    fn scale(&mut self, _s: &mut Stage, _i: usize, _tip: &str) -> Option<Scale> {
        let k = self.factor();
        Some(Scale {
            hp: k * self.level.row["hp"].as_f64().unwrap_or(1.0),
            damage: k,
            reward: 1.0,
            extra: Value::Null,
        })
    }

    /// `lair`: on a destroy level the groups wait at their places.
    fn lair(&self, _ctx: &Ctx, row: usize) -> Option<Lair> {
        let spots = list(&self.lairs["waypoints"]);
        let at = spots.get(row % spots.len().max(1))?;
        Some((num(&at[0]), num(&at[1]), num(&self.lairs["radius"])))
    }

    fn started(&mut self, s: &mut Stage, i: usize) {
        let n = self.waves.len();
        if n > 1 {
            s.send(vec![Shop::screen(&format!("Wave {}/{n}", i + 1))]);
        }
    }

    fn done(&mut self, s: &mut Stage, i: usize) -> After {
        if i + 1 < self.waves.len() {
            return After::Next;
        }
        // an escort is won on arrival
        if self.kind() != "escort" || s.view.ally.is_none() {
            self.win(s);
        }
        After::Halt
    }

    fn tick(&mut self, s: &mut Stage) {
        if self.over {
            return;
        }
        let now = s.view.now;
        if now >= self.end {
            return self.fail(s, "Time is up.");
        }
        let with_ally = matches!(self.kind(), "guard" | "escort");
        let Some(at) = s.view.ally else {
            if with_ally {
                self.fail(s, "The protected ship was destroyed.");
            }
            return;
        };
        if self.kind() != "escort" {
            return;
        }
        let (dx, dy) = (self.goal.0 - at.0, self.goal.1 - at.1);
        let left = dx.hypot(dy);
        if left < 300.0 {
            return self.win(s);
        }
        if now >= self.next_move {
            let part = (1200.0 / left).min(1.0);
            let to = (at.0 + dx * part, at.1 + dy * part);
            let way = (to.0 - at.0).hypot(to.1 - at.1);
            let ms = (way / ESCORT_SPEED * 1000.0) as i64;
            self.next_move = now + ms as f64 / 1000.0;
            s.acts.push(Act::AllyMove(to, ESCORT_SPEED));
        }
    }

    /// The ship is out for the rest of the run, the level is lost.
    fn on_death(&mut self, s: &mut Stage) -> i64 {
        if !self.over {
            let none = &mut s.p.d["pve"]["echoes"]["none"];
            if !holds(none, self.level.ship) {
                push(none, json!(self.level.ship));
            }
            s.p.mark_dirty();
            self.fail(s, "Your ship is destroyed.");
        }
        0
    }
}

impl Expedition {
    pub fn on_map(&self, map_id: i64) -> bool {
        self.is_hall(map_id) || holds(&self.d["maps"], map_id)
    }

    pub fn is_hall(&self, map_id: i64) -> bool {
        int(&self.d["hall"]) == map_id
    }

    /// `enter_hall`: the hall's map, or why not.
    pub fn enter_hall(&self, p: &Profile) -> Result<i64, Msg> {
        let need = int(&self.d["level_requirement"]);
        if p.d["pilot"]["level"].as_i64().unwrap_or(1) < need {
            let text = format!("Deep Space Echoes requires level {need}.");
            return Err(Shop::screen(&text));
        }
        Ok(int(&self.d["hall"]))
    }

    /// `hangar_cmd`: the hall's building where the ships are chosen.
    pub fn hangar_cmd() -> Msg {
        (
            "AssetCreateCommand".into(),
            json!({"assetId": PORTAL + 9, "type": {"_": "AssetTypeModule", "typeValue": HANGAR_ASSET}, "userName": "Hangar",
                   "factionId": 2, "clanTag": "", "posX": HALL_SHIPS.0, "posY": HALL_SHIPS.1, "designId": 0, "expansionStage": 0,
                   "invisible": false, "visibleOnWarnRadar": false, "detectedByWarnRadar": true, "showBubble": true, "clanId": 0,
                   "clanRelation": {"_": "ClanRelationModule", "type": 0}, "modifier": []}),
        )
    }

    /// `sid_of`: the ship in this hangar, unless it is on loan.
    fn sid_of(p: &Profile, hangar: i64) -> Option<String> {
        let ships = p.d["ships"].as_object()?;
        let own = |s: &Value| int(&s["hangarId"]) == hangar && !truthy(&s["on_loan"]);
        ships.iter().find(|(_, s)| own(s)).map(|(k, _)| k.clone())
    }

    /// `select_ships`: the roster, which stays until a reset.
    pub(crate) fn select_ships(
        &self,
        shop: &Shop,
        p: &mut Profile,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
    ) -> Vec<Msg> {
        self.state(p, now);
        let ids: Vec<i64> = list(&f["hangarId"]).iter().map(int).collect();
        let once = ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len();
        let ok = !ids.is_empty()
            && once
            && ids.len() as i64 <= int(&self.d["roster"])
            && list(&p.d["pve"]["echoes"]["roster"]).is_empty()
            && ids.iter().all(|h| Self::sid_of(p, *h).is_some());
        if ok {
            p.d["pve"]["echoes"]["roster"] = json!(ids);
            p.mark_dirty();
            log(&format!("   Echoes kadrosu: {ids:?}"));
        }
        let stack = if ok {
            json!({"_": "BaseStackCommand", "type": 0, "enumBaseKey": 0, "stringBasekey": "", "argsList": []})
        } else {
            shop.stack_msg("eqt_error_generic")
        };
        vec![
            (
                "ExpeditionSelectShipCommand".into(),
                json!({"result": ok, "stack": stack}),
            ),
            show_ui(if ok { UI_CLOSE_ROSTER } else { UI_SELECT_ERR }),
        ]
    }

    /// The hall's start portal: the roster, or the ships to choose from first.
    pub fn start_window(&self, items: &ItemData, p: &mut Profile, now: f64) -> Vec<Msg> {
        self.state(p, now);
        let roster = p.d["pve"]["echoes"]["roster"].clone();
        if list(&roster).is_empty() {
            return vec![
                Shop::screen("Choose your ships first (hangar)."),
                self.ship_list(items, p, now),
            ];
        }
        let active = p.d["active_ship"].as_str().unwrap_or("").to_string();
        let selected = int(&p.d["ships"][active.as_str()]["hangarId"]);
        let sids: Vec<String> = list(&roster)
            .iter()
            .filter_map(|h| Self::sid_of(p, int(h)))
            .collect();
        let ships: Vec<Value> = sids
            .iter()
            .map(|sid| self.ship_cmd(items, p, sid))
            .collect();
        vec![(
            "ExpeditionSelectedShipListCommand".into(),
            json!({"shipCommands": ships, "selectedHangarId": selected}),
        )]
    }

    /// `level_no`: which level's waves the run's next level has; the order inside a block is drawn once.
    fn level_no(&self, p: &mut Profile, rng: &mut Random) -> i64 {
        let n = int(&p.d["pve"]["echoes"]["level"]);
        if n % 5 == 0 {
            return n;
        }
        let block = (n - 1) / 5;
        let order = &mut p.d["pve"]["echoes"]["order"];
        let at = ((n - 1) % 5) as usize;
        if let Some(l) = list(&order[block.to_string()]).get(at) {
            return int(l);
        }
        let mut drawn: Vec<i64> = (block * 5 + 1..block * 5 + 5).collect();
        rng.shuffle(&mut drawn);
        order[block.to_string()] = json!(drawn);
        p.mark_dirty();
        drawn[at]
    }

    /// `start_level`: the level to play and its map, or why not. `activate` puts the pilot into the ship.
    pub fn start_level(
        &self,
        p: &mut Profile,
        rng: &mut Random,
        f: &Value,
        now: f64,
        log: &dyn Fn(&str),
        activate: &mut dyn FnMut(&mut Profile, &mut Random, &str),
    ) -> Result<(Level, i64, Msg), Msg> {
        self.state(p, now);
        let ship = int(&f["hangarId"]);
        let sid = Self::sid_of(p, ship);
        let st = &p.d["pve"]["echoes"];
        let usable = holds(&st["roster"], ship) && !holds(&st["none"], ship);
        let Some(sid) = sid.filter(|_| usable) else {
            return Err(Shop::screen("This ship cannot be used."));
        };
        let no = int(&st["level"]);
        if no > list(&self.d["levels"]).len() as i64 {
            let text = "All levels are cleared. Reset to start again.";
            return Err(Shop::screen(text));
        }
        if !truthy(&st["run"]) {
            let ticket = text(&self.d["ticket"]);
            if p.resource(ticket) < 1.0 {
                return Err(show_ui(UI_TICKET));
            }
            p.add_resource(ticket, -1);
            p.d["pve"]["echoes"]["run"] = json!(true);
        }
        if p.d["active_ship"].as_str() != Some(&sid) {
            activate(p, rng, &sid);
        }
        let row = self.level_row(self.level_no(p, rng));
        let maps = list(&self.d["maps"]);
        let dest = int(&maps[(no - 1) as usize % maps.len()]);
        log(&format!(
            "   Echoes level {no} ({}, map of level {}) -> {dest}",
            text(&row["type"]),
            row["level"]
        ));
        Ok((Level { no, row, ship }, dest, show_ui(UI_CLOSE_START)))
    }

    /// `attach`: the hall, or a level's map; without a level only the way back.
    pub fn arrive(
        self: &Arc<Self>,
        ctx: &Ctx,
        p: &mut Profile,
        map_id: i64,
        level: Option<Level>,
        now: f64,
    ) -> Arrival {
        if self.is_hall(map_id) {
            let mut msgs = vec![Self::hangar_cmd(), self.info_cmd(p, now)];
            msgs.extend(self.jump_info(p));
            return Arrival {
                acts: vec![Act::Send(msgs)],
                visit: None,
            };
        }
        let links: &MapLinks = ctx.links;
        let (x, y) = links.center(map_id);
        let center = (num(&x), num(&y));
        let Some(level) = level else {
            return Arrival {
                acts: vec![hall_portal(&self.d["hall"], center)],
                visit: None,
            };
        };
        let sec = |v: &Value| v.as_f64().filter(|s| *s != 0.0);
        let limit = sec(&level.row["duration_sec"]).unwrap_or(num(&self.d["duration_sec"]));
        let kind = text(&level.row["type"]).to_string();
        let visit = Visit {
            waves: list(&level.row["waves"]).to_vec(),
            lairs: match kind.as_str() {
                "destroy" => links.layout.of(map_id)["ambush"].clone(),
                _ => Value::Null,
            },
            center,
            start: now,
            end: now + limit,
            goal: (links.map_size(map_id).0 as f64 - 2500.0, center.1),
            next_move: 0.0,
            over: false,
            me: self.clone(),
            level,
        };
        let mut acts = Vec::new();
        if matches!(kind.as_str(), "guard" | "escort") {
            let (hp, shield) = visit.ally(ctx, self.shot_sec);
            let x = if kind == "guard" { center.0 } else { 2500.0 };
            acts.push(Act::Ally(
                format!("pm_ally_{kind}"),
                (x, center.1),
                hp,
                shield,
            ));
        }
        let task = match kind.as_str() {
            "destroy" => "Destroy all enemies.",
            "guard" => "Protect the ship!",
            "escort" => "Escort the ship to its destination!",
            "boss" => "Destroy the boss!",
            _ => "",
        };
        // OpenOrbit's own rounding: the end minus the start
        let seconds = (visit.end - visit.start) as i64;
        acts.push(Act::Send(vec![
            (
                "ExpeditionStartInstanceCommand".into(),
                json!({"seconds": seconds}),
            ),
            Shop::screen_big(&format!("Level {}: {task}", visit.level.no)),
        ]));
        Arrival {
            acts,
            visit: Some(visit),
        }
    }

    /// `jump_info_cmd`: the blocks a pilot may skip to; nothing without one (the client would open an empty window).
    fn jump_info(&self, p: &Profile) -> Option<Msg> {
        let st = &p.d["pve"]["echoes"];
        let (level, top) = (int(&st["level"]), int(&st["highest"]));
        let jump = &self.d["jump"];
        let open = |x: &i64| level < *x && *x <= top;
        let levels: Vec<i64> = list(&jump["targets"])
            .iter()
            .map(int)
            .filter(open)
            .collect();
        if levels.is_empty() {
            return None;
        }
        let cost = |x: &i64| int(&jump["cost_block"]) * ((x - 1) / 5);
        let costs: Vec<i64> = levels.iter().map(cost).collect();
        Some((
            "ExpeditionJumpLevelInfoCommand".into(),
            json!({"levels": levels, "costs": costs}),
        ))
    }

    /// `ExpeditionBackRequest`: the company's home map.
    pub fn home(p: &Profile) -> i64 {
        home_map(p.d["pilot"]["factionId"].as_i64())
    }
}
