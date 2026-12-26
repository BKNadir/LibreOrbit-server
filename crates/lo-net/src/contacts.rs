//! The contacts between the sessions (`contacts.py`): who is on the server, the requests to other players and bots, and the list kept up to date.

use crate::multiplayer::Hub;
use crate::player::Player;
use crate::{FromMap, Session};
use lo_game::bundles::Msg;
use lo_game::contacts::{self, Known, People};
pub(crate) use lo_game::contacts::{Rows, Step};
use lo_game::group::Wingman;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

const LOOK_SEC: u64 = 2;

impl Hub {
    fn wing_named(&self, name: &str) -> Option<Wingman> {
        let key = name.trim().to_lowercase();
        let wings = self.wings.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mut wings = wings.iter();
        let found = wings.find(|w| !key.is_empty() && w.name.to_lowercase() == key);
        found.cloned()
    }

    /// The pilots of the server among a player's contacts, and the other members of their clan.
    fn contacts_of(&self, x: &Player) -> People {
        let (mut wanted, own, clan_id) = {
            let p = x.lock();
            let id = p.d["pilot"]["clanId"].as_i64().unwrap_or(0);
            (contacts::wanted(&p.d["contacts"]), x.uid_of(&p), id)
        };
        let me = x.name().to_lowercase();
        let now = lo_core::pytime::now();
        let (clan, relations) = {
            let book = x.clans();
            let members = book.get(clan_id).and_then(|k| k["members"].as_object());
            let of_clan = members
                .filter(|m| m.contains_key(&me))
                .into_iter()
                .flatten();
            let others = of_clan.filter(|(low, _)| **low != me);
            let clan: Vec<String> = others
                .map(|(low, u)| u["name"].as_str().unwrap_or(low).to_string())
                .collect();
            (clan, book.relations(clan_id, now))
        };
        wanted.extend(clan.iter().map(|n| n.to_lowercase()));
        let between = |other: i64| {
            let known = relations.iter().find(|r| other != 0 && r.0 == other);
            known.map_or(0, |r| r.1)
        };
        let mut known = Vec::new();
        for o in self.everyone() {
            let online = o.playing();
            let p = o.lock();
            let pilot = &p.d["pilot"];
            let name = pilot["userName"].as_str().unwrap_or("");
            let uid = o.uid_of(&p);
            if uid == own || !wanted.contains(&name.to_lowercase()) {
                continue;
            }
            let whole = |v: &Value| lo_save::hangar::num(v).unwrap_or(0.0) as i64;
            let clan = whole(&pilot["clanId"]);
            known.push(Known {
                uid,
                name: name.to_string(),
                online,
                map: whole(&p.d["position"]["mapId"]),
                level: whole(&pilot["level"]).max(1),
                clan,
                tag: pilot["clanTag"].as_str().unwrap_or("").to_string(),
                relation: between(clan),
            });
        }
        let wings = self.wings.lock().unwrap_or_else(|e| e.into_inner()).clone();
        for w in wings
            .iter()
            .filter(|w| wanted.contains(&w.name.to_lowercase()))
        {
            known.push(Known {
                uid: w.uid,
                name: w.name.clone(),
                online: w.online,
                map: w.map,
                level: w.level,
                clan: w.clan,
                tag: w.tag.clone(),
                relation: between(w.clan),
            });
        }
        People { known, clan }
    }

    /// The other side of a request reaches a player -> are they on the server?
    pub(crate) fn tell_contact(&self, to: &str, step: Step, from: &str) -> bool {
        let Some(x) = self.find_name(to) else {
            return false;
        };
        if x.tell(FromMap::Contact(Some((step, from.to_string()))))
            .is_err()
        {
            let mut p = x.lock();
            if contacts::told(&mut p.d["contacts"], step, from).0 {
                p.mark_dirty();
            }
        }
        true
    }

    /// Every two seconds the lists follow who is online, where and at what level.
    pub(crate) async fn contacts_loop(self: Arc<Hub>) {
        loop {
            tokio::time::sleep(Duration::from_secs(LOOK_SEC)).await;
            for x in self.everyone() {
                let _ = x.tell(FromMap::Contact(None));
            }
        }
    }
}

impl Session {
    fn contact_rows(&self) -> Rows {
        let people = self.hub.contacts_of(&self.game);
        contacts::lines(&mut self.game.lock(), &people)
    }

    /// The login bundle carries the player's own list.
    pub(crate) fn contacts_login(&mut self, msgs: &mut [Msg]) {
        const NAME: &str = "ContactListInitializationCommand";
        let Some(m) = msgs.iter_mut().find(|m| m.0 == NAME) else {
            return;
        };
        let rows = self.contact_rows();
        *m = contacts::login_cmd(&mut self.game.lock(), &rows);
        self.contacts_last = Some(rows);
    }

    pub(crate) async fn contact_list(&mut self, f: &Value) -> std::io::Result<()> {
        let people = self.hub.contacts_of(&self.game);
        let page = contacts::list_cmd(
            &mut self.game.lock(),
            &people,
            f,
            self.contacts_last.as_ref(),
        );
        self.send_bundle(vec![page], "rehber: ContactListRequest")
            .await
    }

    pub(crate) async fn contact_request(&mut self, f: &Value) -> std::io::Result<()> {
        let hub = self.hub.clone();
        let mut target = contacts::target(f, self.contacts_last.as_ref());
        let player = hub.find_name(&target).map(|x| x.name());
        let bot = hub.wing_named(&target).filter(|_| player.is_none());
        let there = player.is_some() || bot.is_some();
        if let Some(name) = player.or(bot.as_ref().map(|w| w.name.clone())) {
            target = name;
        }
        let (mut msgs, step) = {
            let mut p = self.game.lock();
            contacts::request(&self.game.items, &mut p, f, &target, there)
        };
        if let Some(step) = step {
            let own = self.game.name();
            match bot {
                Some(w) => {
                    let mut all = hub.bot_contacts.lock().unwrap_or_else(|e| e.into_inner());
                    all.push((w.uid, step, own));
                }
                None => {
                    hub.tell_contact(&target, step, &own);
                }
            }
        }
        let rows = self.contact_rows();
        msgs.extend(contacts::refresh(&mut self.contacts_last, rows));
        msgs.push(("ContactUiUnblockCommand".to_string(), json!({})));
        self.send_bundle(msgs, "rehber: ContactRequest").await
    }

    /// Another pilot's request, or the look at who is online.
    pub(crate) async fn contact_news(&mut self, news: Option<(Step, String)>) {
        let mut msgs = Vec::new();
        if let Some((step, from)) = news {
            let mut p = self.game.lock();
            let (changed, line) = contacts::told(&mut p.d["contacts"], step, &from);
            if changed {
                p.mark_dirty();
            }
            msgs.extend(line.map(|key| contacts::line(&self.game.items, key, &from)));
        }
        if self.contacts_last.is_some() {
            let rows = self.contact_rows();
            msgs.extend(contacts::refresh(&mut self.contacts_last, rows));
        }
        if !msgs.is_empty() {
            let _ = self.send_bundle(msgs, "contacts").await;
        }
    }
}
