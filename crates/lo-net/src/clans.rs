//! The clans between the sessions: who is on the server, what a clan change means for each of them, the chat rooms (`clan.py`, `social.py`).

use crate::multiplayer::Hub;
use crate::player::{Kind, Player};
use crate::{FromMap, Session};
use lo_game::bundles::Msg;
use lo_game::cbs::Yard;
use lo_game::clan::{self, Book, Cx, Notice, People};
use lo_game::mail::{Addressee, Letter};
use lo_game::ranks;
use lo_save::Profile;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, MutexGuard};

type Room = (String, String, String);

impl crate::Game {
    /// The clans' main records. A save may be locked before them, never after.
    pub(crate) fn clans(&self) -> MutexGuard<'_, Book> {
        self.kills.clans.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `clans.json`, when something changed.
    pub(crate) fn save_clans(&self) {
        let Some((path, text)) = self.clans().take_unsaved() else {
            return;
        };
        let tmp = path.with_extension("json.tmp");
        if let Err(e) = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &path)) {
            self.log(&format!("clans.json could not be written: {e}"));
            self.clans().retry();
        }
    }

    /// The clan's tax on a quest's credits, taken before the reward is added.
    pub(crate) fn quest_tax(&self, p: &mut Profile, loot: &str, n: i64) {
        if matches!(loot, "currency_credits" | "credits") {
            self.tax(p, n, "quest_won");
        }
    }

    /// Takes the clan's tax out of credits about to be added.
    pub(crate) fn tax(&self, p: &mut Profile, credits: i64, reason: &str) {
        let tax = self.clans().tax(p, credits, reason);
        if tax > 0 {
            let have = lo_save::hangar::num(&p.d["pilot"]["credits"]).unwrap_or(0.0) as i64;
            p.d["pilot"]["credits"] = json!(have - tax);
        }
    }
}

impl Player {
    /// The save and the clans' records together, with everything a clan request reads.
    pub(crate) fn with_clans<R>(
        &self,
        people: People,
        f: impl FnOnce(&mut Book, &Cx, &mut Profile) -> R,
    ) -> R {
        let mut p = self.lock();
        let settings = p.path.parent().map(|d| d.join("web_settings.json"));
        let lang = settings
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|d| Some(d["lang"].as_str()?.split('_').next()?.to_lowercase()))
            .unwrap_or_default();
        self.with_book(people, &lang, |book, cx| f(book, cx, &mut p))
    }

    /// The clans' records, for a request without a player's save.
    pub(crate) fn with_book<R>(
        &self,
        people: People,
        lang: &str,
        f: impl FnOnce(&mut Book, &Cx) -> R,
    ) -> R {
        let built = self.stations_by_clan();
        self.book_with(people, lang, built, f)
    }

    /// The same, with the shared asteroids if there are any.
    pub(crate) fn with_yard<R>(
        &self,
        people: People,
        f: impl FnOnce(&mut Book, &Cx, Option<Yard>) -> R,
    ) -> R {
        let built = self.stations_by_clan();
        let mut shared = self.shared_stations();
        let yard = shared.as_mut().map(|shared| Yard {
            cbs: &self.cbs,
            bank: &self.bank,
            shared,
        });
        self.book_with(people, "en", built, |book, cx| f(book, cx, yard))
    }

    fn book_with<R>(
        &self,
        people: People,
        lang: &str,
        built: HashMap<i64, Vec<String>>,
        f: impl FnOnce(&mut Book, &Cx) -> R,
    ) -> R {
        let log = |s: &str| self.log(s);
        let cx = Cx {
            shop: &self.shop,
            items: &self.items,
            links: &self.links,
            settings: &self.settings,
            cbs: &self.cbs_assets,
            lang,
            multiplayer: self.cfg.multiplayer,
            built,
            people,
            now: lo_core::pytime::now(),
            log: &log,
        };
        f(&mut self.clans(), &cx)
    }

    /// The clan rooms of the chat (`Clan.rooms`).
    pub(crate) fn clan_rooms(p: &Profile) -> Vec<Room> {
        let id = p.d.get("clan").and_then(|c| c.get("id"));
        id.map(|id| ("clan".into(), "clan".into(), id.to_string()))
            .into_iter()
            .collect()
    }
}

/// Whether the save in this profile's folder is in admin mode.
fn admin_save(profile: &std::path::Path) -> bool {
    let own = lo_core::settings::read(&profile.with_file_name("settings.json"));
    own.values
        .get("admin_mode")
        .is_some_and(lo_core::settings::truthy)
}

impl Player {
    /// `admin_mode.is_open(profile)`: by the player's own save; never a guest.
    fn is_admin(&self) -> bool {
        match self.kind {
            Kind::Main => lo_game::admin_mode::is_open(&self.settings),
            Kind::Guest(_) => false,
            Kind::Local(_) => admin_save(&self.lock().path),
        }
    }
}

impl Hub {
    /// Everyone on the server (`community.all_`).
    pub(crate) fn everyone(&self) -> Vec<Arc<Player>> {
        let mut all = self.players();
        all.insert(0, self.main.clone());
        all
    }

    pub(crate) fn people(&self) -> People {
        let all = self.everyone();
        let bots = self.bot_people.lock().unwrap_or_else(|e| e.into_inner());
        People {
            bots: bots.clone(),
            players: all.iter().map(|x| clan::person(&x.lock())).collect(),
        }
    }

    /// The player with this pilot name (`community.find`).
    pub(crate) fn find_name(&self, name: &str) -> Option<Arc<Player>> {
        let key = name.trim().to_lowercase();
        let mut all = self.everyone().into_iter();
        all.find(|x| !key.is_empty() && clan::pilot_key(&x.lock()) == key)
    }

    /// The clan changes reach the others: through their session, or straight into the save of someone without one.
    pub(crate) fn tell_clans(&self, notices: Vec<(String, Notice)>) {
        for (who, n) in notices {
            let Some(x) = self.find_name(&who) else {
                let bots = self.bot_people.lock();
                let bots = bots.unwrap_or_else(|e| e.into_inner()).clone();
                if bots.iter().any(|b| b.key == who) && !matches!(n, Notice::Copy { .. }) {
                    let mut all = self.bot_clans.lock().unwrap_or_else(|e| e.into_inner());
                    all.push((who, n));
                }
                continue;
            };
            if let Err(n) = x.tell(FromMap::Clan(n))
                && let FromMap::Clan(n) = *n
            {
                x.with_clans(self.people(), |book, cx, p| book.notice(cx, p, &n));
            }
        }
    }

    /// The pilots a mail names, apart from its sender.
    pub(crate) fn addressees(&self, f: &Value, sender: &Player) -> Vec<Addressee> {
        let (own, uid) = (sender.name(), sender.uid());
        let clan = f["recipientType"] == "clan";
        let mut names: Vec<String> = f["recipients"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| Some(n.as_str()?.trim().to_string()))
            .collect();
        if clan {
            let id = sender.lock().d["pilot"]["clanId"].as_i64().unwrap_or(0);
            let book = sender.clans();
            let members = book.get(id).and_then(|k| k["members"].as_object());
            names = members
                .into_iter()
                .flatten()
                .map(|(a, _)| a.clone())
                .collect();
        }
        names.retain(|n| n.to_lowercase() != own.to_lowercase());
        let bots = self.bot_people.lock().unwrap_or_else(|e| e.into_inner());
        let bots = bots.clone();
        let bot = |n: &str| {
            let b = bots.iter().find(|b| {
                b.live["name"]
                    .as_str()
                    .is_some_and(|x| x.to_lowercase() == n)
            })?;
            Some(Addressee {
                name: b.live["name"].as_str().unwrap_or_default().to_string(),
                uid: b.live["uid"].as_i64().unwrap_or(0),
                blacklisted: false,
                blocked: false,
            })
        };
        let found = names.iter().filter_map(|n| match self.find_name(n) {
            Some(x) => Some(Addressee::new(&x.lock(), &own, uid)),
            None => bot(&n.to_lowercase()),
        });
        found.collect()
    }

    /// Something happened on a map that the bots there may talk about.
    pub(crate) fn see(&self, map: i64, at: lo_world::Pos, what: Value) {
        if self
            .bots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
        {
            let mut all = self.sights.lock().unwrap_or_else(|e| e.into_inner());
            all.push((map, at, what));
        }
    }

    /// A mail reaches the other pilots.
    pub(crate) fn deliver(&self, letter: Letter) {
        for to in letter.to.clone() {
            let Some(x) = self.find_name(&to) else {
                continue;
            };
            if x.tell(FromMap::Mail(letter.clone())).is_err() {
                letter.put(&mut x.lock(), lo_core::pytime::now());
            }
        }
        if !self
            .bot_people
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
        {
            let mut mail = self.bot_mail.lock().unwrap_or_else(|e| e.into_inner());
            mail.push(letter);
        }
    }
}

impl Session {
    /// At login the save's copy of the clan meets the main record.
    pub(crate) fn clan_login(&mut self) {
        self.game.with_clans(People::default(), |book, cx, p| {
            book.bind(p, cx.now, cx.log);
        });
        self.clan_rooms = Player::clan_rooms(&self.game.lock());
    }

    /// `ChangeClanFirmaRequest` and the clan window's requests.
    pub(crate) async fn clan_request(&mut self, name: &str, f: &Value) -> std::io::Result<()> {
        match name {
            "ClanBattleStationInfoRequest" => {
                let info = self.stations_and_clan(|c| vec![c.clan_info()]);
                return self.send_bundle(info, &format!("sosyal: {name}")).await;
            }
            "BattleStationHistoryListRequest" => {
                let start = f["startIndex"].as_i64().unwrap_or(0);
                let page = self.stations_and_clan(|c| vec![c.history(start)]);
                return self.send_bundle(page, &format!("sosyal: {name}")).await;
            }
            _ => {}
        }
        // the stations of a clan that ends go with it, a leaving member's modules go back to them
        let who = self.leaving(name, f);
        let mut more = Vec::new();
        if let Some((clan, None)) = &who {
            more = self.stations_and_clan(|c| c.clan_disbanded(*clan));
        }
        let people = self.hub.people();
        let out = self
            .game
            .with_clans(people, |book, cx, p| book.handle(cx, p, name, f));
        let Some(mut out) = out else { return Ok(()) };
        if let Some((clan, Some(member))) = &who
            && !self.game.clans().has_member(*clan, member)
        {
            self.stations_and_clan(|c| {
                c.member_left(*clan, member);
                Vec::new()
            });
        }
        out.msgs.extend(more);
        self.hub.tell_clans(out.notices);
        if out.moved {
            self.clan_moved().await;
        }
        if !out.msgs.is_empty() {
            self.send_bundle(out.msgs, &format!("sosyal: {name}"))
                .await?;
        }
        if let Some(home) = out.home {
            let now = lo_core::pytime::now();
            let (x, y) = self.home_station(home);
            self.change_map(home, x, y, false, now).await;
        }
        Ok(())
    }

    /// What this request would end: the clan (`None`) or a pilot's membership in it.
    fn leaving(&self, name: &str, f: &Value) -> Option<(i64, Option<String>)> {
        let p = self.game.lock();
        let book = self.game.clans();
        let me = lo_game::clan::pilot_key(&p);
        let k = book.of(&p)?;
        let id = k["id"].as_i64()?;
        match name {
            "DeleteClanRequest" | "DelClanRequest" if k["leader"] == me.as_str() => {
                Some((id, None))
            }
            "LeaveClanRequest" => Some((id, Some(me))),
            "DeleteClanMemberRequest" => {
                let uid = f["removeUserID"].as_i64()?;
                Some((id, Some(book.member_by_id(id, uid)?)))
            }
            _ => None,
        }
    }

    /// Another pilot's request changed this one's clan.
    pub(crate) async fn clan_notice(&mut self, n: Notice) {
        let people = self.hub.people();
        let (msgs, moved) = self
            .game
            .with_clans(people, |book, cx, p| book.notice(cx, p, &n));
        if !msgs.is_empty() {
            let _ = self.send_bundle(msgs, "clan").await;
        }
        if moved {
            self.clan_moved().await;
        }
    }

    /// The clan or its tag changed: the tag in the chat, the old clan's room left and the new one joined (`Social.clan_changed`).
    async fn clan_moved(&mut self) {
        let (uid, tag, rooms) = {
            let p = self.game.lock();
            let tag = p.d["pilot"]["clanTag"].as_str().unwrap_or("").to_string();
            let uid = p.user_id().unwrap_or(0).to_string();
            (uid, tag, Player::clan_rooms(&p))
        };
        let old = std::mem::replace(&mut self.clan_rooms, rooms.clone());
        let chat = self
            .game
            .chat
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(chat) = chat else { return };
        chat.update_user(Some(&uid), None, Some(&tag)).await;
        for (_, class, name) in old.iter().filter(|r| !rooms.contains(r)) {
            chat.room_drop(&uid, class, name).await;
        }
        chat.update_rooms(&rooms, &uid).await;
    }

    /// A pilot's new name in the clans (`name_changed`).
    pub(crate) fn clan_renamed(&mut self, old: &str, name: &str) {
        let out = self
            .game
            .with_clans(People::default(), |book, _, p| book.renamed(old, name, p));
        self.hub.tell_clans(out.notices);
    }

    /// A mail from another pilot arrived.
    pub(crate) async fn mail_arrived(&mut self, m: Letter) {
        let msg = m.put(&mut self.game.lock(), lo_core::pytime::now());
        let note = format!("mail: {}", m.sender);
        let _ = self.send_bundle(vec![msg], &note).await;
    }

    /// The pilot card's clan: name, place in the ranking, members.
    pub(crate) fn clan_card(&self) -> (String, usize, usize) {
        let people = self.hub.people();
        let p = self.game.lock();
        let book = self.game.clans();
        let Some(k) = book.of(&p) else {
            return Default::default();
        };
        let order = book.ranking(&people);
        let place = order.iter().position(|(id, _)| k["id"] == *id);
        let members = k["members"].as_object().map_or(0, serde_json::Map::len);
        let name = k["name"].as_str().unwrap_or("").to_string();
        (name, place.map_or(0, |i| i + 1), members)
    }

    /// One of the pilots' lists of the Hall of Fame: everyone on the server and the saves nobody plays, without the admins.
    pub(crate) fn hall_of_fame(
        &self,
        page: i64,
        list: impl Fn(&ranks::Ranks, &mut Profile) -> Option<Msg>,
    ) -> Option<Msg> {
        let ranks = &self.game.ranks;
        if self.game.is_admin() {
            return ranks::hof_shared(vec![list(ranks, &mut self.game.lock())?], 0, page);
        }
        let (mut all, mut mine) = (Vec::new(), 0);
        for x in self.hub.everyone().iter().filter(|x| !x.is_admin()) {
            if x.uid() == self.game.uid() {
                mine = all.len();
            }
            all.extend(list(ranks, &mut x.lock()));
        }
        let mut saves = self.hub.offline_saves();
        for (_, p) in saves.values_mut().filter(|(_, p)| !admin_save(&p.path)) {
            all.extend(list(ranks, p));
        }
        ranks::hof_shared(all, mine, page)
    }

    /// The pilot card's rank among them (`hof_sira`).
    pub(crate) fn hall_place(&self) -> i64 {
        let (f, now) = (json!({"type": 18}), lo_core::pytime::now());
        let msg = self.hall_of_fame(0, |r, p| ranks::hof_top(r, p, &f, now));
        msg.and_then(|m| m.1["myRankList"][0]["rank"].as_i64())
            .unwrap_or(1)
    }

    /// The Hall of Fame's clan pages: over the last week for 14 (weekly) and 15 (climbers).
    pub(crate) fn hall_of_clans(&self, kind: i64) -> Msg {
        let now = lo_core::pytime::now();
        let game = &self.game;
        let week = matches!(kind, 14 | 15).then(|| -> HashMap<String, i64> {
            let all = self.hub.everyone();
            let points = |p: &mut Profile| ranks::user_score_since(&game.ranks, p, 7, now);
            all.iter()
                .map(|x| {
                    let mut p = x.lock();
                    (clan::pilot_key(&p), points(&mut p))
                })
                .collect()
        });
        let people = self.hub.people();
        let p = game.lock();
        let book = game.clans();
        let order = match &week {
            Some(w) => book.ranking_by(w),
            None => book.ranking(&people),
        };
        let own = book.of(&p).map(|k| &k["id"]);
        let row = |(i, (id, points)): (usize, &(i64, i64))| {
            let k = book.get(*id).unwrap_or(&Value::Null);
            let text = |f: &str| k[f].as_str().unwrap_or("").to_string();
            json!({"_": "HallOfFameDataCommand", "userId": id, "rank": i + 1, "time": "", "points": 0, "value": points,
                   "userName": format!("[{}] {}", text("tag"), text("name"))})
        };
        let rows: Vec<Value> = order.iter().enumerate().map(row).collect();
        let mine: Vec<&Value> = rows.iter().filter(|r| Some(&r["userId"]) == own).collect();
        let shown = &rows[..rows.len().min(50)];
        (
            "HallOfFameTopDataListCommand".into(),
            json!({"myRankingPoints": ranks::zero_points(), "type": kind, "allRankList": shown, "pages": [], "myRankList": mine}),
        )
    }

    /// Clan relations between this pilot and a clan, both ways: a war, or a treaty that forbids the attack.
    pub(crate) fn clan_ties(&self, own: i64, other: i64) -> [i64; 2] {
        let now = lo_core::pytime::now();
        let book = self.game.clans();
        [
            book.relation(own, other, now),
            book.relation(other, own, now),
        ]
    }
}
