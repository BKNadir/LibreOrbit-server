//! The bots of a pack (`bot/manager.py`): who is online, their decisions, their life without a ship, the encounters and the state to save.
//!
//! One call of `tick` a second, by one task. The rest of the server is behind `Society`.
//!
//! Not ported yet: the chat, the language model, the moderators, the names changed in the panel.

use crate::bot::{Bot, Clock, Pack};
use crate::brain::Draw;
use crate::catalog::{Catalog, home, roamed};
use crate::fights::pytime_hour;
use crate::goals::Goal;
use crate::matches::{Lobby, LobbyKey};
use crate::number;
use crate::personality::{Emotion, habit, online_tendency, session_min};
use crate::quests::QuestKind;
use crate::rules::Profile;
use crate::society::{Ask, News, Order, Person, Squad};
use lo_core::pyjson;
use lo_core::pyrandom::Random;
use lo_core::pytime;
use lo_game::cbs::{Cbs, Yard};
use lo_game::clan::{Book, Cx, Notice, Person as Member};
use lo_game::contacts::Step;
use lo_game::group::Wingman;
use lo_save::truthy;
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// The steps of the life without a ship, the rounds of encounters.
const STEP_SEC: f64 = 5.0;
const FIGHT_SEC: f64 = 10.0;
const LOGIN_RETRY_SEC: f64 = 60.0;
const VERSION: i64 = 1;
/// More pilots in the evening's rush hour.
const PRIME_POPULATION: f64 = 1.3;

/// What a pack may leave out.
fn defaults() -> Value {
    json!({
        "speed": 1.0, "online_ratio": 0.6, "max_online": 0, "catchup_hours": 4, "catch_up_rate": 0.35, "signup_sec": 15,
        "company_power": [1.0, 1.0, 1.0], "jumpstart_hours": 60, "pvp_level": 6, "foreign_map": true, "chat_min": 6, "help_max": 3,
        "map_call": true, "map_call_friends": 4, "map_call_hunters": 3, "max_concrete": 40, "bots_per_clan": 12, "rude_chat": 1,
        "moderator": false, "mod_count": 2, "rule_caps": true, "rule_flood": true, "rule_insult": true, "rule_ads": true, "mute_min": 10,
        "ban_threshold": 3, "ban_hours": 24, "prime_start": 19, "prime_end": 23, "prime_pvp": 2.0, "big_battle": true,
        "simple_power": 1.0, "simple_friendly": 0.5,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Simple,
    Normal,
    /// With a language model.
    Advanced,
}

/// What the bots need of the groups and the clans of the server.
/// What runs at the clans' records.
pub type AtClans<'f> = dyn FnMut(&mut Book, &Cx, Option<Yard>) + 'f;

pub trait Society: Send {
    /// The bots take part in the social life of a server.
    fn open(&self) -> bool {
        false
    }

    /// The members of a pilot's group.
    fn group(&self, uid: i64) -> Option<Vec<i64>> {
        self.squad(uid).map(|s| s.members)
    }

    fn squad(&self, _uid: i64) -> Option<Squad> {
        None
    }

    /// What a bot asks of the groups; `wings`: the bots it is about.
    /// -> did they accept it?
    fn ask(&mut self, _uid: i64, _ask: Ask, _wings: &[Wingman]) -> bool {
        false
    }

    /// What the bots were told since the last time, with their uids.
    fn news(&mut self) -> Vec<(i64, News)> {
        Vec::new()
    }

    /// A bot's contact request reaches a player.
    fn contact(&mut self, _to: &str, _step: Step, _from: &str) {}

    /// The players' contact requests about the bots: uid, what it means, from whom.
    fn contact_news(&mut self) -> Vec<(i64, Step, String)> {
        Vec::new()
    }

    /// The clans' records, and the shared asteroids if there are any, while `f` runs; `bots`: all of them, as the clans see them. Without clans
    /// nothing runs.
    fn clans(&mut self, _bots: &Arc<Vec<Member>>, _f: &mut AtClans) {}

    /// Nobody builds or holds this asteroid.
    fn vacant(&self, _asteroid: i64) -> bool {
        true
    }

    /// What the bots' requests changed for the players.
    fn clans_told(&mut self, _notices: Vec<(String, Notice)>) {}

    /// What the players' requests changed for the bots.
    fn clan_news(&mut self) -> Vec<(String, Notice)> {
        Vec::new()
    }

    /// A bot's mail to players.
    fn mail(&mut self, _letter: lo_game::mail::Letter) {}

    /// How many times a pilot was destroyed in the last seconds.
    fn recent_deaths(&self, _uid: i64, _sec: f64, _now: f64) -> usize {
        0
    }

    /// A player of the server.
    fn person(&self, _uid: i64) -> Option<Person> {
        None
    }

    fn person_named(&self, _name: &str) -> Option<Person> {
        None
    }

    /// The players online.
    fn players(&self) -> Vec<Person> {
        Vec::new()
    }

    /// Where the administrators are: map, place.
    fn admins(&self) -> Vec<(i64, f64, f64)> {
        Vec::new()
    }

    /// When a player's ship was hit last.
    fn hurt_at(&self, _uid: i64) -> f64 {
        0.0
    }

    /// The ship a player flies.
    fn ship_of(&self, _name: &str) -> Option<String> {
        None
    }

    /// The players' letters to bots.
    fn letters(&mut self) -> Vec<lo_game::mail::Letter> {
        Vec::new()
    }

    /// The leader invites the others, who come at once; only for bots on their own.
    fn gather(&mut self, _leader: i64, _members: &[i64]) {}

    fn leave_group(&mut self, _uid: i64) {}

    /// Between two clans: 0 none, 1 alliance, 2 non-aggression, 3 war.
    fn relation(&self, _clan: i64, _other: i64) -> i64 {
        0
    }

    fn died(&mut self, _uid: i64, _now: f64) {}

    /// A player as the bots weigh them.
    fn rival(&self, _uid: i64) -> Option<crate::ship::fight::Rival> {
        None
    }
}

/// Bots on their own.
pub struct Alone;

impl Society for Alone {}

pub struct Crowd {
    pub bots: Vec<Bot>,
    pub settings: Value,
    pub kind: Kind,
    pub now: f64,
    pub society: Box<dyn Society>,
    /// What the bots are going to write.
    pub lines: Vec<crate::society::Line>,
    pub(crate) talk: crate::talk::chat::Talk,
    /// A group -> what its player told it to do.
    pub orders: std::collections::HashMap<i64, Order>,
    pub(crate) auction: Option<Arc<lo_game::auction::Auction>>,
    /// The asteroids the bots' clans race for, and when those of the clans that ended are looked for next.
    pub(crate) asteroids: Option<Arc<Cbs>>,
    pub(crate) swept: f64,
    /// The real clans' tags the pack knows.
    pub(crate) clan_tags: Vec<Value>,
    /// The clan logos to choose from.
    pub logos: Vec<String>,
    /// The rank each bot shows, when it is known.
    pub ranks: Vec<i64>,
    /// The bots as the clans see them, and when.
    pub(crate) people: (f64, Arc<Vec<Member>>),
    /// The last look at the invitations.
    pub(crate) social_at: f64,
    pub(crate) pack: Pack,
    /// Map -> the bots there, in the order they came.
    pub(crate) on_map: Vec<(i64, Vec<usize>)>,
    pub(crate) lobbies: Vec<(LobbyKey, Lobby)>,
    pub(crate) matches_at: f64,
    /// The pilots of each company gathering for the Black Light.
    pub(crate) raiders: [Vec<usize>; 3],
    pub(crate) events_at: f64,
    pub(crate) event_map: Arc<Vec<(i64, Draw)>>,
    names: std::collections::HashMap<String, usize>,
    pub(crate) uids: std::collections::HashMap<i64, usize>,
    /// Map -> the next call for help against an invader.
    pub(crate) defenses: std::collections::HashMap<i64, f64>,
    /// The players' matches with drafted bots, by the player's uid.
    pub battles: std::collections::HashMap<i64, crate::ship::tactics::Battle>,
    /// The stolen beacons and the Spaceball.
    pub contests: crate::ship::tactics::beacon::Contests,
    /// What the particle weapons left on bots and aliens.
    pub(crate) marks: std::collections::HashMap<u64, crate::ship::active::Mark>,
    /// The boxes taken during this look.
    pub(crate) taken: std::collections::HashSet<String>,
    /// Company -> the pilots that have not signed up yet, and when the next one does.
    sign_ups: Vec<(i64, std::collections::VecDeque<usize>, f64)>,
    fights_at: f64,
    name_log: i64,
    pub(crate) r: Random,
}

impl Crowd {
    /// `package`: the pack; `saved`: its `state.json`, null at first; `r`: what is not drawn by a bot.
    pub fn load(
        catalog: Arc<Catalog>,
        package: &Value,
        saved: &Value,
        society: Box<dyn Society>,
        r: Random,
        now: f64,
    ) -> Crowd {
        let mut settings = defaults();
        for (k, v) in package["settings"].as_object().into_iter().flatten() {
            settings[k] = v.clone();
        }
        let kind = match package["mode"].as_str() {
            Some("simple") => Kind::Simple,
            Some("advanced") => Kind::Advanced,
            _ => Kind::Normal,
        };
        let power = &settings["company_power"];
        let speed = [0, 1, 2]
            .map(|i| number(&settings["speed"]) * power[i as usize].as_f64().unwrap_or(1.0));
        let pack = Pack {
            rules: Arc::new(Profile::new(&settings["game_settings"], &catalog.settings)),
            permission: Arc::new(settings["permissions"].clone()),
            clock: Clock::simulated(now),
            speed,
            simple: kind == Kind::Simple,
            catalog,
        };
        let mut crowd = Crowd {
            bots: Vec::new(),
            settings,
            kind,
            now,
            society,
            talk: Default::default(),
            lines: Vec::new(),
            orders: Default::default(),
            auction: None,
            asteroids: None,
            swept: 0.0,
            clan_tags: crate::gear::list(&package["clan_tags"]).to_vec(),
            logos: Vec::new(),
            ranks: Vec::new(),
            people: (-1e9, Arc::default()),
            social_at: 0.0,
            pack,
            on_map: Vec::new(),
            lobbies: Vec::new(),
            matches_at: 0.0,
            raiders: Default::default(),
            events_at: -1e9,
            event_map: Arc::default(),
            names: Default::default(),
            uids: Default::default(),
            defenses: Default::default(),
            battles: Default::default(),
            contests: Default::default(),
            marks: Default::default(),
            taken: Default::default(),
            sign_ups: Vec::new(),
            fights_at: now,
            name_log: saved["name_log"].as_i64().unwrap_or(0),
            r,
        };
        crowd.load_bots(package, saved, now);
        crowd
    }

    fn load_bots(&mut self, package: &Value, saved: &Value, now: f64) {
        let ahead = package["progression"] == "jumpstart";
        // On a new pack they sign up one by one, unless they have already played.
        let gradual = self.kind != Kind::Simple && !ahead && self.real("signup_sec") > 0.0;
        let mut new = Vec::new();
        for row in crate::gear::list(&package["roster"]) {
            let mut k = saved["bots"][row["no"].to_string()].clone();
            if !k.is_object() {
                new.push(self.bots.len());
                k = json!({"no": row["no"], "registered": !gradual});
            }
            for f in ["name", "company", "personality"] {
                k[f] = row[f].clone();
            }
            let catalog = self.pack.catalog.clone();
            let mut b = Bot::new(k, self.pack.clone(), |ship| catalog.ship_points(ship));
            b.slot = self.bots.len();
            if !roamed(b.map()) {
                b.back_home();
            }
            b.next_login = now + b.r.uniform(0.0, 20.0);
            b.resume_mode();
            self.names.insert(b.name().to_lowercase(), b.slot);
            self.uids.insert(b.uid(), b.slot);
            self.bots.push(b);
        }
        if self.kind == Kind::Simple {
            self.place_all(now);
            return;
        }
        if ahead && !new.is_empty() {
            self.jumpstart(&new, now);
        }
        let order = self.shuffled();
        for i in &order {
            let b = &self.bots[*i];
            if b.registered() {
                continue;
            }
            let company = b.company();
            match self.sign_ups.iter_mut().find(|s| s.0 == company) {
                Some(s) => s.1.push_back(*i),
                None => self.sign_ups.push((company, [*i].into(), 0.0)),
            }
        }
        if let Some(last) = order.last() {
            let every = self.real("signup_sec");
            for s in &mut self.sign_ups {
                s.2 = now + every * self.bots[*last].r.uniform(0.2, 1.0);
            }
        }
        let since = now - saved["t"].as_f64().unwrap_or(now);
        let most = self.real("catchup_hours") * 3600.0;
        if most > 0.0 && since > 600.0 {
            self.catch_up(since.min(most) * self.real("catch_up_rate"), now);
        }
        self.populate(now);
    }

    /// The bots in an order each one draws.
    fn shuffled(&mut self) -> Vec<usize> {
        let mut order: Vec<(f64, usize)> = self
            .bots
            .iter_mut()
            .map(|b| (b.r.random(), b.slot))
            .collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        order.into_iter().map(|o| o.1).collect()
    }

    /// `state.json`.
    pub fn save(&mut self, now: f64) -> String {
        let bots: Map<String, Value> = self
            .bots
            .iter_mut()
            .map(|b| (b.k["no"].to_string(), b.save().clone()))
            .collect();
        let all = json!({"version": VERSION, "t": now, "name_log": self.name_log, "bots": bots});
        pyjson::dumps_compact_utf8(&all)
    }

    // ------------------------------------------------------------ settings
    pub(crate) fn real(&self, name: &str) -> f64 {
        number(&self.settings[name])
    }

    pub(crate) fn whole(&self, name: &str) -> i64 {
        self.real(name) as i64
    }

    pub(crate) fn on(&self, name: &str) -> bool {
        truthy(&self.settings[name])
    }

    /// Does the pack allow it?
    pub fn may(&self, what: &str) -> bool {
        self.pack.permission.get(what).is_none_or(truthy)
    }

    // ------------------------------------------------------------ who is where
    pub(crate) fn pilots_on(&self, map: i64) -> &[usize] {
        let here = self.on_map.iter().find(|m| m.0 == map);
        here.map_or(&[], |m| m.1.as_slice())
    }

    fn put_on_map(&mut self, i: usize) {
        let map = self.bots[i].map();
        match self.on_map.iter_mut().find(|m| m.0 == map) {
            Some((_, all)) if all.contains(&i) => {}
            Some((_, all)) => all.push(i),
            None => self.on_map.push((map, vec![i])),
        }
    }

    fn take_off_map(&mut self, i: usize, map: i64) {
        if let Some((_, all)) = self.on_map.iter_mut().find(|m| m.0 == map) {
            all.retain(|o| *o != i);
        }
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.names.get(&name.to_lowercase()).copied()
    }

    pub(crate) fn online(&self, name: &str) -> Option<usize> {
        self.find(name).filter(|i| self.bots[*i].online)
    }

    /// The bot is on another map: its quest may count it.
    pub(crate) fn map_changed(&mut self, i: usize, old: i64) {
        if self.bots[i].online {
            self.take_off_map(i, old);
            self.put_on_map(i);
        }
        let b = &mut self.bots[i];
        b.advance_quest(QuestKind::Visit, 1, None);
        if b.map() == home(b.company()) {
            b.advance_quest(QuestKind::Home, 1, None);
        }
    }

    // ------------------------------------------------------------ groups
    pub(crate) fn group_of(&self, i: usize) -> Option<Vec<i64>> {
        self.society.group(self.bots[i].uid())
    }

    pub(crate) fn leave_group(&mut self, i: usize) {
        if self.society.open() {
            self.ask_group(i, Ask::Leave, self.now);
        } else {
            self.society.leave_group(self.bots[i].uid());
        }
    }

    pub(crate) fn gather(&mut self, leader: usize, members: &[usize], until: f64) {
        if self.society.open() {
            self.form_group(leader, members);
        } else {
            let uids: Vec<i64> = members.iter().map(|i| self.bots[*i].uid()).collect();
            self.society.gather(self.bots[leader].uid(), &uids);
        }
        for i in members {
            self.bots[*i].party_until = Some(until);
        }
    }

    // ------------------------------------------------------------ the life of the pack
    pub fn set_time(&mut self, now: f64) {
        self.now = now;
        self.pack.clock.set(now);
    }

    fn most_online(&self) -> usize {
        match self.whole("max_online") {
            n if n > 0 => n as usize,
            _ => self.bots.len(),
        }
    }

    pub fn tick(&mut self, now: f64) {
        self.set_time(now);
        let mut online = self.bots.iter().filter(|b| b.online).count();
        let most = self.most_online();
        online += self.sign_up(now, online, most);
        for i in 0..self.bots.len() {
            let b = &mut self.bots[i];
            if !b.registered() {
                continue;
            }
            if !b.online {
                if now >= b.next_login {
                    b.next_login = now + LOGIN_RETRY_SEC * b.r.uniform(0.7, 1.3);
                    if online < most && self.logs_in(i, now) {
                        self.enter(i, now, false);
                        online += 1;
                    }
                }
                continue;
            }
            self.live(i, now);
            if !self.bots[i].online {
                online -= 1;
            }
        }
        if now - self.fights_at >= FIGHT_SEC {
            self.fights_at = now;
            self.fight_round(now);
        }
        if self.society.open() {
            self.social_tick(now);
        }
        self.chat_tick(now);
    }

    /// One tick of an online bot.
    fn live(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        let on_run = matches!(b.goal, Some(Goal::Gate | Goal::Mode)) && !b.plan.finished;
        if now >= b.session_end && b.en_route.is_empty() && b.dead_until <= now && !on_run {
            if b.embodied && !b.logout_ready && now - *b.exit_request.get_or_insert(now) < 90.0 {
                return;
            }
            b.exit_request = None;
            b.logout_ready = false;
            self.leave(i, now);
            return;
        }
        if now < b.session_end {
            b.exit_request = None;
            b.logout_ready = false;
        }
        if b.dead_until > now {
            return;
        }
        if now >= b.next_decision {
            self.decide(i, now);
            let b = &mut self.bots[i];
            b.next_decision = now + b.decision_gap();
            if !roamed(b.map()) && (b.plan.finished || !b.goal.is_some_and(Goal::is_run)) {
                self.jump_to(i, home(self.bots[i].company()), now);
            }
        }
        let b = &mut self.bots[i];
        let dt = now - b.last_step;
        if dt < STEP_SEC {
            return;
        }
        b.last_step = now;
        let devoted = b.k["personality"]["habit"] == "devoted";
        let lasts = 1.5 + if devoted { 3.0 } else { 0.0 };
        b.mood.push(Emotion::Fatigue, dt / (3600.0 * lasts));
        b.count("duration_sec", dt as i64);
        let dt = dt.min(60.0);
        b.play_battle_pass(dt);
        b.play_season(dt);
        if !b.embodied {
            self.step(i, dt);
        }
        self.bots[i].learn(dt);
    }

    /// The next pilots sign up, company by company -> how many come online.
    fn sign_up(&mut self, now: f64, online: usize, most: usize) -> usize {
        let every = self.real("signup_sec");
        let mut n = 0;
        for s in 0..self.sign_ups.len() {
            let (_, queue, next) = &mut self.sign_ups[s];
            if now < *next {
                continue;
            }
            let Some(i) = queue.pop_front() else { continue };
            let b = &mut self.bots[i];
            b.k["registered"] = json!(true);
            b.k["registered_at"] = json!(now);
            *next = now + every * b.r.uniform(0.67, 1.33);
            if online + n < most {
                self.enter(i, now, false);
                n += 1;
            } else {
                b.next_login = now + LOGIN_RETRY_SEC;
            }
        }
        n
    }

    /// How likely it is to come online, in a minute.
    fn login_chance(&mut self, i: usize, now: f64) -> f64 {
        let hour = pytime::localtime(now.floor() as i64).map_or(0, |t| pytime_hour(&t));
        let usual = self.real("online_ratio");
        let prime = if self.prime(now) {
            PRIME_POPULATION
        } else {
            1.0
        };
        let b = &mut self.bots[i];
        b.begin(now);
        let shift = b.style.shift;
        let tendency = online_tendency(&mut b.k["personality"], hour + shift);
        tendency * usual * prime * b.online_factor(now) / 45.0
    }

    fn logs_in(&mut self, i: usize, now: f64) -> bool {
        let p = self.login_chance(i, now);
        self.bots[i].r.random() < p
    }

    /// The server opens on the population of the hour: each bot online as often as its habits say, somewhere in its session.
    fn populate(&mut self, now: f64) {
        let most = self.most_online();
        let mut n = 0;
        for i in self.shuffled() {
            if n >= most {
                break;
            }
            if !self.bots[i].registered() {
                continue;
            }
            let p = self.login_chance(i, now);
            let b = &mut self.bots[i];
            let (short, long) = habit(&b.k["personality"]).3;
            let session = (short + long) / 2.0 * b.session_factor();
            if b.r.random() >= p * session / (1.0 + p * session) {
                continue;
            }
            self.enter(i, now, true);
            let late = self.r.uniform(0.0, STEP_SEC);
            let b = &mut self.bots[i];
            b.last_step = now - late;
            b.session_end = now + (b.session_end - now) * b.r.uniform(0.1, 1.0);
            b.next_decision = now + b.r.uniform(1.0, 15.0);
            n += 1;
        }
    }

    /// Comes online; `silent`: it was already there when the server opened.
    pub(crate) fn enter(&mut self, i: usize, now: f64, silent: bool) {
        let b = &mut self.bots[i];
        if !roamed(b.map()) {
            b.back_home();
        }
        b.begin(now);
        b.arrival = (!silent).then_some((None, now));
        b.online = true;
        b.on_login(now);
        let minutes = session_min(&b.k["personality"], &mut b.r);
        let long = minutes * 60.0 * b.session_factor() * b.r.gauss(0.0, 0.3).exp();
        b.session_end = b.cap_session(now, now + long);
        b.mood.update(now);
        b.mood.values[Emotion::Fatigue as usize] = 0.0;
        b.last_step = now;
        b.next_decision = now + b.r.uniform(2.0, 10.0);
        b.goal = None;
        b.exit_request = None;
        b.logout_ready = false;
        b.social.told_at = Some(now);
        self.put_on_map(i);
        let simple = self.kind == Kind::Simple;
        let b = &mut self.bots[i];
        if !silent && !simple && b.r.random() < 0.25 * b.trait_of("talkativeness") && !b.quiet() {
            self.say_hello(i, now);
        }
    }

    pub(crate) fn leave(&mut self, i: usize, now: f64) {
        let b = &mut self.bots[i];
        if b.r.random() < 0.15 * b.trait_of("talkativeness") && !b.quiet() {
            self.say_bye(i, now);
        }
        if self.group_of(i).is_some() {
            self.leave_group(i);
        }
        let b = &mut self.bots[i];
        b.online = false;
        b.on_logout(now);
        b.next_login = now + b.r.uniform(15.0, 120.0) * 60.0;
        b.goal = None;
        b.k["target"] = Value::Null;
        b.embodied = false;
        b.body = None;
        b.carry = None;
        let map = b.map();
        self.take_off_map(i, map);
    }

    // ------------------------------------------------------------ the time nobody saw
    /// Plays `seconds` of a bot's life at once, in big steps.
    fn fast(&mut self, i: usize, seconds: f64, now: f64, step: f64) {
        let mut t = now - seconds;
        self.bots[i].online = true;
        self.bots[i].goal = None;
        while t < now {
            let dt = step.min(now - t);
            t += dt;
            self.set_time(t);
            let b = &mut self.bots[i];
            b.dead_until = 0.0;
            b.en_route.clear();
            self.decide(i, t);
            let b = &mut self.bots[i];
            if b.goal.is_some() {
                while let Some(next) = b.en_route.pop_front() {
                    b.arrive(next, now);
                }
                self.step(i, dt);
                let b = &mut self.bots[i];
                if let Some(goal) = b.goal {
                    b.practice(goal.name(), dt);
                }
            }
            let shops = self.may("shop");
            let b = &mut self.bots[i];
            for _ in 0..if shops { 8 } else { 0 } {
                let Some(c) = b.choose_purchase().now else {
                    break;
                };
                if !b.pay(c.currency, c.price) {
                    break;
                }
                b.add_item(&c.loot, 1);
            }
            b.mood.values[Emotion::Fatigue as usize] = 0.0;
        }
        let b = &mut self.bots[i];
        b.online = false;
        b.goal = None;
        b.dead_until = 0.0;
        self.set_time(now);
    }

    /// A pack that starts ahead: each bot has already played a number of hours, few of them many.
    fn jumpstart(&mut self, new: &[usize], now: f64) {
        let mean = self.real("jumpstart_hours").max(1.0);
        for i in new {
            let b = &mut self.bots[*i];
            let power = &self.settings["company_power"][(b.company() - 1).max(0) as usize];
            let hours = b.r.lognormvariate(mean.ln() - 0.5, 1.0)
                * power.as_f64().unwrap_or(1.0)
                * (0.6 + 0.8 * b.trait_of("ambition"));
            let seconds = hours.min(mean * 8.0) * 3600.0;
            self.fast(*i, seconds, now, (seconds / 60.0).max(1800.0));
            self.bots[*i].topup(now, None);
        }
    }

    /// A part of the time the server was closed.
    fn catch_up(&mut self, seconds: f64, now: f64) {
        let ratio = self.real("online_ratio");
        for i in 0..self.bots.len() {
            let b = &mut self.bots[i];
            if !b.registered() {
                continue;
            }
            let hours: f64 = habit(&b.k["personality"]).2.iter().sum();
            let played = seconds * (hours / 24.0 * ratio) * b.r.uniform(0.5, 1.5);
            if played > 300.0 {
                self.fast(i, played, now, 900.0);
            }
        }
    }
}

impl Bot {
    /// It stopped on a map it cannot stay on.
    fn back_home(&mut self) {
        self.k["map"] = json!(home(self.company()));
        self.k["x"] = Value::Null;
        self.k["y"] = Value::Null;
        self.plan = Default::default();
    }

    fn learn(&mut self, dt: f64) {
        if let Some(goal) = self.goal.filter(|_| self.en_route.is_empty()) {
            self.practice(goal.name(), dt);
        }
    }
}
