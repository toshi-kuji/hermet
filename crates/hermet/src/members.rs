//! The record of a member's WebSocket connections as a Durable Object (the class `HermetWebSocketRegistry`), and the
//! calls the Gate, the rooms and the handlers make to it. What the record decides is in `registry.rs`; this file
//! stores it, carries its notices to the rooms, and runs its alarm.
//!
//! One object is the record of one user, named `v1:<user tag>`. Every call is one request with a JSON body, and the
//! record is read, changed and written without a wait in between, so each call is in an order with every other.
//!
//! The record also writes the user's time of revocation to the session store (the KV key `revoked:<tag>`), and it
//! alone does where a Worker has it: KV has no write that depends on the value stored, so two Gates that each
//! write a time can leave the older one. The record keeps the latest time, which does not go back, and writes it
//! one write at a time ([`WebSocketRegistryObject::store_io`]).

use std::{
    cell::{Cell, RefCell},
    future::Future,
    pin::Pin,
    task::{Poll, Waker},
    time::Duration,
};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use worker::{
    console_error, console_warn, Env, Error, Method, Request, RequestInit, Response, Result, State,
};

pub use hermet_syntax::WEBSOCKET_REGISTRY_BINDING;

pub use crate::registry::{Closing, OperationRefused};
use crate::{
    registry::{
        uuid_v7, uuid_v7_time_ms, EndRefused, Entered, Notice, Record, Refused, Registered,
        RoomRef, STORE_AFTER_GATE_MS, STORE_RETRY_FIRST_MS,
    },
    runtime,
    websocket::{namespace, ROOM_ORIGIN},
    WEBSOCKET_ROOM_BINDING,
};

/// A fictitious host for the requests to a record's object. The object is chosen by its name, not by this.
const REGISTRY_ORIGIN: &str = "https://registry.internal";

/// The key of the record in its object's storage.
const RECORD_KEY: &str = "record";

// Bound ordinary growth by serialized bytes, including room names and pending
// notices. Leave room for closing existing sessions and recording revocations.
const ADMISSION_BYTES: usize = 256 * 1024;
// Keep ordinary records as a single JSON string. A legacy record or its new
// closing notices can be larger. Store those atomically in bounded pieces,
// allowing for a two-byte JS string representation and storage overhead.
const PART_BYTES: usize = 512 * 1024;
const MAX_PARTS: usize = 32;
const PARTS_PREFIX: &str = "parts-v1:";

fn record_parts(mut text: &str) -> Result<Vec<&str>> {
    let mut parts = Vec::new();
    while !text.is_empty() {
        if parts.len() == MAX_PARTS {
            return Err(failed("WebSocket registry record exceeds storage budget"));
        }
        let (part, rest) = text.split_at(text.floor_char_boundary(PART_BYTES));
        parts.push(part);
        text = rest;
    }
    Ok(parts)
}

// Empty tails overwrite obsolete pieces in the same atomic write. A single
// entry retains the original storage representation.
fn storage_rows<'a>(
    text: &'a str,
    previous: Option<&str>,
    admission: bool,
) -> Result<Vec<(String, std::borrow::Cow<'a, str>)>> {
    use std::borrow::Cow;
    if admission && text.len() > ADMISSION_BYTES {
        return Err(failed("WebSocket registry at capacity"));
    }
    let mut rows = Vec::new();
    if text.len() <= PART_BYTES {
        rows.push((RECORD_KEY.to_string(), Cow::Borrowed(text)));
    } else {
        let parts = record_parts(text)?;
        rows.push((
            RECORD_KEY.to_string(),
            Cow::Owned(format!("{PARTS_PREFIX}{}", parts.len())),
        ));
        rows.extend(
            parts
                .into_iter()
                .enumerate()
                .map(|(i, part)| (part_key(i), Cow::Borrowed(part))),
        );
    }
    if let Some(old) = previous.filter(|old| old.len() > PART_BYTES) {
        for i in rows.len() - 1..record_parts(old)?.len() {
            rows.push((part_key(i), Cow::Borrowed("")));
        }
    }
    Ok(rows)
}

fn part_count(header: &str) -> Result<usize> {
    let Some(n) = header.strip_prefix(PARTS_PREFIX) else {
        return Ok(0);
    };
    n.parse()
        .ok()
        .filter(|n| (2..=MAX_PARTS).contains(n))
        .ok_or_else(|| failed("invalid registry part count"))
}

fn part_key(i: usize) -> String {
    format!("record-part-{i}")
}

/// How long the record waits for a room to answer a notice, before it counts the notice as not confirmed.
const NOTICE_TIMEOUT_MS: u64 = 10_000;

/// How often a call tells the record of a closing (the end of a session, a revocation, the closing of a user's
/// connections in a room), the first time included, when the record cannot be called or does not answer as one.
pub(crate) const TELL_TRIES: u32 = 3;

/// The waits before the second and before the third try.
const TELL_WAITS_MS: [u64; 2] = [150, 600];

/// No try begins at or after this long since the first began. It bounds the waits between the tries, not a call to
/// the record itself (see `tell_closing`).
const TELL_WITHIN_MS: u64 = 3_000;

/// The Close code of a connection whose session has expired or was ended (a logout, a login that ended the earlier
/// session, `revoke_user`).
pub const WEBSOCKET_CLOSE_SESSION_ENDED: u16 = 4401;

/// The Close code of a connection the site took out of its room (`disconnect_member`).
pub const WEBSOCKET_CLOSE_REMOVED: u16 = 4403;

/// What a call asks of the record.
///
/// **The form of these messages is fixed** (and of the answers, of [`RoomNotice`] and of the retry value below):
/// at a deploy Cloudflare runs the Gate, the record and the rooms of two versions side by side, in both directions,
/// and for a time Hermet does not decide (an object in use goes on with the code it has until Cloudflare resets it;
/// one asleep takes the new code when it next wakes). So a version must read what the one before and the one after
/// it write. From the first release that has them:
///
/// - A field is only added, with `#[serde(default)]`, and its default is what the version before meant.
/// - A field is not renamed or removed, and does not change its meaning. A new meaning is a new field or a new
///   message.
/// - A message one side cannot read must not end as a success there: the record answers 400 and changes nothing,
///   and a Gate treats that as a record that did not answer (`Unrecorded`, with the marker for the rooms).
///
/// The test `what_the_gate_the_record_and_the_rooms_say_to_each_other` holds the JSON of each. A change that fails
/// it is a change of the form: decide what a version of before does with it first.
///
/// The end of a session ([`SessionEnd`]) is written under two names for what is one fact. That is from before the
/// first release, and stays: the rule above holds from it on.
#[derive(Serialize, Deserialize)]
enum Ask {
    Register {
        session: String,
        created_ms: u64,
        expires_ms: u64,
        route: String,
    },
    /// A room's question before it accepts a connection, from a room of before 2026-12-14: answered `Done(())`
    Use {
        number: u64,
        room: RoomRef,
    },
    /// The same question, answered with the number the use was given and the record's lifetime
    /// (`Done(Entered)`). A record of before answers 400, and the room asks again with `Use`
    Enter {
        number: u64,
        room: RoomRef,
    },
    /// A room: the session's last connection in it closed, none is being accepted, and the room saw the use
    /// numbered `upto` of the record of `lifetime` (`Record::leave`). Answered `Done(())`, also when the record keeps
    /// the room. A record of before answers 400, and keeps the room
    Leave {
        session: String,
        room: RoomRef,
        upto: u64,
        lifetime: u64,
    },
    End(SessionEnd),
    /// `store`: the record is to write the user's latest time of revocation to the session store within the call,
    /// and to say in its answer what became of the write ([`RevokedAt::store`]). A Gate from before the record
    /// wrote the store does not say it and writes the store itself, after the answer
    Revoke {
        operation: String,
        at_ms: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        store: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        automatic: bool,
    },
    Disconnect {
        operation: String,
        room: RoomRef,
    },
    /// For Hermet's own tests: makes the record fail its next calls that tell of a closing. `fail:<n>`: the next n
    /// are answered 500 with nothing done; `lose-answer:<n>`: the next n are carried out and then answered 500
    #[cfg(feature = "test-faults")]
    TestFault {
        fault: String,
    },
}

#[derive(Serialize, Deserialize)]
enum Answer<T, R> {
    Done(T),
    Refused(R),
}

/// The end of a session, as the record is told of it.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "SessionEndForm", into = "SessionEndForm")]
struct SessionEnd {
    session: String,
    /// The last moment at which the session can be used; for a session the store did not show, the expiry its
    /// cookie carried (`signed`), or else the latest a session can last
    expires_ms: u64,
    /// The session store did not show a session for the cookie at the Gate's location. The end is recorded all the
    /// same, so that a registration that comes after it is refused (the session may exist, shown at another
    /// location); the record keeps a bounded number of these (`Record::end_unseen_session`), because anyone can
    /// send such a cookie.
    unseen: bool,
    /// `expires_ms` is the expiry the cookie carried under the site's MAC (Issue #322): for a session the store did
    /// not show, the record keeps the end until then, and not for as long as a session can last.
    signed: bool,
}

/// [`SessionEnd`] as JSON. One of the two last fields is there, and which one says what the Gate saw:
///
/// - **`only_known: false`**: a session the session store showed. `main` wrote the message this way before
///   2026-12-12 (no release had it), and its record carries it out: the end of a session, and the closing of its
///   connections. So a logout of a session the store shows closes the connections whichever of the two versions
///   the record runs.
/// - **`unseen: true`**: an ID the session store did not show. A record of before does not read this, and that is
///   meant: it keeps nothing of such an ID and would answer `Complete`. It answers 400 instead, and the Gate goes
///   the way of a record that did not answer (`Unrecorded`, with the marker for the rooms).
///
/// Read as well: `only_known: true`, which a Gate of before wrote for the same cookies as `unseen: true` (it gives
/// `expires_ms` as now plus the configured TTL for them, which the record does not rely on; it cannot read the
/// answer `Refused(Full)` and takes it for a record that did not answer), and `unseen: false`. A message with both
/// fields, or with neither, is not read.
///
/// **`signed_expiry: true`** goes with `unseen: true` when `expires_ms` is the expiry the cookie carried (Issue
/// #322). Absent, the end is kept for as long as a session can last, as before. A record of before does not read the
/// field and keeps the end that long: longer than needed, never shorter.
#[derive(Serialize, Deserialize)]
struct SessionEndForm {
    session: String,
    expires_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    only_known: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unseen: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    signed_expiry: bool,
}

impl From<SessionEnd> for SessionEndForm {
    fn from(end: SessionEnd) -> Self {
        let (only_known, unseen) = if end.unseen {
            (None, Some(true))
        } else {
            (Some(false), None)
        };
        SessionEndForm {
            session: end.session,
            expires_ms: end.expires_ms,
            only_known,
            unseen,
            signed_expiry: end.signed,
        }
    }
}

impl TryFrom<SessionEndForm> for SessionEnd {
    type Error = &'static str;

    fn try_from(form: SessionEndForm) -> std::result::Result<Self, Self::Error> {
        let unseen = match (form.only_known, form.unseen) {
            (Some(unseen), None) | (None, Some(unseen)) => unseen,
            _ => return Err("the end of a session says one of `only_known` and `unseen`"),
        };
        Ok(SessionEnd {
            session: form.session,
            expires_ms: form.expires_ms,
            unseen,
            signed: form.signed_expiry,
        })
    }
}

/// What a revocation answers: the user's latest time of revocation, and the state of the closing.
#[derive(Serialize, Deserialize)]
pub(crate) struct RevokedAt {
    pub(crate) latest_ms: u64,
    pub(crate) closing: Closing,
    /// What became of the record's write of the time to the session store, for a Gate that asked for it
    /// (`Ask::Revoke::store`). `None`: the record did not write within the call. That is the answer to a Gate that
    /// did not ask, and the answer of a record from before it wrote the store: the Gate writes the store itself
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) store: Option<Stored>,
}

/// What became of a write of the user's time of revocation to the session store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Stored {
    /// The session store holds a time at or after the revocation's
    Stored,
    /// KV refused the write for its rate (one write a second to a key). The record writes again by itself
    Limited,
    /// The write failed. The record writes again by itself
    Failed,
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
    init.with_method(Method::Post)
        .with_body(Some(worker::wasm_bindgen::JsValue::from_str(body)));
    Request::new_with_init(url, &init)
}

async fn tell<T: DeserializeOwned, R: DeserializeOwned>(
    env: &Env,
    tag: &str,
    ask: &Ask,
) -> Told<T, R> {
    match call(env, tag, ask).await {
        Called::Told(told) => told,
        Called::Unread => Told::Unreachable("the record's object answered 400".to_string()),
    }
}

enum Called<T, R> {
    Told(Told<T, R>),
    /// The record answered 400: it could not read the message (a version that does not have it)
    Unread,
}

async fn call<T: DeserializeOwned, R: DeserializeOwned>(
    env: &Env,
    tag: &str,
    ask: &Ask,
) -> Called<T, R> {
    let Some(records) = namespace(env, WEBSOCKET_REGISTRY_BINDING) else {
        return Called::Told(Told::Unbound);
    };
    let answer = async {
        let request = post(
            REGISTRY_ORIGIN,
            &serde_json::to_string(ask).map_err(failed)?,
        )?;
        let mut answer = records
            .get_by_name(&format!("v1:{tag}"))?
            .fetch_with_request(request)
            .await?;
        match answer.status_code() {
            200 => serde_json::from_str::<Answer<T, R>>(&answer.text().await?)
                .map(Some)
                .map_err(failed),
            400 => Ok(None),
            status => Err(Error::RustError(format!(
                "the record's object answered {status}"
            ))),
        }
    };
    match answer.await {
        Ok(Some(Answer::Done(done))) => Called::Told(Told::Done(done)),
        Ok(Some(Answer::Refused(refused))) => Called::Told(Told::Refused(refused)),
        Ok(None) => Called::Unread,
        Err(e) => Called::Told(Told::Unreachable(e.to_string())),
    }
}

/// The wait before the next try, after `tried` tries of which the last has just failed, `elapsed_ms` after the first
/// began. `None`: no further try. A wait that would end at or after [`TELL_WITHIN_MS`] is not begun.
fn tell_wait(tried: u32, elapsed_ms: u64) -> Option<u64> {
    let wait = *TELL_WAITS_MS.get(tried.checked_sub(1)? as usize)?;
    (tried < TELL_TRIES && elapsed_ms.saturating_add(wait) < TELL_WITHIN_MS).then_some(wait)
}

/// A closing told to the record: [`tell`], tried again within the call when the record could not be called or did
/// not answer as one, up to [`TELL_TRIES`] times in all. Every try sends the same request (the same session, the
/// same operation ID, the same time of revocation), and the record fixes an operation once, at the first request
/// that reaches it: a later try goes on with what was fixed and covers nothing more. So a try whose answer was lost
/// and a try that never arrived are answered alike by the next one. `Unreachable` after the last try says that it is
/// not known whether the record has the operation.
///
/// [`TELL_WITHIN_MS`] is about when a try begins: the time is looked at before a wait and again after it (a wait
/// can end late), and no try begins at or after it. It is not a time limit of one call to the record: Hermet sets
/// none, and a call ends when the platform answers it or fails it. The whole of this function can therefore take
/// longer than `TELL_WITHIN_MS`, by the length of the last call.
async fn tell_closing<T: DeserializeOwned, R: DeserializeOwned>(
    env: &Env,
    tag: &str,
    ask: &Ask,
    what: &str,
) -> Told<T, R> {
    let began = runtime::now_ms();
    let mut tried = 0;
    loop {
        let told = tell(env, tag, ask).await;
        tried += 1;
        let Told::Unreachable(e) = &told else {
            return told;
        };
        let Some(wait) = tell_wait(tried, runtime::now_ms().saturating_sub(began)) else {
            return told;
        };
        console_warn!(
            "WebSocket record: {what} was not answered ({e}); try {} of {TELL_TRIES} follows",
            tried + 1
        );
        worker::Delay::from(Duration::from_millis(wait)).await;
        if runtime::now_ms().saturating_sub(began) >= TELL_WITHIN_MS {
            console_warn!("WebSocket record: {what}: the wait ended {TELL_WITHIN_MS} ms or more after the first try began; no further try");
            return told;
        }
    }
}

/// For Hermet's own tests: makes the record of a user fail its next calls that tell of a closing (`Ask::TestFault`).
#[cfg(feature = "test-faults")]
pub(crate) async fn test_fault(env: &Env, user_id: &str, fault: &str) -> Result<()> {
    match tell::<(), ()>(
        env,
        &crate::user_tag(user_id),
        &Ask::TestFault {
            fault: fault.to_string(),
        },
    )
    .await
    {
        Told::Done(()) => Ok(()),
        Told::Unbound => Err(Error::RustError(
            "this Worker has no binding to the record".into(),
        )),
        Told::Refused(()) => Err(Error::RustError("the record refused the fault".into())),
        Told::Unreachable(e) => Err(Error::RustError(e)),
    }
}

/// For Hermet's own tests: what the record of a user did since it was last asked this (`Ask::TestFault` `counts`),
/// as JSON: the calls it answered, its saves (a save whose text is unchanged writes nothing), its writes of the record and of
/// its alarm, the runs of its alarm, the notices it carried to rooms (each try), and the size of the record as stored now. The counts are the object's own, in memory: they start again when the object does.
#[cfg(feature = "test-faults")]
pub(crate) async fn test_counts(env: &Env, user_id: &str) -> Result<String> {
    match tell::<String, ()>(
        env,
        &crate::user_tag(user_id),
        &Ask::TestFault {
            fault: "counts".to_string(),
        },
    )
    .await
    {
        Told::Done(counts) => Ok(counts),
        Told::Unbound => Err(Error::RustError(
            "this Worker has no binding to the record".into(),
        )),
        Told::Refused(()) => Err(Error::RustError("the record refused the question".into())),
        Told::Unreachable(e) => Err(Error::RustError(e)),
    }
}

impl<T, R> Told<T, R> {
    fn map<U>(self, f: impl FnOnce(T) -> U) -> Told<U, R> {
        match self {
            Told::Unbound => Told::Unbound,
            Told::Done(done) => Told::Done(f(done)),
            Told::Refused(refused) => Told::Refused(refused),
            Told::Unreachable(e) => Told::Unreachable(e),
        }
    }
}

/// The Gate's registration of a handshake, before the site's function runs.
pub(crate) async fn register(
    env: &Env,
    tag: &str,
    session: &str,
    created_ms: u64,
    expires_ms: u64,
    route: &str,
) -> Told<Registered, Refused> {
    tell(
        env,
        tag,
        &Ask::Register {
            session: session.to_string(),
            created_ms,
            expires_ms,
            route: route.to_string(),
        },
    )
    .await
}

/// A room's question before it accepts a connection. Answers the number the use was given, with the record's
/// lifetime; `None` from a record of before 2026-12-14, which gives none (asked with `Use` after it answered 400 to
/// `Enter`).
pub(crate) async fn use_registration(
    env: &Env,
    tag: &str,
    number: u64,
    room: RoomRef,
) -> Told<Option<Entered>, Refused> {
    match call(
        env,
        tag,
        &Ask::Enter {
            number,
            room: room.clone(),
        },
    )
    .await
    {
        Called::Told(told) => told.map(Some),
        Called::Unread => tell::<(), Refused>(env, tag, &Ask::Use { number, room })
            .await
            .map(|()| None),
    }
}

/// A room: the session's last connection in it closed (`Record::leave`). One try: when it fails, the record keeps
/// the room, and the end of the session tells it as before.
pub(crate) async fn leave(
    env: &Env,
    tag: &str,
    session: &str,
    room: RoomRef,
    seen: Entered,
) -> Told<(), ()> {
    tell(
        env,
        tag,
        &Ask::Leave {
            session: session.to_string(),
            room,
            upto: seen.number,
            lifetime: seen.lifetime,
        },
    )
    .await
}

/// The closing of a user's connections in one room (`RoomCall::disconnect_member`).
pub(crate) async fn disconnect(
    env: &Env,
    user_id: &str,
    operation: &str,
    room: RoomRef,
) -> Told<Closing, OperationRefused> {
    tell_closing(
        env,
        &crate::user_tag(user_id),
        &Ask::Disconnect {
            operation: operation.to_string(),
            room,
        },
        "the closing of a user's connections in a room",
    )
    .await
}

type Hooked<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// The end of a session, told to the record of its user: the state of the closing of its connections, and the value
/// that goes on with it. `id` is the session ID; the record is given the name made from it ([`crate::session_ref`]).
///
/// `unseen`: the session store did not show a session for the cookie. `signed`: `expires_ms` is the expiry the
/// cookie carried under the site's MAC. `Err`: the record holds as many ends of such sessions as it keeps, and did
/// not record this one.
pub(crate) fn session_ended<'a>(
    env: &'a Env,
    tag: &'a str,
    id: &'a str,
    expires_ms: u64,
    unseen: bool,
    signed: bool,
) -> Hooked<'a, (std::result::Result<Closing, EndRefused>, String)> {
    Box::pin(async move {
        let session = crate::session_ref(id);
        let value = retry_value(tag, &session, expires_ms, unseen);
        (
            end(env, tag, session, expires_ms, unseen, signed).await,
            value,
        )
    })
}

/// The value that goes on with the closing of an ended session's connections (`SessionDisconnect`): `v1`, the user
/// tag, the session's name and its expiry, with dots between. A fifth part `u` says that the session store did not
/// show the session: a retry is then counted as such too. A site can keep the value (in a queue) across a deploy,
/// so its form is fixed like the messages' ([`Ask`]).
///
/// Both shapes remain readable. A retry uses the record's own expiry for known sessions.
/// Unknown sessions always count against the limit, regardless of the stored flag.
fn retry_value(tag: &str, session: &str, expires_ms: u64, unseen: bool) -> String {
    format!(
        "v1.{tag}.{session}.{expires_ms}{}",
        if unseen { ".u" } else { "" }
    )
}

/// The parts of a [`retry_value`]: the user tag, the session's name, its expiry, and whether the session store did
/// not show the session. `None`: not such a value.
fn retry_parts(value: &str) -> Option<(&str, &str, u64, bool)> {
    let mut parts = value.split('.');
    let (Some("v1"), Some(tag), Some(session), Some(expires_ms), unseen, None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    if !crate::valid_session_id(tag)
        || !crate::valid_session_id(session)
        || !matches!(unseen, None | Some("u"))
    {
        return None;
    }
    Some((tag, session, expires_ms.parse().ok()?, unseen.is_some()))
}

async fn end(
    env: &Env,
    tag: &str,
    session: String,
    expires_ms: u64,
    unseen: bool,
    signed: bool,
) -> std::result::Result<Closing, EndRefused> {
    Ok(
        match tell_closing::<Closing, EndRefused>(
            env,
            tag,
            &Ask::End(SessionEnd {
                session,
                expires_ms,
                unseen,
                signed,
            }),
            "the end of a session",
        )
        .await
        {
            Told::Done(closing) => closing,
            Told::Refused(refused) => return Err(refused),
            // A Worker without the binding reaches no record: a room can hold a connection all the same (the classes
            // stay where a deploy does not delete them). What ends it is then the room's own check, where a version
            // with the routes runs the room
            Told::Unbound => {
                console_error!("session: this Worker has no binding to the record of the user's WebSocket connections, so the end of the session is not recorded: a connection of it stays until its room checks the session store itself, or the session's expiry");
                Closing::Unrecorded
            }
            Told::Unreachable(e) => {
                console_error!(
                "session: the record of the user's WebSocket connections did not answer to the end of a session in {TELL_TRIES} tries ({e}). The session is ended. Whether the record has it is not known, and it is not guaranteed that anything tries again: until the site's retry_session_disconnect (with the value of end_with_disconnect) reaches the record, a connection of the session is closed only by its room's own check of the session store, before the room next sends to it"
            );
                Closing::Unrecorded
            }
        },
    )
}

/// Goes on with the closing of an ended session's connections, from the value [`session_ended`] gave. `None`: not
/// such a value.
pub(crate) fn session_retry<'a>(env: &'a Env, value: &'a str) -> Hooked<'a, Option<Closing>> {
    Box::pin(async move {
        let (tag, session, expires_ms, _) = retry_parts(value)?;
        let until = expires_ms.min(crate::unseen_end_until_ms(runtime::now_ms()));
        Some(
            match end(env, tag, session.to_string(), until, true, false).await {
                Ok(closing) => closing,
                // The record has not got the end and has no room for it now: the answer of before stands
                Err(EndRefused::Full) => {
                    console_warn!("session: the record of the user's WebSocket connections keeps no further end of a session the session store did not show ({} are kept): the end is still not recorded", crate::registry::UNSEEN_ENDS_MAX);
                    Closing::Unrecorded
                }
            },
        )
    })
}

/// A revocation of a user's sessions, told to the user's record under an operation ID (one is made when the caller
/// has none): the user's latest time of revocation and the state of the closing.
///
/// The record writes the time to the session store within the call, and the answer says what became of that write.
pub(crate) fn user_revoked<'a>(
    env: &'a Env,
    user_id: &'a str,
    operation: Option<&'a str>,
    at_ms: u64,
) -> Hooked<'a, Told<RevokedAt, OperationRefused>> {
    Box::pin(async move {
        let automatic = operation.is_none();
        let operation = match operation {
            Some(operation) => operation.to_string(),
            None => match OperationId::generate() {
                Ok(operation) => operation.0,
                Err(e) => return Told::Unreachable(e.to_string()),
            },
        };
        tell_closing::<RevokedAt, OperationRefused>(
            env,
            &crate::user_tag(user_id),
            &Ask::Revoke {
                operation,
                at_ms,
                store: true,
                automatic,
            },
            "a revocation",
        )
        .await
    })
}

/// For Hermet's own tests: a revocation told to the record as a Gate of 0.11.0 tells it, which does not ask the
/// record to write the session store (it writes the marker itself after the answer).
#[cfg(feature = "test-faults")]
pub(crate) async fn test_user_revoked_as_before(
    env: &Env,
    user_id: &str,
    at_ms: u64,
) -> Told<RevokedAt, OperationRefused> {
    let operation = match OperationId::generate() {
        Ok(operation) => operation.0,
        Err(e) => return Told::Unreachable(e.to_string()),
    };
    tell_closing::<RevokedAt, OperationRefused>(
        env,
        &crate::user_tag(user_id),
        &Ask::Revoke {
            operation,
            at_ms,
            store: false,
            automatic: false,
        },
        "a revocation",
    )
    .await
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
/// session ID. Keep this value on the server. Only retry values from your own trusted storage.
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

/// One at a time: who holds the turn goes on, and the others wait until it is given back. For the writes to the
/// session store, which an object's own order does not cover: while an object waits for KV (I/O outside its
/// storage), it takes other calls.
#[derive(Default)]
struct Turn {
    taken: Cell<bool>,
    waiting: RefCell<Vec<Waker>>,
}

/// The turn, held: given back when this is dropped (also when the call that held it is dropped before its end).
struct TurnHeld<'a>(&'a Turn);

impl Turn {
    async fn take(&self) -> (TurnHeld<'_>, bool) {
        let mut waited = false;
        std::future::poll_fn(|cx| {
            if self.taken.replace(true) {
                waited = true;
                self.waiting.borrow_mut().push(cx.waker().clone());
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await;
        (TurnHeld(self), waited)
    }
}

impl Drop for TurnHeld<'_> {
    fn drop(&mut self) {
        self.0.taken.set(false);
        for waiting in self.0.waiting.take() {
            waiting.wake();
        }
    }
}

/// Outcome of the KV marker write I/O branch, merged into the record in one post-I/O save alongside room notices.
enum StoreOutcome {
    /// Storage already holds a timestamp covering this request (or nothing pending): no KV change to persist.
    AlreadyPersisted,
    /// KV holds at least this revocation timestamp (either just written or already confirmed in memory).
    Written(u64),
    /// KV write failed (rate-limited or other error); `seen` is the failure count read when the try began.
    Failed {
        seen: u32,
        by_alarm: bool,
        status: Stored,
    },
}

/// A notice can take longer than the delay before a repair. An earlier KV result
/// must not satisfy that repair or cancel its retry, even for the same timestamp.
#[derive(Default)]
struct StoreProgress {
    generation: Cell<u64>,
    stored_ms: Cell<Option<u64>>,
}

impl StoreProgress {
    fn begin_repair(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.stored_ms.set(None);
    }

    fn remember(&self, generation: u64, at_ms: u64) {
        if generation == self.generation.get() {
            self.stored_ms
                .set(Some(self.stored_ms.get().map_or(at_ms, |s| s.max(at_ms))));
        }
    }

    fn apply(
        &self,
        generation: u64,
        outcome: &StoreOutcome,
        record: &mut Record,
        now: u64,
        variation: f64,
    ) {
        if generation != self.generation.get() {
            return;
        }
        match outcome {
            StoreOutcome::Written(at_ms) => record.stored(*at_ms),
            StoreOutcome::Failed { seen, by_alarm, .. } => {
                record.not_stored(*seen, *by_alarm, now, variation)
            }
            StoreOutcome::AlreadyPersisted => {}
        }
    }
}

/// What the class `HermetWebSocketRegistry` does: one object is the record of one user's connections and of the
/// user's revocations.
#[doc(hidden)]
pub struct WebSocketRegistryObject {
    state: State,
    env: Env,
    /// The site's manifest: it names the session store (`Sessions::kv`)
    app: fn() -> std::rc::Rc<crate::App>,
    /// The turn of the one write to the session store that is under way
    storing: Turn,
    progress: StoreProgress,
    /// [`WebSocketRegistryObject::no_rooms`], read from the manifest once
    no_rooms: std::cell::OnceCell<bool>,
    /// Whether the record as last read had something its alarm was to try ([`Record::next_alarm_ms`]): the alarm
    /// set then was for that work. Every save follows a read with nothing waited for in between
    work_at_load: std::cell::Cell<bool>,
    /// The record's text as this object last read or wrote it; `None` when nothing is stored, or when a write did
    /// not end and what is stored is not known. A save whose text is the same writes nothing
    stored: RefCell<Option<String>>,
    /// For Hermet's own tests: the kind of fault and how many more calls it holds for (`Ask::TestFault`)
    #[cfg(feature = "test-faults")]
    fault: RefCell<(String, u32)>,
    /// For Hermet's own tests: the same for the writes to the session store (`store-fail`, `store-limit`,
    /// `store-slow-<ms>`)
    #[cfg(feature = "test-faults")]
    store_fault: RefCell<(String, u32)>,
    /// For Hermet's own tests: the object answers as one of a version built without the rooms' class
    /// (`without-rooms:1`, and `without-rooms:0` ends it), beside rooms that run: the two versions of a deploy
    /// that adds WebSocket routes to a site that had the record alone
    #[cfg(feature = "test-faults")]
    as_without_rooms: std::cell::Cell<bool>,
    /// For Hermet's own tests: the record answers a room's `Leave` and keeps the room, as a record of before does
    /// (`ignore-leave:1`). A test that stops hermet dev uses it: the stop closes the connections, and their rooms would
    /// otherwise be taken out, where a deploy cuts them without the rooms hearing of it
    #[cfg(feature = "test-faults")]
    ignore_leave: std::cell::Cell<bool>,
    /// For Hermet's own tests: the calls answered, the writes of the record, the writes of the alarm, the runs of
    /// the alarm, the saves (written or not), the notices carried to rooms (each try), and the loads of the record
    /// since the counts were last asked for (`counts`)
    #[cfg(feature = "test-faults")]
    counts: std::cell::Cell<[u32; 7]>,
}

impl WebSocketRegistryObject {
    pub fn new(state: State, env: Env, app: fn() -> std::rc::Rc<crate::App>) -> Self {
        WebSocketRegistryObject {
            state,
            env,
            app,
            no_rooms: Default::default(),
            work_at_load: Default::default(),
            stored: Default::default(),
            storing: Turn::default(),
            progress: StoreProgress::default(),
            #[cfg(feature = "test-faults")]
            fault: Default::default(),
            #[cfg(feature = "test-faults")]
            store_fault: Default::default(),
            #[cfg(feature = "test-faults")]
            as_without_rooms: Default::default(),
            #[cfg(feature = "test-faults")]
            ignore_leave: Default::default(),
            #[cfg(feature = "test-faults")]
            counts: Default::default(),
        }
    }

    /// For Hermet's own tests: one more of what `counts` answers (0: a call, 1: a write of the record, 2: a write of
    /// the alarm, 3: a run of the alarm, 4: a save of a record that holds something, written or not, 5: a notice
    /// carried to a room, 6: a load of the record). Nothing in a build without the feature.
    #[allow(unused_variables)]
    fn count(&self, what: usize) {
        #[cfg(feature = "test-faults")]
        {
            let mut counts = self.counts.get();
            counts[what] += 1;
            self.counts.set(counts);
        }
    }

    /// Whether this version of the Worker is built without the rooms' class: a mode that keeps the record alone
    /// (`Worker::revocation_record`, also beside `WebSockets::DeleteData`). Cloudflare takes such a Worker only
    /// when the rooms' class is not there, deleted with its objects or never created ([`Record::rooms_deleted`]).
    /// It is what the build says, and not whether a binding is found: a binding that is merely missing confirms
    /// nothing.
    fn no_rooms(&self) -> bool {
        #[cfg(feature = "test-faults")]
        if self.as_without_rooms.get() {
            return true;
        }
        *self.no_rooms.get_or_init(|| {
            (self.app)()
                .core
                .websocket_hooks
                .is_some_and(|hooks| !hooks.rooms)
        })
    }

    /// The user tag this record is named with.
    fn tag(&self) -> Option<String> {
        self.state
            .id()
            .name()?
            .strip_prefix("v1:")
            .map(str::to_string)
    }

    async fn read_text(&self) -> Result<Option<String>> {
        let storage = self.state.storage();
        let Some(header) = storage.get::<String>(RECORD_KEY).await? else {
            return Ok(None);
        };
        let n = part_count(&header)?;
        if n == 0 {
            return Ok(Some(header));
        }
        let mut keys = vec![RECORD_KEY.to_string()];
        keys.extend((0..n).map(part_key));
        let values = storage.get_multiple(keys.clone()).await?;
        if values.get(&RECORD_KEY.into()).as_string().as_deref() != Some(&header) {
            return Err(failed("registry changed while reading its parts"));
        }
        let mut text = String::new();
        for key in &keys[1..] {
            let part = values
                .get(&key.as_str().into())
                .as_string()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| failed("missing registry part"))?;
            text.push_str(&part);
        }
        Ok(Some(text))
    }

    async fn load(&self) -> Result<Record> {
        self.count(6);
        let text = self.read_text().await?;
        let record: Record = match &text {
            Some(text) => serde_json::from_str(text).map_err(|e| {
                Error::RustError(format!(
                    "the record of a user's WebSocket connections cannot be read: {e}"
                ))
            })?,
            None => Record::default(),
        };
        self.work_at_load.set(record.next_alarm_ms().is_some());
        *self.stored.borrow_mut() = text;
        Ok(record)
    }

    /// Writes the record without what no later call needs, and sees that an alarm is set by the time of its next piece
    /// of work: a notice to try again, or the time from which the record holds nothing. An empty record leaves nothing stored.
    ///
    /// The record is not written when its text is what this object last read or wrote: a call that changes nothing
    /// (the same logout again, a retry that finds the notice still due at the same time) costs no row. The alarm
    /// is looked at all the same.
    ///
    /// The alarm is not written by every save (setting an alarm is billed as a write). It is written when none is
    /// set; when the one set is later than that time; and when the one set is earlier and was set for work the
    /// record had when it was read (a notice that has been confirmed since, a try that moved on): that alarm would
    /// run within seconds and find nothing due, which costs more than moving it. An alarm that is earlier and was
    /// set for the time the record holds nothing stays: most saves of a record that has one want a time that is
    /// the same or later (another connection registered, a session that ends later). It does no harm when it
    /// runs: it finds nothing due, saves, and that save sets the time, since a running alarm is no longer set.
    async fn save(&self, record: &mut Record, now: u64) -> Result<()> {
        self.save_inner(record, now, false).await
    }

    async fn save_inner(&self, record: &mut Record, now: u64, admission: bool) -> Result<()> {
        let marker_ms = crate::marker_ttl_secs() * 1000;
        record.prune(now, marker_ms);
        let storage = self.state.storage();
        if record.is_empty() {
            // Not known until both have ended: a later save writes again
            *self.stored.borrow_mut() = None;
            storage.delete_alarm().await?;
            return storage.delete_all().await;
        }
        let text = serde_json::to_string(record).map_err(failed)?;
        self.count(4);
        if self.stored.borrow().as_deref() != Some(text.as_str()) {
            let rows = storage_rows(&text, self.stored.borrow().as_deref(), admission)?;
            *self.stored.borrow_mut() = None;
            if rows.len() == 1 {
                storage.put(RECORD_KEY, &text).await?;
            } else {
                use worker::js_sys::{Object, Reflect};
                let values = Object::new();
                for (key, value) in rows {
                    if !Reflect::set(&values, &key.as_str().into(), &value.as_ref().into())? {
                        return Err(failed("cannot prepare registry write"));
                    }
                }
                storage.put_multiple_raw(values).await?;
            }
            self.count(1);
            *self.stored.borrow_mut() = Some(text);
        }
        let at = record
            .next_alarm_ms()
            .unwrap_or_else(|| record.empty_at_ms(marker_ms))
            .max(now + 1);
        let stale_work = self.work_at_load.get();
        if storage
            .get_alarm()
            .await?
            .is_none_or(|set| set as u64 > at || ((set as u64) < at && stale_work))
        {
            storage.set_alarm(alarm_at(at)).await?;
            self.count(2);
        }
        Ok(())
    }

    /// One write of a time of revocation to the session store: the marker the Gate reads with every session.
    async fn put_marker(&self, tag: &str, at_ms: u64) -> std::result::Result<(), String> {
        #[cfg(feature = "test-faults")]
        {
            let fault = {
                let mut fault = self.store_fault.borrow_mut();
                if fault.1 > 0 {
                    fault.1 -= 1;
                    fault.0.clone()
                } else {
                    String::new()
                }
            };
            if let Some(ms) = fault
                .strip_prefix("store-slow-")
                .and_then(|ms| ms.parse::<u64>().ok())
            {
                worker::Delay::from(Duration::from_millis(ms)).await;
            }
            match fault.as_str() {
                "store-fail" => return Err("test fault: the session store is not written".into()),
                "store-limit" => {
                    return Err("test fault: KV PUT failed: 429 Too Many Requests".into())
                }
                _ => {}
            }
        }
        let binding = (self.app)().core.sessions.as_ref().map(|sessions| sessions.kv).ok_or("the manifest declares no sessions (App::sessions), so there is no session store to write")?;
        let kv = self.env.kv(binding).map_err(|e| e.to_string())?;
        kv.put(&crate::revoked_key(tag), at_ms.to_string())
            .map_err(|e| e.to_string())?
            .expiration_ttl(crate::marker_ttl_secs())
            .execute()
            .await
            .map_err(|e| e.to_string())
    }

    /// Writes the user's latest time of revocation to the session store, if it is still to be written, without
    /// saving the record afterwards. `at_least`: a call's own time of revocation; the call has nothing to write when
    /// the store holds a time at or after it. The record's alarm gives `None`.
    ///
    /// **One write at a time.** A write waits for the one before it to end, then reads the record again and writes
    /// the latest time it finds there. So of two writes of this object, the later one begins after the earlier one
    /// has ended and never carries an earlier time: the order in which KV receives them is the order of the times.
    /// The turn is dropped right after `put_marker` ends so slow room notices never block a later KV write.
    async fn store_io(
        &self,
        generation: u64,
        tag: &str,
        initial: Option<(u64, u32)>,
        at_least: Option<u64>,
    ) -> Result<StoreOutcome> {
        let (turn, waited) = self.storing.take().await;
        let (at_ms, seen) = if waited {
            let current = self.load().await?;
            if at_least.is_some_and(|at| current.has_stored(at)) {
                drop(turn);
                return Ok(StoreOutcome::AlreadyPersisted);
            }
            let Some(storing) = current.storing() else {
                drop(turn);
                return Ok(StoreOutcome::AlreadyPersisted);
            };
            storing
        } else {
            let Some(storing) = initial else {
                drop(turn);
                return Ok(StoreOutcome::AlreadyPersisted);
            };
            storing
        };
        if let Some(mem_stored) = self.progress.stored_ms.get() {
            if at_least.map_or(mem_stored >= at_ms, |at| mem_stored >= at) {
                drop(turn);
                return Ok(StoreOutcome::Written(mem_stored));
            }
        }
        let written = self.put_marker(tag, at_ms).await;
        if written.is_ok() {
            self.progress.remember(generation, at_ms);
        }
        // Release the KV turn immediately so slow room notices cannot block subsequent KV writes.
        drop(turn);
        match written {
            Ok(()) => Ok(StoreOutcome::Written(at_ms)),
            Err(e) => {
                let status = if crate::names_status_429(&e) {
                    console_warn!("record: the session store did not take the user's time of revocation for its rate (one write a second to a key): {e}. The record writes it again");
                    Stored::Limited
                } else {
                    console_error!("record: the user's time of revocation could not be written to the session store ({e}). Until it is, the user's sessions from before it are accepted where the Gate reads the store. The record writes it again");
                    Stored::Failed
                };
                Ok(StoreOutcome::Failed {
                    seen,
                    by_alarm: at_least.is_none(),
                    status,
                })
            }
        }
    }

    /// Carries one notice to its room. `true`: the room confirmed.
    async fn notify(&self, tag: &str, notice: &Notice) -> bool {
        self.count(5);
        let call = async {
            let rooms = namespace(&self.env, WEBSOCKET_ROOM_BINDING).ok_or_else(|| {
                Error::RustError("this version has no binding to the rooms".into())
            })?;
            let name = crate::websocket_object_name(&notice.room.route, &notice.room.room)
                .map_err(failed)?;
            let body = serde_json::to_string(&RoomNotice {
                user: tag.to_string(),
                notice: notice.clone(),
            })
            .map_err(failed)?;
            let answer = rooms
                .get_by_name(&name)?
                .fetch_with_request(post(&format!("{ROOM_ORIGIN}/close"), &body)?)
                .await?;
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

    /// Carries notices to their rooms side by side, without reading or saving the record.
    async fn carry_io(&self, tag: &str, notices: &[Notice]) -> Vec<bool> {
        all(notices
            .iter()
            .map(|notice| Box::pin(self.notify(tag, notice)) as Hooked<'_, bool>)
            .collect())
        .await
    }

    /// Runs the session store write and/or room notices concurrently when both are needed, then reloads and saves
    /// the record once with both outcomes merged. Does no post-I/O load or save when neither branch has changes to
    /// persist.
    async fn store_and_carry(
        &self,
        tag: &str,
        record: &mut Record,
        do_store: bool,
        at_least: Option<u64>,
        notices: Vec<Notice>,
    ) -> Result<Option<Stored>> {
        if !do_store && notices.is_empty() {
            return Ok(None);
        }
        let generation = self.progress.generation.get();
        let initial_storing = if do_store { record.storing() } else { None };
        // How often each notice was tried when this try begins: a try that fails counts once, also when another
        // carries the same notice at the same time (a call of the site's and the alarm)
        let seen_notices: Vec<u32> = notices
            .iter()
            .map(|notice| record.attempts(notice.closing).unwrap_or(0))
            .collect();
        let (store_outcome, confirmed) = match (do_store, notices.is_empty()) {
            (true, false) => {
                let (store_res, confirmed) = futures_util::future::join(
                    self.store_io(generation, tag, initial_storing, at_least),
                    self.carry_io(tag, &notices),
                )
                .await;
                (Some(store_res?), confirmed)
            }
            (true, true) => (
                Some(
                    self.store_io(generation, tag, initial_storing, at_least)
                        .await?,
                ),
                Vec::new(),
            ),
            (false, false) => (None, self.carry_io(tag, &notices).await),
            (false, true) => unreachable!(),
        };
        let persist_store = !matches!(store_outcome, None | Some(StoreOutcome::AlreadyPersisted));
        let persist_notices = !notices.is_empty();
        if persist_store || persist_notices {
            // Other calls can reach the record while KV or rooms are waited for: read once and merge both outcomes
            let now = runtime::now_ms();
            let variation = runtime::random_16().map_or(0.5, |random| random[0] as f64 / 255.0);
            *record = self.load().await?;
            if let Some(outcome) = &store_outcome {
                self.progress
                    .apply(generation, outcome, record, now, variation);
            }
            for ((notice, confirmed), seen) in notices.iter().zip(confirmed).zip(seen_notices) {
                if confirmed {
                    record.confirmed(notice.closing);
                } else {
                    record.not_confirmed(notice.closing, seen, now, variation);
                }
            }
            self.save(record, now).await?;
        }
        Ok(store_outcome.map(|outcome| match outcome {
            StoreOutcome::AlreadyPersisted | StoreOutcome::Written(_) => Stored::Stored,
            StoreOutcome::Failed { status, .. } => status,
        }))
    }

    /// Carries notices to their rooms, side by side, and writes into the record which of them were confirmed. Other
    /// calls can reach the record while the rooms are asked, so the record is read again before it is changed.
    async fn carry(&self, tag: &str, record: &mut Record, notices: Vec<Notice>) -> Result<()> {
        self.store_and_carry(tag, record, false, None, notices)
            .await?;
        Ok(())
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
        #[cfg(feature = "test-faults")]
        let lose_answer = {
            if let Ask::TestFault { fault } = &ask {
                let (kind, times) = fault.split_once(':').unwrap_or((fault.as_str(), "0"));
                if kind == "without-rooms" {
                    self.as_without_rooms.set(times != "0");
                    return Response::ok(
                        serde_json::to_string(&Answer::<(), ()>::Done(())).map_err(failed)?,
                    );
                }
                if kind == "ignore-leave" {
                    self.ignore_leave.set(times != "0");
                    return Response::ok(
                        serde_json::to_string(&Answer::<(), ()>::Done(())).map_err(failed)?,
                    );
                }
                if kind == "counts" {
                    let [calls, record_writes, alarm_writes, alarm_runs, saves, notices, loads] =
                        self.counts.take();
                    let stored_bytes = self.read_text().await?.map_or(0, |text| text.len());
                    let counts = format!("{{\"calls\":{calls},\"loads\":{loads},\"saves\":{saves},\"record_writes\":{record_writes},\"alarm_writes\":{alarm_writes},\"alarm_runs\":{alarm_runs},\"notices\":{notices},\"stored_bytes\":{stored_bytes}}}");
                    return Response::ok(
                        serde_json::to_string(&Answer::<String, ()>::Done(counts))
                            .map_err(failed)?,
                    );
                }
                let which = if kind.starts_with("store-") {
                    &self.store_fault
                } else {
                    &self.fault
                };
                *which.borrow_mut() = (kind.to_string(), times.parse().unwrap_or(0));
                return Response::ok(
                    serde_json::to_string(&Answer::<(), ()>::Done(())).map_err(failed)?,
                );
            }
            let mut fault = self.fault.borrow_mut();
            if fault.1 > 0
                && matches!(
                    ask,
                    Ask::End { .. } | Ask::Revoke { .. } | Ask::Disconnect { .. }
                )
            {
                fault.1 -= 1;
                if fault.0 == "fail" {
                    return Response::error("test fault: the record does not answer", 500);
                }
                fault.0 == "lose-answer"
            } else {
                false
            }
        };
        self.count(0);
        let answer = self.answer(&tag, ask).await;
        #[cfg(feature = "test-faults")]
        if lose_answer {
            answer?;
            return Response::error("test fault: the record's answer is lost", 500);
        }
        answer
    }

    /// Carries out one call and answers it.
    async fn answer(&self, tag: &str, ask: Ask) -> Result<Response> {
        // A version built without the rooms' class sends neither of the two calls that open a connection (it has no
        // WebSocket route). One that arrives is another version's, of a deploy that adds the routes or takes them
        // out, and this version cannot keep a connection for it: it has no room to tell when the session ends,
        // and it drops what the record holds of rooms. So it takes no registration, the handshake fails (503),
        // and the member connects again once the user's record runs the version with the rooms. Nothing is read,
        // dropped or written for such a call
        if self.no_rooms()
            && matches!(
                ask,
                Ask::Register { .. } | Ask::Use { .. } | Ask::Enter { .. }
            )
        {
            console_warn!("WebSocket record: a call that opens a connection came to a version built without the rooms' class; 503");
            return Response::error("Service Unavailable", 503);
        }
        let now = runtime::now_ms();
        let mut record = self.load().await?;
        record.owner_tag = Some(tag.to_owned());
        if let Ask::Revoke {
            operation,
            automatic: false,
            ..
        }
        | Ask::Disconnect { operation, .. } = &ask
        {
            if !record.accepts_operation(operation, now) {
                return Response::error("Operation history is full", 503);
            }
        }
        // A Worker that keeps the record without the rooms: what the record kept of rooms is dropped before the
        // call is carried out, so that it finds no room to tell
        if self.no_rooms() {
            record.rooms_deleted();
        }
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
            Ask::Register {
                session,
                created_ms,
                expires_ms,
                route,
            } => {
                let registered = record.register(now, &session, created_ms, expires_ms, &route);
                self.save_inner(&mut record, now, true).await?;
                answer(of(registered))
            }
            Ask::Use { number, room } => {
                let used = record
                    .use_registration(now, number, &room, fresh_lifetime(now))
                    .map(|_| ());
                self.save_inner(&mut record, now, true).await?;
                answer(of(used))
            }
            Ask::Enter { number, room } => {
                let used = record.use_registration(now, number, &room, fresh_lifetime(now));
                self.save_inner(&mut record, now, true).await?;
                answer(of(used))
            }
            Ask::Leave {
                session,
                room,
                upto,
                lifetime,
            } => {
                #[cfg(feature = "test-faults")]
                if self.ignore_leave.get() {
                    return answer(Answer::<(), ()>::Done(()));
                }
                // A room the record keeps is not a write
                if record.leave(&session, &room, upto, lifetime) {
                    self.save(&mut record, now).await?;
                }
                answer(Answer::<(), ()>::Done(()))
            }
            Ask::End(SessionEnd {
                session,
                expires_ms,
                unseen,
                signed,
            }) => {
                // A known session must still be allowed to close. Unseen ends
                // have their own independent bound, including for retries.
                let admission = !unseen && !record.knows_session(&session);
                let fixed = if unseen {
                    match record.end_unseen_session(now, &session, expires_ms, signed) {
                        Ok(fixed) => fixed,
                        // Nothing was changed, and nothing is written
                        Err(refused) => return answer(Answer::<Closing, _>::Refused(refused)),
                    }
                } else {
                    record.end_session(now, &session, expires_ms)
                };
                // Saved before a room hears of it: an object's write is durable before anything leaves the object
                self.save_inner(&mut record, now, admission).await?;
                self.carry(tag, &mut record, fixed.notices).await?;
                answer(Answer::<Closing, EndRefused>::Done(
                    record.session_closing(&session).state,
                ))
            }
            Ask::Revoke {
                operation,
                at_ms,
                store,
                automatic,
            } => {
                let result = if automatic {
                    record.revoke_automatic(now, &operation, at_ms)
                } else {
                    record.revoke(now, &operation, at_ms)
                };
                let revoked = match result {
                    Err(refused) => return answer(Answer::<RevokedAt, _>::Refused(refused)),
                    Ok(revoked) => revoked,
                };
                // The time is to be in the session store. For a Gate that asks, the record writes it now, and
                // the alarm is set for the case that this call does not get to the end of the write. A Gate of
                // before writes the store itself after this answer, outside the record's order: the record
                // writes the latest time once more later, which puts it back if that write came after a later
                // one. That write is kept apart from the record's own: one the store takes meanwhile does not
                // end it
                let to_write = if store {
                    record.to_store(revoked.at_ms, now + STORE_RETRY_FIRST_MS)
                } else {
                    record.repair_from(now + STORE_AFTER_GATE_MS);
                    false
                };
                self.save(&mut record, now).await?;
                let stored = self
                    .store_and_carry(
                        tag,
                        &mut record,
                        to_write,
                        Some(revoked.at_ms),
                        revoked.fixed.notices,
                    )
                    .await?;
                let stored = match (store, to_write) {
                    (false, _) => None,
                    (true, false) => Some(Stored::Stored),
                    (true, true) => stored,
                };
                let closing = record.revocation_closing(&operation, revoked.at_ms);
                answer(Answer::<_, OperationRefused>::Done(RevokedAt {
                    latest_ms: revoked.latest_ms,
                    closing,
                    store: stored,
                }))
            }
            Ask::Disconnect { operation, room } => {
                match record.disconnect(now, &operation, &room) {
                    Err(refused) => answer(Answer::<Closing, _>::Refused(refused)),
                    Ok(fixed) => {
                        self.save(&mut record, now).await?;
                        self.carry(tag, &mut record, fixed.notices).await?;
                        answer(Answer::<_, OperationRefused>::Done(
                            record.operation_closing(&operation),
                        ))
                    }
                }
            }
            #[cfg(feature = "test-faults")]
            Ask::TestFault { .. } => Response::error("Bad Request", 400),
        }
    }

    /// The record's alarm: writes the user's time of revocation to the session store when a write of it is still
    /// to be done, tries the notices of an ended session again that their rooms have not confirmed, and drops what
    /// the record no longer needs. It closes nothing itself.
    pub async fn alarm(&self) -> Result<Response> {
        self.count(3);
        let now = runtime::now_ms();
        let mut record = self.load().await?;
        let Some(tag) = self.tag().or_else(|| record.owner_tag.clone()) else {
            if record.is_empty() {
                return Response::empty();
            }
            console_error!("WebSocket registry alarm could not resolve the record owner");
            return Err(Error::RustError("missing WebSocket registry owner".into()));
        };
        if self.no_rooms() {
            record.rooms_deleted();
        }
        let due = record.due(now);
        // The write after an older Gate's own, when its time has come: it writes the latest time whatever the
        // record wrote before
        if record.begin_repair(now) {
            self.progress.begin_repair();
        }
        let store = record.store_due(now);
        self.save(&mut record, now).await?;
        self.store_and_carry(&tag, &mut record, store, None, due)
            .await?;
        Response::empty()
    }
}

/// The lifetime a record takes at its first numbered use (`Record::use_registration`): random, and the time when
/// no random number can be had (two records of one user are not made in the same millisecond).
fn fresh_lifetime(now_ms: u64) -> u64 {
    runtime::random_16().map_or(now_ms, |random| {
        u64::from_le_bytes(random[..8].try_into().unwrap_or_default())
    })
}

/// A time of an object's alarm (Unix milliseconds).
pub(crate) fn alarm_at(ms: u64) -> worker::durable::ScheduledTime {
    worker::durable::ScheduledTime::new(worker::js_sys::Date::new(
        &worker::wasm_bindgen::JsValue::from_f64(ms as f64),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delayed_completion_cannot_cancel_a_repair_retry() {
        let progress = StoreProgress::default();
        let mut record = Record::default();
        let now = 1_800_000_000_000;
        record.revoke(now, &uuid_v7(now, &[1; 10]), now).unwrap();
        record.repair_from(now + STORE_AFTER_GATE_MS);
        let old = progress.generation.get();
        progress.remember(old, now);
        let repair = now + STORE_AFTER_GATE_MS;
        assert!(record.begin_repair(repair));
        progress.begin_repair();
        record.not_stored(0, true, repair, 0.5);
        // The earlier call finishes waiting for a room after the repair failed.
        progress.remember(old, now);
        progress.apply(old, &StoreOutcome::Written(now), &mut record, repair, 0.5);
        assert_eq!(progress.stored_ms.get(), None);
        assert_eq!(record.storing(), Some((now, 1)));
        progress.apply(
            progress.generation.get(),
            &StoreOutcome::Written(now),
            &mut record,
            repair,
            0.5,
        );
        assert!(record.storing().is_none());
    }

    #[test]
    fn admission_reserves_space_for_existing_sessions_and_revocation() {
        let at_limit = "a".repeat(ADMISSION_BYTES);
        assert_eq!(storage_rows(&at_limit, None, true).unwrap().len(), 1);
        let larger = at_limit + "a";
        assert!(storage_rows(&larger, None, true).is_err());
        assert_eq!(storage_rows(&larger, None, false).unwrap().len(), 1);
    }

    #[test]
    fn large_existing_record_keeps_the_revocation_and_returns_to_one_value() {
        let now = 1_800_000_000_000;
        let mut record = Record::default();
        let reg = record
            .register(now, "s", now, now + 60_000, "chat")
            .unwrap();
        let room = RoomRef {
            route: "chat".into(),
            room: "x".repeat(PART_BYTES),
        };
        record.use_registration(now, reg.number, &room, 1).unwrap();
        let old = serde_json::to_string(&record).unwrap();
        let op = uuid_v7(now, &[1; 10]);
        let revoked = record.revoke(now, &op, now).unwrap();
        assert!(record.to_store(now, now + STORE_RETRY_FIRST_MS));
        record.prune(now, 60_000);
        let text = serde_json::to_string(&record).unwrap();
        let rows = storage_rows(&text, Some(&old), false).unwrap();
        let n = part_count(&rows[0].1).unwrap();
        assert_eq!(n, 2);
        let joined: String = rows[1..=n].iter().map(|(_, s)| s.as_ref()).collect();
        let mut restored: Record = serde_json::from_str(&joined).unwrap();
        assert_eq!(restored.storing(), Some((now, 0)));
        assert_eq!(restored.revoke(now + 1, &op, now + 1).unwrap(), revoked);
        restored.confirmed(revoked.fixed.notices[0].closing);
        let smaller = serde_json::to_string(&restored).unwrap();
        let rows = storage_rows(&smaller, Some(&text), false).unwrap();
        assert_eq!(rows[0].1, smaller);
        assert_eq!(rows.len(), n + 1);
        assert!(rows[1..].iter().all(|(_, s)| s.is_empty()));
    }

    #[test]
    fn registry_parts_preserve_unicode_and_reject_invalid_counts() {
        assert_eq!(part_count("{}").unwrap(), 0);
        assert!(part_count("parts-v1:1").is_err());
        assert!(part_count("parts-v1:33").is_err());
        assert_eq!(part_count("parts-v1:3").unwrap(), 3);
        let text = "x".repeat(PART_BYTES - 1) + "本" + &"a".repeat(PART_BYTES);
        let parts = record_parts(&text).unwrap();
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|p| p.len() <= PART_BYTES));
        assert_eq!(parts.concat(), text);
    }

    #[test]
    fn the_waits_between_the_tries() {
        // After the first failed try and after the second; none after the third
        assert_eq!(tell_wait(1, 10), Some(150));
        assert_eq!(tell_wait(2, 400), Some(600));
        assert_eq!(tell_wait(3, 1_200), None);
        assert_eq!(tell_wait(0, 0), None);
        // A wait that would end at or after the limit is not begun: a second try that failed 2.9 s after the
        // first began is the last
        assert_eq!(tell_wait(2, 2_900), None);
        assert_eq!(tell_wait(2, TELL_WITHIN_MS - 600), None);
        assert_eq!(tell_wait(2, TELL_WITHIN_MS - 601), Some(600));
        assert_eq!(tell_wait(1, TELL_WITHIN_MS - 150), None);
        assert_eq!(tell_wait(1, TELL_WITHIN_MS), None);
    }

    /// The form of what the Gate, the record and the rooms say to each other, as JSON. Two versions run side by
    /// side at a deploy, so this form is fixed (the rule is at `Ask`): a change that fails this test changes what a
    /// version of before reads or writes.
    #[test]
    fn what_the_gate_the_record_and_the_rooms_say_to_each_other() {
        use crate::registry::{Notice, Reason, Refused, Registered};
        // Written as the text, and the text read back and written again is the same text
        fn holds<T: Serialize + DeserializeOwned>(value: &T, text: &str) {
            assert_eq!(serde_json::to_string(value).unwrap(), text);
            assert_eq!(
                serde_json::to_string(&serde_json::from_str::<T>(text).unwrap()).unwrap(),
                text
            );
        }
        let room = || RoomRef {
            route: "chat".into(),
            room: "lobby".into(),
        };

        // The Gate (and a room, for `Use`) to the record
        holds(
            &Ask::Register {
                session: "s".into(),
                created_ms: 1,
                expires_ms: 2,
                route: "chat".into(),
            },
            r#"{"Register":{"session":"s","created_ms":1,"expires_ms":2,"route":"chat"}}"#,
        );
        holds(
            &Ask::Use {
                number: 3,
                room: room(),
            },
            r#"{"Use":{"number":3,"room":{"route":"chat","room":"lobby"}}}"#,
        );
        holds(
            &Ask::Enter {
                number: 3,
                room: room(),
            },
            r#"{"Enter":{"number":3,"room":{"route":"chat","room":"lobby"}}}"#,
        );
        holds(
            &Ask::Leave {
                session: "s".into(),
                room: room(),
                upto: 4,
                lifetime: 9,
            },
            r#"{"Leave":{"session":"s","room":{"route":"chat","room":"lobby"},"upto":4,"lifetime":9}}"#,
        );
        // The end of a session: a session the session store showed, and an ID it did not show
        let end = |unseen, signed| {
            Ask::End(SessionEnd {
                session: "s".into(),
                expires_ms: 2,
                unseen,
                signed,
            })
        };
        const SHOWN: &str = r#"{"End":{"session":"s","expires_ms":2,"only_known":false}}"#;
        const UNSEEN: &str = r#"{"End":{"session":"s","expires_ms":2,"unseen":true}}"#;
        holds(&end(false, false), SHOWN);
        holds(&end(true, false), UNSEEN);
        // ... with the expiry its cookie carried (Issue #322)
        holds(
            &end(true, true),
            r#"{"End":{"session":"s","expires_ms":2,"unseen":true,"signed_expiry":true}}"#,
        );
        // A revocation: as a Gate of before the record wrote the session store says it, and with the request to write
        holds(
            &Ask::Revoke {
                operation: "o".into(),
                at_ms: 4,
                store: false,
                automatic: false,
            },
            r#"{"Revoke":{"operation":"o","at_ms":4}}"#,
        );
        holds(
            &Ask::Revoke {
                operation: "o".into(),
                at_ms: 4,
                store: true,
                automatic: false,
            },
            r#"{"Revoke":{"operation":"o","at_ms":4,"store":true}}"#,
        );
        holds(
            &Ask::Disconnect {
                operation: "o".into(),
                room: room(),
            },
            r#"{"Disconnect":{"operation":"o","room":{"route":"chat","room":"lobby"}}}"#,
        );

        // The record's answers
        holds(
            &Answer::<Registered, Refused>::Done(Registered {
                number: 3,
                deadline_ms: 5,
            }),
            r#"{"Done":{"number":3,"deadline_ms":5}}"#,
        );
        for (refused, text) in [
            (Refused::SessionEnded, r#"{"Refused":"SessionEnded"}"#),
            (Refused::SessionExpired, r#"{"Refused":"SessionExpired"}"#),
            (Refused::Unknown, r#"{"Refused":"Unknown"}"#),
            (Refused::Used, r#"{"Refused":"Used"}"#),
            (Refused::Void, r#"{"Refused":"Void"}"#),
            (Refused::Late, r#"{"Refused":"Late"}"#),
        ] {
            holds(&Answer::<Registered, Refused>::Refused(refused), text);
        }
        holds(&Answer::<(), Refused>::Done(()), r#"{"Done":null}"#);
        holds(
            &Answer::<Entered, Refused>::Done(Entered {
                number: 4,
                lifetime: 9,
            }),
            r#"{"Done":{"number":4,"lifetime":9}}"#,
        );
        holds(&Answer::<(), ()>::Done(()), r#"{"Done":null}"#);
        // The record answers these three states of a closing. `Unrecorded` is the Gate's own answer when the
        // record gave none, and is not sent
        for (closing, text) in [
            (Closing::Complete, r#"{"Done":"Complete"}"#),
            (Closing::Pending, r#"{"Done":"Pending"}"#),
            (
                Closing::ExpiredUnconfirmed,
                r#"{"Done":"ExpiredUnconfirmed"}"#,
            ),
        ] {
            holds(&Answer::<Closing, EndRefused>::Done(closing), text);
            holds(&Answer::<Closing, OperationRefused>::Done(closing), text);
        }
        holds(
            &Answer::<Closing, EndRefused>::Refused(EndRefused::Full),
            r#"{"Refused":"Full"}"#,
        );
        // The answer to a revocation: without the write (to a Gate that did not ask, and from a record of before),
        // and with what became of it
        holds(
            &Answer::<RevokedAt, OperationRefused>::Done(RevokedAt {
                latest_ms: 4,
                closing: Closing::Pending,
                store: None,
            }),
            r#"{"Done":{"latest_ms":4,"closing":"Pending"}}"#,
        );
        for (stored, text) in [
            (Stored::Stored, "Stored"),
            (Stored::Limited, "Limited"),
            (Stored::Failed, "Failed"),
        ] {
            holds(
                &Answer::<RevokedAt, OperationRefused>::Done(RevokedAt {
                    latest_ms: 4,
                    closing: Closing::Complete,
                    store: Some(stored),
                }),
                &format!(r#"{{"Done":{{"latest_ms":4,"closing":"Complete","store":"{text}"}}}}"#),
            );
        }
        for (refused, text) in [
            (OperationRefused::NotAnId, r#"{"Refused":"NotAnId"}"#),
            (OperationRefused::Ahead, r#"{"Refused":"Ahead"}"#),
            (OperationRefused::Expired, r#"{"Refused":"Expired"}"#),
            (OperationRefused::Conflict, r#"{"Refused":"Conflict"}"#),
        ] {
            holds(&Answer::<Closing, OperationRefused>::Refused(refused), text);
            holds(
                &Answer::<RevokedAt, OperationRefused>::Refused(refused),
                text,
            );
        }

        // The record to a room (the room confirms with the status 204)
        let notice = |sessions, reason| RoomNotice {
            user: "t".into(),
            notice: Notice {
                closing: 6,
                room: room(),
                sessions,
                number: 3,
                refuse_until_ms: 7,
                reason,
            },
        };
        holds(
            &notice(Some(vec!["s".to_string()]), Reason::SessionEnded),
            r#"{"user":"t","notice":{"closing":6,"room":{"route":"chat","room":"lobby"},"sessions":["s"],"number":3,"refuse_until_ms":7,"reason":"SessionEnded"}}"#,
        );
        holds(
            &notice(None, Reason::Removed),
            r#"{"user":"t","notice":{"closing":6,"room":{"route":"chat","room":"lobby"},"sessions":null,"number":3,"refuse_until_ms":7,"reason":"Removed"}}"#,
        );

        // What else is read: `only_known: true`, which a Gate of before 2026-12-12 (`main`, no release) wrote for the
        // cookies this Gate writes `unseen: true` for, and `unseen: false`
        for (text, unseen) in [
            (SHOWN, false),
            (UNSEEN, true),
            (
                r#"{"End":{"session":"s","expires_ms":2,"only_known":true}}"#,
                true,
            ),
            (
                r#"{"End":{"session":"s","expires_ms":2,"unseen":false}}"#,
                false,
            ),
        ] {
            let Ok(Ask::End(SessionEnd {
                session,
                expires_ms,
                unseen: read,
                signed,
            })) = serde_json::from_str::<Ask>(text)
            else {
                panic!("{text} is not read as the end of a session");
            };
            assert_eq!(
                (session.as_str(), expires_ms, read, signed),
                ("s", 2, unseen, false),
                "{text}"
            );
        }
        // ... and not a message with neither field, or with both
        assert!(serde_json::from_str::<Ask>(r#"{"End":{"session":"s","expires_ms":2}}"#).is_err());
        assert!(serde_json::from_str::<Ask>(
            r#"{"End":{"session":"s","expires_ms":2,"unseen":true,"only_known":true}}"#
        )
        .is_err());
        assert!(serde_json::from_str::<Ask>(
            r#"{"End":{"session":"s","expires_ms":2,"unseen":false,"only_known":false}}"#
        )
        .is_err());
        // A message of the version before #322 has no `signed_expiry`: read as without it, and the end is kept for as
        // long as a session can last. A record of that version passes the field over (below), so it reads the
        // message of this version the same way
        // A field this version does not know is passed over: what a later version adds does not stop this one
        assert!(matches!(
            serde_json::from_str::<Ask>(
                r#"{"End":{"session":"s","expires_ms":2,"only_known":false,"later":1}}"#
            ),
            Ok(Ask::End(SessionEnd { unseen: false, .. }))
        ));

        // The two versions of a revocation beside each other. A record of before reads the message with the request
        // to write and passes the request over: its answer has no `store`, and the Gate writes the store itself.
        // A Gate of before reads the answer with `store` and passes that over: it writes the store as well
        #[derive(Deserialize)]
        enum AskOfBefore {
            Revoke { operation: String, at_ms: u64 },
        }
        let AskOfBefore::Revoke { operation, at_ms } = serde_json::from_str::<AskOfBefore>(
            r#"{"Revoke":{"operation":"o","at_ms":4,"store":true}}"#,
        )
        .unwrap();
        assert_eq!((operation.as_str(), at_ms), ("o", 4));
        #[derive(Deserialize)]
        struct RevokedAtBefore {
            latest_ms: u64,
            closing: Closing,
        }
        let Answer::<RevokedAtBefore, OperationRefused>::Done(before) = serde_json::from_str(
            r#"{"Done":{"latest_ms":4,"closing":"Complete","store":"Limited"}}"#,
        )
        .unwrap() else {
            panic!("not read as done");
        };
        assert_eq!((before.latest_ms, before.closing), (4, Closing::Complete));

        // The record of before 2026-12-12, by the type `main` had for this message. It reads the end of a session
        // the store showed, and carries it out (`only_known: false`: the end is recorded whether or not the record
        // has seen the session). It does not read the end of an ID the store did not show and answers 400: it would
        // keep nothing of it, so the Gate must not take its answer for the end
        #[derive(Deserialize)]
        enum AskBefore {
            End {
                session: String,
                expires_ms: u64,
                only_known: bool,
            },
        }
        let AskBefore::End {
            session,
            expires_ms,
            only_known,
        } = serde_json::from_str::<AskBefore>(SHOWN).unwrap();
        assert_eq!((session.as_str(), expires_ms, only_known), ("s", 2, false));
        assert!(serde_json::from_str::<AskBefore>(UNSEEN).is_err());
    }

    /// The value that goes on with a closing: a site can keep it across a deploy.
    #[test]
    fn the_retry_value() {
        const TAG: &str = "AAAAAAAAAAAAAAAAAAAAAA";
        const SESSION: &str = "BBBBBBBBBBBBBBBBBBBB-_";
        assert_eq!(
            retry_value(TAG, SESSION, 1_800_000_000_000, false),
            "v1.AAAAAAAAAAAAAAAAAAAAAA.BBBBBBBBBBBBBBBBBBBB-_.1800000000000"
        );
        assert_eq!(
            retry_value(TAG, SESSION, 1_800_000_000_000, true),
            "v1.AAAAAAAAAAAAAAAAAAAAAA.BBBBBBBBBBBBBBBBBBBB-_.1800000000000.u"
        );
        // Four parts are read as a session the session store showed. A Gate of before 2026-12-12 wrote four parts
        // for an ID the store did not show as well: such a value is read the same way, and which it was is not known
        assert_eq!(
            retry_parts("v1.AAAAAAAAAAAAAAAAAAAAAA.BBBBBBBBBBBBBBBBBBBB-_.1800000000000"),
            Some((TAG, SESSION, 1_800_000_000_000, false))
        );
        assert_eq!(
            retry_parts("v1.AAAAAAAAAAAAAAAAAAAAAA.BBBBBBBBBBBBBBBBBBBB-_.1800000000000.u"),
            Some((TAG, SESSION, 1_800_000_000_000, true))
        );
        for not_one in [
            "",
            "v2.AAAAAAAAAAAAAAAAAAAAAA.BBBBBBBBBBBBBBBBBBBB-_.1800000000000",
            "v1.AAAAAAAAAAAAAAAAAAAAAA.BBBBBBBBBBBBBBBBBBBB-_",
            "v1.AAAAAAAAAAAAAAAAAAAAAA.BBBBBBBBBBBBBBBBBBBB-_.soon",
            "v1.short.BBBBBBBBBBBBBBBBBBBB-_.1800000000000",
            "v1.AAAAAAAAAAAAAAAAAAAAAA.BBBBBBBBBBBBBBBBBBBB-_.1800000000000.x",
            "v1.AAAAAAAAAAAAAAAAAAAAAA.BBBBBBBBBBBBBBBBBBBB-_.1800000000000.u.u",
        ] {
            assert_eq!(retry_parts(not_one), None, "{not_one}");
        }
    }

    #[test]
    fn turn_reports_contention_and_wakes_waiters() {
        use std::{
            sync::{
                atomic::{AtomicUsize, Ordering},
                Arc,
            },
            task::{Context, Wake},
        };
        struct CountWaker(AtomicUsize);
        impl Wake for CountWaker {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let woken = Arc::new(CountWaker(AtomicUsize::new(0)));
        let waker = Waker::from(Arc::clone(&woken));
        let mut cx = Context::from_waker(&waker);

        let turn = Turn::default();
        let mut first = Box::pin(turn.take());
        let Poll::Ready((held, waited)) = first.as_mut().poll(&mut cx) else {
            panic!("uncontended turn did not complete immediately");
        };
        assert!(!waited);

        let mut second = Box::pin(turn.take());
        assert!(matches!(second.as_mut().poll(&mut cx), Poll::Pending));
        assert_eq!(woken.0.load(Ordering::SeqCst), 0);

        drop(held);
        assert_eq!(woken.0.load(Ordering::SeqCst), 1);

        let Poll::Ready((held2, waited2)) = second.as_mut().poll(&mut cx) else {
            panic!("contended turn did not complete after release");
        };
        assert!(waited2);
        drop(held2);

        let mut third = Box::pin(turn.take());
        let Poll::Ready((_held3, waited3)) = third.as_mut().poll(&mut cx) else {
            panic!("uncontended turn after release did not complete immediately");
        };
        assert!(!waited3);
    }
}
