//! Shots between players (`player_combat.py`): who may be attacked, and what destroying a pilot pays.
//!
use crate::*;
use lo_game::{kill, ranks};

/// A pilot destroyed by this one.
pub(crate) struct Victim {
    pub uid: u64,
    pub name: String,
    pub loot: String,
    pub faction: i64,
    pub clan: i64,
}

fn int(v: &Value) -> i64 {
    v.as_i64().unwrap_or(0)
}

impl Session {
    pub(crate) fn stm(&self, key: &str) -> Msg {
        let (n, m) = self.game.items.legacy(&format!("0|A|STM|{key}"));
        (n.to_string(), m)
    }

    /// `attack_error`: why this pilot may not be attacked; checked again at every shot and impact.
    pub(crate) fn attack_error(&mut self, target: i64, aim: &lo_world::Aim) -> Option<Vec<Msg>> {
        let s = aim.ship.as_ref()?;
        let denied = |me: &Session, key: &str| Some(vec![me.stm(key)]);
        let selected = *self.selected.lock().unwrap_or_else(|e| e.into_inner()) == Some(target);
        if s.gone || !self.can_fire() || (s.cloaked && !selected) {
            return denied(self, "msg_grp_attack_impossible");
        }
        if self.same_group(target) {
            return denied(self, "msg_grp_attack_impossible");
        }
        // the zone does not end an attack that began outside of it
        if s.protected && self.attacking() != Some(target) {
            return denied(self, "peacearea");
        }
        // the others of a match are bots: a shot at one still protected starts, and does nothing
        if s.immune && !self.in_team_match() {
            return denied(self, "msg_grp_attack_impossible");
        }
        let (clan, faction, map_id) = {
            let p = self.game.lock();
            let f = |k: &str| int(&p.d["pilot"][k]);
            let map = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            (f("clanId"), f("factionId"), map)
        };
        if clan != 0 && clan == s.clan {
            return denied(self, "friendlyfire_disabled");
        }
        let ties = self.clan_ties(clan, s.clan);
        if ties.iter().any(|t| matches!(t, 1 | 2)) {
            return denied(self, "friendlyfire_disabled");
        }
        if self.in_team_match() && faction == aim.faction as i64 {
            return denied(self, "friendlyfire_disabled");
        }
        if faction != 0 && faction == aim.faction as i64 && !ties.contains(&3) {
            let links = &self.game.links;
            let name = links.name(map_id);
            let start = matches!(name.split('-').next_back(), Some("1" | "2"));
            if !self.game.settings.switch("company_pvp") {
                return denied(self, "friendlyfire_disabled");
            }
            if start && links.company(map_id) == Some(faction) {
                return denied(self, "no_attack_on_start_maps");
            }
            if !std::mem::replace(&mut self.friend_warned, true) {
                let _ = self.write(self.game.encode_msgs(vec![self.stm("friendlyfire")]));
            }
        }
        None
    }

    /// Neither side can use a portal of a war map for a while (`last_pvp`).
    pub(crate) fn pvp_shot(&mut self, target: i64, now: f64) {
        self.last_pvp = now;
        if let Some(link) = &self.map {
            let target = lo_core::EntityId(target.max(0) as u64);
            let _ = link.handle.try_send(lo_world::MapCmd::Pvp { target });
        }
    }

    /// `jump`: on a war map (4-X) no portal works during a fight, but 4-5's to the pirate maps.
    pub(crate) fn pvp_locks(&self, map_id: i64, to: i64, now: f64) -> bool {
        let links = &self.game.links;
        let pirate = links.name(map_id) == "4-5" && links.name(to).starts_with("5-");
        let sec = &self.game.items.e["combat_items"]["jump_cpu"]["combat_sec"];
        links.map_class(map_id).starts_with("4-")
            && !pirate
            && now - self.last_pvp < sec.as_f64().unwrap_or(0.0)
    }

    /// `items.reveal`: attacking ends the cloak CPU's cloaking.
    pub(crate) fn reveal(&mut self, now: f64) {
        self.ability_reveal(now);
        self.uncloak("lost_invisible_attack", now);
    }

    /// The cloak CPU's cloaking ends, with this text.
    pub(crate) fn uncloak(&mut self, key: &str, now: f64) {
        let game = self.game.clone();
        let msgs = {
            let mut p = game.lock();
            if !p.d.get("cpu_hidden").is_some_and(lo_core::settings::truthy) {
                return;
            }
            p.d["cpu_hidden"] = json!(false);
            p.mark_dirty();
            let uid = p.user_id().unwrap_or(0);
            let (n, m) = game.items.legacy(&format!("0|n|INV|{uid}|0"));
            let mut msgs = vec![(n.to_string(), m), self.stm(key)];
            let menu = &game.items.e["combat_items"]["cloak_cpu"]["menu"];
            msgs.extend(self.menu_items(&mut p, &[menu.as_str().unwrap_or("")], now));
            msgs
        };
        game.log("   cloak ended");
        let _ = self.write(game.encode_msgs(msgs));
    }

    /// `on_kill`: a penalty for one's own company, else a reward that shrinks with the same victim's daily count.
    pub(crate) async fn player_kill(&mut self, v: Victim) {
        let game = self.game.clone();
        let now = lo_core::pytime::now();
        let pos = self.map_pos().await;
        let cfg = &game.items.e["player_kill"];
        let mut events = Vec::new();
        let mut won = false;
        let msgs = {
            let mut p = game.lock();
            // a clan at war: no penalty for the own company
            let war = self
                .clan_ties(int(&p.d["pilot"]["clanId"]), v.clan)
                .contains(&3);
            let uid = p.user_id().unwrap_or(0);
            let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(1);
            let mut out = Vec::new();
            if int(&p.d["pilot"]["factionId"]) == v.faction && !war {
                let n = p.d.get("friendly_kills").map_or(0, int) + 1;
                p.d["friendly_kills"] = json!(n);
                let c = ranks::counters(&mut p);
                let f = c.get("friendly").map_or(0, int) + 1;
                c.insert("friendly".into(), json!(f));
                let o = kill::Amounts {
                    honor: int(&cfg["friend_honor"]).saturating_mul(1 << (n - 1).clamp(0, 40)),
                    credits: -(-int(&cfg["friend_credits"])).min(int(&p.d["pilot"]["credits"])),
                    ..Default::default()
                };
                let reason = Some("friendly_kill");
                let tot = game.kills.gain(&mut p, &game.bank, o, reason, "");
                ranks::note(&mut p, "history_friendly_kill", &v.name, 0, Some(now));
                out.extend(self.gain_msgs(&mut p, uid, &tot, &o, pos, now));
                out.push(self.stm("friendlyfire"));
            } else {
                let day = json!(ranks::today(now));
                if p.d.get("pvp_daily").and_then(|g| g.get("day")) != Some(&day) {
                    p.d["pvp_daily"] = json!({"day": day});
                }
                let g = &mut p.d["pvp_daily"];
                if !g["victim"].is_object() {
                    g["victim"] = json!({});
                }
                let key = v.uid.to_string();
                let count = g["victim"].get(&key).map_or(0, int) + 1;
                g["victim"][key] = json!(count);
                p.mark_dirty();
                let step = cfg["push_step"].as_f64().unwrap_or(0.0);
                let over = (count - int(&cfg["push_threshold"])).max(0);
                let f = (1.0 - step * over as f64).max(0.0);
                let name = [("%NAME%", v.name.clone())];
                if f <= 0.0 {
                    out.push(self.stm("msg_pusher_no_pushing"));
                    out.push(game.items.stm("pusher_info_no_reward", &name));
                } else {
                    won = true;
                    let k = f * game.spaceball.pvp_factor(map_id, &game.cal, now);
                    let (ep, honor) = pvp_destroy_reward(&game, &v.loot);
                    let o = kill::Amounts {
                        ep: (ep as f64 * k) as i64,
                        honor: (honor as f64 * k) as i64,
                        ..Default::default()
                    };
                    let reason = Some("bonus_abschussPlayer");
                    let tot = game.kills.gain(&mut p, &game.bank, o, reason, "");
                    out.extend(self.gain_msgs(&mut p, uid, &tot, &o, pos, now));
                    if f < 1.0 {
                        out.push(game.items.stm("pusher_info_less_reward", &name));
                    }
                    let mut kw = serde_json::Map::new();
                    kw.insert("ship".into(), json!(v.loot));
                    kw.insert("map".into(), json!(map_id));
                    let mut full = kw.clone();
                    full.insert("avatar".into(), json!("PLAYER"));
                    kw.insert("faction".into(), json!(v.faction));
                    events.push(("kill".to_string(), full));
                    events.push(("kill_player".to_string(), kw));
                    let pts = kill::pvp_drone_points(
                        &game.items,
                        &p,
                        &v.loot,
                        &game.settings,
                        &mut self.rng,
                    );
                    let up = kill::add_drone_points(&game.items, &mut p, pts);
                    out.extend(self.drones_up(&mut p, &up, now));
                }
            }
            if won {
                let ev = lo_core::GameEvent::Kill {
                    by: lo_core::PlayerId(uid.max(0) as u64),
                    victim: lo_core::VictimKind::Player(lo_core::PlayerId(v.uid)),
                    map: map_id as i32,
                };
                let mut bus = game.progressions.lock().unwrap_or_else(|e| e.into_inner());
                out.extend(bus.apply(&ev, &mut p, now, &|s| game.log(s)));
            }
            out
        };
        let _ = self.write(game.encode_msgs(msgs));
        let msgs = self.progress(events, now);
        self.send_progress(msgs);
    }
}
