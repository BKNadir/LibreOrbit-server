//! What a message asks of the bots (`speech.intent`), what a moderator punishes (`moderation.py`, `llm.harmful`) and the administrator's
//! warnings (`admin_warnings.py`): expressions of every language.

use super::text::{around, bare, dotless, loose, whole};
use crate::gear::list;
use crate::languages::LANGUAGES;
use regex::Regex;
use std::collections::BTreeSet;
use std::sync::LazyLock;

/// The words of every language's file for an intent.
fn words(part: &str, name: &str) -> Vec<&'static str> {
    let all = LANGUAGES.iter().flat_map(|l| match name {
        "" => list(&l.data[part]),
        name => list(&l.data[part][name]),
    });
    all.filter_map(|w| w.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// An expression, or the languages' words.
struct Asked {
    rx: fancy_regex::Regex,
    words: Option<Regex>,
}

impl Asked {
    fn new(rx: &str, name: &str) -> Asked {
        let all: Vec<String> = words("intent", name)
            .iter()
            .map(|w| regex::escape(w))
            .collect();
        Asked {
            rx: around(&format!("(?i){}", dotless(rx))),
            words: (!all.is_empty()).then(|| loose(&whole(&all.join("|")))),
        }
    }

    /// `text`: without the Turkish i.
    fn is_in(&self, text: &str) -> bool {
        self.rx.is_match(text).unwrap_or(false)
            || self.words.as_ref().is_some_and(|w| w.is_match(text))
    }
}

static GREETING: LazyLock<Asked> = LazyLock::new(|| {
    let rx = r"\b(selam|slm|sa|merhaba|mrb|hi|hello|hey|yo|selamun|naber|nbr)\b";
    Asked::new(rx, "greeting")
});
static HELP: LazyLock<Asked> = LazyLock::new(|| {
    let rx = r"(yard[ıi]m|help|destek|imdat|kurtar|sald[ıi]r[ıi]yor|vuruyor|attack)";
    Asked::new(rx, "assist")
});
static COME: LazyLock<Regex> =
    LazyLock::new(|| loose(r"\bgel(in|sene|senize|ir ?misin|ebilir ?misin)?\b"));
static GROUP: LazyLock<Asked> = LazyLock::new(|| {
    let rx = concat!(
        r"\b(grup|group|party|parti|team ?up|teaming|tak[ıi]m (kural[ıi]m|kurmak|olal[ıi]m|ol)|together|duo|join me|",
        r"birlikte|beraber)\b"
    );
    Asked::new(rx, "group")
});
static CLAN: LazyLock<Asked> = LazyLock::new(|| {
    let rx = r"\b(clan|clans|klan|klana|klanin|klanım|klanim|guild|recruit\w*)\b";
    Asked::new(rx, "clan")
});
static FRIEND: LazyLock<Asked> = LazyLock::new(|| {
    let rx = concat!(
        r"\b(add me|add u|adding (you|u)|friend ?req\w*|be friends|friend me|ekle beni|arkada[sş] ?ol\w*|",
        r"arkada[sş]l[ıi]k)\b"
    );
    Asked::new(rx, "friend")
});
static FOLLOW: LazyLock<Asked> = LazyLock::new(|| {
    let rx = concat!(
        r"\b(come (to|here|over|with)|follow me|where (are|r) (you|u)(?! from)|where u at|wya|meet (me|at|on)|nerdesin|",
        r"neredesin|gel (buraya|yan[ıi]ma)|beni takip)\b"
    );
    Asked::new(rx, "followup")
});
static DUEL: LazyLock<Asked> = LazyLock::new(|| {
    let rx = concat!(
        r"\b(duel|duels|duello|1v1|1 v 1|1vs1|fight me|pvp me|come fight|who wants to fight|kapışalım|kapisalim|",
        r"kapış|dövüşelim|dovusalim|vs at)\b"
    );
    Asked::new(rx, "duel")
});
static GATE: LazyLock<Regex> = LazyLock::new(|| {
    loose(concat!(
        r"\b(lf\d?m?|looking for|need|needs|fill\w*|join|who|anyone|inv\w*|come|lazım|lazim|gelen|kim|var m[ıi])\b.*",
        r"\b(hades|(?-i:LoW|LOW)|legends? of war|qz|quarantine|gates?|kap[ıi]\w*|zeta|kappa|lambda|kuiper|kronos|delta|epsilon)\b|",
        r"\b(hades|(?-i:LoW|LOW)|qz|kap[ıi]\w*)\s+(i[çc]in|fill\w*|lf\w*)\b"
    ))
});
static QUEST: LazyLock<Asked> = LazyLock::new(|| {
    let rx = r"\b(quest|quests|mission|missions|g[öo]rev\w*)\b";
    Asked::new(rx, "quest")
});
static PVP: LazyLock<Asked> = LazyLock::new(|| {
    let rx = concat!(
        r"\b(attack\w*|camp\w*|enem\w*|gank\w*|kill(ing|s)? me|hunting me|pvp|player|players|mmo|eic|vru|",
        r"sald[ıi]r\w*|vuruyor|kurtar|d[üu][şs]man)\b"
    );
    Asked::new(rx, "pvp")
});
static PRIVATE: LazyLock<Asked> = LazyLock::new(|| {
    let rx = concat!(
        r"\b(pm me|dm me|msg me|message me|whisper me|private message|private msg|send me (a )?(pm|dm|msg|message)|",
        r"pm at|[öo]zelden yaz|[öo]zel mesaj|fısılda|fisilda)\b"
    );
    Asked::new(rx, "special")
});
static INSULT: LazyLock<Asked> = LazyLock::new(|| {
    let rx = r"\b(noob|nub|ez|ezik|aptal|salak|gerizekal[ıi]|beceriksiz|loser|trash|çöp|cop|bot)\b";
    Asked::new(rx, "insult")
});
static THANKS: LazyLock<Asked> = LazyLock::new(|| {
    let rx = r"\b(sa[gğ]ol|te[sş]ekk|t[sş]k|eyv|thanks|thx|ty)\b";
    Asked::new(rx, "thanks")
});
static QUESTION: LazyLock<Asked> = LazyLock::new(|| {
    let rx = concat!(
        r"\?\s*$|\b(ne|neden|niye|nas[ıi]l\w*|nere\w*|nerde\w*|hangi\w*|kim(ler)?|ka[çc](ta|[ıi]nc[ıi]|ar)?|what|how|why|where|which|",
        r"who|when)\b|\b(m[ıiuü])(s[ıiuü]n(.z)?|y[ıiuü]m|y[ıiuü]z|d[ıiuü]r)?\b"
    );
    Asked::new(rx, "question")
});
static MAP: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| around(r"(?i)\b([1-5])\s*[-xX/]\s*([1-8]|bl)(?![\d])"));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Intent {
    Assist,
    Group,
    Clan,
    Friend,
    Follow,
    Duel,
    /// Help with a quest: a group.
    Quest,
    /// "Write to me in private."
    Private,
    /// Pilots for a gate.
    Gate,
    Insult,
    Greeting,
    Thanks,
    Question,
}

impl Intent {
    pub fn name(self) -> &'static str {
        match self {
            Intent::Assist => "assist",
            Intent::Group => "group",
            Intent::Clan => "clan",
            Intent::Friend => "friend",
            Intent::Follow => "followup",
            Intent::Duel => "duel",
            Intent::Quest => "quest",
            Intent::Private => "special",
            Intent::Gate => "gate",
            Intent::Insult => "insult",
            Intent::Greeting => "greeting",
            Intent::Thanks => "thanks",
            Intent::Question => "question",
        }
    }

    /// A request that is decided and carried out.
    pub fn request(self) -> bool {
        use Intent::*;
        matches!(
            self,
            Group | Clan | Friend | Follow | Duel | Quest | Private | Gate
        )
    }
}

/// The first map named, "2-3".
pub fn map_in(text: &str) -> Option<String> {
    let c = MAP.captures(text).ok()??;
    Some(format!("{}-{}", &c[1], c[2].to_uppercase()))
}

/// What the message is about, and the map it names.
pub fn intent(text: &str) -> (Option<Intent>, Option<String>) {
    let map = map_in(text);
    let text = &dotless(text);
    let help = HELP.is_in(text);
    let found = if FOLLOW.is_in(text) || map.is_some() && COME.is_match(text) && !help {
        Some(Intent::Follow)
    } else if PRIVATE.is_in(text) {
        Some(Intent::Private)
    } else if DUEL.is_in(text) {
        Some(Intent::Duel)
    } else if GATE.is_match(text) {
        Some(Intent::Gate)
    } else if help && QUEST.is_in(text) && !PVP.is_in(text) {
        Some(Intent::Quest)
    } else if help {
        Some(Intent::Assist)
    } else {
        let order = [
            (Intent::Group, &GROUP),
            (Intent::Clan, &CLAN),
            (Intent::Friend, &FRIEND),
            (Intent::Insult, &INSULT),
            (Intent::Thanks, &THANKS),
            (Intent::Greeting, &GREETING),
            (Intent::Question, &QUESTION),
        ];
        order.iter().find(|(_, a)| a.is_in(text)).map(|x| x.0)
    };
    (found, map)
}

// ------------------------------------------------------------ the moderators
static LINK: LazyLock<Regex> = LazyLock::new(|| {
    loose(r"(https?://|www\.|discord\.gg|\b[\w-]+\.(com|net|org|gg|io|ru|tr|de)\b)")
});
/// Words of the insults that are ordinary chat: "any bots here?", "ez farm".
static NOT_INSULT: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| around(r"(?i)(?<!\w)(bots?|ez|cop|malo|ru[iıİ]m|nul)(?!\w)"));
static HARMFUL: LazyLock<Regex> = LazyLock::new(|| {
    loose(concat!(
        r"\b(kys|kill (your|ur)self|killyourself|shoot (your|ur)self|hang (your|ur)self|end (your|ur) life|",
        r"better off dead|wish (you|u) (were )?dead|hope (you|u) die|",
        r"(go )?die\b|suicide|cancer|retard\w*|f[a4]g\w*|n[i1]gg\w*|whore|slut|rape\w*|nazi|hitler)"
    ))
});
static HARMFUL_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    let all = words("harmful", "").into_iter().map(|w| {
        let w = bare(w);
        if w.contains('\\') {
            w
        } else {
            regex::escape(&w)
        }
    });
    let all = all.collect::<Vec<_>>().join("|");
    Regex::new(&whole(&all)).expect("harmful words")
});
/// Only as written: without their accents they are ordinary chat.
static HARMFUL_EXACT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let all: Vec<String> = words("harmful_exact", "")
        .iter()
        .map(|w| regex::escape(&w.to_lowercase()))
        .collect();
    let rx = || Regex::new(&whole(&all.join("|"))).expect("harmful words");
    (!all.is_empty()).then(rx)
});

pub fn has_link(text: &str) -> bool {
    LINK.is_match(&dotless(text))
}

pub fn harmful(text: &str) -> bool {
    let exact = HARMFUL_EXACT.as_ref();
    HARMFUL.is_match(&dotless(text))
        || HARMFUL_WORDS.is_match(&bare(text))
        || exact.is_some_and(|rx| rx.is_match(&text.to_lowercase()))
}

pub fn insulting(text: &str) -> bool {
    harmful(text) || intent(&NOT_INSULT.replace_all(text, " ")).0 == Some(Intent::Insult)
}

// ------------------------------------------------------------ the administrator
fn stems(all: &[&str]) -> Regex {
    let all: Vec<String> = all.iter().map(|w| regex::escape(&bare(w))).collect();
    let rx = format!(r"(?:^|\W)(?:{})", all.join("|"));
    Regex::new(&rx).expect("stems")
}

/// Alone, a warning.
#[rustfmt::skip]
static STRONG: LazyLock<Regex> = LazyLock::new(|| stems(&[
    "warn", "ban", "mute", "rules", "last time", "cut it out", "not allowed", "uyari", "uyariyorum", "son kez", "kural", "sustur",
    "yasak", "verwarn", "regel", "advertencia", "regla", "avertissement", "regle", "interdit", "ostrzez", "zasad", "aviso", "regra",
    "proibido", "предупрежд", "правил", "бан", "нельзя",
]));
/// A warning only beside a topic.
#[rustfmt::skip]
static WEAK: LazyLock<Regex> = LazyLock::new(|| stems(&[
    "stop", "quit", "dont", "don't", "do not", "no more", "behave", "enough", "kes", "yapma", "yapmayin", "birak", "durdur", "yeter",
    "dikkat edin", "etme", "etmeyin", "olmaz", "calmayin", "almayin", "saldirmayin", "oldurmeyin", "yazmayin", "atmayin", "hor auf",
    "hoer auf", "hort auf", "lass das", "stopp", "deja", "dejen", "basta", "arrete", "przestan", "dosc", "pare", "parem", "chega",
    "прекрат", "хватит", "стоп",
]));
#[rustfmt::skip]
static SUBJECTS: LazyLock<[(&str, Regex); 3]> = LazyLock::new(|| [
    ("chat", stems(&[
        "spam", "flood", "caps", "insult", "swear", "curs", "toxic", "rude", "offensive", "language", "chat", "kufur", "hakaret",
        "buyuk harf", "kaba", "argo", "sohbet", "beleidig", "schimpf", "flame", "groser", "grossier", "obraz", "wyzwisk", "xing", "спам",
        "флуд", "мат", "оскорб", "капс", "чат",
    ])),
    ("pvp", stems(&[
        "kill", "attack", "grief", "camp", "newbie", "noob", "low level", "lowbie", "gank", "pk", "oldur", "saldir", "kesme",
        "yeni oyuncu", "acemi", "dusuk seviye", "avla", "kamp", "tot", "angreif", "neuling", "anfanger", "matar", "atacar", "novato",
        "campear", "tuer", "attaqu", "debutant", "zabija", "atak", "nowi", "nowicjusz", "kampi", "campar", "убива", "атак", "нович",
        "кемп",
    ])),
    ("box", stems(&[
        "box", "cargo", "loot", "steal", "kutu", "kargo", "ganimet", "cal", "kiste", "beute", "klau", "stehl", "caja", "botin", "robar",
        "caisse", "butin", "vol", "skrzyn", "lup", "krad", "caixa", "saque", "roub", "ящик", "карго", "лут", "ворова", "краж",
    ])),
]);

/// What the administrator warns about ("general" without a topic); nothing when it is no warning.
pub fn warning(text: &str) -> BTreeSet<&'static str> {
    let k = bare(text);
    let said = SUBJECTS.iter().filter(|s| s.1.is_match(&k)).map(|s| s.0);
    let said: BTreeSet<&str> = said.collect();
    if STRONG.is_match(&k) {
        if said.is_empty() {
            BTreeSet::from(["general"])
        } else {
            said
        }
    } else if WEAK.is_match(&k) {
        said
    } else {
        BTreeSet::new()
    }
}
