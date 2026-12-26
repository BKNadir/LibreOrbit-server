//! The bots' friends (`society.friendship`): requests answered and made.

use crate::crowd::Crowd;
use crate::playstyle::{Activity, Quirk};
use lo_game::contacts::{self, ACCEPT, CREATE, REJECT, Step};
use serde_json::json;

impl Crowd {
    pub(super) fn friendship(&mut self, i: usize, now: f64) {
        for name in contacts::names(&self.bots[i].k["contacts"], "incoming") {
            let b = &mut self.bots[i];
            let known = b.memory.relation(&name, now);
            let open = 0.2 + 0.5 * b.trait_of("sociability") + known;
            let open = open * b.style.likes(Activity::Social).min(1.2).powf(1.5);
            // a lone wolf says no to strangers
            let yes = b.r.random() < open && !(b.has(Quirk::LoneWolf) && known < 0.5);
            self.contact(i, if yes { ACCEPT } else { REJECT }, &name);
            let b = &mut self.bots[i];
            let event = if yes {
                "friend_accept"
            } else {
                "friend_refuse"
            };
            b.event_at(event, now, json!({"name": name}));
            if yes {
                b.memory.event(&name, "friend", now, 1.0);
            }
        }
        let b = &mut self.bots[i];
        let keen = b.style.likes(Activity::Social).powi(2);
        if b.r.random() >= 0.15 * b.trait_of("sociability") * keen {
            return;
        }
        let mut allies = b.memory.allies(0.25, now);
        let c = &b.k["contacts"];
        allies.retain(|a| !contacts::holds(c, "friend", a) && !contacts::holds(c, "outgoing", a));
        if !allies.is_empty() {
            let name = b.r.choice(&allies).clone();
            self.contact(i, CREATE, &name);
            self.bots[i].event_at("friend_request", now, json!({"name": name}));
        }
    }

    /// A bot's contact request, to another bot or to a player.
    pub(crate) fn contact(&mut self, i: usize, kind: i64, name: &str) {
        let who = self.person_named(name);
        let target = who.as_ref().map_or(name, |p| &p.name).to_string();
        let own = self.bots[i].name().to_string();
        let c = &mut self.bots[i].k["contacts"];
        let done = contacts::act(c, &own, kind, &target, who.is_some());
        let Some((step, who)) = done.step.zip(who) else {
            return;
        };
        match self.uids.get(&who.uid) {
            Some(o) => self.contact_told(*o, step, &own),
            None => self.society.contact(&target, step, &own),
        }
    }

    /// The other side of a request about this bot.
    fn contact_told(&mut self, i: usize, step: Step, from: &str) {
        contacts::told(&mut self.bots[i].k["contacts"], step, from);
    }

    pub(super) fn hear_contacts(&mut self) {
        for (uid, step, from) in self.society.contact_news() {
            if let Some(i) = self.uids.get(&uid) {
                self.contact_told(*i, step, &from);
            }
        }
    }
}
