//! A test site, not a sample (Issue #251): the WebSocket routes, and what each state of `Worker::websockets` puts
//! into the built Worker.
//!
//! The code is one, with `hermet::websocket_classes!(…)` written once. `cloudflare.rs` has four modes, one per state
//! (on, stopped with the data kept, data deleted, nothing said). `tests/modes.py` builds each and looks at what the
//! build says and what the Worker exports; `tests/rooms.py` connects to the rooms of the two routes below, on
//! `hermet dev`.
//!
//! `tests/modes.py` also builds the code in three other shapes, chosen by the environment variable `WEBSOCKET_CHECKS`
//! (`build.rs` turns it into `cfg(checks = "…")`): `no-routes` (the manifest registers no route),
//! `same-constant-twice` (one constant is registered at two places) and `same-id-twice` (two constants with one ID are
//! registered).
#![cfg_attr(checks = "no-routes", allow(dead_code, unused_imports))]

/// The routes' typed constants and the types of their messages.
mod routes {
    use hermet::WebSocketRoute;
    use serde::{Deserialize, Serialize};

    /// Rooms named by the path. The three types differ.
    pub const ROOMS: WebSocketRoute<Post, Notice, Line> = WebSocketRoute::new("rooms");
    /// A route whose messages are a `String` each way: on the wire a JSON string.
    pub const TEXT: WebSocketRoute<String, String, String> = WebSocketRoute::new("text");
    /// A constant no route is registered with: a handler's send with it is refused.
    pub const NOWHERE: WebSocketRoute<String, String, String> = WebSocketRoute::new("nowhere");
    /// A second constant with the ID of `ROOMS`, for the build that registers both.
    #[cfg(checks = "same-id-twice")]
    pub const ROOMS_AGAIN: WebSocketRoute<String, String, String> = WebSocketRoute::new("rooms");

    /// From a browser.
    #[derive(Deserialize)]
    pub struct Post {
        pub text: String,
    }

    /// From a handler.
    #[derive(Serialize, Deserialize)]
    pub struct Notice {
        pub text: String,
    }

    /// To browsers.
    #[derive(Serialize)]
    #[serde(tag = "kind", rename_all = "lowercase")]
    pub enum Line {
        /// To a connection that opened: what its callbacks read
        Hello { route: String, room: String, connection: String, room_param: Option<String>, kept: Option<String> },
        /// What a connection said, to the room
        Said { from: String, text: String },
        /// What a handler sent, to the room
        Notice { text: String, saved: usize },
        /// A connection closed, to the room
        Left { connection: String },
        /// What a send of the room was refused for, to the sender
        Refused { why: String },
        /// The room's count, to the sender
        Count { count: u32 },
        /// Filler of a chosen size
        Fill { fill: String },
    }
}

/// The site's part in the rooms: the function that chooses a room, and the callbacks.
mod rooms {
    use hermet::{ClosedConnection, Connection, GetDeps, Reject, Result, Room, RoomDeps, RouteParams, Session};

    use crate::routes::{Line, Notice, Post};

    /// The room named by the path. `/rooms/closed/ws` is a room nobody may enter.
    pub async fn by_path(_deps: GetDeps, _session: Option<Session>, params: RouteParams) -> std::result::Result<Room, Reject> {
        match params.require("room")? {
            "closed" => Err(Reject::Forbidden),
            room => Ok(Room::named(room)),
        }
    }

    pub async fn opened(room: RoomDeps<Line>, connection: Connection<Line>) -> Result<()> {
        connection.reply(&Line::Hello {
            route: room.route_id().to_string(),
            room: room.room().to_string(),
            connection: connection.id().to_string(),
            room_param: connection.param("room").map(str::to_string),
            // Not a value of the route: a browser that sends one under this name does not set it
            kept: connection.param("kept").map(str::to_string),
        })?;
        Ok(())
    }

    /// The length of the filler that makes `Line::Fill` exactly `bytes` bytes of JSON.
    fn fill(bytes: usize) -> String {
        "x".repeat(bytes - r#"{"kind":"fill","fill":""}"#.len())
    }

    pub async fn message(room: RoomDeps<Line>, connection: Connection<Line>, post: Post) -> Result<()> {
        match post.text.as_str() {
            // The room's own count, kept in its storage
            "count" => {
                let count = room.storage().get::<u32>("count").await?.unwrap_or(0) + 1;
                room.storage().put("count", &count).await?;
                connection.reply(&Line::Count { count })?;
            }
            // A message of exactly the largest size, to the room
            "largest" => room.send_to_room(&Line::Fill { fill: fill(hermet::WEBSOCKET_MESSAGE_MAX) })?,
            // One byte over, to the room and to the sender: neither is sent, and the sender is told why
            "over" => {
                let over = Line::Fill { fill: fill(hermet::WEBSOCKET_MESSAGE_MAX + 1) };
                let to_room = room.send_to_room(&over).err().map(|e| e.to_string()).unwrap_or_default();
                let to_sender = connection.reply(&over).err().map(|e| e.to_string()).unwrap_or_default();
                connection.reply(&Line::Refused { why: format!("{to_room} / {to_sender}") })?;
            }
            // What Hermet keeps in the room is not under the site's keys
            "keys" => {
                let keys: Vec<String> = room.storage().list::<serde::de::IgnoredAny>("").await?.into_iter().map(|(key, _)| key).collect();
                connection.reply(&Line::Refused { why: keys.join(",") })?;
            }
            // A callback that answers an error: the connection stays open
            "fail" => return Err(worker::Error::RustError("the callback failed on purpose".into())),
            // A long text is answered with its size alone
            text if text.len() > 1000 => connection.reply(&Line::Count { count: text.len() as u32 })?,
            _ => room.send_to_room(&Line::Said { from: connection.id().to_string(), text: post.text })?,
        }
        Ok(())
    }

    pub async fn closed(room: RoomDeps<Line>, connection: ClosedConnection) -> Result<()> {
        room.send_to_room(&Line::Left { connection: connection.id().to_string() })?;
        Ok(())
    }

    /// A message from a handler: saved first, then sent to the room.
    pub async fn from_handler(room: RoomDeps<Line>, notice: Notice) -> Result<()> {
        if notice.text == "fail" {
            return Err(worker::Error::RustError("the callback failed on purpose".into()));
        }
        // A long text is passed on as its size alone
        if notice.text.len() > 1000 {
            room.send_to_room(&Line::Count { count: notice.text.len() as u32 })?;
            return Ok(());
        }
        let saved = room.storage().list::<String>("notice:").await?.len();
        room.storage().put(&format!("notice:{saved:06}"), &notice.text).await?;
        room.send_to_room(&Line::Notice { text: notice.text, saved: saved + 1 })?;
        Ok(())
    }
}

mod gate {
    use hermet::{ApiBody, Deps, GetDeps, Json, Query, Reject, Session, WebSocketSendError};
    use serde::{Deserialize, Serialize};

    use crate::routes::{self, Notice};

    /// `GET /classes` → whether this build has Hermet's two classes in the site's code.
    pub async fn classes(_deps: GetDeps, _session: Option<Session>, _query: Query) -> Result<&'static str, Reject> {
        Ok(if cfg!(hermet_websocket_classes) { "exported" } else { "none" })
    }

    /// `GET /bindings` → what the site's code is answered when it asks for Hermet's bindings to the two classes.
    pub async fn bindings(deps: GetDeps, _session: Option<Session>, _query: Query) -> Result<Vec<String>, Reject> {
        Ok(["HERMET_WEBSOCKET_ROOM", "HERMET_WEBSOCKET_REGISTRY"].into_iter().map(|name| match deps.bindings().durable_object(name) {
            Ok(_) => "given".to_string(),
            Err(e) => e.to_string(),
        }).collect())
    }

    #[derive(Deserialize)]
    pub struct Notify {
        route: String,
        room: String,
        text: Option<String>,
        /// A text of this many bytes of JSON, in place of `text`
        bytes: Option<usize>,
        /// The text is in Japanese: three bytes a character
        japanese: Option<bool>,
    }

    #[derive(Serialize)]
    pub struct Notified {
        result: &'static str,
        actual_bytes: Option<usize>,
        max_bytes: Option<usize>,
    }

    /// `POST /notify` → a handler sends to a room, and answers with what the send answered.
    pub async fn notify(deps: Deps, _session: Option<Session>, body: ApiBody) -> Result<Json<Notified>, Reject> {
        let ask: Notify = body.json()?;
        let text = match ask.bytes {
            // The JSON of a Notice is its text with 11 bytes around it: {"text":""}
            Some(bytes) if ask.japanese == Some(true) => "あ".repeat((bytes - 11) / 3) + &"a".repeat((bytes - 11) % 3),
            Some(bytes) => "a".repeat(bytes - 11),
            None => ask.text.unwrap_or_default(),
        };
        let sent = match ask.route.as_str() {
            "rooms" => deps.room(routes::ROOMS, &ask.room).send(&Notice { text }).await,
            "text" => deps.room(routes::TEXT, &ask.room).send(&text).await,
            _ => deps.room(routes::NOWHERE, &ask.room).send(&text).await,
        };
        let (result, size) = match sent {
            Ok(()) => ("sent", None),
            Err(WebSocketSendError::TooLarge(e)) => ("too large", Some(e)),
            Err(WebSocketSendError::RoomNameTooLong(_)) => ("room name too long", None),
            Err(WebSocketSendError::NotJson(_)) => ("not json", None),
            Err(WebSocketSendError::NotRegistered) => ("not registered", None),
            Err(WebSocketSendError::Stopped) => ("stopped", None),
            Err(WebSocketSendError::NoCallback) => ("no callback", None),
            Err(WebSocketSendError::CallbackFailed) => ("callback failed", None),
            Err(WebSocketSendError::Unreachable(_)) => ("unreachable", None),
        };
        Ok(Json::new(Notified { result, actual_bytes: size.map(|e| e.actual_bytes), max_bytes: size.map(|e| e.max_bytes) }))
    }
}

mod manifest {
    use hermet::{Api, App, Room};

    use crate::{gate, rooms, routes};

    pub fn app() -> App {
        let app = App::new(hermet::generated!())
            .api(Api::get("/classes", gate::classes))
            .api(Api::get("/bindings", gate::bindings))
            .api(Api::post("/notify", gate::notify))
            // A GET API at a path the first route's pattern matches too: the fixed path is the API's
            .api(Api::get("/rooms/api/ws", gate::classes));
        #[cfg(not(checks = "no-routes"))]
        let app = app
            .websocket(
                hermet::websocket_route!(routes::ROOMS, "/rooms/{room}/ws", rooms::by_path)
                    .opened(rooms::opened)
                    .message(rooms::message)
                    .closed(rooms::closed)
                    .from_handler(rooms::from_handler),
            )
            // One room for everyone, which answers each text to its sender. It has no callback for handlers
            .websocket(hermet::websocket_route!(routes::TEXT, "/text/ws", |_deps, _session, _params| async { Ok(Room::named("lobby")) }).message(|_room, connection, text: String| async move {
                connection.reply(&format!("you said: {text}"))?;
                Ok(())
            }));
        // An ID at two places in the code: the build stops on each of the two
        #[cfg(checks = "same-constant-twice")]
        let app = app.websocket(hermet::websocket_route!(routes::ROOMS, "/again/ws", rooms::by_path));
        #[cfg(checks = "same-id-twice")]
        let app = app.websocket(hermet::websocket_route!(routes::ROOMS_AGAIN, "/again/ws", |_deps, _session, _params| async { Ok(Room::named("lobby")) }));
        app
    }
}

mod worker_entry {
    use worker::*;

    use crate::manifest;

    /// Gate: cache disabled.
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(manifest::app(), req, env, ctx).await
    }

    /// Renderer: cache enabled.
    #[event(fetch, entrypoint = "Renderer")]
    async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::renderer(manifest::app(), req, env, ctx).await
    }

    // Hermet's two classes for WebSocket routes, in the modes whose state has the Worker export them. A room runs
    // the callbacks of the same manifest as the Gate
    hermet::websocket_classes!(manifest::app());
}
