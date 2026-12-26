//! What happens to the pilot's hull and shield between two hits (`world.repair_tick`, `shield_tick`, `form_shield_tick`, `lab_time`,
//! `music_tick`), and the protection its map needs to resolve the hits.

use super::*;

/// The repair robot, the refills and the combat music.
#[derive(Default)]
pub(crate) struct Hull {
    pub repairing: bool,
    /// The client must hear about a change of `repairing` (`BeaconCommand`).
    pub beacon: bool,
    next_repair: f64,
    next_shield: f64,
    next_second: f64,
    music: bool,
    /// What the map was last told about the zones and the cloak.
    stance: Option<lo_world::Stance>,
    /// The map's asteroids (`exclusion_zones`).
    asteroids: Option<(i64, Vec<lo_game::gate_check::Zone>)>,
}

fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

/// `Profile.set_hull` for one value -> what it gained.
fn set(p: &mut Profile, key: &str, max: &str, v: f64) -> f64 {
    let (old, top) = (num(p.d["ship"].get(key)), num(p.d["ship"].get(max)));
    let new = v.clamp(0.0, top.max(0.0)).trunc();
    if new != old {
        p.d["ship"][key] = json!(new as i64);
        p.mark_dirty();
    }
    new - old
}

fn shield_msg(p: &Profile) -> Msg {
    let g = &p.d["ship"];
    let f = |k: &str| num(g.get(k)) as i64;
    (
        "AttributeShieldUpdateCommand".to_string(),
        json!({"shieldNow": f("shield"), "shieldMax": f("shieldMax")}),
    )
}

/// `repair_rate`: HP per second of the fitted robot (every pilot is Premium: twice as fast).
fn repair_rate(game: &Player, p: &mut Profile, mods: &serde_json::Map<String, Value>) -> f64 {
    let robots = &game.items.e["repair_robots"];
    let fitted = extras::equipped(p, None);
    let Some(r) = fitted.iter().find_map(|l| robots.get(l.as_str())) else {
        return 0.0;
    };
    let boost =
        (1.0 + num(mods.get("repair"))) * game.settings.multiplier("repair_speed", None) * 2.0;
    match r.get("full_repair_sec").and_then(Value::as_f64) {
        Some(sec) => num(p.d["ship"].get("hitMax")) / sec * boost,
        None => num(r.get("hp_per_minute")) / 60.0 * boost,
    }
}

fn robot_highlight() -> Value {
    json!({"itemId": "equipment_extra_repbot_rep", "itemSource": {"_": "UiItemSourceModule", "itemSource": 0},
           "highlightType": {"_": "HighlightTypeModule", "type": 3}})
}

impl Session {
    pub(crate) fn last_combat(&self) -> f64 {
        *self.combat_at.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn beacon_again(&mut self) {
        self.hull.beacon = true;
        self.check_gates(lo_core::pytime::now()).await;
    }

    /// The hull or shield changed in the profile: the map follows.
    pub(crate) fn tell_map(&self, hp: f64, shield: f64) {
        if (hp != 0.0 || shield != 0.0)
            && let Some(link) = &self.map
        {
            let _ = link.handle.try_send(lo_world::MapCmd::Refill {
                player: link.player,
                hp: hp as i64,
                shield: shield as i64,
            });
        }
    }

    /// `set_hull` with its messages and the "+amount" numbers: 0 leaves the hull or the shield out.
    pub(crate) fn heal(&self, hp: f64, shield: f64) -> Vec<Msg> {
        let (msgs, gain) = {
            let mut p = self.game.lock();
            let uid = p.user_id().unwrap_or(0);
            let (mut msgs, mut healed, mut gain) = (Vec::new(), Vec::new(), [0.0; 2]);
            let parts = [
                ("HPT", "hitPoints", "hitMax", hp),
                ("SHD", "shield", "shieldMax", shield),
            ];
            for (i, (kind, key, max, add)) in parts.into_iter().enumerate() {
                if add == 0.0 {
                    continue;
                }
                let old = num(p.d["ship"].get(key));
                gain[i] = set(&mut p, key, max, old + add);
                let g = &p.d["ship"];
                let f = |k: &str| num(g.get(k)) as i64;
                msgs.push(if i == 0 {
                    (
                        "HitpointInfoCommand".to_string(),
                        json!({"hitpoints": f("hitPoints"), "hitpointsMax": f("hitMax"), "nanoHull": f("nanoHull"),
                               "nanoHullMax": f("maxNanoHull")}),
                    )
                } else {
                    shield_msg(&p)
                });
                if gain[i] > 0.0 {
                    let text = format!("0|A|HL|{uid}|{uid}|{kind}|{}|{}", f(key), gain[i] as i64);
                    healed.push(self.legacy(&text));
                }
            }
            msgs.extend(healed);
            (msgs, gain)
        };
        self.tell_map(gain[0], gain[1]);
        msgs
    }

    /// What protects the ship changed: the map does not wait for the next second.
    pub(crate) fn push_defense(&mut self, now: f64) {
        let game = self.game.clone();
        let defense = {
            let mut p = game.lock();
            let mods = game.mods(&mut p, &mut self.rng, now);
            self.defense(&mut p, &mods, now)
        };
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(lo_world::MapCmd::Defense {
                player: link.player,
                defense: Box::new(defense),
            });
        }
    }

    /// `start_repair` (the robot's shortcut): not while fighting, nor with a full hull.
    pub(crate) async fn start_repair(&mut self) {
        let now = lo_core::pytime::now();
        let game = self.game.clone();
        let wait = num(game.items.e.get("repair_cooldown_sec"));
        let rate = {
            let mut p = game.lock();
            let mods = game.mods(&mut p, &mut self.rng, now);
            let (hp, max) = (
                num(p.d["ship"].get("hitPoints")),
                num(p.d["ship"].get("hitMax")),
            );
            if hp <= 0.0 || hp >= max || now - self.last_combat() < wait {
                0.0
            } else {
                repair_rate(&game, &mut p, &mods)
            }
        };
        if rate == 0.0 {
            let off = (
                "UIItemRemoveHighlightCommand".to_string(),
                robot_highlight(),
            );
            let _ = self.write(game.encode_msgs(vec![off]));
            return;
        }
        if !self.hull.repairing {
            self.hull.next_repair = now + 1.0;
        }
        self.hull.repairing = true;
        self.beacon_again().await;
        let mut on = robot_highlight();
        on["soundModule"] = json!({"_": "SoundTriggerModule", "playSound": false, "soundId": 0});
        let on = ("UIItemAddHighlightCommand".to_string(), on);
        let _ = self.write(game.encode_msgs(vec![on]));
        game.log(&format!("   repair robot worked ({rate:.0} HP/s)"));
    }

    pub(crate) async fn stop_repair(&mut self) {
        if !std::mem::take(&mut self.hull.repairing) {
            return;
        }
        self.beacon_again().await;
        let off = (
            "UIItemRemoveHighlightCommand".to_string(),
            robot_highlight(),
        );
        let _ = self.write(self.game.encode_msgs(vec![off]));
    }

    /// The step of the hull, ten times a second like the world's.
    pub(crate) async fn hull_tick(&mut self, now: f64) {
        let game = self.game.clone();
        let e = &game.items.e;
        let (hp, max) = {
            let p = game.lock();
            let g = &p.d["ship"];
            (num(g.get("hitPoints")), num(g.get("hitMax")))
        };
        let dead = hp <= 0.0;
        let quiet = now - self.last_combat();
        // the combat music starts with the fight and ends with it
        let fight = !dead && quiet < num(e.get("out_of_combat_sec"));
        if fight != self.hull.music {
            self.hull.music = fight;
            let mut msgs = vec![(
                "CombatMusicCommand".to_string(),
                json!({"combatEvent": if fight { 0 } else { 1 }}),
            )];
            if !fight && !dead && hp < max {
                let kind = lo_game::tips::SHIP_REPAIR;
                let mut p = game.lock();
                let log = |s: &str| game.log(s);
                msgs.extend(lo_game::tips::show(&game.settings, &mut p, kind, &log));
            }
            self.reply(msgs);
        }
        if self.hull.repairing {
            if dead || quiet < num(e.get("repair_cooldown_sec")) {
                self.stop_repair().await;
            } else if now >= self.hull.next_repair {
                self.hull.next_repair = now + 1.0;
                let (msgs, gain, full) = {
                    let mut p = game.lock();
                    let mods = game.mods(&mut p, &mut self.rng, now);
                    let rate = repair_rate(&game, &mut p, &mods);
                    let gain = set(&mut p, "hitPoints", "hitMax", hp + rate);
                    let g = &p.d["ship"];
                    let f = |k: &str| num(g.get(k)) as i64;
                    let mut msgs = vec![(
                        "HitpointInfoCommand".to_string(),
                        json!({"hitpoints": f("hitPoints"), "hitpointsMax": f("hitMax"), "nanoHull": f("nanoHull"),
                               "nanoHullMax": f("maxNanoHull")}),
                    )];
                    if gain > 0.0 {
                        let uid = p.user_id().unwrap_or(0);
                        let (n, m) = game.items.legacy(&format!(
                            "0|A|HL|{uid}|{uid}|HPT|{}|{}",
                            f("hitPoints"),
                            gain as i64
                        ));
                        msgs.push((n.to_string(), m));
                    }
                    (msgs, gain, f("hitPoints") >= f("hitMax"))
                };
                self.reply(msgs);
                self.tell_map(gain, 0.0);
                if full {
                    self.stop_repair().await;
                    game.log("   repair done");
                }
            }
        }
        if now < self.hull.next_second {
            return;
        }
        self.hull.next_second = now + 1.0;
        let hurt = *self.game.hurt_at.lock().unwrap_or_else(|e| e.into_inner());
        let (msgs, gain, defense) = {
            let mut p = game.lock();
            let mods = game.mods(&mut p, &mut self.rng, now);
            let m = |k: &str| num(mods.get(k));
            let mut msgs = Vec::new();
            let (sh, top) = (
                num(p.d["ship"].get("shield")),
                num(p.d["ship"].get("shieldMax")),
            );
            let mut gain = 0.0;
            // the shield refills some time after the last damage taken; firing does not stop it
            let k = game.settings.multiplier("shield_regen", None);
            if !dead
                && sh < top
                && k > 0.0
                && now >= self.hull.next_shield
                && now - hurt >= num(e.get("regen_cooldown_sec"))
                && m("shield_decay_sec") <= 0.0
            {
                self.hull.next_shield = now + 1.0;
                let rate = num(e.get("shield_regen_sec")) * (1.0 + m("shield_regen")) * k;
                gain += set(&mut p, "shield", "shieldMax", sh + (top * rate).max(1.0));
                msgs.push(shield_msg(&p));
            }
            // Diamond and 3D Dome refill it even while fighting, Moth and 3D Wheel drain it
            let (up, down) = (m("shield_refill_sec"), m("shield_decay_sec"));
            if !dead && (up != 0.0 || down != 0.0) {
                let cap = m("shield_refill_max");
                let add = (top * up).min(if cap != 0.0 { cap } else { top * up }) - top * down;
                let now_sh = num(p.d["ship"].get("shield"));
                let d = set(&mut p, "shield", "shieldMax", now_sh + add);
                if d != 0.0 {
                    gain += d;
                    msgs.push(shield_msg(&p));
                }
            }
            // the engine and shield upgrades are spent minute by minute
            for part in [2, 3] {
                let n = p.lab_due(part, num(e["lab"].get("minute_sec")), now);
                if n > 0 {
                    msgs.extend(self.lab_spend(&mut p, part, n));
                }
            }
            (msgs, gain, self.defense(&mut p, &mods, now))
        };
        if !msgs.is_empty() {
            self.reply(msgs);
        }
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(lo_world::MapCmd::Defense {
                player: link.player,
                defense: Box::new(defense),
            });
        }
        self.tell_map(0.0, gain);
    }

    pub(crate) fn in_peace(&self) -> bool {
        self.hull.stance.as_ref().is_some_and(|s| s.peace.is_some())
    }

    /// `near_zone`, on this pilot's map.
    pub(crate) fn in_zone(&self, x: f64, y: f64, margin: f64) -> bool {
        let zones = self.hull.stance.as_ref().map(|s| &s.zones);
        zones.is_some_and(|z| z.iter().any(|z| z.holds(x, y, margin)))
    }

    /// The new map knows nothing of the ship yet.
    pub(crate) fn forget_stance(&mut self) {
        self.hull.stance = None;
    }

    /// The zone around the ship, the fight and the cloak: what lets the aliens chase it.
    pub(crate) fn send_stance(&mut self, pos: lo_world::Pos, now: f64, fighting: bool, gone: bool) {
        let game = self.game.clone();
        let Some(gc) = self.gate_ctx.as_ref() else {
            return;
        };
        let zone = |station: bool| {
            move |&(x, y, r): &(f64, f64, f64)| lo_world::PeaceZone { x, y, r, station }
        };
        let place = |s: &Value| {
            let f = |k: &str| num(s.get(k));
            (f("posX"), f("posY"), f("peaceRadius"))
        };
        let mut soft: Vec<_> = gc.safe.iter().chain(&gc.givers).map(zone(false)).collect();
        if gc.dmz_after.is_none_or(|t| now <= gc.entered + t) {
            soft.extend(gc.gate_peace.iter().map(zone(false)));
        }
        let home = gc.home.as_ref().map(|s| zone(true)(&place(s)));
        let peace = home
            .iter()
            .chain(&soft)
            .find(|z| z.holds(pos.x, pos.y, 0.0))
            .copied();
        if self.hull.asteroids.as_ref().map(|a| a.0) != Some(gc.map_id) {
            let z = game
                .cbs_assets
                .zones(&game.templates, &game.links, gc.map_id);
            self.hull.asteroids = Some((gc.map_id, z));
        }
        let asteroids = self.hull.asteroids.as_ref().map(|a| a.1.as_slice());
        let mut zones: Vec<_> = asteroids
            .unwrap_or_default()
            .iter()
            .map(zone(true))
            .collect();
        zones.extend(gc.station.as_ref().map(|s| zone(true)(&place(s))));
        zones.extend(soft);
        let (cloaked, clan) = {
            let p = game.lock();
            let clan = p.d["pilot"].get("clanId").and_then(Value::as_i64);
            (
                ship_ability::cloaked(&game.items, &p, now),
                clan.unwrap_or(0),
            )
        };
        let old = self.hull.stance.as_ref();
        let zones = match old {
            Some(o) if *o.zones == zones => o.zones.clone(),
            _ => Arc::new(zones),
        };
        let new = lo_world::Stance {
            peace,
            fighting,
            cloaked,
            gone,
            clan,
            zones,
        };
        if old == Some(&new) {
            return;
        }
        if let Some(link) = &self.map
            && link.handle.try_send(lo_world::MapCmd::Stance {
                player: link.player,
                stance: new.clone(),
            })
        {
            self.hull.stance = Some(new);
        }
    }

    fn defense(
        &self,
        p: &mut Profile,
        mods: &serde_json::Map<String, Value>,
        now: f64,
    ) -> lo_world::Defense {
        let game = &self.game;
        let m = |k: &str| num(mods.get(k));
        let skill = game.skill_tree.mods(p);
        let flat = skill.iter().find(|(k, _)| k.as_str() == "hp_flat");
        let flat = flat.map_or(0.0, |(_, v)| *v);
        let skill = skill
            .iter()
            .find(|(k, _)| k.as_str() == "evasion")
            .map_or(0.0, |(_, v)| *v);
        let white = game.skill_tree.maxed(p, "8");
        const RESERVES: &str = "tech_anti-ai-emergency-reserves";
        let floor = if lo_game::technology::is_active(p, RESERVES, now) {
            num(game.items.e["technology"]["items"][RESERVES].get("min_hp"))
        } else {
            0.0
        };
        let mine_proof = lo_game::technology::is_active(p, "tech_anti-mine-transmitter", now);
        // the abilities that change what a hit does
        let ability = |k: &str| {
            let v = ship_ability::effect(&game.items, p, k, now);
            v.map_or(0.0, |v| v.as_f64().unwrap_or(f64::from(truthy(&v))))
        };
        let last_stand = ship_ability::ship_items(&game.items, p).iter().any(|i| {
            let s = &p.d["ship_abilities"][i];
            let e = ship_ability::effect_def(&game.items, p, i);
            e.get("last_stand").is_some_and(truthy)
                && truthy(&s["built"])
                && now >= s["ready"].as_f64().unwrap_or(0.0)
        });
        let g = &p.d["ship"];
        let f = |k: &str| num(g.get(k)) as i64;
        lo_world::Defense {
            max_hp: f("hitMax"),
            max_shield: f("shieldMax"),
            hp: f("hitPoints"),
            shield: f("shield"),
            nano: f("nanoHull"),
            absorb: p
                .d
                .get("shield_absorb")
                .and_then(Value::as_f64)
                .unwrap_or(0.8),
            evasion: m("evasion"),
            skill_evasion: skill,
            laser_taken: m("laser_taken"),
            damage_taken: m("damage_taken"),
            shield_damage_taken: m("shield_damage_taken"),
            white_shield: white,
            npc_damage: game.settings.multiplier("npc_damage", Some("map")),
            wave_damage: game.settings.multiplier("npc_damage", Some("wave")),
            npc_hit: game.settings.multiplier("npc_hit_chance", None),
            hp_floor: floor as i64,
            base_hp: (stats::ship_row(&game.items, p, None)["hp"]
                .as_f64()
                .unwrap_or_else(|| num(p.d["ship"].get("hitMax")))
                + flat) as i64,
            mine_proof,
            mirror: ability("mirror"),
            absorb_hp: ability("absorb_hp"),
            reflect: ability("reflect_laser") != 0.0,
            player_damage: game.settings.multiplier("player_damage", Some("pve")),
            undying: ability("undying"),
            last_stand,
            shell: None,
        }
    }
}
