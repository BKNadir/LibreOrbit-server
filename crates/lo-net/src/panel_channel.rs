//! The panel's game menus while the game runs (`panel_channel.py`): Shop, Hangar, Skylab and Auction, asked for by HTTP on this computer.
//!
//! A request becomes the client's own packet in the player's session (same prices, rules and counters as in the game), so the client sees the
//! replies too. The key changes at every start: `<logs>/panel_channel.json` `{port, key, pid}`, sent back in the `X-Anahtar` header.

use crate::multiplayer::{Hub, equal, read_body, read_head, response};
use crate::player::Kind;
use crate::*;
use lo_core::pytime::now as clock;
use lo_core::settings::truthy;
use lo_game::panel_view::View;
use std::collections::HashMap;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::sync::oneshot;

pub const PORT: u16 = 8098;
/// The panel gives up after 10 s.
const LIMIT: Duration = Duration::from_secs(10);

/// An HTTP status with its reason, or the answer.
type Answer = Result<Value, (u16, &'static str)>;
type Fields = serde_json::Map<String, Value>;

/// A question of the panel for the session that plays.
pub(crate) struct Ask {
    path: String,
    query: HashMap<String, String>,
    body: Value,
    reply: oneshot::Sender<Answer>,
}

const GET: [&str; 6] = [
    "/shop",
    "/hangar",
    "/skylab",
    "/auction",
    "/auction/events",
    "/season",
];
const POST: [&str; 16] = [
    "/shop/buy",
    "/shop/subscribe",
    "/hangar/move",
    "/hangar/activate",
    "/hangar/design",
    "/hangar/action",
    "/skylab/action",
    "/skylab/robot",
    "/auction/bid",
    "/auction/all",
    "/auction/instant",
    "/auction/auto",
    "/auction/alarm",
    "/bot/name_log",
    "/bot/detail",
    "/bot/edit",
];
const SKYLAB_ACTIONS: [&str; 7] = [
    "upgrade",
    "instantUpgrade",
    "instantFinishUpgrade",
    "abortUpgrade",
    "setActive",
    "setInactive",
    "startTransport",
];

/// Python's `int(b.get(key) or default)`.
fn int(b: &Value, key: &str, default: i64) -> Result<i64, (u16, &'static str)> {
    let v = &b[key];
    if !truthy(v) {
        return Ok(default);
    }
    let n = match v {
        Value::Bool(_) => Some(1),
        Value::String(s) => s.trim().parse().ok(),
        _ => v.as_f64().map(|n| n as i64),
    };
    n.ok_or((500, "ValueError"))
}

/// Python's `str(b.get(key) or '')`.
fn text(b: &Value, key: &str) -> String {
    match &b[key] {
        v if !truthy(v) => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn reply_of<'a>(sent: &'a [Msg], name: &str) -> &'a Value {
    let found = sent.iter().find(|(n, _)| n == name);
    found.map_or(&Value::Null, |(_, f)| f)
}

fn done(ok: bool, error: Option<String>) -> Value {
    json!({"done": ok, "error": error})
}

/// Opens the channel; without its port the game goes on without it.
pub(crate) async fn start(hub: Arc<Hub>) {
    let main = hub.main.clone();
    let listener = match TcpListener::bind(("127.0.0.1", PORT)).await {
        Ok(l) => l,
        Err(e) => {
            main.log(&format!("panel channel could not open ({PORT}): {e}"));
            return;
        }
    };
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).expect("the system's random source");
    let key: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let file = main.logs.dir().join("panel_channel.json");
    let info = json!({"port": PORT, "key": key, "pid": std::process::id()});
    if let Err(e) = write_private(&file, &lo_core::pyjson::dumps(&info)) {
        main.log(&format!("panel channel: {}: {e}", file.display()));
        return;
    }
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            tokio::spawn(serve(hub.clone(), key.clone(), sock));
        }
    });
}

/// Writes a file only this user can read, in one step.
fn write_private(file: &std::path::Path, text: &str) -> std::io::Result<()> {
    let tmp = file.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    std::io::Write::write_all(&mut o.open(&tmp)?, text.as_bytes())?;
    std::fs::rename(&tmp, file)
}

async fn serve(hub: Arc<Hub>, key: String, mut sock: TcpStream) {
    let limit = Duration::from_secs(30);
    let answer = tokio::time::timeout(limit, answer(&hub, &key, &mut sock)).await;
    let Ok(Some(answer)) = answer else { return };
    let (code, out) = match answer {
        Ok(v) => (200, v),
        Err((code, reason)) => (code, json!({"error": reason})),
    };
    let _ = sock.write_all(&response(code, &out, false)).await;
    let _ = sock.shutdown().await;
}

/// `None`: the request could not be read.
async fn answer(hub: &Hub, key: &str, sock: &mut TcpStream) -> Option<Answer> {
    let head = read_head(sock).await?;
    let allowed = head.headers.get("x-anahtar").is_some_and(|k| equal(k, key));
    let known = if head.post {
        POST.contains(&head.path.as_str())
    } else {
        GET.contains(&head.path.as_str())
    };
    if !allowed && (head.post || known) {
        return Some(Err((403, "key"))); // before the body: an unauthenticated request reads nothing
    }
    let (path, query) = (head.path.clone(), head.query.clone());
    let mut body = json!({});
    if head.post {
        let raw = read_body(sock, head).await?;
        if !raw.is_empty() {
            match serde_json::from_slice(&raw) {
                Ok(v) => body = v,
                Err(_) => return Some(Err((400, "json"))),
            }
        }
    }
    if !known || !body.is_object() {
        return Some(Err((404, "none")));
    }
    Some(match path.as_str() {
        // the bots are not ported
        "/bot/name_log" => Ok(json!({"done": true, "changed": 0})),
        "/bot/detail" | "/bot/edit" => Err((409, "bots are not on")),
        _ => ask(hub, path, query, body).await,
    })
}

/// The question goes to the session that plays: the server's own player, or `?record=`'s extra player.
async fn ask(hub: &Hub, path: String, query: HashMap<String, String>, body: Value) -> Answer {
    const OFF: (u16, &str) = (409, "game not connected");
    let player = match query.get("record").filter(|r| !r.is_empty()) {
        Some(rec) => {
            let same = |p: &Arc<Player>| matches!(&p.kind, Kind::Local(l) if l.save == *rec);
            hub.players().into_iter().find(same).ok_or(OFF)?
        }
        None => hub.main.clone(),
    };
    let (reply, answer) = oneshot::channel();
    let ask = Ask {
        path,
        query,
        body,
        reply,
    };
    player
        .tell(FromMap::Panel(Box::new(ask)))
        .map_err(|_| OFF)?;
    match tokio::time::timeout(LIMIT, answer).await {
        Ok(Ok(a)) => a,
        Ok(Err(_)) => Err(OFF),
        Err(_) => Err((500, "timeout")),
    }
}

impl Session {
    /// Answers the panel; an error of the connection is the run loop's.
    pub(crate) async fn panel_asks(&mut self, ask: Ask) -> std::io::Result<()> {
        let mut broken = Ok(());
        let answer = if self.sent_login() {
            Box::pin(self.panel_answer(&ask, &mut broken)).await
        } else {
            Err((409, "game not connected"))
        };
        let _ = ask.reply.send(answer);
        broken
    }

    /// The login's messages left: the shop and the systems are there.
    fn sent_login(&self) -> bool {
        self.seat.is_some() && (self.map.is_some() || self.map_pending)
    }

    async fn panel_answer(&mut self, ask: &Ask, broken: &mut std::io::Result<()>) -> Answer {
        let b = &ask.body;
        let query = |k: &str| ask.query.get(k).map_or("", String::as_str);
        match ask.path.as_str() {
            "/shop" => {
                let game = self.game.clone();
                Ok(self.view(|v| v.shop(Some(&game.cal))))
            }
            "/hangar" => Ok(self.view(|v| v.hangar(query("ship")))),
            "/season" => Ok(self.panel_seasons()),
            "/skylab" => {
                // what was produced, the upgrades and transports that ended
                let f = json!({"construction": "", "subaction": ""});
                self.inject("SkylabActionRequest", f, broken).await;
                let game = self.game.clone();
                Ok(self.view(|v| v.skylab(&game.skylab)))
            }
            "/auction" => {
                self.inject("AuctionListRequest", json!({}), broken).await;
                let game = self.game.clone();
                Ok(self.view(|v| v.auction(&game.auction)))
            }
            "/auction/events" => {
                let last = json!({"last": query("last")});
                let last = int(&last, "last", 0)?;
                let new = lo_game::auction::Auction::events_after(&self.game.lock(), last);
                Ok(json!({"events": new}))
            }
            "/shop/buy" => {
                let loot = text(b, "lootId");
                if loot.is_empty() {
                    return Err((400, "lootId"));
                }
                let f = json!({"lootId": loot, "category": text(b, "category"), "amount": int(b, "amount", 1)?.max(1),
                               "level": int(b, "level", 1)?.max(1).to_string(), "buyCategory": "", "petName": ""});
                let sent = self.inject("ShopItemBuyRequest", f, broken).await;
                Ok(self.bought(&sent, Some("shop_item_not_found")))
            }
            "/shop/subscribe" => {
                let f = json!({"lootId": text(b, "lootId"), "category": text(b, "category"), "amount": 1,
                               "action": "toggleSubscription", "buyCategory": "", "level": 1, "petName": ""});
                let sent = self.inject("ShopItemBuyRequest", f, broken).await;
                Ok(self.bought(&sent, None))
            }
            "/hangar/move" => self.panel_move(b, broken).await,
            "/hangar/activate" => {
                let ship = text(b, "ship").parse::<i64>().unwrap_or(0);
                let f = json!({"shipId": ship});
                let sent = self
                    .inject("HangarShipActivateShipRequest", f, broken)
                    .await;
                let cmd = reply_of(&sent, "HangarShipActivateShipCommand");
                let ok = cmd["result"] == 1;
                Ok(done(ok, self.error(cmd).filter(|_| !ok)))
            }
            "/hangar/design" => {
                if !self.docked() {
                    return Ok(done(false, Some("station".into())));
                }
                let f = json!({"shipId": text(b, "ship"), "lootId": text(b, "lootId")});
                let sent = self
                    .inject("HangarShipChangeShipModelRequest", f, broken)
                    .await;
                let cmd = reply_of(&sent, "HangarShipChangeShipModelCommand");
                Ok(done(cmd["resultId"] == 1, self.error(cmd)))
            }
            "/hangar/action" => self.panel_hangar(b, broken).await,
            "/skylab/action" => self.panel_skylab(b, broken).await,
            "/skylab/robot" => {
                let (key, kind) = (text(b, "module"), text(b, "tip"));
                if !self.game.skylab.is_collector(&key) || !(kind == "1" || kind == "2") {
                    return Err((400, "robot"));
                }
                let f = json!({"construction": key, "robotType": int(b, "tip", 1)?});
                let (errors, _) = self
                    .skylab_request("SkylabPurchaseRobotRequest", f, broken)
                    .await;
                Ok(json!({"done": errors.is_empty(), "errors": errors}))
            }
            "/auction/bid" => {
                let price = int(b, "price", 0)?;
                Ok(self
                    .panel_bid(&text(b, "type"), &text(b, "loot"), price, broken)
                    .await)
            }
            "/auction/all" => self.panel_bid_all(b, broken).await,
            "/auction/instant" => {
                let f = json!({"type": text(b, "type"), "lootId": text(b, "loot")});
                let sent = self.inject("AuctionQuickBuyRequest", f, broken).await;
                Ok(self.auction_reply(reply_of(&sent, "AuctionQuickBuyCommand")))
            }
            path @ ("/auction/auto" | "/auction/alarm") => {
                int(b, "maximum", 0)?;
                int(b, "min", 0)?;
                let auto = path == "/auction/auto";
                let area = if auto { "auto" } else { "alarms" };
                let game = self.game.clone();
                if !game.auction.set_rule(&mut game.lock(), area, b) {
                    return Err((400, "lot"));
                }
                Ok(json!({"done": true}))
            }
            _ => Err((404, "none")),
        }
    }

    /// `handle`: as if the client sent it -> the messages sent to the client in the meantime.
    async fn inject(
        &mut self,
        name: &str,
        fields: Value,
        broken: &mut std::io::Result<()>,
    ) -> Vec<Msg> {
        let msg = match Struct::from_json(&fields, Some(name)) {
            Ok(m) => m,
            Err(e) => {
                self.game.log(&format!("   panel channel: {name}: {e}"));
                return Vec::new();
            }
        };
        let game = self.game.clone();
        let sent = || game.captured.lock().unwrap_or_else(|e| e.into_inner());
        *sent() = Some(Vec::new());
        let packet = Decoded {
            id: None,
            name: name.to_string(),
            msg,
            remaining: 0,
            error: None,
        };
        let mut result = self.on_message(packet, "-1").await;
        self.drain_events();
        if result.is_ok() {
            result = self.uridium_spent().await;
        }
        if result.is_err() {
            *broken = result;
        }
        sent().take().unwrap_or_default()
    }

    fn view<T>(&self, f: impl FnOnce(&mut View) -> T) -> T {
        let in_station = self.docked();
        let game = &self.game;
        let mut p = game.lock();
        f(&mut View {
            shop: &game.shop,
            items: &game.items,
            modules: &game.ship_modules,
            settings: &game.settings,
            p: &mut p,
            in_station,
            now: clock(),
        })
    }

    /// The reply's `errorMessage`, as the panel names it.
    fn error(&self, cmd: &Value) -> Option<String> {
        self.game.shop.stack_name(&cmd["errorMessage"])
    }

    /// The answer to a purchase; `missing`: the error without a reply.
    fn bought(&self, sent: &[Msg], missing: Option<&str>) -> Value {
        let cmd = reply_of(sent, "ShopItemBuyCommand");
        let mut out = self.view(|v| v.wallet());
        let missing = missing.filter(|_| cmd.is_null()).map(str::to_string);
        out["done"] = json!(cmd["resultId"] == 1);
        out["error"] = json!(self.error(cmd).or(missing));
        out
    }

    /// `carry`: an item into a slot, or back to the inventory.
    async fn panel_move(&mut self, b: &Value, broken: &mut std::io::Result<()>) -> Answer {
        let sid = text(b, "ship");
        let hangar = {
            let p = self.game.lock();
            p.d["ships"].get(&sid).map(|s| s["hangarId"].clone())
        };
        let hangar = hangar.ok_or((400, "ship"))?;
        if !self.docked() {
            return Ok(done(false, Some("station".into())));
        }
        let equip = b["direction"] == "equip";
        let target = b["target"]
            .as_str()
            .filter(|t| ["ship", "drone", "pet"].contains(t))
            .unwrap_or("ship");
        let (from, to) = if equip {
            ("inventory", target)
        } else {
            (target, "inventory")
        };
        let set = match b["set"].as_str() {
            _ if target == "drone" => "default",
            Some("heat") => "heat",
            _ => "",
        };
        let f = json!({"items": [int(b, "item", 0)?], "source": from, "destination": to, "configId": int(b, "config", 1)?,
                       "hangarId": hangar, "droneId": int(b, "drone", 0)?, "slotSet": set});
        let sent = self.inject("HangarShipMoveItemsRequest", f, broken).await;
        let cmd = reply_of(&sent, "HangarShipMoveItemsCommand");
        Ok(done(cmd["result"] == 1, self.error(cmd)))
    }

    /// `hangar_action`: the config, a CPU, and the operations that have one request (`OPS`).
    async fn panel_hangar(&mut self, b: &Value, broken: &mut std::io::Result<()>) -> Answer {
        let ship = text(b, "ship");
        let (request, f, name) = match b["operation"].as_str().unwrap_or("") {
            "config" => {
                let n = int(b, "config", 1)?.to_string();
                let active = |s: &Self| {
                    let p = s.game.lock();
                    lo_save::hangar::py_str(&p.ship(None)["active_config"])
                };
                let uid = self.game.uid();
                let f = json!({"message": format!("S|CFG|{n}|{uid}")});
                self.inject("LegacyModule", f, broken).await;
                let ok = active(self) == n;
                let error = (!ok).then(|| "config_change_failed_time".to_string());
                return Ok(done(ok, error));
            }
            "cpu" => {
                let l = text(b, "lootId");
                let game = self.game.clone();
                if game.items.s()["on_off"].get(&l).is_none() || self.map.is_none() {
                    return Err((400, "cpu"));
                }
                let on = || lo_game::combat_items::toggled(&game.items, &mut game.lock(), &l);
                let before = on();
                let f = json!({"menuItemId": l, "actionType": 0});
                self.inject("MenuActionRequest", f, broken).await;
                return Ok(done(on() != before, None));
            }
            "clean_up" => (
                "HangarShipClearConfigRequest",
                json!({"wipe": 0, "configId": int(b, "config", 1)?, "shipId": ship}),
                "HangarShipClearConfigCommand",
            ),
            "save" => (
                "HangarShipSaveConfigRequest",
                json!({"shipId": ship}),
                "HangarShipSaveConfigCommand",
            ),
            "load" => (
                "HangarShipLoadConfigRequest",
                json!({"shipId": ship}),
                "HangarShipLoadConfigCommand",
            ),
            "import_action" => (
                "HangarShipImportConfigRequest",
                json!({"originShipId": ship, "targetShipId": text(b, "target_ship")}),
                "HangarShipImportConfigCommand",
            ),
            "favorite" => (
                "HangarShipFavouriteRequest",
                json!({"shipId": ship, "favourite": truthy(&b["favorite"])}),
                "HangarShipFavouriteCommand",
            ),
            "sell" => {
                let mut list = Vec::new();
                for i in b["items"].as_array().into_iter().flatten() {
                    let id = int(&json!({"id": i}), "id", 0)?;
                    list.push(json!({"_": "SellItemModule", "itemId": id, "quantity": 1}));
                }
                (
                    "HangarShipSellItemRequest",
                    json!({"itemList": list}),
                    "HangarShipSellItemCommand",
                )
            }
            "drone_sell" => (
                "HangarShipSellDroneRequest",
                json!({"droneId": int(b, "drone", 0)?}),
                "HangarShipSellDroneCommand",
            ),
            "pet_name" => (
                "HangarShipRenamePetRequest",
                json!({"name": text(b, "name")}),
                "HangarShipRenamePetCommand",
            ),
            "pet_slot" => (
                "HangarShipUnlockSlotRequest",
                json!({"slotset": text(b, "slot")}),
                "HangarShipUnlockSlotCommand",
            ),
            "cpu_ammo" => (
                "HangarShipAutoBuyCpuAmmoRequest",
                json!({"itemId": int(b, "item", 0)?, "ammoLootId": text(b, "ammunition")}),
                "HangarShipAutoBuyCpuAmmoCommand",
            ),
            _ => return Err((400, "operation")),
        };
        let operation = b["operation"].as_str().unwrap_or("");
        // the equipment changes only at the station
        if ["clean_up", "load", "import_action", "drone_sell"].contains(&operation)
            && !self.docked()
        {
            return Ok(done(false, Some("station".into())));
        }
        let sent = self.inject(request, f, broken).await;
        let cmd = reply_of(&sent, name);
        let ok = cmd.get("resultId").unwrap_or(&cmd["result"]) == 1;
        let error = [&cmd["errorMessage"], &cmd["description"]]
            .into_iter()
            .find(|e| truthy(e))
            .and_then(|e| self.game.shop.stack_name(e))
            .unwrap_or_else(|| "eqt_error_generic".into());
        Ok(done(ok, (!ok).then_some(error)))
    }

    /// A Skylab request -> the names of its errors and of what it did (`skylab.last_operation`).
    async fn skylab_request(
        &mut self,
        name: &str,
        f: Value,
        broken: &mut std::io::Result<()>,
    ) -> (Vec<String>, Vec<String>) {
        self.game.lock().skylab_done = Default::default();
        self.inject(name, f, broken).await;
        let (errors, ok) = std::mem::take(&mut self.game.lock().skylab_done);
        let shop = &self.game.shop;
        let name = |c: &Value| {
            let stack = if c.is_object() {
                c.clone()
            } else {
                json!({"type": 0, "enumBaseKey": c})
            };
            shop.stack_name(&stack).unwrap_or_else(|| c.to_string())
        };
        (
            errors.iter().map(name).collect(),
            ok.iter().map(name).collect(),
        )
    }

    async fn panel_skylab(&mut self, b: &Value, broken: &mut std::io::Result<()>) -> Answer {
        let (key, sub) = (text(b, "module"), text(b, "operation"));
        if sub == "instantMax" {
            return self.skylab_max(&key, broken).await;
        }
        if !SKYLAB_ACTIONS.contains(&sub.as_str()) {
            return Err((400, "operation"));
        }
        let mut f = Fields::new();
        f.insert("construction".into(), json!(key));
        f.insert("subaction".into(), json!(sub));
        f.insert("transportMode".into(), json!(text(b, "mod")));
        for o in b["amounts"].as_object().into_iter().flatten().map(|x| x.0) {
            if let Some(name) = self.game.skylab.ore_name(o) {
                let n = int(&b["amounts"], o, 0)?.max(0);
                f.insert(format!("count{name}"), json!(n));
            }
        }
        let (errors, ok) = self
            .skylab_request("SkylabActionRequest", Value::Object(f), broken)
            .await;
        Ok(json!({"done": errors.is_empty(), "errors": errors, "achievements": ok}))
    }

    /// `skylab_instant_max`: instant upgrades one after the other up to the top level, until a refusal.
    async fn skylab_max(&mut self, key: &str, broken: &mut std::io::Result<()>) -> Answer {
        let game = self.game.clone();
        let keys = game.skylab.quick_order(key).ok_or((400, "module"))?;
        let progress = |k: &str| game.skylab.progress(&game.lock(), k);
        let mut errors: HashMap<String, String> = HashMap::new();
        let mut levels = 0;
        for _ in 0..keys.len() * 25 {
            let mut moved = false;
            for k in &keys {
                if broken.is_err() {
                    break;
                }
                if errors.contains_key(k) && key != "ALL" {
                    continue;
                }
                let (running, top, _) = progress(k);
                if !running && top {
                    continue;
                }
                let sub = if running {
                    "instantFinishUpgrade"
                } else {
                    "instantUpgrade"
                };
                let f = json!({"construction": k, "subaction": sub, "transportMode": ""});
                let (err, _) = self.skylab_request("SkylabActionRequest", f, broken).await;
                if let Some(e) = err.into_iter().next() {
                    errors.insert(k.clone(), e);
                    continue;
                }
                errors.remove(k);
                levels += i64::from(!running);
                moved = true;
            }
            if !moved {
                break;
            }
        }
        let short = |k: &&String| {
            let (_, top, can) = progress(k);
            !top && can
        };
        let left: Vec<&String> = keys.iter().filter(short).collect();
        // why it stopped: the first module still short of its top
        let why: Vec<&String> = left.iter().filter_map(|k| errors.get(*k)).take(1).collect();
        Ok(
            json!({"done": levels > 0 || left.is_empty(), "levels": levels, "left": left, "errors": why, "achievements": []}),
        )
    }

    fn auction_reply(&self, cmd: &Value) -> Value {
        let ok = truthy(&cmd["success"]);
        let error = self.game.shop.stack_name(&cmd["stack"]);
        done(ok, error.filter(|_| !ok))
    }

    async fn panel_bid(
        &mut self,
        kind: &str,
        loot: &str,
        price: i64,
        broken: &mut std::io::Result<()>,
    ) -> Value {
        let f = json!({"type": kind, "lootId": loot, "price": price});
        let sent = self.inject("AuctionBidRequest", f, broken).await;
        self.auction_reply(reply_of(&sent, "AuctionBidCommand"))
    }

    /// `all_`: the lowest valid bid on every lot the player does not lead, as long as the credits last.
    async fn panel_bid_all(&mut self, b: &Value, broken: &mut std::io::Result<()>) -> Answer {
        let (mut given, mut amount, mut errors) = (0, 0, Fields::new());
        for lot in b["lots"].as_array().into_iter().flatten() {
            let (kind, loot) = (lot[0].as_str().unwrap_or(""), lot[1].as_str().unwrap_or(""));
            let game = self.game.clone();
            let price = game
                .auction
                .to_join(&game.settings, &game.lock(), kind, loot, clock());
            let Some(price) = price.filter(|_| broken.is_ok()) else {
                continue;
            };
            let r = self.panel_bid(kind, loot, price, broken).await;
            if r["done"] == true {
                given += 1;
                amount += price;
            } else {
                let e = r["error"].as_str().unwrap_or("null").to_string();
                let n = errors.get(&e).and_then(Value::as_i64).unwrap_or(0);
                errors.insert(e, json!(n + 1));
            }
        }
        let mut out = self.view(|v| v.wallet());
        out["given"] = json!(given);
        out["amount"] = json!(amount);
        out["errors"] = Value::Object(errors);
        Ok(out)
    }

    /// `season_list`: the seasons of the Season Pass.
    fn panel_seasons(&mut self) -> Value {
        let game = self.game.clone();
        let mut p = game.lock();
        let now = clock();
        let log = |s: &str| game.log(s);
        let (rng, menu) = (&mut self.rng, &self.menu.status_cache);
        let mut grant = |p: &mut Profile, loot: &str, n: i64| {
            game.shop
                .reward(
                    &game.items,
                    &game.ship_modules,
                    &game.skill_tree,
                    &game.settings,
                    Some(&game.cal),
                    p,
                    rng,
                    menu,
                    loot,
                    n,
                    1,
                    now,
                    &log,
                )
                .unwrap_or_default()
        };
        game.season
            .ensure(&game.settings, &game.items, &mut p, now, &mut grant, &log);
        let length = game.season.duration(&game.settings);
        game.season.catalog(&p.d["season"], now, length)
    }
}
