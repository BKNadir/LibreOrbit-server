//! Clans (`clan.py`): the client's clan window. The clans of the players on the server are shared: search, application, members, ranks, news,
//! clan mail, tax and treasury, leadership, diplomacy.
//!
//! The main records are in the [`Book`]; every member's save keeps a copy, so a save is complete by itself. At login ([`Book::bind`]) the
//! copy is merged with the main record: the newer one wins, another clan with the same id gets a new id, and the copy of a clan the pilot
//! was removed from is dropped. Members are kept by pilot name (lowercase): a guest's id differs on every join.
//!
//! A request only writes the book and the asking pilot's own save. What it changes for others comes back as [`Notice`]s: each pilot's
//! session applies its own ([`Book::notice`]).

pub(crate) mod book;
mod requests;
mod texts;

pub use book::{Book, Person, live, payout_limit, person, pilot_key, stamp};
pub use requests::{
    APPLICATION_FEE, FOUNDING_COST, MAX_TAX, PAYOUT_FEE, WAR_COST, right, thousands,
};

use crate::bundles::Msg;
use crate::cbs_assets::CbsAssets;
use crate::items::ItemData;
use crate::map_links::MapLinks;
use crate::shop::Shop;
use lo_core::settings::Settings;
use lo_save::Profile;
use serde_json::Value;

/// The clan window's requests (`clan.REQUESTS`).
const REQUESTS: [&str; 42] = [
    "LoginInitClanRequest",
    "ClanFilterSearchRequest",
    "ClanSearchNameTagRequest",
    "ClanListRequest",
    "ShowClanInfoRequest",
    "FoundClanRequest",
    "ApplyClanRequest",
    "DeleteClanApplyRequest",
    "ClanApplyInfoListRequest",
    "ApplyAcceptRequest",
    "ApplyDeclineRequest",
    "ChangeClanDescriptionRequest",
    "EditClanInfoRequest",
    "ChangeClanFirmaRequest",
    "ChangeClanTaxRequest",
    "ClanAddNewsRequest",
    "ClanNewsListRequest",
    "ClanMemberListRequest",
    "ClanRankListRequest",
    "ClanNewRankRequest",
    "ClanDeleteRankRequest",
    "EditClanRanksRequest",
    "DeleteMyRankRequest",
    "EditClanMemberRequest",
    "ChangeClanLeaderRequest",
    "DeleteClanMemberRequest",
    "ClanMessageListRequest",
    "ClanSendMessageRequest",
    "ClanSendAllMessageRequest",
    "ClanDeleteMessageRequest",
    "ClanDeleteAllMessageRequest",
    "PayoutClanRequest",
    "LeaveClanRequest",
    "DeleteClanRequest",
    "DelClanRequest",
    "ClanReportAdminRequest",
    "ClanNewDiplomacyRequest",
    "ClanDeleteDiploRequest",
    "ClanDeleteOpenDiploRequest",
    "ClanEditDiploOfferRequest",
    "BattleStationHistoryListRequest",
    "CompanyHierarchyRequest",
];

/// Whether the request belongs to the clan window.
pub fn is_handled(name: &str) -> bool {
    REQUESTS.contains(&name) || name == "ClanBattleStationInfoRequest"
}

/// The pilots on the server.
#[derive(Default)]
pub struct People {
    pub players: Vec<Person>,
    pub bots: std::sync::Arc<Vec<Person>>,
}

impl People {
    pub fn iter(&self) -> impl Iterator<Item = &Person> {
        self.players.iter().chain(self.bots.iter())
    }
}

impl From<Vec<Person>> for People {
    fn from(players: Vec<Person>) -> People {
        People {
            players,
            bots: Default::default(),
        }
    }
}

/// What a request needs besides the book and the pilot's save.
pub struct Cx<'a> {
    pub shop: &'a Shop,
    pub items: &'a ItemData,
    pub links: &'a MapLinks,
    pub settings: &'a Settings,
    pub cbs: &'a CbsAssets,
    /// The pilot's login language, for the news.
    pub lang: &'a str,
    pub multiplayer: bool,
    /// A multiplayer server's built Clan Battle Stations: clan -> `Name (map)`.
    pub built: std::collections::HashMap<i64, Vec<String>>,
    /// Everyone on the server, read just before the request (the asking pilot included).
    pub people: People,
    pub now: f64,
    pub log: &'a dyn Fn(&str),
}

/// What a clan change means for another pilot.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// The clan's record changed; `push`: the open window gets it too.
    Copy {
        clan: i64,
        push: bool,
    },
    /// Removed from the clan, or the clan is gone.
    Out,
    /// The application was accepted.
    Joined,
    Declined,
    /// A payout from the treasury of the clan with this name.
    Pay {
        credits: i64,
        clan: String,
    },
}

/// The answer to a request.
#[derive(Default)]
pub struct Out {
    pub msgs: Vec<Msg>,
    /// Pilot (lowercase name) -> what changed for them.
    pub notices: Vec<(String, Notice)>,
    /// The asking pilot's clan or tag changed: the chat rooms follow.
    pub moved: bool,
    /// The new company's X-1, where the pilot goes.
    pub home: Option<i64>,
}

impl Out {
    fn say(msgs: Vec<Msg>) -> Out {
        Out {
            msgs,
            ..Out::default()
        }
    }
}

fn num(v: &Value) -> i64 {
    lo_save::hangar::num(v).unwrap_or(0.0) as i64
}

fn int(v: &Value, k: &str) -> i64 {
    v.get(k).map_or(0, num)
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn pilot(p: &Profile, k: &str) -> i64 {
    int(&p.d["pilot"], k)
}
