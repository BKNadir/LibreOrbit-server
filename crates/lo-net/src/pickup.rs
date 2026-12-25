//! What a pilot or the P.E.T. picks up: cargo boxes, bonus boxes and ores, and what an alien leaves
//! (`world.take_box`, `harvest`, `npc_reward`'s `cargo_drop`).

use super::*;
use lo_game::cargo::{self, Ores};
use lo_game::loot;
use lo_world::{Found, MapCmd, Placed, Pos};

/// A clicked box is collected if the ship arrives within this many seconds (`COLLECT_WAIT_SEC`).
const WAIT_SEC: f64 = 8.0;

pub(crate) type Events = Vec<(String, serde_json::Map<String, Value>)>;

pub(crate) fn event(kind: &str, kw: Value) -> (String, serde_json::Map<String, Value>) {
    (
        kind.to_string(),
        kw.as_object().cloned().unwrap_or_default(),
    )
}

fn ore_list(p: &Profile) -> Ores {
    let rows = p.d["ores"].as_array().into_iter().flatten();
    rows.filter_map(|m| Some((m["oreType"]["typeValue"].as_i64()?, m["count"].as_i64()?)))
        .collect()
}

impl Session {
    fn free_hold(&self, p: &Profile) -> i64 {
        if self.game.settings.switch("infinite_cargo") {
            return 1_000_000;
        }
        let max = p.d["ship"]["cargoSpaceMax"].as_f64().unwrap_or(0.0) as i64;
        (max - p.cargo_used()).max(0)
    }

    pub(crate) fn ore_name(&self, t: i64) -> String {
        let kinds = &self.game.items.e["ores"]["kinds"];
        kinds[t.to_string()].as_str().unwrap_or("").to_string()
    }

    fn line(&self, text: &str) -> Msg {
        let (n, m) = self.game.items.legacy(text);
        (n.to_string(), m)
    }

    fn hint(&self, p: &mut Profile, kind: i64) -> Vec<Msg> {
        let game = &self.game;
        lo_game::tips::show(&game.settings, p, kind, &|s| game.log(s))
    }

    fn hold_full(&self, p: &mut Profile) -> Vec<Msg> {
        let mut msgs = vec![self.line("0|A|STM|loadfull")];
        msgs.extend(self.hint(p, lo_game::tips::FULL_CARGO));
        msgs
    }

    pub(crate) fn ore_pack(&mut self, p: &mut Profile, types: &[i64]) -> Msg {
        let game = self.game.clone();
        game.shop
            .ore_pack(&game.items, &game.ship_modules, p, &mut self.rng, types)
    }

    /// `auto_refine`: the raw ores of the hold are refined, if the setting is on.
    fn auto_refine(&mut self, p: &mut Profile, events: &mut Events) -> Vec<Msg> {
        if !p.gameplay("autoRefinement") {
            return Vec::new();
        }
        let game = self.game.clone();
        let start = ore_list(p);
        let (have, made) = cargo::refine_ores(&start, &cargo::recipes(&game.items.e));
        if made.is_empty() {
            return Vec::new();
        }
        let change: Vec<(i64, i64)> = have
            .iter()
            .map(|(t, n)| (*t, n - start.get(t).copied().unwrap_or(0)))
            .filter(|(_, n)| *n != 0)
            .collect();
        let totals = p.add_ores(&change, &game.settings);
        let names = |rows: &mut dyn Iterator<Item = (i64, i64)>| {
            rows.map(|(t, n)| format!("{} {n}", self.ore_name(t)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let out = names(&mut made.iter().copied());
        let used = names(&mut change.iter().filter(|(_, n)| *n < 0).map(|(t, n)| (*t, -n)));
        game.log(&format!(
            "   auto-refine: {out} ({used}); free in cargo {}",
            self.free_hold(p)
        ));
        let types: Vec<i64> = change.iter().map(|(t, _)| *t).collect();
        let msgs = vec![
            (
                "AttributeOreCountUpdateCommand".to_string(),
                json!({"oreCountList": totals}),
            ),
            game.items.stm("auto_ore_update", &[]),
            self.ore_pack(p, &types),
        ];
        for (t, n) in made {
            events.push(event(
                "loot",
                json!({"loot": self.ore_name(t), "amount": n}),
            ));
        }
        msgs
    }

    /// The shop's reward function (`self.grant`).
    pub(crate) fn grant(&mut self, p: &mut Profile, loot: &str, n: i64, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        game.shop
            .reward(
                &game.items,
                &game.ship_modules,
                &game.skill_tree,
                &game.settings,
                Some(&game.cal),
                p,
                &mut self.rng,
                &self.menu.status_cache,
                loot,
                n,
                1,
                now,
                &|s| game.log(s),
            )
            .unwrap_or_default()
    }

    /// `grant_loot`: a box's or a mode's reward, with the panel's multipliers (`source`: its sub-setting).
    pub(crate) fn grant_loot(
        &mut self,
        p: &mut Profile,
        loot: &str,
        n: i64,
        source: &str,
        now: f64,
    ) -> Vec<Msg> {
        let game = self.game.clone();
        if loot == lo_game::labyrinth::KEY {
            return lo_game::labyrinth::add_keys(p, n);
        }
        let none = kill::Amounts::default();
        let money = |n: i64| match loot {
            "currency_credits" => Some(("credits", kill::Amounts { credits: n, ..none })),
            "currency_uridium" => Some(("uridium", kill::Amounts { uridium: n, ..none })),
            "currency_experience" => Some(("ep", kill::Amounts { ep: n, ..none })),
            "currency_honour" => Some(("honor", kill::Amounts { honor: n, ..none })),
            _ => None,
        };
        let mut got = n;
        if !game.loot.unique(loot) {
            let kind = money(0).map_or("collecting", |m| m.0);
            got = game.settings.amount(kind, n, Some(source), &mut self.rng);
            // an opened box gives something unless the multiplier is 0
            if source == "box"
                && n > 0
                && kind == "collecting"
                && game.settings.multiplier(kind, Some(source)) > 0.0
            {
                got = got.max(1);
            }
        }
        match money(got) {
            Some((_, g)) => self.money(p, g, now),
            None if got <= 0 => Vec::new(),
            None => self.grant(p, loot, got, now),
        }
    }

    /// `collect_material`: into the resource storage.
    fn material(&mut self, p: &mut Profile, loot: &str, n: i64) -> Vec<Msg> {
        let game = self.game.clone();
        let total = ranks::add_resource(&game.items, p, loot, n);
        game.shop.resource_msgs(
            &game.items,
            &game.ship_modules,
            p,
            &mut self.rng,
            loot,
            total,
            n,
        )
    }

    /// Money of a box, with its log lines.
    fn money(&mut self, p: &mut Profile, g: kill::Amounts, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let tot = game
            .kills
            .gain(p, &game.bank, g, Some("collect_bonusbox"), "");
        let mut msgs = kill::reward_msgs(&game.items, p.user_id().unwrap_or(0), &tot, &g);
        let menu = &self.menu.status_cache;
        msgs.extend(
            game.shop
                .quick_buy_msgs(&game.items, &game.settings, p, menu, None, now),
        );
        msgs
    }

    /// `CollectBoxRequest` / the P.E.T.'s collector. `false`: no such box.
    pub(crate) async fn pickup(&mut self, hash: &str, by_pet: bool) -> bool {
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return false;
        };
        let Some(found) = self.find_item(player, hash).await else {
            return false;
        };
        if found.ore.is_some() {
            if by_pet {
                self.harvest_end(hash).await;
            }
            return by_pet;
        }
        // an event's box may look like a keyed or a cargo box
        let event = found.load["event"].is_object();
        let keyed = !event && self.game.loot.key(&found.tip).is_some();
        if by_pet && keyed {
            return true;
        }
        if by_pet && self.is_coin_box(hash) {
            return true;
        }
        let dead = self.game.lock().d["ship"]["hitPoints"]
            .as_f64()
            .unwrap_or(1.0)
            <= 0.0;
        if dead || self.jump.is_some() {
            return true;
        }
        let now = lo_core::pytime::now();
        if !by_pet && found.distance > self.game.combat.harvest_distance {
            // the ship is still on its way: taken on arrival
            let until = match &self.wish {
                Some((h, t)) if h == hash => *t,
                _ => now + WAIT_SEC,
            };
            self.wish = (now <= until).then(|| (hash.to_string(), until));
            return true;
        }
        if self.wish.as_ref().is_some_and(|(h, _)| h == hash) {
            self.wish = None;
        }
        if keyed {
            self.open_keyed(hash, &found.tip, now).await;
            return true;
        }
        if !event && cargo::is_cargo(&found.tip) {
            self.take_cargo(player, hash, found, by_pet, now).await;
        } else {
            self.take_other(player, hash, found, by_pet, now).await;
        }
        if !by_pet {
            // collecting a box ends the cloaking
            self.ability_reveal(now);
        }
        true
    }

    /// `open_booty`: with its key the box begins to open; without one it stays, and the client says why.
    async fn open_keyed(&mut self, hash: &str, kind: &str, now: f64) {
        let game = self.game.clone();
        let Some(key) = game.loot.key(kind) else {
            return;
        };
        if self.opening.is_some() {
            let busy = self.line("0|LM|ST|BAH");
            return self.reply(vec![busy]);
        }
        let mut msgs = Vec::new();
        let have = |s: &Session| s.game.lock().resource(&key) >= 1.0;
        if !have(self) && key == loot::GREEN_KEY {
            if !game.lock().gameplay("autoBuyGreenBootyKeys") {
                let off = self.line("0|A|STM|msg_booty-key-green_auto_buy_not_active");
                return self.reply(vec![off]);
            }
            let docked = self.docked();
            let bought = game.shop.buy(
                &game.items,
                &game.ship_modules,
                &game.skill_tree,
                &game.settings,
                Some(&game.cal),
                &mut game.lock(),
                &self.menu.status_cache,
                &mut self.rng,
                &json!({"lootId": key, "amount": 1}),
                true,
                docked,
                now,
                &|s: &str| game.log(s),
            );
            msgs.extend(bought.unwrap_or_default());
            if !have(self) {
                let poor = self.line("0|A|STM|msg_booty-key-green_no_uridium_for_auto_buy");
                return self.reply(vec![poor]);
            }
        }
        if !have(self) {
            let missing = game.loot.missing_message(kind).unwrap_or_default();
            let missing = self.line(&format!("0|A|STM|{missing}"));
            return self.reply(vec![missing]);
        }
        self.opening = Some((hash.to_string(), now + loot::OPEN_SEC as f64));
        let sec = loot::OPEN_SEC;
        msgs.push(self.line("0|LM|ST|SLA"));
        msgs.push(self.line(&format!("0|A|SLA|0|{}|{sec}", self.uid())));
        self.reply(msgs);
        let name = game.loot.name(kind);
        game.log(&format!("   {name} opening ({sec} s)"));
    }

    /// `booty_tick`: the box opens when the time is up, unless the ship leaves it.
    pub(crate) async fn opening_tick(&mut self, now: f64) {
        let Some((hash, until)) = self.opening.clone() else {
            return;
        };
        let game = self.game.clone();
        let found = match self.map.as_ref().map(|l| l.player) {
            Some(player) => self.find_item(player, &hash).await.map(|f| (player, f)),
            None => None,
        };
        let hull = game.lock().d["ship"]["hitPoints"].as_f64();
        let free = hull.unwrap_or(1.0) > 0.0 && self.jump.is_none();
        let reach = game.combat.harvest_distance;
        let beside = |f: &Found| f.distance <= reach && f.ahead <= reach;
        let Some((player, found)) = found.filter(|(_, f)| free && beside(f)) else {
            self.opening = None;
            let canceled = self.line("0|A|SLC");
            self.reply(vec![canceled]);
            game.log("   loot box opening canceled");
            return;
        };
        if now >= until {
            self.opening = None;
            self.open_done(player, &hash, found, now).await;
        }
    }

    /// `finish_booty`: the key is spent, the content is given.
    async fn open_done(&mut self, player: lo_core::PlayerId, hash: &str, found: Found, now: f64) {
        let game = self.game.clone();
        let kind = found.tip.as_str();
        let key = game.loot.key(kind).unwrap_or_default();
        if game.lock().resource(&key) < 1.0 {
            // sold or spent meanwhile
            let missing = game.loot.missing_message(kind).unwrap_or_default();
            let missing = self.line(&format!("0|A|STM|{missing}"));
            return self.reply(vec![missing]);
        }
        if !self.take_item(player, hash, found.load, None).await {
            return;
        }
        let mut msgs = vec![Self::removed(hash)];
        let got = {
            let mut p = game.lock();
            p.add_resource(&key, -1);
            if let Some(used) = game.loot.ledger(kind) {
                ranks::note(&mut p, used, "", 0, None);
            }
            let got = game.loot.pick_all(&p, kind, &game.cal, now, &mut self.rng);
            msgs.extend(game.loot.key_line(&p, kind).map(|l| self.line(&l)));
            for (loot, n) in &got {
                msgs.extend(self.grant_loot(&mut p, loot, *n, "box", now));
            }
            p.ach("box", json!({"tip": kind, "pet": false}));
            got
        };
        if game.loot.comes_back(kind) {
            let delay = game.loot.respawn_delay(kind, &mut self.rng)
                * game.settings.multiplier("box_respawn", None);
            let pos = self.free_spot(700.0);
            let tip = kind.to_string();
            let item = Placed::Box {
                tip,
                life: 0.0,
                load: Value::Null,
                tag: None,
                only: None,
            };
            self.place(delay, pos, item);
        }
        self.finish(msgs, Events::new(), now);
        self.ability_reveal(now);
        let list: Vec<String> = got.iter().map(|(l, n)| format!("{l} x{n}")).collect();
        let name = game.loot.name(kind);
        game.log(&format!("   {name} opened ({key}): {}", list.join(", ")));
    }

    /// `collect_tick`: the clicked box, once the ship arrives.
    pub(crate) async fn wish_tick(&mut self, now: f64) {
        if let Some((hash, until)) = self.wish.clone() {
            if now > until || !self.pickup(&hash, false).await {
                self.wish = None;
            }
        }
    }

    async fn find_item(&self, player: lo_core::PlayerId, hash: &str) -> Option<Found> {
        let hash = hash.to_string();
        self.map_ask(|reply| MapCmd::FindItem {
            player,
            hash,
            reply,
        })
        .await
        .flatten()
    }

    async fn take_item(
        &self,
        player: lo_core::PlayerId,
        hash: &str,
        seen: Value,
        left: Option<Value>,
    ) -> bool {
        let hash = hash.to_string();
        self.map_ask(|reply| MapCmd::TakeItem {
            player,
            hash,
            seen,
            left,
            reply,
        })
        .await
        .unwrap_or(false)
    }

    fn beam(&self, by_pet: bool) -> Msg {
        let uid = self.uid();
        if by_pet {
            let pet = lo_game::pet::uid(&self.game.lock());
            return self.line(&format!("0|A|SLA|1|{pet}"));
        }
        self.line(&format!("0|A|SLA|0|{uid}"))
    }

    fn removed(hash: &str) -> Msg {
        (
            "RemoveCollectableCommand".to_string(),
            json!({"collected": true, "hash": hash}),
        )
    }

    /// An alien's cargo: as much as fits; the rest stays in the box.
    async fn take_cargo(
        &mut self,
        player: lo_core::PlayerId,
        hash: &str,
        found: Found,
        by_pet: bool,
        now: f64,
    ) {
        let game = self.game.clone();
        let mut events = Events::new();
        let content = cargo::ores(&found.load["cargo"]);
        let foreign = found
            .tag
            .filter(|(p, _)| *p != player && game.settings.switch("cargo_ownership"));
        if by_pet && foreign.is_some() {
            return;
        }
        let stolen = found.load["stolen"].as_bool().unwrap_or(false);
        // auto-refining first: it makes room
        let (mut msgs, mult, want, plan) = {
            let mut p = game.lock();
            let pre = self.auto_refine(&mut p, &mut events);
            let mods = game.mods(&mut p, &mut self.rng, now);
            let mult = self.pet_boost(&mut p, by_pet)
                * (1.0 + mods.get("cargo_box").and_then(Value::as_f64).unwrap_or(0.0));
            let want: Ores = content
                .iter()
                .map(|(t, n)| (*t, (*n as f64 * mult) as i64))
                .collect();
            let recipes = if p.gameplay("autoRefinement") {
                cargo::recipes(&game.items.e)
            } else {
                Vec::new()
            };
            let room = p.cargo_used() + self.free_hold(&p);
            let plan = cargo::cargo_take(&ore_list(&p), &want, room, &recipes);
            (pre, mult, want, plan)
        };
        let space = |t: &i64| lo_save::CARGO_ORES.contains(t);
        if want.keys().any(space)
            && !want
                .keys()
                .any(|t| space(t) && plan.get(t).is_some_and(|n| *n > 0))
        {
            // the hold is full: the box stays in place
            msgs.extend(self.hold_full(&mut game.lock()));
            self.finish(msgs, events, now);
            return;
        }
        let mut left = serde_json::Map::new();
        for (t, n) in &content {
            let take = plan.get(t).copied().unwrap_or(0);
            let rest = n - (take as f64 / mult - 1e-9).ceil() as i64;
            if take < want[t] && rest > 0 {
                left.insert(t.to_string(), json!(rest));
            }
        }
        let partial = !left.is_empty();
        let rest = partial.then(|| json!({"cargo": left, "stolen": stolen || foreign.is_some()}));
        if !self.take_item(player, hash, found.load.clone(), rest).await {
            return;
        }
        msgs.push(self.beam(by_pet));
        if !partial {
            msgs.push(Self::removed(hash));
        }
        let got: Vec<(i64, i64)> = plan
            .into_iter()
            .filter(|(t, n)| *n > 0 && content.contains_key(t))
            .collect();
        {
            let mut p = game.lock();
            if let Some((_, faction)) = foreign.filter(|_| !stolen) {
                if p.d["pilot"]["factionId"].as_i64() == Some(faction) {
                    let day = lo_core::pytime::date_from_timestamp(now)
                        .map_or(String::new(), |d| d.to_string());
                    let g = cargo::theft(&mut p, &day);
                    game.log(&format!(
                        "   someone else's cargo box collected: {} honor",
                        g.honor
                    ));
                    let tot = game.kills.gain(&mut p, &game.bank, g, None, "");
                    let uid = p.user_id().unwrap_or(0);
                    msgs.extend(kill::reward_msgs(&game.items, uid, &tot, &g));
                }
                events.push(event("steal", json!({})));
            }
            let totals = p.add_ores(&got, &game.settings);
            if !got.is_empty() {
                let content: Vec<Value> = got
                    .iter()
                    .map(|(t, n)| json!({"_": "OreCountModule", "oreType": {"_": "OreTypeModule", "typeValue": t}, "count": n}))
                    .collect();
                msgs.push((
                    "LMCollectResourcesCommand".to_string(),
                    json!({"priorityMode": {"_": "LogMessengerPriorityModule", "priorityModeValue": 0}, "contentList": content}),
                ));
            }
            msgs.push((
                "AttributeOreCountUpdateCommand".to_string(),
                json!({"oreCountList": totals}),
            ));
            if !partial {
                events.push(event("cargo", json!({})));
            }
            for (t, n) in &got {
                let name = self.ore_name(*t);
                events.push(event(
                    "loot",
                    json!({"loot": name, "amount": n, "box": true}),
                ));
                ranks::note(&mut p, "received_item", &name, *n, None);
            }
            let extra = found.load["extra"].clone();
            msgs.extend(self.box_extra(&mut p, &extra, by_pet, &mut events, now));
            msgs.extend(self.auto_refine(&mut p, &mut events));
            if partial && self.free_hold(&p) < 1 {
                msgs.extend(self.hold_full(&mut p));
            }
            if !partial {
                p.ach("box", json!({"tip": found.tip, "pet": by_pet}));
            }
        }
        self.finish(msgs, events, now);
        game.log(&format!("   collected box {hash} ({})", found.tip));
    }

    /// `box_extra`: the alien's resources in the box.
    fn box_extra(
        &mut self,
        p: &mut Profile,
        extra: &Value,
        by_pet: bool,
        events: &mut Events,
        now: f64,
    ) -> Vec<Msg> {
        let boost = self.pet_boost(p, by_pet);
        let mut rows: Vec<(&String, &Value)> = extra.as_object().into_iter().flatten().collect();
        rows.sort_by_key(|(k, _)| k.as_str());
        let mut msgs = Vec::new();
        for (loot, n) in rows {
            let n = (n.as_f64().unwrap_or(0.0) * boost) as i64;
            msgs.extend(if loot == "resource_pet-fuel" {
                self.grant(p, loot, n, now)
            } else {
                self.material(p, loot, n)
            });
            events.push(event(
                "loot",
                json!({"loot": loot, "amount": n, "box": true}),
            ));
        }
        msgs
    }

    /// The P.E.T.'s rescue protocol: more in the boxes it collects.
    fn pet_boost(&self, p: &mut Profile, by_pet: bool) -> f64 {
        if by_pet {
            1.0 + lo_game::pet::proto(&self.game.items, p, "box")
        } else {
            1.0
        }
    }

    /// A bonus box, or an alien's resource box.
    async fn take_other(
        &mut self,
        player: lo_core::PlayerId,
        hash: &str,
        found: Found,
        by_pet: bool,
        now: f64,
    ) {
        if !self.take_item(player, hash, found.load.clone(), None).await {
            return;
        }
        let game = self.game.clone();
        let mut events = Events::new();
        let mut msgs = vec![self.beam(by_pet), Self::removed(hash)];
        let bonus = found.tip == "BONUS_BOX";
        msgs.extend(self.collect_coins(hash));
        if found.load["event"].is_object() {
            let more = if found.tip.starts_with("MIMESIS_AI_") {
                self.mimesis_chest(now).await
            } else {
                Vec::new()
            };
            let (got, seen) = self.open_event_box(&found.load["event"], &found.tip, now);
            msgs.extend(got);
            msgs.extend(more);
            events.extend(seen);
            let ach = json!({"tip": found.tip, "pet": by_pet});
            game.lock().ach("box", ach);
        } else {
            let mut p = game.lock();
            if bonus {
                msgs.extend(self.bonus(&mut p, by_pet, &mut events, now));
                events.push(event("bonus", json!({})));
            } else {
                let extra = found.load["extra"].clone();
                msgs.extend(self.box_extra(&mut p, &extra, by_pet, &mut events, now));
            }
            p.ach("box", json!({"tip": found.tip, "pet": by_pet}));
        }
        if bonus {
            // a new one elsewhere
            let delay =
                self.rng.uniform(30.0, 60.0) * game.settings.multiplier("box_respawn", None);
            let pos = self.free_spot(700.0);
            self.place(
                delay,
                pos,
                Placed::Box {
                    tip: found.tip.clone(),
                    life: 0.0,
                    load: Value::Null,
                    tag: None,
                    only: None,
                },
            );
        }
        self.finish(msgs, events, now);
        game.log(&format!("   collected box {hash} ({})", found.tip));
    }

    /// What a bonus box holds.
    fn bonus(&mut self, p: &mut Profile, by_pet: bool, events: &mut Events, now: f64) -> Vec<Msg> {
        let game = self.game.clone();
        let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
        let cfg = &game.world_data.cfg;
        let table = if game.links.name(map_id).starts_with("4-") {
            &cfg["bonus_box_4x"]
        } else {
            &cfg["bonus_boxes"]
        };
        let Some(rows) = table.as_array().filter(|a| !a.is_empty()) else {
            return Vec::new();
        };
        let row = self.rng.choice(rows).clone();
        let what = row[0].as_str().unwrap_or("").to_string();
        let mods = game.mods(p, &mut self.rng, now);
        let m = |k: &str| mods.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let x1 = cargo::x1_reward(&cfg["combat"], &game.links, map_id, &game.settings, p);
        let energy = what == "energy";
        let n = row[1].as_f64().unwrap_or(1.0)
            * self.pet_boost(p, by_pet)
            * (1.0 + m("bonus_box"))
            * if what == "uridium" { 1.0 + m("bonus_uridium") } else { 1.0 }
            * if energy { 1.0 } else { 1.0 + m("bonus_box_extra") }
            // a single unit of energy cannot decrease in steps
            * if energy { f64::from(u8::from(x1 > 0.0)) } else { x1 };
        let kind = match what.as_str() {
            "credits" => "credits",
            "uridium" => "uridium",
            "energy" => "gate_energy",
            _ => "collecting",
        };
        let n = game
            .settings
            .amount(kind, n as i64, Some("box"), &mut self.rng);
        if n <= 0 {
            return Vec::new();
        }
        let none = kill::Amounts::default();
        match what.as_str() {
            "credits" => self.money(p, kill::Amounts { credits: n, ..none }, now),
            "uridium" => self.money(p, kill::Amounts { uridium: n, ..none }, now),
            "energy" => {
                let have = p.d["gates"]["energy"].as_i64().unwrap_or(0);
                if p.d["gates"].is_object() {
                    p.d["gates"]["energy"] = json!(have + n);
                    p.mark_dirty();
                }
                ranks::note(p, "gg_extra_energy_got", "", n, None);
                let text = if n == 1 {
                    "0|A|STM|log_msg_gather_extra-energy_s_collected".to_string()
                } else {
                    format!("0|A|STM|log_msg_gather_extra-energy_p_collected|%COUNT%|{n}")
                };
                vec![self.line(&text)]
            }
            ammo if ammo.starts_with("ammunition_") => {
                ranks::note(p, "received_item", ammo, n, None);
                p.add_ammo(ammo, n as f64);
                let laser = ammo.starts_with("ammunition_laser_");
                let weapon = if laser { "LASER" } else { "ROCKET_LAUNCHER" };
                p.ach("box_ammo", json!({"weapon": weapon, "count": n}));
                vec![self.line(&format!("0|LM|ST|BAT|{ammo}|{n}"))]
            }
            other => {
                ranks::note(p, "received_item", other, n, None);
                if other.starts_with("resource_collectable_") {
                    events.push(event("loot", json!({"loot": other, "amount": n})));
                }
                self.grant(p, other, n, now)
            }
        }
    }

    /// The messages of a pickup, then what it moves forward (quests, passes).
    fn finish(&mut self, msgs: Vec<Msg>, events: Events, now: f64) {
        let _ = self.write(self.game.encode_msgs(msgs));
        let msgs = self.progress(events, now);
        self.send_progress(msgs);
        self.drain_events();
    }

    fn place(&self, delay: f64, pos: Pos, item: Placed) {
        if let Some(link) = &self.map {
            let _ = link.handle.try_send(MapCmd::Place { delay, pos, item });
        }
    }

    /// `random_spot`: away from the protected zones and the walls.
    pub(crate) fn free_spot(&mut self, margin: f64) -> Pos {
        let game = self.game.clone();
        let map_id = game.lock().d["position"]["mapId"].as_i64().unwrap_or(0);
        let (w, h) = (self.map_size.0 as f64, self.map_size.1 as f64);
        for _ in 0..50 {
            let x = self.rng.uniform(600.0, w - 600.0).trunc();
            let y = self.rng.uniform(600.0, h - 600.0).trunc();
            if !self.in_zone(x, y, margin) && !game.links.layout.blocked(map_id, x, y, 300.0) {
                return Pos::new(x, y);
            }
        }
        Pos::new((w / 2.0).trunc(), (h / 2.0).trunc())
    }

    /// `HarvestRequest`: the beam, then the ore half a second later.
    pub(crate) async fn harvest(&mut self, hash: &str) {
        let game = self.game.clone();
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return;
        };
        let Some(found) = self.find_item(player, hash).await else {
            return;
        };
        let Some(ore) = found.ore else {
            return;
        };
        let cfg = &game.items.e["ores"];
        let dead = game.lock().d["ship"]["hitPoints"].as_f64().unwrap_or(1.0) <= 0.0;
        if dead || self.jump.is_some() || self.fire.harvesting(hash) {
            return;
        }
        if found.distance > cfg["harvest_distance"].as_f64().unwrap_or(300.0) {
            game.log(&format!("   ore far away: {} units", found.distance as i64));
            return;
        }
        let now = lo_core::pytime::now();
        let Some(mut msgs) = self.room_for(ore, hash, now) else {
            game.log("   cargo full");
            return;
        };
        msgs.push(self.beam(false));
        let _ = self.write(game.encode_msgs(msgs));
        let end = now + cfg["harvest_sec"].as_f64().unwrap_or(0.5);
        self.fire
            .later
            .push((end, fire::Later::Harvest(hash.to_string())));
    }

    /// Refines, then checks that one more ore fits; `None`: full, and the client was told.
    fn room_for(&mut self, ore: i64, hash: &str, now: f64) -> Option<Vec<Msg>> {
        let game = self.game.clone();
        let mut events = Events::new();
        let (mut msgs, full) = {
            let mut p = game.lock();
            let mut msgs = self.auto_refine(&mut p, &mut events);
            let full = self.free_hold(&p) < 1;
            if full {
                msgs.push((
                    "MapEventOreCommand".to_string(),
                    json!({"eventType": 2, "oreType": {"_": "OreTypeModule", "typeValue": ore}, "hash": hash}),
                ));
                msgs.extend(self.hold_full(&mut p));
            }
            (msgs, full)
        };
        if full {
            self.finish(std::mem::take(&mut msgs), events, now);
            return None;
        }
        if !events.is_empty() {
            self.finish(std::mem::take(&mut msgs), events, now);
        }
        Some(msgs)
    }

    /// `finish_harvest`.
    pub(crate) async fn harvest_end(&mut self, hash: &str) {
        let game = self.game.clone();
        let now = lo_core::pytime::now();
        let Some(player) = self.map.as_ref().map(|l| l.player) else {
            return;
        };
        let Some(found) = self.find_item(player, hash).await else {
            return;
        };
        let Some(ore) = found.ore else {
            return;
        };
        let Some(mut msgs) = self.room_for(ore, hash, now) else {
            return;
        };
        if !self.take_item(player, hash, Value::Null, None).await {
            return;
        }
        let name = self.ore_name(ore);
        let mut events = Events::new();
        {
            let mut p = game.lock();
            let n = game
                .settings
                .amount("collecting", 1, Some("ore"), &mut self.rng);
            let n = n.min(self.free_hold(&p)).max(1);
            let totals = p.add_ores(&[(ore, n)], &game.settings);
            msgs.push(self.ore_pack(&mut p, &[ore]));
            msgs.push((
                "MapEventOreCommand".to_string(),
                json!({"eventType": 1, "oreType": {"_": "OreTypeModule", "typeValue": ore}, "hash": ""}),
            ));
            msgs.push((
                "AttributeOreCountUpdateCommand".to_string(),
                json!({"oreCountList": totals}),
            ));
            msgs.push(Self::removed(hash));
            events.push(event("loot", json!({"loot": name, "amount": n})));
            msgs.extend(self.auto_refine(&mut p, &mut events));
            msgs.extend(self.hint(&mut p, lo_game::tips::SELL_RESOURCE));
        }
        self.finish(msgs, events, now);
        // a new one in the same cluster
        let cfg = &game.items.e["ores"];
        let r = |i: usize, d: f64| cfg["respawn_sec"][i].as_f64().unwrap_or(d);
        let delay = self.rng.uniform(r(0, 15.0), r(1, 30.0))
            * game.settings.multiplier("ore_respawn", None);
        let pos = self.ore_spot(found.home);
        let loot = name;
        self.place(
            delay,
            pos,
            Placed::Ore {
                type_id: ore,
                loot,
                home: found.home,
            },
        );
        game.log(&format!("   mined ore {hash}"));
    }

    /// `ore_spot`: in the Palladium fog, else around the cluster.
    fn ore_spot(&mut self, home: Pos) -> Pos {
        let game = self.game.clone();
        let map_id = game.lock().d["position"]["mapId"].as_i64().unwrap_or(0);
        let layout = &game.links.layout;
        if let Some(a) = layout.of(map_id).get("palladium").map(|f| &f["area"]) {
            let v = |i: usize| a[i].as_f64().unwrap_or(0.0);
            let area = (v(0), v(1), v(2), v(3));
            let pad = lo_game::map_layout::SHIP_PAD;
            return match layout.free_spot(map_id, area, pad, 40, &mut self.rng) {
                Some((x, y)) => Pos::new(x as f64, y as f64),
                None => self.free_spot(700.0),
            };
        }
        let radius = game.items.e["ores"]["cluster_radius"].as_f64();
        let (w, h) = (self.map_size.0 as f64, self.map_size.1 as f64);
        for _ in 0..30 {
            let a = self.rng.uniform(0.0, std::f64::consts::TAU);
            let r = self.rng.uniform(0.0, radius.unwrap_or(700.0));
            let (x, y) = (home.x + a.cos() * r, home.y + a.sin() * r);
            if 300.0 < x
                && x < w - 300.0
                && 300.0 < y
                && y < h - 300.0
                && !self.in_zone(x, y, 200.0)
            {
                return Pos::new(x.trunc(), y.trunc());
            }
        }
        self.free_spot(700.0)
    }

    /// `extra_loot` for an event's drops: everything goes to the storage at once.
    pub(crate) fn extra_drops(
        &mut self,
        p: &mut Profile,
        drops: &Value,
        boosts: &[(String, f64)],
        events: &mut Events,
        now: f64,
    ) -> Vec<Msg> {
        let game = self.game.clone();
        let special = &game.items.e["boosters"]["special_chance_sources"];
        let data = json!({"extra_reward": drops});
        let extra = cargo::extra_loot(&data, boosts, special, &game.settings, &mut self.rng);
        let mut msgs = Vec::new();
        for (loot, n) in &extra.now {
            msgs.extend(self.grant(p, loot, *n, now));
        }
        for (loot, n) in &extra.boxed {
            msgs.extend(self.material(p, loot, *n));
            events.push(event("loot", json!({"loot": loot, "amount": n})));
        }
        msgs
    }

    /// `extra_loot` and `cargo_of`: what the destroyed alien gives besides its reward -> the messages; its boxes come a moment later.
    pub(crate) fn alien_drops(
        &mut self,
        p: &mut Profile,
        data: &Value,
        (at, part): (Pos, lo_world::Part),
        boosts: &[(String, f64)],
        events: &mut Events,
        now: f64,
    ) -> Vec<Msg> {
        let game = self.game.clone();
        // a shared kill drops a box for each: only they see theirs
        let me = self.map.as_ref().map(|l| l.player);
        let only = me.filter(|_| !part.whole());
        let map_id = p.d["position"]["mapId"].as_i64().unwrap_or(0);
        let special = &game.items.e["boosters"]["special_chance_sources"];
        let extra = cargo::extra_loot(data, boosts, special, &game.settings, &mut self.rng);
        let mut msgs = Vec::new();
        for (loot, n) in &extra.now {
            msgs.extend(self.grant(p, loot, *n, now));
        }
        let palladium = extra.palladium.min(self.free_hold(p));
        if palladium > 0 {
            let totals = p.add_ores(&[(8, palladium)], &game.settings);
            msgs.push((
                "AttributeOreCountUpdateCommand".to_string(),
                json!({"oreCountList": totals}),
            ));
            msgs.push(self.ore_pack(p, &[8]));
            msgs.push(self.line(&format!("0|LM|ST|LOT|resource_ore_palladium|{palladium}")));
            events.push(event(
                "loot",
                json!({"loot": "resource_ore_palladium", "amount": palladium}),
            ));
        }
        let cfg = &game.world_data.cfg["combat"];
        let mods = game.mods(p, &mut self.rng, now);
        let bonus = mods.get("cargo").and_then(Value::as_f64).unwrap_or(0.0);
        let (links, settings) = (&game.links, &game.settings);
        let mut ores = cargo::cargo_of(data, bonus, cfg, links, map_id, settings, p, &mut self.rng);
        let tip = lo_world::events::base(data["tip"].as_str().unwrap_or(""));
        if !part.cargo || lo_game::event_maps::no_cargo(&game.cal, tip) {
            ores.clear();
        }
        let sec = |k: &str, d: f64| cfg[k].as_f64().unwrap_or(d);
        let (delay, life) = (sec("box_delay_sec", 1.2), sec("box_life_sec", 120.0));
        // a resource box of its own next to the cargo
        let mut rest = serde_json::Map::new();
        for (loot, n) in extra.boxed {
            let own = cargo::RESOURCE_BOXES.iter().find(|(l, _)| *l == loot);
            let Some((_, tip)) = own else {
                rest.insert(loot, json!(n));
                continue;
            };
            let a = self.rng.uniform(0.0, std::f64::consts::TAU);
            let pos = Pos::new(
                (at.x + a.cos() * 60.0).trunc(),
                (at.y + a.sin() * 60.0).trunc(),
            );
            let tip = tip.to_string();
            let load = json!({"extra": {loot: n}});
            self.place(
                delay,
                pos,
                Placed::Box {
                    tip,
                    life,
                    load,
                    tag: None,
                    only,
                },
            );
        }
        if !ores.is_empty() || !rest.is_empty() {
            let content: serde_json::Map<String, Value> = ores
                .into_iter()
                .map(|(t, n)| (t.to_string(), json!(n)))
                .collect();
            let candy = game.cal.has_type("CandyCargo", now);
            let look = if candy { "CANDY_CARGO" } else { "FROM_SHIP" };
            let look = self.cargo_look().unwrap_or_else(|| look.to_string());
            self.place(
                delay,
                Pos::new(at.x.trunc(), at.y.trunc()),
                Placed::Box {
                    tip: look,
                    life,
                    load: json!({"cargo": content, "extra": rest}),
                    tag: me.filter(|_| game.settings.switch("cargo_ownership")),
                    only,
                },
            );
        }
        msgs
    }
}
