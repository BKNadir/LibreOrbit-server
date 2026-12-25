//! Groups between pilots: an invitation lapses, a fight in common, the group ends with its last pair, a death is told.
//! `tools/group_diff` compares the messages with OpenOrbit's.

use lo_data::GameData;
use lo_game::group::{Cx, Doing, Groups, Icons, Mate, Out, no_target};
use lo_game::items::ItemData;
use lo_game::map_links::MapLinks;
use lo_save::Profile;
use serde_json::{Value, json};
use std::path::Path;

struct Server {
    items: ItemData,
    links: MapLinks,
    icons: Icons,
    away: Vec<i64>,
    now: f64,
}

impl Server {
    fn new() -> Server {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data");
        let data = GameData::new(root, None);
        Server {
            items: ItemData::load(&data).expect("items"),
            links: MapLinks::load(&data).expect("links"),
            icons: Icons::load(&data).expect("icons"),
            away: Vec::new(),
            now: 1_000_000.0,
        }
    }

    /// Pilots 1 to 4 on the first map.
    fn mates(&self) -> Vec<Mate> {
        let one = |uid: i64| {
            let d = json!({"pilot": {"userName": format!("pilot{uid}"), "userId": uid, "factionId": 1, "level": 3},
                           "position": {"mapId": 1, "x": 0, "y": 0}, "ships": {}, "drones": [], "items": {}, "other_items": {}});
            let online = !self.away.contains(&uid);
            let doing = Doing {
                online,
                flying: online,
                cloaked: false,
                fighting: false,
                at: (100 * uid, 0),
                target: no_target(),
            };
            Mate::new(
                &self.icons,
                &Profile::from_value(format!("{uid}.json"), d),
                doing,
            )
        };
        (1..=4).map(one).collect()
    }

    fn with(&self, f: impl FnOnce(&Cx) -> Out) -> Out {
        f(&Cx {
            items: &self.items,
            links: &self.links,
            mates: &self.mates(),
            now: self.now,
        })
    }

    fn ask(&self, g: &mut Groups, uid: i64, name: &str, f: Value) -> Out {
        self.with(|cx| g.handle(cx, uid, name, &f))
    }

    fn join(&self, g: &mut Groups, leader: i64, uid: i64) {
        self.ask(
            g,
            leader,
            "GroupInvitationRequest",
            json!({"candidateId": uid}),
        );
        self.ask(
            g,
            uid,
            "InvitationAcceptRequest",
            json!({"inviterId": leader}),
        );
    }
}

fn names(out: &Out, uid: i64) -> Vec<&str> {
    let msgs = out.get(&uid).into_iter().flatten();
    msgs.map(|m| m.0.as_str()).collect()
}

#[test]
fn an_invitation_lapses() {
    let (mut s, mut g) = (Server::new(), Groups::default());
    s.ask(
        &mut g,
        1,
        "GroupInvitationRequest",
        json!({"candidateId": 2}),
    );
    assert!(!g.idle());
    s.now += 3600.0;
    let out = s.with(|cx| g.update(cx));
    assert!(g.idle());
    assert!(!names(&out, 1).is_empty() && !names(&out, 2).is_empty());
    s.ask(
        &mut g,
        2,
        "InvitationAcceptRequest",
        json!({"inviterId": 1}),
    );
    assert_eq!(g.id(1), 0);
}

#[test]
fn the_group_ends_with_its_last_pair() {
    let (s, mut g) = (Server::new(), Groups::default());
    s.join(&mut g, 1, 2);
    s.join(&mut g, 1, 3);
    assert_eq!(g.members(1), [2, 3]);
    assert_ne!(g.id(1), 0);
    assert_eq!(g.id(1), g.id(3));
    s.ask(&mut g, 1, "LeaveGroupRequest", json!({}));
    assert_eq!((g.id(1), g.members(2)), (0, vec![3]));
    // the one left leads: only a leader removes a member
    let (a, b) = (g.id(2), g.id(3));
    assert_eq!(a, b);
    s.ask(&mut g, 2, "LeaveGroupRequest", json!({}));
    assert_eq!((g.id(2), g.id(3)), (0, 0));
    assert!(g.idle());
}

#[test]
fn the_others_read_a_death() {
    let (s, mut g) = (Server::new(), Groups::default());
    s.join(&mut g, 1, 2);
    let out = s.with(|cx| g.died(cx, 1, "pilot1"));
    assert!(names(&out, 1).is_empty());
    let line = out[&2][0].1.to_string();
    assert!(
        line.contains("msg_grp_member_killed") && line.contains("pilot1"),
        "{line}"
    );
    assert!(s.with(|cx| g.died(cx, 4, "pilot4")).is_empty());
}

#[test]
fn a_member_away_is_told_once() {
    let (mut s, mut g) = (Server::new(), Groups::default());
    s.join(&mut g, 1, 2);
    s.with(|cx| g.update(cx));
    s.now += 1.0;
    assert!(
        names(&s.with(|cx| g.update(cx)), 1).is_empty(),
        "nothing changed"
    );
    s.away.push(2);
    s.now += 1.0;
    let out = s.with(|cx| g.update(cx));
    assert!(
        out[&1]
            .iter()
            .any(|m| m.1.to_string().contains(r#""loggedOut":true"#)),
        "{out:?}"
    );
    s.now += 1.0;
    assert!(names(&s.with(|cx| g.update(cx)), 1).is_empty());
}
