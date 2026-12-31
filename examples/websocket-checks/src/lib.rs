//! A test site, not a sample (Issue #251): the WebSocket routes, and what each state of `Worker::websockets` puts
//! into the built Worker.
//!
//! The code is one, with `hermet::websocket_classes!(…)` written once. `cloudflare.rs` has five modes: one per state
//! of the routes (on, stopped with the data kept, data deleted, nothing said), and one without the routes that has
//! the record of each user's revocations (`Worker::revocation_record`). `tests/modes.mjs` builds each and looks at
//! what the build says and what the Worker exports; `tests/record.mjs` revokes users where the Worker has the record
//! (with the routes and without them) and where it has none, and looks at the marker in the session store; `tests/rooms.mjs` connects to the rooms of the first two routes below, on
//! `hermet dev`; `tests/members.mjs` logs in and connects to the route for members, and ends the session, revokes the
//! user and takes the user out of a room while connected; `tests/logout.cjs` opens the logout form's two pages in a
//! browser.
//!
//! `tests/modes.mjs` also builds the code in three other shapes, chosen by the environment variable `WEBSOCKET_CHECKS`
//! (`build.rs` turns it into `cfg(checks = "…")`): `no-routes` (the manifest registers no route),
//! `same-constant-twice` (one constant is registered at two places) and `same-id-twice` (two constants with one ID are
//! registered).
#![cfg_attr(checks = "no-routes", allow(dead_code, unused_imports))]

/// The typed binding names of cloudflare.rs
mod bindings {
    hermet::bindings!();
}

/// The routes' typed constants and the types of their messages.
mod routes {
    use hermet::WebSocketRoute;
    use serde::{Deserialize, Serialize};

    /// Rooms named by the path. The three types differ.
    pub const ROOMS: WebSocketRoute<Post, Notice, Line> = WebSocketRoute::new("rooms");
    /// A route whose messages are a `String` each way: on the wire a JSON string.
    pub const TEXT: WebSocketRoute<String, String, String> = WebSocketRoute::new("text");
    /// Rooms for members of the type "paid" only.
    pub const MEMBERS: WebSocketRoute<Post, Notice, Line> = WebSocketRoute::new("members");
    /// A route with a limit on its handshakes.
    pub const LIMITED: WebSocketRoute<String, String, String> = WebSocketRoute::new("limited");
    pub const LIMITED_EXACT: WebSocketRoute<String, String, String> =
        WebSocketRoute::new("limited-exact");
    /// Routes with a limit and a room's name in their path: a brake and an exact limit, per client and per route.
    pub const BRAKE_PER_CLIENT: WebSocketRoute<String, String, String> =
        WebSocketRoute::new("brake-per-client");
    pub const BRAKE_PER_ROUTE: WebSocketRoute<String, String, String> =
        WebSocketRoute::new("brake-per-route");
    pub const EXACT_PER_CLIENT: WebSocketRoute<String, String, String> =
        WebSocketRoute::new("exact-per-client");
    pub const EXACT_PER_ROUTE: WebSocketRoute<String, String, String> =
        WebSocketRoute::new("exact-per-route");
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
        Hello {
            route: String,
            room: String,
            connection: String,
            room_param: Option<String>,
            kept: Option<String>,
            user: Option<String>,
            member: Option<String>,
        },
        /// What a connection said, to the room
        Said { from: String, text: String },
        /// What a handler sent, to the room
        Notice { text: String, saved: usize },
        /// A connection closed, to the room
        Left {
            connection: String,
            user: Option<String>,
        },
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
    use hermet::{context, ClosedConnection, Connection, Reject, Result, Room};

    use crate::routes::{Line, Notice, Post};

    /// The room named by the path. `/rooms/closed/ws` is a room nobody may enter.
    pub async fn by_path(ctx: context::WebSocket) -> std::result::Result<Room, Reject> {
        match ctx.params().require("room")? {
            "closed" => Err(Reject::Forbidden),
            room => Ok(Room::named(room)),
        }
    }

    /// The room named by the path, for members. A room named `slow-<milliseconds>-…` is answered after that long: a
    /// function that takes its time, so that a test can end the session meanwhile.
    pub async fn for_members(ctx: context::WebSocket) -> std::result::Result<Room, Reject> {
        let room = ctx.params().require("room")?;
        if let Some(ms) = room
            .strip_prefix("slow-")
            .and_then(|rest| rest.split('-').next())
            .and_then(|ms| ms.parse::<u64>().ok())
        {
            worker::Delay::from(std::time::Duration::from_millis(ms)).await;
        }
        Ok(Room::named(room))
    }

    pub async fn opened(ctx: context::Room<Line>, connection: Connection<Line>) -> Result<()> {
        connection
            .reply(&Line::Hello {
                route: ctx.route_id().to_string(),
                room: ctx.room_name().to_string(),
                connection: connection.id().to_string(),
                room_param: connection.param("room").map(str::to_string),
                // Not a value of the route: a browser that sends one under this name does not set it
                kept: connection.param("kept").map(str::to_string),
                // Who connected, as the Gate read it from the session
                user: connection.user().map(str::to_string),
                member: connection.member().map(|member| member.name().to_string()),
            })
            .await?;
        Ok(())
    }

    /// The length of the filler that makes `Line::Fill` exactly `bytes` bytes of JSON.
    fn fill(bytes: usize) -> String {
        "x".repeat(bytes - r#"{"kind":"fill","fill":""}"#.len())
    }

    pub async fn message(
        ctx: context::Room<Line>,
        connection: Connection<Line>,
        post: Post,
    ) -> Result<()> {
        match post.text.as_str() {
            // The room's own count, kept in its storage
            "count" => {
                let count = ctx.storage().get::<u32>("count").await?.unwrap_or(0) + 1;
                ctx.storage().put("count", &count).await?;
                connection.reply(&Line::Count { count }).await?;
            }
            // A message of exactly the largest size, to the room
            "largest" => {
                ctx.send_to_room(&Line::Fill {
                    fill: fill(hermet::WEBSOCKET_MESSAGE_MAX),
                })
                .await?
            }
            // One byte over, to the room and to the sender: neither is sent, and the sender is told why
            "over" => {
                let over = Line::Fill {
                    fill: fill(hermet::WEBSOCKET_MESSAGE_MAX + 1),
                };
                let to_room = ctx
                    .send_to_room(&over)
                    .await
                    .err()
                    .map(|e| e.to_string())
                    .unwrap_or_default();
                let to_sender = connection
                    .reply(&over)
                    .await
                    .err()
                    .map(|e| e.to_string())
                    .unwrap_or_default();
                connection
                    .reply(&Line::Refused {
                        why: format!("{to_room} / {to_sender}"),
                    })
                    .await?;
            }
            // What Hermet keeps in the room is not under the site's keys
            "keys" => {
                let keys: Vec<String> = ctx
                    .storage()
                    .list::<serde::de::IgnoredAny>("")
                    .await?
                    .into_iter()
                    .map(|(key, _)| key)
                    .collect();
                connection
                    .reply(&Line::Refused {
                        why: keys.join(","),
                    })
                    .await?;
            }
            // A callback that answers an error: the connection stays open
            "fail" => {
                return Err(worker::Error::RustError(
                    "the callback failed on purpose".into(),
                ))
            }
            // A long text is answered with its size alone
            text if text.len() > 1000 => {
                connection
                    .reply(&Line::Count {
                        count: text.len() as u32,
                    })
                    .await?
            }
            _ => {
                ctx.send_to_room(&Line::Said {
                    from: connection.id().to_string(),
                    text: post.text,
                })
                .await?
            }
        }
        Ok(())
    }

    pub async fn closed(ctx: context::Room<Line>, connection: ClosedConnection) -> Result<()> {
        ctx.send_to_room(&Line::Left {
            connection: connection.id().to_string(),
            user: connection.user().map(str::to_string),
        })
        .await?;
        Ok(())
    }

    /// A message from a handler: saved first, then sent to the room.
    pub async fn from_handler(ctx: context::Room<Line>, notice: Notice) -> Result<()> {
        if notice.text == "fail" {
            return Err(worker::Error::RustError(
                "the callback failed on purpose".into(),
            ));
        }
        // A long text is passed on as its size alone
        if notice.text.len() > 1000 {
            ctx.send_to_room(&Line::Count {
                count: notice.text.len() as u32,
            })
            .await?;
            return Ok(());
        }
        let saved = ctx.storage().list::<String>("notice:").await?.len();
        ctx.storage()
            .put(&format!("notice:{saved:06}"), &notice.text)
            .await?;
        ctx.send_to_room(&Line::Notice {
            text: notice.text,
            saved: saved + 1,
        })
        .await?;
        Ok(())
    }
}

mod gate {
    use std::sync::atomic::{AtomicU32, Ordering};

    use hermet::{
        context, ApiBody, Closing, FormData, Json, LocalUrl, Member, OperationId, Redirect, Reject,
        RevokeError, SessionDisconnect, Text, User, WebSocketSendError,
    };
    use serde::{Deserialize, Serialize};

    use crate::routes::{self, Notice};

    pub const PAID: Member = Member::new("paid");
    pub const FREE: Member = Member::new("free");

    /// `GET /whoami` → the user of the request's session, or "guest".
    pub async fn whoami(ctx: context::ApiGet) -> Result<String, Reject> {
        Ok(ctx.session().map_or("guest".to_string(), |session| {
            format!("{} ({})", session.user.id, session.member.name())
        }))
    }

    static ON_THE_PATH: AtomicU32 = AtomicU32::new(0);
    static WHOEVER: AtomicU32 = AtomicU32::new(0);

    /// `GET /limited/on-the-path` (`only_for([PAID], path)`, with a limit) → how many times this handler has run
    pub async fn limited_on_the_path(_ctx: context::LoggedInApiGet) -> Result<Text, Reject> {
        Ok(Text::json(
            &(ON_THE_PATH.fetch_add(1, Ordering::Relaxed) + 1),
        )?)
    }

    /// `GET /limited/whoever` (a path alone, with the same limit) → the same
    pub async fn limited_for_whoever_asks(_ctx: context::ApiGet) -> Result<u32, Reject> {
        Ok(WHOEVER.fetch_add(1, Ordering::Relaxed) + 1)
    }

    /// `GET /limited/per-client/{id}` and `GET /limited/per-route/{id}` (`only_for([PAID], path)`, with a limit) → the `{id}`
    pub async fn limited_with_a_value(ctx: context::LoggedInApiGet) -> Result<Text, Reject> {
        Ok(Text::plain(ctx.params().require("id")?))
    }

    #[derive(Deserialize)]
    pub struct Login {
        user: String,
        /// "free" for the member type that the members' route does not let in
        member: Option<String>,
        /// A session that expires in this many seconds
        seconds: Option<u64>,
        /// With the call that answers the state of the closing of the earlier session's connections
        with: Option<bool>,
        /// The key of a first value of the session ("a b" is one `start` refuses)
        value_key: Option<String>,
        /// A write that fails in this request, as in `Logout` (the earlier session's markers and deletions), or
        /// `save`: the write of the new session
        marker_fault: Option<String>,
    }

    /// `POST /login` → starts a session (which ends the one of the request's cookie). With `with`, the answer says
    /// the state of the closing of the earlier session's connections.
    pub async fn login(ctx: context::ApiPost, body: ApiBody) -> Result<Json<Closed>, Reject> {
        let ask: Login = body.json()?;
        let member = if ask.member.as_deref() == Some("free") {
            FREE
        } else {
            PAID
        };
        let user = User { id: ask.user };
        if let Some(fault) = &ask.marker_fault {
            ctx.sessions().test_marker_fault(fault);
        }
        let values: Vec<(&str, &str)> = ask
            .value_key
            .iter()
            .map(|key| (key.as_str(), "x"))
            .collect();
        if ask.with == Some(true) {
            let started = ctx
                .sessions()
                .start_with_disconnect(user, member, &values)
                .await?;
            return Ok(Json::new(Closed {
                closing: state(started.closing),
                retry: started.retry.map(|value| value.as_str().to_string()),
                ..Closed::default()
            })
            .set_cookie(started.cookie));
        }
        let cookie = match ask.seconds {
            Some(seconds) => {
                ctx.sessions()
                    .start_expiring_in(user, member, &values, seconds)
                    .await?
            }
            None => ctx.sessions().start(user, member, &values).await?,
        };
        Ok(Json::new(Closed::default()).set_cookie(cookie))
    }

    /// What a call answered of the closing of connections.
    #[derive(Serialize, Default)]
    pub struct Closed {
        closing: Option<&'static str>,
        /// The value that goes on with the closing of a session's connections
        retry: Option<String>,
        /// The operation ID a revocation ran under
        operation: Option<String>,
        error: Option<String>,
    }

    fn state(closing: Closing) -> Option<&'static str> {
        Some(match closing {
            Closing::Complete => "complete",
            Closing::Pending => "pending",
            Closing::ExpiredUnconfirmed => "expired unconfirmed",
            Closing::Unrecorded => "unrecorded",
        })
    }

    #[derive(Deserialize)]
    pub struct Logout {
        /// With the call that answers the state of the closing; without, the call of before
        with: bool,
        /// A write that fails in this request (`hermet`'s feature `test-faults`): `ended-ref`, the marker a room
        /// reads; `ended`, the logout marker; `delete`, the deletion of the stored session
        marker_fault: Option<String>,
    }

    /// `POST /logout` → ends the session of the request's cookie.
    pub async fn logout(ctx: context::ApiPost, body: ApiBody) -> Result<Json<Closed>, Reject> {
        let ask: Logout = body.json()?;
        if let Some(fault) = &ask.marker_fault {
            ctx.sessions().test_marker_fault(fault);
        }
        if !ask.with {
            return Ok(Json::new(Closed::default()).set_cookie(ctx.sessions().end().await?));
        }
        let ended = ctx.sessions().end_with_disconnect().await?;
        Ok(Json::new(Closed {
            closing: state(ended.closing),
            retry: ended.retry.map(|value| value.as_str().to_string()),
            ..Closed::default()
        })
        .set_cookie(ended.cookie))
    }

    /// `POST /logout-form` → the logout as a site's form writes it (the example of the README and the guide). A
    /// logout that fails was not completed, or could not be confirmed as complete: no cookie is deleted, and the
    /// browser is sent to a page of the site that says so and has the logout button again (`/logout-failed`).
    /// Whether the session is still accepted is not known from the error. `marker_fault` as in `Logout`.
    pub async fn logout_form(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
        if let Some(fault) = form.get("marker_fault") {
            ctx.sessions().test_marker_fault(fault);
        }
        match ctx.sessions().end().await {
            // The session has ended: the answer deletes the cookie
            Ok(cookie) => {
                Ok(Redirect::to(LocalUrl::new("/").ok_or(Reject::BadRequest)?).set_cookie(cookie))
            }
            // The logout is not confirmed as complete: no cookie is deleted, and the page says to try again
            Err(reject) => {
                worker::console_error!("logout: {reject:?}");
                Ok(Redirect::to(
                    LocalUrl::new("/logout-failed").ok_or(Reject::BadRequest)?,
                ))
            }
        }
    }

    /// `POST /forget` → takes the stored session of the request's cookie out of the session KV and changes nothing
    /// else (`hermet`'s feature `test-faults`): the next request comes with an ID the session KV does not show.
    pub async fn forget(
        ctx: context::ApiPost,
        _body: ApiBody,
    ) -> Result<Json<&'static str>, Reject> {
        ctx.sessions().test_forget_session().await?;
        Ok(Json::new("forgotten"))
    }

    /// `POST /remember` → puts the stored session back that `/forget` took out, whatever happened to its key since:
    /// what a location shows that has not seen a logout's deletion yet.
    pub async fn remember(
        ctx: context::ApiPost,
        _body: ApiBody,
    ) -> Result<Json<&'static str>, Reject> {
        ctx.sessions().test_remember_session().await?;
        Ok(Json::new("remembered"))
    }

    #[derive(Deserialize)]
    pub struct Retry {
        value: String,
    }

    /// `POST /retry` → goes on with the closing of an ended session's connections.
    pub async fn retry(ctx: context::ApiPost, body: ApiBody) -> Result<Json<Closed>, Reject> {
        let ask: Retry = body.json()?;
        Ok(Json::new(
            match ctx
                .sessions()
                .retry_session_disconnect(&SessionDisconnect::from_text(ask.value))
                .await
            {
                Ok(closing) => Closed {
                    closing: state(closing),
                    ..Closed::default()
                },
                Err(_) => Closed {
                    error: Some("not a value".to_string()),
                    ..Closed::default()
                },
            },
        ))
    }

    #[derive(Deserialize)]
    pub struct Revoke {
        user: String,
        with: bool,
        /// The operation ID; without one, Hermet makes it
        operation: Option<String>,
        /// The call of a Gate of 0.11.0, which writes the marker itself: so many milliseconds after the record's
        /// answer (`hermet`'s feature `test-faults`)
        as_before_after_ms: Option<u64>,
    }

    /// `POST /revoke` → revokes a user's sessions.
    pub async fn revoke(ctx: context::ApiPost, body: ApiBody) -> Result<Json<Closed>, Reject> {
        let ask: Revoke = body.json()?;
        let user = User { id: ask.user };
        if let Some(wait_ms) = ask.as_before_after_ms {
            ctx.sessions()
                .test_revoke_user_as_gate_of_before(&user, wait_ms)
                .await?;
            return Ok(Json::new(Closed::default()));
        }
        if !ask.with {
            ctx.sessions().revoke_user(&user).await?;
            return Ok(Json::new(Closed::default()));
        }
        let operation = match ask.operation.as_deref().map(OperationId::parse) {
            Some(None) => {
                return Ok(Json::new(Closed {
                    error: Some("not an operation ID".to_string()),
                    ..Closed::default()
                }))
            }
            Some(operation) => operation,
            None => None,
        };
        Ok(Json::new(
            match ctx
                .sessions()
                .revoke_user_with_disconnect(&user, operation.as_ref())
                .await
            {
                Ok(revoked) => Closed {
                    closing: state(revoked.closing),
                    operation: Some(revoked.operation.to_string()),
                    ..Closed::default()
                },
                Err(RevokeError::Operation(refused)) => Closed {
                    error: Some(refused.to_string()),
                    ..Closed::default()
                },
                Err(RevokeError::Failed(reject)) => return Err(reject),
            },
        ))
    }

    #[derive(Deserialize)]
    pub struct Disconnect {
        room: String,
        user: String,
        operation: String,
    }

    /// `POST /disconnect` → takes a user out of a room of the members' route.
    pub async fn disconnect(ctx: context::ApiPost, body: ApiBody) -> Result<Json<Closed>, Reject> {
        let ask: Disconnect = body.json()?;
        let Some(operation) = OperationId::parse(&ask.operation) else {
            return Ok(Json::new(Closed {
                error: Some("not an operation ID".to_string()),
                ..Closed::default()
            }));
        };
        Ok(Json::new(
            match ctx
                .room(routes::MEMBERS, &ask.room)
                .disconnect_member(&User { id: ask.user }, &operation)
                .await
            {
                Ok(closing) => Closed {
                    closing: state(closing),
                    ..Closed::default()
                },
                Err(e) => Closed {
                    error: Some(e.to_string()),
                    ..Closed::default()
                },
            },
        ))
    }

    /// `GET /operation` → a new operation ID.
    pub async fn operation(_ctx: context::ApiGet) -> Result<String, Reject> {
        Ok(OperationId::generate()?.to_string())
    }

    #[derive(Deserialize)]
    pub struct Fault {
        room: String,
        fault: String,
    }

    /// `POST /fault` → makes a room of the members' route fail in a chosen way (`hermet`'s feature `test-faults`).
    pub async fn fault(ctx: context::ApiPost, body: ApiBody) -> Result<Json<&'static str>, Reject> {
        let ask: Fault = body.json()?;
        ctx.room(routes::MEMBERS, &ask.room)
            .test_fault(&ask.fault)
            .await?;
        Ok(Json::new("set"))
    }

    #[derive(Deserialize)]
    pub struct RecordFault {
        user: String,
        fault: String,
    }

    #[derive(Deserialize)]
    pub struct OfUser {
        user: String,
    }

    /// `POST /record-counts` → what the record of a user's connections did since it was last asked (`hermet`'s
    /// feature `test-faults`): the calls it answered, its writes of the record and of its alarm, the runs of its
    /// alarm, and the size of the record as stored now. A JSON object, as text.
    pub async fn record_counts(
        ctx: context::ApiPost,
        body: ApiBody,
    ) -> Result<Json<String>, Reject> {
        let ask: OfUser = body.json()?;
        Ok(Json::new(
            ctx.sessions()
                .test_record_counts(&User { id: ask.user })
                .await?,
        ))
    }

    /// `POST /record-fault` → makes the record of a user's connections fail its next calls that tell of a closing
    /// (`hermet`'s feature `test-faults`): `fail:<n>` or `lose-answer:<n>`. Or its next writes of the user's time of
    /// revocation to the session store: `store-fail:<n>`, `store-limit:<n>` (as KV refuses for its rate), and
    /// `store-slow-<ms>:<n>` (the write waits first).
    pub async fn record_fault(
        ctx: context::ApiPost,
        body: ApiBody,
    ) -> Result<Json<&'static str>, Reject> {
        let ask: RecordFault = body.json()?;
        ctx.sessions()
            .test_record_fault(&User { id: ask.user }, &ask.fault)
            .await?;
        Ok(Json::new("set"))
    }

    #[derive(Deserialize)]
    pub struct Lost {
        room: String,
    }

    /// `POST /lost` → when a room of the members' route lost each notice under the fault `lose-notices` (Unix
    /// milliseconds).
    pub async fn lost(ctx: context::ApiPost, body: ApiBody) -> Result<Json<Vec<u64>>, Reject> {
        let ask: Lost = body.json()?;
        Ok(Json::new(
            ctx.room(routes::MEMBERS, &ask.room)
                .test_lost_notices()
                .await?,
        ))
    }

    /// `POST /checks` → how many keys a room of the members' route read from the session KV in each check of its
    /// members' sessions, since a fault was last set on it.
    pub async fn checks(ctx: context::ApiPost, body: ApiBody) -> Result<Json<Vec<usize>>, Reject> {
        let ask: Lost = body.json()?;
        Ok(Json::new(
            ctx.room(routes::MEMBERS, &ask.room).test_checks().await?,
        ))
    }

    /// `POST /deserializations` → how many times a room of the members' route deserialized a socket's `Kept`
    /// attachment since a fault was last set on it.
    pub async fn deserializations(
        ctx: context::ApiPost,
        body: ApiBody,
    ) -> Result<Json<usize>, Reject> {
        let ask: Lost = body.json()?;
        Ok(Json::new(
            ctx.room(routes::MEMBERS, &ask.room)
                .test_deserializations()
                .await?,
        ))
    }

    /// `POST /key-lookups` → how many times a room of the members' route queried `runtime::cookie_key` across JS FFI
    /// since a fault was last set on it.
    pub async fn key_lookups(ctx: context::ApiPost, body: ApiBody) -> Result<Json<usize>, Reject> {
        let ask: Lost = body.json()?;
        Ok(Json::new(
            ctx.room(routes::MEMBERS, &ask.room)
                .test_key_lookups()
                .await?,
        ))
    }

    /// `GET /classes` → whether this build has Hermet's two classes in the site's code, or the record's alone.
    pub async fn classes(_ctx: context::ApiGet) -> Result<&'static str, Reject> {
        Ok(if cfg!(hermet_websocket_classes) {
            "exported"
        } else if cfg!(hermet_revocation_record) {
            "record"
        } else {
            "none"
        })
    }

    /// `GET /bindings` → what the site's code is answered when it asks for Hermet's bindings to the two classes.
    pub async fn bindings(ctx: context::ApiGet) -> Result<Vec<String>, Reject> {
        Ok(["HERMET_WEBSOCKET_ROOM", "HERMET_WEBSOCKET_REGISTRY"]
            .into_iter()
            .map(|name| match ctx.bindings().durable_object(name) {
                Ok(_) => "given".to_string(),
                Err(e) => e.to_string(),
            })
            .collect())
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
    pub async fn notify(ctx: context::ApiPost, body: ApiBody) -> Result<Json<Notified>, Reject> {
        let ask: Notify = body.json()?;
        let text = match ask.bytes {
            // The JSON of a Notice is its text with 11 bytes around it: {"text":""}
            Some(bytes) if ask.japanese == Some(true) => {
                "あ".repeat((bytes - 11) / 3) + &"a".repeat((bytes - 11) % 3)
            }
            Some(bytes) => "a".repeat(bytes - 11),
            None => ask.text.unwrap_or_default(),
        };
        let sent = match ask.route.as_str() {
            "rooms" => {
                ctx.room(routes::ROOMS, &ask.room)
                    .send(&Notice { text })
                    .await
            }
            "members" => {
                ctx.room(routes::MEMBERS, &ask.room)
                    .send(&Notice { text })
                    .await
            }
            "text" => ctx.room(routes::TEXT, &ask.room).send(&text).await,
            _ => ctx.room(routes::NOWHERE, &ask.room).send(&text).await,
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
        Ok(Json::new(Notified {
            result,
            actual_bytes: size.map(|e| e.actual_bytes),
            max_bytes: size.map(|e| e.max_bytes),
        }))
    }
}

mod manifest {
    use hermet::{only_for, Api, App, Form, Limit, Page, Per, Room, Sessions};

    use crate::{
        bindings::{BRAKE, DB, SESSIONS},
        gate, rooms, routes,
    };

    pub fn app() -> App {
        let app = App::new(hermet::generated!())
            .sessions(
                Sessions::kv(SESSIONS)
                    .ttl_days(1)
                    .members([gate::PAID, gate::FREE]),
            )
            .api(Api::get("/whoami", gate::whoami))
            // The same limit on a GET API for a member type, and on one for whoever asks
            .api(
                Api::get(
                    only_for([gate::PAID], "/limited/on-the-path"),
                    gate::limited_on_the_path,
                )
                .limit(Limit::brake(BRAKE).per_client()),
            )
            .api(
                Api::get("/limited/whoever", gate::limited_for_whoever_asks)
                    .limit(Limit::brake(BRAKE).per_client()),
            )
            // A limit on a route with a value in its path: one count for the route, whatever the value
            .api(
                Api::get(
                    only_for([gate::PAID], "/limited/per-client/{id}"),
                    gate::limited_with_a_value,
                )
                .limit(Limit::brake(BRAKE).per_client()),
            )
            .api(
                Api::get(
                    only_for([gate::PAID], "/limited/per-route/{id}"),
                    gate::limited_with_a_value,
                )
                .limit(Limit::brake(BRAKE).per_route()),
            )
            .api(Api::get("/operation", gate::operation))
            .api(Api::post("/login", gate::login))
            .api(Api::post("/logout", gate::logout))
            // The two pages of the logout form: where it sends the browser once the session has ended, and where it
            // sends it when the logout could not be confirmed (tests/logout.cjs opens them in a browser)
            .page(Page::at("/", hermet::html!("pages/top.html")).until_deploy())
            .page(
                Page::at("/logout-failed", hermet::html!("pages/logout_failed.html"))
                    .until_deploy(),
            )
            .form(Form::at("/logout-form", gate::logout_form))
            .api(Api::post("/forget", gate::forget))
            .api(Api::post("/remember", gate::remember))
            .api(Api::post("/retry", gate::retry))
            .api(Api::post("/revoke", gate::revoke))
            .api(Api::post("/disconnect", gate::disconnect))
            .api(Api::post("/fault", gate::fault))
            .api(Api::post("/lost", gate::lost))
            .api(Api::post("/checks", gate::checks))
            .api(Api::post("/deserializations", gate::deserializations))
            .api(Api::post("/key-lookups", gate::key_lookups))
            .api(Api::post("/record-fault", gate::record_fault))
            .api(Api::post("/record-counts", gate::record_counts))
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
            .websocket(
                hermet::websocket_route!(routes::TEXT, "/text/ws", |_ctx| async {
                    Ok(Room::named("lobby"))
                })
                .message(|_room, connection, text: String| async move {
                    connection.reply(&format!("you said: {text}")).await?;
                    Ok(())
                }),
            )
            // For members of one type: the callbacks are the first route's
            .websocket(
                hermet::websocket_route!(routes::MEMBERS, "/members/{room}/ws", rooms::for_members)
                    .only_for([gate::PAID])
                    .opened(rooms::opened)
                    .message(rooms::message)
                    .closed(rooms::closed)
                    .from_handler(rooms::from_handler),
            )
            // Three handshakes a minute for the route (cloudflare.rs)
            .websocket(
                hermet::websocket_route!(routes::LIMITED, "/limited/ws", |_ctx| async {
                    Ok(Room::named("lobby"))
                })
                .limit(Limit::brake(BRAKE).per_route()),
            )
            .websocket(
                hermet::websocket_route!(
                    routes::LIMITED_EXACT,
                    "/limited/exact/ws",
                    |_ctx| async { Ok(Room::named("lobby")) }
                )
                .limit(Limit::exact(DB, 3, Per::Minute).per_route()),
            )
            // The same limits on routes with a room's name in their path: one count for the route, whatever the room
            .websocket(
                hermet::websocket_route!(
                    routes::BRAKE_PER_CLIENT,
                    "/limited/brake/per-client/{room}/ws",
                    rooms::by_path
                )
                .limit(Limit::brake(BRAKE).per_client()),
            )
            .websocket(
                hermet::websocket_route!(
                    routes::BRAKE_PER_ROUTE,
                    "/limited/brake/per-route/{room}/ws",
                    rooms::by_path
                )
                .limit(Limit::brake(BRAKE).per_route()),
            )
            .websocket(
                hermet::websocket_route!(
                    routes::EXACT_PER_CLIENT,
                    "/limited/exact/per-client/{room}/ws",
                    rooms::by_path
                )
                .limit(Limit::exact(DB, 3, Per::Minute).per_client()),
            )
            .websocket(
                hermet::websocket_route!(
                    routes::EXACT_PER_ROUTE,
                    "/limited/exact/per-route/{room}/ws",
                    rooms::by_path
                )
                .limit(Limit::exact(DB, 3, Per::Minute).per_route()),
            );
        // An ID at two places in the code: the build stops on each of the two
        #[cfg(checks = "same-constant-twice")]
        let app = app.websocket(hermet::websocket_route!(
            routes::ROOMS,
            "/again/ws",
            rooms::by_path
        ));
        #[cfg(checks = "same-id-twice")]
        let app = app.websocket(hermet::websocket_route!(
            routes::ROOMS_AGAIN,
            "/again/ws",
            |_ctx| async { Ok(Room::named("lobby")) }
        ));
        app
    }
}

mod worker_entry {
    use worker::*;

    use crate::manifest;

    /// Gate: cache disabled.
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    /// Shared Renderer: cache enabled.
    #[event(fetch, entrypoint = "SharedRenderer")]
    async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    // Hermet's two classes for WebSocket routes, in the modes whose state has the Worker export them. A room runs
    // the callbacks of the same manifest as the Gate
    hermet::websocket_classes!(manifest::app());
}
