//! The record of a member's WebSocket connections as a Durable Object (the class `HermetWebSocketRegistry`), and the
//! calls the Gate, the rooms and the handlers make to it. What the record decides is in `registry.rs`; this file
//! stores it, carries its notices to the rooms, and runs its alarm.
//!
//! One object is the record of one user, named `v1:<user tag>`. Every call is one request with a JSON body, and the
//! record is read, changed and written without a wait in between, so each call is in an order with every other.

use std::{future::Future, pin::Pin, task::Poll, time::Duration};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use worker::{console_warn, Env, Error, Method, Request, RequestInit, Response, Result, State};

pub use hermet_syntax::WEBSOCKET_REGISTRY_BINDING;

pub use crate::registry::{Closing, OperationRefused};
use crate::{
    registry::{uuid_v7, uuid_v7_time_ms, Notice, Record, Refused, Registered, RoomRef},
    runtime,
    websocket::{namespace, ROOM_ORIGIN},
    WEBSOCKET_ROOM_BINDING,
};

/// A fictitious host for the requests to a record's object. The object is chosen by its name, not by this.
const REGISTRY_ORIGIN: &str = "https://registry.internal";

/// The key of the record in its object's storage.
const RECORD_KEY: &str = "record";

/// How long the record waits for a room to answer a notice, before it counts the notice as not confirmed.
const NOTICE_TIMEOUT_MS: u64 = 10_000;

/// The Close code of a connection whose session has expired or was ended (a logout, a login that ended the earlier
/// session, `revoke_user`).
pub const WEBSOCKET_CLOSE_SESSION_ENDED: u16 = 4401;

/// The Close code of a connection the site took out of its room (`disconnect_member`).
pub const WEBSOCKET_CLOSE_REMOVED: u16 = 4403;

/// What a call asks of the record.
#[derive(Serialize, Deserialize)]
enum Ask {
    Register { session: String, created_ms: u64, expires_ms: u64, route: String },
    Use { number: u64, room: RoomRef },
    /// `only_known`: end the session only if the record has seen it (for a cookie whose session the session store did
    /// not show: anyone can send one, and a record is not written for each)
    End { session: String, expires_ms: u64, only_known: bool },
    Revoke { operation: String, at_ms: u64 },
    Disconnect { operation: String, room: RoomRef },
}

#[derive(Serialize, Deserialize)]
enum Answer<T, R> {
    Done(T),
    Refused(R),
}

/// What a revocation answers: the user's latest time of revocation, and the state of the closing.
#[derive(Serialize, Deserialize)]
struct RevokedAt {
    latest_ms: u64,
    closing: Closing,
}

/// A notice as a room receives it: whose connections, and which of them.
#[derive(Serialize, Deserialize)]
pub(crate) struct RoomNotice {
    /// The user, by the tag the record is named with
    pub(crate) user: String,
    pub(crate) notice: Notice,
}

/// How a call to the record ended.
pub(crate) enum Told<T, R> {
    /// This Worker has no binding to the record. A mode whose routes are on has it, and so has one whose routes are
    /// stopped with their data kept: only a Worker whose configuration says nothing of the routes, or deletes their
    /// data, is without
    Unbound,
    Done(T),
    Refused(R),
    /// The record could not be called, or did not answer as one
    Unreachable(String),
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::RustError(e.to_string())
}

fn post(url: &str, body: &str) -> Result<Request> {
    let mut init = RequestInit::new();
    init.with_method(Method::Post).with_body(Some(worker::wasm_bindgen::JsValue::from_str(body)));
    Request::new_with_init(url, &init)
}

async fn tell<T: DeserializeOwned, R: DeserializeOwned>(env: &Env, tag: &str, ask: &Ask) -> Told<T, R> {
    let Some(records) = namespace(env, WEBSOCKET_REGISTRY_BINDING) else {
        return Told::Unbound;
    };
    let answer = async {
        let request = post(REGISTRY_ORIGIN, &serde_json::to_string(ask).map_err(failed)?)?;
        let mut answer = records.get_by_name(&format!("v1:{tag}"))?.fetch_with_request(request).await?;
        if answer.status_code() != 200 {
            return Err(Error::RustError(format!("the record's object answered {}", answer.status_code())));
        }
        serde_json::from_str::<Answer<T, R>>(&answer.text().await?).map_err(failed)
    };
    match answer.await {
        Ok(Answer::Done(done)) => Told::Done(done),
        Ok(Answer::Refused(refused)) => Told::Refused(refused),
        Err(e) => Told::Unreachable(e.to_string()),
    }
}

/// The Gate's registration of a handshake, before the site's function runs.
pub(crate) async fn register(env: &Env, tag: &str, session: &str, created_ms: u64, expires_ms: u64, route: &str) -> Told<Registered, Refused> {
    tell(env, tag, &Ask::Register { session: session.to_string(), created_ms, expires_ms, route: route.to_string() }).await
}

/// A room's question before it accepts a connection.
pub(crate) async fn use_registration(env: &Env, tag: &str, number: u64, room: RoomRef) -> Told<(), Refused> {
    tell(env, tag, &Ask::Use { number, room }).await
}

/// The closing of a user's connections in one room (`RoomCall::disconnect_member`).
pub(crate) async fn disconnect(env: &Env, user_id: &str, operation: &str, room: RoomRef) -> Told<Closing, OperationRefused> {
    tell(env, &crate::user_tag(user_id), &Ask::Disconnect { operation: operation.to_string(), room }).await
}

type Hooked<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// The end of a session, told to the record of its user: the state of the closing of its connections, and the value
/// that goes on with it. `id` is the session ID; the record is given the name made from it ([`crate::session_ref`]).
pub(crate) fn session_ended<'a>(env: &'a Env, tag: &'a str, id: &'a str, expires_ms: u64, only_known: bool) -> Hooked<'a, (Closing, String)> {
    Box::pin(async move {
        let session = crate::session_ref(id);
        let value = format!("v1.{tag}.{session}.{expires_ms}");
        (end(env, tag, session, expires_ms, only_known).await, value)
    })
}

async fn end(env: &Env, tag: &str, session: String, expires_ms: u64, only_known: bool) -> Closing {
    match tell::<Closing, ()>(env, tag, &Ask::End { session, expires_ms, only_known }).await {
        Told::Done(closing) => closing,
        // A Worker without the binding reaches no record: a room can hold a connection all the same (the classes
        // stay where a deploy does not delete them), so the closing is not known to be complete
        Told::Unbound | Told::Refused(()) => Closing::Pending,
        Told::Unreachable(e) => {
            console_warn!("session: the record of the user's WebSocket connections was not told of the session's end ({e}); the closing is pending");
            Closing::Pending
        }
    }
}

/// Goes on with the closing of an ended session's connections, from the value [`session_ended`] gave. `None`: not
/// such a value.
pub(crate) fn session_retry<'a>(env: &'a Env, value: &'a str) -> Hooked<'a, Option<Closing>> {
    Box::pin(async move {
        let mut parts = value.split('.');
        let (Some("v1"), Some(tag), Some(session), Some(expires_ms), None) = (parts.next(), parts.next(), parts.next(), parts.next(), parts.next()) else {
            return None;
        };
        if !crate::valid_session_id(tag) || !crate::valid_session_id(session) {
            return None;
        }
        let expires_ms: u64 = expires_ms.parse().ok()?;
        Some(end(env, tag, session.to_string(), expires_ms, false).await)
    })
}

/// A revocation of a user's sessions, told to the user's record under an operation ID (one is made when the caller
/// has none): the user's latest time of revocation and the state of the closing.
pub(crate) fn user_revoked<'a>(env: &'a Env, user_id: &'a str, operation: Option<&'a str>, at_ms: u64) -> Hooked<'a, Told<(u64, Closing), OperationRefused>> {
    Box::pin(async move {
        let operation = match operation {
            Some(operation) => operation.to_string(),
            None => match OperationId::generate() {
                Ok(operation) => operation.0,
                Err(e) => return Told::Unreachable(e.to_string()),
            },
        };
        match tell::<RevokedAt, OperationRefused>(env, &crate::user_tag(user_id), &Ask::Revoke { operation, at_ms }).await {
            Told::Done(revoked) => Told::Done((revoked.latest_ms, revoked.closing)),
            Told::Unbound => Told::Unbound,
            Told::Refused(refused) => Told::Refused(refused),
            Told::Unreachable(e) => Told::Unreachable(e),
        }
    })
}

/// The ID of one operation that closes connections (`disconnect_member`, `revoke_user_with_disconnect`): a UUIDv7.
///
/// The site makes it before the first call and saves it where a retry will find it (a queue's message, a row). A
/// call under the same ID goes on with what the first call fixed, and closes nothing that came after it. An ID is
/// good for 24 hours from the time in it, which may be up to 60 seconds ahead of Hermet's clock; after that a call
/// under it is answered with an error ([`OperationRefused::Expired`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OperationId(String);

impl OperationId {
    /// A new ID, of now.
    pub fn generate() -> Result<Self> {
        let random = runtime::random_16()?;
        let mut ten = [0u8; 10];
        ten.copy_from_slice(&random[..10]);
        Ok(OperationId(uuid_v7(runtime::now_ms(), &ten)))
    }

    /// An ID read back from where the site saved it, or one the site made itself. `None` for text that is not a
    /// UUIDv7 (36 characters in the 8-4-4-4-12 form, version 7).
    pub fn parse(text: &str) -> Option<Self> {
        uuid_v7_time_ms(text).map(|_| OperationId(text.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for OperationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What goes on with the closing of one ended session's connections (`SessionCtl::retry_session_disconnect`), and
/// does nothing else: it names the session that was ended, not the user, so a session made by logging in again is
/// not covered. It can be saved as text (a queue's message), and it is no cookie's value: it does not hold the
/// session ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDisconnect(pub(crate) String);

impl SessionDisconnect {
    /// The value read back from the text [`SessionDisconnect::as_str`] gave. Whether the text is such a value is
    /// answered when it is used.
    pub fn from_text(text: impl Into<String>) -> Self {
        SessionDisconnect(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Runs the futures side by side and answers with their results, in the order given.
async fn all<'a, T>(mut futures: Vec<Hooked<'a, T>>) -> Vec<T> {
    let mut done: Vec<Option<T>> = futures.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut waiting = false;
        for (future, slot) in futures.iter_mut().zip(done.iter_mut()) {
            if slot.is_none() {
                match future.as_mut().poll(cx) {
                    Poll::Ready(value) => *slot = Some(value),
                    Poll::Pending => waiting = true,
                }
            }
        }
        if waiting {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    done.into_iter().flatten().collect()
}

/// What the class `HermetWebSocketRegistry` does: one object is the record of one user's connections.
#[doc(hidden)]
pub struct WebSocketRegistryObject {
    state: State,
    env: Env,
}

impl WebSocketRegistryObject {
    pub fn new(state: State, env: Env) -> Self {
        WebSocketRegistryObject { state, env }
    }

    /// The user tag this record is named with.
    fn tag(&self) -> Option<String> {
        self.state.id().name()?.strip_prefix("v1:").map(str::to_string)
    }

    async fn load(&self) -> Result<Record> {
        match self.state.storage().get::<String>(RECORD_KEY).await? {
            Some(text) => serde_json::from_str(&text).map_err(|e| Error::RustError(format!("the record of a user's WebSocket connections cannot be read: {e}"))),
            None => Ok(Record::default()),
        }
    }

    /// Writes the record without what no later call needs, and sets the alarm for its next piece of work: a notice
    /// to try again, or the time from which the record holds nothing. An empty record leaves nothing stored.
    async fn save(&self, record: &mut Record, now: u64) -> Result<()> {
        let marker_ms = crate::marker_ttl_secs() * 1000;
        record.prune(now, marker_ms);
        let storage = self.state.storage();
        if record.is_empty() {
            storage.delete_alarm().await?;
            return storage.delete_all().await;
        }
        storage.put(RECORD_KEY, serde_json::to_string(record).map_err(failed)?).await?;
        let at = record.next_alarm_ms().unwrap_or_else(|| record.empty_at_ms(marker_ms)).max(now + 1);
        storage.set_alarm(alarm_at(at)).await
    }

    /// Carries one notice to its room. `true`: the room confirmed.
    async fn notify(&self, tag: &str, notice: &Notice) -> bool {
        let call = async {
            let rooms = namespace(&self.env, WEBSOCKET_ROOM_BINDING).ok_or_else(|| Error::RustError("this version has no binding to the rooms".into()))?;
            let name = crate::websocket_object_name(&notice.room.route, &notice.room.room).map_err(failed)?;
            let body = serde_json::to_string(&RoomNotice { user: tag.to_string(), notice: notice.clone() }).map_err(failed)?;
            let answer = rooms.get_by_name(&name)?.fetch_with_request(post(&format!("{ROOM_ORIGIN}/close"), &body)?).await?;
            Ok::<u16, Error>(answer.status_code())
        };
        let wait = worker::Delay::from(Duration::from_millis(NOTICE_TIMEOUT_MS));
        match futures_util::future::select(Box::pin(call), Box::pin(wait)).await {
            futures_util::future::Either::Left((Ok(204), _)) => true,
            futures_util::future::Either::Left((Ok(status), _)) => {
                console_warn!("WebSocket record: the room {:?} of route {:?} answered {status} to a notice; it is tried again", notice.room.room, notice.room.route);
                false
            }
            futures_util::future::Either::Left((Err(e), _)) => {
                console_warn!("WebSocket record: the room {:?} of route {:?} could not be told ({e}); it is tried again", notice.room.room, notice.room.route);
                false
            }
            futures_util::future::Either::Right(_) => {
                console_warn!("WebSocket record: the room {:?} of route {:?} did not answer a notice in time; it is tried again", notice.room.room, notice.room.route);
                false
            }
        }
    }

    /// Carries notices to their rooms, side by side, and writes into the record which of them were confirmed. Other
    /// calls can reach the record while the rooms are asked, so the record is read again before it is changed.
    async fn carry(&self, tag: &str, notices: Vec<Notice>) -> Result<()> {
        if notices.is_empty() {
            return Ok(());
        }
        let confirmed = all(notices.iter().map(|notice| Box::pin(self.notify(tag, notice)) as Hooked<'_, bool>).collect()).await;
        let now = runtime::now_ms();
        let variation = runtime::random_16().map_or(0.5, |random| random[0] as f64 / 255.0);
        let mut record = self.load().await?;
        for (notice, confirmed) in notices.iter().zip(confirmed) {
            if confirmed {
                record.confirmed(notice.closing);
            } else {
                record.not_confirmed(notice.closing, now, variation);
            }
        }
        self.save(&mut record, now).await
    }

    pub async fn fetch(&self, mut req: Request) -> Result<Response> {
        let Some(tag) = self.tag() else {
            return Response::error("Not Found", 404);
        };
        if req.method() != Method::Post {
            return Response::error("Method Not Allowed", 405);
        }
        let Ok(ask) = serde_json::from_str::<Ask>(&req.text().await?) else {
            return Response::error("Bad Request", 400);
        };
        let now = runtime::now_ms();
        let mut record = self.load().await?;
        fn answer<T: Serialize, R: Serialize>(answer: Answer<T, R>) -> Result<Response> {
            Response::ok(serde_json::to_string(&answer).map_err(failed)?)
        }
        fn of<T, R>(result: std::result::Result<T, R>) -> Answer<T, R> {
            match result {
                Ok(done) => Answer::Done(done),
                Err(refused) => Answer::Refused(refused),
            }
        }
        match ask {
            Ask::Register { session, created_ms, expires_ms, route } => {
                let registered = record.register(now, &session, created_ms, expires_ms, &route);
                self.save(&mut record, now).await?;
                answer(of(registered))
            }
            Ask::Use { number, room } => {
                let used = record.use_registration(now, number, &room);
                self.save(&mut record, now).await?;
                answer(of(used))
            }
            Ask::End { session, expires_ms, only_known } => {
                if only_known && !record.knows(&session) {
                    return answer(Answer::<Closing, ()>::Done(Closing::Complete));
                }
                let fixed = record.end_session(now, &session, expires_ms);
                // Saved before a room hears of it: an object's write is durable before anything leaves the object
                self.save(&mut record, now).await?;
                self.carry(&tag, fixed.notices).await?;
                answer(Answer::<Closing, ()>::Done(self.load().await?.session_closing(&session).state))
            }
            Ask::Revoke { operation, at_ms } => match record.revoke(now, &operation, at_ms) {
                Err(refused) => answer(Answer::<RevokedAt, _>::Refused(refused)),
                Ok(revoked) => {
                    self.save(&mut record, now).await?;
                    self.carry(&tag, revoked.fixed.notices).await?;
                    let closing = self.load().await?.operation_closing(&operation);
                    answer(Answer::<_, OperationRefused>::Done(RevokedAt { latest_ms: revoked.latest_ms, closing }))
                }
            },
            Ask::Disconnect { operation, room } => match record.disconnect(now, &operation, &room) {
                Err(refused) => answer(Answer::<Closing, _>::Refused(refused)),
                Ok(fixed) => {
                    self.save(&mut record, now).await?;
                    self.carry(&tag, fixed.notices).await?;
                    answer(Answer::<_, OperationRefused>::Done(self.load().await?.operation_closing(&operation)))
                }
            },
        }
    }

    /// The record's alarm: tries the notices of an ended session again that their rooms have not confirmed, and
    /// drops what the record no longer needs. It closes nothing itself.
    pub async fn alarm(&self) -> Result<Response> {
        let Some(tag) = self.tag() else {
            return Response::empty();
        };
        let now = runtime::now_ms();
        let mut record = self.load().await?;
        let due = record.due(now);
        self.save(&mut record, now).await?;
        self.carry(&tag, due).await?;
        Response::empty()
    }
}

/// A time of an object's alarm (Unix milliseconds).
pub(crate) fn alarm_at(ms: u64) -> worker::durable::ScheduledTime {
    worker::durable::ScheduledTime::new(worker::js_sys::Date::new(&worker::wasm_bindgen::JsValue::from_f64(ms as f64)))
}
