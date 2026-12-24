//! `lo-probe <host:port> <out.jsonl> [--session=<key>] [--steps=<list>] [--spec=<protocol_read.json>]`
//!
//! Plays a client on a game server and writes every message, sent (`->`) and received (`<-`), as one JSON line
//! `{"dir": "<-", "name": "...", "fields": {...}}` (the JSON form of `protocol.py`). Used to compare LibreOrbit with OpenOrbit.
//!
//! Steps (comma-separated, default `version,login,ready,keepalive`): `version`, `login`, `ready`, `keepalive`,
//! `shoplists` (a `ShopItemListRequest` for each shop category), `shoplist:<category>`,
//! `move:<x>:<y>` (from the last known position), `wait:<seconds>`. After each step the replies are read until the server
//! has been quiet for 1.5 s after its first reply, or 15 s without any (`wait` reads for the whole time).

use lo_protocol::{Framer, Spec, Struct, VERSION_REQUEST_ID, frame};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(1500);
/// How long the first reply to a step may take (OpenOrbit builds the login bundle in about 2 s).
const FIRST: Duration = Duration::from_secs(15);

struct Probe {
    spec: Spec,
    sock: TcpStream,
    framer: Framer,
    out: std::io::BufWriter<std::fs::File>,
    pos: (i64, i64),
    /// The last item id the server announced (`InventoryItemUpdatedCommand`), for `@last` in the steps.
    last_item: i64,
    /// The last alien id the server announced (`ShipCreateCommand` with `npc`), for `@npc` in the steps.
    last_npc: i64,
    first: bool,
    /// Frames recorded (for the buffered writer's periodic flush).
    frames: u64,
}

impl Probe {
    fn record(&mut self, dir: &str, msg: &Struct, error: Option<&str>, size: Option<usize>) {
        let mut line =
            serde_json::json!({"dir": dir, "name": msg.class, "fields": msg.to_json(true)});
        if let Some(e) = error {
            line["error"] = serde_json::json!(e);
        }
        if let Some(n) = size {
            line["bytes"] = serde_json::json!(n);
        }
        writeln!(self.out, "{line}").expect("write");
        // Flush often enough that a crash keeps the trace, without a syscall per frame.
        if self.frames % 64 == 0 {
            self.out.flush().expect("flush");
        }
        self.frames += 1;
    }

    fn send(&mut self, msg: Struct) {
        let payload = self.spec.encode(&msg).expect("encode");
        let bytes = if self.first {
            // the client's first frame (VersionRequest) has a 4-byte length
            let mut b = (payload.len() as u32).to_be_bytes().to_vec();
            b.extend(&payload);
            b
        } else {
            frame(&payload).expect("frame")
        };
        self.first = false;
        self.record("->", &msg, None, Some(payload.len()));
        self.sock.write_all(&bytes).expect("send");
    }

    /// Reads replies for `total`, or until the server has been quiet for `QUIET` after its first reply (at most `FIRST` for that one).
    fn read(&mut self, total: Option<Duration>) -> Vec<(String, serde_json::Value)> {
        let start = Instant::now();
        let mut last: Option<Instant> = None;
        let mut buf = vec![0u8; 65536];
        let mut seen = Vec::new();
        loop {
            let now = Instant::now();
            let limit = match (total, last) {
                (Some(t), _) => start + t,
                (None, Some(l)) => l + QUIET,
                (None, None) => start + FIRST,
            };
            if now >= limit {
                break;
            }
            self.sock.set_read_timeout(Some(limit - now)).ok();
            match self.sock.read(&mut buf) {
                Ok(0) => {
                    eprintln!("connection closed by the server");
                    break;
                }
                Ok(n) => {
                    last = Some(Instant::now());
                    for p in self.framer.feed(&buf[..n]).expect("frame") {
                        let d = self.spec.decode(&p);
                        if d.name == "InventoryItemUpdatedCommand"
                            && let Some(id) = d.msg.to_json(true)["item"]["itemId"].as_i64()
                        {
                            self.last_item = id;
                        }
                        if d.name == "ShipInitializationCommand" {
                            if let (Some(x), Some(y)) = (d.msg.int("x"), d.msg.int("y")) {
                                self.pos = (x, y);
                            }
                        }
                        if d.name == "ShipCreateCommand" {
                            let f = d.msg.to_json(true);
                            if f.get("npc").and_then(serde_json::Value::as_bool) == Some(true)
                                && let Some(id) =
                                    f.get("userId").and_then(serde_json::Value::as_i64)
                            {
                                self.last_npc = id;
                            }
                        }
                        let mut m = d.msg.clone();
                        if m.class.is_empty() {
                            m.class = d.name.clone();
                        }
                        self.record("<-", &m, d.error.as_deref(), Some(p.len()));
                        seen.push((d.name.clone(), m.to_json(true)));
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => {
                    eprintln!("read: {e}");
                    break;
                }
            }
        }
        seen
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let pos: Vec<&String> = args.iter().filter(|a| !a.starts_with("--")).collect();
    let opt = |k: &str| {
        args.iter()
            .find_map(|a| a.strip_prefix(&format!("--{k}=")).map(str::to_string))
    };
    if pos.len() < 2 {
        eprintln!(
            "usage: lo-probe <host:port> <out.jsonl> [--session=<key>] [--steps=version,login,ready] [--spec=<path>]"
        );
        std::process::exit(2);
    }
    let spec_path = opt("spec").unwrap_or_else(|| {
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/protocol_read.json").into()
    });
    let spec = Spec::load(&spec_path).expect("spec");
    assert_eq!(spec.id_of("VersionRequest"), Some(VERSION_REQUEST_ID));
    let session = opt("session").unwrap_or_else(|| "localtest".into());
    let steps = opt("steps").unwrap_or_else(|| "version,login,ready,keepalive".into());
    let sock = TcpStream::connect(pos[0].as_str()).expect("connect");
    sock.set_nodelay(true).ok();
    let mut p = Probe {
        spec,
        sock,
        framer: Framer::new(false),
        out: std::io::BufWriter::new(std::fs::File::create(pos[1]).expect("out")),
        pos: (0, 0),
        last_item: 0,
        last_npc: 0,
        first: true,
        frames: 0,
    };
    for step in steps.split(',') {
        let parts: Vec<&str> = step.split(':').collect();
        match parts[0] {
            "version" => {
                p.send(Struct::new("VersionRequest").with("version", lo_protocol::CLIENT_HASH))
            }
            "login" => {
                p.send(
                    Struct::new("LoginRequest")
                        .with("userID", 1)
                        .with("factionID", 1)
                        .with("sessionID", session.as_str())
                        .with("version", lo_protocol::CLIENT_HASH)
                        .with("instanceId", 0)
                        .with("isMiniClient", false),
                );
                // Sent together with `ready`, as the client does: the server's answer is read afterwards, so
                // both servers see the same request order.
                continue;
            }
            "ready" => {
                p.send(
                    Struct::new("ReadyRequest")
                        .with("readyTypeStr", "MAP_LOADED")
                        .with("readyType", 0),
                );
                continue;
            }
            "keepalive" => p.send(Struct::new("KeepAlive").with("MouseClick", false)),
            "move" => {
                let (x, y) = p.pos;
                let tx: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(x);
                let ty: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(y);
                p.send(
                    Struct::new("MoveRequest")
                        .with("positionX", x)
                        .with("positionY", y)
                        .with("targetX", tx)
                        .with("targetY", ty),
                );
            }
            "attack" => {
                // attack:<targetId>:<x>:<y>
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let tx: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                let ty: i64 = parts.get(3).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("AttackLaserRequest")
                        .with("targetId", id)
                        .with("targetX", tx)
                        .with("targetY", ty),
                );
            }
            "abort_laser" => p.send(Struct::new("AttackAbortLaserRequest")),
            "loot" => {
                // loot:<seconds>[:ore|<box type>]: fly to the first box or ore in view (of that kind) and collect it.
                let only = parts.get(2).copied().unwrap_or("");
                let secs: f64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(20.0);
                let deadline = Instant::now() + Duration::from_secs_f64(secs);
                let mut item: Option<(String, bool, i64, i64)> = None;
                let mut done = false;
                // No collectable in view: sweep the standard map on a grid (the same as the hunt).
                let mut sweep = 0i64;
                while Instant::now() < deadline && !done {
                    for (name, f) in p.read(Some(Duration::from_millis(250))) {
                        let hash = f.get("hash").and_then(|v| v.as_str()).map(str::to_string);
                        let pos = || {
                            (
                                f.get("x").and_then(|v| v.as_i64()).unwrap_or(0),
                                f.get("y").and_then(|v| v.as_i64()).unwrap_or(0),
                            )
                        };
                        if item.is_none() && name == "AddBoxCommand" {
                            // A plain bonus box (the keyed loot boxes need a key; `loot_key` opens those).
                            let kind = if only.is_empty() { "BONUS_BOX" } else { only };
                            let bonus = f.get("boxType").and_then(|v| v.as_str()) == Some(kind);
                            if bonus && let Some(h) = hash.as_ref() {
                                let (x, y) = pos();
                                item = Some((h.clone(), true, x, y));
                            }
                        }
                        if item.is_none() && name == "AddOreCommand" && matches!(only, "" | "ore") {
                            if let Some(h) = hash.as_ref() {
                                let (x, y) = pos();
                                item = Some((h.clone(), false, x, y));
                            }
                        }
                        if name == "RemoveCollectableCommand"
                            && f.get("collected").and_then(|v| v.as_bool()) == Some(true)
                            && item.as_ref().map(|i| i.0.as_str()) == hash.as_deref()
                        {
                            done = true;
                        }
                    }
                    if let Some((hash, is_box, x, y)) = &item {
                        p.send(
                            Struct::new("MoveRequest")
                                .with("positionX", p.pos.0)
                                .with("positionY", p.pos.1)
                                .with("targetX", *x)
                                .with("targetY", *y),
                        );
                        p.pos = (*x, *y);
                        if *is_box {
                            p.send(
                                Struct::new("CollectBoxRequest").with("itemHash", hash.as_str()),
                            );
                        } else {
                            p.send(Struct::new("HarvestRequest").with("itemHash", hash.as_str()));
                        }
                    } else {
                        let (tx, ty) = (1500 + (sweep % 9) * 2200, 1500 + ((sweep / 9) % 6) * 2200);
                        sweep += 1;
                        p.send(
                            Struct::new("MoveRequest")
                                .with("positionX", p.pos.0)
                                .with("positionY", p.pos.1)
                                .with("targetX", tx)
                                .with("targetY", ty),
                        );
                        p.pos = (tx, ty);
                    }
                }
            }
            "loot_key" => {
                // loot_key:<seconds>: sweep the map until a keyed box appears, then fly to it and collect it.
                let secs: f64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(30.0);
                let deadline = Instant::now() + Duration::from_secs_f64(secs);
                let mut item: Option<(String, i64, i64)> = None;
                let mut done = false;
                let mut sweep = 0i64;
                while Instant::now() < deadline && !done {
                    for (name, f) in p.read(Some(Duration::from_millis(250))) {
                        let hash = f.get("hash").and_then(|v| v.as_str()).map(str::to_string);
                        let (x, y) = (
                            f.get("x").and_then(|v| v.as_i64()).unwrap_or(0),
                            f.get("y").and_then(|v| v.as_i64()).unwrap_or(0),
                        );
                        if item.is_none() && name == "AddBoxCommand" {
                            // The green key opens PIRATE_BOOTY / PIRATE_BOOTY_GOLD (`boxes.json`'s key).
                            let tip = f.get("boxType").and_then(|v| v.as_str()).unwrap_or("");
                            let green = matches!(tip, "PIRATE_BOOTY" | "PIRATE_BOOTY_GOLD");
                            if green && let Some(h) = hash.as_ref() {
                                item = Some((h.clone(), x, y));
                            }
                        }
                        if name == "RemoveCollectableCommand"
                            && f.get("collected").and_then(|v| v.as_bool()) == Some(true)
                            && item.as_ref().map(|i| i.0.as_str()) == hash.as_deref()
                        {
                            done = true;
                        }
                    }
                    if done {
                        break;
                    }
                    let (tx, ty) = match &item {
                        Some((_, x, y)) => (*x, *y),
                        None => {
                            // The same grid as the hunt, to reach a box anywhere on the standard map.
                            let p = (1500 + (sweep % 9) * 2200, 1500 + ((sweep / 9) % 6) * 2200);
                            sweep += 1;
                            p
                        }
                    };
                    p.send(
                        Struct::new("MoveRequest")
                            .with("positionX", p.pos.0)
                            .with("positionY", p.pos.1)
                            .with("targetX", tx)
                            .with("targetY", ty),
                    );
                    p.pos = (tx, ty);
                    if let Some((hash, _, _)) = &item {
                        p.send(Struct::new("CollectBoxRequest").with("itemHash", hash.as_str()));
                    }
                }
            }
            "hunt" => {
                // hunt:<seconds>[:<item>+<item>]: the shortcut items are pressed in turn, one a second, near the alien.
                let items: Vec<&str> = parts.get(2).map_or(vec![], |s| s.split('+').collect());
                let (mut pressed, mut next_item) = (0usize, Instant::now());
                // hunt:<seconds>: keep an alien in view, step towards it and fire every tick. The server is
                // realigned on the estimated position (MoveRequest.positionX), so the estimate cannot drift.
                let secs: f64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(30.0);
                let deadline = Instant::now() + Duration::from_secs_f64(secs);
                let mut target: Option<(i64, i64, i64)> = None;
                // The target's name, to prefer the weak Streuners over a boss that cannot be killed in time.
                let mut weak = false;
                let speed = 294.0f64;
                // No target: sweep the standard maps (21000 x 13100) on a 9 x 6 grid, 2200 apart, so every
                // alien is within the 1800 sight distance of a visited point.
                let mut sweep = 0i64;
                let mut killed = false;
                while Instant::now() < deadline && !killed {
                    for (name, f) in p.read(Some(Duration::from_millis(250))) {
                        let id = f.get("userId").and_then(|v| v.as_i64());
                        let pos = (
                            f.get("x").and_then(|v| v.as_i64()).unwrap_or(0),
                            f.get("y").and_then(|v| v.as_i64()).unwrap_or(0),
                        );
                        if name == "ShipCreateCommand"
                            && f.get("npc").and_then(|v| v.as_bool()) == Some(true)
                            && let Some(id) = id
                        {
                            let name = f.get("userName").and_then(|v| v.as_str()).unwrap_or("");
                            let is_weak = name.contains("Streuner");
                            if target.is_none() || (is_weak && !weak) {
                                target = Some((id, pos.0, pos.1));
                                weak = is_weak;
                            }
                        }
                        if name == "MoveCommand"
                            && let Some(id) = id
                            && target.as_ref().is_some_and(|t| t.0 == id)
                        {
                            target = Some((id, pos.0, pos.1));
                        }
                        if name == "ShipRemoveCommand"
                            && id.is_some()
                            && Some(id.unwrap()) == target.map(|t| t.0)
                        {
                            target = None;
                            weak = false;
                        }
                        if name == "ShipDestroyedCommand" {
                            killed = true;
                        }
                    }
                    if killed {
                        break;
                    }
                    let (px, py) = p.pos;
                    if let Some((id, x, y)) = target {
                        let dx = (x - px) as f64;
                        let dy = (y - py) as f64;
                        let d = (dx * dx + dy * dy).sqrt();
                        let step = (speed * 0.25).min(d);
                        if d > 0.0 {
                            p.pos = (
                                (px as f64 + dx * step / d) as i64,
                                (py as f64 + dy * step / d) as i64,
                            );
                        }
                        p.send(
                            Struct::new("MoveRequest")
                                .with("positionX", px)
                                .with("positionY", py)
                                .with("targetX", x)
                                .with("targetY", y),
                        );
                        p.send(
                            Struct::new("AttackLaserRequest")
                                .with("targetId", id)
                                .with("targetX", x)
                                .with("targetY", y),
                        );
                        if d < 400.0 && !items.is_empty() && Instant::now() >= next_item {
                            next_item = Instant::now() + Duration::from_secs(1);
                            p.send(
                                Struct::new("MenuActionRequest")
                                    .with("menuItemId", items[pressed % items.len()])
                                    .with("actionType", 1)
                                    .with("sourceType", 0),
                            );
                            pressed += 1;
                        }
                    } else {
                        // No alien in view: move to the next grid point (standard maps are 21000 x 13100).
                        let (tx, ty) = (1500 + (sweep % 9) * 2200, 1500 + ((sweep / 9) % 6) * 2200);
                        sweep += 1;
                        p.send(
                            Struct::new("MoveRequest")
                                .with("positionX", px)
                                .with("positionY", py)
                                .with("targetX", tx)
                                .with("targetY", ty),
                        );
                        p.pos = (tx, ty);
                    }
                }
            }
            "shoplists" => {
                // every category the recorded server's shop has (`data/defaults/responses.json`)
                for cat in [
                    "ammunition",
                    "booster",
                    "customization",
                    "drone",
                    "extras",
                    "generator",
                    "laser",
                    "petgear",
                    "protocol",
                    "ship",
                    "shipdesign",
                ] {
                    p.send(Struct::new("ShopItemListRequest").with("category", cat));
                    p.read(None);
                }
                continue;
            }
            "auction_quick" => {
                // auction_quick:<type>:<lootId>
                let t = parts.get(1).copied().unwrap_or("hour");
                let loot = parts.get(2).copied().unwrap_or("");
                p.send(
                    Struct::new("AuctionQuickBuyRequest")
                        .with("type", t)
                        .with("lootId", loot),
                );
            }
            "auction_bid" => {
                // auction_bid:<type>:<lootId>:<price>
                let t = parts.get(1).copied().unwrap_or("hour");
                let loot = parts.get(2).copied().unwrap_or("");
                let price: i64 = parts.get(3).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("AuctionBidRequest")
                        .with("type", t)
                        .with("lootId", loot)
                        .with("price", price),
                );
            }
            "auction_list" => p.send(Struct::new("AuctionListRequest")),
            "namflag_get" => p.send(Struct::new("GetNamFIagRequest")),
            "namflag_set" => {
                let on = parts.get(1).copied() != Some("0");
                p.send(Struct::new("UpdateNamFIagRequest").with("open", on));
            }
            "auction_test" => p.send(Struct::new("AuctionTestRequest")),
            "skill_list" => p.send(Struct::new("SkillTreeListRequest")),
            "skill_convert" => p.send(Struct::new("ConvertResearchPointsRequest")),
            "skill_up" => {
                let id = parts.get(1).copied().unwrap_or("0");
                p.send(Struct::new("UpLevelSkillTreeRequest").with("id", id));
            }
            "skill_reset" => p.send(Struct::new("ResetSkillTreeRequest")),
            "hof_top" => {
                let t: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("HallOfFameTopRequest").with("type", t));
            }
            "hof_pages" => {
                let t: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                let page: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(
                    Struct::new("HallOfFamePagesRequest")
                        .with("type", t)
                        .with("page", page),
                );
            }
            "hof_events" => {
                let t: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("HallOfFameDataListRequest").with("requested", t));
            }
            "gate_parts" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("GalaxyGateBuilderGetGatePartsRequest").with("gateId", id));
            }
            "gate_life" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("GalaxyGateBuilderBuyLifeRequest").with("gateId", id));
            }
            "dispatch_retrievers" => {
                let st: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("DispatchGetRetrieverListRequest").with("statusType", st));
            }
            "dispatch_send" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("DispatchSendRetrieverRequest").with("dispatchId", id));
            }
            "dispatch_instant" => {
                let slot: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("DispatchInstantCompleteRequest").with("slotId", slot));
            }
            "trinity_drop" => {
                p.send(Struct::new("TrinityTrialsDropLevelOptionalRequest"));
            }
            "voyagers_claim" => {
                let lv: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let vip: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("VoyagersClaimPassRewardRequest")
                        .with("rewardLevel", lv)
                        .with("isVip", vip == 1),
                );
            }
            "trinity_claim" => {
                let lv: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let vip: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("TrinityTrialsClaimPassRewardRequest")
                        .with("rewardLevel", lv)
                        .with("isVip", vip == 1),
                );
            }
            "ebl_choose" => {
                let o: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(
                    Struct::new("EternalBlacklightChooseOptionRequest").with("choosenOption", o),
                );
            }
            "rl_select" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("RogueLiteSelectShipRequest").with("loadoutId", id));
            }
            "rl_reward" => {
                p.send(Struct::new("RogueLiteSelectRewardRequest").with("lootId", "x"));
            }
            "rl_change" => {
                p.send(
                    Struct::new("RogueLiteChangeEquipmentRequest")
                        .with("modifiedItemIds", Vec::<i64>::new()),
                );
            }
            "voyagers_enter" => {
                let lv: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let free: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("VoyagersGateEnterRequest")
                        .with("instanceLevel", lv)
                        .with("isFree", free == 1),
                );
            }
            "trinity_enter" => {
                let attr: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let lv: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("TrinityTrialsGateEnterRequest")
                        .with("attributeType", attr)
                        .with("difficulty", lv),
                );
            }
            "skylab_action" => {
                let k = parts.get(1).copied().unwrap_or("BASE_MODULE");
                let sub = parts.get(2).copied().unwrap_or("");
                p.send(
                    Struct::new("SkylabActionRequest")
                        .with("construction", k)
                        .with("subaction", sub),
                );
            }
            "skylab_transport" => {
                // skylab_transport:<countField>:<n>[:fast|instantFinish]
                let field = parts.get(1).copied().unwrap_or("countPrometium");
                let n: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                let mode = parts.get(3).copied().unwrap_or("");
                let mut s = Struct::new("SkylabActionRequest")
                    .with("construction", "TRANSPORT_MODULE")
                    .with("subaction", "startTransport")
                    .with("transportMode", mode);
                if mode != "instantFinish" {
                    s = s.with(field, n);
                }
                p.send(s);
            }
            "skylab_robot" => {
                let k = parts.get(1).copied().unwrap_or("BASE_MODULE");
                let t: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(
                    Struct::new("SkylabPurchaseRobotRequest")
                        .with("construction", k)
                        .with("robotType", t),
                );
            }
            "skylab_view" => {
                let k = parts.get(1).copied().unwrap_or("BASE_MODULE");
                p.send(Struct::new("SkylabViewModuleRequest").with("moduleName", k));
            }
            "season_claim" => {
                let lv: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let mut s = Struct::new("SeasonPassRewardClaimRequest").with("level", lv);
                match parts.get(2).copied() {
                    Some("gold") => s = s.with("goldPass", true).with("extGoldPass", false),
                    Some("ext") => s = s.with("goldPass", false).with("extGoldPass", true),
                    _ => s = s.with("goldPass", false).with("extGoldPass", false),
                }
                p.send(s);
            }
            "season_claim_all" => {
                p.send(Struct::new("SeasonPassRewardClaimAllRequest"));
            }
            "season_refresh" => {
                let q: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("SeasonPassRefreshRequest").with("questId", q));
            }
            "season_level" => {
                let n: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("SeasonPassLevelPurchaseRequest").with("amount", n));
            }
            "returnee_hide" => {
                p.send(Struct::new("ReturneeLoginHideUIItemRequest"));
            }
            "achievements" => {
                let t: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("AchievementListRequest").with("displayTitleId", t));
            }
            "tdm_overview" => {
                p.send(Struct::new("TeamDeathMatchOverviewInitRequest"));
            }
            "tdm_leave" => {
                p.send(Struct::new("TeamDeathMatchLeaveQueueRequest"));
            }
            "tdm_detail" => {
                let m: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(999);
                p.send(Struct::new("TeamDeathMatchDetailRequest").with("matchId", m));
            }
            "tdm_join" => {
                let m: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("TeamDeathMatchJoinRequest").with("matchId", m));
            }
            "tdm_draft" => {
                p.send(
                    Struct::new("TeamDeathMatchDraftConfirmationRequest").with("accepted", false),
                );
            }
            "tdm_exit" => {
                p.send(Struct::new("TeamDeathMatchExitRequest"));
            }
            "sc_overview" => {
                p.send(Struct::new("SectorControlMatchOverviewRequest"));
            }
            "sc_leave" => {
                p.send(Struct::new("SectorControlMatchLeaveQueueRequest"));
            }
            "sc_detail" => {
                let m: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(999);
                p.send(Struct::new("SectorControlMatchDetailRequest").with("matchId", m));
            }
            "sc_join" => {
                let m: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("SectorControlMatchJoinRequest").with("matchId", m));
            }
            "sc_draft" => {
                p.send(
                    Struct::new("SectorControlDraftConfirmationRequest").with("accepted", false),
                );
            }
            "sc_exit" => {
                p.send(Struct::new("SectorControlMatchExitRequest"));
            }
            "exp_back" => p.send(Struct::new("ExpeditionBackRequest")),
            "exp_info" => {
                p.send(Struct::new("ExpeditionInfoRequest"));
            }
            "exp_reset" => {
                p.send(Struct::new("ExpeditionResetRequest"));
            }
            "exp_ticket" => {
                p.send(Struct::new("ExpeditionBuyTicketRequest"));
            }
            "exp_jump" => {
                let lv: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("ExpeditionJumpTargetLevelRequest").with("jumpTargetLevel", lv));
            }
            "exp_ships" => {
                p.send(Struct::new("ExpeditionShipListRequest"));
            }
            "exp_select" => {
                p.send(
                    Struct::new("ExpeditionSelectShipRequest").with("hangarId", Vec::<i64>::new()),
                );
            }
            "exp_activate" => {
                let h: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("ExpeditionActivateShipRequest").with("hangarId", h));
            }
            "voyagers_ui" => {
                p.send(Struct::new("VoyagersUIRequest"));
            }
            "trinity_ui" => {
                let t: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("TrinityTrialsUIRequest").with("optionalType", t));
            }
            "daily_deluxe" => {
                p.send(Struct::new("MonthlyDeluxeClaimRequest"));
            }
            "mini_claim" => {
                p.send(Struct::new("MiniClientRewardClaimRequest"));
            }
            "unity_claim" => {
                let q: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("ClaimUnityClientRewardRequest").with("questId", q));
            }
            "store_req" => {
                let n = parts
                    .get(1)
                    .copied()
                    .unwrap_or("MileageMarketExchangeRequest");
                // store_req:<request>[:<field>=<number, true/false or text>…]
                let mut m = Struct::new(n);
                for (k, v) in parts.iter().skip(2).filter_map(|x| x.split_once('=')) {
                    m = match (v.parse::<i64>(), v.parse::<bool>()) {
                        (Ok(i), _) => m.with(k, i),
                        (_, Ok(b)) => m.with(k, b),
                        _ => m.with(k, v),
                    };
                }
                p.send(m);
            }
            "cbs_req" => {
                let n = parts.get(1).copied().unwrap_or("EquipModuleRequest");
                let m = Struct::new(n).with("battleStationId", 0);
                p.send(m);
            }
            "fiesta_points" => {
                let w: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("Birthday2025PointRewardRequest").with("openWindow", w == 1));
            }
            "fiesta_claim" => {
                let lv: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("Birthday2025ClaimRequest").with("rewardLevel", lv));
            }
            "fiesta_gate" => {
                let lv: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("Birthday2025GateEnterRequest").with("level", lv));
            }
            "vortex_info" => {
                p.send(Struct::new("StrikeAndExitInfoRequest"));
            }
            "vortex_shop" => {
                let ev = parts.get(1).copied().unwrap_or("StrikeAndExit");
                p.send(
                    Struct::new("ExchangeShopRequest")
                        .with("eventName", ev)
                        .with("action", 0),
                );
            }
            "clan_firma" => {
                let n: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("ChangeClanFirmaRequest").with("firma", n));
            }
            "clan_found" => {
                let tag = parts.get(1).copied().unwrap_or("T");
                let name = parts.get(2).copied().unwrap_or("Tester");
                p.send(
                    Struct::new("FoundClanRequest")
                        .with("clanTag", tag)
                        .with("clanName", name)
                        .with("clanDescription", ""),
                );
            }
            "clan_found_empty" => {
                p.send(
                    Struct::new("FoundClanRequest")
                        .with("clanTag", "")
                        .with("clanName", "")
                        .with("clanDescription", ""),
                );
            }
            "clan_found_tag" => {
                let tag = parts.get(1).copied().unwrap_or("TAG");
                p.send(
                    Struct::new("FoundClanRequest")
                        .with("clanTag", tag)
                        .with("clanName", "")
                        .with("clanDescription", ""),
                );
            }
            "clan_found_name" => {
                let name = parts.get(1).copied().unwrap_or("Tester");
                p.send(
                    Struct::new("FoundClanRequest")
                        .with("clanTag", "")
                        .with("clanName", name)
                        .with("clanDescription", ""),
                );
            }
            "clan_req" => {
                let n = parts.get(1).copied().unwrap_or("ClanListRequest");
                let mut m = Struct::new(n);
                if n == "ClanListRequest" {
                    m = m.with("type", 0);
                }
                if n == "ShowClanInfoRequest" {
                    m = m.with("clanId", 0);
                }
                if n == "ApplyClanRequest" {
                    m = m.with("clanId", 0);
                }
                if n == "DeleteClanApplyRequest" {
                    m = m.with("applyId", 0);
                }
                if n == "ClanSearchNameTagRequest" {
                    m = m.with("lookup", "x");
                }
                if n == "BattleStationHistoryListRequest" {
                    m = m.with("startIndex", 0);
                }
                if n == "ApplyAcceptRequest" || n == "ApplyDeclineRequest" {
                    m = m.with("applyId", 0);
                }
                p.send(m);
            }
            "group_invite_name" => {
                let n = parts.get(1).copied().unwrap_or("Tester");
                p.send(Struct::new("InvitationCreationRequest").with("name", n));
            }
            "group_invite_id" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("GroupInvitationRequest").with("candidateId", id));
            }
            "group_accept" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("InvitationAcceptRequest").with("inviterId", id));
            }
            "group_reject" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("InvitationRejectRequest").with("inviterId", id));
            }
            "group_cancel" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("InvitationCancelRequest").with("candidateId", id));
            }
            "group_leave" => {
                p.send(Struct::new("LeaveGroupRequest"));
            }
            "group_kick" => {
                p.send(Struct::new("KickMemberRequest").with("memberId", 0));
            }
            "group_changeleader" => {
                p.send(Struct::new("ChangeLeaderRequest").with("memberId", 0));
            }
            "group_mode" => {
                p.send(Struct::new("InvitationModeRequest"));
            }
            "group_pingpos" => {
                p.send(Struct::new("PingPositionRequest").with("x", 0).with("y", 0));
            }
            "group_pingmember" => {
                p.send(Struct::new("PingMemberRequest").with("memberId", 0));
            }
            "group_follow" => {
                p.send(Struct::new("FollowRequest").with("memberId", 0));
            }
            "cc_command" => {
                p.send(Struct::new("CCommandRequest").with("name", "jump"));
            }
            "lock_reroll" => {
                let i: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("LockAttributeItemRerollRequest")
                        .with("targetItemId", i)
                        .with("lockIndexList", Vec::<i64>::new()),
                );
            }
            "space_search" => {
                let a: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("SpaceSearchRequest").with("action", a));
            }
            "urgent_accept" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("DiminishingQuestAcceptQuestRequest").with("questId", id));
            }
            "ship_warp" => {
                let s: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("ShipWarpRequest").with("shipId", s));
            }
            "captain" => {
                let c = parts.get(1).copied().unwrap_or("getRosterList");
                p.send(Struct::new("CaptainActionRequest").with("command", c));
            }
            "qfc" => {
                let i: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("QuantumFluidCoreRequest").with("itemId", i));
            }
            "qfc_forge" | "qfc_recycle" => {
                let i: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let t: i64 = if parts[0] == "qfc_forge" { 1 } else { 2 };
                p.send(
                    Struct::new("QuantumFluidCoreRequest")
                        .with("ItemId", i)
                        .with("type", t),
                );
            }
            "rzone_cancel_signup" => {
                p.send(Struct::new("RzoneCancelSignUpRequest"));
            }
            "rzone_confirm" => {
                p.send(Struct::new("RzoneConfirmRequest"));
            }
            "rzone_cancel" => {
                p.send(Struct::new("RzoneCancelRequest"));
            }
            "rzone_leave" => {
                p.send(Struct::new("RzoneLeaveMapRequest"));
            }
            "rzone_signup" => {
                p.send(Struct::new("RzoneSignUpRequest"));
            }
            "reward_content" => {
                p.send(Struct::new("RewardContentRequest"));
            }
            "lottery" => {
                let n: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("LotteryRequest").with("quantity", n));
            }
            "cc_init" => {
                p.send(Struct::new("CCInitRequest"));
            }
            "recall_action" => {
                p.send(
                    Struct::new("RecallBattlePassActionRequest")
                        .with("requestId", 1)
                        .with("specialId", 0),
                );
            }
            "recall_claim" => {
                p.send(Struct::new("RecallBattlePassRewardClaimRequest").with("requestId", 1));
            }
            "recall_claimall" => {
                p.send(Struct::new("RecallBattlePassRewardClaimAllRequest").with("requestId", 1));
            }
            "recall_level" => {
                p.send(Struct::new("RecallBattlePassLevelPurchaseRequest").with("requestId", 1));
            }
            "recall_mission" => {
                p.send(Struct::new("RecallBattlePassMissionRequest").with("requestId", 1));
            }
            "recall_refresh" => {
                p.send(Struct::new("RecallBattlePassMissionRefreshRequest").with("requestId", 1));
            }
            "battle_pass_collect" => {
                p.send(Struct::new("BattlePassCollectRequest"));
            }
            "battle_pass_exchange" => {
                let name = parts.get(1).copied().unwrap_or("nope");
                p.send(Struct::new("BattlePassKeyExchangeRequest").with("exchangeReward", name));
            }
            "battle_pass_filter" => {
                p.send(Struct::new("BattlePassSetFilterRequest"));
            }
            "synthesis_inventory" => {
                p.send(Struct::new("SynthesisInventoryRequest"));
            }
            "synthesis_item" => {
                let id = parts.get(1).copied().unwrap_or("nope");
                p.send(Struct::new("SynthesisItemRequest").with("synthesisId", id));
            }
            "xeno_config" => {
                p.send(Struct::new("XenoResonatorConfigRequest"));
            }
            "xeno_inventory" => {
                p.send(Struct::new("XenoResonatorInventoryRequest"));
            }
            "xeno_upgrade" => {
                // xeno_upgrade:<main>[:<m1>:<m2>:<m3>:<m4>]
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let mats: Vec<i64> = parts
                    .iter()
                    .skip(2)
                    .filter_map(|v| v.parse().ok())
                    .collect();
                p.send(
                    Struct::new("XenoResonatorUpgradeRequest")
                        .with("mainItemId", id)
                        .with("materialItemIds", mats),
                );
            }
            "xeno_effect" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let op: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(1);
                let material = parts.get(3).copied().unwrap_or("");
                p.send(
                    Struct::new("XenoResonatorEffectRequest")
                        .with("itemId", id)
                        .with("operation", op)
                        .with("materialLootId", material),
                );
            }
            "rankings_events" => {
                let k: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("RankingsEventsInfoRequest").with("rankType", k));
            }
            "dispatch_sendgate" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("DispatchSendGateRequest").with("gateId", id));
            }
            "dispatch_collectgate" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("DispatchCollectGateRewardRequest").with("gateId", id));
            }
            "dispatch_collect" => {
                let slot: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("DispatchCollectRetrieverRequest").with("slotId", slot));
            }
            "dispatch_buyslot" => {
                p.send(Struct::new("DispatchBuySlotRequest"));
            }
            "dispatch_gates" => {
                p.send(Struct::new("DispatchGetGateListRequest"));
            }
            "dispatch_package" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("DispatchGetRewardPackageRequest").with("dispatchId", id));
            }
            "jcpu_get" => {
                p.send(Struct::new("LegacyModule").with("message", "JCPU|GET"));
            }
            "egg_trigger" => {
                p.send(Struct::new("EggTriggerRequest").with("eggTriggerType", 0));
            }
            "gate_setup" => {
                let gid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("GalaxyGateBuilderSetupGateRequest").with("gateId", gid));
            }
            "gate_mult" => {
                let gid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let n: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(1);
                let mult = parts.get(3).copied().unwrap_or("0") == "1";
                p.send(
                    Struct::new("GalaxyGateBuilderMultiEnergyRequest")
                        .with("gateId", gid)
                        .with("spinAmount", n)
                        .with("useMultiplier", mult),
                );
            }
            "gate_spin" => {
                let n: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("GalaxyGateBuilderSaveSpinAmountRequest").with("spinAmount", n));
            }
            "autopilot_info" => p.send(Struct::new("AutopilotInfoRequest")),
            "autopilot_save" => {
                p.send(
                    Struct::new("AutopilotInfoSaveRequest")
                        .with("autopilotInfos", parts.get(1).copied().unwrap_or("")),
                );
            }
            "activate" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("HangarShipActivateShipRequest").with("shipId", id));
            }
            "quest_accept" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("QuestAcceptRequest").with("questId", id));
            }
            "quest_cancel" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("QuestCancelRequest").with("questId", id));
            }
            "map_asset" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("MapAssetActivationRequest").with("mapAssetId", id));
            }
            "pet_request" => {
                // pet_request:<type>
                let t: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("PetRequest").with("petRequestType", t));
            }
            "pet_gear" => {
                let t: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("PetGearActivationRequest").with(
                    "gearTypeToActivate",
                    Struct::new("PetGearTypeModule").with("typeValue", t),
                ));
            }
            "quest_giver" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("QuestGiverApproachedRequest").with("questGiverId", id));
            }
            "auto_buy_ammo" => {
                // auto_buy_ammo:<itemId>:<ammoLootId>
                let id: i64 = match parts.get(1).copied() {
                    Some("@last") => p.last_item,
                    v => v.and_then(|v| v.parse().ok()).unwrap_or(0),
                };
                let ammo = parts.get(2).copied().unwrap_or("");
                p.send(
                    Struct::new("HangarShipAutoBuyCpuAmmoRequest")
                        .with("itemId", id)
                        .with("ammoLootId", ammo),
                );
            }
            "collect_box" => {
                let h = parts.get(1).copied().unwrap_or("");
                p.send(
                    Struct::new("CollectBoxRequest")
                        .with("itemHash", h)
                        .with("boxX", 0i32)
                        .with("boxY", 0i32)
                        .with("posX", 0i32)
                        .with("posY", 0i32),
                );
            }
            "harvest" => {
                let h = parts.get(1).copied().unwrap_or("");
                p.send(Struct::new("HarvestRequest").with("itemHash", h));
            }
            "attack_laser" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("AttackLaserRequest").with("targetId", id));
            }
            "attack_rocket_req" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("AttackRocketRequest").with("targetId", id));
            }
            "kill_repair" => {
                let kind: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("KillScreenRepairRequest").with(
                    "selection",
                    Struct::new("KillScreenOptionTypeModule").with("repairTypeValue", kind),
                ));
            }
            "jump" => {
                // The client jumps from a portal: find the map's portal, fly to it, then send `JumpRequest`.
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut gate: Option<(i64, i64)> = None;
                while Instant::now() < deadline && gate.is_none() {
                    for (name, f) in p.read(Some(Duration::from_millis(250))) {
                        if name == "JumpgateCreateCommand" {
                            let x = f.get("x").and_then(|v| v.as_i64()).unwrap_or(0);
                            let y = f.get("y").and_then(|v| v.as_i64()).unwrap_or(0);
                            if x != 0 || y != 0 {
                                gate = Some((x, y));
                                break;
                            }
                        }
                    }
                }
                if let Some((x, y)) = gate {
                    // The client flies to the portal; the probe reports the arrival at once (`positionX/Y` is the
                    // ship's current position, not the start of the trip) so that both servers see it in the
                    // portal's radius before `JumpRequest`.
                    p.send(
                        Struct::new("MoveRequest")
                            .with("positionX", x)
                            .with("positionY", y)
                            .with("targetX", x)
                            .with("targetY", y),
                    );
                    p.pos = (x, y);
                    // Let the world's next tick run `check_gates` (0.1 s) before the jump request.
                    p.read(Some(Duration::from_millis(600)));
                }
                p.send(Struct::new("JumpRequest"));
            }
            "attack_abort" => p.send(Struct::new("AttackAbortLaserRequest")),
            "instant_repair" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("InstantRepairRequest").with("repairAssetId", id));
            }
            "sell_ore" => {
                // sell_ore:<oreType>:<count>
                let t: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let n: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("TradeSellOreRequest").with(
                        "toSell",
                        Struct::new("OreCountModule")
                            .with(
                                "oreType",
                                lo_protocol::Value::Struct(Box::new(
                                    Struct::new("OreTypeModule").with("typeValue", t),
                                )),
                            )
                            .with("count", n),
                    ),
                );
            }
            "trade" => p.send(Struct::new("TradeRequest")),
            "shoplist" => {
                let cat = parts.get(1).copied().unwrap_or("");
                p.send(Struct::new("ShopItemListRequest").with("category", cat));
            }
            "legacy" => {
                // legacy:<text> (the old text protocol: "AEQ|1", "i|@npc", ...)
                let text = parts[1..]
                    .join(":")
                    .replace("@npc", &p.last_npc.to_string());
                p.send(Struct::new("LegacyModule").with("message", text.as_str()));
            }
            "cfg" => {
                // cfg:<n>: the client's old text protocol (LegacyModule "S|CFG|n|<user>|<key>")
                let n: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(
                    Struct::new("LegacyModule").with("message", &format!("S|CFG|{n}|1|c") as &str),
                );
            }
            "model" => {
                // model:<shipId>:<lootId>
                let sid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let loot = parts.get(2).copied().unwrap_or("");
                p.send(
                    Struct::new("HangarShipChangeShipModelRequest")
                        .with("shipId", sid)
                        .with("lootId", loot),
                );
            }
            "button" => {
                // button:<itemId>
                p.send(
                    Struct::new("UIButtonTriggerRequest")
                        .with("itemId", parts.get(1).copied().unwrap_or("")),
                );
            }
            "logout_cancel" => p.send(Struct::new("LogoutCancelRequest")),
            "logout" => p.send(Struct::new("UIButtonTriggerRequest").with("itemId", "logout")),
            "track" => p.send(
                Struct::new("TrackVariableRequest")
                    .with("data", lo_protocol::Value::List(Vec::new())),
            ),
            "probar" => p.send(
                Struct::new("ProActionBarOpenStateChangeRequest").with("proActionBarOpened", true),
            ),
            "quest_closed" => {
                p.send(Struct::new("QuestGiverWindowClosedRequest").with("questGiverId", 1i32))
            }
            "dontshow_get" => p.send(Struct::new("CommandCenterGetDontShowRequest")),
            "dontshow" => {
                p.send(Struct::new("CommandCenterUpdateDontShowRequest").with("inspected", true))
            }
            "news_click" => {
                // news_click:<newsId>
                p.send(
                    Struct::new("CommandCenterNewsClickedRequest")
                        .with("newsId", parts.get(1).copied().unwrap_or(""))
                        .with("eventId", 0i64),
                );
            }
            "news_info" => {
                // news_info:<newsId>[:<newsId>...]
                let list: Vec<lo_protocol::Value> = parts[1..]
                    .iter()
                    .map(|id| {
                        lo_protocol::Value::from(
                            Struct::new("CommandCenterNewsModule")
                                .with("newsId", *id)
                                .with("eventId", 0i64)
                                .with("clickCount", 0i32),
                        )
                    })
                    .collect();
                p.send(
                    Struct::new("CommandCenterNewsInfoRequest")
                        .with("newsInfo", lo_protocol::Value::List(list)),
                );
            }
            "logbook" => {
                let page: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("LogbookDataListRequest").with("startIndex", page));
            }
            "balance" => {
                let page: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(Struct::new("BalanceInfoListRequest").with("page", page));
            }
            "reset_settings" => p.send(Struct::new("ResetSettingsRequest")),
            "quest_settings" => {
                p.send(Struct::new("QuestSettingsRequest").with("showFinished", true))
            }
            "slotbar" => {
                // slotbar:<item>:<fromBar>:<fromSlot>:<toBar>:<toSlot>
                let g = |i: usize| parts.get(i).copied().unwrap_or("");
                p.send(
                    Struct::new("SlotBarConfigSetRequest")
                        .with("menuItemId", g(1))
                        .with("slotBarIdFrom", g(2))
                        .with("slotIdFrom", g(3).parse::<i32>().unwrap_or(-1))
                        .with("slotBarIdTo", g(4))
                        .with("slotIdTo", g(5).parse::<i32>().unwrap_or(-1)),
                );
            }
            "window_update" => {
                // window_update:<itemId>:<maximized 1|0>
                let item = parts.get(1).copied().unwrap_or("");
                let max = parts.get(2).copied() == Some("1");
                p.send(
                    Struct::new("UIWindowUpdateRequest")
                        .with("itemId", item)
                        .with("posX", 10i32)
                        .with("posY", 20i32)
                        .with("width", 800i32)
                        .with("height", 600i32)
                        .with("maximized", max),
                );
            }
            "mail_init" => p.send(Struct::new("UserMessageInitRequest")),
            "mail_targets" => p.send(Struct::new("UserMessageGetTargetRequest")),
            "mail_inbox" => {
                let start: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("UserMessageInboxListRequest").with("startIndex", start));
            }
            "mail_outbox" => {
                let start: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("UserMessageOutboxListRequest").with("startIndex", start));
            }
            "mail_read" => {
                // mail_read:<id>: mark read
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("UserMessageUpdateStatusRequest")
                        .with("inbox", true)
                        .with("status", 3i32)
                        .with("ids", lo_protocol::Value::List(vec![id.into()])),
                );
            }
            "mail_delete" => {
                // mail_delete:<id>
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("UserMessageDeleteRequest")
                        .with("inbox", true)
                        .with("deleteIds", lo_protocol::Value::List(vec![id.into()])),
                );
            }
            "mail_loot" => {
                // mail_loot:<id>
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("UserMessageLootRequest")
                        .with("ids", lo_protocol::Value::List(vec![id.into()])),
                );
            }
            "mail_send" => {
                // mail_send:<recipient>:<subject>:<body>
                let to = parts.get(1).copied().unwrap_or("");
                let subject = parts.get(2).copied().unwrap_or("Subject");
                let body = parts.get(3).copied().unwrap_or("Body text");
                p.send(
                    Struct::new("UserMessageSendRequest")
                        .with("subject", subject)
                        .with("body", body)
                        .with("recipientType", "")
                        .with("recipients", lo_protocol::Value::List(vec![to.into()]))
                        .with("parentId", 0i32)
                        .with("parentType", 0i32)
                        .with("hCaptchaToken", ""),
                );
            }
            "note_list" => p.send(Struct::new("UserMessageNoteListRequest")),
            "note_add" => p.send(
                Struct::new("UserMessageNoteAddRequest")
                    .with("subject", "Note")
                    .with("body", "A note to self"),
            ),
            "note_update" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("UserMessageNoteUpdateRequest")
                        .with("noteId", id)
                        .with("subject", "Changed")
                        .with("body", "Changed body"),
                );
            }
            "note_delete" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("UserMessageNoteDeleteRequest").with("noteId", id));
            }
            "blacklist_add" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("BlackListAddRequest").with("blackUserId", id));
            }
            "blacklist_del" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("BlackListDeleteRequest").with("blackUserId", id));
            }
            "rename" => p.send(
                Struct::new("InternalPilotBioUpdateUserNameRequest")
                    .with("userName", parts.get(1).copied().unwrap_or("")),
            ),
            "bio_card" => {
                p.send(Struct::new("InternalPilotBioRequest").with("userId", 100000001i64))
            }
            "bio_status" => p.send(
                Struct::new("InternalPilotBioUpdateStatusRequest")
                    .with("statusMessage", parts.get(1).copied().unwrap_or("Hello")),
            ),
            "bio_update" => p.send(
                Struct::new("InternalPilotBioUpdateRequest")
                    .with("country", "France")
                    .with("city", "Paris")
                    .with("interest", "space")
                    .with("contact", "none")
                    .with("sex", "x")
                    .with("age", 30i32)
                    .with("day", 1i32)
                    .with("month", 1i32)
                    .with("year", 2000i32)
                    .with("privacySettingsUserInfo", 1i32)
                    .with("privacySettingsSkilltree", 1i32)
                    .with("privacySettingsMessages", 1i32)
                    .with("privacySettingsEquipment", 1i32)
                    .with("privacySettingsClan", 1i32)
                    .with("userId", 100000001i64),
            ),
            "chat_auth" => {
                // chat_auth:<endpointId>[:<language>]
                p.send(
                    Struct::new("ChatAuthenticateUserRequest")
                        .with("endpointId", parts.get(1).copied().unwrap_or("ep_1"))
                        .with("language", parts.get(2).copied().unwrap_or("en")),
                );
            }
            "contact_list" => {
                let start: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("ContactListRequest").with("startIndex", start));
            }
            "contact_request" => {
                // contact_request:<type>:<userName>
                let t: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("ContactRequest")
                        .with("contactRequestType", t)
                        .with("userName", parts.get(2).copied().unwrap_or(""))
                        .with("userId", 0i32),
                );
            }
            "contact_filters" => p.send(
                Struct::new("ContactListSettingsModule")
                    .with("showFriends", false)
                    .with("showClanMembers", true)
                    .with("showRequests", false)
                    .with("showBlacklistPlayers", true),
            ),
            "contact_block" => {
                let on = parts.get(1).copied() != Some("0");
                p.send(
                    Struct::new("ContactListBlockInvitationsModule")
                        .with("blockAllInvitations", on),
                );
            }
            "blacklist" => p.send(Struct::new("BlackListGetRequest")),
            "invite_block" => p.send(Struct::new("GroupInvitationBlockToggleRequest")),
            "rank_reward" => {
                // rank_reward:<rankType>:<ranking>
                let rt: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let rk: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("RankRewardRequest")
                        .with("rankType", rt)
                        .with("ranking", rk),
                );
            }
            "bank" => p.send(Struct::new("UridiumBankClaimRequest")),
            "evoucher" => p.send(Struct::new("EvoucherHistoryListRequest")),
            "quest_privilege" => {
                let qid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("QuestPrivilegeRequest").with("questId", qid));
            }
            "daily_info" => p.send(Struct::new("DailyLoginRewardDayRequest")),
            "daily_claim" => p.send(Struct::new("DailyLoginClaimTodayRequest")),
            "quest_info" => {
                let qid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("QuestInfoRequest").with("questId", qid));
            }
            "display_settings" => {
                // display_settings:<use2d 1|0>
                let two = parts.get(1).copied() == Some("1");
                let mut s = Struct::new("DisplaySettingsRequest");
                for (k, v) in [
                    ("displayPlayerName", true),
                    ("displayResources", true),
                    ("displayBoxes", true),
                    ("displayChat", true),
                    ("displayUse2d", two),
                ] {
                    s = s.with(k, v);
                }
                p.send(s);
            }
            "settings" => {
                // settings:<Gameplay|Audio|Quality|Window>
                let kind = parts.get(1).copied().unwrap_or("Gameplay");
                let msg = match kind {
                    "Audio" => Struct::new("AudioSettingsRequest")
                        .with("sound", 3i32)
                        .with("music", 5i32)
                        .with("voice", 7i32)
                        .with("playCombatMusic", false),
                    "Quality" => Struct::new("QualitySettingsRequest")
                        .with("qualityAttack", 2i32)
                        .with("qualityBackground", 2i32)
                        .with("qualityPresetting", 2i32)
                        .with("qualityCustomized", false)
                        .with("qualityPOIzone", 1i32)
                        .with("qualityShip", 2i32)
                        .with("qualityEngine", 2i32)
                        .with("qualityExplosion", 2i32)
                        .with("qualityCollectables", 2i32)
                        .with("qualityEffect", 2i32),
                    "Window" => Struct::new("WindowSettingsRequest")
                        .with("minimapScale", 5i32)
                        .with("slotmenuPosition", "10,20|0,0")
                        .with("slotMenuOrder", "0")
                        .with("stageSize", "1600x900")
                        .with("hideAllWindows", false),
                    _ => Struct::new("GameplaySettingsRequest")
                        .with("autoBoost", false)
                        .with("autoRefinement", true)
                        .with("quickslotStopAttack", true)
                        .with("doubleclickAttack", true)
                        .with("autoChangeAmmo", true)
                        .with("autoStart", false)
                        .with("autoBuyGreenBootyKeys", true),
                };
                p.send(msg);
            }
            "hint" => {
                // hint:<content>[:archive]
                let c: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let archive = parts.get(2).copied() == Some("archive");
                p.send(
                    Struct::new("HintWindowClosedRequest")
                        .with(
                            "closedWindow",
                            Struct::new("HintWindowModule").with("content", c),
                        )
                        .with("wasOpenedFromArchive", archive),
                );
            }
            "ship_select" => {
                let id: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("ShipSelectRequest").with("targetId", id));
            }
            "hangar" => p.send(Struct::new("HangarListRequest")),
            "favourite" => {
                // favourite:<shipId>:<1|0>
                let sid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let on = parts.get(2).copied().unwrap_or("1") == "1";
                p.send(
                    Struct::new("HangarShipFavouriteRequest")
                        .with("favourite", on)
                        .with("shipId", sid),
                );
            }
            "buy" => {
                // buy:<lootId>:<amount>:<category>:<buyCategory>
                let loot = parts.get(1).copied().unwrap_or("");
                let amount: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(1);
                let category = parts.get(3).copied().unwrap_or("");
                let buy_category = parts.get(4).copied().unwrap_or("");
                p.send(
                    Struct::new("ShopItemBuyRequest")
                        .with("action", "")
                        .with("category", category)
                        .with("petName", "")
                        .with("amount", amount)
                        .with("level", "1")
                        .with("lootId", loot)
                        .with("buyCategory", buy_category),
                );
            }
            "menu" => {
                // menu:<menuItemId>:<actionType>
                let id = parts.get(1).copied().unwrap_or("");
                let action: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(
                    Struct::new("MenuActionRequest")
                        .with("menuItemId", id)
                        .with("actionType", action)
                        .with("sourceType", 0),
                );
            }
            "asm_build" => {
                // asm_build:<recipeLootId>:<amount>
                let key = parts.get(1).copied().unwrap_or("");
                let n: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(
                    Struct::new("AssemblyBuildRequest")
                        .with("recipeLootId", key)
                        .with("targetItemId", 0)
                        .with("amount", n),
                );
            }
            "disassemble" => {
                // disassemble:<recipeLootId>:<itemId>
                let key = parts.get(1).copied().unwrap_or("");
                let iid: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("DisassemblyRequest")
                        .with("recipeLootId", key)
                        .with("itemId", iid),
                );
            }
            "up_build" => {
                // up_build:<recipeLootId>:<targetItemId>:<amount>
                let key = parts.get(1).copied().unwrap_or("");
                let tid: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                let n: i64 = parts.get(3).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(
                    Struct::new("AssemblyBuildRequest")
                        .with("recipeLootId", key)
                        .with("targetItemId", tid)
                        .with("amount", n),
                );
            }
            "up_collect" => {
                let key = parts.get(1).copied().unwrap_or("");
                let tid: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("AssemblyCollectRequest")
                        .with("recipeLootId", key)
                        .with("targetItemId", tid),
                );
            }
            "up_skip" => {
                let key = parts.get(1).copied().unwrap_or("");
                let tid: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("AssemblySkipRequest")
                        .with("recipeLootId", key)
                        .with("targetItemId", tid),
                );
            }
            "asm_collect" => {
                let key = parts.get(1).copied().unwrap_or("");
                p.send(
                    Struct::new("AssemblyCollectRequest")
                        .with("recipeLootId", key)
                        .with("targetItemId", 0),
                );
            }
            "asm_skip" => {
                let key = parts.get(1).copied().unwrap_or("");
                p.send(
                    Struct::new("AssemblySkipRequest")
                        .with("recipeLootId", key)
                        .with("targetItemId", 0),
                );
            }
            "asm_collectall" => {
                let key = parts.get(1).copied().unwrap_or("");
                let one: lo_protocol::Value = lo_protocol::Struct::new("AssemblyRecipeKeyModule")
                    .with("lootId", key)
                    .with("targetId", 0i32)
                    .into();
                p.send(
                    Struct::new("AssemblyCollectAllRequest")
                        .with("allRequests", lo_protocol::Value::List(vec![one])),
                );
            }
            "asm_filter" => {
                // asm_filter:<filterType>: filterType 0 or 1
                let f: i32 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("AssemblySetFilterRequest")
                        .with("filterType", f)
                        .with(
                            "assemblyWindowSettingsModule",
                            Struct::new("AssemblyWindowSettingsModule")
                                .with("filterType", f)
                                .with("assemblyItemFilters", lo_protocol::Value::List(Vec::new())),
                        ),
                );
            }
            "asm_select" => {
                let key = parts.get(1).copied().unwrap_or("");
                p.send(
                    Struct::new("AssemblyRecipeSelectRequest")
                        .with("recipeLootId", key)
                        .with("targetItemId", 0),
                );
            }
            "pet_rename" => {
                let name = parts.get(1).copied().unwrap_or("");
                p.send(Struct::new("HangarShipRenamePetRequest").with("name", name));
            }
            "pet_unlock" => {
                let slot = parts.get(1).copied().unwrap_or("");
                p.send(Struct::new("HangarShipUnlockSlotRequest").with("slotset", slot));
            }
            "gate_info" => {
                p.send(Struct::new("GalaxyGateBuilderInfoRequest"));
            }
            "armory_info" => {
                p.send(Struct::new("ArmoryUnlockInfoRequest"));
            }
            "armory_select" => {
                let g: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("ArmoryUnlockSelectGroupRequest").with("group", g));
            }
            "armory_draw" => {
                let n: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1);
                let t: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(1);
                p.send(
                    Struct::new("ArmoryUnlockDrawRequest")
                        .with("count", n)
                        .with("type", t),
                );
            }
            "armory_claim" => {
                let i: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("ArmoryUnlockClaimRequest").with("index", i));
            }
            "restab_reroll" | "restab_recycle" => {
                let iid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let class = if parts[0] == "restab_recycle" {
                    "UnstableModuleRecycleRequest"
                } else {
                    "UnstableModuleRerollRequest"
                };
                p.send(Struct::new(class).with("itemId", iid));
            }
            "restab_salvage" => {
                let iid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let on = parts.get(2).copied().unwrap_or("1") == "1";
                p.send(
                    Struct::new("UnstableModuleRestabiliseRequest")
                        .with("itemId", iid)
                        .with("isSalvage", on),
                );
            }
            "refine" => {
                // refine:<oreType>:<count>
                let t: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let n: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                let ore = lo_protocol::Struct::new("OreCountModule")
                    .with(
                        "oreType",
                        lo_protocol::Value::Struct(Box::new(
                            Struct::new("OreTypeModule").with("typeValue", t),
                        )),
                    )
                    .with("count", n);
                p.send(
                    Struct::new("LabRefinementRequest")
                        .with("toProduce", lo_protocol::Value::Struct(Box::new(ore))),
                );
            }
            "lab_upgrade" => {
                // lab_upgrade:<part>:<oreType>:<count>
                let part: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let t: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                let n: i64 = parts.get(3).and_then(|v| v.parse().ok()).unwrap_or(0);
                let ore = lo_protocol::Struct::new("OreCountModule")
                    .with(
                        "oreType",
                        lo_protocol::Value::Struct(Box::new(
                            Struct::new("OreTypeModule").with("typeValue", t),
                        )),
                    )
                    .with("count", n);
                p.send(
                    Struct::new("LabUpdateItemRequest")
                        .with(
                            "itemToUpdate",
                            lo_protocol::Value::Struct(Box::new(
                                Struct::new("LabItemModule").with("itemValue", part),
                            )),
                        )
                        .with("updateWith", lo_protocol::Value::Struct(Box::new(ore))),
                );
            }
            "lab" => {
                p.send(Struct::new("LabUpdateRequest"));
            }
            "config_clear" => {
                // config_clear:<shipId>:<configId>
                let sid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let cid: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("HangarShipClearConfigRequest")
                        .with("wipe", 0)
                        .with("shipId", sid)
                        .with("configId", cid),
                );
            }
            "config_import" => {
                // config_import:<originShipId>:<targetShipId>
                let src: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let dst: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("HangarShipImportConfigRequest")
                        .with("originShipId", src)
                        .with("targetShipId", dst),
                );
            }
            "config_load" => {
                // config_load:<shipId>
                let sid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("HangarShipLoadConfigRequest").with("shipId", sid));
            }
            "config_save" => {
                // config_save:<shipId>
                let sid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("HangarShipSaveConfigRequest").with("shipId", sid));
            }
            "sell_drone" => {
                // sell_drone:<droneId>
                let uid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("HangarShipSellDroneRequest").with("droneId", uid));
            }
            "sell" => {
                // sell:<itemId>:<quantity>
                let iid: i64 = match parts.get(1).copied() {
                    Some("@last") => p.last_item,
                    v => v.and_then(|v| v.parse().ok()).unwrap_or(0),
                };
                let qty: i64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(1);
                let pk = lo_protocol::Value::Struct(Box::new(
                    Struct::new("InventoryItemSellPack")
                        .with("itemId", iid)
                        .with("quantity", qty),
                ));
                p.send(
                    Struct::new("HangarShipSellItemRequest")
                        .with("itemList", lo_protocol::Value::List(vec![pk])),
                );
            }
            "hangar_move" => {
                // hangar_move:<itemId[,itemId]...>:<source>:<destination>:<configId>:<hangarId>:<droneId>
                let ids: Vec<i64> = parts
                    .get(1)
                    .copied()
                    .unwrap_or("")
                    .split(',')
                    .filter_map(|v| v.parse().ok())
                    .collect();
                let conf: i64 = parts.get(4).and_then(|v| v.parse().ok()).unwrap_or(0);
                let hangar: i64 = parts.get(5).and_then(|v| v.parse().ok()).unwrap_or(0);
                let drone: i64 = parts.get(6).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(
                    Struct::new("HangarShipMoveItemsRequest")
                        .with("items", ids)
                        .with("source", parts.get(2).copied().unwrap_or(""))
                        .with("destination", parts.get(3).copied().unwrap_or(""))
                        .with("configId", conf)
                        .with("hangarId", hangar)
                        .with("droneId", drone),
                );
            }
            "detail" => {
                // HangarShipDetailRequest:<shipId> (default: the active ship, 0)
                let sid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("HangarShipDetailRequest").with("shipId", sid));
            }
            "equipment" => {
                // HangarShipEquipmentRequest:<shipId> (default: the active ship, 0)
                let sid: i64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                p.send(Struct::new("HangarShipEquipmentRequest").with("shipId", sid));
            }
            "wait" => {
                let s: f64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(1.0);
                p.read(Some(Duration::from_secs_f64(s)));
                continue;
            }
            other => panic!("unknown step {other:?}"),
        }
        // A bounded tail read: a map in view keeps sending MoveCommand, so the old quiet-based read
        // could wait forever.
        p.read(Some(Duration::from_secs(6)));
    }
    // `login` and `ready` are sent without reading in between: read their answers here.
    p.read(Some(Duration::from_secs(6)));
}
