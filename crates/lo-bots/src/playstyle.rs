//! How a pilot plays (`bot/playstyle.py`), next to who it is: its talents and what it knows already, what it enjoys, its habits, how it
//! spends, and what changes while it plays (skill, motivation, the day's theme, the maps it avoids).

use crate::bot::Bot;
use crate::personality::clamp;
use crate::{number, round_to};
use lo_core::pyrandom::Random;
use lo_core::pytime;
use lo_save::truthy;
use serde_json::{Map, Value, json};

const DAY: f64 = 86400.0;
const WEEK: f64 = 604_800.0;
/// Hours of practice that close about 63 % of the gap between skill and talent.
const PRACTICE_HOURS: f64 = 14.0;

macro_rules! names {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $text:literal),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name { $($variant),* }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$variant),*];

            pub fn name(self) -> &'static str {
                match self { $($name::$variant => $text),* }
            }

            pub fn of(name: &str) -> Option<$name> {
                Self::ALL.iter().copied().find(|x| x.name() == name)
            }
        }
    };
}

names!(Domain {
    Combat = "combat",
    Pvp = "pvp",
    Survival = "survival",
    Economy = "economy",
    Navigation = "navigation",
    Focus = "focus",
});

names!(Activity {
    Grind = "grind",
    Quest = "quest",
    Pvp = "pvp",
    Gate = "gate",
    Explore = "explore",
    Social = "social",
    Rest = "rest",
    Trade = "trade",
    Collect = "collect",
});

names!(
    /// The habits that make a pilot recognizable, two at most.
    Quirk {
        BoxHunter = "box_hunter",
        MapLoyal = "map_loyal",
        Nomad = "nomad",
        Kamikaze = "kamikaze",
        Coward = "coward",
        Afk = "afk",
        Hoarder = "hoarder",
        Shopaholic = "shopaholic",
        LoneWolf = "lone_wolf",
        OreTrader = "ore_trader",
        WeekendWarrior = "weekend_warrior",
        Binge = "binge",
        ShortSessions = "short_sessions",
        PortalCamper = "portal_camper",
    }
);

names!(Spend {
    Saver = "saver",
    Balanced = "balanced",
    Spender = "spender",
    Impulsive = "impulsive",
});

impl Spend {
    /// The value of this way of spending: saver, balanced, spender, impulsive.
    fn pick<T: Copy>(self, of: [T; 4]) -> T {
        of[self as usize]
    }
}

/// The activity a goal belongs to.
fn activity_of(goal: &str) -> Option<Activity> {
    Some(match goal {
        "grinding" => Activity::Grind,
        "quest" => Activity::Quest,
        "pvp" | "duel" => Activity::Pvp,
        "gate" | "mod" => Activity::Gate,
        "exploring" => Activity::Explore,
        "group" | "assist" => Activity::Social,
        "resting" => Activity::Rest,
        "selling" => Activity::Trade,
        _ => return None,
    })
}

/// What an hour of a goal trains: combat, pvp, survival, economy, navigation, focus.
fn training(goal: &str) -> Option<[f64; 6]> {
    Some(match goal {
        "grinding" => [1.0, 0.0, 0.4, 0.0, 0.0, 0.3],
        "quest" => [0.8, 0.0, 0.3, 0.0, 0.6, 0.3],
        "pvp" => [0.2, 1.0, 0.6, 0.0, 0.0, 0.0],
        "duel" => [0.0, 1.0, 0.3, 0.0, 0.0, 0.0],
        "gate" => [0.9, 0.0, 0.7, 0.0, 0.0, 0.6],
        "mod" => [0.9, 0.0, 0.6, 0.0, 0.0, 0.5],
        "exploring" => [0.0, 0.0, 0.3, 0.0, 1.0, 0.0],
        "group" => [0.7, 0.2, 0.0, 0.0, 0.0, 0.0],
        "assist" => [0.0, 0.7, 0.3, 0.0, 0.0, 0.0],
        "selling" => [0.0, 0.0, 0.0, 0.4, 0.5, 0.0],
        "resting" => [0.0, 0.0, 0.0, 0.1, 0.0, 0.0],
        _ => return None,
    })
}

/// An archetype's advantage per domain, in the order of `Domain`.
fn talent_bias(archetype: &str) -> [f64; 6] {
    match archetype {
        "grinder" => [0.12, 0.0, 0.0, 0.03, 0.0, 0.12],
        "hunter" => [0.03, 0.2, 0.05, 0.0, 0.0, -0.03],
        "social" => [0.0, -0.08, 0.0, 0.0, 0.02, -0.1],
        "trader" => [0.0, -0.08, 0.0, 0.22, 0.05, 0.0],
        "quester" => [0.04, 0.0, 0.0, 0.0, 0.12, 0.0],
        "casual" => [-0.06, -0.06, -0.04, -0.06, -0.04, -0.14],
        "leader" => [0.0, 0.08, 0.04, 0.06, 0.0, 0.0],
        _ => [0.0; 6],
    }
}

/// What an archetype enjoys, in the order of `Activity`.
fn usual_likes(archetype: &str) -> [f64; 9] {
    match archetype {
        "grinder" => [1.35, 0.9, 0.6, 1.1, 0.75, 0.7, 0.8, 1.1, 1.0],
        "hunter" => [0.8, 0.7, 1.6, 1.0, 1.0, 0.9, 0.7, 0.7, 0.8],
        "social" => [0.9, 0.9, 0.7, 0.9, 0.9, 1.6, 1.3, 0.8, 1.0],
        "trader" => [1.0, 0.9, 0.5, 0.8, 0.8, 0.9, 1.0, 1.6, 1.3],
        "quester" => [0.9, 1.6, 0.7, 1.0, 1.2, 0.8, 0.9, 0.9, 1.0],
        "leader" => [1.0, 0.9, 1.2, 1.2, 0.8, 1.4, 0.8, 0.9, 0.8],
        _ => [0.9, 1.0, 0.8, 0.8, 1.2, 1.1, 1.4, 0.8, 1.2],
    }
}

impl Quirk {
    fn chance(self) -> f64 {
        match self {
            Quirk::MapLoyal => 0.09,
            Quirk::Nomad | Quirk::Coward => 0.06,
            Quirk::Kamikaze
            | Quirk::Hoarder
            | Quirk::Shopaholic
            | Quirk::OreTrader
            | Quirk::Binge => 0.05,
            Quirk::PortalCamper => 0.04,
            _ => 0.07,
        }
    }

    /// The activity it changes the taste for.
    fn boost(self) -> Option<(Activity, f64)> {
        Some(match self {
            Quirk::BoxHunter => (Activity::Collect, 1.9),
            Quirk::Nomad => (Activity::Explore, 1.7),
            Quirk::OreTrader => (Activity::Trade, 1.8),
            Quirk::Afk => (Activity::Rest, 1.8),
            Quirk::LoneWolf => (Activity::Social, 0.35),
            Quirk::Coward => (Activity::Pvp, 0.4),
            Quirk::Kamikaze => (Activity::Pvp, 1.4),
            Quirk::PortalCamper => (Activity::Pvp, 1.5),
            _ => return None,
        })
    }
}

// ------------------------------------------------------------ the static profile
/// `personality.play`, read once; the panel edits the record, then `Bot::restyle`.
#[derive(Clone, Debug)]
pub struct Style {
    pub talent: [f64; 6],
    pub start: f64,
    pub learn: f64,
    pub likes: [f64; 9],
    pub quirks: Vec<Quirk>,
    pub spend: Spend,
    pub wallet: String,
    /// Uridium bought in a week.
    pub wallet_week: f64,
    pub range: f64,
    pub orbit: f64,
    /// The alien it goes for: `nearest`, `weakest`, `richest`.
    pub target: String,
    pub roam: String,
    pub session: f64,
    pub logins: f64,
    /// Hours its habits are shifted by.
    pub shift: i64,
    pub weekday: f64,
    pub weekend: f64,
    pub motivation: f64,
    pub daily_hours: Option<f64>,
}

impl Style {
    /// The play style of a personality, made from its name when it has none.
    pub fn of(personality: &mut Value) -> Style {
        if personality["play"]["v"].as_i64() != Some(1) {
            personality["play"] = generate(personality);
        }
        Style::read(&personality["play"])
    }

    fn read(p: &Value) -> Style {
        let or = |k: &str, usual: f64| p[k].as_f64().unwrap_or(usual);
        let text = |k: &str| p[k].as_str().unwrap_or_default().to_string();
        let quirks = p["quirks"].as_array().into_iter().flatten();
        let mut talent = [0.5; 6];
        for d in Domain::ALL {
            talent[*d as usize] = p["talent"][d.name()].as_f64().unwrap_or(0.5);
        }
        let mut likes = [1.0; 9];
        for a in Activity::ALL {
            likes[*a as usize] = p["likes"][a.name()].as_f64().unwrap_or(1.0);
        }
        Style {
            talent,
            likes,
            start: or("start", 0.4),
            learn: or("learn", 1.0),
            quirks: quirks.filter_map(|q| Quirk::of(q.as_str()?)).collect(),
            spend: p["spend"]
                .as_str()
                .and_then(Spend::of)
                .unwrap_or(Spend::Balanced),
            wallet: text("wallet"),
            wallet_week: number(&p["wallet_week"]),
            range: or("range", 1.0),
            orbit: or("orbit", 0.5),
            target: text("target"),
            roam: text("roam"),
            session: or("session", 1.0),
            logins: or("logins", 1.0),
            shift: p["shift"].as_i64().unwrap_or(0),
            weekday: or("weekday", 1.0),
            weekend: or("weekend", 1.0),
            motivation: or("motivation", 0.7),
            daily_hours: p["daily_h"].as_f64(),
        }
    }

    pub fn has(&self, q: Quirk) -> bool {
        self.quirks.contains(&q)
    }

    pub fn likes(&self, a: Activity) -> f64 {
        self.likes[a as usize]
    }
}

/// `round(clamp(v, a, b), 3)`.
fn within(v: f64, a: f64, b: f64) -> f64 {
    round_to(clamp(v, a, b), 3)
}

/// The play style of a personality: the same for the same name, so that an old record gets a lasting one.
pub fn generate(p: &Value) -> Value {
    let archetype = p["archetype"].as_str();
    let seed = format!(
        "play|{}|{}",
        p["_name"].as_str().unwrap_or_default(),
        archetype.unwrap_or("None")
    );
    let archetype = archetype.unwrap_or("casual");
    let r = &mut Random::new(i64::from(crc32fast::hash(seed.as_bytes())));
    let tr = |k: &str| p["traits"][k].as_f64().unwrap_or(0.5);
    let t = |k: &str| tr(k) - 0.5;

    // Some are good at most things.
    let general = r.gauss(0.52, 0.13);
    let link = [
        0.1 * t("ambition") + 0.06 * t("patience"),
        0.14 * t("aggression") + 0.08 * t("rivalry"),
        -0.16 * t("risk") + 0.06 * t("patience"),
        0.18 * t("frugality") + 0.05 * t("patience"),
        0.06 * t("ambition") + 0.05 * t("patience"),
        0.2 * t("patience") + 0.06 * t("ambition"),
    ];
    let bias = talent_bias(archetype);
    let talent: [f64; 6] = std::array::from_fn(|d| {
        let v = general + bias[d] + link[d] + r.gauss(0.0, 0.15);
        within(v, 0.08, 0.98)
    });
    // One in eight knows the game already.
    let veteran = r.random() < 0.12;
    let start = round_to(
        if veteran {
            r.uniform(0.75, 0.95)
        } else {
            clamp(r.betavariate(2.2, 3.2), 0.12, 0.8)
        },
        3,
    );
    let learn = within(r.lognormvariate(0.0, 0.42), 0.3, 2.6);
    let quirks = draw_quirks(&tr, r);
    let has = |q| quirks.contains(&q);

    let mut likes =
        usual_likes(archetype).map(|v| within(v * r.lognormvariate(0.0, 0.3), 0.25, 2.6));
    for (a, f) in quirks.iter().filter_map(|q| q.boost()) {
        likes[a as usize] = within(likes[a as usize] * f, 0.15, 3.0);
    }
    let (frugal, patient) = (tr("frugality"), tr("patience"));
    let (styles, weights): (&[Spend], Vec<f64>) = if has(Quirk::Hoarder) {
        (&[Spend::Saver], vec![1.0])
    } else if has(Quirk::Shopaholic) {
        (&[Spend::Spender, Spend::Impulsive], vec![0.6, 0.4])
    } else {
        (
            Spend::ALL,
            vec![
                0.08 + 2.2 * frugal.powi(2),
                0.75,
                0.08 + 1.5 * (1.0 - frugal).powi(2),
                0.04 + 1.0 * (1.0 - frugal) * (1.0 - patient),
            ],
        )
    };
    let spend = r.choices(styles, &weights, 1)[0];
    let (wallet, week) = match r.random() {
        w if w < 0.045 => ("whale", Some((25000.0, 90000.0))),
        w if w < 0.2 => ("small", Some((2000.0, 8000.0))),
        _ => ("none", None),
    };
    let week = week.map_or(0, |(a, b)| r.uniform(a, b).round_ties_even() as i64);
    let loyal = f64::from(has(Quirk::MapLoyal));
    let roam = r.choices(
        &["wide", "local", "camper"],
        &[
            0.3 + 0.6 * (1.0 - patient),
            0.5,
            0.1 + 0.4 * patient + 0.5 * loyal,
        ],
        1,
    )[0];
    let rhythm = |binge: f64, short: f64| {
        if has(Quirk::Binge) {
            binge
        } else if has(Quirk::ShortSessions) {
            short
        } else {
            1.0
        }
    };
    let session = clamp(r.lognormvariate(0.0, 0.3), 0.45, 2.2) * rhythm(1.9, 0.5);
    let logins = clamp(r.lognormvariate(0.0, 0.42), 0.35, 2.4) * rhythm(0.55, 1.7);
    let range = within(r.lognormvariate(0.0, 0.22), 0.6, 1.6);
    let orbit = within(0.25 + 0.5 * tr("aggression") + r.gauss(0.0, 0.18), 0.0, 1.0);
    let target = r.choices(
        &["nearest", "weakest", "richest"],
        &[
            0.55,
            0.2 + 0.2 * (1.0 - tr("risk")),
            0.25 + 0.2 * tr("ambition"),
        ],
        1,
    )[0];
    let shift = *r.choice(&[-2, -1, -1, 0, 0, 0, 0, 1, 1, 2]);
    let weekends = has(Quirk::WeekendWarrior);
    let weekday = if weekends {
        0.4
    } else {
        within(r.gauss(1.0, 0.12), 0.7, 1.25)
    };
    let weekend = if weekends {
        2.1
    } else {
        within(r.gauss(1.1, 0.2), 0.6, 1.7)
    };
    let motivation = within(r.gauss(0.72, 0.12), 0.35, 0.95);
    let daily = if p["habit"].as_str() == Some("devoted") {
        r.uniform(6.0, 11.0)
    } else {
        let casual = if archetype == "casual" { 0.7 } else { 1.0 };
        r.uniform(2.5, 8.0) * (0.75 + 0.5 * tr("ambition")) * casual
    };
    let mut out = json!({
        "v": 1,
        "talent": named(Domain::ALL.iter().map(|d| d.name()), &talent),
        "start": start, "learn": learn,
        "likes": named(Activity::ALL.iter().map(|a| a.name()), &likes),
        "quirks": quirks.iter().map(|q| q.name()).collect::<Vec<_>>(),
        "spend": spend.name(), "wallet": wallet, "wallet_week": week, "range": range, "orbit": orbit, "target": target, "roam": roam,
        "session": round_to(session, 3), "logins": round_to(logins, 3), "shift": shift, "weekday": weekday, "weekend": weekend,
        "motivation": motivation, "daily_h": round_to(daily, 2),
    });
    out["summary"] = json!(summary(&Style::read(&out)));
    out
}

fn named(names: impl Iterator<Item = &'static str>, values: &[f64]) -> Value {
    names
        .zip(values)
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect::<Map<_, _>>()
        .into()
}

fn draw_quirks(tr: &impl Fn(&str) -> f64, r: &mut Random) -> Vec<Quirk> {
    let mut quirks: Vec<Quirk> = Vec::new();
    for &q in Quirk::ALL {
        let w = q.chance()
            * match q {
                Quirk::Kamikaze => 0.4 + 2.0 * tr("risk"),
                Quirk::Coward => 0.4 + 2.0 * (1.0 - tr("risk")),
                Quirk::LoneWolf => 0.3 + 2.0 * (1.0 - tr("sociability")),
                Quirk::Hoarder => 0.3 + 2.0 * tr("frugality"),
                Quirk::Shopaholic => 0.3 + 2.0 * (1.0 - tr("frugality")),
                Quirk::Afk => 0.4 + 1.6 * (1.0 - tr("ambition")),
                _ => 1.0,
            };
        if r.random() < w {
            quirks.push(q);
        }
    }
    for pair in [
        [Quirk::Kamikaze, Quirk::Coward],
        [Quirk::Nomad, Quirk::MapLoyal],
        [Quirk::Binge, Quirk::ShortSessions],
        [Quirk::Hoarder, Quirk::Shopaholic],
    ] {
        if pair.iter().all(|q| quirks.contains(q)) {
            let out = *r.choice(&pair);
            quirks.retain(|q| *q != out);
        }
    }
    r.shuffle(&mut quirks);
    quirks.truncate(2);
    quirks
}

/// The first of the largest, like Python's `max`.
fn first_max(v: &[f64]) -> usize {
    (0..v.len()).fold(0, |best, i| if v[i] > v[best] { i } else { best })
}

/// The play style in a sentence, for the panel.
pub fn summary(s: &Style) -> String {
    const GOOD_AT: [&str; 6] = [
        "killing aliens",
        "PvP fights",
        "staying alive",
        "spending wisely",
        "finding good maps",
        "staying focused",
    ];
    const LOVES: [&str; 9] = [
        "grinding",
        "quests",
        "PvP",
        "gates and modes",
        "exploring",
        "playing with others",
        "hanging out",
        "collecting and selling ore",
        "hunting boxes",
    ];
    let mut order: Vec<usize> = (0..9).collect();
    order.sort_by(|a, b| s.likes[*b].total_cmp(&s.likes[*a]));
    let best = first_max(&s.talent);
    let worst = first_max(&s.talent.map(|t| -t));
    let mut out = format!(
        "loves {} and {}, not into {}; good at {}, weak at {}; {} spender",
        LOVES[order[0]],
        LOVES[order[1]],
        LOVES[order[8]],
        GOOD_AT[best],
        GOOD_AT[worst],
        s.spend.name()
    );
    match s.wallet.as_str() {
        "whale" => out += ", pays a lot",
        "small" => out += ", buys small uridium packs",
        _ => {}
    }
    if !s.quirks.is_empty() {
        let all: Vec<String> = s
            .quirks
            .iter()
            .map(|q| q.name().replace('_', " "))
            .collect();
        out = format!("{out}; {}", all.join(", "));
    }
    out
}

// ------------------------------------------------------------ the state
/// `k.play`: how the pilot does now.
#[derive(Clone, Debug, Default)]
pub struct PlayState {
    pub skill: [f64; 6],
    /// Hours of practice.
    pub practice: [f64; 6],
    pub motivation: f64,
    /// Seconds played on each map.
    pub maps: Map<String, Value>,
    /// On a break until then.
    pub break_until: f64,
    /// The last uridium pack.
    pub paid: f64,
    /// Made for a new record: its time starts with its first decision or login.
    fresh: bool,
    /// What it feels like doing today.
    pub theme: Option<Activity>,
    pub form: f64,
    pub login: Option<f64>,
    /// How much of the ore it bothers with in this session.
    pub ore: Option<f64>,
    pub auction: Option<bool>,
    pub sold: Option<f64>,
    /// Its last break.
    pub rested: Option<f64>,
    /// Map -> its last deaths there.
    pub deaths: Map<String, Value>,
    /// Map -> avoided until.
    pub avoid: Map<String, Value>,
    /// Closed sessions: end, length.
    pub days: Option<Vec<(f64, f64)>>,
    /// When the motivation was last brought back toward the usual one.
    pub relaxed: Option<f64>,
    /// The level, and the time played when it was reached.
    pub level_seen: Option<(i64, f64)>,
}

impl PlayState {
    pub fn load(k: &Value, style: &Style, now: f64) -> PlayState {
        let p = &k["play"];
        if p["v"].as_i64() != Some(1) {
            return PlayState::start(k, style, now);
        }
        let per = |table: &Value| -> [f64; 6] {
            std::array::from_fn(|d| number(&table[Domain::ALL[d].name()]))
        };
        let table = |v: &Value| v.as_object().cloned().unwrap_or_default();
        PlayState {
            skill: per(&p["skill"]),
            practice: per(&p["xp"]),
            motivation: number(&p["motivation"]),
            maps: table(&p["maps"]),
            break_until: number(&p["brk"]),
            paid: p["paid"].as_f64().unwrap_or(now),
            fresh: false,
            theme: p["theme"].as_str().and_then(Activity::of),
            form: p["form"].as_f64().unwrap_or(1.0),
            login: p["login"].as_f64().filter(|t| *t != 0.0),
            ore: p["ore"].as_f64(),
            auction: p["auction"].as_bool(),
            sold: p["sold"].as_f64(),
            rested: p["rested"].as_f64(),
            deaths: table(&p["deaths"]),
            avoid: table(&p["avoid"]),
            days: p["days"]
                .as_array()
                .map(|all| all.iter().map(|d| (number(&d[0]), number(&d[1]))).collect()),
            relaxed: p["mt"].as_f64().filter(|t| *t != 0.0),
            level_seen: p["lv_seen"].as_i64().map(|l| (l, number(&p["lv_on"]))),
        }
    }

    /// The first time: the hours an old record already played count as practice.
    fn start(k: &Value, style: &Style, now: f64) -> PlayState {
        let hours = number(&k["stats"]["duration_sec"]) / 3600.0 * 0.5;
        PlayState {
            practice: [round_to(hours, 2); 6],
            skill: style.talent.map(|t| {
                let gap = t * (1.0 - style.start) * (-style.learn * hours / PRACTICE_HOURS).exp();
                round_to(t - gap, 4)
            }),
            motivation: style.motivation,
            paid: now,
            fresh: true,
            form: 1.0,
            ..PlayState::default()
        }
    }

    pub fn save(&self) -> Value {
        let names = || Domain::ALL.iter().map(|d| d.name());
        let mut out = json!({
            "v": 1, "xp": named(names(), &self.practice), "motivation": self.motivation, "maps": self.maps, "brk": self.break_until,
            "paid": self.paid, "theme": self.theme.map(Activity::name), "form": self.form, "skill": named(names(), &self.skill),
        });
        let mut put = |key: &str, v: Option<Value>| {
            if let Some(v) = v {
                out[key] = v;
            }
        };
        put("mt", self.relaxed.map(Value::from));
        put("login", self.login.map(Value::from));
        put("ore", self.ore.map(Value::from));
        put("auction", self.auction.map(Value::from));
        put("sold", self.sold.map(Value::from));
        put("rested", self.rested.map(Value::from));
        put(
            "deaths",
            (!self.deaths.is_empty()).then(|| json!(self.deaths)),
        );
        put("avoid", (!self.avoid.is_empty()).then(|| json!(self.avoid)));
        put("days", self.days.as_ref().map(|d| json!(d)));
        put("lv_seen", self.level_seen.map(|l| json!(l.0)));
        put("lv_on", self.level_seen.map(|l| json!(l.1)));
        out
    }
}

/// A draw between 0 and 1 that stays the same for the same text.
pub(crate) fn lasting(text: &str) -> f64 {
    f64::from(crc32fast::hash(text.as_bytes())) / 4_294_967_295.0
}

/// The same, in thousandths.
fn lasting_1000(text: &str) -> f64 {
    f64::from(crc32fast::hash(text.as_bytes()) % 1000) / 999.0
}

/// A key as Python's `str(map)`.
fn seconds(all: &Map<String, Value>, map: i64) -> f64 {
    all.get(&map.to_string()).map_or(0.0, number)
}

impl Bot {
    pub(crate) fn begin(&mut self, now: f64) {
        if std::mem::take(&mut self.play.fresh) {
            self.play.paid = now;
        }
    }

    /// The panel changed the play style of the record.
    pub fn restyle(&mut self) {
        self.style = Style::of(&mut self.k["personality"]);
    }

    pub fn has(&self, q: Quirk) -> bool {
        self.style.has(q)
    }

    pub fn likes(&self, a: Activity) -> f64 {
        self.style.likes(a)
    }

    pub fn skill(&self, d: Domain) -> f64 {
        self.play.skill[d as usize]
    }

    /// The distance it fights at.
    pub fn combat_distance(&self, laser_range: f64) -> f64 {
        let usual = 280.0 + 300.0 * (1.0 - self.trait_of("aggression"));
        (usual * self.style.range).min(laser_range - 60.0)
    }

    // ------------------------------------------------------------ learning
    /// `dt` seconds of a goal: the skill moves toward the talent, fast at first.
    pub fn practice(&mut self, goal: &str, dt: f64) {
        let Some(mut w) = training(goal).filter(|_| dt > 0.0) else {
            return;
        };
        w[Domain::Focus as usize] += 0.15;
        let hours = dt / 3600.0;
        for (d, k) in w.into_iter().enumerate().filter(|(_, k)| *k > 0.0) {
            self.play.practice[d] += hours * k;
            let gap = self.style.talent[d] - self.play.skill[d];
            if gap > 0.0 {
                self.play.skill[d] +=
                    gap * (1.0 - (-self.style.learn * hours * k / PRACTICE_HOURS).exp());
            }
        }
        let map = self.map();
        if matches!(goal, "grinding" | "quest" | "group") && map != 0 {
            let all = &mut self.play.maps;
            all.insert(map.to_string(), json!(seconds(all, map) + dt));
            if all.len() > 12 {
                forget_least(all, number);
            }
        }
    }

    // ------------------------------------------------------------ effects
    /// The share of the hunting speed its equipment allows that it reaches.
    pub fn combat_efficiency(&self) -> f64 {
        (0.55 + 0.9 * self.skill(Domain::Combat))
            * (0.82 + 0.36 * self.skill(Domain::Focus))
            * self.play.form
            * if self.has(Quirk::BoxHunter) { 0.8 } else { 1.0 }
            * if self.has(Quirk::Afk) { 0.85 } else { 1.0 }
    }

    /// The share of the cargo boxes it bothers to pick up.
    pub fn cargo_care(&self) -> f64 {
        let k = self.play.ore.unwrap_or(1.0);
        if self.has(Quirk::OreTrader) {
            return 1.25 * k;
        }
        let care =
            -0.55 + 1.1 * self.likes(Activity::Trade) / 1.3 + 0.3 * self.skill(Domain::Economy);
        clamp(care, 0.03, 1.15) * k
    }

    /// Does a full hold end its hunt?
    pub fn wants_to_sell(&mut self, cargo_fill: f64) -> bool {
        if cargo_fill < 0.97 || !(self.cargo_care() >= 0.5 || self.has(Quirk::OreTrader)) {
            return false;
        }
        if self.now() - self.play.sold.unwrap_or(0.0) < self.sell_gap() / 3.0 {
            // Full again in minutes: it leaves the cheap ore for this session.
            self.play.ore = Some((self.play.ore.unwrap_or(1.0) * 0.7).max(0.25));
            return false;
        }
        true
    }

    pub fn box_factor(&self) -> f64 {
        if self.has(Quirk::BoxHunter) {
            2.2
        } else {
            0.4 + 0.6 * self.likes(Activity::Collect)
        }
    }

    fn daring(&self, kamikaze: f64, coward: f64, other: f64) -> f64 {
        if self.has(Quirk::Kamikaze) {
            kamikaze
        } else if self.has(Quirk::Coward) {
            coward
        } else {
            other
        }
    }

    /// Multiplies the risk of dying against the aliens.
    pub fn death_factor(&self) -> f64 {
        (1.75 - 1.4 * self.skill(Domain::Survival)) * self.daring(1.6, 0.6, 1.0)
    }

    pub fn pvp_skill_factor(&self) -> f64 {
        0.55 + 0.95 * self.skill(Domain::Pvp)
    }

    /// Added to the hull ratio at which it flees.
    pub fn flee_shift(&self) -> f64 {
        let shift = if self.has(Quirk::Coward) {
            0.18
        } else if self.has(Quirk::Kamikaze) {
            -0.15
        } else {
            0.0
        };
        -0.1 * (1.0 - self.skill(Domain::Survival)) + shift
    }

    pub fn thrift(&self) -> f64 {
        let hoards = if self.has(Quirk::Hoarder) { 0.25 } else { 0.0 };
        let style = self.style.spend.pick([0.2, 0.0, -0.2, -0.3]);
        clamp(self.trait_of("frugality") + style + hoards, 0.0, 1.0)
    }

    /// The chance of buying something else than the best.
    pub fn impulse_chance(&self) -> f64 {
        let style = self.style.spend.pick([0.02, 0.05, 0.1, 0.22]);
        let shops = if self.has(Quirk::Shopaholic) {
            0.12
        } else {
            0.0
        };
        style + 0.2 * (1.0 - self.skill(Domain::Economy)).powf(1.5) + shops
    }

    /// The hours of income it saves for, and how good next to its goal a smaller purchase must be.
    pub fn shop_horizon(&self) -> (f64, f64) {
        self.style
            .spend
            .pick([(8.0, 0.9), (2.5, 0.7), (0.8, 0.45), (0.4, 0.3)])
    }

    /// Added to how full the hold must be for selling.
    pub fn sell_shift(&self) -> f64 {
        let early = if self.has(Quirk::OreTrader) {
            -0.2
        } else {
            0.0
        };
        early + 0.25 * (1.0 - self.skill(Domain::Focus)).powi(2)
    }

    /// Multiplies what a map is worth for it: it misjudges, has its habits and a favourite.
    pub fn map_bias(&self, map: i64, now: f64) -> f64 {
        let window = (now / 21600.0).floor() as i64;
        let u = lasting(&format!("{}|{map}|{window}", self.name()));
        let noise = ((u - 0.5) * 2.2 * (1.0 - self.skill(Domain::Navigation))).exp();
        let total: f64 = self.play.maps.values().map(number).sum();
        let mut favourite = 1.0;
        if total > 1800.0 {
            let loyal = if self.has(Quirk::MapLoyal) {
                0.9
            } else if self.has(Quirk::Nomad) {
                0.0
            } else {
                0.35
            };
            favourite = 1.0 + loyal * (seconds(&self.play.maps, map) / total);
        }
        if self.has(Quirk::Nomad) && map == self.map() {
            favourite *= 0.85;
        }
        if self.avoids(map, now) {
            favourite *= 0.2;
        }
        let links = &self.catalog().links;
        if links.map_class(map) == "X-4" || links.name(map).starts_with("4-") {
            favourite *= if self.has(Quirk::Coward) {
                0.5
            } else if self.has(Quirk::Kamikaze) || self.has(Quirk::PortalCamper) {
                1.2
            } else {
                1.0
            };
        }
        noise * favourite
    }

    /// Multiplies a goal's score: how much it enjoys it, and today.
    pub fn goal_factor(&self, goal: &str) -> f64 {
        let Some(a) = activity_of(goal) else {
            return 1.0;
        };
        let mut f = self.likes(a).powf(0.8);
        if self.play.theme == Some(a) {
            f *= 1.45;
        }
        if goal == "resting" && self.has(Quirk::Afk) {
            f *= 1.3;
        }
        f
    }

    // ------------------------------------------------------------ sessions
    /// A new session: the day's form and theme, the uridium packs.
    pub fn on_login(&mut self, now: f64) {
        self.relax(now);
        self.play.login = Some(now);
        self.play.ore = Some(1.0);
        self.play.auction = Some(self.r.random() < self.interest("auction"));
        let unfocused = 1.0 - self.skill(Domain::Focus);
        self.play.form = within(self.r.gauss(1.0, 0.08 + 0.14 * unfocused), 0.6, 1.4);
        self.play.theme = (self.r.random() < 0.6).then(|| {
            let all = &Activity::ALL[..6];
            let weights: Vec<f64> = all.iter().map(|a| self.style.likes(*a).powf(2.5)).collect();
            self.r.choices(all, &weights, 1)[0]
        });
        self.topup(now, Some(WEEK));
    }

    /// The uridium packs since the last one, for `cap` seconds at most (the server may have been off for a month).
    pub fn topup(&mut self, now: f64, cap: Option<f64>) {
        let week = self.style.wallet_week;
        if week == 0.0 {
            return;
        }
        let span = now - self.play.paid;
        let due = week * cap.map_or(span, |c| c.min(span)) / WEEK;
        if due >= 0.25 * week {
            let n = due as i64;
            self.k["uridium"] = json!(self.uridium() + n);
            self.count("wallet_uridium", n);
            self.play.paid = now;
            self.play.motivation = clamp(self.play.motivation + 0.05, 0.0, 1.0);
            self.event_at("topup", now, json!({"uridium": n}));
        }
    }

    /// The end of the session, within what is left of its play time of the day.
    pub fn cap_session(&mut self, now: f64, end: f64) -> f64 {
        if self.style.daily_hours.is_none() {
            return end;
        }
        let left = self.daily_left(now) * self.r.uniform(1.0, 1.25);
        end.min(now + left.max(900.0))
    }

    pub fn session_factor(&self) -> f64 {
        self.style.session * (0.65 + 0.6 * self.play.motivation)
    }

    /// Multiplies the tendency to log in.
    pub fn online_factor(&mut self, now: f64) -> f64 {
        if now < self.play.break_until {
            return 0.0;
        }
        if self.style.daily_hours.is_some() && self.daily_left(now) <= 0.0 {
            return 0.03;
        }
        let day = pytime::localtime(now.floor() as i64).map_or(0, |t| pytime::weekday(t.at.date()));
        let habit = if day >= 5 {
            self.style.weekend
        } else {
            self.style.weekday
        };
        habit * self.style.logins * (0.4 + 0.85 * self.play.motivation)
    }

    /// What an event does to the motivation; a death also teaches.
    pub(crate) fn on_event(&mut self, kind: &str, fields: &Value) {
        let by = match kind {
            "level" => 0.04,
            "new_ship" => 0.08,
            "purchase" => 0.008,
            "i_killed" | "friend_accept" | "auction_won" => 0.02,
            "quest_done" => 0.012,
            "gate_done" | "joined_clan" => 0.05,
            "mode_done" => 0.03,
            "joined_group" => 0.01,
            "gate_lost" => -0.06,
            "fled" => -0.01,
            "death" => {
                let base = if truthy(&fields["killer"]) {
                    -0.05
                } else {
                    -0.025
                };
                let by = base * (1.4 - 0.8 * self.skill(Domain::Survival));
                self.after_death(fields["killer"].as_str().unwrap_or_default());
                by
            }
            _ => return,
        };
        self.play.motivation = clamp(self.play.motivation + by, 0.02, 1.0);
    }

    fn after_death(&mut self, killer: &str) {
        let now = self.now();
        let map = self.map().to_string();
        let deaths = &mut self.play.deaths;
        let before = deaths.get(&map).and_then(Value::as_array);
        let mut recent: Vec<f64> = before
            .into_iter()
            .flatten()
            .map(number)
            .filter(|t| now - t < 1800.0)
            .collect();
        recent.push(now);
        let from = recent.len().saturating_sub(4);
        deaths.insert(map.clone(), json!(recent[from..]));
        if deaths.len() > 8 {
            forget_least(deaths, |v| {
                let all = v.as_array().into_iter().flatten();
                all.map(number).fold(f64::NEG_INFINITY, f64::max)
            });
        }
        let [risk, patience, aggression, rivalry] =
            ["risk", "patience", "aggression", "rivalry"].map(|t| self.trait_of(t));
        let careful = (1.0 - risk) * (0.5 + self.skill(Domain::Survival));
        let killed = !killer.is_empty();
        let kept_dying = recent.len() >= 2
            && self.r.random() < 0.35 + 0.6 * careful
            && !self.has(Quirk::Kamikaze);
        if kept_dying || killed && (self.has(Quirk::Coward) || self.r.random() < 0.5 * careful) {
            let until = now + self.r.uniform(1800.0, 5400.0) * (0.6 + careful);
            self.play.avoid.insert(map, json!(until));
        }
        if self.r.random() < 0.12 + 0.15 * (1.0 - patience) {
            self.force("resting", 0.5, 900.0, json!({}), now);
        }
        if killed && self.play.motivation < 0.5 && self.r.random() < 0.3 * (1.0 - patience) + 0.1 {
            // Fed up: logs off soon.
            self.session_end = self.session_end.min(now + self.r.uniform(60.0, 400.0));
        }
        let revenge = 1.7 * aggression * rivalry * self.likes(Activity::Pvp).powf(0.7);
        if killed && self.r.random() < revenge.min(0.9) {
            let duration = self.r.uniform(900.0, 2400.0);
            self.force("pvp", 0.6 + 0.6 * aggression, duration, json!({}), now);
            self.memory.event(killer, "insult", now, 0.5);
        }
    }

    /// How long it sticks to a goal, in times the goal's minimum: never twice the same.
    pub fn commit_factor(&mut self) -> f64 {
        let v = self.r.gauss(0.0, 0.45).exp() * (0.6 + 0.9 * self.trait_of("patience"));
        clamp(v, 0.35, 4.0)
    }

    /// How many items one trip to the shop buys.
    pub fn trip_items(&mut self, most: i64) -> i64 {
        let (lo, hi) = self.style.spend.pick([(1, 2), (1, 5), (3, 10), (5, most)]);
        self.r.randint(lo, hi).min(most)
    }

    /// The share of the credits and the uridium it never spends.
    pub fn reserve(&self) -> (f64, f64) {
        if self.has(Quirk::Hoarder) {
            return (0.55, 0.85);
        }
        let k = self.style.spend.pick([0.35, 0.08, 0.03, 0.0]);
        (k, (k * 1.5f64).min(0.9))
    }

    /// How much better or worse than it is it thinks an item is, for a few hours.
    pub fn misjudge(&self, loot: &str) -> f64 {
        let window = (self.now() / 10800.0).floor() as i64;
        let u = lasting(&format!("{}|{loot}|{window}", self.name()));
        ((u - 0.5) * 3.0 * (1.0 - self.skill(Domain::Economy)).powf(1.3)).exp()
    }

    /// How much it bothers with the auction or the Skylab (0 to 1).
    pub fn interest(&self, what: &str) -> f64 {
        let u = lasting_1000(&format!("{}|{what}", self.name()));
        let economy = self.style.talent[Domain::Economy as usize];
        let (base, never) = match what {
            "auction" => {
                let trades = (self.likes(Activity::Trade) / 1.5).min(1.0);
                (0.05 + 0.6 * trades + 0.3 * economy - 0.15, 0.4)
            }
            "skylab" => (
                0.15 + 0.5 * economy + 0.25 * self.trait_of("patience"),
                0.25,
            ),
            _ => (0.5, 0.2),
        };
        if u < never {
            return 0.0;
        }
        clamp(base * (0.5 + (u - never) / (1.0 - never)), 0.0, 1.0)
    }

    /// Never opens a topic in the chat, but answers.
    pub fn quiet(&mut self) -> bool {
        if let Some(q) = self.k["personality"]["play"]["quiet"].as_bool() {
            return q;
        }
        let shy = (1.0 - self.trait_of("talkativeness")).powi(2);
        let u = lasting_1000(&format!("{}|quiet", self.name()));
        let alone = if self.has(Quirk::LoneWolf) { 0.2 } else { 0.0 };
        let social = (1.5 - self.likes(Activity::Social)).max(0.15);
        let q = u < 0.7 * shy * social + alone;
        self.k["personality"]["play"]["quiet"] = json!(q);
        q
    }

    /// The level from which it knows the advanced extras.
    pub fn gadget_level(&self) -> i64 {
        4 + (8.0 * (1.0 - self.skill(Domain::Economy))).round_ties_even() as i64
    }

    /// The least time between two sales of ore.
    pub fn sell_gap(&self) -> f64 {
        if self.has(Quirk::OreTrader) {
            return 480.0;
        }
        60.0 * (12.0 + 30.0 * self.trait_of("patience"))
            * (1.4 - 0.4 * self.likes(Activity::Trade).min(1.5))
    }

    pub fn avoids(&self, map: i64, now: f64) -> bool {
        now < seconds(&self.play.avoid, map)
    }

    pub fn rest_minutes(&mut self) -> f64 {
        let afk = if self.has(Quirk::Afk) { 2.5 } else { 1.0 };
        self.r.uniform(4.0, 14.0) * (0.6 + 0.5 * self.likes(Activity::Rest)) * afk
    }

    /// Seconds online in the last 24 hours.
    pub fn played_today(&mut self, now: f64) -> f64 {
        let days = self.play.days.get_or_insert_default();
        days.retain(|d| d.0 > now - DAY);
        let closed: f64 = days.iter().map(|d| d.1).sum();
        let running = self.play.login.filter(|_| self.online);
        closed + running.map_or(0.0, |t| now - t)
    }

    pub fn daily_left(&mut self, now: f64) -> f64 {
        self.style.daily_hours.unwrap_or(0.0) * 3600.0 - self.played_today(now)
    }

    /// Multiplies the wish to pay for a quick repair.
    pub fn repair_urge(&self) -> f64 {
        let whale = if self.style.wallet == "whale" {
            2.0
        } else {
            1.0
        };
        self.style.spend.pick([0.4, 1.0, 1.9, 2.4]) * whale
    }

    /// The motivation goes back toward the pilot's own, half of the way in a day.
    fn relax(&mut self, now: f64) {
        let t = self.play.relaxed.unwrap_or(now);
        if now > t {
            let f = 0.5f64.powf((now - t) / DAY);
            let usual = self.style.motivation;
            self.play.motivation = usual + (self.play.motivation - usual) * f;
        }
        self.play.relaxed = Some(now);
    }

    /// Hours without a new level lower the motivation; one that is fed up takes a break of a few days.
    pub fn on_logout(&mut self, now: f64) {
        self.relax(now);
        if let Some(login) = self.play.login.take() {
            let days = self.play.days.get_or_insert_default();
            days.push((now, now - login));
        }
        let (level, played) = (self.level(), self.stat("duration_sec"));
        match self.play.level_seen {
            Some((seen, since)) if level <= seen => {
                if played - since > 8.0 * 3600.0 {
                    self.play.motivation = clamp(self.play.motivation - 0.04, 0.02, 1.0);
                    self.play.level_seen = Some((seen, played));
                }
            }
            _ => self.play.level_seen = Some((level, played)),
        }
        if self.play.motivation < 0.22 && self.r.random() < 0.5 {
            self.play.break_until = now + self.r.uniform(1.0, 4.0) * DAY;
            self.play.motivation = self.style.motivation;
            self.count("break", 1);
            let days = round_to((self.play.break_until - now) / DAY, 1);
            self.event_at("break", now, json!({"days": days}));
        }
        self.play.theme = None;
    }
}

/// Drops the entry of the least worth, the first of them.
fn forget_least(all: &mut Map<String, Value>, worth: impl Fn(&Value) -> f64) {
    let least = all
        .iter()
        .min_by(|a, b| worth(a.1).total_cmp(&worth(b.1)))
        .map(|(k, _)| k.clone());
    if let Some(k) = least {
        all.shift_remove(&k);
    }
}
