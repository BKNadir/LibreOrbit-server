//! The groups between the sessions (`group.py`): who is on the server and what they do, the messages to each member, the group's chat
//! room, and the shared kills.

use crate::multiplayer::Hub;
use crate::player::Player;
use crate::{FromMap, Session};
use lo_bots::society::{Ask, News};
use lo_game::bundles::Msg;
use lo_game::group::{self, Cx, Doing, Groups, Mate, Out, Wingman, is_bot};
use lo_world::{Around, MapCmd};
use serde_json::{Value, json};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Mutex, MutexGuard};

/// What the session that plays knows of the fight.
#[derive(Clone, Default)]
pub(crate) struct Fight {
    pub target: Arc<Mutex<Option<i64>>>,
    pub last: Arc<Mutex<f64>>,
}

/// What a group member's ability repairs.
#[derive(Clone, Copy)]
pub(crate) enum Heal {
    Hull(f64),
    Shield(f64),
    /// A share of the ship's own maximum HP.
    Share(f64),
}

/// The group's chat room.
fn room(id: i64) -> (String, String, String) {
    let group = || "group".to_string();
    (group(), group(), format!("group_{id}"))
}

impl Player {
    /// The group's room in the chat.
    pub(crate) fn group_room(&self) -> Option<(String, String, String)> {
        Some(self.group.load(SeqCst)).filter(|g| *g != 0).map(room)
    }

    async fn mate(&self, everyone: &[(i64, String, i64, Value)]) -> Mate {
        let now = lo_core::pytime::now();
        let fight = self.fight.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let link = self.map.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let online = self
            .inbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        let aim = *fight.target.lock().unwrap_or_else(|e| e.into_inner());
        let last = *fight.last.lock().unwrap_or_else(|e| e.into_inner());
        let mut at = None;
        let mut target = group::no_target();
        if let Some(link) = link.as_ref().filter(|_| online) {
            let (reply, rx) = tokio::sync::oneshot::channel();
            let player = link.player;
            if link
                .handle
                .send(lo_world::MapCmd::PositionOf { player, reply })
                .await
            {
                at = rx.await.ok().flatten();
            }
            if let Some(id) = aim {
                let (reply, rx) = tokio::sync::oneshot::channel();
                let sent = link
                    .handle
                    .send(lo_world::MapCmd::NpcInfo {
                        id,
                        select: false,
                        reply,
                    })
                    .await;
                let alien = if sent { rx.await.ok().flatten() } else { None };
                if let Some(a) = alien.filter(|a| a.alive) {
                    let max = |k: &str| a.data[k].as_f64().unwrap_or(0.0) as i64;
                    let hp = [a.hp, max("hp"), a.shield, max("shield")];
                    target = group::alien_target(&self.icons, &a.name, hp);
                } else if let Some((_, name, icon, health)) =
                    everyone.iter().find(|o| o.0 == id && id != self.uid())
                {
                    target = group::target(*icon, name, health.clone());
                }
            }
        }
        self.doing(now, now - last < group::COMBAT_SEC, at, target, online)
    }

    /// Without asking its map: the next look, a second later, shows the rest.
    fn quick_mate(&self) -> Mate {
        let link = self.map.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        let inbox = self.inbox.lock().unwrap_or_else(|e| e.into_inner());
        let online = inbox.is_some();
        drop(inbox);
        let mut m = self.doing(
            lo_core::pytime::now(),
            false,
            None,
            group::no_target(),
            online,
        );
        m.flying = online && link;
        m
    }

    fn doing(
        &self,
        now: f64,
        fighting: bool,
        at: Option<lo_world::Pos>,
        target: Value,
        online: bool,
    ) -> Mate {
        let p = self.lock();
        let stored = |k: &str| p.d["position"][k].as_f64().unwrap_or(0.0) as i64;
        let doing = Doing {
            online,
            flying: at.is_some(),
            cloaked: lo_game::ship_ability::cloaked(&self.items, &p, now),
            fighting,
            at: at.map_or_else(|| (stored("x"), stored("y")), |a| (a.x as i64, a.y as i64)),
            target,
        };
        Mate::new(&self.icons, &p, doing)
    }
}

impl Hub {
    pub(crate) fn groups(&self) -> MutexGuard<'_, Groups> {
        self.groups.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The bots a request may be about: those of groups, invited, or named by it.
    fn bot_mates(&self, about: &Value) -> Vec<Mate> {
        let wings = self.wings.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if wings.is_empty() {
            return Vec::new();
        }
        let mut ids = self.groups().concerned();
        let named = ["candidateId", "inviterId", "memberId"].iter();
        ids.extend(named.filter_map(|k| about[*k].as_i64()));
        let name = about["name"].as_str().unwrap_or("").trim().to_lowercase();
        let wanted = |w: &&Wingman| {
            ids.contains(&w.uid) || !name.is_empty() && w.name.to_lowercase() == name
        };
        let all = wings.iter().filter(wanted);
        all.map(|w| Mate::bot(&self.main.icons, w)).collect()
    }

    async fn mates(&self) -> Vec<Mate> {
        let all = self.everyone();
        let known: Vec<_> = all
            .iter()
            .map(|x| {
                let p = x.lock();
                let icon = x.icons.ship(p.ship(None)["lootId"].as_str().unwrap_or(""));
                let name = p.d["pilot"]["userName"].as_str().unwrap_or("").to_string();
                (p.user_id().unwrap_or(0), name, icon, group::ship_health(&p))
            })
            .collect();
        let mut out = Vec::new();
        for x in &all {
            out.push(x.mate(&known).await);
        }
        out
    }

    /// Works on the groups with everyone's state; the messages go out in the order the groups changed.
    async fn with_groups<R>(
        &self,
        own: i64,
        about: &Value,
        f: impl FnOnce(&mut Groups, &Cx) -> (R, Out),
    ) -> (R, Vec<Msg>) {
        let mut mates = self.mates().await;
        mates.extend(self.bot_mates(about));
        let cx = Cx {
            items: &self.main.items,
            links: &self.main.links,
            mates: &mates,
            now: lo_core::pytime::now(),
        };
        let mut groups = self.groups();
        let (r, mut out) = f(&mut groups, &cx);
        let mine = out.remove(&own).unwrap_or_default();
        self.hand_out(&groups, out);
        (r, mine)
    }

    /// Each player gets the messages; a bot only what they mean to it.
    fn hand_out(&self, groups: &Groups, mut out: Out) {
        for x in self.everyone() {
            let uid = x.uid();
            x.group.store(groups.id(uid), SeqCst);
            if let Some(msgs) = out.remove(&uid).filter(|m| !m.is_empty()) {
                let _ = x.tell(FromMap::Group(msgs));
            }
        }
        let mut told = Vec::new();
        for (uid, msgs) in out.into_iter().filter(|o| is_bot(o.0)) {
            let news = msgs.iter().filter_map(|(n, f)| News::of(uid, n, f));
            told.extend(news.map(|n| (uid, n)));
        }
        let mut news = self.bot_news.lock().unwrap_or_else(|e| e.into_inner());
        news.extend(told);
    }

    /// What a bot asks of its group -> was it done? `wings`: the bots it is about.
    pub(crate) fn bot_asks(&self, uid: i64, ask: Ask, wings: &[Wingman]) -> bool {
        let (name, f) = ask.request();
        let bots = wings.iter().map(|w| Mate::bot(&self.main.icons, w));
        let players = self.everyone();
        let mates: Vec<Mate> = players.iter().map(|x| x.quick_mate()).chain(bots).collect();
        let cx = Cx {
            items: &self.main.items,
            links: &self.main.links,
            mates: &mates,
            now: lo_core::pytime::now(),
        };
        let mut groups = self.groups();
        let mut out = groups.handle(&cx, uid, name, &f);
        let own = out.remove(&uid).unwrap_or_default();
        self.hand_out(&groups, out);
        !own.iter().any(|m| m.0 == "InvitationErrorCommand")
    }

    /// Once a second: invitations that lapsed and the members' state.
    pub(crate) async fn group_loop(self: Arc<Hub>) {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            if !self.groups().idle() {
                self.with_groups(0, &Value::Null, |g, cx| ((), g.update(cx)))
                    .await;
            }
        }
    }
}

impl Session {
    pub(crate) async fn group_request(&mut self, name: &str, f: &Value) -> std::io::Result<()> {
        let (uid, hub) = (self.game.uid(), self.hub.clone());
        let ((), msgs) = hub
            .with_groups(uid, f, |g, cx| ((), g.handle(cx, uid, name, f)))
            .await;
        self.group_changed().await;
        if msgs.is_empty() {
            return Ok(());
        }
        self.send_bundle(msgs, &format!("group: {name}")).await
    }

    /// Another member's request, or the once-a-second state.
    pub(crate) async fn group_told(&mut self, msgs: Vec<Msg>) {
        let _ = self.send_bundle(msgs, "group").await;
        self.group_changed().await;
    }

    /// The map learns the new group at once; the chat stops listening to the room of the group left (the client itself joins a new one's).
    async fn group_changed(&mut self) {
        let new = self.game.group_room();
        if new == self.group_room {
            return;
        }
        self.next_look = 0.0;
        let old = std::mem::replace(&mut self.group_room, new);
        let chat = self
            .game
            .chat
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(((_, class, name), chat)) = old.zip(chat) {
            chat.room_drop(&self.game.uid().to_string(), &class, &name)
                .await;
        }
    }

    /// The first map after the login: the group and the pending invitations.
    pub(crate) async fn group_login(&mut self) -> std::io::Result<()> {
        let (uid, hub) = (self.game.uid(), self.hub.clone());
        let (msgs, _) = hub
            .with_groups(uid, &Value::Null, |g, cx| {
                (g.login_msgs(cx, uid), Out::new())
            })
            .await;
        self.group_room = self.game.group_room();
        if msgs.is_empty() {
            return Ok(());
        }
        self.send_bundle(msgs, "group: login").await
    }

    /// The ship was destroyed: the others in the group read it.
    pub(crate) async fn group_death(&mut self) {
        let (uid, name, hub) = (self.game.uid(), self.game.name(), self.hub.clone());
        if self.game.group.load(SeqCst) == 0 {
            hub.groups().note_death(uid, lo_core::pytime::now());
            return;
        }
        hub.with_groups(uid, &Value::Null, |g, cx| ((), g.died(cx, uid, &name)))
            .await;
    }

    /// The group members within reach of the ship's abilities (`mates`).
    pub(crate) fn mates_near(&self, near: &lo_world::Around) -> Vec<i64> {
        self.mates_within(near, 1000.0)
    }

    pub(crate) fn mates_within(&self, near: &lo_world::Around, range: f64) -> Vec<i64> {
        if self.game.group.load(SeqCst) == 0 {
            return Vec::new();
        }
        let members = self.hub.groups().members(self.game.uid());
        let ships = near
            .ships
            .iter()
            .filter(|s| s.at.distance(near.ship) <= range);
        ships
            .map(|s| s.id.0 as i64)
            .filter(|id| members.contains(id))
            .collect()
    }

    /// `pair_mods`: an Amor design with a Psyche of its group on the map, and the reverse.
    pub(crate) fn pair_mods(&self) -> Vec<(&'static str, f64)> {
        let seen = |x: &Player| {
            let p = x.lock();
            (
                p.ship_look(None).to_string(),
                p.d["position"]["mapId"].clone(),
            )
        };
        if self.game.group.load(SeqCst) == 0 {
            return Vec::new();
        }
        let (look, map) = seen(&self.game);
        let amor = look.contains("-amor");
        if !amor && !look.contains("-psyche") {
            return Vec::new();
        }
        let want = if amor { "-psyche" } else { "-amor" };
        let me = self.game.uid();
        let members = self.hub.groups().members(me);
        let paired = self.hub.everyone().iter().any(|x| {
            let uid = x.uid();
            let flying = x.map.lock().unwrap_or_else(|e| e.into_inner()).is_some();
            uid != me && flying && members.contains(&uid) && {
                let (other, at) = seen(x);
                at == map && other.contains(want)
            }
        });
        match (paired, amor) {
            (false, _) => Vec::new(),
            (true, true) => vec![("shield", 0.10), ("hp", 0.05)],
            (true, false) => vec![("laser", 0.10), ("rocket", 0.10)],
        }
    }

    pub(crate) fn heal_mates(&self, near: &Around, mates: &[i64], heal: Heal) {
        self.heal_bots(near, mates, heal);
        let all = self.hub.everyone();
        for x in all.iter().filter(|x| mates.contains(&x.uid())) {
            let _ = x.tell(FromMap::Heal(heal));
        }
    }

    /// A bot has no session: the map repairs its ship, and the player reads how much.
    fn heal_bots(&self, near: &Around, mates: &[i64], heal: Heal) {
        let Some(link) = &self.map else { return };
        let id = |s: &lo_world::NearShip| s.id.0 as i64;
        let bots = near.ships.iter();
        for s in bots.filter(|s| is_bot(id(s)) && mates.contains(&id(s))) {
            let [hp, max_hp, shield, max_shield] = s.health;
            let (kind, old, max, n) = match heal {
                Heal::Hull(n) => ("HPT", hp, max_hp, n),
                Heal::Share(k) => ("HPT", hp, max_hp, max_hp as f64 * k),
                Heal::Shield(n) => ("SHD", shield, max_shield, n),
            };
            let new = (old + n as i64).min(max);
            if new <= old {
                continue;
            }
            let hull = kind == "HPT";
            let gain = |x: bool| if x { new - old } else { 0 };
            let _ = link.handle.try_send(MapCmd::Refill {
                player: s.player,
                hp: gain(hull),
                shield: gain(!hull),
            });
            let line = format!(
                "0|A|HL|{}|{}|{kind}|{new}|{}",
                self.game.uid(),
                id(s),
                new - old
            );
            self.reply(vec![self.legacy(&line)]);
        }
    }

    pub(crate) fn healed(&mut self, heal: Heal) {
        let max = {
            let p = self.game.lock();
            let f = |k: &str| lo_save::hangar::num(&p.d["ship"][k]).unwrap_or(0.0);
            if f("hitPoints") <= 0.0 {
                return;
            }
            f("hitMax")
        };
        let msgs = match heal {
            Heal::Hull(n) => self.heal(n, 0.0),
            Heal::Share(k) => self.heal(max * k, 0.0),
            Heal::Shield(n) => self.heal(0.0, n),
        };
        self.reply(msgs);
    }

    pub(crate) fn same_group(&self, uid: i64) -> bool {
        self.hub.groups().members(self.game.uid()).contains(&uid)
    }

    /// A group member's kill counts for the quests, not for the achievements.
    pub(crate) fn group_kill(&self, name: &str, data: &Value) -> serde_json::Map<String, Value> {
        let map = self.game.lock().d["position"]["mapId"].clone();
        let kw = json!({"npc": data["npc_id"], "avatar": "NPC", "radiation": self.radiation_since.is_some(), "name": name,
                        "map": map, "group": true});
        kw.as_object().cloned().unwrap_or_default()
    }
}
