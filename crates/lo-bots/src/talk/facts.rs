//! What players ask about the game (`bot/talk/facts.py`): items, gates, maps, ores and levels, answered from this server's own data.
//!
//! `find` names the things of a message; `answer` turns a question about one of them into an act and its fields. The ways to get an item are acts
//! too (`src_*`), written into the `{src}` and `{src2}` fields.

use super::grammar::{Expander, Slots, tidy};
use super::knowledge::{alien_name, slots};
use super::lexicon;
use super::nlu::Msg;
use super::persona::Persona;
use super::text::around;
use crate::catalog::{Catalog, Currency, sell_maps};
use crate::gear::list;
use crate::number;
use lo_core::pyrandom::Random;
use lo_data::GameData;
use serde_json::Value;
use std::collections::HashMap;

/// Key, kind, item, expression on a folded text, how a player writes it. The precise forms first: "lf4 hp" before "lf4".
#[rustfmt::skip]
fn table() -> Vec<(&'static str, &'static str, &'static str, &'static str, &'static str)> {
    vec![
        ("lf-4-hp", "laser", "equipment_weapon_laser_lf-4-hp", r"lf\s*-?\s*4\s*-?\s*hp|hiperplazmoi\w*|hyperplasmoi\w*", "LF-4 HP"),
        ("lf-4-md", "laser", "equipment_weapon_laser_lf-4-md", r"lf\s*-?\s*4\s*-?\s*md|magmadrill\w*", "LF-4 MD"),
        ("lf-4-pd", "laser", "equipment_weapon_laser_lf-4-pd", r"lf\s*-?\s*4\s*-?\s*pd|paritydrill\w*", "LF-4 PD"),
        ("lf-4-unstable", "laser", "equipment_weapon_laser_lf-4-unstable", r"(unstable|kararsiz|instabil\w*|нестабильн\w*)\s+lf\s*-?\s*4", "unstable LF-4"),
        ("lf-1", "laser", "equipment_weapon_laser_lf-1", r"lf\s*-?\s*1(?![\d])", "LF-1"),
        ("lf-2", "laser", "equipment_weapon_laser_lf-2", r"lf\s*-?\s*2(?![\d])", "LF-2"),
        ("lf-3", "laser", "equipment_weapon_laser_lf-3", r"lf\s*-?\s*3(?![\d])", "LF-3"),
        ("lf-4", "laser", "equipment_weapon_laser_lf-4", r"lf\s*-?\s*4(?![\d])", "LF-4"),
        ("lf-5", "laser", "equipment_weapon_laser_lf-5", r"lf\s*-?\s*5(?![\d])", "LF-5"),
        ("mp-1", "laser", "equipment_weapon_laser_mp-1", r"mp\s*-?\s*1(?!\d)", "MP-1"),
        ("prometheus", "laser", "equipment_weapon_laser_pr-l", r"prometheus\s+(laser|lazer)\w*", "Prometheus"),
        ("caucasus", "laser", "equipment_weapon_laser_caucasus", r"caucasus|kafkas\w*", "Caucasus"),
        ("x1", "ammo", "ammunition_laser_lcb-10", r"(?<![\w-])x\s?1(?!\w)|lcb\s*-?\s*10", "x1"),
        ("x2", "ammo", "ammunition_laser_mcb-25", r"(?<![\w-])x\s?2(?!\w)|mcb\s*-?\s*25", "x2"),
        ("x3", "ammo", "ammunition_laser_mcb-50", r"(?<![\w-])x\s?3(?!\w)|mcb\s*-?\s*50", "x3"),
        ("x4", "ammo", "ammunition_laser_ucb-100", r"(?<![\w-])x\s?4(?!\w)|ucb(\s*-?\s*100)?", "x4"),
        ("rsb", "ammo", "ammunition_laser_rsb-75", r"(?<![\w-])x\s?6(?!\w)|rsb(\s*-?\s*75)?", "rsb"),
        ("rcb", "ammo", "ammunition_laser_rcb-140", r"(?<![\w-])x\s?7(?!\w)|rcb(\s*-?\s*140)?", "rcb"),
        ("sab", "ammo", "ammunition_laser_sab-50", r"sab(\s*-?\s*50)?(?!\w)", "sab"),
        ("cbo", "ammo", "ammunition_laser_cbo-100", r"cbo(\s*-?\s*100)?(?!\w)", "cbo"),
        ("r-310", "rocket", "ammunition_rocket_r-310", r"r\s*-?\s*310", "r-310"),
        ("plt-2026", "rocket", "ammunition_rocket_plt-2026", r"plt\s*-?\s*2026", "plt-2026"),
        ("plt-2021", "rocket", "ammunition_rocket_plt-2021", r"plt\s*-?\s*2021", "plt-2021"),
        ("plt-3030", "rocket", "ammunition_rocket_plt-3030", r"plt\s*-?\s*3030", "plt-3030"),
        ("flax", "drone", "drone_flax", "flax", "flax"),
        ("iris", "drone", "drone_iris", r"iris\w*", "iris"),
        ("apis", "drone", "drone_apis", r"apis\w*", "apis"),
        ("zeus", "drone", "drone_zeus", r"zeus\w*", "zeus"),
        ("havoc", "design", "drone_designs_havoc", r"havo[ck]\w*|хавок\w*", "havoc"),
        ("hercules", "design", "drone_designs_hercules", r"hercul\w*|herkul\w*|herk(?!\w)|геркулес\w*", "hercules"),
        ("sg3n-b02", "shield", "equipment_generator_shield_sg3n-b02", r"(sg3n\s*-?\s*)?b\s*-?\s*0?2(?!\d)", "B02"),
        ("sg3n-b01", "shield", "equipment_generator_shield_sg3n-b01", r"(sg3n\s*-?\s*)?b\s*-?\s*01(?!\d)", "B01"),
        ("sg3n-a03", "shield", "equipment_generator_shield_sg3n-a03", r"(sg3n\s*-?\s*)?a\s*-?\s*03(?!\d)", "A03"),
        ("g3n-7900", "speed", "equipment_generator_speed_g3n-7900", r"(g3n\s*-?\s*)?7900", "G3N-7900"),
        ("pet", "pet", "pet_pet10", r"(?<!\w)p\.?e\.?t(?!\w)|(?<!\w)пет(?!\w)", "pet"),
        ("alpha", "gate", "alpha", r"alfa|alpha|альф\w*", "alfa"),
        ("beta", "gate", "beta", r"beta|бет[аы]\w*", "beta"),
        ("gamma", "gate", "gamma", r"gam+a|гамм?\w*", "gama"),
        ("delta", "gate", "delta", r"delta|дельт\w*", "delta"),
        ("epsilon", "gate", "epsilon", r"epsilon\w*|эпсилон\w*", "epsilon"),
        ("zeta", "gate", "zeta", r"zeta\w*|зет\w*", "zeta"),
        ("kappa", "gate", "kappa", r"kap+a(?!\w)|kappa\w*|капп\w*", "kappa"),
        ("lambda", "gate", "lambda", r"lambda\w*|лямбд\w*", "lambda"),
        ("kronos", "gate", "kronos", r"kronos\w*|кронос\w*", "kronos"),
        ("hades", "gate", "hades", r"hades\w*|аид\w*", "hades"),
        ("kuiper", "gate", "streuner", r"kuiper\w*|койпер\w*", "kuiper"),
        ("prometium", "ore", "resource_ore_prometium", r"prometium\w*|прометий\w*", "prometium"),
        ("endurium", "ore", "resource_ore_endurium", r"end[ue]?rium\w*|эндуриум\w*", "endurium"),
        ("terbium", "ore", "resource_ore_terbium", r"terbium\w*|тербий\w*", "terbium"),
        ("prometid", "ore", "resource_ore_prometid", r"prometid\w*|прометид\w*", "prometid"),
        ("duranium", "ore", "resource_ore_duranium", r"duranium\w*|дураниум\w*", "duranium"),
        ("promerium", "ore", "resource_ore_promerium", r"promerium\w*|промериум\w*", "promerium"),
        ("xenomit", "ore", "resource_ore_xenomit", r"xeno\w*|ксеномит\w*", "xenomit"),
        ("seprom", "ore", "resource_ore_seprom", r"se[mp]+rom\w*|сепром\w*", "seprom"),
        ("palladium", "ore", "resource_ore_palladium", r"pal+ad[iy]um\w*|паллади\w*", "palladium"),
        ("osmium", "ore", "resource_ore_osmium", r"osmium\w*|осмий\w*", "osmium"),
        ("ore", "ore", "", r"maden\w*|hammadde\w*|ores?(?!\w)|erze?(?!\w)|rohstoff\w*|minerale?s?(?!\w)|minerai\w*|rud[ay](?!\w)|surowc\w*|minerio\w*|minerios|руд[аыу]?(?!\w)", "ore"),
        ("season", "season", "resource_gold-pass", r"sezon\s*(bilet\w*|kart\w*|pass\w*)|season\s*pass\w*|saisonpass\w*|pases? de temporada|passe? de (temporada|saison)|karnet\w* sezon\w*|сезонн\w* пропуск\w*|gold\s*pass\w*", "season pass"),
    ]
}

/// After the formations.
#[rustfmt::skip]
fn last() -> Vec<(&'static str, &'static str, &'static str, &'static str, &'static str)> {
    vec![
        ("formation", "formation", "", r"formasyon\w*|formation\w*|ucus duzen\w*|formacion\w*|formacao|formacja\w*|формаци\w*", "formation"),
        ("clan", "clan", "", r"klan\w*|clan\w*|guild\w*|cla(?!\w)|клан\w*", "clan"),
        ("rank", "rank", "", r"rutbe\w*|rank\w*|rang(?!\w)|rango\w*|grade\w*|ранг\w*|звани\w*", "rank"),
        ("honor", "honor", "", r"seref\w*|honou?r\w*|ehre(?!\w)|honneur\w*|honra\w*|чест[ьи]|хонор\w*", "honor"),
        ("skylab", "skylab", "", r"skylab\w*|скайлаб\w*", "skylab"),
    ]
}

const FORMATIONS: [(&str, &str); 20] = [
    ("tu", "turtle"),
    ("ar", "arrow"),
    ("la", "lance"),
    ("st", "star"),
    ("pi", "pincer"),
    ("da", "double arrow"),
    ("di", "diamond"),
    ("ch", "chevron"),
    ("mo", "moth"),
    ("cr", "crab"),
    ("he", "heart"),
    ("ba", "barrier"),
    ("bt", "bat"),
    ("rg", "ring"),
    ("dr", "drill"),
    ("vt", "veteran"),
    ("dm", "dome"),
    ("wl", "wheel"),
    ("x", "x"),
    ("wv", "wave"),
];
const FORMATION_WORD: &str =
    r"(\s+(formation\w*|formasyon\w*|duzen\w*|formacion\w*|formacao|formacja\w*|формаци\w*))";
/// Common words: a formation only beside that word.
const AMBIGUOUS: [&str; 16] = [
    "star",
    "arrow",
    "heart",
    "ring",
    "wave",
    "x",
    "bat",
    "wheel",
    "dome",
    "lance",
    "crab",
    "moth",
    "turtle",
    "diamond",
    "barrier",
    "double arrow",
];
/// What a reward costs is not a reward.
const COSTS: [&str; 11] = [
    "parts",
    "cost",
    "key",
    "fee",
    "input",
    "token",
    "ticket",
    "price",
    "needs",
    "entry",
    "point_cost",
];
const STATS: [&str; 9] = [
    "laser", "shield", "hp", "rocket", "speed", "ep", "honor", "absorb", "npc",
];

#[derive(Clone, Debug)]
pub struct Entity {
    pub key: String,
    pub kind: &'static str,
    /// Empty for a whole kind of things.
    pub loot: String,
    pub nick: String,
}

impl Entity {
    pub fn topic(&self) -> Option<&'static str> {
        Some(match self.kind {
            "ammo" | "rocket" => "ammo",
            "drone" | "design" => "drone",
            "shield" | "speed" => "shield",
            k @ ("laser" | "pet" | "gate" | "ore" | "ship") => k,
            _ => return None,
        })
    }
}

/// A way to get an item.
#[derive(Clone, Debug)]
enum Source {
    Shop(Currency, f64),
    Gate(Vec<String>),
    Event(Vec<String>),
    Box(String),
    Assembly,
    Login,
    Season,
    BattlePass,
    Alien(String),
    EventGate(String),
}

/// Is the item somewhere in a reward?
fn has(v: &Value, loot: &str) -> bool {
    match v {
        Value::String(s) => s == loot,
        Value::Object(o) => o.iter().any(|(k, v)| {
            k == loot || !COSTS.contains(&k.as_str()) && k != "uridium_cost" && has(v, loot)
        }),
        Value::Array(a) => a.iter().any(|v| has(v, loot)),
        _ => false,
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

/// The nearest whole number, as Python rounds.
fn whole(x: f64) -> String {
    (x.round_ties_even() as i64).to_string()
}

fn formation(loot: &str) -> Option<&'static str> {
    let end = loot.rsplit('-').next()?;
    FORMATIONS.iter().find(|f| f.0 == end).map(|f| f.1)
}

/// 10000 -> 10k, 1080000 -> 1.08m.
pub fn amount(n: f64) -> String {
    let short =
        |s: String, unit: &str| s.trim_end_matches('0').trim_end_matches('.').to_string() + unit;
    if n >= 1e6 {
        short(format!("{:.2}", n / 1e6), "m")
    } else if n >= 1e4 || n >= 1e3 && n % 1000.0 == 0.0 {
        short(format!("{:.1}", n / 1e3), "k")
    } else {
        n.to_string()
    }
}

/// Every element of a table.
fn rows<'a>(v: &'a Value) -> impl Iterator<Item = (&'a String, &'a Value)> + use<'a> {
    v.as_object().into_iter().flatten()
}

pub struct Facts {
    all: Vec<(Entity, fancy_regex::Regex)>,
    sources: HashMap<String, Vec<Source>>,
    /// Season missions, the first price of a level.
    season: (usize, Option<f64>),
    boxes: HashMap<String, String>,
}

impl Facts {
    /// `items`, `npc`: those of the catalog.
    pub fn load(data: &GameData, items: &Value, npc: &Value) -> Result<Facts, String> {
        let file = |name: &str| data.load(name).map_err(|e| format!("{name}: {e}"));
        let mut all = Vec::new();
        let mut add = |key: &str, kind, loot: &str, rx: &str, nick: &str| {
            let entity = Entity {
                key: key.to_string(),
                kind,
                loot: loot.to_string(),
                nick: nick.to_string(),
            };
            all.push((entity, around(&format!(r"(?<![\w])({rx})"))));
        };
        for (key, kind, loot, rx, nick) in table() {
            add(key, kind, loot, rx, nick);
        }
        for (loot, _) in rows(&items["formations"]) {
            let Some(name) = formation(loot) else {
                continue;
            };
            let end = if AMBIGUOUS.contains(&name) {
                FORMATION_WORD
            } else {
                r"(?!\w)"
            };
            let key = format!("f_{}", loot.rsplit('-').next().unwrap_or_default());
            add(&key, "formation", loot, &format!("{name}{end}"), name);
        }
        for (key, kind, loot, rx, nick) in last() {
            add(key, kind, loot, rx, nick);
        }

        let gates = file("gates.json")?;
        let events = file("events.json")?;
        let boxes = file("boxes.json")?;
        let recipes = file("recipes.json")?;
        let login = file("daily_login.json")?;
        let tickets = file("tickets.json")?;
        let event_gates = file("event_gates.json")?;
        let of = |loot: &str| {
            let mut out = Vec::new();
            let mut from: Vec<(f64, String)> = Vec::new();
            for (g, v) in rows(&gates["gates"]) {
                let reward = &v["reward"];
                for c in list(&reward["chance"]) {
                    if c["item"] == loot || has(&c["package"], loot) || has(&c["together"], loot) {
                        let first = lo_save::truthy(&c["first_guaranteed"]);
                        let sure = if first { 1.0 } else { 0.0 };
                        from.push((-sure - number(&c["probability"]), g.clone()));
                    }
                }
                if reward["ammunition"].get(loot).is_some() {
                    from.push((-0.5, g.clone()));
                }
            }
            from.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            if !from.is_empty() {
                out.push(Source::Gate(from.into_iter().map(|g| g.1).collect()));
            }
            let during = rows(&events["events"]).filter(|e| has(&e.1["gate_reward"], loot));
            let during: Vec<&Value> = during.map(|e| e.1).collect();
            if !during.is_empty() {
                let given = during.iter().flat_map(|e| list(&e["gate_reward"]));
                let mut gates: Vec<String> =
                    given.flat_map(|r| list(&r["gates"])).map(text).collect();
                gates.sort();
                gates.dedup();
                out.push(Source::Event(gates));
            }
            if let Some((b, _)) = rows(&boxes["boxes"]).find(|b| has(&b.1["reward"], loot)) {
                out.push(Source::Box(b.clone()));
            }
            if rows(&recipes["recipes"]).any(|v| has(&v.1["result"], loot)) {
                out.push(Source::Assembly);
            }
            if rows(&login["months"]).any(|m| has(m.1, loot)) {
                out.push(Source::Login);
            }
            if has(&tickets["season"]["reward"], loot) {
                out.push(Source::Season);
            }
            if has(&tickets["battle_pass"]["passes"], loot) {
                out.push(Source::BattlePass);
            }
            if let Some((_, a)) = rows(&npc["types"]).find(|v| has(&v.1["extra_reward"], loot)) {
                out.push(Source::Alien(alien_name(&text(&a["name"]))));
            }
            if let Some((_, g)) = rows(&event_gates["gates"]).find(|v| has(&v.1["reward"], loot)) {
                out.push(Source::EventGate(text(&g["name"])));
            }
            out
        };
        let named = all.iter().map(|e| e.0.loot.clone());
        let sources = named.filter(|l| !l.is_empty()).map(|l| {
            let found = of(&l);
            (l, found)
        });
        let sources = sources.collect();
        let season = &tickets["season"];
        let quests = &season["quests"];
        let count = quests
            .as_object()
            .map_or_else(|| list(quests).len(), |q| q.len());
        let cost = list(&season["uridium_cost"]).iter().map(number);
        Ok(Facts {
            sources,
            season: (count, cost.into_iter().find(|c| *c != 0.0)),
            boxes: rows(&boxes["boxes"])
                .map(|(k, v)| (k.clone(), text(&v["name"])))
                .collect(),
            all,
        })
    }

    /// What a folded message names, in its order; a precise name hides the shorter one inside it.
    pub fn find(&self, text: &str) -> Vec<&str> {
        let (mut hits, mut taken) = (Vec::new(), Vec::<(usize, usize)>::new());
        for (e, rx) in &self.all {
            for m in rx.find_iter(text).filter_map(Result::ok) {
                let (a, b) = (m.start(), m.end());
                if !taken.iter().any(|(x, y)| a < *y && *x < b) {
                    taken.push((a, b));
                    hits.push((a, e.key.as_str()));
                }
            }
        }
        hits.sort();
        super::text::unique(hits.into_iter().map(|h| h.1))
    }

    pub fn entity(&self, key: &str) -> Option<&Entity> {
        self.all.iter().rev().map(|e| &e.0).find(|e| e.key == key)
    }
}

/// Who answers, in which language.
pub struct Speaker<'a> {
    pub catalog: &'a Catalog,
    pub persona: &'a Persona,
    pub lang: &'a str,
    pub level: i64,
}

type Move = (&'static str, Slots);

fn gate_name(key: &str, lang: &str) -> String {
    let key = if key == "streuner" { "kuiper" } else { key };
    lexicon::name(lang, key).unwrap_or(key).to_string()
}

/// get, price, what, sell, make, reward or xp.
fn question(m: &Msg) -> Option<&'static str> {
    let order = ["xp", "sell", "price", "reward", "make", "get", "what"];
    if let Some(k) = order.into_iter().find(|k| m.asked.contains(k)) {
        return Some(k);
    }
    match m.kind {
        Some("q_howmuch") => Some("price"),
        Some("q_how" | "q_where") => Some("get"),
        Some("q_what" | "q_which") if !m.entities.is_empty() => Some("what"),
        _ => m.want.then_some("get"),
    }
}

/// The company's maps where a pilot of this level should hunt.
pub fn grind_maps(catalog: &Catalog, company: i64, level: i64) -> Vec<String> {
    let mut all = Vec::new();
    for i in 1..9 {
        let name = format!("{company}-{i}");
        let need = map_level(catalog, &name, company);
        all.extend(need.filter(|n| *n <= level).map(|n| (n, i, name)));
    }
    all.sort();
    let Some(top) = all.last().map(|x| x.0) else {
        return vec![format!("{company}-1")];
    };
    let best = all.into_iter().filter(|x| x.0 == top);
    best.map(|x| x.2).take(2).collect()
}

fn map_level(catalog: &Catalog, name: &str, company: i64) -> Option<i64> {
    let map = catalog.links.named(name)?;
    let links = &catalog.links;
    Some(links.level_required(map, Some(company), &catalog.settings))
}

impl Speaker<'_> {
    fn price_text(&self, currency: Currency, n: f64, setting: &str, r: &mut Random) -> String {
        let n = amount(n * self.catalog.settings.multiplier(setting, None));
        let (class, plain) = match currency {
            Currency::Uridium => ("cur_u", "uri"),
            Currency::Credits => ("cur_c", "cr"),
        };
        let unit = self.persona.pick(class, self.lang, r).unwrap_or(plain);
        format!("{n} {unit}")
    }

    fn sold(&self, loot: &str, r: &mut Random) -> Option<String> {
        let (currency, n) = self.catalog.price(loot, 0)?;
        Some(self.price_text(currency, n, "shop_price", r))
    }

    fn sources(&self, loot: &str) -> Vec<Source> {
        let price = self.catalog.price(loot, 0);
        let mut out: Vec<Source> = price.into_iter().map(|p| Source::Shop(p.0, p.1)).collect();
        out.extend(
            self.catalog
                .facts
                .sources
                .get(loot)
                .into_iter()
                .flatten()
                .cloned(),
        );
        out
    }

    fn render(&self, act: &str, slots: &Slots, r: &mut Random) -> Option<String> {
        let all = lexicon::act(self.lang, act);
        if all.is_empty() {
            return None;
        }
        let mut ex = Expander::new(slots, self.persona, self.lang, 0.4);
        for _ in 0..4 {
            let pattern = r.choice(all).as_str().unwrap_or_default();
            if let Some(t) = ex.run(pattern, r).filter(|t| !t.is_empty()) {
                return Some(tidy(&t).replace(" // ", " "));
            }
        }
        None
    }

    fn source_text(&self, source: &Source, r: &mut Random) -> Option<String> {
        let gates = |all: &[String]| {
            let names = all.iter().take(3).map(|g| gate_name(g, self.lang));
            names.collect::<Vec<_>>().join(", ")
        };
        let (act, s) = match source {
            Source::Shop(c, n) => {
                let price = self.price_text(*c, *n, "shop_price", r);
                ("src_shop", slots([("price", price)]))
            }
            Source::Gate(g) => ("src_gate", slots([("gates", gates(g))])),
            Source::Event(g) => ("src_event", slots([("gates", gates(g))])),
            Source::Box(b) => {
                let known = || self.catalog.facts.boxes.get(b).cloned().unwrap_or_default();
                let name = lexicon::name(self.lang, b).map_or_else(known, str::to_string);
                ("src_box", slots([("box", name)]))
            }
            Source::Assembly => ("src_assembly", Slots::new()),
            Source::Login => ("src_login", Slots::new()),
            Source::Season => ("src_season", Slots::new()),
            Source::BattlePass => ("src_battlepass", Slots::new()),
            Source::Alien(a) => ("src_alien", slots([("alien", a.clone())])),
            Source::EventGate(n) => ("src_eventgate", slots([("event", n.clone())])),
        };
        self.render(act, &s, r)
    }

    /// The answer to a question about a known thing; `company`: the asker's.
    pub fn fact(&self, m: &Msg, company: i64, r: &mut Random) -> Option<Move> {
        let q = question(m);
        let c = self.catalog;
        let aliens = &m.aliens;
        if q == Some("xp")
            && let Some(n) = m.numbers.first()
            && let Some((_, xp)) = c.levels.iter().find(|l| l.0 == *n)
        {
            return Some((
                "fact_xp",
                slots([("n", n.to_string()), ("xp", amount(*xp))]),
            ));
        }
        if let Some(map) = m.maps.first()
            && m.entities.is_empty()
            && (q == Some("price") || m.topics.contains("level"))
            && aliens.is_empty()
            && let Some(need) = map_level(c, map, company)
        {
            let s = slots([("map1", map.clone()), ("n", need.to_string())]);
            return Some(("fact_map_level", s));
        }
        if let Some(alien) = aliens.first().filter(|a| **a != "boss")
            && matches!(q, Some("price" | "reward"))
        {
            let of = |v: &Value| alien_name(&text(&v["name"])).to_lowercase();
            if let Some((_, v)) = rows(&c.npc["types"]).find(|v| of(v.1) == *alien) {
                let n = |k: &str| amount(number(&v["reward"][k]));
                let s = [
                    ("alien", of(v)),
                    ("uri", n("uridium")),
                    ("cr", n("credits")),
                    ("xp", n("ep")),
                ];
                return Some(("fact_alien_reward", slots(s)));
            }
        }
        let (Some(first), Some(q)) = (m.entities.first(), q) else {
            return None;
        };
        let e = c.facts.entity(first)?;
        if r.random() < if self.level < 5 { 0.2 } else { 0.04 } {
            return Some(("dunno_game", Slots::new()));
        }
        let item = || ("item", e.nick.clone());
        match e.kind {
            "ship" => None,
            "gate" => self.gate(e, q, r),
            "formation" => Some(self.formation(e, q, r)),
            "clan" if ["make", "price", "get"].contains(&q) => {
                let cost = lo_game::clan::FOUNDING_COST as f64;
                let price = self.price_text(Currency::Credits, cost, "shop_price", r);
                Some(("fact_clan_found", slots([("price", price)])))
            }
            "clan" => None,
            "rank" => Some(("fact_rank", Slots::new())),
            "honor" => Some(("fact_honor", Slots::new())),
            "skylab" => Some(("fact_skylab", Slots::new())),
            "season" => {
                if q == "price"
                    && let Some(price) = self.sold("resource_gold-pass", r)
                {
                    return Some(("fact_season_gold", slots([("price", price)])));
                }
                let (n, cost) = c.facts.season;
                let price = cost.map(|x| self.price_text(Currency::Uridium, x, "shop_price", r));
                let s = [("n", n.to_string()), ("price", price.unwrap_or_default())];
                Some(("fact_season", slots(s)))
            }
            "ore" => self.ore(e, q, company),
            _ if q == "what" || q == "reward" => self.what(e).or_else(|| Some(self.get(e, r))),
            _ if q == "price" => {
                if let Some(price) = self.sold(&e.loot, r) {
                    return Some(("fact_price", slots([item(), ("price", price)])));
                }
                let first = self.sources(&e.loot).into_iter().next();
                let src = first.and_then(|s| self.source_text(&s, r));
                let s = [item(), ("src", src.unwrap_or_default())];
                Some(("fact_not_sold", slots(s)))
            }
            _ => Some(self.get(e, r)),
        }
    }

    fn get(&self, e: &Entity, r: &mut Random) -> Move {
        let all = self.sources(&e.loot);
        let unknown = ("dunno_game", Slots::new());
        let Some(first) = all.first() else {
            return unknown;
        };
        let a = self.source_text(first, r);
        let b = if all.len() > 1 && r.random() < 0.6 {
            self.source_text(&all[1], r)
        } else {
            None
        };
        let Some(a) = a.filter(|a| !a.is_empty()) else {
            return unknown;
        };
        let item = ("item", e.nick.clone());
        if !matches!(first, Source::Shop(..)) && r.random() < 0.4 {
            return ("fact_not_sold", slots([item, ("src", a)]));
        }
        let s = [item, ("src", a), ("src2", b.unwrap_or_default())];
        ("fact_get", slots(s))
    }

    fn what(&self, e: &Entity) -> Option<Move> {
        let of = |table: &str| &self.catalog.items[table][&e.loot];
        let item = ("item", e.nick.clone());
        let some = |v: &Value| lo_save::truthy(v).then(|| text(v));
        let share = |v: &Value| whole(number(v) * 100.0);
        Some(match e.kind {
            "laser" => {
                let n = some(&of("lasers")["damage"])?;
                ("fact_laser", slots([item, ("n", n)]))
            }
            "ammo" if e.key == "sab" => ("fact_sab", slots([item])),
            "ammo" => {
                let n = some(&of("laser_ammo")["multiplier"])?;
                ("fact_ammo", slots([item, ("n", n)]))
            }
            "rocket" => {
                let n = &of("rockets")["damage"];
                some(n)?;
                ("fact_rocket", slots([item, ("n", amount(number(n)))]))
            }
            "design" => {
                let v = of("drone_designs");
                let bonus = &v["set_bonus"];
                if let Some(n) = bonus.get("drone_laser") {
                    ("fact_design_dmg", slots([item, ("n", share(n))]))
                } else {
                    let n = share(bonus.get("hp")?);
                    let s = [item, ("n", n), ("pct", share(&v["drone_shield"]))];
                    ("fact_design_hp", slots(s))
                }
            }
            "drone" => ("fact_drone", slots([item])),
            "shield" => {
                let v = Some(of("shield_generators")).filter(|v| lo_save::truthy(v))?;
                let n = amount(number(&v["shield"]));
                (
                    "fact_shield",
                    slots([item, ("n", n), ("pct", share(&v["absorb"]))]),
                )
            }
            "speed" => {
                let v = Some(of("speed_generators")).filter(|v| lo_save::truthy(v))?;
                ("fact_speed", slots([item, ("n", text(&v["speed"]))]))
            }
            "pet" => ("fact_pet", slots([item])),
            _ => return None,
        })
    }

    fn gate(&self, e: &Entity, q: &str, r: &mut Random) -> Option<Move> {
        let gates = &self.catalog.gates;
        let g = Some(&gates["gates"][&e.loot]).filter(|g| lo_save::truthy(g))?;
        let name = ("gate", gate_name(&e.loot, self.lang));
        if q == "reward" || q == "what" {
            let reward = &g["reward"];
            let known = |v: &Value| {
                let all = &self.catalog.facts.all;
                let same = all.iter().find(|x| v["item"] == x.0.loot.as_str());
                same.filter(|x| !x.0.loot.is_empty())
                    .map(|x| x.0.nick.clone())
            };
            let best = list(&reward["chance"]).iter().find_map(known);
            let ammo = number(&reward["ammunition"]["ammunition_laser_ucb-100"]);
            let s = [
                name,
                ("uri", amount(number(&reward["uridium"]))),
                ("n", amount(ammo)),
                ("item", best.unwrap_or_default()),
            ];
            return Some(("fact_gate_reward", slots(s)));
        }
        let parts = text(&g["part"]);
        if e.loot == "kronos" {
            let n = if parts.is_empty() { "21".into() } else { parts };
            return Some(("fact_gate_kronos", slots([name, ("n", n)])));
        }
        let energy = Some(number(&gates["energy_price"])).filter(|n| *n != 0.0);
        let price = self.price_text(Currency::Uridium, energy.unwrap_or(100.0), "gate_price", r);
        Some((
            "fact_gate_parts",
            slots([name, ("n", parts), ("price", price)]),
        ))
    }

    fn ore(&self, e: &Entity, q: &str, company: i64) -> Option<Move> {
        let ores = &self.catalog.items["ores"];
        let kind = rows(&ores["kinds"]).filter(|k| !e.loot.is_empty() && *k.1 == e.loot.as_str());
        let kind = kind.last().map(|k| k.0.as_str());
        let item = || ("item", e.nick.clone());
        let bought = matches!(kind, Some("0" | "1" | "2" | "4" | "5" | "6"));
        if q == "sell" || q == "price" && bought {
            let (a, b) = sell_maps(company);
            let maps = format!(
                "{}, {}",
                self.catalog.links.name(a),
                self.catalog.links.name(b)
            );
            let price = || {
                let kind: i64 = kind?.parse().ok()?;
                self.catalog
                    .ore_prices(0, 1.0)
                    .get(&kind)
                    .copied()
                    .filter(|n| *n != 0)
            };
            if q == "price"
                && let Some(n) = price()
            {
                let s = [item(), ("n", amount(n as f64)), ("maps", maps)];
                return Some(("fact_ore_price", slots(s)));
            }
            return Some(("fact_ore_sell", slots([item(), ("maps", maps)])));
        }
        let recipe = kind.map(|k| &self.catalog.items["lab"]["recipes"][k]);
        if let Some(recipe) = recipe.filter(|v| lo_save::truthy(v)) {
            let part = |(k, n): (&String, &Value)| {
                let name = ores["kinds"][k].as_str().unwrap_or(k);
                format!("{} {}", number(n) as i64, name.replace("resource_ore_", ""))
            };
            let parts: Vec<String> = rows(recipe).map(part).collect();
            let s = [item(), ("recipe", parts.join(" + "))];
            return Some(("fact_ore_recipe", slots(s)));
        }
        if e.key == "seprom" {
            let s = [item(), ("recipe", "10 promerium (skylab)".into())];
            return Some(("fact_ore_recipe", slots(s)));
        }
        let found = |v: &Value| match v {
            Value::Object(o) => kind.is_some_and(|k| o.contains_key(k)),
            v => kind.is_some_and(|k| list(v).iter().any(|x| x == k)),
        };
        let maps = rows(&ores["maps"]).filter(|m| found(m.1));
        let maps: Vec<String> = maps
            .take(3)
            .map(|m| m.0.replace('X', &company.to_string()))
            .collect();
        if !maps.is_empty() {
            return Some(("fact_ore_where", slots([item(), ("maps", maps.join(", "))])));
        }
        (e.key == "xenomit").then(|| ("fact_xenomit", slots([item()])))
    }

    fn formation(&self, e: &Entity, q: &str, r: &mut Random) -> Move {
        let all = rows(&self.catalog.items["formations"]);
        let all: Vec<_> = all.filter(|f| f.0 != "drone_formation_default").collect();
        if let Some((_, v)) = all.iter().find(|f| *f.0 == e.loot) {
            let item = ("item", e.nick.clone());
            if q == "price"
                && let Some(price) = self.sold(&e.loot, r)
            {
                return ("fact_price", slots([item, ("price", price)]));
            }
            let part = |k: &str| {
                let n = Some(number(&v[k])).filter(|n| *n != 0.0)?;
                let stat = format!("stat_{k}");
                let name = lexicon::name(self.lang, &stat).unwrap_or(k);
                Some(format!(
                    "{:+}% {name}",
                    (n * 100.0).round_ties_even() as i64
                ))
            };
            let bonus: Vec<String> = STATS.into_iter().filter_map(part).take(3).collect();
            let price = self.sold(&e.loot, r).unwrap_or_default();
            let s = [item, ("bonus", bonus.join(", ")), ("price", price)];
            return ("fact_formation_one", slots(s));
        }
        // The first of the best, as Python's `max`.
        let best = |of: &dyn Fn(&Value) -> f64| {
            let mut out = all[0];
            for f in &all[1..] {
                if of(f.1) > of(out.1) {
                    out = *f;
                }
            }
            out
        };
        let damage = best(&|v| number(&v["laser"]));
        let shield = best(&|v| number(&v["shield"]));
        let aliens = best(&|v| number(&v["npc"]) + number(&v["ep"]));
        let other = *r.choice(&[aliens, shield]);
        let nick = |loot: &str| formation(loot).unwrap_or(loot).to_string();
        let most = number(&other.1["shield"]).max(number(&other.1["ep"]));
        let s = [
            ("item", nick(damage.0)),
            ("n", whole(number(&damage.1["laser"]) * 100.0)),
            ("item2", nick(other.0)),
            ("pct", whole(most * 100.0)),
        ];
        ("fact_formation", slots(s))
    }
}
