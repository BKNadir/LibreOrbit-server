//! The fights around the Clan Battle Stations: the work of every second, the alien raids, the rival clans, the stations' weapons and the pilot's
//! own hits.

use super::window::asset_id;
use super::*;

/// An alien of a raid about to come.
#[derive(Clone, Debug)]
pub struct Raider {
    pub kind: String,
    pub at: (f64, f64),
    /// Where it flies first.
    pub to: (f64, f64),
    /// Its hull and shield together, and its damage to the station.
    pub hp: f64,
    pub damage: i64,
}

/// A raid's alien as the map knows it.
#[derive(Clone, Debug, Default)]
pub struct Unit {
    pub id: i64,
    pub name: String,
    pub at: (f64, f64),
    pub goal: (f64, f64),
    /// It fights a pilot.
    pub engaged: bool,
    pub damage: i64,
}

/// What a raid does on the map.
#[derive(Clone, Debug)]
pub enum RaidAct {
    Move {
        id: i64,
        to: (f64, f64),
    },
    /// Its laser at the station ends.
    Cease(i64),
    /// It fired at the station.
    Fired(i64),
    /// A module hits an alien.
    Hit {
        id: i64,
        from: i64,
        damage: i64,
        attack: i64,
    },
    Say(Vec<Msg>),
}

/// Who a station can fire at: the pilot's ship or P.E.T.
#[derive(Clone, Debug)]
pub struct Foe {
    pub id: i64,
    pub at: (f64, f64),
    pub pet: bool,
    pub evasion: f64,
    /// The laser damage it takes, a factor.
    pub laser: f64,
    /// The skill shield's look.
    pub shield: bool,
}

/// A station's shot.
#[derive(Clone, Debug)]
pub struct StationShot {
    pub from: i64,
    pub target: i64,
    pub pet: bool,
    pub visual: Msg,
    pub hit: bool,
    pub damage: i64,
    pub attack: i64,
    /// For the death screen.
    pub name: String,
}

/// `weapon_visual`: one rocket of a RAM module, a laser module's beam.
fn weapon_visual(md: &Value, from: i64, target: i64, hit: bool) -> Msg {
    if text(md, "weapon") == "rocket" {
        return (
            "HellstormAttackCommand".into(),
            json!({"attackerId": from, "targetId": target, "hit": hit, "currentLoad": 1,
                   "rocketType": {"_": "AmmunitionTypeModule", "typeValue": 23}}),
        );
    }
    laser(from, target)
}

fn laser(from: i64, target: i64) -> Msg {
    (
        "AttackLaserRunCommand".into(),
        json!({"attackerId": from, "targetId": target, "laserColor": 0, "isDiminishedBySkillShield": false,
               "skilledLaser": false, "visualType": 0}),
    )
}

pub fn missed(target: i64, attack: i64) -> Msg {
    (
        "AttackMissedCommand".into(),
        json!({"attackType": {"_": "AttackTypeModule", "attackTypeValue": attack}, "targetUserId": target, "skillColorId": 0}),
    )
}

fn far(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

impl Cx<'_> {
    /// `tick`: once a second, without the fights on the map.
    pub fn tick(&mut self) -> Vec<Msg> {
        let (now, cbs) = (self.now, self.cbs);
        let mut msgs = Vec::new();
        let prime = cbs.prime_time(now);
        if self.view.prime.is_some_and(|p| p != prime) && !self.clan_name().is_empty() {
            let state = if prime { "started" } else { "ended" };
            let line = format!("0|n|MSG|1|1|msg_primetime_{state}|");
            let (n, m) = self.items.legacy(&line);
            msgs.push((n.to_string(), m));
        }
        self.view.prime = Some(prime);
        // the shared asteroids' work is done once a second, by whichever session comes first
        let run = match self.shared.as_deref_mut() {
            Some(h) if now < h.next => false,
            Some(h) => {
                h.next = now + 1.0;
                true
            }
            None => true,
        };
        if run {
            for aid in self.ids() {
                let out = self.tick_asteroid(aid);
                if self.shared.is_none() {
                    msgs.extend(out);
                }
            }
        }
        let Some(here) = self.here else {
            return msgs;
        };
        if self.shared.is_some() {
            msgs.extend(self.refresh_changed());
        }
        if !here.dead && cbs.on(here.map).next().is_some() {
            let near = cbs
                .on(here.map)
                .find(|r| far((r.x as f64, r.y as f64), (here.x, here.y)) <= cbs.range())
                .map(|r| r.uid);
            if near != self.view.near {
                let tip = |aid: i64, on: bool| {
                    let id = json!(asset_id(aid, HULL));
                    let (n, m) = crate::map_links::asset_available(&id, "ttip_cbs", on, &[]);
                    (n.to_string(), m)
                };
                if let Some(old) = self.view.near {
                    msgs.push(tip(old, false));
                    msgs.push((
                        "OutOfBattleStationRangeCommand".into(),
                        json!({"battleStationId": asset_id(old, HULL)}),
                    ));
                }
                if let Some(new) = near {
                    msgs.push(tip(new, true));
                    msgs.extend(self.ui_msgs(new));
                    msgs.extend(crate::tips::show(&self.cbs.settings, self.p, 27, self.log));
                }
                self.view.near = near;
            }
        }
        msgs
    }

    pub(super) fn seen_key(&self, a: &Value) -> (i64, String, i64) {
        let state = text(a, "state").to_string();
        let relation = if matches!(state.as_str(), "built" | "building") {
            self.diplomacy(a)
        } else {
            0
        };
        (int(a, "version"), state, relation)
    }

    /// `refresh_changed`: the shared asteroids something happened to.
    fn refresh_changed(&mut self) -> Vec<Msg> {
        let (mut msgs, mut star) = (Vec::new(), false);
        for aid in self.ids() {
            let a = self.get(aid);
            let new = self.seen_key(&a);
            let old = self.view.seen.insert(aid, new.clone());
            if old.as_ref() == Some(&new) {
                continue;
            }
            let old = old.unwrap_or((0, "vacant".into(), 0));
            star |= (old.1, old.2) != (new.1, new.2);
            if self.on_map(aid) {
                msgs.extend(self.refresh_assets(aid));
                if self.view.near == Some(aid) {
                    msgs.extend(self.ui_msgs(aid));
                }
            }
        }
        if star {
            msgs.extend(self.starmap_msgs());
        }
        msgs
    }

    fn tick_asteroid(&mut self, aid: i64) -> Vec<Msg> {
        let now = self.now;
        let mut msgs = Vec::new();
        let a = self.get(aid);
        let rival = text(&a, "owner") == "rival";
        let here = self.on_map(aid);
        if !rival {
            let done: Vec<i64> = Self::slots(&a)
                .into_iter()
                .filter(|(_, y)| {
                    int(y, "install_sec") != 0
                        && !flag(y, "installed")
                        && now >= field(y, "install_end")
                })
                .map(|(s, _)| s)
                .collect();
            for s in &done {
                self.ast(aid)["slots"][s.to_string()]["installed"] = json!(true);
            }
            if !done.is_empty() {
                self.mark();
                self.bump(aid);
                let vacant = text(&a, "state") == "vacant";
                if here && self.view.near == Some(aid) {
                    msgs.push(self.state_msg(aid, vacant));
                }
                if here && text(&a, "state") == "built" {
                    msgs.extend(self.refresh_assets(aid));
                }
            }
        }
        if text(&a, "state") == "building" && now >= field(&a, "build_end") {
            msgs.extend(self.finish_build(aid));
        }
        if text(self.ast(aid), "state") == "built" && !rival {
            msgs.extend(self.deflector_tick(aid));
            msgs.extend(self.repair_tick(aid));
        }
        msgs.extend(self.rival_tick(aid));
        msgs
    }

    // ---- the virtual rival clans

    fn rival_tick(&mut self, aid: i64) -> Vec<Msg> {
        let (now, cbs) = (self.now, self.cbs);
        let a = self.get(aid);
        let rival = text(&a, "owner") == "rival";
        if self.shared.as_ref().is_some_and(|h| h.bots) {
            return self.clear_rival(aid, rival || a.get("rival").is_some_and(|r| !r.is_null()));
        }
        let r = &cbs.d["rival"];
        match text(&a, "state") {
            "vacant" => {
                if a.get("rival").is_none() {
                    let mut rnd =
                        Random::from_str_seed(&format!("{aid}-{}", int(&a, "rival_round")));
                    if rnd.random() < f(&r["probability"]) {
                        let h = &r["duration_hours"];
                        let hours = rnd.uniform(f(&h[0]), f(&h[1]));
                        let own = if self.shared.is_none() {
                            self.faction()
                        } else {
                            0
                        };
                        let clans = r["clans"].as_array().map_or(&[][..], Vec::as_slice);
                        let name = rnd.choice(clans).clone();
                        let foes: Vec<i64> = (1..=3).filter(|c| *c != own).collect();
                        let company = *rnd.choice(&foes);
                        let b = self.ast(aid);
                        b["rival"] = name;
                        b["rival_progress"] = json!(0.0);
                        b["rival_speed"] = json!(1.0 / (hours * 3600.0));
                        b["rival_company"] = json!(company);
                        b["rival_last"] = json!(now);
                    } else {
                        self.ast(aid)["rival"] = Value::Null;
                    }
                    self.mark();
                }
                let own = self.own_progress(&a);
                let b = self.ast(aid);
                if !b["rival"].is_string() {
                    return Vec::new();
                }
                let slow = if own > 0.0 { 0.5 } else { 1.0 };
                let since = b.get("rival_last").map_or(now, f);
                let done =
                    field(b, "rival_progress") + (now - since) * field(b, "rival_speed") * slow;
                b["rival_progress"] = json!(done.min(1.0));
                b["rival_last"] = json!(now);
                if done >= 1.0 && own < 1.0 {
                    return self.rival_build(aid);
                }
                Vec::new()
            }
            "built" if rival => {
                let df = &a["deflector"];
                let on = flag(r, "deflector_outside_prime")
                    && !cbs.prime_time(now)
                    && now >= field(df, "closed_until");
                let mut msgs = Vec::new();
                if flag(df, "on") != on {
                    self.ast(aid)["deflector"]["on"] = json!(on);
                    self.bump(aid);
                    self.mark();
                    msgs = self.deflector_visuals(aid);
                }
                msgs.extend(self.rival_repair(aid));
                msgs
            }
            _ => Vec::new(),
        }
    }

    /// The bots' clans race for the asteroid: the virtual one leaves it.
    fn clear_rival(&mut self, aid: i64, there: bool) -> Vec<Msg> {
        if !there {
            return Vec::new();
        }
        let now = self.now;
        let r = self.ast(aid);
        if text(r, "owner") == "rival" {
            r["state"] = json!("vacant");
            r["slots"] = json!({});
            r["deflector"] = json!({"on": false, "sec": 0.0, "closed_until": 0.0, "last": now});
            r.as_object_mut().map(|r| r.shift_remove("owner"));
        }
        if let Some(r) = r.as_object_mut() {
            for k in [
                "rival",
                "rival_progress",
                "rival_speed",
                "rival_company",
                "rival_last",
            ] {
                r.shift_remove(k);
            }
        }
        self.bump(aid);
        self.mark();
        (self.log)(&format!(
            "   CBS: {} cleared of the fake rival (bots present)",
            self.cbs.name(aid)
        ));
        let mut msgs = self.starmap_msgs();
        if self.on_map(aid) {
            msgs.extend(self.refresh_assets(aid));
        }
        msgs
    }

    fn rival_repair(&mut self, aid: i64) -> Vec<Msg> {
        let now = self.now;
        let r = self.ast(aid);
        let dt = (now - r.get("last_repair").map_or(now, f)).clamp(0.0, 5.0);
        r["last_repair"] = json!(now);
        let slow = &self.cbs.d["passive_repair"];
        let a = self.get(aid);
        if dt == 0.0 || now - field(&a, "attack_at") < f(&slow["delay_sec"]) {
            return Vec::new();
        }
        let mut changed = Vec::new();
        for (s, mut y) in Self::slots(&a) {
            let (full, shield) = self.cbs.full(&y);
            let (hp, sh) = (field(&y, "hp"), field(&y, "shield"));
            if hp <= 0.0 || (hp >= full as f64 && sh >= shield as f64) {
                continue;
            }
            y["hp"] = at_most(full, json!(hp + f(&slow["hp_sec"]) * dt));
            y["shield"] = at_most(shield, json!(sh + shield as f64 * 0.02 * dt));
            self.put_fitted(aid, s, y);
            changed.push(s);
        }
        if changed.is_empty() {
            return Vec::new();
        }
        self.mark();
        if !self.on_map(aid) || now < field(&a, "repair_notice") {
            return Vec::new();
        }
        self.ast(aid)["repair_notice"] = json!(now + 5.0);
        changed.retain(|s| *s != DEFLECTOR);
        changed
            .iter()
            .filter_map(|s| self.info_cmd(aid, *s))
            .collect()
    }

    /// `rival_build`: the rival was first; the modules already there go home.
    fn rival_build(&mut self, aid: i64) -> Vec<Msg> {
        const SATS: [&str; 8] = [
            "module_ltm-lr",
            "module_ltm-mr",
            "module_ltm-hr",
            "module_ram-la",
            "module_ram-ma",
            "module_repm-1",
            "module_honm-1",
            "module_xpm-1",
        ];
        let (now, cbs) = (self.now, self.cbs);
        let a = self.get(aid);
        let free = Self::slots(&a);
        let mut rnd = Random::from_str_seed(&format!("{aid}-b"));
        let mut slots = Map::new();
        for s in 0..SLOTS {
            let loot = match s {
                HULL => "module_hulm-1",
                DEFLECTOR => "module_defm-1",
                2 | 3 => SATS[s as usize - 2],
                _ => rnd.choice(&SATS[..5]),
            };
            let hp = level_value(&cbs.md(loot)["hp"], 0) * f(&cbs.d["rival"]["hp_multiplier"]);
            let hp = hp as i64;
            let shield = (hp as f64 * f(&cbs.d["shield_ratio"])) as i64;
            slots.insert(
                s.to_string(),
                json!({"loot": loot, "level": 0, "hp": hp, "shield": shield, "maximum": hp}),
            );
        }
        for (_, y) in &free {
            self.give_back(y);
        }
        let b = self.ast(aid);
        b["state"] = json!("built");
        b["owner"] = json!("rival");
        b["slots"] = Value::Object(slots);
        b["founded"] = json!(now);
        b["deflector"] = json!({"on": true});
        if let Some(b) = b.as_object_mut() {
            b.shift_remove("clan");
        }
        self.bump(aid);
        self.mark();
        let name = text(&a, "rival").to_string();
        let name = if name.is_empty() {
            text(self.ast(aid), "rival").to_string()
        } else {
            name
        };
        (self.log)(&format!(
            "   CBS: rival {name} built the {} station ({} player modules to the inventory)",
            cbs.name(aid),
            free.iter().filter(|(_, y)| y.get("iid").is_some()).count()
        ));
        let mut msgs = vec![self.stm(
            "msg_station_built",
            &[
                ("CLAN", name),
                ("STATION", cbs.name(aid).to_string()),
                ("MAP", self.map_name(aid)),
            ],
        )];
        msgs.extend(self.starmap_msgs());
        if self.on_map(aid) {
            msgs.extend(self.refresh_assets(aid));
        }
        msgs
    }

    // ---- the pilot's hits

    /// `shielded`: the deflector protects the station; the panel can turn the other clans' off.
    pub(super) fn shielded(&self, a: &Value) -> bool {
        a.get("deflector").is_some_and(|d| flag(d, "on"))
            && (self.cbs.settings.switch("cbs_deflector") || self.mine(a))
    }

    /// `asset_module`: the living module behind a structure of this map.
    fn asset_module(&mut self, uid: i64) -> Option<(i64, i64, Value)> {
        let (aid, slot) = self.cbs.asset_slot(uid)?;
        if !self.on_map(aid) {
            return None;
        }
        let a = self.get(aid);
        let m = (text(&a, "state") == "built").then(|| self.fitted(&a, slot))??;
        (field(&m, "hp") > 0.0).then_some((aid, slot, m))
    }

    /// `asset_pos`: friendly and protected ones too.
    pub fn asset_pos(&mut self, uid: i64) -> Option<(f64, f64)> {
        let (aid, slot, _) = self.asset_module(uid)?;
        Some(self.cbs.place(aid, slot))
    }

    pub fn asset_select(&mut self, uid: i64) -> Vec<Msg> {
        let at = self.asset_module(uid);
        at.and_then(|(aid, slot, _)| self.info_cmd(aid, slot))
            .into_iter()
            .collect()
    }

    /// `asset_attackable`: the client's warning, `None` when it can be hit.
    pub fn asset_denied(&mut self, uid: i64) -> Option<Msg> {
        let mut key = "msg_station_not_atackable";
        if let Some((aid, _, _)) = self.asset_module(uid) {
            let a = self.get(aid);
            match self.attack_denied(&a) {
                Some(why) => key = why,
                None if !self.shielded(&a) => return None,
                None => {}
            }
        }
        Some(self.stm(key, &[]))
    }

    /// `assets_near`: what a blast reaches.
    pub fn assets_near(&mut self, at: (f64, f64), r: f64) -> Vec<i64> {
        let cbs = self.cbs;
        let map = self.here.map_or(0, |h| h.map);
        let ids: Vec<i64> = cbs.on(map).map(|a| a.uid).collect();
        let mut out = Vec::new();
        for aid in ids {
            for uid in (0..SLOTS)
                .filter(|s| *s != DEFLECTOR)
                .map(|s| asset_id(aid, s))
            {
                let near = self.asset_pos(uid).is_some_and(|p| far(p, at) <= r);
                if near && self.asset_denied(uid).is_none() {
                    out.push(uid);
                }
            }
        }
        out
    }

    /// `asset_damage` -> messages and the shield it took.
    pub fn asset_damage(
        &mut self,
        uid: i64,
        dmg: i64,
        attack: i64,
        kind: Impact,
        attacker: i64,
    ) -> (Vec<Msg>, i64) {
        let now = self.now;
        if let Some(denied) = self.asset_denied(uid) {
            return (vec![denied], 0);
        }
        let Some((aid, slot, before)) = self.asset_module(uid) else {
            return Default::default();
        };
        let (me, user) = (self.me(), self.p.user_id().unwrap_or(0).to_string());
        let r = self.ast(aid);
        r["attack_at"] = json!(now);
        let mut aggro = r["aggro"].as_object().cloned().unwrap_or_default();
        aggro.retain(|_, t| now - f(t) < AGGRO_SEC);
        aggro.insert(user, json!(now));
        r["aggro"] = Value::Object(aggro);
        let bots = text(r, "owner") == "bot";
        let full = self.cbs.full(&before).0;
        let by = self.clan_name();
        if bots {
            // a bots' clan knows who shot
            let name = self.p.d["pilot"]["userName"].clone();
            let r = self.ast(aid);
            r["last_player"] = json!(now);
            r["last_attacker"] = name;
            r["last_attacker_clan"] = json!(by);
        }
        // the module after the hit, even when the station falls with it
        let shield = field(&before, "shield");
        let real = if kind == Impact::Shield {
            (dmg.max(0) as f64).min(shield)
        } else {
            dmg.max(0) as f64
        };
        let (msgs, drained) = self.damage_module(aid, slot, dmg, &by, kind, Some(&me));
        let taken = match kind {
            Impact::Shield => real,
            Impact::Hull => 0.0,
            Impact::Both => shield.min((real * 0.8).trunc()),
        };
        let hp = (field(&before, "hp") - (real - taken)).max(0.0);
        let amount = (field(&before, "hp") - hp + taken) as i64;
        let hit = (
            "AttackHitCommand".to_string(),
            json!({"attackType": {"_": "AttackTypeModule", "attackTypeValue": attack}, "attackerId": attacker, "victimId": uid,
                   "victimHitpoints": hp as i64, "victimShield": (shield - taken) as i64, "victimNanoHull": 0,
                   "damage": amount, "skilled": attack == 1, "strike": false, "cannonType": 0}),
        );
        let bar = (
            "AttackHitAssetCommand".to_string(),
            json!({"assetId": uid, "hitpointsNow": hp as i64, "hitpointsMax": full}),
        );
        let mut out = vec![hit, bar];
        if self.shared.is_some() {
            self.posts.push(Post::Hit {
                asset: uid,
                msgs: out.clone(),
            });
        }
        out.extend(msgs.into_iter().filter(|m| m.0 != "AssetInfoCommand"));
        (out, drained)
    }

    // ---- the stations' weapons

    /// `rival_fire`: every station that takes the pilot for an enemy fires at the nearest of ship and P.E.T.
    pub fn fire(&mut self, foes: &[Foe]) -> Vec<StationShot> {
        let (now, cbs) = (self.now, self.cbs);
        let mut out = Vec::new();
        let map = self.here.map_or(0, |h| h.map);
        for aid in cbs.on(map).map(|r| r.uid) {
            let a = self.get(aid);
            let rival = text(&a, "owner") == "rival";
            if text(&a, "state") != "built" || !self.shoots_at(&a) {
                continue;
            }
            let tag = if rival {
                text(&a, "rival").to_string()
            } else {
                self.st_clan(&a).map_or("", |k| text(k, "tag")).to_string()
            };
            for (s, y) in Self::slots(&a) {
                if !rival && y.get("module").is_none() {
                    continue;
                }
                let Some(m) = self.fitted(&a, s) else {
                    continue;
                };
                let md = cbs.md(text(&m, "loot"));
                let from = asset_id(aid, s);
                let key = (-aid, s);
                if text(md, "weapon").is_empty()
                    || field(&m, "hp") <= 0.0
                    || now < self.view.next_shot.get(&key).copied().unwrap_or(0.0)
                {
                    continue;
                }
                let at = cbs.place(aid, s);
                let reach = foes.iter().filter(|t| far(t.at, at) <= field(md, "range"));
                let Some(foe) = reach.min_by(|a, b| {
                    let d = |t: &Foe| (far(t.at, at), t.pet);
                    d(a).partial_cmp(&d(b)).unwrap_or(std::cmp::Ordering::Equal)
                }) else {
                    continue;
                };
                self.view
                    .next_shot
                    .insert(key, now + field(md, "interval_sec"));
                let hit =
                    self.rng.random() < field(md, "hit") * (1.0 - foe.evasion.clamp(0.0, 1.0));
                let attack = i64::from(text(md, "weapon") != "rocket");
                let k = if attack == 1 { foe.laser.max(0.0) } else { 1.0 };
                let mut visual = weapon_visual(md, from, foe.id, hit);
                if attack == 1 {
                    visual.1["isDiminishedBySkillShield"] = json!(k < 1.0 || foe.shield);
                }
                let dmg = cbs.damage(md, int(&m, "level"));
                let dmg = dmg * f(&cbs.d["rival"]["damage_multiplier"]) * k;
                out.push(StationShot {
                    from,
                    target: foe.id,
                    pet: foe.pet,
                    visual,
                    hit,
                    damage: dmg.round_ties_even() as i64,
                    attack,
                    name: format!("{} [{tag}]", text(md, "code")),
                });
            }
        }
        out
    }

    // ---- the alien raids

    /// `raid_tick`: the raids that begin now, each with its asteroid.
    pub fn raids_due(&mut self) -> Vec<(i64, Vec<Raider>)> {
        let (now, cbs) = (self.now, self.cbs);
        let mut out = Vec::new();
        for aid in cbs.on(self.here.map_or(0, |h| h.map)).map(|r| r.uid) {
            let a = self.get(aid);
            if text(&a, "state") != "built" || text(&a, "owner") == "rival" {
                continue;
            }
            let due = if self.shared.is_some() {
                field(&a, "next_raid")
            } else {
                self.view.next_raid.get(&aid).copied().unwrap_or(0.0)
            };
            if flag(&a["deflector"], "on") || !cbs.prime_time(now) || now < due {
                continue;
            }
            let next = now + f(&cbs.d["raid"]["interval_min"]) * 60.0;
            self.view.next_raid.insert(aid, next);
            self.ast(aid)["next_raid"] = json!(next);
            out.push((aid, self.raid(aid)));
        }
        out
    }

    /// `spawn_raid`, with what the client says of it.
    pub fn raid(&mut self, aid: i64) -> Vec<Raider> {
        let cbs = self.cbs;
        let map = cbs.row(aid).map_or(0, |r| r.map);
        let (w, h) = self.links.map_size(map);
        let r = &cbs.d["raid"];
        let kinds = r["kinds"]
            .get(self.links.map_class(map))
            .and_then(Value::as_array);
        let kinds: Vec<String> = kinds
            .map(|k| {
                k.iter()
                    .filter_map(|k| Some(k.as_str()?.to_string()))
                    .collect()
            })
            .filter(|k: &Vec<String>| !k.is_empty())
            .unwrap_or_else(|| vec!["81".into()]);
        let (x, y) = cbs.place(aid, HULL);
        let n = self
            .rng
            .randint(f(&r["count"][0]) as i64, f(&r["count"][1]) as i64);
        let (hp, damage) = self.raid_power(aid, n);
        let mut out = Vec::new();
        for _ in 0..n {
            let turn = self.rng.uniform(0.0, 2.0 * std::f64::consts::PI);
            let away = self.rng.uniform(900.0, 1300.0);
            let at = (
                (x + turn.cos() * away)
                    .trunc()
                    .max(300.0)
                    .min(w as f64 - 300.0),
                (y + turn.sin() * away)
                    .trunc()
                    .max(300.0)
                    .min(h as f64 - 300.0),
            );
            let kind = self.rng.choice(&kinds).clone();
            out.push(Raider {
                kind,
                at,
                to: self.around(x, y),
                hp,
                damage: damage as i64,
            });
        }
        (self.log)(&format!("   CBS: {} alien raid ({n})", cbs.name(aid)));
        out
    }

    fn around(&mut self, x: f64, y: f64) -> (f64, f64) {
        let dx = self.rng.randint(-300, 300) as f64;
        (x + dx, y + self.rng.randint(-200, 200) as f64)
    }

    pub fn raid_msg(&self, aid: i64) -> Msg {
        let name = format!("Battle Station {}", self.cbs.name(aid));
        Shop::screen_key("msg_object_under_attack", true, &[("ASSET_NAME", &name)])
    }

    /// `raid_power`: hull and shield of each alien, and its damage, by the station's strength.
    fn raid_power(&mut self, aid: i64, n: i64) -> (f64, f64) {
        let cbs = self.cbs;
        let b = &cbs.d["raid"];
        let a = self.get(aid);
        let boost = 1.0 + self.booster_pct(&a, "damage") / 100.0;
        let (mut dps, mut total) = (0.0, 0.0);
        for (s, _) in Self::slots(&a) {
            let Some(m) = self.fitted(&a, s).filter(|m| field(m, "hp") > 0.0) else {
                continue;
            };
            let md = cbs.md(text(&m, "loot"));
            total += field(&m, "hp") + field(&m, "shield");
            if !text(md, "weapon").is_empty() {
                let shot = cbs.damage(md, int(&m, "level"));
                dps += shot * boost * field(md, "hit") / field(md, "interval_sec");
            }
        }
        let sec = f(&b["duration_sec"]);
        let shots = sec / self.attack_interval;
        let n = n as f64;
        (dps * sec / n, total * f(&b["damage_ratio"]) / shots / n)
    }

    /// `raid_fight`: the raid against one station. The aliens' damage comes back as messages, the rest is for the map.
    pub fn raid_fight(&mut self, aid: i64, units: &[Unit]) -> (Vec<Msg>, Vec<RaidAct>) {
        let (now, cbs) = (self.now, self.cbs);
        let (mut msgs, mut acts) = (Vec::new(), Vec::new());
        let centre = cbs.place(aid, HULL);
        let a = self.get(aid);
        let targets: Vec<i64> = Self::slots(&a)
            .iter()
            .filter(|(s, _)| self.fitted(&a, *s).is_some_and(|m| field(&m, "hp") > 0.0))
            .map(|(s, _)| *s)
            .collect();
        for u in units {
            let key = (0, u.id);
            if u.engaged || now < self.view.next_shot.get(&key).copied().unwrap_or(0.0) {
                continue;
            }
            let away = far(u.at, centre) > 700.0;
            if away || targets.is_empty() {
                acts.push(RaidAct::Cease(u.id));
                if away && far(u.goal, centre) > 700.0 {
                    let to = self.around(centre.0, centre.1);
                    acts.push(RaidAct::Move { id: u.id, to });
                }
                continue;
            }
            acts.push(RaidAct::Fired(u.id));
            self.view.next_shot.insert(key, now + self.attack_interval);
            let sats: Vec<i64> = targets.iter().copied().filter(|s| *s > DEFLECTOR).collect();
            let slot = if sats.is_empty() {
                HULL
            } else {
                *self.rng.choice(&sats)
            };
            let dmg = (u.damage as f64 * self.rng.uniform(0.8, 1.0)) as i64;
            acts.push(RaidAct::Say(vec![laser(u.id, asset_id(aid, slot))]));
            msgs.extend(
                self.damage_module(aid, slot, dmg, &u.name, Impact::Both, None)
                    .0,
            );
            if text(self.ast(aid), "state") != "built" {
                return (msgs, acts);
            }
        }
        let a = self.get(aid);
        let boost = 1.0 + self.booster_pct(&a, "damage") / 100.0;
        for (s, y) in Self::slots(&a) {
            let Some(m) = self.fitted(&a, s).filter(|m| field(m, "hp") > 0.0) else {
                continue;
            };
            let md = cbs.md(text(&m, "loot"));
            let key = (aid, s);
            if text(md, "weapon").is_empty()
                || field(&y, "install_end") > now
                || now < self.view.next_shot.get(&key).copied().unwrap_or(0.0)
            {
                continue;
            }
            let at = cbs.place(aid, s);
            let near: Vec<i64> = units
                .iter()
                .filter(|u| far(u.at, at) <= field(md, "range"))
                .map(|u| u.id)
                .collect();
            if near.is_empty() {
                continue;
            }
            self.view
                .next_shot
                .insert(key, now + field(md, "interval_sec"));
            let id = *self.rng.choice(&near);
            let hit = self.rng.random() < field(md, "hit");
            let attack = i64::from(text(md, "weapon") != "rocket");
            let from = asset_id(aid, s);
            acts.push(RaidAct::Say(vec![weapon_visual(md, from, id, hit)]));
            acts.push(if hit {
                let dmg = cbs.damage(md, int(&m, "level")) * boost;
                RaidAct::Hit {
                    id,
                    from,
                    damage: dmg as i64,
                    attack,
                }
            } else {
                RaidAct::Say(vec![missed(id, attack)])
            });
        }
        (msgs, acts)
    }

    // ---- the GM console

    /// `gm`: `modules | build | accept | deflector | raid | rival` -> messages, and the asteroid a raid starts at.
    pub fn gm(&mut self, what: &str) -> (Vec<Msg>, Option<i64>) {
        let (now, cbs) = (self.now, self.cbs);
        let what = what.trim().to_lowercase();
        let has = |k: &str| what.contains(k);
        let mut msgs = Vec::new();
        if has("module") {
            for (loot, md) in cbs.d["modules"].as_object().into_iter().flatten() {
                let n = if int(md, "max_count") > 1 { 8 } else { 1 };
                let have = self.p.d["other_items"].get(loot).map_or(0, |v| f(v) as i64);
                self.p.d["other_items"][loot] = json!(have + n);
            }
            cbs.absorb(self.p);
            msgs.push(Shop::screen("GM: module set added to the inventory"));
        }
        let mut raid = None;
        if let Some(aid) = self.view.near {
            if has("build") || has("accept") {
                let r = self.ast(aid);
                for y in entries_mut(r, "slots") {
                    y["install_end"] = json!(0);
                }
                let state = text(r, "state").to_string();
                if state == "building" || has("accept") {
                    r["build_end"] = json!(0);
                    if state == "vacant" {
                        r["state"] = json!("building");
                        r["build_sec"] = json!(60);
                    }
                }
                msgs.push(Shop::screen("GM: construction finished"));
            }
            if has("deflector") {
                let df = &mut self.ast(aid)["deflector"];
                let on = !flag(df, "on");
                df["on"] = json!(on);
                df["closed_until"] = if on { json!(0) } else { json!(now + 3600.0) };
                if on && field(df, "sec") < 3600.0 {
                    df["sec"] = json!(3600);
                }
                df["last"] = json!(now);
                self.bump(aid);
                self.mark();
                msgs.extend(self.near_status(aid));
            }
            if has("raid") {
                raid = Some(aid);
                msgs.push(self.raid_msg(aid));
            }
            if has("rival") {
                let a = self.get(aid);
                if matches!(text(&a, "state"), "built" | "building") && text(&a, "owner") != "rival"
                {
                    msgs.push(Shop::screen("GM: your own station is here"));
                } else {
                    let company = if self.faction() != 1 { 1 } else { 2 };
                    let r = self.ast(aid);
                    r["rival"] = cbs.d["rival"]["clans"][0].clone();
                    r["rival_progress"] = json!(1.0);
                    r["rival_company"] = json!(company);
                    msgs.extend(self.rival_build(aid));
                }
            }
        }
        self.mark();
        if msgs.is_empty() {
            msgs.push(Shop::screen(
                "GM battleStation: modules | build | accept | deflector | raid | rival",
            ));
        }
        (msgs, raid)
    }
}
