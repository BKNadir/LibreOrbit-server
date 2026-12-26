//! Orders written in the chat: a player's to the bots of their group (`bot/group_orders.py`), a clan mate's to those of the clan
//! (`bot/clan_orders.py`).

use super::alike::closest;
use super::dialog::{Voice, ranked};
use super::intent::map_in;
use super::text::{dotless, loose};
use crate::bot::Bot;
use crate::catalog::Catalog;
use crate::crowd::Crowd;
use crate::gear::list;
use crate::goals::Goal;
use crate::personality::Emotion;
use crate::society::clans::whole;
use crate::society::{Channel, Line, Order, Person, Task};
use lo_save::truthy;
use regex::Regex;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::LazyLock;

const FOCUS_SEC: f64 = 7200.0;
const GO_SEC: f64 = 1800.0;
const BASE_SEC: f64 = 3600.0;

macro_rules! rx {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| loose($pattern));
    };
}

rx!(
    G_STOP,
    r"\b(stop|dismissed|at ease|free now|you('?re| are) free|do (your|ur) (own )?thing|go solo|play solo|you can go|cancel|nevermind|never mind|serbest|b[ıi]rak[ıi]n|da[ğg][ıi]l[ıi]n|iptal)\b"
);
rx!(G_GO_ON, r"\b(don'?t|dont|never)\s+stop\b");
rx!(
    G_FOLLOW,
    r"\b(follow( me)?|stay (with|near|close to) me|stick (with|to) me|on me|with me|come( here| to me| with me)?|regroup|rally|beni takip\w*|takip edin|yan[ıi]ma gel\w*|gelin)\b"
);
rx!(
    G_FARM,
    r"\b(farm(ing)?|grind(ing)?|kill(ing)?|hunt(ing)?|camp(ing)?|shoot(ing)?|clear(ing)?|let'?s|lets|we('?re| are)|go(ing)?( to)?|head(ing)? to|move to|kas(al[ıi]m|ıyoruz|iyoruz)?|kesel[ıi]m|avlayal[ıi]m)\b"
);
rx!(G_FARM_ONLY, r"\b(farm|grind)\w*\b");

rx!(
    NUMBER,
    r"\b(\d{1,2}|one|two|three|four|five|bir|iki|üç|uc|dört|dort|beş|bes)\s+(of\s+)?(you|u|ya|guys|kişi\w*|kisi\w*|tane\w*|biriniz|kişiniz)\b"
);
rx!(
    STOP,
    r"\b(stop|dismissed|as you were|at ease|carry on|free now|cancel|nevermind|serbest|bırakın|birakin|dağılın|dagilin|iptal)\b"
);
rx!(
    COME,
    r"\b(come (to me|here|back|help)|help me|regroup|recall|rally|back to me|to me|bana gel\w*|yan[ıi]ma gel\w*|gelin|toplan\w*|yard[ıi]m edin)\b"
);
rx!(
    DEFEND,
    r"\b(defend|protect|guard|hold|savun\w*|koru\w*|go to|go|head to|move to|git\w*|gidin|gelin)\b"
);
rx!(
    BASE,
    r"\b(base|cbs|station|battle ?station|[üu]s(s[üu]m[üu]z|[üu]m[üu]z|s[üu])?|istasyon\w*)\b"
);
rx!(EVERYONE, r"\b(everyone|all|herkes|hepiniz)\b");
rx!(
    FOCUS_WORD,
    r"\b(focus|everyone|all|go|let'?s|herkes|hepiniz|odaklan\w*|yap[ıi]n|gidin)\b"
);
rx!(
    SHIP_VERB,
    r"\b(use|fly|switch|ride|change to|kullan\w*|u[çc]un|ge[çc]in|binin)\b"
);
rx!(
    BUY,
    r"\b(get|buy|equip|grab|save (up )?for|al[ıi]n|alsın|biriktir\w*|tak[ıi]n)\b"
);
rx!(
    CLAN_FOCUS,
    r"\b(focus|prioriti[sz]e|target|go for|[öo]ncelik\w*|odaklan\w*|hedef al\w*)\b"
);
rx!(
    CLAN_AFTER,
    r"\b(over|instead of|rather than|before|not|then|yerine|ya[çc]|ama)\b"
);
rx!(
    HUNT_EN,
    r"\b(?:hunt|kill|get|find|destroy|attack|chase|murder|take out|go after)\s+(?:down\s+)?(?:the\s+)?(?:player\s+)?([\w.\-]{2,20})"
);
rx!(
    HUNT_EN_PERSON,
    r"\b([\w.\-]{2,20})\s+(?:just\s+)?(?:destroyed|killed|shot|ganked|attacked|blew up|murdered|got)\s+me\b"
);
rx!(
    HUNT_TR,
    r"([\w.\-]{2,20}?)(?:['’][a-zçğıöşü]*)?\s+(?:avla\w*|bulun|bul|öldür\w*|oldur\w*|yakalay\w*|gebert\w*|vurun)\b"
);
rx!(
    HUNT_TR_PERSON,
    r"([\w.\-]{2,20}?)\s+beni\s+(?:öldürdü|oldurdu|vurdu|patlattı|patlatti)\b"
);
rx!(
    HUNT_PERSON_VERB,
    r"\b(destroyed|killed|shot|ganked|attacked|blew up|murdered)\s+me\b|\bbeni\s+(öldürdü|oldurdu|vurdu|patlatt[ıi])"
);
rx!(
    HUNT_VERB,
    r"\b(hunt|kill|get|find|destroy|chase|avla\w*|bulun|bul|öldür\w*|oldur\w*)\b"
);

static FOCUS: LazyLock<[(&str, Regex); 6]> = LazyLock::new(|| {
    [
        (
            "gate",
            loose(
                r"\b(gates?|gg|galaxy gates?|kap[ıi]\w*|alpha|beta|gamma|delta|epsilon|zeta|kappa|lambda|kuiper|hades)\b",
            ),
        ),
        ("quest", loose(r"\b(quests?|missions?|g[öo]rev\w*)\b")),
        (
            "pvp",
            loose(r"\b(pvp|hunt\w*|enem(y|ies)|kill (players|enemies)|d[üu][şs]man\w*|avla\w*)\b"),
        ),
        (
            "selling",
            loose(r"\b(sell\w*|ore|cargo|cevher\w*|kargo\w*)\b"),
        ),
        ("mod", loose(r"\b(events?|etkinli\w*)\b")),
        (
            "grinding",
            loose(
                r"\b(farm\w*|grind\w*|npcs?|aliens?|uzayl[ıi]\w*|kas[ıi]n|kas[ıi]l\w*|kasma\w*)\b",
            ),
        ),
    ]
});
static LAYOUT: LazyLock<[(&str, Regex); 3]> = LazyLock::new(|| {
    [
        (
            "shield",
            loose(r"\b(full|all|max)\s*(shields?|shd|kalkan)|\b(tam|full)\s*kalkan"),
        ),
        (
            "speed",
            loose(r"\b(full|all|max)\s*(speed|spd|h[ıi]z)|\b(tam|full)\s*h[ıi]z"),
        ),
        (
            "baseline",
            loose(r"\b(balanced|half|hybrid|dengeli|yar[ıi] yar[ıi]ya)\b"),
        ),
    ]
});

const NOT_NAMES: &[&str] = &[
    "enemies",
    "enemy",
    "players",
    "player",
    "aliens",
    "alien",
    "npcs",
    "npc",
    "them",
    "him",
    "her",
    "it",
    "the",
    "all",
    "everyone",
    "anyone",
    "someone",
    "somebody",
    "us",
    "you",
    "me",
    "my",
    "our",
    "some",
    "any",
    "those",
    "these",
    "that",
    "this",
    "down",
    "pvp",
    "pve",
    "more",
    "on",
    "in",
    "at",
    "to",
    "out",
    "ready",
    "up",
    "a",
    "an",
    "one",
    "ones",
    "now",
    "there",
    "here",
    "lf-3",
    "beni",
    "onu",
    "onlari",
    "hepsini",
    "herkesi",
    "dusmanlari",
    "düşmanları",
    "bir",
    "bunu",
    "şunu",
    "sunu",
    "bu",
    "o",
    "şu",
    "su",
];

fn number_word(w: &str) -> Option<usize> {
    if let Ok(n) = w.parse() {
        return Some(n);
    }
    Some(match dotless(&w.to_lowercase()).as_str() {
        "one" | "bir" => 1,
        "two" | "iki" => 2,
        "three" | "üç" | "uc" => 3,
        "four" | "dört" | "dort" => 4,
        "five" | "beş" | "bes" => 5,
        _ => return None,
    })
}

// ------------------------------------------------------------ the aliens' names
/// "..::{ Boss Kristallon }::.." -> "boss kristallon".
fn clean(name: &str) -> String {
    let kept = |c: char| if c.is_ascii_alphanumeric() { c } else { ' ' };
    let spaced: String = name.to_lowercase().chars().map(kept).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The name of every alien that lives on a map or belongs to no event, with its types.
pub struct AlienNames(Vec<(String, Vec<String>)>);

impl AlienNames {
    pub fn load(npc: &Value) -> AlienNames {
        let maps = npc["maps"].as_object().into_iter().flatten();
        let rows = maps.flat_map(|(_, m)| list(&m["npc"]));
        let living: BTreeSet<&str> = rows.filter_map(|x| x["tip"].as_str()).collect();
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for (key, t) in npc["types"].as_object().into_iter().flatten() {
            let name = clean(t["name"].as_str().unwrap_or_default());
            let elsewhere = key.starts_with("event_") && !living.contains(key.as_str());
            if truthy(&t["friendly"]) || name.len() < 4 || elsewhere {
                continue;
            }
            match out.iter_mut().find(|x| x.0 == name) {
                Some(x) => x.1.push(key.clone()),
                None => out.push((name, vec![key.clone()])),
            }
        }
        AlienNames(out)
    }

    fn types(&self, name: &str) -> Option<&Vec<String>> {
        self.0.iter().find(|x| x.0 == name).map(|x| &x.1)
    }

    /// The types of these names, small mistakes allowed; those of the map alone if there are any.
    fn resolve(&self, names: &[String], c: &Catalog, map: Option<i64>) -> Vec<String> {
        static S: LazyLock<Regex> = LazyLock::new(|| loose(r"s\b"));
        static ES: LazyLock<Regex> = LazyLock::new(|| loose(r"es\b"));
        let mut out: Vec<String> = Vec::new();
        for n in names.iter().map(|n| clean(n)).filter(|n| !n.is_empty()) {
            let near = || closest(&n, self.0.iter().map(|x| x.0.as_str()), 0.82);
            let found = self
                .types(&n)
                .or_else(|| self.types(&S.replace_all(&n, "")))
                .or_else(|| self.types(&ES.replace_all(&n, "")))
                .or_else(|| self.types(near()?));
            let Some(found) = found else { continue };
            let lives = |t: &&String| map.is_some_and(|m| c.lives_on(t, m));
            let here: Vec<&String> = found.iter().filter(lives).collect();
            let kept = if here.is_empty() {
                found.iter().collect()
            } else {
                here
            };
            for t in kept {
                if !out.contains(t) {
                    out.push(t.clone());
                }
            }
        }
        out
    }

    /// The aliens named in a line, the longest names first.
    pub fn find(&self, text: &str, c: &Catalog, map: Option<i64>) -> Vec<String> {
        let mut s = format!(" {} ", clean(text));
        let mut names: Vec<&String> = self.0.iter().map(|x| &x.0).collect();
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        let mut found = Vec::new();
        for n in names {
            let one = |end: &str| {
                let word = format!(" {n}{end} ");
                s.find(&word).map(|at| (at, word.len()))
            };
            let hits = one("s").into_iter().chain(one(""));
            if let Some((at, len)) = hits.min() {
                found.push(n.clone());
                s = format!("{} {}", &s[..at], &s[at + len..]);
            }
        }
        self.resolve(&found, c, map)
    }
}

/// What a line in the group's chat orders; `here`: where the player is.
pub fn group_order(text: &str, c: &Catalog, here: Option<i64>) -> Option<Order> {
    let s = text.trim();
    // "where are you?" is no order.
    if s.is_empty() || s.ends_with('?') {
        return None;
    }
    let map = map_in(s).and_then(|m| c.links.named(&m));
    let map = map.filter(|m| crate::catalog::roamed(*m));
    let low = &dotless(s);
    let order = |task| Order {
        task,
        ..Order::default()
    };
    if G_STOP.is_match(low) && !G_GO_ON.is_match(low) {
        return Some(order(Task::Free));
    }
    let aliens = c.alien_names.find(s, c, map.or(here));
    let verb = G_FARM.is_match(low) || G_FOLLOW.is_match(low);
    let short = s.split_whitespace().count() <= 3;
    // "that kristallon almost killed me" is no order.
    if !aliens.is_empty() && (verb || map.is_some() || short) || map.is_some() && verb {
        return Some(Order {
            map,
            aliens,
            ..order(Task::Farm)
        });
    }
    if G_FOLLOW.is_match(low) {
        return Some(order(Task::Follow));
    }
    G_FARM_ONLY.is_match(low).then(|| order(Task::Farm))
}

// ------------------------------------------------------------ the clan's orders
#[derive(Clone, Debug, PartialEq)]
pub enum ClanTask {
    Halt,
    Layout(&'static str),
    Buy(String),
    Ship(String),
    FocusClan(i64),
    Hunt(String),
    Base,
    Come,
    Go(String),
    Focus(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClanOrder {
    pub task: ClanTask,
    /// "Three of you".
    pub count: Option<usize>,
}

/// The one a hunt is about, if somebody has that name; `names`: the pilots online, for names with signs.
fn hunted(s: &str, known: impl Fn(&str) -> bool, names: &[String]) -> Option<String> {
    let low = &dotless(s);
    // As it was written, with its own letters.
    let written = |m: regex::Match| {
        let from = low[..m.start()].chars().count();
        let len = m.as_str().chars().count();
        s.chars().skip(from).take(len).collect::<String>()
    };
    let mut found: Vec<String> = Vec::new();
    for rx in [&*HUNT_EN, &*HUNT_TR] {
        found.extend(rx.captures_iter(low).filter_map(|c| c.get(1)).map(written));
    }
    let verb = HUNT_VERB.is_match(low);
    if verb {
        for rx in [&*HUNT_EN_PERSON, &*HUNT_TR_PERSON] {
            found.extend(rx.captures(low).and_then(|c| c.get(1)).map(written));
        }
    }
    let usual = |a: &&String| {
        let is_map = map_in(a).is_some_and(|m| m.len() == a.len());
        !NOT_NAMES.contains(&a.to_lowercase().as_str()) && !is_map && known(a)
    };
    if let Some(a) = found.iter().find(usual) {
        return Some(a.clone());
    }
    if !verb && !HUNT_PERSON_VERB.is_match(low) {
        return None;
    }
    let lower = s.to_lowercase();
    let mut all: Vec<&String> = names
        .iter()
        .filter(|n| n.trim().chars().count() >= 3)
        .collect();
    all.sort_by_key(|n| std::cmp::Reverse(n.chars().count()));
    let alone = |n: &&&String| {
        let n = n.to_lowercase();
        lower.find(&n).is_some_and(|at| {
            let before = lower[..at].chars().next_back();
            let after = lower[at + n.len()..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        })
    };
    all.iter().find(alone).map(|n| n.to_string())
}

/// The clan named first; for "X over Y", X.
fn clan_named(s: &str, clans: &[(i64, String, String)]) -> Option<i64> {
    let low = dotless(s);
    let after = CLAN_AFTER
        .find(&low)
        .filter(|m| low[..m.start()].chars().count() > 2);
    let s = &low[..after.map_or(low.len(), |m| m.start())];
    let mut best: Option<(usize, i64)> = None;
    for (id, tag, name) in clans {
        let mut all = vec![format!(r"\[\s*{}\s*\]", regex::escape(tag))];
        let long = [tag, name].into_iter().filter(|n| n.chars().count() >= 3);
        all.extend(long.map(|n| format!(r"(?:^|\W)({})(?:\W|$)", regex::escape(n))));
        for rx in all {
            let hit = loose(&rx).captures(s);
            let at = hit.and_then(|c| c.get(1).or(c.get(0))).map(|m| m.start());
            if let Some(at) = at.filter(|at| best.is_none_or(|b| *at < b.0)) {
                best = Some((at, *id));
            }
        }
    }
    best.map(|b| b.1)
}

/// The item named by its short name: "lf-3", "iris", "goliath".
fn item_named(text: &str, c: &Catalog) -> Option<String> {
    let mut all: Vec<(String, &str)> = Vec::new();
    let e = &c.items;
    for group in ["lasers", "shield_generators", "speed_generators", "drones"] {
        for loot in e[group].as_object().into_iter().flatten().map(|x| x.0) {
            let short = loot.rsplit('_').next().unwrap_or(loot).to_lowercase();
            if !all.iter().any(|x| x.0 == short) {
                all.push((short, loot));
            }
        }
    }
    for (loot, _) in c.ships() {
        let short = loot.trim_start_matches("ship_").to_lowercase();
        if !all.iter().any(|x| x.0 == short) {
            all.push((short, loot));
        }
    }
    all.sort_by_key(|x| std::cmp::Reverse(x.0.len()));
    let low = dotless(text).to_lowercase();
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    // The leftmost, then the longest.
    let mut best: Option<(usize, &str)> = None;
    for (short, loot) in &all {
        let short = dotless(short);
        for (at, _) in low.match_indices(&short) {
            let before = low[..at].chars().next_back();
            let after = low[at + short.len()..].chars().next();
            if !before.is_some_and(part) && !after.is_some_and(part) {
                if best.is_none_or(|b| at < b.0) {
                    best = Some((at, loot));
                }
                break;
            }
        }
    }
    best.map(|b| b.1.to_string())
}

/// What a clan mate's line orders; `clans`: the others' ids, tags and names.
pub fn clan_order(
    text: &str,
    c: &Catalog,
    clans: &[(i64, String, String)],
    known: impl Fn(&str) -> bool,
    names: &[String],
) -> Option<ClanOrder> {
    if text.trim_end().ends_with('?') {
        return None;
    }
    let low = &dotless(text);
    let count = NUMBER.captures(low).and_then(|m| number_word(&m[1]));
    let count = count.filter(|n| *n > 0);
    let order = |task| Some(ClanOrder { task, count });
    let map = map_in(text);
    if STOP.is_match(low) {
        return order(ClanTask::Halt);
    }
    if let Some((name, _)) = LAYOUT.iter().find(|l| l.1.is_match(low)) {
        return order(ClanTask::Layout(name));
    }
    // "nice goliath" is no order.
    if BUY.is_match(low) || SHIP_VERB.is_match(low) {
        match item_named(text, c) {
            Some(ship) if ship.starts_with("ship_") => return order(ClanTask::Ship(ship)),
            Some(item) => return order(ClanTask::Buy(item)),
            None => {}
        }
    }
    if CLAN_FOCUS.is_match(low)
        && let Some(id) = clan_named(text, clans)
    {
        return order(ClanTask::FocusClan(id));
    }
    if let Some(name) = hunted(text, known, names) {
        return order(ClanTask::Hunt(name));
    }
    let (goes, comes) = (DEFEND.is_match(low), COME.is_match(low));
    match map {
        None if goes && BASE.is_match(low) => return order(ClanTask::Base),
        None if comes => return order(ClanTask::Come),
        Some(map) if goes || comes || EVERYONE.is_match(low) => return order(ClanTask::Go(map)),
        _ => {}
    }
    if !FOCUS_WORD.is_match(low) {
        return None;
    }
    let (goal, _) = FOCUS.iter().find(|f| f.1.is_match(low))?;
    order(ClanTask::Focus(goal))
}

type Reply = (&'static str, Vec<(&'static str, String)>);

fn plain(state: &'static str) -> Reply {
    (state, Vec::new())
}

impl Crowd {
    /// A player's line in the group's chat -> was it an order?
    pub(super) fn group_order(&mut self, text: &str, who: &Voice, now: f64) -> bool {
        let on = self.settings.get("group_orders").is_none_or(truthy) && self.may("group");
        if !on || who.name.is_empty() || self.find(&who.name).is_some() {
            return false;
        }
        let Some(player) = self.society.person_named(&who.name) else {
            return false;
        };
        let Some(squad) = self.society.squad(player.uid) else {
            return false;
        };
        let here = |b: &Bot| b.online && squad.members.contains(&b.uid());
        if !self.bots.iter().any(here) {
            return false;
        }
        let catalog = self.pack.catalog.clone();
        let Some(mut order) = group_order(text, &catalog, Some(player.map)) else {
            return false;
        };
        order.by = Some(who.name.clone());
        self.give_order(&squad, order, now);
        true
    }

    /// Somebody the clan can hunt: a bot or a player -> name, company, map if online, clan, is a player.
    fn quarry(&self, name: &str) -> Option<Person> {
        let bot = self.find(name).map(|i| self.bots[i].person());
        bot.or_else(|| self.society.person_named(name))
    }

    /// A line in the clan's chat, or a whisper to a bot of the clan -> was it an order?
    pub(super) fn clan_order(
        &mut self,
        channel: Channel,
        text: &str,
        who: &Voice,
        all: &[usize],
        now: f64,
    ) -> bool {
        if !self.may("clan_order") || self.find(&who.name).is_some() {
            return false;
        }
        let Some(player) = self.society.person_named(&who.name) else {
            return false;
        };
        let Some(k) = self.clan_with(&who.name) else {
            return false;
        };
        let id = whole(&k["id"]);
        let known = self.bots.iter().filter(|b| b.registered());
        let mut names: Vec<String> = known.map(|b| b.name().to_string()).collect();
        names.extend(self.society.players().into_iter().map(|p| p.name));
        let clans = self.other_clans(id);
        let catalog = self.pack.catalog.clone();
        let known = |n: &str| self.quarry(n).is_some();
        let Some(order) = clan_order(text, &catalog, &clans, known, &names) else {
            return false;
        };
        let mut mates = all.to_vec();
        mates.retain(|i| {
            let b = &self.bots[*i];
            b.int("clan") == id && b.online && b.dead_until <= now
        });
        if mates.is_empty() {
            return false;
        }
        let leads = k["leader"] == who.name.to_lowercase().as_str();
        let name = player.name.clone();
        let mates = ranked(&mates, |i| {
            let b = &mut self.bots[i];
            (b.trait_of("loyalty") + b.memory.relation(&name, now)) * b.r.uniform(0.8, 1.2)
        });
        let whisper = channel == Channel::Whisper;
        let mut obeyed = 0;
        for (n, i) in mates.into_iter().enumerate() {
            if order.count.is_some_and(|c| obeyed >= c) {
                break;
            }
            let (state, fields) =
                if order.task == ClanTask::Halt || self.obeys_mate(i, &name, leads, now) {
                    let done = self.obey_clan(i, &order.task, &player, &k, now);
                    obeyed += usize::from(!matches!(done.0, "cant_come" | "duel_same"));
                    done
                } else {
                    plain("order_refuse")
                };
            // Only the first ones write, and those who come.
            if n < 4 || state == "coming" {
                let b = &mut self.bots[i];
                let fields: Vec<(&str, &str)> =
                    fields.iter().map(|f| (f.0, f.1.as_str())).collect();
                let line = b.phrase(state, &fields).unwrap_or_default();
                let at = now + b.r.uniform(0.5, 3.0) * (n + 1) as f64;
                self.write(Line {
                    to: whisper.then(|| who.name.clone()),
                    priority: true,
                    ..Line::new(i, channel, line, at)
                });
            }
        }
        true
    }

    fn other_clans(&mut self, own: i64) -> Vec<(i64, String, String)> {
        let mut out = Vec::new();
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        self.at_clans(self.now, |_, o| {
            let all = o.book.all().iter();
            let rows = all.map(|c| (whole(&c["id"]), text(&c["tag"]), text(&c["name"])));
            out = rows.filter(|c| c.0 != own).collect();
        });
        out
    }

    fn obeys_mate(&mut self, i: usize, name: &str, leads: bool, now: f64) -> bool {
        let b = &mut self.bots[i];
        let p = 0.45
            + 0.4 * b.trait_of("loyalty")
            + 0.4 * b.memory.relation(name, now)
            + if leads { 0.15 } else { 0.0 }
            - 0.25 * b.mood.get(Emotion::Fatigue);
        b.r.random() < p
    }

    /// May it be sent after pilots at all?
    fn hunts(&self, i: usize) -> bool {
        let level = match self.whole("pvp_level") {
            0 => 1,
            n => n,
        };
        self.may("pvp") && self.bots[i].level() >= level
    }

    /// One bot carries out the order -> what it says.
    fn obey_clan(
        &mut self,
        i: usize,
        task: &ClanTask,
        player: &Person,
        clan: &Value,
        now: f64,
    ) -> Reply {
        let done = plain("order_done");
        let name = player.name.as_str();
        let b = &mut self.bots[i];
        match task {
            ClanTask::Halt => {
                b.k["intent"] = Value::Null;
                if let Some(k) = b.k.as_object_mut() {
                    for what in ["order", "hunt_order", "clan_focus"] {
                        k.remove(what);
                    }
                }
                b.next_decision = now;
                done
            }
            ClanTask::Layout(what) => {
                b.k["structure"] = json!(what);
                b.loadout_changed();
                done
            }
            ClanTask::Buy(item) | ClanTask::Ship(item) => {
                if b.gear()["ship"] == item.as_str() {
                    return done;
                }
                b.k["savings"] = json!(item);
                b.candidates = None;
                let ship = matches!(task, ClanTask::Ship(_));
                if ship {
                    let family = item.trim_start_matches("ship_").split('-').next();
                    b.k["personality"]["taste"] = json!(family);
                }
                let kind = if ship { "ship" } else { "al" };
                b.k["order"] = json!({"type": kind, "item": item, "who": name, "t": now});
                done
            }
            ClanTask::Focus(goal) => {
                b.force(goal, 1.3, FOCUS_SEC, json!({}), now);
                b.k["order"] = json!({"type": "focus", "target": goal, "who": name, "t": now});
                done
            }
            ClanTask::Hunt(who) => {
                let refuse = plain("order_refuse");
                let Some(t) = self.quarry(who) else {
                    return refuse;
                };
                let b = &self.bots[i];
                let low = t.name.to_lowercase();
                if low == name.to_lowercase() || low == b.name().to_lowercase() {
                    return refuse;
                }
                if t.company == b.company() {
                    return plain("duel_same");
                }
                let is_player = self.find(&t.name).is_none();
                if b.in_clan() && t.clan == b.int("clan")
                    || !self.hunts(i)
                    || is_player && !self.may("attack_player")
                {
                    return refuse;
                }
                let b = &mut self.bots[i];
                b.k["hunt_order"] = json!({"name": low, "end_time": now + GO_SEC, "who": name});
                b.force("pvp", 1.6, GO_SEC, json!({}), now);
                ("order_hunt", vec![("name", t.name)])
            }
            ClanTask::FocusClan(id) => {
                if *id == b.int("clan") || !self.hunts(i) {
                    return plain("order_refuse");
                }
                let all = self.other_clans(0);
                let Some((_, tag, title)) = all.into_iter().find(|c| c.0 == *id) else {
                    return plain("order_refuse");
                };
                let b = &mut self.bots[i];
                let until = now + FOCUS_SEC;
                b.k["clan_focus"] = json!({"clan": id, "end_time": until, "who": name});
                b.force("pvp", 1.0, FOCUS_SEC, json!({}), now);
                let shown = if tag.is_empty() {
                    title
                } else {
                    format!("[{tag}]")
                };
                ("order_clan_focus", vec![("clan", shown)])
            }
            ClanTask::Go(map) => {
                let map = self.map_named(map);
                self.sent_by_mate(i, map, GO_SEC, name, now)
            }
            ClanTask::Come => self.sent_by_mate(i, Some(player.map), GO_SEC, name, now),
            ClanTask::Base => match self.base_map(whole(&clan["id"])) {
                Some(map) => self.sent_by_mate(i, Some(map), BASE_SEC, name, now),
                None => plain("order_no_base"),
            },
        }
    }

    fn sent_by_mate(
        &mut self,
        i: usize,
        map: Option<i64>,
        sec: f64,
        name: &str,
        now: f64,
    ) -> Reply {
        let Some(map) = map.filter(|m| self.is_known_map(*m) && self.reaches(i, *m)) else {
            return plain("cant_come");
        };
        let b = &mut self.bots[i];
        b.force(
            Goal::Assist.name(),
            1.6,
            sec,
            json!({"map": map, "name": name}),
            now,
        );
        b.memory.event(name, "i_helped", now, 1.0);
        ("coming", vec![("map", self.map_name(map))])
    }
}
