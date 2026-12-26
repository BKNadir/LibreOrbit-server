//! The bots' clans (`society.clan_actions`): founding one, applying, answering applications, tax and diplomacy, with the requests of the clan
//! window on the server's records.

use crate::bot::{Bot, Gain};
use crate::crowd::{Alone, Crowd};
use crate::gear::list;
use crate::name_style::{lookalikes, plain, swap_letters, wrapped};
use crate::personality::Emotion;
use crate::talk::requests::Promise;
use crate::{best_by, number};
use lo_core::pyrandom::Random;
use lo_game::cbs::Yard;
use lo_game::clan::{
    self, APPLICATION_FEE, Book, Cx, FOUNDING_COST, Notice, Out, Person, WAR_COST,
};
use lo_game::mail::{Letter, USER};
use lo_save::{Profile, truthy};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(super) const ALLIANCE: i64 = 1;
pub(super) const TRUCE: i64 = 2;
pub(super) const WAR: i64 = 3;
/// The chance that an aggressive leader weighs a war on a clan of its own company it holds nothing against.
const SAME_COMPANY_WAR: f64 = 0.3;
/// An offer that led nowhere is not repeated before.
const OFFER_SEC: f64 = 6.0 * 3600.0;
const PEOPLE_SEC: f64 = 2.0;

const PREFIX: [&str; 13] = [
    "Dark", "Black", "Red", "Iron", "Silent", "Eternal", "Royal", "Shadow", "Storm", "Crimson",
    "Galactic", "Void", "Star",
];
const PREFIX_TR: [&str; 8] = [
    "Kara", "Kizil", "Anadolu", "Gok", "Demir", "Olumsuz", "Turk", "Yildiz",
];
const SUFFIX: [&str; 14] = [
    "Legion",
    "Knights",
    "Wolves",
    "Eagles",
    "Raiders",
    "Hunters",
    "Order",
    "Empire",
    "Brotherhood",
    "Alliance",
    "Reapers",
    "Guardians",
    "Titans",
    "Pirates",
];
const SUFFIX_TR: [&str; 8] = [
    "Kurtlar",
    "Kartallar",
    "Akincilar",
    "Savascilar",
    "Lejyon",
    "Ordu",
    "Sahinler",
    "Korsanlar",
];
const SINGLE: [&str; 20] = [
    "Bandidos",
    "Nocturnos",
    "Inferno",
    "Phantoms",
    "Outlaws",
    "Spartans",
    "Vikings",
    "Immortals",
    "Mercenaries",
    "Renegades",
    "Elite",
    "Legends",
    "Nemesis",
    "Valhalla",
    "Ragnarok",
    "Apocalypse",
    "Chaos",
    "Exodus",
    "Oblivion",
    "Hellfire",
];
const TAIL: [&str; 8] = [
    "Power", "Army", "Force", "Elite", "Warriors", "Family", "Team", "Mafia",
];

fn country(lang: &str) -> Option<&'static str> {
    Some(match lang {
        "tr" => "Turkish",
        "de" => "German",
        "pl" => "Polish",
        "ru" => "Russian",
        "es" => "Spanish",
        "fr" => "French",
        "pt" => "Brazilian",
        _ => return None,
    })
}

#[derive(Clone, Copy)]
enum Style {
    TwoWords,
    Single,
    The,
    Country,
    Lowercase,
    Wrapped,
}

/// A clan's name and tag as on the real servers; `tags`: the pack's real ones.
pub fn clan_name(lang: &str, r: &mut Random, tags: &[Value]) -> (String, String) {
    let tr = lang == "tr" && r.random() < 0.7;
    let home = country(lang);
    let styles = [
        (Style::TwoWords, 35.0),
        (Style::Single, 20.0),
        (Style::The, 10.0),
        (Style::Country, if home.is_some() { 15.0 } else { 0.0 }),
        (Style::Lowercase, 10.0),
        (Style::Wrapped, 10.0),
    ];
    let style = r.choices(&styles.map(|s| s.0), &styles.map(|s| s.1), 1)[0];
    let endings: &[&str] = if tr { &SUFFIX_TR } else { &SUFFIX };
    let single = *r.choice(&[&SINGLE[..], endings].concat());
    let name = match style {
        Style::TwoWords => {
            let starts: &[&str] = if tr { &PREFIX_TR } else { &PREFIX };
            let start = *r.choice(starts);
            format!("{start} {}", r.choice(endings))
        }
        Style::Single if r.random() < 0.5 => swap_letters(&single.to_uppercase(), r),
        Style::Single => single.to_string(),
        Style::The => format!("The {single}"),
        Style::Country => format!("{} {}", home.unwrap_or_default(), r.choice(&TAIL)),
        Style::Lowercase => {
            let end = r.choice(&["", "", ".", " clan", " squad"]);
            single.to_lowercase() + end
        }
        Style::Wrapped => wrapped(single, r),
    };
    let short = |s: &str| s.chars().take(4).collect::<String>();
    if !tags.is_empty() && r.random() < 0.7 {
        let tag = short(r.choice(tags).as_str().unwrap_or_default());
        return (name, tag);
    }
    let bare = if name.is_ascii() {
        name.clone()
    } else {
        plain(&name)
    };
    let bare: String = bare
        .chars()
        .filter(|c| c.is_ascii_alphabetic() || *c == ' ')
        .collect();
    let mut words: Vec<&str> = bare.split_whitespace().collect();
    if words.is_empty() {
        words.push(single);
    }
    let mut tag: String = if words.len() > 1 {
        words.iter().filter_map(|w| w.chars().next()).collect()
    } else {
        let n = *r.choice(&[3, 3, 4]);
        words[0].chars().take(n).collect()
    };
    tag = tag.to_uppercase();
    if tag.len() < 3 {
        let n = r.randint(1, 99).to_string();
        let ends = ["", "", &n, "X", if tr { "TR" } else { "EU" }];
        tag.push_str(r.choice(&ends));
    }
    if r.random() < 0.3 {
        let like = |c: char| match lookalikes(c) {
            Some(all) if r.random() < 0.6 => *r.choice(&all.chars().collect::<Vec<char>>()),
            _ => c,
        };
        tag = tag.chars().map(like).collect();
    }
    (name, short(&tag))
}

pub(crate) fn whole(v: &Value) -> i64 {
    number(v) as i64
}

/// The clan's company; for one open to all, its leader's.
pub(crate) fn clan_company(k: &Value) -> i64 {
    match whole(&k["company"]) {
        0 => whole(&k["members"][k["leader"].as_str().unwrap_or_default()]["company"]),
        c => c,
    }
}

pub(super) fn members(k: &Value) -> impl Iterator<Item = (&String, &Value)> {
    k["members"].as_object().into_iter().flatten()
}

pub(super) fn size(k: &Value) -> usize {
    k["members"].as_object().map_or(0, Map::len)
}

pub(super) fn mean_level(k: &Value) -> f64 {
    let sum: i64 = members(k)
        .map(|(_, u)| u.get("level").map_or(1, whole))
        .sum();
    sum as f64 / size(k).max(1) as f64
}

/// The clans' records while a bot is at them.
pub struct Office<'a> {
    pub book: &'a mut Book,
    pub cx: &'a Cx<'a>,
    /// The shared asteroids, when the server has them.
    pub yard: Option<Yard<'a>>,
    /// What changed for the players.
    pub notices: Vec<(String, Notice)>,
    pub letters: Vec<Letter>,
}

impl Office<'_> {
    pub(super) fn clan(&self, id: i64) -> &Value {
        self.book.get(id).unwrap_or(&Value::Null)
    }

    pub(super) fn name(&self, id: i64) -> Option<&str> {
        self.book.get(id)?["name"].as_str()
    }

    pub(super) fn edit(&mut self, id: i64, f: impl FnOnce(&mut Value)) {
        if let Some(k) = self.book.get_mut(id) {
            f(k);
        }
    }
}

/// `is_successful`.
fn succeeded(out: &Out) -> bool {
    out.msgs.first().is_some_and(|m| m.1["success"] == true)
}

impl Bot {
    pub(super) fn key(&self) -> String {
        self.name().to_lowercase()
    }

    /// Its save as the clans read a player's.
    pub(crate) fn clan_profile(&self, rank: i64) -> Profile {
        let s = &self.social;
        let d = json!({
            "pilot": {"userId": self.uid(), "userName": self.name(), "factionId": self.company(), "clanId": 0, "clanTag": "",
                      "level": self.level(), "ep": self.k["ep"], "honourPoints": self.k["honor"], "credits": self.credits(),
                      "uridium": self.uridium(), "premium": false, "dailyRank": rank},
            "position": {"mapId": self.map(), "x": 0, "y": 0}, "ships": {}, "drones": [], "items": {}, "ores": [], "clan": null,
            "clan_application_fees": s.fees, "clan_left_at": s.left_clan_at,
        });
        Profile::from_value("bot.json", d)
    }

    fn after_clans(&mut self, p: &Profile, before: i64) {
        let gain = whole(&p.d["pilot"]["credits"]) - before;
        if gain != 0 {
            self.k["credits"] = json!((self.credits() + gain).max(0));
        }
        self.social.fees = p.d["clan_application_fees"].clone();
        self.social.left_clan_at = number(&p.d["clan_left_at"]);
    }
}

impl Crowd {
    /// Everyone of the pack that has signed up, as the clans see them.
    pub fn clan_people(&mut self, now: f64) -> Arc<Vec<Person>> {
        if now - self.people.0 >= PEOPLE_SEC || now < self.people.0 {
            let bots = self.bots.iter().filter(|b| b.registered());
            let all = bots.map(|b| clan::person(&b.clan_profile(self.shown_rank(b.slot))));
            self.people = (now, Arc::new(all.collect()));
        }
        self.people.1.clone()
    }

    fn shown_rank(&self, i: usize) -> i64 {
        self.ranks.get(i).copied().unwrap_or(1)
    }

    /// The records are held while `f` runs.
    pub(crate) fn at_clans(&mut self, now: f64, f: impl FnMut(&mut Crowd, &mut Office)) {
        let people = self.clan_people(now);
        self.at_records(&people, f);
    }

    /// The tags the bots show: a clan's new member has it at once.
    pub(crate) fn wear_tags(&mut self, now: f64) {
        self.at_clans(now, |c, o| {
            let mut tags: HashMap<&str, &str> = HashMap::new();
            for k in o.book.all() {
                let tag = k["tag"].as_str().unwrap_or_default();
                let members = k["members"].as_object().into_iter().flatten();
                tags.extend(members.map(|m| (m.0.as_str(), tag)));
            }
            for b in &mut c.bots {
                let tag = tags.get(b.key().as_str()).copied().unwrap_or_default();
                if b.social.clan_tag != tag {
                    b.social.clan_tag = tag.to_string();
                }
            }
        });
    }

    pub(super) fn at_records(
        &mut self,
        people: &Arc<Vec<Person>>,
        mut f: impl FnMut(&mut Crowd, &mut Office),
    ) {
        let mut society = std::mem::replace(&mut self.society, Box::new(Alone));
        let (mut notices, mut letters) = (Vec::new(), Vec::new());
        society.clans(people, &mut |book, cx, yard| {
            let mut o = Office {
                book,
                cx,
                yard,
                notices: Vec::new(),
                letters: Vec::new(),
            };
            f(self, &mut o);
            notices.append(&mut o.notices);
            letters.append(&mut o.letters);
        });
        society.clans_told(notices);
        for letter in letters {
            society.mail(letter);
        }
        self.society = society;
    }

    /// Its save at the records, then what they made of it.
    fn sit<R>(
        &mut self,
        i: usize,
        o: &mut Office,
        f: impl FnOnce(&mut Profile, &mut Office) -> R,
    ) -> R {
        let b = &self.bots[i];
        let before = b.credits();
        let mut p = b.clan_profile(self.shown_rank(i));
        if let Some(k) = o.book.clan_with(&b.key()) {
            p.d["pilot"]["clanId"] = k["id"].clone();
            p.d["pilot"]["clanTag"] = k["tag"].clone();
        }
        let out = f(&mut p, o);
        self.bots[i].after_clans(&p, before);
        out
    }

    /// `Clan(profile)`: its numbers go into the records.
    fn check_in(&mut self, i: usize, o: &mut Office) {
        self.sit(i, o, |p, o| o.book.bind(p, o.cx.now, o.cx.log));
    }

    /// A request of the clan window -> the answer.
    pub(super) fn clan_ask(
        &mut self,
        i: usize,
        o: &mut Office,
        name: &str,
        f: &Value,
    ) -> Option<Out> {
        let mut out = self.sit(i, o, |p, o| match name {
            "ApplyClanRequest" => {
                o.book.refresh(o.cx);
                Some(o.book.apply(o.cx, p, f, true))
            }
            _ => o.book.handle(o.cx, p, name, f),
        })?;
        self.clan_notices(o, std::mem::take(&mut out.notices));
        Some(out)
    }

    pub(crate) fn clan_does(&mut self, i: usize, o: &mut Office, name: &str, f: &Value) -> bool {
        self.clan_ask(i, o, name, f)
            .is_some_and(|out| succeeded(&out))
    }

    /// The bots' part of what changed; the rest is the players'.
    fn clan_notices(&mut self, o: &mut Office, all: Vec<(String, Notice)>) {
        for (who, n) in all {
            match (self.find(&who), n) {
                (None, n) => o.notices.push((who, n)),
                (Some(i), Notice::Pay { credits, .. }) => {
                    let b = &mut self.bots[i];
                    b.k["credits"] = json!(b.credits() + credits);
                }
                (Some(i), Notice::Joined | Notice::Declined) => {
                    self.sit(i, o, |p, o| o.book.refund_fee(p));
                }
                _ => {}
            }
        }
    }

    /// What the players' requests changed for bots.
    pub(super) fn hear_clans(&mut self, now: f64) {
        let mut news = self.society.clan_news();
        if !news.is_empty() {
            self.at_clans(now, |c, o| c.clan_notices(o, std::mem::take(&mut news)));
        }
    }

    pub(super) fn clan_round(&mut self, i: usize, now: f64) {
        self.at_clans(now, |c, o| c.clan_actions(i, now, o));
    }

    fn clan_actions(&mut self, i: usize, now: f64, o: &mut Office) {
        let me = self.bots[i].key();
        let Some(k) = o.book.clan_with(&me) else {
            let b = &mut self.bots[i];
            b.k["clan"] = Value::Null;
            b.social.clan_tag.clear();
            return self.without_clan(i, now, o);
        };
        let (id, name) = (whole(&k["id"]), k["name"].clone());
        let b = &mut self.bots[i];
        b.social.clan_tag = k["tag"].as_str().unwrap_or_default().to_string();
        if whole(&b.k["clan"]) != id {
            b.k["clan"] = json!(id);
            b.event_at("joined_clan", now, json!({"clan": name}));
        }
        // the tax on what it earned
        let income = std::mem::take(&mut b.clan_income);
        let tax = income * whole(&k["tax"]) / 100;
        if tax > 0 {
            b.k["credits"] = json!((b.credits() - tax).max(0));
            o.book.collect(id, &me, tax, now);
        }
        self.ask_money(i, id, now, o);
        self.check_in(i, o);
        if clan::right(o.clan(id), &me, "hiremember") {
            self.answer_applications(i, id, now, o);
        }
        if self.may("clan_diplomacy") && clan::right(o.clan(id), &me, "diplo_start") {
            self.diplomacy(i, id, now, o);
        }
        self.manage_clan(i, id, now, o);
        let Some(k) = o.book.get(id) else { return };
        let b = &mut self.bots[i];
        if k["leader"] != me.as_str() && b.trait_of("loyalty") < 0.3 && b.r.random() < 0.004 {
            self.clan_does(i, o, "LeaveClanRequest", &json!({}));
            let b = &mut self.bots[i];
            b.k["clan"] = Value::Null;
            b.event_at("left_clan", now, json!({"clan": name}));
        }
    }

    /// Founds one, or applies.
    fn without_clan(&mut self, i: usize, now: f64, o: &mut Office) {
        let b = &self.bots[i];
        let leads =
            b.archetype() == "leader" || b.trait_of("sociability") * b.trait_of("ambition") > 0.5;
        let rich = b.credits() as f64 >= FOUNDING_COST as f64 * 1.3;
        if self.may("clan_found") && leads && b.level() >= 5 && rich && self.room_for_clan(o.book) {
            let b = &mut self.bots[i];
            if b.r.random() < 0.3 {
                return self.found_clan(i, now, o);
            }
        }
        let b = &mut self.bots[i];
        if b.level() < 3 || b.r.random() >= 0.25 * (0.4 + b.trait_of("sociability")) {
            return;
        }
        let Some(id) = b.pick_clan(o.book.all(), now) else {
            return;
        };
        if b.credits() < APPLICATION_FEE * 3 {
            return;
        }
        let k = o.clan(id).clone();
        let text = b.application_text(&k, now);
        self.check_in(i, o);
        let f = json!({"clanId": id, "message": text});
        self.clan_ask(i, o, "ApplyClanRequest", &f);
        self.bots[i].event_at("applied_to_clan", now, json!({"clan": k["name"]}));
    }

    /// One clan of bots for so many pilots.
    fn room_for_clan(&self, book: &Book) -> bool {
        let led = |k: &&Value| k["leader"].as_str().is_some_and(|l| self.find(l).is_some());
        let clans = book.all().iter().filter(led).count();
        let pilots = self.bots.iter().filter(|b| b.registered()).count();
        let each = Some(self.real("bots_per_clan") as usize).filter(|n| *n > 0);
        clans < (pilots / each.unwrap_or(12)).max(1)
    }

    fn found_clan(&mut self, i: usize, now: f64, o: &mut Office) {
        self.check_in(i, o);
        let b = &self.bots[i];
        let p = &b.k["personality"];
        let lang = p["name_lang"].as_str().filter(|l| !l.is_empty());
        let lang = lang.or(p["lang"].as_str()).unwrap_or_default();
        let mut r = Random::from_str_seed(&format!("{}|klan|{}", b.name(), o.book.all().len()));
        let (mut name, mut tag) = Default::default();
        for _ in 0..6 {
            (name, tag) = clan_name(lang, &mut r, &self.clan_tags);
            if Book::valid_tag(&tag) && o.book.taken(&name, &tag, 0).is_none() {
                break;
            }
        }
        let about = if b.trait_of("aggression") > 0.6 {
            "PvP"
        } else {
            "PvE & quests"
        };
        let f = json!({"clanTag": tag, "clanName": name, "clanDescription": about});
        let Some(out) = self.clan_ask(i, o, "FoundClanRequest", &f) else {
            return;
        };
        if succeeded(&out) {
            let b = &mut self.bots[i];
            b.k["clan"] = out.msgs[0].1["clanId"].clone();
            b.social.clan_tag.clone_from(&tag);
            b.event_at("clan_founded", now, json!({"name": name, "tag": tag}));
            b.mood.push(Emotion::Morale, 0.2);
        }
    }

    fn answer_applications(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        for a in list(&o.clan(id)["applications"]).to_vec() {
            // it looks at one after some time, like a pilot
            let Some(seen) = a["_bot_seen"].as_f64() else {
                o.edit(id, |k| {
                    let all = k["applications"].as_array_mut().into_iter().flatten();
                    for x in all.filter(|x| x["id"] == a["id"]) {
                        x["_bot_seen"] = json!(now);
                    }
                });
                continue;
            };
            let b = &mut self.bots[i];
            if now - seen <= b.r.uniform(30.0, 240.0) {
                continue;
            }
            let name = a["name"].as_str().unwrap_or_default();
            let here = o.cx.people.iter().find(|x| x.key == name);
            let level = here.map_or(1, |x| whole(&x.live["level"]));
            let k = o.clan(id);
            let p = 0.55
                + 0.05 * (level as f64 - mean_level(k) + 3.0)
                + 0.6 * b.memory.relation(name, now);
            // As it said in the chat.
            let promised = b.social.word.holds(Promise::Clan, name, now);
            let accept = promised || b.r.random() < p.clamp(0.1, 0.97);
            let (tag, clan) = (k["tag"].clone(), k["name"].clone());
            let request = if accept {
                "ApplyAcceptRequest"
            } else {
                "ApplyDeclineRequest"
            };
            self.clan_ask(i, o, request, &json!({"applyId": a["id"]}));
            let event = if accept {
                "application_accept"
            } else {
                "application_refuse"
            };
            self.bots[i].event_at(event, now, json!({"name": name}));
            if accept && self.find(name).is_none() {
                self.welcome(i, name, &tag, &clan, o);
            }
        }
    }

    /// A mail to a player who joined.
    fn welcome(&mut self, i: usize, to: &str, tag: &Value, clan: &Value, o: &mut Office) {
        let (tag, clan) = (tag.as_str().unwrap_or(""), clan.as_str().unwrap_or(""));
        let b = &mut self.bots[i];
        let text = b.phrase("mail_welcome", &[("clan", clan), ("tag", tag)]);
        let Some(text) = text.filter(|t| t.chars().count() >= 5 && b.may("chat")) else {
            return;
        };
        o.letters.push(Letter {
            kind: USER,
            subject: format!("[{tag}] {clan}").chars().take(50).collect(),
            body: text,
            sender: b.name().to_string(),
            sender_id: b.uid(),
            extra: Map::new(),
            to: vec![to.to_string()],
        });
    }

    // ------------------------------------------------------------ diplomacy
    fn has_players(&self, k: &Value) -> bool {
        members(k).any(|(a, _)| self.find(a).is_none())
    }

    /// Answers the offers, and now and then makes one.
    fn diplomacy(&mut self, i: usize, id: i64, now: f64, o: &mut Office) {
        let k = o.clan(id).clone();
        let requests = list(&k["diplomacy_requests"]);
        let b = &self.bots[i];
        let grudges = b.memory.grudges(-0.3, now);
        let grudges: HashSet<String> = grudges.iter().map(|a| a.to_lowercase()).collect();
        let hated = |c: &Value| members(c).filter(|(a, _)| grudges.contains(*a)).count() as f64;
        let (sociable, aggressive) = (b.trait_of("sociability"), b.trait_of("aggression"));
        if let Some(r) = requests.iter().find(|r| whole(&r["to"]) == id)
            && self.bots[i].r.random() < 0.35
        {
            let Some(c) = o.book.get(whole(&r["from_clan"])).cloned() else {
                return;
            };
            let (known, enemy, kind) = (self.bots[i].bond(&c, now).0, hated(&c), whole(&r["type"]));
            let accept = if kind == 0 {
                self.bots[i].r.random() < 0.25 + 0.5 * (1.0 - aggressive) - 0.1 * enemy
            } else {
                // from another company too, when it is a player's clan it thinks well of
                let enough = if kind == ALLIANCE { 0.2 } else { 0.0 };
                let near =
                    clan_company(&c) == clan_company(&k) || self.has_players(&c) && known >= enough;
                let truce = if kind == TRUCE { 0.2 } else { 0.0 };
                near && enemy == 0.0
                    && self.bots[i].r.random() < 0.3 + 0.5 * sociable + truce + 0.4 * known.max(0.0)
            };
            let status = if accept { "allow" } else { "deny" };
            let f = json!({"diploId": r["id"], "status": status});
            self.clan_ask(i, o, "ClanEditDiploOfferRequest", &f);
            let e = json!({"form": kind, "clan": c["name"], "tag": c["tag"], "accept": accept, "incoming": true});
            return self.bots[i].event_at("diplomacy", now, e);
        }
        let others = || o.book.all().iter().filter(|c| whole(&c["id"]) != id);
        let reason = others().any(|c| self.has_players(c) && self.bots[i].bond(c, now).2);
        if self.bots[i].r.random() > if reason { 0.03 } else { 0.015 } {
            return;
        }
        let existing = list(&k["diplomacy"]);
        let both = |r: &Value| [whole(&r["to"]), whole(&r["from_clan"])];
        let pending: HashSet<i64> = requests.iter().flat_map(both).collect();
        let wars: Vec<&Value> = existing
            .iter()
            .filter(|d| whole(&d["type"]) == WAR)
            .collect();
        // a long war: peace
        for d in &wars {
            let chance = 0.15 * (1.2 - aggressive);
            if !pending.contains(&whole(&d["clan"])) && self.bots[i].r.random() < chance {
                let f = json!({"diploClanID": d["clan"], "diploForm": 0, "desc": "gg, peace?"});
                self.clan_ask(i, o, "ClanNewDiplomacyRequest", &f);
                let e = json!({"form": 0, "clan": d["name"], "incoming": false});
                return self.bots[i].event_at("diplomacy", now, e);
            }
        }
        let company = Some(clan_company(&k)).filter(|c| *c != 0);
        let company = company.unwrap_or(self.bots[i].company());
        let few = wars.len() < 2;
        let mut ideas: Vec<(f64, i64, i64)> = Vec::new();
        for c in o.book.all() {
            let other = whole(&c["id"]);
            let known = existing.iter().any(|d| whole(&d["clan"]) == other);
            if other == id || known || pending.contains(&other) || size(c) == 0 {
                continue;
            }
            let last = number(&self.bots[i].k["last_diplo"][other.to_string()]);
            if now - last < OFFER_SEC {
                continue;
            }
            let theirs = clan_company(c);
            if self.has_players(c) {
                // whatever its size, how it thinks of its members decides
                let b = &mut self.bots[i];
                let (bond, grudge, _) = b.bond(c, now);
                let angry = grudge > 0.0 || bond <= -0.3;
                if angry && theirs != company && theirs != 0 && aggressive > 0.4 && few {
                    ideas.push((0.8 + 0.3 * aggressive + 0.25 * grudge.min(3.0), WAR, other));
                } else if bond >= 0.2 && (theirs == company || bond >= 0.25) {
                    let kind = if sociable > 0.5 || bond >= 0.5 {
                        ALLIANCE
                    } else {
                        TRUCE
                    };
                    ideas.push((0.7 + 0.5 * bond + b.r.uniform(0.0, 0.2), kind, other));
                } else if theirs == company && bond > -0.3 {
                    let kind = if sociable > 0.6 { ALLIANCE } else { TRUCE };
                    ideas.push((0.4 * sociable + 0.4 + b.r.uniform(0.0, 0.3), kind, other));
                }
                continue;
            }
            let (ours, them) = (size(&k) as f64, size(c) as f64);
            let alike = 1.0 - ((them - ours).abs() / ours.max(5.0)).min(1.0);
            let r = &mut self.bots[i].r;
            if theirs == company {
                let kind = if sociable > 0.5 { ALLIANCE } else { TRUCE };
                ideas.push((
                    0.4 * sociable + 0.3 * alike + r.uniform(0.0, 0.3),
                    kind,
                    other,
                ));
                let grudge = hated(c);
                if aggressive > 0.5 && few && (grudge > 0.0 || r.random() < SAME_COMPANY_WAR) {
                    let worth = 0.35 * aggressive + 0.2 * alike + 0.25 * grudge.min(3.0);
                    ideas.push((worth + r.uniform(0.0, 0.3), WAR, other));
                }
            } else if theirs != 0 && aggressive > 0.55 && few {
                let worth = 0.4 * aggressive + 0.3 * alike + 0.25 * hated(c).min(3.0);
                ideas.push((worth + r.uniform(0.0, 0.3), WAR, other));
            }
        }
        let Some((_, kind, other)) = best_by(ideas, |x| x.0).filter(|x| x.0 >= 0.55) else {
            return;
        };
        let treasury = whole(&k["treasury"]);
        if kind == WAR && treasury < WAR_COST {
            // the leader pays what is missing
            let missing = WAR_COST - treasury;
            let b = &mut self.bots[i];
            if (b.credits() as f64) < missing as f64 * 1.5 {
                return;
            }
            b.earn(Gain {
                credits: -missing as f64,
                ..Gain::default()
            });
            o.edit(id, |k| {
                k["treasury"] = json!(whole(&k["treasury"]) + missing)
            });
            self.clan_changed(i, id, o);
        }
        let text = match kind {
            ALLIANCE => "alliance?",
            TRUCE => "nap?",
            _ => "see you in space",
        };
        let f = json!({"diploClanID": other, "diploForm": kind, "desc": text});
        if self.clan_does(i, o, "ClanNewDiplomacyRequest", &f) {
            let c = o.clan(other);
            let e = json!({"form": kind, "clan": c["name"], "tag": c["tag"], "incoming": false});
            let b = &mut self.bots[i];
            b.k["last_diplo"][other.to_string()] = json!(now);
            b.event_at("diplomacy", now, e);
        }
    }

    /// `clan.changed`: something was written in the record itself.
    pub(super) fn clan_changed(&mut self, i: usize, id: i64, o: &mut Office) {
        let mut out = Out::default();
        self.sit(i, o, |p, o| o.book.changed(id, false, p, &mut out));
        self.clan_notices(o, out.notices);
    }
}

impl Bot {
    /// What it thinks of a clan: its best (or worst) relationship there, how many members it holds something against, and whether that is a reason to
    /// deal with them.
    fn bond(&self, c: &Value, now: f64) -> (f64, f64, bool) {
        let known = members(c).filter(|(a, _)| self.memory.0.contains_key(*a));
        let known: Vec<f64> = known.map(|(a, _)| self.memory.relation(a, now)).collect();
        let grudges = self.memory.grudges(-0.3, now);
        let grudges: HashSet<String> = grudges.iter().map(|a| a.to_lowercase()).collect();
        let hated = members(c).filter(|(a, _)| grudges.contains(*a)).count();
        let best = known.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let worst = known.iter().copied().fold(f64::INFINITY, f64::min);
        let bond = if best >= 0.2 {
            best
        } else if worst <= -0.3 {
            worst
        } else {
            0.0
        };
        (bond, hated as f64, bond.abs() >= 0.2 || hated > 0)
    }

    /// The member it likes most.
    fn friend_in(&self, c: &Value, now: f64) -> (Option<String>, f64) {
        let mut best: (Option<String>, f64) = (None, 0.0);
        for (a, e) in &self.memory.0 {
            let known = self.memory.relation(a, now);
            if c["members"].get(a).is_some() && known >= best.1.max(0.2) {
                best = (Some(e["name"].as_str().unwrap_or(a).to_string()), known);
            }
        }
        best
    }

    /// The clan that suits it: company, level, temper, size and friends; none while it waits for an answer.
    fn pick_clan(&mut self, clans: &[Value], now: f64) -> Option<i64> {
        let me = self.key();
        let is_me = |x: &Value| x.as_str().is_some_and(|n| n.to_lowercase() == me);
        let mut all = Vec::new();
        for c in clans {
            if list(&c["applications"]).iter().any(|x| is_me(&x["name"])) {
                return None;
            }
            let company = whole(&c["company"]);
            if company != 0 && company != self.company() || list(&c["rejected"]).iter().any(is_me) {
                continue;
            }
            let about = c["description"].as_str().unwrap_or_default().to_lowercase();
            let suits = about.contains("pvp") == (self.trait_of("aggression") > 0.6);
            let mut worth = 1.0 - (mean_level(c) - self.level() as f64).abs() / 12.0;
            worth += if suits { 0.3 } else { 0.0 };
            worth += (size(c) as f64 / 30.0).min(0.3);
            worth += 2.0 * self.friend_in(c, now).1;
            all.push((worth + self.r.uniform(-0.2, 0.2), whole(&c["id"])));
        }
        best_by(all, |x| x.0).map(|x| x.1)
    }

    fn application_text(&mut self, c: &Value, now: f64) -> String {
        let (friend, _) = self.friend_in(c, now);
        let pvp = self.trait_of("aggression") > 0.6;
        let style = if pvp { "pvp" } else { "pve" };
        let state = match &friend {
            Some(n) if self.memory.count(n, "helped_me") + self.memory.count(n, "friend") > 0 => {
                "clan_apply_friend"
            }
            Some(_) => "clan_apply_group",
            None if pvp => "clan_apply_pvp",
            None => "clan_apply_pve",
        };
        let level = self.level().to_string();
        let fields = [
            ("name", friend.as_deref().unwrap_or_default()),
            ("clan", c["name"].as_str().unwrap_or_default()),
            ("lv", &level),
            ("style", style),
        ];
        let text = self.phrase(state, &fields).filter(|t| !t.is_empty());
        text.unwrap_or_else(|| format!("lvl {level}, {style}"))
    }

    pub fn clan(&self) -> i64 {
        self.int("clan")
    }

    pub fn clan_tag(&self) -> &str {
        &self.social.clan_tag
    }

    pub(crate) fn has_clan(&self) -> bool {
        truthy(&self.k["clan"])
    }
}
