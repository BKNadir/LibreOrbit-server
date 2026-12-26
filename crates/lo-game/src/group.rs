//! Groups (`group.py`): invitations, leaving and kicking, the leader, pings, following, and the members' state in the group window.
//! Who is on the server and what they are doing comes as a list of `Mate`s; the sessions deliver the messages.

use crate::bundles::Msg;
use crate::items::ItemData;
use crate::map_links::MapLinks;
use lo_save::Profile;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

const MAX_COUNT: usize = 8;
const INVITE_SEC: f64 = 120.0;
/// A player's pending invitations, sent or received.
const INVITE_MAX: usize = 10;
/// How long a member shows as fighting after the last hit given or taken.
pub const COMBAT_SEC: f64 = 10.0;
const PING_SEC: f64 = 1.0;
/// How long a death is remembered.
const DEATH_KEEP: f64 = 3600.0;
/// The ids of the bots.
const BOTS: std::ops::Range<i64> = 1_800_000_000..1_900_000_000;
/// A member who moved less than this is not sent again.
const NEAR: i64 = 50;

/// `InvitationErrorCommand.error`.
#[derive(Clone, Copy)]
enum Refusal {
    GroupFull = 0,
    CandidateInGroup = 1,
    CandidateNonexistent = 2,
    InviterNonexistent = 3,
    NoInvitation = 4,
    LeaderOnly = 5,
    TooManySent = 6,
    TooManyReceived = 7,
    CandidateBlocking = 8,
    Duplicate = 9,
}

/// `InvitationRemovalCommand.reason`.
const TIMEOUT: i64 = 1;
const REVOKE: i64 = 2;
const REJECT: i64 = 3;
const ACKNOWLEDGE: i64 = 4;
/// `GroupErrorCommand.type`.
const PING_FAILED: i64 = 0;
const NO_GROUP: i64 = 1;
const FOLLOW_FAILED: i64 = 2;
/// `InvitationModeModule.mode`: only the leader invites, or everyone.
const MODE_LEADER: i64 = 0;
const MODE_EVERYONE: i64 = 1;
/// `MemberLeaveCommand.reason`.
const LEFT: i64 = 1;
const KICKED: i64 = 2;

/// The parts of a member's state, in the order the client gets them.
const PARTS: [(&str, &str); 13] = [
    ("ActivityModule", "active"),
    ("ClanModule", "clan"),
    ("CloakDeviceActivityModule", "cloaked"),
    ("FactionModule", "faction"),
    ("FightActivityModule", "inFight"),
    ("HealthModule", "health"),
    ("InvitationBlockModule", "blockingInvitations"),
    ("LevelModule", "level"),
    ("LocationModule", "location"),
    ("MemberLoggedOutModule", "loggedOut"),
    ("RaidGateGameStageModule", "raidGateGameStage"),
    ("ShipIconModule", "shipIcon"),
    ("TargetModule", "target"),
];

pub fn is_handled(name: &str) -> bool {
    matches!(
        name,
        "InvitationCreationRequest"
            | "GroupInvitationRequest"
            | "InvitationAcceptRequest"
            | "InvitationRejectRequest"
            | "InvitationCancelRequest"
            | "LeaveGroupRequest"
            | "KickMemberRequest"
            | "ChangeLeaderRequest"
            | "InvitationModeRequest"
            | "PingPositionRequest"
            | "PingMemberRequest"
            | "FollowRequest"
    )
}

/// The client's `ShipIcon` values.
pub struct Icons(HashMap<String, i64>);

impl Icons {
    pub fn load(data: &lo_data::GameData) -> Result<Icons, String> {
        let d = data
            .raw("ship_icons.json")
            .map_err(|e| format!("ship_icons.json: {e}"))?;
        let icons = d["icons"].as_object().into_iter().flatten();
        Ok(Icons(
            icons
                .filter_map(|(k, v)| Some((k.clone(), v.as_i64()?)))
                .collect(),
        ))
    }

    fn first(&self, names: &[String]) -> i64 {
        let known = names.iter().find_map(|n| self.0.get(n));
        known.or(self.0.get("DEFAULT")).copied().unwrap_or(1)
    }

    /// A ship's icon by its `lootId` (`ship_goliath`, `ship_g-champion`, `ship_a-elite`).
    pub fn ship(&self, loot: &str) -> i64 {
        let name = loot.strip_prefix("ship_").unwrap_or(loot);
        let upper = |s: &str| s.replace('-', "_").to_uppercase();
        let (class, _) = name.split_once('-').unwrap_or((name, ""));
        let design = name.split_once('-').map_or("", |(_, d)| d);
        let base = match class {
            "a" => "AEGIS",
            "c" => "CITADEL",
            "s" => "SPEARHEAD",
            "n" => "NOSTROMO",
            "g" => "GOLIATH",
            "v" => "VENGEANCE",
            "bb" => "BIGBOY",
            "d" => "DEFCOM",
            "y" => "YAMATO",
            _ => "",
        };
        let mut names = vec![upper(name)];
        if !base.is_empty() && !design.is_empty() {
            names.push(format!("{base}_{}", upper(design)));
        }
        if matches!(class, "g" | "v" | "bb") && !design.is_empty() {
            names.push(upper(design));
        }
        names.push(base.to_string());
        self.first(&names)
    }

    pub fn alien(&self, name: &str) -> i64 {
        self.first(&crate::achievement::ship_icons(name))
    }
}

fn health(v: [i64; 6]) -> Value {
    json!({"_": "HealthModule", "hp": v[0], "hpMax": v[1], "shield": v[2], "shieldMax": v[3], "nanoHull": v[4], "nanoHullMax": v[5]})
}

pub fn ship_health(p: &Profile) -> Value {
    let f = |k: &str| lo_save::hangar::num(&p.d["ship"][k]).unwrap_or(0.0) as i64;
    let keys = [
        "hitPoints",
        "hitMax",
        "shield",
        "shieldMax",
        "nanoHull",
        "maxNanoHull",
    ];
    health(keys.map(f))
}

/// What the member aims at: nothing, an alien `[hp, max, shield, max]` or another pilot.
pub fn target(icon: i64, name: &str, health: Value) -> Value {
    json!({"_": "TargetModule", "shipType": {"_": "ShipIconModule", "shipIcon": icon}, "name": name, "health": health})
}

pub fn no_target() -> Value {
    target(0, "", health([0; 6]))
}

pub fn alien_target(icons: &Icons, name: &str, hp: [i64; 4]) -> Value {
    target(
        icons.alien(name),
        name,
        health([hp[0], hp[1], hp[2], hp[3], 0, 0]),
    )
}

/// What a pilot is doing, for the group window.
pub struct Doing {
    /// Connected.
    pub online: bool,
    /// On a map.
    pub flying: bool,
    pub cloaked: bool,
    pub fighting: bool,
    pub at: (i64, i64),
    pub target: Value,
}

/// A bot, as the group window shows it.
#[derive(Clone, Debug)]
pub struct Wingman {
    pub uid: i64,
    pub name: String,
    pub online: bool,
    pub level: i64,
    pub company: i64,
    pub clan: i64,
    pub tag: String,
    pub ship: String,
    /// Hull and shield, with their maximums.
    pub health: [i64; 4],
    pub map: i64,
    pub at: (i64, i64),
}

pub fn is_bot(uid: i64) -> bool {
    BOTS.contains(&uid)
}

/// A pilot on the server.
#[derive(Clone)]
pub struct Mate {
    pub uid: i64,
    pub name: String,
    pub online: bool,
    pub flying: bool,
    pub blocked: bool,
    pub icon: i64,
    pub map: i64,
    pub at: (i64, i64),
    /// Module name -> module (`state`).
    state: Map<String, Value>,
}

impl Mate {
    /// A bot has no client: it shows neither what it fights nor what it aims at.
    pub fn bot(icons: &Icons, w: &Wingman) -> Mate {
        let icon = icons.ship(&w.ship);
        let [hp, hp_max, shield, shield_max] = w.health;
        let off = || json!({"active": false});
        let parts = [
            off(),
            json!({"clanTag": w.tag, "clanId": w.clan}),
            off(),
            json!({"faction": w.company}),
            off(),
            health([hp, hp_max, shield, shield_max, 0, 0]),
            off(),
            json!({"level": w.level}),
            json!({"mapId": w.map, "x": w.at.0, "y": w.at.1}),
            json!({"loggedOut": !w.online}),
            json!({"gameStage": 0, "isInGate": false}),
            json!({"shipIcon": icon}),
            no_target(),
        ];
        Mate {
            uid: w.uid,
            name: w.name.clone(),
            online: w.online,
            flying: false,
            blocked: false,
            icon,
            map: w.map,
            at: w.at,
            state: state(parts),
        }
    }

    pub fn new(icons: &Icons, p: &Profile, d: Doing) -> Mate {
        let pilot = |k: &str| lo_save::hangar::num(&p.d["pilot"][k]).unwrap_or(0.0) as i64;
        let icon = icons.ship(p.ship(None)["lootId"].as_str().unwrap_or(""));
        let map = p.d["position"]["mapId"].as_i64().unwrap_or(0);
        let blocked =
            p.d.get("invite_block")
                .is_some_and(lo_core::settings::truthy);
        let level = p.d["pilot"].get("level").map_or(1, |_| pilot("level"));
        let tag = p.d["pilot"]["clanTag"].as_str().unwrap_or("");
        let parts = [
            json!({"active": d.flying}),
            json!({"clanTag": tag, "clanId": pilot("clanId")}),
            json!({"active": d.flying && d.cloaked}),
            json!({"faction": pilot("factionId")}),
            json!({"active": d.flying && d.fighting}),
            ship_health(p),
            json!({"active": blocked}),
            json!({"level": level}),
            json!({"mapId": map, "x": d.at.0, "y": d.at.1}),
            json!({"loggedOut": !d.online}),
            json!({"gameStage": 0, "isInGate": false}),
            json!({"shipIcon": icon}),
            d.target,
        ];
        Mate {
            uid: p.user_id().unwrap_or(0),
            name: p.d["pilot"]["userName"].as_str().unwrap_or("").to_string(),
            online: d.online,
            flying: d.flying,
            blocked,
            icon,
            map,
            at: d.at,
            state: state(parts),
        }
    }

    /// `GroupMemberInitializationCommand`'s fields.
    fn member(&self) -> Value {
        let mut m =
            json!({"_": "GroupMemberInitializationCommand", "id": self.uid, "name": self.name});
        for (part, field) in PARTS {
            let v = &self.state[part];
            m[field] = match part {
                "ActivityModule"
                | "CloakDeviceActivityModule"
                | "FightActivityModule"
                | "InvitationBlockModule" => v["active"].clone(),
                "LevelModule" => v["level"].clone(),
                "MemberLoggedOutModule" => v["loggedOut"].clone(),
                _ => v.clone(),
            };
        }
        m
    }
}

fn state(parts: [Value; 13]) -> Map<String, Value> {
    let mut out = Map::new();
    for ((name, _), mut m) in PARTS.iter().zip(parts) {
        m["_"] = json!(name);
        out.insert((*name).to_string(), m);
    }
    out
}

struct Group {
    id: i64,
    leader: i64,
    members: Vec<i64>,
    mode: i64,
    /// Member -> the state last sent.
    state: HashMap<i64, Map<String, Value>>,
    /// Member -> their last ping.
    ping: HashMap<i64, f64>,
}

struct Invitation {
    from: i64,
    to: i64,
    until: f64,
}

/// What each pilot's client gets.
pub type Out = BTreeMap<i64, Vec<Msg>>;

/// The groups of the server; they last until it stops.
#[derive(Default)]
pub struct Groups {
    groups: Vec<Group>,
    invites: Vec<Invitation>,
    seq: i64,
    /// Who was destroyed lately, and when.
    deaths: HashMap<i64, Vec<f64>>,
}

/// What a request or a step reads.
pub struct Cx<'a> {
    pub items: &'a ItemData,
    pub links: &'a MapLinks,
    pub mates: &'a [Mate],
    pub now: f64,
}

impl Cx<'_> {
    fn find(&self, uid: i64) -> Option<&Mate> {
        self.mates.iter().find(|m| m.uid == uid)
    }

    fn named(&self, name: &str) -> Option<&Mate> {
        let key = name.trim().to_lowercase();
        let mut all = self.mates.iter();
        all.find(|m| !key.is_empty() && m.name.trim().to_lowercase() == key)
    }

    /// A line in the pilot's client about another one.
    fn line(&self, key: &str, args: &[(&str, &str)]) -> Msg {
        let args: Vec<_> = args.iter().map(|(k, v)| (*k, (*v).to_string())).collect();
        self.items.stm(key, &args)
    }
}

fn cmd(name: &str, f: Value) -> Msg {
    (name.to_string(), f)
}

fn send(out: &mut Out, uid: i64, msgs: impl IntoIterator<Item = Msg>) {
    out.entry(uid).or_default().extend(msgs);
}

fn refuse(out: &mut Out, uid: i64, from: i64, to: i64, why: Refusal) {
    let f = json!({"inviterId": from, "candidateId": to, "error": why as i64});
    send(out, uid, [cmd("InvitationErrorCommand", f)]);
}

fn failed(out: &mut Out, uid: i64, kind: i64) {
    send(out, uid, [cmd("GroupErrorCommand", json!({"type": kind}))]);
}

fn invitation(a: &Mate, b: &Mate) -> Msg {
    let icon = |m: &Mate| json!({"_": "ShipIconModule", "shipIcon": m.icon});
    cmd(
        "InvitationInitializationCommand",
        json!({"inviterId": a.uid, "inviterName": a.name, "candidateId": b.uid, "candidateName": b.name,
               "inviterShip": icon(a), "candidateShip": icon(b)}),
    )
}

fn near(a: Option<&Value>, b: &Value) -> bool {
    let Some(a) = a else { return false };
    let far = |k: &str| (a[k].as_i64().unwrap_or(0) - b[k].as_i64().unwrap_or(0)).abs() >= NEAR;
    a["mapId"] == b["mapId"] && !far("x") && !far("y")
}

impl Groups {
    fn of(&self, uid: i64) -> Option<&Group> {
        self.groups.iter().find(|g| g.members.contains(&uid))
    }

    fn of_mut(&mut self, uid: i64) -> Option<&mut Group> {
        self.groups.iter_mut().find(|g| g.members.contains(&uid))
    }

    /// The pilot's group, 0 without one.
    pub fn id(&self, uid: i64) -> i64 {
        self.of(uid).map_or(0, |g| g.id)
    }

    /// The other members of the pilot's group.
    pub fn members(&self, uid: i64) -> Vec<i64> {
        let all = self.of(uid).map_or(&[][..], |g| &g.members);
        all.iter().copied().filter(|m| *m != uid).collect()
    }

    /// The leader and the members of the pilot's group, in the order they came.
    pub fn squad(&self, uid: i64) -> Option<(i64, i64, Vec<i64>)> {
        self.of(uid).map(|g| (g.id, g.leader, g.members.clone()))
    }

    /// The pilots in a group or invited to one.
    pub fn concerned(&self) -> HashSet<i64> {
        let members = self.groups.iter().flat_map(|g| g.members.iter().copied());
        let invited = self.invites.iter().flat_map(|i| [i.from, i.to]);
        members.chain(invited).collect()
    }

    /// `note_death`: a pilot was destroyed; the leader of a group minds a reckless member.
    pub fn note_death(&mut self, uid: i64, now: f64) {
        let all = self.deaths.entry(uid).or_default();
        all.retain(|t| now - t < DEATH_KEEP);
        all.push(now);
    }

    pub fn recent_deaths(&self, uid: i64, sec: f64, now: f64) -> usize {
        let all = self.deaths.get(&uid).into_iter().flatten();
        all.filter(|t| now - **t < sec).count()
    }

    /// Nobody is in a group or invited: there is nothing to update.
    pub fn idle(&self) -> bool {
        self.groups.is_empty() && self.invites.is_empty()
    }

    /// `handle`: what the request sends to everyone, the asking pilot included.
    pub fn handle(&mut self, cx: &Cx, uid: i64, name: &str, f: &Value) -> Out {
        let mut out = Out::new();
        let id = |k: &str| f[k].as_i64().unwrap_or(0);
        match name {
            "InvitationCreationRequest" => {
                let b = cx.named(f["name"].as_str().unwrap_or(""));
                self.invite(cx, uid, b, &mut out);
            }
            "GroupInvitationRequest" => self.invite(cx, uid, cx.find(id("candidateId")), &mut out),
            "InvitationAcceptRequest" => self.accept(cx, id("inviterId"), uid, &mut out),
            "InvitationRejectRequest" => self.withdraw(id("inviterId"), uid, uid, REJECT, &mut out),
            "InvitationCancelRequest" => {
                self.withdraw(uid, id("candidateId"), uid, REVOKE, &mut out);
            }
            "LeaveGroupRequest" if self.of(uid).is_none() => failed(&mut out, uid, NO_GROUP),
            "LeaveGroupRequest" => self.leave(cx, uid, LEFT, &mut out),
            "KickMemberRequest" | "ChangeLeaderRequest" => {
                let member = id("memberId");
                let Some(g) = self.of_mut(uid) else {
                    return out;
                };
                if g.leader != uid || member == uid || !g.members.contains(&member) {
                    return out;
                }
                if name == "KickMemberRequest" {
                    self.leave(cx, member, KICKED, &mut out);
                } else {
                    g.leader = member;
                    g.tell(&mut out, "LeaderChangeCommand", json!({"leaderId": member}));
                }
            }
            "InvitationModeRequest" => {
                let mode = f["mode"]["mode"].as_i64().unwrap_or(MODE_LEADER);
                if let Some(g) = self.of_mut(uid)
                    && g.leader == uid
                    && matches!(mode, MODE_LEADER | MODE_EVERYONE)
                {
                    g.mode = mode;
                    g.tell(&mut out, "InvitationModeModule", json!({"mode": mode}));
                }
            }
            "PingPositionRequest" | "PingMemberRequest" => self.ping(cx, uid, name, f, &mut out),
            "FollowRequest" => {
                let member = id("memberId");
                let Some(g) = self.of(uid) else {
                    failed(&mut out, uid, NO_GROUP);
                    return out;
                };
                let me = cx.find(uid).filter(|m| m.flying);
                let to = cx
                    .find(member)
                    .filter(|m| m.online && g.members.contains(&m.uid));
                match me.zip(to).filter(|(a, b)| a.map == b.map) {
                    Some((_, m)) => {
                        let f = json!({"x": m.at.0, "y": m.at.1});
                        send(&mut out, uid, [cmd("HeroMoveCommand", f)]);
                    }
                    None => failed(&mut out, uid, FOLLOW_FAILED),
                }
            }
            _ => {}
        }
        out
    }

    fn invite(&mut self, cx: &Cx, from: i64, b: Option<&Mate>, out: &mut Out) {
        let Some(a) = cx.find(from) else { return };
        let g = self.of(from);
        let sent = |who: &[i64]| {
            self.invites
                .iter()
                .filter(|i| who.contains(&i.from))
                .count()
        };
        let to = b.map_or(0, |b| b.uid);
        let b = b.filter(|b| b.uid != from && b.online);
        let why = match b {
            None => Some(Refusal::CandidateNonexistent),
            Some(_) if g.is_some_and(|g| g.leader != from && g.mode == MODE_LEADER) => {
                Some(Refusal::LeaderOnly)
            }
            Some(_) if g.is_some_and(|g| g.members.len() + sent(&g.members) >= MAX_COUNT) => {
                Some(Refusal::GroupFull)
            }
            Some(_) if self.of(to).is_some() => Some(Refusal::CandidateInGroup),
            Some(b) if b.blocked => Some(Refusal::CandidateBlocking),
            Some(_) if self.invites.iter().any(|i| i.from == from && i.to == to) => {
                Some(Refusal::Duplicate)
            }
            Some(_) if sent(&[from]) >= INVITE_MAX => Some(Refusal::TooManySent),
            Some(_) if self.invites.iter().filter(|i| i.to == to).count() >= INVITE_MAX => {
                Some(Refusal::TooManyReceived)
            }
            Some(_) => None,
        };
        if let Some(why) = why {
            return refuse(out, from, from, to, why);
        }
        let Some(b) = b else { return };
        let msg = invitation(a, b);
        let line = |key, name: &str| cx.line(key, &[("%name%", name)]);
        send(out, from, [msg.clone(), line("msg_grp_inv_sent", &b.name)]);
        send(
            out,
            to,
            [msg.clone(), line("msg_grp_inv_received", &a.name)],
        );
        for x in self.members(from) {
            send(out, x, [msg.clone()]);
        }
        self.invites.push(Invitation {
            from,
            to,
            until: cx.now + INVITE_SEC,
        });
    }

    fn take(&mut self, from: i64, to: i64) -> bool {
        let n = self.invites.len();
        self.invites.retain(|i| (i.from, i.to) != (from, to));
        self.invites.len() < n
    }

    /// Rejected by the candidate or taken back by the inviter.
    fn withdraw(&mut self, from: i64, to: i64, by: i64, reason: i64, out: &mut Out) {
        if self.take(from, to) {
            self.ended(from, to, reason, out);
        } else {
            refuse(out, by, from, to, Refusal::NoInvitation);
        }
    }

    /// The invitation is over for the inviter, their group and the candidate.
    fn ended(&self, from: i64, to: i64, reason: i64, out: &mut Out) {
        let mut who = self.members(from);
        who.extend([from, to]);
        who.sort_unstable();
        who.dedup();
        let f = json!({"inviterId": from, "candidateId": to, "reason": reason});
        for x in who {
            send(out, x, [cmd("InvitationRemovalCommand", f.clone())]);
        }
    }

    fn accept(&mut self, cx: &Cx, from: i64, to: i64, out: &mut Out) {
        if !self.take(from, to) {
            return refuse(out, to, from, to, Refusal::NoInvitation);
        }
        let Some((_, b)) = cx.find(from).zip(cx.find(to)) else {
            self.ended(from, to, REJECT, out);
            return refuse(out, to, from, to, Refusal::InviterNonexistent);
        };
        self.ended(from, to, ACKNOWLEDGE, out);
        if self.of(to).is_some() {
            return refuse(out, to, from, to, Refusal::CandidateInGroup);
        }
        if self.of(from).is_some_and(|g| g.members.len() >= MAX_COUNT) {
            return refuse(out, to, from, to, Refusal::GroupFull);
        }
        // the other invitations the new member had
        while let Some(i) = self.invites.iter().find(|i| i.to == to) {
            let other = i.from;
            self.take(other, to);
            self.ended(other, to, REJECT, out);
        }
        let new = self.of(from).is_none();
        if new {
            self.seq += 1;
            self.groups.push(Group {
                id: self.seq,
                leader: from,
                members: vec![from],
                mode: MODE_LEADER,
                state: HashMap::new(),
                ping: HashMap::new(),
            });
        }
        let Some(g) = self.of_mut(from) else { return };
        let old = g.members.clone();
        g.members.push(to);
        // a bot keeps leading its group when a player joins it; the player may invite then
        if is_bot(g.leader) && !is_bot(to) && g.mode != MODE_EVERYONE {
            g.mode = MODE_EVERYONE;
            for x in &old {
                let mode = json!({"mode": g.mode});
                send(out, *x, [cmd("InvitationModeModule", mode)]);
            }
        }
        let init = g.window(cx);
        let welcome = cx.line("msg_grp_new_member", &[("%name%", &b.name)]);
        send(out, to, [init.clone()]);
        for x in old {
            let msg = if new {
                init.clone()
            } else {
                let mut m = b.member();
                if let Some(m) = m.as_object_mut() {
                    m.shift_remove("_");
                }
                cmd("GroupMemberInitializationCommand", m)
            };
            send(out, x, [msg, welcome.clone()]);
        }
    }

    fn leave(&mut self, cx: &Cx, uid: i64, reason: i64, out: &mut Out) {
        let Some(g) = self.of_mut(uid) else { return };
        g.tell(
            out,
            "MemberLeaveCommand",
            json!({"playerId": uid, "reason": reason}),
        );
        g.members.retain(|m| *m != uid);
        g.state.remove(&uid);
        // the invitations sent for the group they leave
        while let Some(i) = self.invites.iter().find(|i| i.from == uid) {
            let to = i.to;
            self.take(uid, to);
            self.ended(uid, to, REVOKE, out);
        }
        for g in &mut self.groups {
            if g.members.len() < 2 {
                let line = cx.line("msg_grp_broken_up", &[]);
                g.tell(out, "GroupCloseCommand", json!({}));
                for x in &g.members {
                    send(out, *x, [line.clone()]);
                }
            } else if !g.members.contains(&g.leader) {
                // a player before a bot
                let player = g.members.iter().find(|m| !is_bot(**m));
                g.leader = *player.unwrap_or(&g.members[0]);
                g.tell(out, "LeaderChangeCommand", json!({"leaderId": g.leader}));
            }
        }
        self.groups.retain(|g| g.members.len() >= 2);
    }

    fn ping(&mut self, cx: &Cx, uid: i64, name: &str, f: &Value, out: &mut Out) {
        let Some(g) = self.of_mut(uid) else {
            return failed(out, uid, NO_GROUP);
        };
        if cx.now - g.ping.get(&uid).copied().unwrap_or(0.0) < PING_SEC {
            failed(out, uid, PING_FAILED);
            return send(out, uid, [cx.line("msg_grp_ping_error", &[])]);
        }
        let map = cx.find(uid).map_or(0, |m| m.map);
        let here = |u: i64| cx.find(u).filter(|m| m.flying && m.map == map);
        let (x, y) = if name == "PingMemberRequest" {
            let member = f["memberId"].as_i64().unwrap_or(0);
            match here(member).filter(|m| g.members.contains(&m.uid)) {
                Some(m) => m.at,
                None => return failed(out, uid, PING_FAILED),
            }
        } else {
            let n = |k: &str| lo_save::hangar::num(&f[k]).unwrap_or(0.0) as i64;
            (n("x"), n("y"))
        };
        g.ping.insert(uid, cx.now);
        for u in g.members.iter().filter(|u| here(**u).is_some()) {
            send(out, *u, [cmd("PingCommand", json!({"x": x, "y": y}))]);
        }
    }

    /// `login_msgs`: the group and the pending invitations of a pilot who enters the game.
    pub fn login_msgs(&mut self, cx: &Cx, uid: i64) -> Vec<Msg> {
        let mut out = Vec::new();
        if let Some(g) = self.of_mut(uid) {
            out.push(g.window(cx));
        }
        for i in self.invites.iter().filter(|i| i.from == uid || i.to == uid) {
            if let Some((a, b)) = cx.find(i.from).zip(cx.find(i.to)) {
                out.push(invitation(a, b));
            }
        }
        if cx.find(uid).is_some_and(|m| m.blocked) {
            out.push(cmd("InvitationBlockModule", json!({"active": true})));
        }
        out
    }

    /// `update`, once a second: invitations that lapsed, members who left the server, what changed in the others' state.
    pub fn update(&mut self, cx: &Cx) -> Out {
        let mut out = Out::new();
        let known = |uid: i64| cx.find(uid).is_some();
        let over = |i: &Invitation| i.until <= cx.now || !known(i.from) || !known(i.to);
        while let Some(i) = self.invites.iter().find(|i| over(i)) {
            let (from, to) = (i.from, i.to);
            self.take(from, to);
            self.ended(from, to, TIMEOUT, &mut out);
        }
        while let Some(uid) = self
            .groups
            .iter()
            .flat_map(|g| &g.members)
            .find(|u| !known(**u))
            .copied()
        {
            self.leave(cx, uid, LEFT, &mut out);
        }
        for g in &mut self.groups {
            for u in g.members.clone() {
                let Some(m) = cx.find(u) else { continue };
                let old = g.state.entry(u).or_default();
                let diff: Vec<Value> = m
                    .state
                    .iter()
                    .filter(|(n, v)| {
                        old.get(*n) != Some(*v) && !(*n == "LocationModule" && near(old.get(*n), v))
                    })
                    .map(|(_, v)| v.clone())
                    .collect();
                if diff.is_empty() {
                    continue;
                }
                let mut lines = Vec::new();
                let was = old.get("LocationModule").map(|l| l["mapId"].clone());
                for v in &diff {
                    let part = v["_"].as_str().unwrap_or("");
                    if part == "MemberLoggedOutModule" && !old.is_empty() {
                        let away = v["loggedOut"] == true;
                        let key = if away {
                            "msg_grp_member_logs_out"
                        } else {
                            "msg_grp_member_back"
                        };
                        lines.push(cx.line(key, &[("%name%", &m.name)]));
                    } else if part == "LocationModule"
                        && was.as_ref().is_some_and(|w| *w != v["mapId"])
                    {
                        let map = cx.links.name(m.map);
                        let args = [("%name%", &*m.name), ("%map%", &*map)];
                        lines.push(cx.line("msg_grp_jump", &args));
                    }
                }
                for v in &diff {
                    old.insert(v["_"].as_str().unwrap_or("").to_string(), v.clone());
                }
                let f = json!({"playerId": u, "updates": diff});
                g.tell(&mut out, "GroupMemberUpdateCommand", f);
                for x in g.members.iter().filter(|x| **x != u) {
                    send(&mut out, *x, lines.clone());
                }
            }
        }
        out
    }

    /// `died`: a member was shot down.
    pub fn died(&mut self, cx: &Cx, uid: i64, name: &str) -> Out {
        self.note_death(uid, cx.now);
        let mut out = Out::new();
        for x in self.members(uid) {
            let line = cx.line("msg_grp_member_killed", &[("%name%", name)]);
            send(&mut out, x, [line]);
        }
        out
    }
}

impl Group {
    /// The same message to every member.
    fn tell(&self, out: &mut Out, name: &str, f: Value) {
        for x in &self.members {
            send(out, *x, [cmd(name, f.clone())]);
        }
    }

    /// `GroupInitializationCommand`. The state the others were sent stays: the next step sends them the difference.
    fn window(&mut self, cx: &Cx) -> Msg {
        let mut members = Vec::new();
        for m in self.members.iter().filter_map(|u| cx.find(*u)) {
            self.state.entry(m.uid).or_insert_with(|| m.state.clone());
            members.push(m.member());
        }
        cmd(
            "GroupInitializationCommand",
            json!({"id": self.id, "leaderId": self.leader, "maxSize": MAX_COUNT, "members": members,
                   "invitationMode": {"_": "InvitationModeModule", "mode": self.mode}}),
        )
    }
}
