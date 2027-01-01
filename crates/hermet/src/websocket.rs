//! The site's WebSocket routes: the Gate's handshake, the rooms, and the two Durable Object classes they run on.
//!
//! A route is named by a typed constant ([`WebSocketRoute`]): its ID and the three types of its messages. The site
//! registers it in the manifest with the function that chooses the room and the room's callbacks
//! ([`websocket_route!`](crate::websocket_route), `App::websocket`). The Gate checks where a handshake comes from, calls the function and
//! passes the connection to the room's object; from then on the object holds the connection. Hermet's code in it
//! accepts the connection, sends and closes, and the site's callbacks receive each message and decide what is sent
//! to whom. A handler sends to a room it names (`Deps::room`).
//!
//! A mode that says a state for the routes in `cloudflare.rs` (`Worker::websockets`) has two classes of Hermet's in
//! its Worker: `HermetWebSocketRoom`, one object per room of a route, and `HermetWebSocketRegistry`, the record of
//! a member's connections (`members.rs`). [`websocket_classes!`](crate::websocket_classes) writes them into the site's
//! code.
//!
//! A connection that comes with a session is a member's: the Gate registers it at the member's record before the
//! site's function runs, and the room asks the record before it accepts it. Nothing is sent to it after its session
//! expires, and the end of its session closes it: the record tells the room, and the room also reads the session
//! store itself before it sends to a connection it has not checked for a minute (`room_check.rs`).

use std::{
    any::TypeId,
    cell::{Cell, OnceCell, RefCell},
    future::Future,
    marker::PhantomData,
    pin::Pin,
    rc::Rc,
};

use serde::{de::DeserializeOwned, Serialize};
use worker::{
    console_error, console_warn, Env, Error, Method, Request, RequestInit, Response, Result, State,
    WebSocket, WebSocketIncomingMessage, WebSocketPair,
};

use crate::{
    context,
    members::{self, RoomNotice, Told, WEBSOCKET_CLOSE_REMOVED, WEBSOCKET_CLOSE_SESSION_ENDED},
    registry::{Closing, Entered, OperationRefused, Reason, Refusal, Refused, RoomRef},
    room_check::{self, Verdict},
    runtime, App, GetDeps, Member, OperationId, Pattern, Reject, RouteParams,
};

type Boxed<T> = Pin<Box<dyn Future<Output = T>>>;

pub(crate) use hermet_syntax::WEBSOCKET_BINDING_PREFIX;
/// The binding the Gate, the handlers and the record of a member's connections reach the rooms through.
/// `cloudflare.rs` writes it for a mode whose routes are on (`WebSockets::Enabled`) and for one whose routes are
/// stopped with their data kept (`WebSockets::DisabledKeepData`). Whether the routes are on is said apart, by
/// [`WEBSOCKET_STATE_BINDING`].
pub use hermet_syntax::WEBSOCKET_ROOM_BINDING;
/// The section of the built Worker's Wasm that holds the IDs of the routes the site's code registers.
pub use hermet_syntax::WEBSOCKET_ROUTES_SECTION;
/// The variable that says which state the mode has the routes in, and its value where they are on.
pub use hermet_syntax::{WEBSOCKET_STATE_BINDING, WEBSOCKET_STATE_ENABLED};

/// A fictitious host for the requests to a room's object. The object is chosen by its name, not by this.
pub(crate) const ROOM_ORIGIN: &str = "https://room.internal";

// Only the Gate sets this header on the internal upgrade request. Form encoding keeps the JSON
// ASCII even for a Unicode user ID or route value, without changing what the socket stores.
// workerd redacts token headers in Tail Worker traces. Encoding alone offers no privacy.
const CONNECTION_HEADER: &str = "x-hermet-connection-token";

fn encode_connection(kept: &str) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .append_pair("kept", kept)
        .finish()
}

fn decode_connection(header: Option<&str>, url: &url::Url) -> Option<String> {
    // During a rollout a Gate running the previous version still sends the original query.
    let encoded = header.unwrap_or_else(|| url.query().unwrap_or_default());
    let mut pairs = url::form_urlencoded::parse(encoded.as_bytes());
    let (name, value) = pairs.next()?;
    (name == "kept" && pairs.next().is_none()).then(|| value.into_owned())
}

/// The key of what a room keeps of the notices it has confirmed. Not a key of the site's (`site:`).
const REFUSALS_KEY: &str = "hermet:refusals";

/// The tags a room accepts a socket with: a guest's, a member's, and before the user tag of a member's.
const TAG_GUEST: &str = "g";
const TAG_MEMBER: &str = "m";
const TAG_USER: &str = "u:";

/// The largest size of what is kept with a connection (its ID and the route's values), as JSON. Cloudflare keeps up
/// to 16,384 bytes with a socket; a handshake whose values do not fit is refused.
const KEPT_MAX: usize = 12 * 1024;

/// The largest size of a message of a WebSocket route: 64 KiB, counted in the UTF-8 bytes of its JSON text. The same
/// for a message from a browser to the room, from a handler to the room, and from the room to a browser.
pub const WEBSOCKET_MESSAGE_MAX: usize = 64 * 1024;

/// The largest size of a route's ID, in bytes.
pub const WEBSOCKET_ROUTE_ID_MAX: usize = 64;

/// The largest size of a room's name, in UTF-8 bytes. With an ID of [`WEBSOCKET_ROUTE_ID_MAX`] bytes the name of the
/// room's object is then 587 bytes at most, inside the 1,024 bytes up to which a Durable Object sees its own name.
pub const WEBSOCKET_ROOM_NAME_MAX: usize = 512;

/// Whether `id` can be the ID of a WebSocket route: 1 to 64 bytes of lowercase letters, digits, `_` and `-`, the first
/// a lowercase letter. A `const fn`, so that a route's declaration can be refused where it is compiled.
pub const fn websocket_route_id_ok(id: &str) -> bool {
    let b = id.as_bytes();
    if b.is_empty() || b.len() > WEBSOCKET_ROUTE_ID_MAX || !b[0].is_ascii_lowercase() {
        return false;
    }
    let mut i = 1;
    while i < b.len() {
        if !(b[i].is_ascii_lowercase() || b[i].is_ascii_digit() || b[i] == b'_' || b[i] == b'-') {
            return false;
        }
        i += 1;
    }
    true
}

/// A room name over [`WEBSOCKET_ROOM_NAME_MAX`]: no object is named with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomNameTooLong {
    pub actual_bytes: usize,
    pub max_bytes: usize,
}

impl std::fmt::Display for RoomNameTooLong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the room name is {} bytes, and a room name is at most {} bytes",
            self.actual_bytes, self.max_bytes
        )
    }
}

impl std::error::Error for RoomNameTooLong {}

/// The name of the Durable Object of one room: `v1:<length of the ID>:<ID>:<length of the room name>:<room name>`.
///
/// A length is the number of UTF-8 bytes, in decimal without leading zeros, and the room name is used as it was
/// given: route `rooms` with room `a:bc` is `v1:5:rooms:4:a:bc`. The lengths keep two different pairs from giving the
/// same name, whatever the room name holds. The ID is one that [`websocket_route_id_ok`] passed.
pub fn websocket_object_name(route_id: &str, room: &str) -> Result<String, RoomNameTooLong> {
    if room.len() > WEBSOCKET_ROOM_NAME_MAX {
        return Err(RoomNameTooLong {
            actual_bytes: room.len(),
            max_bytes: WEBSOCKET_ROOM_NAME_MAX,
        });
    }
    Ok(format!(
        "v1:{}:{}:{}:{}",
        route_id.len(),
        route_id,
        room.len(),
        room
    ))
}

/// A message over [`WEBSOCKET_MESSAGE_MAX`]. From a handler it is answered before the room is called; from the room
/// it is answered before anything is written to a connection, and the message is sent to no one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessageTooLarge {
    pub actual_bytes: usize,
    pub max_bytes: usize,
}

impl std::fmt::Display for MessageTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the message is {} bytes as JSON, and a message is at most {} bytes",
            self.actual_bytes, self.max_bytes
        )
    }
}

impl std::error::Error for MessageTooLarge {}

/// Whether a message of `bytes` bytes (its JSON text, in UTF-8) may travel.
pub fn websocket_message_size(bytes: usize) -> Result<(), MessageTooLarge> {
    if bytes > WEBSOCKET_MESSAGE_MAX {
        return Err(MessageTooLarge {
            actual_bytes: bytes,
            max_bytes: WEBSOCKET_MESSAGE_MAX,
        });
    }
    Ok(())
}

/// Why a connection is closed over a message from the browser that does not fit what the route declared. No callback
/// of the site's is called for such a message; the Close code tells the cases apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebSocketClose {
    /// A message over [`WEBSOCKET_MESSAGE_MAX`]: 1009
    TooLarge,
    /// A binary message: 1003
    Binary,
    /// Text that is not JSON, or JSON that is not a value of the type the route declared: 1008
    NotOfTheType,
}

impl WebSocketClose {
    /// The Close code sent to the browser.
    pub const fn code(self) -> u16 {
        match self {
            WebSocketClose::TooLarge => 1009,
            WebSocketClose::Binary => 1003,
            WebSocketClose::NotOfTheType => 1008,
        }
    }
}

/// Reads a text message from a browser as the type the route declared.
///
/// The size is that of the text as it was received, looked at before the JSON is read: the same value can be written
/// with other whitespace and other escapes, so a size taken after reading would judge differently from what travelled.
pub fn read_websocket_message<T: serde::de::DeserializeOwned>(
    text: &str,
) -> std::result::Result<T, WebSocketClose> {
    if text.len() > WEBSOCKET_MESSAGE_MAX {
        return Err(WebSocketClose::TooLarge);
    }
    serde_json::from_str(text).map_err(|_| WebSocketClose::NotOfTheType)
}

/// The parts of the name [`websocket_object_name`] wrote: the route's ID and the room's name. `None` for any other
/// text. A room's object reads its own name with it.
pub fn websocket_object_name_parts(name: &str) -> Option<(&str, &str)> {
    fn counted(text: &str) -> Option<(&str, &str)> {
        let (length, rest) = text.split_once(':')?;
        if length.is_empty()
            || (length.len() > 1 && length.starts_with('0'))
            || !length.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let length: usize = length.parse().ok()?;
        (rest.len() >= length && rest.is_char_boundary(length)).then(|| rest.split_at(length))
    }
    let (route_id, rest) = counted(name.strip_prefix("v1:")?)?;
    let (room, rest) = counted(rest.strip_prefix(':')?)?;
    (rest.is_empty() && websocket_route_id_ok(route_id) && room.len() <= WEBSOCKET_ROOM_NAME_MAX)
        .then_some((route_id, room))
}

/// A WebSocket route's typed constant: the route's ID, and the three types of its messages.
///
/// ```ignore
/// pub const CHAT: WebSocketRoute<Post, Notice, Line> = WebSocketRoute::new("chat");
/// ```
///
/// - `FromBrowser`: what a browser sends to the room
/// - `FromHandler`: what a handler of the site sends to the room (a form, `Api::post`, a webhook, a consumer, the
///   scheduled job)
/// - `ToBrowser`: what the room sends to browsers
///
/// On the wire each is JSON, sent as UTF-8 text of at most [`WEBSOCKET_MESSAGE_MAX`] bytes. The same constant
/// registers the route in the manifest ([`websocket_route!`](crate::websocket_route)) and names it where a handler
/// sends (`Deps::room`), so a handler that sends a value of another type does not compile. A constant alone is no
/// route: the route is there once the manifest registers it.
///
/// The ID names the route's rooms and what they stored, apart from the route's URL: a route whose URL changes keeps
/// its rooms as long as the ID stays, and a new ID starts new rooms. It is 1 to 64 bytes of lowercase letters,
/// digits, `_` and `-`, and begins with a lowercase letter; a constant with another ID does not compile.
pub struct WebSocketRoute<FromBrowser, FromHandler, ToBrowser> {
    id: &'static str,
    types: PhantomData<fn(FromBrowser, FromHandler) -> ToBrowser>,
}

impl<B, H, S> Clone for WebSocketRoute<B, H, S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<B, H, S> Copy for WebSocketRoute<B, H, S> {}

impl<B, H, S> WebSocketRoute<B, H, S> {
    pub const fn new(id: &'static str) -> Self {
        assert!(websocket_route_id_ok(id), "the ID of a WebSocket route is 1 to 64 bytes of lowercase letters, digits, _ and -, and begins with a lowercase letter");
        WebSocketRoute {
            id,
            types: PhantomData,
        }
    }

    /// The route's ID.
    pub const fn id(&self) -> &'static str {
        self.id
    }
}

/// The room a connection goes to: what the route's function answers with.
pub struct Room(String);

impl Room {
    /// The room of this name, under the route's ID. The name is used as it is given and is at most
    /// [`WEBSOCKET_ROOM_NAME_MAX`] bytes; a handshake for a longer name is answered 404.
    pub fn named(name: impl Into<String>) -> Self {
        Room(name.into())
    }
}

/// What a room's send was refused for. Nothing was sent to anyone.
#[derive(Debug)]
pub enum RoomSendError {
    /// The message is over [`WEBSOCKET_MESSAGE_MAX`] as JSON
    TooLarge(MessageTooLarge),
    /// The value could not be written as JSON (a map whose keys are not strings, for example)
    NotJson(String),
}

impl std::fmt::Display for RoomSendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RoomSendError::TooLarge(e) => e.fmt(f),
            RoomSendError::NotJson(e) => write!(f, "the message could not be written as JSON: {e}"),
        }
    }
}

impl std::error::Error for RoomSendError {}

impl From<RoomSendError> for Error {
    fn from(e: RoomSendError) -> Self {
        Error::RustError(e.to_string())
    }
}

/// The JSON text of a message that leaves a room or a handler: written once, and measured before it goes anywhere.
fn write_message<T: Serialize>(value: &T) -> std::result::Result<String, RoomSendError> {
    let text = serde_json::to_string(value).map_err(|e| RoomSendError::NotJson(e.to_string()))?;
    websocket_message_size(text.len()).map_err(RoomSendError::TooLarge)?;
    Ok(text)
}

/// What is kept with a connection, attached to its socket: it is still there after the object slept, and after a
/// change of code.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Kept {
    /// Window length, window number and messages received, retained during hibernation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    messages: Option<(u64, u64, u32)>,
    /// The connection's ID
    id: String,
    /// The route's values at the connection
    params: Vec<(String, String)>,
    /// Who connected, when the handshake came with a session: what the Gate confirmed
    #[serde(default, skip_serializing_if = "Option::is_none")]
    member: Option<KeptMember>,
}

/// A member's connection: who it is, and what its permission rests on.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct KeptMember {
    /// Only the number of the key used at admission. Older attachments require a new handshake.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_number: Option<u32>,
    /// The user ID
    user: String,
    /// The user tag: what the user's record is named with
    tag: String,
    /// The name of the member type
    member: String,
    /// The session, by the name it has in the record (not its ID)
    session: String,
    /// When the session was created (Unix milliseconds): what a revocation of the user's sessions is compared with
    #[serde(default)]
    created_ms: u64,
    /// The last moment at which the session can be used (Unix milliseconds): nothing is sent from then on
    expires_ms: u64,
    /// When the session was last confirmed against the session store (Unix milliseconds): by the Gate at the
    /// handshake, then by the room's own checks (`room_check.rs`)
    #[serde(default)]
    checked_ms: u64,
    /// The room's check or a notice ended permission to use the connection. Kept for the time until
    /// the close is answered: nothing is sent to the connection, and it is not checked again
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ended: bool,
    /// The registration this connection was permitted with, and the time by which the room must have accepted it
    number: u64,
    deadline_ms: u64,
    /// The highest number of a use of the session's registrations in this room that the room saw: this
    /// connection's own (the record's answer when the room accepted it), or a higher one of a connection of the
    /// same session that closed while this one stayed. What the room tells the record when the session's last
    /// connection here closes (`Record::leave`). 0: not known (a record of before 2026-12-14 gives no number, and a
    /// room of before kept none)
    #[serde(default, skip_serializing_if = "is_zero")]
    entered: u64,
    /// The lifetime of the record that gave `entered` (`Entered::lifetime`)
    #[serde(default, skip_serializing_if = "is_zero")]
    lifetime: u64,
}

impl KeptMember {
    /// The use this connection carries: `entered` and the record's lifetime.
    fn seen(&self) -> Entered {
        Entered {
            number: self.entered,
            lifetime: self.lifetime,
        }
    }
}

/// Of two uses a room saw of one session, the one it tells the record: the higher number of the same record. Any use
/// the room saw is right to tell (the record takes nothing out for a use it gave a higher number since); the higher
/// one takes out more. Of two records' uses (the user's record was deleted and made again while a connection
/// stayed), the higher number: the record ignores the other record's.
fn later(a: Entered, b: Entered) -> Entered {
    match (a.number, b.number) {
        (0, _) => b,
        (_, 0) => a,
        _ if a.number >= b.number => a,
        _ => b,
    }
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl KeptMember {
    // Apply the current manifest's limit with the Gate's whole-second rounding, even to a
    // connection accepted by a previous deployment. Never extend its original permission.
    fn expires_at(&self, ttl_secs: u64) -> u64 {
        if self.created_ms == 0 || ttl_secs == 0 {
            return 0;
        }
        self.expires_ms
            .min((self.created_ms / 1000 + ttl_secs).saturating_mul(1000))
    }
}

impl Kept {
    fn take_message(&mut self, max: u32, per: crate::Per, now: u64) -> bool {
        let window = crate::ExactWindow::at(now, per);
        let used = match self.messages {
            Some((period, index, count)) if (period, index) == (window.period, window.window) => {
                count
            }
            _ => 0,
        };
        if used >= max {
            return false;
        }
        self.messages = Some((window.period, window.window, used + 1));
        true
    }

    /// Whether nothing is sent to this connection any more: a member's, at or after the session's expiry.
    fn expired(&self, now_ms: u64, ttl_secs: u64) -> bool {
        self.member
            .as_ref()
            .is_some_and(|member| now_ms >= member.expires_at(ttl_secs))
    }

    /// Whether a message may be sent to this connection, and one from it passed on: a guest's always; a member's
    /// before its session's expiry, if the session was confirmed at `since_ms` or later (`check_members` gives the
    /// time).
    fn current(&self, now_ms: u64, since_ms: u64, ttl_secs: u64) -> bool {
        self.member.as_ref().is_none_or(|member| {
            !member.ended && now_ms < member.expires_at(ttl_secs) && member.checked_ms >= since_ms
        })
    }
}

/// The text the Gate sent for a member's connection, with the number of the use the room is accepting it with.
/// Written into the text as it came, so that what a Gate of a later version added to it stays.
fn with_entered(kept: &str, entered: Entered) -> String {
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(kept) else {
        return kept.to_string();
    };
    match value
        .get_mut("member")
        .and_then(|member| member.as_object_mut())
    {
        Some(member) if entered.number > 0 => {
            member.insert("entered".to_string(), entered.number.into());
            member.insert("lifetime".to_string(), entered.lifetime.into());
            value.to_string()
        }
        _ => kept.to_string(),
    }
}

/// Whether a member's session can still be used, by the room's clock. The record drops a session at its expiry by
/// itself: a connection that closes after it is not told.
fn now_before(member: &KeptMember, ttl_secs: u64) -> bool {
    runtime::now_ms() < member.expires_at(ttl_secs)
}

/// What a room tells a user's record when a session's last connection in the room is gone (`Ask::Leave`).
struct Departure {
    room: RoomRef,
    tag: String,
    session: String,
    upto: Entered,
}

impl Departure {
    /// One try. A record that is not told keeps the room in its list: the end of the session then tells this room
    /// as well, as it did before rooms were taken out.
    async fn tell(self, env: &Env) {
        match members::leave(env, &self.tag, &self.session, self.room.clone(), self.upto).await {
            Told::Done(()) | Told::Refused(()) | Told::Unbound => {}
            Told::Unreachable(e) => {
                console_warn!("WebSocket route {:?}, room {:?}: the record was not told that a session's last connection here closed ({e}); it keeps the room, and the end of the session tells it", self.room.route, self.room.room);
            }
        }
    }
}

/// Per-room-object cache of whether a session key number (`HERMET_SESSION_KEY_<number>`) is present and valid in this
/// Worker's `Env`. Stores only boolean validity, never raw secret material.
#[derive(Default)]
struct SessionKeyCache {
    valid: RefCell<std::collections::HashMap<u32, bool>>,
    #[cfg(feature = "test-faults")]
    lookups: Cell<usize>,
}

impl SessionKeyCache {
    fn has_key(&self, number: u32, lookup: impl FnOnce(u32) -> bool) -> bool {
        if let Some(&ok) = self.valid.borrow().get(&number) {
            return ok;
        }
        #[cfg(feature = "test-faults")]
        self.lookups.set(self.lookups.get().saturating_add(1));
        let ok = lookup(number);
        self.valid.borrow_mut().insert(number, ok);
        ok
    }

    #[cfg(feature = "test-faults")]
    fn lookups(&self) -> usize {
        self.lookups.get()
    }

    #[cfg(feature = "test-faults")]
    fn reset_lookups(&self) {
        self.lookups.set(0);
    }

    #[cfg(feature = "test-faults")]
    fn clear(&self) {
        self.valid.borrow_mut().clear();
    }
}

/// Per-room-object write-through cache of parsed `Kept` socket attachments keyed by live `WebSocket` identity, plus a
/// monotonic mutation epoch incremented on every attachment write, clear, or close.
struct AttachmentCache {
    #[cfg(target_arch = "wasm32")]
    ids: worker::js_sys::WeakMap,
    next_id: Cell<u64>,
    entries: RefCell<std::collections::HashMap<u64, Rc<Kept>>>,
    epoch: Cell<u64>,
}

impl AttachmentCache {
    fn new() -> Self {
        Self {
            #[cfg(target_arch = "wasm32")]
            ids: worker::js_sys::WeakMap::new(),
            next_id: Cell::new(1),
            entries: RefCell::new(std::collections::HashMap::new()),
            epoch: Cell::new(0),
        }
    }

    fn epoch(&self) -> u64 {
        self.epoch.get()
    }

    fn bump_epoch(&self) {
        self.epoch.set(self.epoch.get().wrapping_add(1));
    }

    #[cfg(target_arch = "wasm32")]
    fn id_of(&self, ws: &WebSocket) -> Option<u64> {
        use worker::wasm_bindgen::JsCast;
        let key: &worker::js_sys::Object = ws.as_ref().unchecked_ref();
        self.ids.get(key).as_f64().map(|n| n as u64)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn id_of(&self, _ws: &WebSocket) -> Option<u64> {
        None
    }

    #[cfg(target_arch = "wasm32")]
    fn id_or_assign(&self, ws: &WebSocket) -> u64 {
        use worker::wasm_bindgen::JsCast;
        let key: &worker::js_sys::Object = ws.as_ref().unchecked_ref();
        if let Some(id) = self.ids.get(key).as_f64() {
            return id as u64;
        }
        let id = self.next_id.get();
        self.next_id.set(id.wrapping_add(1));
        self.ids
            .set(key, &worker::wasm_bindgen::JsValue::from_f64(id as f64));
        id
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn id_or_assign(&self, _ws: &WebSocket) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id.wrapping_add(1));
        id
    }

    fn get(&self, ws: &WebSocket) -> Option<Rc<Kept>> {
        let id = self.id_of(ws)?;
        self.entries.borrow().get(&id).cloned()
    }

    /// Hydrates a cache miss from a read without bumping the mutation epoch.
    fn hydrate(&self, ws: &WebSocket, kept: Rc<Kept>) {
        let id = self.id_or_assign(ws);
        self.entries.borrow_mut().insert(id, kept);
    }

    /// Records a write-through attachment update and bumps the mutation epoch.
    fn put(&self, ws: &WebSocket, kept: Rc<Kept>) {
        let id = self.id_or_assign(ws);
        self.entries.borrow_mut().insert(id, kept);
        self.bump_epoch();
    }

    /// Evicts a closed or cleared socket from the cache and bumps the mutation epoch.
    fn remove(&self, ws: &WebSocket) {
        if let Some(id) = self.id_of(ws) {
            self.entries.borrow_mut().remove(&id);
            #[cfg(target_arch = "wasm32")]
            {
                use worker::wasm_bindgen::JsCast;
                let key: &worker::js_sys::Object = ws.as_ref().unchecked_ref();
                self.ids.delete(key);
            }
        }
        self.bump_epoch();
    }

    fn get_or_load(
        &self,
        ws: &WebSocket,
        #[cfg(feature = "test-faults")] deserializations: &Cell<usize>,
    ) -> Option<Rc<Kept>> {
        if let Some(kept) = self.get(ws) {
            return Some(kept);
        }
        #[cfg(feature = "test-faults")]
        deserializations.set(deserializations.get().saturating_add(1));
        let kept = kept_of(ws)?;
        self.hydrate(ws, kept.clone());
        Some(kept)
    }

    #[cfg(feature = "test-faults")]
    fn clear(&self) {
        self.entries.borrow_mut().clear();
    }
}

fn kept_of(ws: &WebSocket) -> Option<Rc<Kept>> {
    let text: String = ws.deserialize_attachment().ok()??;
    serde_json::from_str(&text).ok().map(Rc::new)
}

/// `session_ended`: the session has ended, and its record keeps its rooms as the end fixed them. The number of the
/// use is dropped, so that the close tells the record nothing (`departure`). A user taken out of the room (`false`)
/// keeps it: the record takes the room out of the lists of the user's sessions, which go on.
fn ended_kept(mut kept: Rc<Kept>, session_ended: bool) -> Rc<Kept> {
    if let Some(member) = Rc::make_mut(&mut kept).member.as_mut() {
        member.ended = true;
        if session_ended {
            (member.entered, member.lifetime) = (0, 0);
        }
    }
    kept
}

#[cfg(test)]
fn ended_attachment(kept: Rc<Kept>, session_ended: bool) -> Result<String> {
    let kept = ended_kept(kept, session_ended);
    serde_json::to_string(kept.as_ref()).map_err(|e| Error::RustError(e.to_string()))
}

// A Close frame starts a handshake. End permission locally before sending it, even if the
// peer takes time to answer. A notice must not be acknowledged if that transition failed.
fn close_member(
    attachments: &AttachmentCache,
    ws: &WebSocket,
    kept: Rc<Kept>,
    code: u16,
    reason: &str,
) -> Result<()> {
    let updated = ended_kept(kept, code == WEBSOCKET_CLOSE_SESSION_ENDED);
    let saved = serde_json::to_string(updated.as_ref())
        .map_err(|e| Error::RustError(e.to_string()))
        .and_then(|text| ws.serialize_attachment(text));
    if saved.is_ok() {
        attachments.put(ws, updated);
    }
    ws.close(Some(code), Some(reason))?;
    saved
}

/// The one place a message is written to a socket: every send of a room ends here.
fn send_text(ws: &WebSocket, text: &str) {
    // A socket that is closing takes nothing more: not an error of the send
    let _ = ws.send_with_str(text);
}

/// For Hermet's own tests: the fault a test set on this room.
#[cfg(feature = "test-faults")]
async fn test_fault_of(state: &State) -> String {
    state
        .storage()
        .get::<String>("hermet:test-fault")
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// Abstraction over a slice of room sockets so `check_members_with` can be tested natively without a JS runtime.
trait MemberSockets {
    fn len(&self) -> usize;
    fn mutation_epoch(&self) -> u64;
    fn read_kept(&self, index: usize) -> Option<Rc<Kept>>;
    fn write_kept(&self, index: usize, kept: &Rc<Kept>) -> bool;
    fn close_ended(&self, index: usize, kept: Rc<Kept>) -> Result<()>;
}

struct RoomSockets<'a> {
    room: &'a RoomInner,
    sockets: &'a [WebSocket],
}

impl MemberSockets for RoomSockets<'_> {
    fn len(&self) -> usize {
        self.sockets.len()
    }

    fn mutation_epoch(&self) -> u64 {
        self.room.attachments.epoch()
    }

    fn read_kept(&self, index: usize) -> Option<Rc<Kept>> {
        self.room.kept_of(&self.sockets[index])
    }

    fn write_kept(&self, index: usize, kept: &Rc<Kept>) -> bool {
        let ok = serde_json::to_string(kept.as_ref())
            .ok()
            .and_then(|text| self.sockets[index].serialize_attachment(text).ok())
            .is_some();
        if ok {
            self.room
                .attachments
                .put(&self.sockets[index], kept.clone());
        }
        ok
    }

    fn close_ended(&self, index: usize, kept: Rc<Kept>) -> Result<()> {
        close_member(
            &self.room.attachments,
            &self.sockets[index],
            kept,
            WEBSOCKET_CLOSE_SESSION_ENDED,
            "the session has ended",
        )
    }
}

struct CheckOutcome {
    since: u64,
    kepts: Vec<Option<Rc<Kept>>>,
    ended: usize,
    unknown: usize,
}

async fn check_members_with<S, F, Fut>(
    sockets: &S,
    pre_parsed: Option<Vec<Option<Rc<Kept>>>>,
    now_ms: impl Fn() -> u64,
    ttl_secs: u64,
    every: bool,
    check_failed: &Cell<u64>,
    read_markers: F,
) -> CheckOutcome
where
    S: MemberSockets,
    F: FnOnce(Vec<String>) -> Fut,
    Fut: Future<Output = std::collections::HashMap<String, room_check::Read>>,
{
    let now = now_ms();
    let since = if every {
        now
    } else {
        room_check::checked_since(now)
    };
    let mut kepts = match pre_parsed {
        Some(kepts) => {
            debug_assert_eq!(kepts.len(), sockets.len());
            kepts
        }
        None => (0..sockets.len()).map(|i| sockets.read_kept(i)).collect(),
    };
    let mut is_due = vec![false; sockets.len()];
    let mut due_count = 0usize;
    for (i, kept) in kepts.iter().enumerate() {
        let Some(kept) = kept.as_deref() else {
            continue;
        };
        let Some(member) = kept.member.as_ref() else {
            continue;
        };
        if !member.ended
            && now < member.expires_at(ttl_secs)
            && (every || member.checked_ms < since)
        {
            is_due[i] = true;
            due_count += 1;
        }
    }
    if due_count == 0 {
        return CheckOutcome {
            since,
            kepts,
            ended: 0,
            unknown: 0,
        };
    }
    // A read of this room failed less than `CHECK_AGAIN_MS` ago: KV is not asked again yet. The wait is the
    // room's, not a connection's: every connection that is due receives nothing until the room reads again, also
    // one that became due after the failure and whose markers nobody has tried to read (`CHECK_AGAIN_MS` says why)
    if !every && now.saturating_sub(check_failed.get()) < room_check::CHECK_AGAIN_MS {
        return CheckOutcome {
            since,
            kepts,
            ended: 0,
            unknown: 0,
        };
    }
    let keys = room_check::keys_of(
        is_due
            .iter()
            .enumerate()
            .filter(|&(_, &due)| due)
            .filter_map(|(i, _)| kepts[i].as_deref().and_then(|kept| kept.member.as_ref()))
            .map(|member| (member.session.as_str(), member.tag.as_str())),
    );
    let epoch_before = sockets.mutation_epoch();
    let found = read_markers(keys).await;
    let mutated = sockets.mutation_epoch() != epoch_before;
    let (mut ended, mut unknown) = (0, 0);
    for (i, &due) in is_due.iter().enumerate() {
        // Non-due sockets need not be re-read when no attachment write, clear, or close occurred during the await.
        if !due && !mutated {
            continue;
        }
        // A terminal event must not be undone by writing an earlier attachment back after a wait.
        // When any mutation occurred during the await, non-due sockets are refreshed too so concurrent closes or
        // revocations take effect.
        let Some(kept) = sockets.read_kept(i) else {
            kepts[i] = None;
            continue;
        };
        if !due {
            kepts[i] = Some(kept);
            continue;
        }
        let Some(member) = kept.member.as_ref() else {
            kepts[i] = Some(kept);
            continue;
        };
        if member.ended {
            kepts[i] = Some(kept);
            continue;
        }
        let read = |key: String| room_check::read_of(&found, &key);
        match room_check::verdict(
            &read(crate::ended_ref_key(&member.session)),
            &read(crate::revoked_key(&member.tag)),
            member.created_ms,
        ) {
            Verdict::Valid => {
                let mut updated = (*kept).clone();
                if let Some(member) = updated.member.as_mut() {
                    member.checked_ms = now;
                }
                let updated = Rc::new(updated);
                // A connection whose confirmation cannot be kept stays unconfirmed
                if sockets.write_kept(i, &updated) {
                    kepts[i] = Some(updated);
                } else {
                    unknown += 1;
                    kepts[i] = Some(kept);
                }
            }
            Verdict::Ended => {
                ended += 1;
                if let Err(e) = sockets.close_ended(i, kept) {
                    console_error!(
                        "WebSocket room: could not finish closing an ended connection: {e}"
                    );
                }
                kepts[i] = None;
            }
            Verdict::Unknown => {
                unknown += 1;
                kepts[i] = Some(kept);
            }
        }
    }
    if unknown > 0 {
        check_failed.set(now_ms());
    }
    CheckOutcome {
        since,
        kepts,
        ended,
        unknown,
    }
}

/// The room's own check of members' connections, before a message goes to them or comes from them: each of
/// `sockets` whose session was last confirmed [`room_check::CHECK_EVERY_MS`] ago or more is checked against the
/// session store (`room_check.rs`).
///
/// - A session that has ended: its connection is closed (4401).
/// - A session neither marker ends: the connection is confirmed as of the time the read began.
/// - A marker could not be read: the connection stays open and unconfirmed. Nothing is sent to it, and nothing from
///   it is passed on, until a later check reads the markers; a failure of KV alone closes nothing.
///
/// Answers the time a connection must have been confirmed at or after to count as checked ([`Kept::current`]),
/// together with the parsed [`Kept`] attachment for each socket in `sockets` so callers do not deserialize them
/// again. Where no connection is due for a check, nothing is read and nothing waits.
async fn check_members(room: &RoomInner, sockets: &[WebSocket]) -> (u64, Vec<Option<Rc<Kept>>>) {
    check_members_parsed(
        room,
        sockets,
        None,
        #[cfg(feature = "test-faults")]
        None,
    )
    .await
}

async fn check_members_parsed(
    room: &RoomInner,
    sockets: &[WebSocket],
    pre_parsed: Option<Vec<Option<Rc<Kept>>>>,
    #[cfg(feature = "test-faults")] pre_fault: Option<String>,
) -> (u64, Vec<Option<Rc<Kept>>>) {
    // For Hermet's own tests: every connection is due at every send (`check-every-send`; with the notices lost too,
    // `lose-notices-and-check-every-send`), and no marker can be
    // read (`fail-checks`), or the revocation marker of one user cannot (`fail-checks-of:<user ID>`). The same two
    // failures at the room's real interval, where the wait after a failed read applies: `fail-reads`,
    // `fail-reads-of:<user ID>`. `stall-reads`: KV never answers, also at the real interval
    #[cfg(feature = "test-faults")]
    let (every, unread, unread_of, stalled, pre_parsed) = {
        let (fault, pre_parsed) = match pre_fault {
            Some(fault) => (fault, pre_parsed),
            None if sockets.is_empty() => (String::new(), pre_parsed),
            // `test_fault_of` awaits storage: discard any pre-parsed attachments so terminal events
            // during the await are never missed.
            None => (test_fault_of(&room.state).await, None),
        };
        (
            fault == "check-every-send"
                || fault == "lose-notices-and-check-every-send"
                || fault.starts_with("fail-checks"),
            fault == "fail-checks" || fault == "fail-reads",
            fault
                .strip_prefix("fail-checks-of:")
                .or_else(|| fault.strip_prefix("fail-reads-of:"))
                .map(crate::user_tag),
            fault == "stall-reads",
            pre_parsed,
        )
    };
    #[cfg(not(feature = "test-faults"))]
    let (every, unread, unread_of, stalled) = (false, false, None::<String>, false);
    let room_sockets = RoomSockets { room, sockets };
    let outcome = check_members_with(
        &room_sockets,
        pre_parsed,
        runtime::now_ms,
        room.ttl_secs(),
        every,
        &room.check_failed,
        |keys| async move {
            // For Hermet's own tests: how many keys each check read (`RoomCall::test_checks`)
            #[cfg(feature = "test-faults")]
            {
                let storage = room.state.storage();
                let mut checks: Vec<usize> = storage
                    .get::<String>("hermet:test-checks")
                    .await
                    .ok()
                    .flatten()
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or_default();
                checks.push(keys.len());
                let _ = storage
                    .put(
                        "hermet:test-checks",
                        serde_json::to_string(&checks).unwrap_or_default(),
                    )
                    .await;
            }
            let mut found = match room.sessions.as_ref().map(|sessions| sessions.kv) {
                _ if unread => Default::default(),
                Some(binding) => {
                    room_check::read_markers(&room.state, room.env.kv(binding).ok(), keys, stalled)
                        .await
                }
                None => Default::default(),
            };
            if let Some(tag) = unread_of {
                found.remove(&crate::revoked_key(&tag));
            }
            found
        },
    )
    .await;
    if outcome.ended > 0 {
        console_warn!(
            "WebSocket route {:?}, room {:?}: {} connection(s) closed: the session store says their session has ended, and no notice of it had closed them",
            room.route_id,
            &*room.name,
            outcome.ended
        );
    }
    if outcome.unknown > 0 {
        console_error!(
            "WebSocket route {:?}, room {:?}: the session of {} connection(s) could not be confirmed in the session store (KV did not answer, or the room has no session KV). Nothing is sent to them and nothing from them is passed on until a check succeeds; the next is made in {} seconds at the earliest",
            room.route_id,
            &*room.name,
            outcome.unknown,
            room_check::CHECK_AGAIN_MS / 1000
        );
    }
    (outcome.since, outcome.kepts)
}

/// A message to every connection of a room that may receive it. The members' connections are checked first
/// (`check_members`), and a member's connection is looked at where the message is sent: nothing is written to it at
/// or after its session's expiry, whether or not the room's alarm has closed it yet, and nothing while its session
/// is not confirmed.
async fn send_to_all(room: &RoomInner, text: &str) {
    let members = room.state.get_websockets_with_tag(TAG_MEMBER);
    let (since, kepts) = check_members(room, &members).await;
    for ws in room.state.get_websockets_with_tag(TAG_GUEST) {
        if room.entry.only_for.is_some() {
            let _ = ws.close(Some(WEBSOCKET_CLOSE_REMOVED), Some("membership required"));
        } else {
            send_text(&ws, text);
        }
    }
    let now = runtime::now_ms();
    for (ws, kept) in members.into_iter().zip(kepts) {
        if kept.is_some_and(|kept| kept.current(now, since, room.ttl_secs())) {
            send_text(&ws, text);
        }
    }
}

/// The room a callback runs in: what [`context::Room`] holds.
#[derive(Clone)]
pub(crate) struct RoomInner {
    entry: Rc<WebSocketEntry>,
    state: Rc<State>,
    env: Env,
    pub(crate) route_id: &'static str,
    pub(crate) name: Rc<str>,
    /// The member types the manifest declares (`Sessions::members`)
    members: Rc<[Member]>,
    /// The current manifest's session store and time limit
    sessions: Option<Rc<runtime::Sessions>>,
    /// When a check of this room last could not read a marker (Unix milliseconds; 0: never since the object started)
    check_failed: Rc<Cell<u64>>,
    /// Per-room-object cache of session key validity booleans (shared with `WebSocketRoomObject`)
    session_keys: Rc<SessionKeyCache>,
    /// Per-room-object write-through cache of parsed `Kept` socket attachments (shared with `WebSocketRoomObject`)
    attachments: Rc<AttachmentCache>,
    #[cfg(feature = "test-faults")]
    deserializations: Rc<Cell<usize>>,
}

fn refused_connection(
    kept: &Kept,
    declared: &[Member],
    allowed: Option<&[Member]>,
    has_key: impl FnOnce(u32) -> bool,
) -> Option<u16> {
    let Some(member) = &kept.member else {
        return allowed.map(|_| WEBSOCKET_CLOSE_REMOVED);
    };
    if !member.key_number.is_some_and(has_key) {
        return Some(WEBSOCKET_CLOSE_SESSION_ENDED);
    }
    match member_of(kept, declared) {
        Some(kind) if allowed.is_none_or(|list| list.contains(&kind)) => None,
        _ => Some(WEBSOCKET_CLOSE_REMOVED),
    }
}

// Only the handshake has an HTTP status. A room on an older Worker version may
// need to catch up with the Gate before it can confirm a newly added key.
fn refusal_status(code: u16, kept: &Kept, newest: impl FnOnce() -> Option<u32>) -> u16 {
    if code != WEBSOCKET_CLOSE_SESSION_ENDED {
        return 403;
    }
    match kept.member.as_ref().and_then(|member| member.key_number) {
        Some(number) if newest().is_none_or(|available| number > available) => 503,
        _ => 401,
    }
}

impl RoomInner {
    fn refused(&self, kept: &Kept) -> Option<u16> {
        refused_connection(
            kept,
            &self.members,
            self.entry.only_for.as_deref(),
            |number| {
                self.session_keys
                    .has_key(number, |n| runtime::cookie_key(&self.env, n).is_some())
            },
        )
    }

    /// [`context::Room::send_to_room`]
    pub(crate) async fn send<S: Serialize>(
        &self,
        message: &S,
    ) -> std::result::Result<(), RoomSendError> {
        send_to_all(self, &write_message(message)?).await;
        Ok(())
    }

    /// [`context::Room::storage`]
    pub(crate) fn storage(&self) -> RoomStorage {
        RoomStorage {
            state: self.state.clone(),
        }
    }

    fn ttl_secs(&self) -> u64 {
        self.sessions
            .as_ref()
            .map_or(0, |sessions| sessions.ttl_secs())
    }

    fn kept_of(&self, ws: &WebSocket) -> Option<Rc<Kept>> {
        let kept = self.attachments.get_or_load(
            ws,
            #[cfg(feature = "test-faults")]
            &self.deserializations,
        )?;
        if let Some(code) = self.refused(&kept) {
            // Preserve the room departure information for the close handler.
            let _ = ws.close(Some(code), Some("reconnect to check access"));
            return None;
        }
        Some(kept)
    }
}

/// The key of a value of the site's in a room's storage. What Hermet keeps in the same object is under other keys,
/// which no call of [`RoomStorage`] reaches.
fn site_key(key: &str) -> String {
    format!("site:{key}")
}

/// A room's storage, for the site's data: values under keys, kept in the room's object (transactional, and still
/// there after the object slept and after a deploy). A value is stored as JSON.
pub struct RoomStorage {
    state: Rc<State>,
}

impl RoomStorage {
    /// The value under `key`, or `None`.
    pub async fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let Some(text) = self.state.storage().get::<String>(&site_key(key)).await? else {
            return Ok(None);
        };
        serde_json::from_str(&text).map(Some).map_err(|e| {
            Error::RustError(format!(
                "the room's value under {key:?} does not fit the type asked for: {e}"
            ))
        })
    }

    /// Writes `value` under `key`, in place of what was there.
    pub async fn put<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let text = serde_json::to_string(value).map_err(|e| {
            Error::RustError(format!(
                "the room's value for {key:?} could not be written as JSON: {e}"
            ))
        })?;
        self.state.storage().put(&site_key(key), text).await
    }

    /// Deletes the value under `key`. `true` when there was one.
    pub async fn delete(&self, key: &str) -> Result<bool> {
        self.state.storage().delete(&site_key(key)).await
    }

    /// The values whose keys begin with `prefix`, in the order of their keys.
    pub async fn list<T: DeserializeOwned>(&self, prefix: &str) -> Result<Vec<(String, T)>> {
        let prefix = site_key(prefix);
        let found = self
            .state
            .storage()
            .list_with_options(worker::durable::ListOptions::new().prefix(&prefix))
            .await?;
        let mut values = Vec::new();
        for entry in found.entries() {
            let entry = worker::js_sys::Array::from(&entry?);
            let (Some(key), Some(text)) = (entry.get(0).as_string(), entry.get(1).as_string())
            else {
                continue;
            };
            let Some(key) = key.strip_prefix("site:") else {
                continue;
            };
            let value = serde_json::from_str(&text).map_err(|e| {
                Error::RustError(format!(
                    "the room's value under {key:?} does not fit the type asked for: {e}"
                ))
            })?;
            values.push((key.to_string(), value));
        }
        Ok(values)
    }
}

/// A connection of a room, in a callback that belongs to one: what the Gate passed on with it, and the answer to it.
pub struct Connection<ToBrowser> {
    room: RoomInner,
    ws: WebSocket,
    kept: Rc<Kept>,
    types: PhantomData<fn(ToBrowser)>,
}

/// The member type of a connection: the declared one of the name the Gate passed on. A type the manifest no longer
/// declares is `None`, as a session of it is a guest's.
fn member_of(kept: &Kept, declared: &[Member]) -> Option<Member> {
    let name = &kept.member.as_ref()?.member;
    declared
        .iter()
        .copied()
        .find(|member| member.name() == name)
}

impl<S: Serialize> Connection<S> {
    /// The connection's ID: made by the Gate at the handshake, and the same in every callback of the connection.
    pub fn id(&self) -> &str {
        &self.kept.id
    }

    /// A value of the route's URL at the handshake (`{room}` of `/rooms/{room}/ws`).
    pub fn param(&self, name: &str) -> Option<&str> {
        self.kept
            .params
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The ID of the user who connected, as the Gate read it from the session at the handshake. `None` for a guest
    /// (a route without `only_for` lets guests in). Nothing the browser sends changes it.
    ///
    /// It is the session's copy from the handshake. When the session ends (a logout, a login that ends it,
    /// `revoke_user`, its expiry), Hermet closes the connection.
    pub fn user(&self) -> Option<&str> {
        self.kept.member.as_ref().map(|member| member.user.as_str())
    }

    /// The member type of the user who connected, as the session had it at the handshake. `None` for a guest.
    pub fn member(&self) -> Option<Member> {
        member_of(&self.kept, &self.room.members)
    }

    /// Sends a message to this connection alone. A message over [`WEBSOCKET_MESSAGE_MAX`] is not sent, and the
    /// connection stays open. Nothing is sent to a member's connection whose session has expired.
    ///
    /// As [`context::Room::send_to_room`], the send first checks a member's connection whose session was last confirmed
    /// a minute ago or more, and sends nothing to one whose session has ended or could not be checked. In the
    /// callback for a message the connection was checked just before, so the reply does not wait.
    pub async fn reply(&self, message: &S) -> std::result::Result<(), RoomSendError> {
        let text = write_message(message)?;
        if self.kept.member.is_none() {
            if self
                .room
                .kept_of(&self.ws)
                .is_some_and(|kept| kept.current(runtime::now_ms(), 0, self.room.ttl_secs()))
            {
                send_text(&self.ws, &text);
            }
            return Ok(());
        }
        let (since, mut kepts) = check_members(&self.room, std::slice::from_ref(&self.ws)).await;
        if kepts
            .pop()
            .flatten()
            .is_some_and(|kept| kept.current(runtime::now_ms(), since, self.room.ttl_secs()))
        {
            send_text(&self.ws, &text);
        }
        Ok(())
    }
}

/// A connection that has closed, in the callback that says so. There is no one to answer.
pub struct ClosedConnection {
    kept: Rc<Kept>,
    members: Rc<[Member]>,
}

impl ClosedConnection {
    /// The connection's ID, as in the callbacks before.
    pub fn id(&self) -> &str {
        &self.kept.id
    }

    /// A value of the route's URL at the handshake.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.kept
            .params
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The ID of the user who was connected; `None` for a guest.
    pub fn user(&self) -> Option<&str> {
        self.kept.member.as_ref().map(|member| member.user.as_str())
    }

    /// The member type of the user who was connected; `None` for a guest.
    pub fn member(&self) -> Option<Member> {
        member_of(&self.kept, &self.members)
    }
}

type ChooseFn = Box<dyn Fn(context::WebSocket) -> Boxed<std::result::Result<Room, Reject>>>;
type OpenedFn<S> = Box<dyn Fn(context::Room<S>, Connection<S>) -> Boxed<Result<()>>>;
type MessageFn<B, S> = Box<dyn Fn(context::Room<S>, Connection<S>, B) -> Boxed<Result<()>>>;
type ClosedFn<S> = Box<dyn Fn(context::Room<S>, ClosedConnection) -> Boxed<Result<()>>>;
type FromHandlerFn<H, S> = Box<dyn Fn(context::Room<S>, H) -> Boxed<Result<()>>>;

/// A WebSocket route with its URL, its function and its callbacks, for `App::websocket`.
pub struct WebSocketAt<B, H, S> {
    route: WebSocketRoute<B, H, S>,
    pattern: Pattern,
    choose: ChooseFn,
    only_for: Option<Vec<Member>>,
    limits: Vec<crate::Limit>,
    callbacks: Callbacks<B, H, S>,
}

#[derive(Clone, Copy, Default)]
struct RoomLimits {
    connections: Option<usize>,
    messages: Option<(u32, crate::Per)>,
}

impl RoomLimits {
    fn full(self, connected: impl FnOnce() -> usize) -> bool {
        self.connections.is_some_and(|max| connected() >= max)
    }
}

struct Callbacks<B, H, S> {
    limits: RoomLimits,
    opened: Option<OpenedFn<S>>,
    message: Option<MessageFn<B, S>>,
    closed: Option<ClosedFn<S>>,
    from_handler: Option<FromHandlerFn<H, S>>,
}

/// A WebSocket route at a URL, with the function that chooses the room, for `App::websocket`:
///
/// ```ignore
/// app.websocket(
///     hermet::websocket_route!(routes::CHAT, "/rooms/{room}/ws", |ctx| async move {
///         Ok(Room::named(ctx.params().require("room")?))
///     })
///     .message(|ctx, _from, post: Post| async move { Ok(ctx.send_to_room(&Line { text: post.text }).await?) }),
/// )
/// ```
///
/// - The route: its typed constant ([`WebSocketRoute`]), named as a constant.
/// - The URL pattern, as a page's.
/// - The function that chooses the room. It runs in the Gate for each handshake, after the Gate has checked that the
///   handshake comes from a page of the site itself. It receives [`context::WebSocket`](crate::context::WebSocket):
///   the session, the route's values and what a GET handler may use. It answers with the room or with a refusal: a room
///   named by the path, a room per member, a room the site first looks up in its database. **Who may enter which room
///   is decided here**: a room named by a value of the path alone lets in everyone who may connect.
///
/// **This line is the route's registration, and the build reads it.** Besides the value for `App::websocket`, it leaves
/// the route's ID in the built Worker, where `hermet build` and `hermet deploy` find it without running the Worker:
/// they stop a mode that says nothing of WebSocket routes in `cloudflare.rs`, or deletes their data, while the code
/// registers a route, and they stop when one ID is registered at two places. A route is registered at one place in
/// the code, once. A constant that no line like this names is no route.
#[macro_export]
macro_rules! websocket_route {
    ($route:expr, $pattern:expr, $room:expr $(,)?) => {{
        // The route's ID, in a section of the Wasm of its own (not in the Worker's memory). The build reads the IDs
        // there: one entry for each place in the code that registers a route
        #[cfg(target_arch = "wasm32")]
        const _: () = {
            const ID: &str = $crate::WebSocketRoute::id(&$route);
            #[used]
            #[unsafe(link_section = "hermet_websocket_routes")]
            static ENTRY: [u8; ID.len() + 1] = $crate::__websocket_route_entry(ID);
        };
        $crate::__websocket_route_at($route, $pattern, $room)
    }};
}

/// What [`websocket_route!`](crate::websocket_route) leaves in the built Worker for a route: the length of the ID in
/// one byte, then the ID. Entries follow each other in the section [`WEBSOCKET_ROUTES_SECTION`].
#[doc(hidden)]
pub const fn __websocket_route_entry<const N: usize>(id: &str) -> [u8; N] {
    let id = id.as_bytes();
    assert!(N == id.len() + 1 && id.len() <= WEBSOCKET_ROUTE_ID_MAX);
    let mut entry = [0; N];
    entry[0] = id.len() as u8;
    let mut i = 0;
    while i < id.len() {
        entry[i + 1] = id[i];
        i += 1;
    }
    entry
}

/// The value [`websocket_route!`](crate::websocket_route) makes. A route is registered with the macro, so that the
/// build knows of it.
#[doc(hidden)]
pub fn __websocket_route_at<B, H, S, F, Fut>(
    route: WebSocketRoute<B, H, S>,
    pattern: &str,
    room: F,
) -> WebSocketAt<B, H, S>
where
    B: DeserializeOwned + 'static,
    H: Serialize + DeserializeOwned + 'static,
    S: Serialize + 'static,
    F: Fn(context::WebSocket) -> Fut + 'static,
    Fut: Future<Output = std::result::Result<Room, Reject>> + 'static,
{
    WebSocketAt {
        route,
        pattern: Pattern::parse(pattern),
        choose: Box::new(move |ctx| Box::pin(room(ctx))),
        only_for: None,
        limits: Vec::new(),
        callbacks: Callbacks {
            limits: RoomLimits::default(),
            opened: None,
            message: None,
            closed: None,
            from_handler: None,
        },
    }
}

impl<B: 'static, H: 'static, S: 'static> WebSocketAt<B, H, S> {
    pub(crate) fn pattern(&self) -> &Pattern {
        &self.pattern
    }

    /// Only these member types can connect (the same list as a page's `only_for`). The Gate decides at the
    /// handshake, before the site's function is called: a guest is answered 401 and another member type 403.
    ///
    /// The promise holds for as long as the connection is open, not at the handshake alone. Nothing is sent to a
    /// connection after its session's expiry; a logout, a login that ends the session and `revoke_user` close the
    /// session's connections, and a new one is not permitted for it. `Member` is the session's copy from the login,
    /// so a site that changes a user's member type calls `revoke_user`, as for pages.
    ///
    /// Without it, the function is called for everyone, guests included, and decides itself. A visitor who is
    /// logged in is still connected as that user ([`Connection::user`]), and the end of the session closes the
    /// connection in the same way.
    pub fn only_for(mut self, members: impl IntoIterator<Item = Member>) -> Self {
        self.only_for = Some(members.into_iter().collect());
        self
    }

    /// A limit on handshakes at this route: `Limit::brake(BRAKE).per_client()` or `.per_route()`, as on `Api::get`.
    /// The Gate applies it after the check of where the handshake comes from and `only_for`, before the site's
    /// function. A handshake over the limit is answered 429 and opens nothing. Several limits are applied in the
    /// order written. It counts handshakes, not messages, and it counts them for the route: at `/rooms/{room}/ws`,
    /// the handshakes into every room share one count (with `per_client()`, one count for each client).
    pub fn limit(mut self, limit: crate::Limit) -> Self {
        self.limits.push(limit);
        self
    }

    /// Allow at most this many simultaneous connections in each room. A full room
    /// answers the next handshake with 429. Existing connections stay open.
    pub fn max_connections_per_room(mut self, max: usize) -> Self {
        self.callbacks.limits.connections = Some(max);
        self
    }

    /// Count incoming text messages in fixed windows on each connection. Close
    /// with 1008 before dispatching a message over the limit. Reconnecting starts
    /// a new count, so keep a limit on handshakes as well.
    pub fn messages_per_connection(mut self, max: u32, per: crate::Per) -> Self {
        self.callbacks.limits.messages = Some((max, per));
        self
    }

    /// Called in the room when a connection has opened. The connection is in the room already: a message sent to
    /// the room here reaches it too.
    pub fn opened<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(context::Room<S>, Connection<S>) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        self.callbacks.opened = Some(Box::new(move |ctx, connection| {
            Box::pin(callback(ctx, connection))
        }));
        self
    }

    /// Called in the room for each message from a browser, with the message read as the route's `FromBrowser`.
    ///
    /// A message that does not fit is not passed on, and its connection is closed: one over
    /// [`WEBSOCKET_MESSAGE_MAX`] with the Close code 1009, a binary one with 1003, and text that is not JSON of the
    /// type with 1008 ([`WebSocketClose`]). A refusal that comes after the value was read (an empty post, a member
    /// who may not do this) is the callback's own.
    pub fn message<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(context::Room<S>, Connection<S>, B) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        self.callbacks.message = Some(Box::new(move |ctx, connection, message| {
            Box::pin(callback(ctx, connection, message))
        }));
        self
    }

    /// Called in the room on a close or a connection error. A close following an error reports no second departure.
    pub fn closed<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(context::Room<S>, ClosedConnection) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        self.callbacks.closed = Some(Box::new(move |ctx, connection| {
            Box::pin(callback(ctx, connection))
        }));
        self
    }

    /// Called in the room for each message a handler of the site sent (`Deps::room`), with the message read as the
    /// route's `FromHandler`. What the callback answers is what the handler's send answers. A room that only passes
    /// an update on sends it to the room here; a room that keeps what was said saves it first.
    pub fn from_handler<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(context::Room<S>, H) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        self.callbacks.from_handler = Some(Box::new(move |ctx, message| {
            Box::pin(callback(ctx, message))
        }));
        self
    }
}

/// How a message from a handler ended in the room.
enum FromHandler {
    Done,
    NoCallback,
    NotOfTheType,
    Failed(Error),
}

/// A route's callbacks without their types: what the one room class calls for the route whose ID the room carries.
trait RoomRoute {
    fn limits(&self) -> RoomLimits;
    fn opened(&self, room: RoomInner, ws: WebSocket, kept: Rc<Kept>) -> Boxed<Result<()>>;
    /// `Err`: the message does not fit what the route declared, and no callback was called
    fn message(
        &self,
        room: RoomInner,
        ws: WebSocket,
        kept: Rc<Kept>,
        text: String,
    ) -> std::result::Result<Boxed<Result<()>>, WebSocketClose>;
    fn closed(&self, room: RoomInner, kept: Rc<Kept>) -> Boxed<Result<()>>;
    fn from_handler(&self, room: RoomInner, text: String) -> Boxed<FromHandler>;
}

fn done() -> Boxed<Result<()>> {
    Box::pin(async { Ok(()) })
}

impl<B: DeserializeOwned + 'static, H: DeserializeOwned + 'static, S: 'static> RoomRoute
    for Callbacks<B, H, S>
{
    fn limits(&self) -> RoomLimits {
        self.limits
    }

    fn opened(&self, room: RoomInner, ws: WebSocket, kept: Rc<Kept>) -> Boxed<Result<()>> {
        match &self.opened {
            Some(callback) => callback(
                context::Room::new(room.clone()),
                Connection {
                    room,
                    ws,
                    kept,
                    types: PhantomData,
                },
            ),
            None => done(),
        }
    }

    fn message(
        &self,
        room: RoomInner,
        ws: WebSocket,
        kept: Rc<Kept>,
        text: String,
    ) -> std::result::Result<Boxed<Result<()>>, WebSocketClose> {
        let message: B = read_websocket_message(&text)?;
        Ok(match &self.message {
            Some(callback) => callback(
                context::Room::new(room.clone()),
                Connection {
                    room,
                    ws,
                    kept,
                    types: PhantomData,
                },
                message,
            ),
            None => done(),
        })
    }

    fn closed(&self, room: RoomInner, kept: Rc<Kept>) -> Boxed<Result<()>> {
        match &self.closed {
            Some(callback) => {
                let members = room.members.clone();
                callback(context::Room::new(room), ClosedConnection { kept, members })
            }
            None => done(),
        }
    }

    fn from_handler(&self, room: RoomInner, text: String) -> Boxed<FromHandler> {
        let Some(callback) = &self.from_handler else {
            return Box::pin(async { FromHandler::NoCallback });
        };
        let Ok(message) = serde_json::from_str::<H>(&text) else {
            return Box::pin(async { FromHandler::NotOfTheType });
        };
        let called = callback(context::Room::new(room), message);
        Box::pin(async move {
            match called.await {
                Ok(()) => FromHandler::Done,
                Err(e) => FromHandler::Failed(e),
            }
        })
    }
}

/// One route of a manifest, without its types.
struct WebSocketEntry {
    id: &'static str,
    /// The constant's types: what a handler's constant is compared with
    types: TypeId,
    pattern: Pattern,
    choose: ChooseFn,
    only_for: Option<Vec<Member>>,
    limits: Vec<crate::Limit>,
    room: Rc<dyn RoomRoute>,
}

/// What a manifest carries of the routes' code: one with a WebSocket route (`App::websocket`), and one built for a
/// mode whose Worker exports the two classes ([`WEBSOCKET_CLASSES`]). Any other manifest has none, and the code of a
/// handshake is not in its Worker.
pub(crate) struct WebSocketHooks {
    /// Whether a room of this Worker can hold a connection: the Worker has the rooms' class. `false` where it has
    /// the record alone ([`REVOCATION_RECORD`]): the record can still receive session ends
    pub(crate) rooms: bool,
    /// The Gate's entry: the answer to a request at a route's URL, or `None` for a path that is no route's.
    pub(crate) answer: for<'a> fn(
        &'a App,
        &'a Request,
        &'a Env,
        &'a worker::Url,
        &'a str,
    )
        -> Option<Pin<Box<dyn Future<Output = Result<Response>> + 'a>>>,
    /// Stops the manifest (a panic, as the other checks of its routes) when a route of it has the shape of
    /// `pattern`, the path of something that answers GET and is registered after the route.
    pub(crate) refuse_same_shape: fn(&crate::route::RouteTrie, &str, &Pattern),
    /// The paths of a manifest's routes (`App::websockets`), as they are written, for the check of the manifest.
    pub(crate) paths: fn(u64) -> Vec<String>,
    /// The end of a session (its tag, its ID, its expiry, whether the session store did not show it, and whether the
    /// expiry is the one its cookie carried under the site's MAC): told to
    /// the user's record, which closes the session's connections and gives no later permission for it. Answers the
    /// state of the closing, or that the record did not record the end, and the value that goes on with it.
    #[allow(clippy::type_complexity)]
    pub(crate) session_ended: for<'a> fn(
        &'a Env,
        &'a str,
        &'a str,
        u64,
        bool,
        bool,
    ) -> Pin<
        Box<
            dyn Future<
                    Output = (
                        std::result::Result<Closing, crate::registry::EndRefused>,
                        String,
                    ),
                > + 'a,
        >,
    >,
    /// Goes on with the closing of an ended session's connections, from that value. `None`: not such a value.
    pub(crate) session_retry:
        for<'a> fn(&'a Env, &'a str) -> Pin<Box<dyn Future<Output = Option<Closing>> + 'a>>,
    /// A revocation of a user's sessions (the user ID, the operation ID if the caller has one, the time): answers
    /// the user's latest time of revocation, the state of the closing, and what became of the record's write of
    /// the time to the session store.
    #[allow(clippy::type_complexity)]
    pub(crate) user_revoked: for<'a> fn(
        &'a Env,
        &'a str,
        Option<&'a str>,
        u64,
    ) -> Pin<
        Box<dyn Future<Output = Told<members::RevokedAt, OperationRefused>> + 'a>,
    >,
}

static HOOKS: WebSocketHooks = WebSocketHooks {
    rooms: true,
    answer,
    refuse_same_shape,
    paths,
    session_ended: members::session_ended,
    session_retry: members::session_retry,
    user_revoked: members::user_revoked,
};

/// What the build gives a manifest whose mode has Hermet's two classes in its Worker (`Generated::websocket_classes`).
/// With it the end of a session is told to the record of the user's connections whether or not the manifest
/// registers a route: a room can still hold the connections of a route that was taken out of the manifest, and they
/// must not outlast their session.
#[doc(hidden)]
pub struct WebSocketClasses(pub(crate) &'static WebSocketHooks);

/// The one value of [`WebSocketClasses`]: the build's generated code names it.
#[doc(hidden)]
pub static WEBSOCKET_CLASSES: WebSocketClasses = WebSocketClasses(&HOOKS);

/// What a manifest carries in a mode whose Worker has the record and not the rooms (`Worker::revocation_record`
/// without WebSocket routes). Both session ends and user revocations reach the record.
static RECORD_HOOKS: WebSocketHooks = WebSocketHooks {
    rooms: false,
    answer: |_, _, _, _, _| None,
    refuse_same_shape: |_, _, _| {},
    paths: |_| Vec::new(),
    session_ended: members::session_ended,
    session_retry: members::session_retry,
    user_revoked: members::user_revoked,
};

/// What the build gives a manifest whose mode has the record alone (`Generated::websocket_classes`).
#[doc(hidden)]
pub static REVOCATION_RECORD: WebSocketClasses = WebSocketClasses(&RECORD_HOOKS);

fn answer<'a>(
    app: &'a App,
    req: &'a Request,
    env: &'a Env,
    url: &'a worker::Url,
    path: &'a str,
) -> Option<Pin<Box<dyn Future<Output = Result<Response>> + 'a>>> {
    let (entry, params) = find(app, path)?;
    Some(Box::pin(connect(app, entry, params, req, env, url, path)))
}

fn refuse_same_shape(trie: &crate::route::RouteTrie, kind: &str, pattern: &Pattern) {
    if let Some(entry) = trie.find_same_shape(pattern) {
        let source = ROUTES.with(|all| all.borrow()[entry].pattern.source());
        panic!("{kind} path {} has the same shape as the WebSocket route {source}, declared earlier (one of the two would never be selected)", pattern.source());
    }
}

/// The most routes one manifest can have: a manifest keeps which routes are its own as one bit each.
const ROUTES_MAX: usize = 64;

thread_local! {
    /// Every route registered in this Worker instance. The Gate builds the manifest anew for each request, and the
    /// route it registers then is the one already here: an `App` holds which of these are its own
    /// (`App::websockets`, a bit per entry), so that nothing of the routes has to be freed with it.
    static ROUTES: RefCell<Vec<Rc<WebSocketEntry>>> = const { RefCell::new(Vec::new()) };
}

/// Adds a route to a manifest whose routes so far are `own`. Returns the manifest's routes with the new one, the
/// entry index in `ROUTES`, and the Gate's entries. Stops at startup if the manifest has a route with the same ID already.
pub(crate) fn register<B, H, S>(
    own: u64,
    at: WebSocketAt<B, H, S>,
) -> (u64, usize, &'static WebSocketHooks)
where
    B: DeserializeOwned + 'static,
    H: DeserializeOwned + 'static,
    S: 'static,
{
    let id = at.route.id;
    let types = TypeId::of::<WebSocketRoute<B, H, S>>();
    ROUTES.with(|all| {
        let mut all = all.borrow_mut();
        assert!(
            !all.iter().enumerate().any(|(i, e)| own & (1 << i) != 0 && e.id == id),
            "App::websocket: the WebSocket route ID {id:?} is registered twice (a route's ID names its rooms: give each route its own)"
        );
        let source = at.pattern.source();
        let entry = match all.iter().position(|e| e.id == id && e.types == types && e.pattern.source() == source) {
            Some(entry) => entry,
            None => {
                assert!(all.len() < ROUTES_MAX, "App::websocket: a manifest has at most {ROUTES_MAX} WebSocket routes");
                all.push(Rc::new(WebSocketEntry { id, types, pattern: at.pattern, choose: at.choose, only_for: at.only_for, limits: at.limits, room: Rc::new(at.callbacks) }));
                all.len() - 1
            }
        };
        (own | (1 << entry), entry, &HOOKS)
    })
}

/// The routes of a manifest.
fn routes_of(own: u64) -> Vec<Rc<WebSocketEntry>> {
    ROUTES.with(|all| {
        all.borrow()
            .iter()
            .enumerate()
            .filter(|(i, _)| own & (1 << i) != 0)
            .map(|(_, e)| e.clone())
            .collect()
    })
}

fn paths(own: u64) -> Vec<String> {
    routes_of(own)
        .iter()
        .map(|entry| entry.pattern.source())
        .collect()
}

/// The WebSocket route for `path`, with the path's values. Among the routes the one whose fixed segment comes first
/// wins, and a GET API, a page or a file that would win over it by the same rule keeps the path.
fn find(app: &App, path: &str) -> Option<(Rc<WebSocketEntry>, RouteParams)> {
    let (entry_idx, params) = app.core.websocket_trie.lookup(path)?;
    let entry = ROUTES.with(|all| all.borrow()[entry_idx].clone());
    if app
        .get_pattern_for(path)
        .is_some_and(|other| other.beats(&entry.pattern))
    {
        return None;
    }
    Some((entry, params))
}

/// The namespace of one of Hermet's two classes, or `None` in a Worker that has no binding to it. `hermet-config`
/// writes the two bindings for a mode whose routes are on and for one whose routes are stopped with their data kept,
/// so a binding does not say that the routes are on: [`routes_on`] does.
pub(crate) fn namespace(env: &Env, binding: &str) -> Option<worker::ObjectNamespace> {
    let found =
        worker::js_sys::Reflect::get(env, &worker::wasm_bindgen::JsValue::from(binding)).ok()?;
    if found.is_undefined() || found.is_null() {
        return None;
    }
    env.durable_object(binding).ok()
}

fn rooms(env: &Env) -> Option<worker::ObjectNamespace> {
    namespace(env, WEBSOCKET_ROOM_BINDING)
}

/// Whether the WebSocket routes are on where this runs: the variable `hermet-config` writes for the mode says so
/// ([`WEBSOCKET_STATE_BINDING`]). With any other value, or without the variable, the routes are stopped: the Gate
/// refuses handshakes, a handler's send reaches no callback, and a room closes the connections it holds. What ends
/// a member's connections does not ask this: the end of a session reaches the record and the rooms in both states.
pub(crate) fn routes_on(env: &Env) -> bool {
    let found = worker::js_sys::Reflect::get(
        env,
        &worker::wasm_bindgen::JsValue::from(WEBSOCKET_STATE_BINDING),
    )
    .ok();
    websocket_state_on(found.and_then(|state| state.as_string()).as_deref())
}

/// What a value of [`WEBSOCKET_STATE_BINDING`] says: the routes are on with the one word, and stopped with any other
/// value and with none. A Worker whose state cannot be read passes nothing on.
pub(crate) fn websocket_state_on(state: Option<&str>) -> bool {
    state == Some(WEBSOCKET_STATE_ENABLED)
}

/// The Gate's part of a handshake: where it comes from, the site's function, and the pass to the room's object.
async fn connect(
    app: &App,
    entry: Rc<WebSocketEntry>,
    params: RouteParams,
    req: &Request,
    env: &Env,
    url: &worker::Url,
    path: &str,
) -> Result<Response> {
    let headers = req.headers();
    // A plain GET of the route's URL: there is nothing to show
    if !headers
        .get("upgrade")?
        .is_some_and(|u| u.eq_ignore_ascii_case("websocket"))
        || req.method() != Method::Get
    {
        return runtime::plain(426, "Upgrade Required");
    }
    let (site, origin) = (headers.get("sec-fetch-site")?, headers.get("origin")?);
    if !crate::websocket_origin_allowed(
        site.as_deref(),
        origin.as_deref(),
        &url.origin().ascii_serialization(),
    ) {
        console_warn!("WebSocket handshake at {path} refused: it does not come from a page of this site (sec-fetch-site={site:?} origin={origin:?})");
        return runtime::plain(403, "Forbidden");
    }
    let rooms = match rooms(env) {
        Some(rooms) if routes_on(env) => rooms,
        _ => {
            console_warn!("WebSocket handshake at {path} refused: the WebSocket routes are not on in this mode (cloudflare.rs: .websockets(WebSockets::Enabled)); 503");
            return runtime::plain(503, "Service Unavailable");
        }
    };
    let cookie_header = headers.get("cookie")?;
    let read_at = runtime::now_ms();
    let (cookie, session) =
        runtime::load_session(app.core.sessions.as_deref(), env, cookie_header.as_deref()).await?;
    // Who may connect, then the route's limits: as on a GET API
    if let Some(refused) =
        runtime::refuse_by_member(app, path, entry.only_for.as_deref(), session.as_ref(), None)?
    {
        return Ok(refused);
    }
    if !entry.limits.is_empty() {
        let ip = if runtime::limits_by_client(&entry.limits) {
            headers.get("cf-connecting-ip")?
        } else {
            None
        };
        // Counted for the route as it is registered (`/rooms/{room}/ws`), whatever the values in the path are
        if let Some(refused) = runtime::refuse_by_limit(
            env,
            "GET",
            &entry.pattern.source(),
            &entry.limits,
            session.as_ref().map(|s| s.user.id.as_str()),
            ip.as_deref(),
        )
        .await?
        {
            return Ok(refused);
        }
    }
    // A handshake with a session is registered at the user's record before the site's function runs: permission
    // for one connection, in an order with the end of the session and with the closing of the user's connections
    let member = match (&session, &cookie) {
        (Some(session), Some(cookie)) => {
            let Some((created_ms, expires_ms)) = cookie.times else {
                console_error!("WebSocket handshake at {path}: a session without its times; 500");
                return runtime::plain(500, "Internal Server Error");
            };
            let name = crate::session_ref(&cookie.id);
            match members::register(env, &cookie.tag, &name, created_ms, expires_ms, entry.id).await
            {
                Told::Done(registered) => Some(KeptMember {
                    key_number: Some(cookie.key_number),
                    user: session.user.id.clone(),
                    tag: cookie.tag.clone(),
                    member: session.member.name().to_string(),
                    session: name,
                    created_ms,
                    expires_ms,
                    // The Gate read the session and its two markers for this handshake, after this time
                    checked_ms: read_at,
                    ended: false,
                    number: registered.number,
                    deadline_ms: registered.deadline_ms,
                    // The room sets them when it accepts the connection
                    entered: 0,
                    lifetime: 0,
                }),
                Told::Refused(refused) => {
                    console_warn!("WebSocket handshake at {path} refused: the session can no longer be used ({refused:?}); 401");
                    return runtime::plain(401, "Unauthorized");
                }
                Told::Unbound => {
                    console_error!("WebSocket handshake at {path} refused: this Worker has no binding to the record of the user's connections; 503");
                    return runtime::plain(503, "Service Unavailable");
                }
                Told::Unreachable(e) => {
                    console_error!("WebSocket handshake at {path} refused: the record of the user's connections could not be asked ({e}); 503");
                    return runtime::plain(503, "Service Unavailable");
                }
            }
        }
        _ => None,
    };
    let deps = GetDeps::new(app.bindings(env), cookie_header);
    let kept = Kept {
        messages: None,
        id: hex(&runtime::random_16()?),
        params: params.pairs().to_vec(),
        member,
    };
    let room = match (entry.choose)(context::WebSocket::new(deps, session, params)).await {
        Ok(room) => room,
        Err(reject) => return runtime::reject_response(path, reject),
    };
    let name = match websocket_object_name(entry.id, &room.0) {
        Ok(name) => name,
        Err(e) => {
            console_warn!("WebSocket handshake at {path} refused: {e}; 404");
            return runtime::plain(404, "Not Found");
        }
    };
    let kept = serde_json::to_string(&kept).map_err(|e| Error::RustError(e.to_string()))?;
    if kept.len() > KEPT_MAX {
        console_warn!("WebSocket handshake at {path} refused: the route's values are {} bytes with the connection's ID, over the {KEPT_MAX} kept with a connection; 400", kept.len());
        return runtime::plain(400, "Bad Request");
    }
    // A request of the Gate's own: nothing the browser sent travels in it, so what the room learns about the
    // connection is what the Gate wrote
    let to = format!("{ROOM_ORIGIN}/connect");
    let upgrade = worker::Headers::new();
    upgrade.set("upgrade", "websocket")?;
    upgrade.set(CONNECTION_HEADER, &encode_connection(&kept))?;
    let mut init = RequestInit::new();
    init.with_headers(upgrade);
    let answer = rooms
        .get_by_name(&name)?
        .fetch_with_request(Request::new_with_init(to.as_str(), &init)?)
        .await?;
    let status = answer.status_code();
    match answer.websocket() {
        // A new 101 around the room's socket: the headers of the room's own answer cannot be changed, and a
        // middleware's `after` adds to this one
        Some(socket) if status == 101 => Response::from_websocket(socket),
        // The room did not accept a member's connection: the record or the room refuses it (the session ended, or
        // the user was taken out of the room, while the handshake was on its way)
        _ if status == 401 => {
            console_warn!("WebSocket handshake at {path} refused by the room: the session can no longer be used; 401");
            runtime::plain(401, "Unauthorized")
        }
        _ if status == 403 => {
            console_warn!("WebSocket handshake at {path} refused by the room: the connection's permission is no longer good; 403");
            runtime::plain(403, "Forbidden")
        }
        _ if status == 429 => runtime::plain(429, "Too Many Requests"),
        // Only the Gate builds /connect. A pre-header room rejects this upgrade with 400.
        // The browser can try a fresh handshake after rollout. Never resend metadata in the URL.
        _ if status == 400 => {
            console_warn!("WebSocket handshake at {path}: the room rejected the internal upgrade (400), possibly during a deploy; 503");
            runtime::plain(503, "Service Unavailable")
        }
        _ if status == 503 => {
            console_warn!("WebSocket handshake at {path} refused: the room could not confirm access to route {:?} on this version (503)", entry.id);
            runtime::plain(503, "Service Unavailable")
        }
        _ => {
            console_error!("WebSocket handshake at {path}: the room's object answered {status} without a WebSocket; 500");
            runtime::plain(500, "Internal Server Error")
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What a handler's send to a room was refused for, or how it failed.
#[derive(Debug)]
pub enum WebSocketSendError {
    /// The message is over [`WEBSOCKET_MESSAGE_MAX`] as JSON. The room was not called
    TooLarge(MessageTooLarge),
    /// The room's name is over [`WEBSOCKET_ROOM_NAME_MAX`]. No room was called
    RoomNameTooLong(RoomNameTooLong),
    /// The value could not be written as JSON. The room was not called
    NotJson(String),
    /// The constant is not a route of this Worker's manifest (`App::websocket`). The room was not called
    NotRegistered,
    /// The WebSocket routes are not on where this ran: the mode has them stopped (`WebSockets::DisabledKeepData`),
    /// or the room runs a version that has. The message reached no callback, and from a stopped mode no room was
    /// called
    Stopped,
    /// The route has no callback for messages from handlers ([`WebSocketAt::from_handler`])
    NoCallback,
    /// The room's callback answered an error. It is in the room's log
    CallbackFailed,
    /// The room's object could not be called, or did not answer as a room
    Unreachable(String),
}

impl std::fmt::Display for WebSocketSendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WebSocketSendError::TooLarge(e) => e.fmt(f),
            WebSocketSendError::RoomNameTooLong(e) => e.fmt(f),
            WebSocketSendError::NotJson(e) => {
                write!(f, "the message could not be written as JSON: {e}")
            }
            WebSocketSendError::NotRegistered => f.write_str(
                "the WebSocket route is not registered in the manifest (App::websocket)",
            ),
            WebSocketSendError::Stopped => {
                f.write_str("the WebSocket routes are not on in this mode")
            }
            WebSocketSendError::NoCallback => f.write_str(
                "the WebSocket route has no callback for messages from handlers (from_handler)",
            ),
            WebSocketSendError::CallbackFailed => {
                f.write_str("the room's callback answered an error")
            }
            WebSocketSendError::Unreachable(e) => write!(f, "the room could not be called: {e}"),
        }
    }
}

impl std::error::Error for WebSocketSendError {}

impl From<WebSocketSendError> for Error {
    fn from(e: WebSocketSendError) -> Self {
        Error::RustError(e.to_string())
    }
}

/// A room of a route, named from a handler (`Deps::room`): where the handler sends.
pub struct RoomCall<FromHandler> {
    env: Env,
    route_id: &'static str,
    registered: bool,
    room: String,
    types: PhantomData<fn(FromHandler)>,
}

/// The room `room` of `route`, for a handler: what `Deps::room` and its like on the other handlers' types answer.
/// `own`: the routes of the handler's manifest (`App::websockets`). A route that only another manifest of this Worker
/// instance registered is not registered here.
pub(crate) fn room_call<B: 'static, H: 'static, S: 'static>(
    env: &Env,
    own: u64,
    route: WebSocketRoute<B, H, S>,
    room: &str,
) -> RoomCall<H> {
    room_call_with(env.clone(), own, route, room)
}

fn room_call_with<B: 'static, H: 'static, S: 'static>(
    env: Env,
    own: u64,
    route: WebSocketRoute<B, H, S>,
    room: &str,
) -> RoomCall<H> {
    let types = TypeId::of::<WebSocketRoute<B, H, S>>();
    let registered = ROUTES.with(|all| {
        all.borrow()
            .iter()
            .enumerate()
            .any(|(i, e)| own & (1 << i) != 0 && e.id == route.id && e.types == types)
    });
    RoomCall {
        env,
        route_id: route.id,
        registered,
        room: room.to_string(),
        types: PhantomData,
    }
}

impl<H: Serialize> RoomCall<H> {
    /// Sends a message to the room, where the route's `from_handler` callback receives it. `Ok` says that the
    /// callback succeeded; it says nothing of how many connections the room has, and a room with none succeeds when
    /// its callback did.
    ///
    /// Refused before the room is called: a message over [`WEBSOCKET_MESSAGE_MAX`], a room name over
    /// [`WEBSOCKET_ROOM_NAME_MAX`], a constant that is not registered as a route, and a mode whose routes are stopped.
    pub async fn send(&self, message: &H) -> std::result::Result<(), WebSocketSendError> {
        if !self.registered {
            return Err(WebSocketSendError::NotRegistered);
        }
        let text = write_message(message).map_err(|e| match e {
            RoomSendError::TooLarge(e) => WebSocketSendError::TooLarge(e),
            RoomSendError::NotJson(e) => WebSocketSendError::NotJson(e),
        })?;
        let name = websocket_object_name(self.route_id, &self.room)
            .map_err(WebSocketSendError::RoomNameTooLong)?;
        // The state first: a stopped mode has the binding too, and calls no room for a message
        if !routes_on(&self.env) {
            return Err(WebSocketSendError::Stopped);
        }
        let rooms = rooms(&self.env).ok_or(WebSocketSendError::Stopped)?;
        let unreachable = |e: Error| WebSocketSendError::Unreachable(e.to_string());
        let mut init = RequestInit::new();
        init.with_method(Method::Post)
            .with_body(Some(worker::wasm_bindgen::JsValue::from_str(&text)));
        let request =
            Request::new_with_init(&format!("{ROOM_ORIGIN}/send"), &init).map_err(unreachable)?;
        let answer = rooms
            .get_by_name(&name)
            .map_err(unreachable)?
            .fetch_with_request(request)
            .await
            .map_err(unreachable)?;
        match answer.status_code() {
            204 => Ok(()),
            503 => Err(WebSocketSendError::Stopped),
            501 => Err(WebSocketSendError::NoCallback),
            500 => Err(WebSocketSendError::CallbackFailed),
            status => Err(WebSocketSendError::Unreachable(format!(
                "the room's object answered {status}"
            ))),
        }
    }
}

/// Why `disconnect_member` closed nothing, or how it failed. An error does not say whether the operation was saved: a
/// call under the same operation ID goes on with it if it was, and fixes it then if it was not.
#[derive(Debug)]
pub enum DisconnectError {
    /// The constant is not a route of this Worker's manifest (`App::websocket`). Nothing was called
    NotRegistered,
    /// The room's name is over [`WEBSOCKET_ROOM_NAME_MAX`]. Nothing was called
    RoomNameTooLong(RoomNameTooLong),
    /// The operation ID was not accepted: it is not of now, it is past its 24 hours, or it named another operation
    /// of this user before. Nothing was closed by this call
    Operation(OperationRefused),
    /// The record of the user's connections could not be called, or did not answer as one
    Unreachable(String),
}

impl std::fmt::Display for DisconnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DisconnectError::NotRegistered => f.write_str(
                "the WebSocket route is not registered in the manifest (App::websocket)",
            ),
            DisconnectError::RoomNameTooLong(e) => e.fmt(f),
            DisconnectError::Operation(e) => e.fmt(f),
            DisconnectError::Unreachable(e) => write!(
                f,
                "the record of the user's connections could not be called: {e}"
            ),
        }
    }
}

impl std::error::Error for DisconnectError {}

impl From<DisconnectError> for Error {
    fn from(e: DisconnectError) -> Self {
        Error::RustError(e.to_string())
    }
}

impl<H> RoomCall<H> {
    /// Closes the connections one user has in this room, for every session of theirs, and keeps one that is on its
    /// way from opening. The session is not ended, and the user's connections in other rooms stay.
    ///
    /// **The site first updates who may enter, then calls this.** The route's function has to decide a later
    /// handshake from the update, in a store that answers with what was written (D1, not Workers KV). What this
    /// closes is every connection the user was permitted before the call; one permitted after it is the function's
    /// to refuse.
    ///
    /// `operation` names this closing: the site makes the ID and saves it before the first call
    /// ([`OperationId::generate`]), and calls again under the same ID when the answer was `Pending` or an error. A
    /// call under the same ID goes on with what the first one fixed and closes nothing permitted since: let the
    /// user in again only after `Complete` or `Pending` came back under that ID.
    ///
    /// - `Complete`: the room has closed the user's connections and refuses one that arrives late.
    /// - `Pending`: the operation is saved and the room has not confirmed. Call again under the same ID.
    /// - An error: see [`DisconnectError`].
    ///
    /// It answers the same in a mode whose routes are stopped (`WebSockets::DisabledKeepData`): the record is
    /// reached there as well, and a room that is told closes what it holds.
    ///
    /// While this closes a room of a route, a handshake of the same user for another room of that route can be
    /// refused once (403); a connection that is open there is not touched.
    pub async fn disconnect_member(
        &self,
        user: &crate::User,
        operation: &OperationId,
    ) -> std::result::Result<Closing, DisconnectError> {
        if !self.registered {
            return Err(DisconnectError::NotRegistered);
        }
        websocket_object_name(self.route_id, &self.room)
            .map_err(DisconnectError::RoomNameTooLong)?;
        let room = RoomRef {
            route: self.route_id.to_string(),
            room: self.room.clone(),
        };
        match members::disconnect(&self.env, &user.id, operation.as_str(), room).await {
            Told::Done(closing) => Ok(closing),
            Told::Unbound => Err(DisconnectError::Unreachable(
                "this Worker has no binding to the record".into(),
            )),
            Told::Refused(refused) => Err(DisconnectError::Operation(refused)),
            Told::Unreachable(e) => Err(DisconnectError::Unreachable(e)),
        }
    }

    /// For Hermet's own tests: makes this room fail in a chosen way.
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub async fn test_fault(&self, fault: &str) -> Result<()> {
        let name = websocket_object_name(self.route_id, &self.room)
            .map_err(|e| Error::RustError(e.to_string()))?;
        let rooms = rooms(&self.env)
            .ok_or_else(|| Error::RustError("the WebSocket routes are not on".into()))?;
        let mut init = RequestInit::new();
        init.with_method(Method::Post)
            .with_body(Some(worker::wasm_bindgen::JsValue::from_str(fault)));
        rooms
            .get_by_name(&name)?
            .fetch_with_request(Request::new_with_init(
                &format!("{ROOM_ORIGIN}/test-fault"),
                &init,
            )?)
            .await?;
        Ok(())
    }

    /// For Hermet's own tests: the times (Unix milliseconds) at which this room lost a notice under the fault
    /// `lose-notices`, in the order they came. Setting a fault empties the list.
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub async fn test_lost_notices(&self) -> Result<Vec<u64>> {
        let name = websocket_object_name(self.route_id, &self.room)
            .map_err(|e| Error::RustError(e.to_string()))?;
        let rooms = rooms(&self.env)
            .ok_or_else(|| Error::RustError("the WebSocket routes are not on".into()))?;
        let mut answer = rooms
            .get_by_name(&name)?
            .fetch_with_request(Request::new(
                &format!("{ROOM_ORIGIN}/test-lost"),
                Method::Get,
            )?)
            .await?;
        serde_json::from_str(&answer.text().await?).map_err(|e| Error::RustError(e.to_string()))
    }

    /// For Hermet's own tests: the number of keys this room read from the session KV in each check of its members'
    /// sessions, in the order of the checks. Setting a fault empties the list.
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub async fn test_checks(&self) -> Result<Vec<usize>> {
        let name = websocket_object_name(self.route_id, &self.room)
            .map_err(|e| Error::RustError(e.to_string()))?;
        let rooms = rooms(&self.env)
            .ok_or_else(|| Error::RustError("the WebSocket routes are not on".into()))?;
        let mut answer = rooms
            .get_by_name(&name)?
            .fetch_with_request(Request::new(
                &format!("{ROOM_ORIGIN}/test-checks"),
                Method::Get,
            )?)
            .await?;
        serde_json::from_str(&answer.text().await?).map_err(|e| Error::RustError(e.to_string()))
    }

    /// For Hermet's own tests: the number of times this room deserialized a socket's `Kept` attachment since a fault
    /// was last set on it.
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub async fn test_deserializations(&self) -> Result<usize> {
        let name = websocket_object_name(self.route_id, &self.room)
            .map_err(|e| Error::RustError(e.to_string()))?;
        let rooms = rooms(&self.env)
            .ok_or_else(|| Error::RustError("the WebSocket routes are not on".into()))?;
        let mut answer = rooms
            .get_by_name(&name)?
            .fetch_with_request(Request::new(
                &format!("{ROOM_ORIGIN}/test-deserializations"),
                Method::Get,
            )?)
            .await?;
        serde_json::from_str(&answer.text().await?).map_err(|e| Error::RustError(e.to_string()))
    }

    /// For Hermet's own tests: the number of times this room queried `runtime::cookie_key` across JS FFI since a fault
    /// was last set on it.
    #[cfg(feature = "test-faults")]
    #[doc(hidden)]
    pub async fn test_key_lookups(&self) -> Result<usize> {
        let name = websocket_object_name(self.route_id, &self.room)
            .map_err(|e| Error::RustError(e.to_string()))?;
        let rooms = rooms(&self.env)
            .ok_or_else(|| Error::RustError("the WebSocket routes are not on".into()))?;
        let mut answer = rooms
            .get_by_name(&name)?
            .fetch_with_request(Request::new(
                &format!("{ROOM_ORIGIN}/test-key-lookups"),
                Method::Get,
            )?)
            .await?;
        serde_json::from_str(&answer.text().await?).map_err(|e| Error::RustError(e.to_string()))
    }
}

/// What the class `HermetWebSocketRoom` does: one object is one room of one route.
///
/// The object accepts the connections the Gate passes on, so that it can sleep between messages (the Hibernation
/// API), and calls the callbacks of the route whose ID its own name carries.
///
/// A member's connection is accepted after the record of that user has been asked, and is closed by a notice of the
/// record's (the session ended, the user was taken out of this room) or by the room's alarm at the session's expiry.
/// The alarm is Hermet's.
#[doc(hidden)]
pub struct WebSocketRoomObject {
    state: Rc<State>,
    env: Env,
    /// The site's manifest
    app: fn() -> Rc<App>,
    /// What this room reads from the manifest: the declared member types, and the route of this room (`None`: the
    /// manifest has no such route)
    #[allow(clippy::type_complexity)]
    route: OnceCell<(
        Rc<[Member]>,
        Option<Rc<runtime::Sessions>>,
        Option<Rc<WebSocketEntry>>,
    )>,
    /// When a check of the members' sessions last could not read a marker (`check_members`)
    check_failed: Rc<Cell<u64>>,
    /// The notices confirmed since this object started. A connection that is being accepted while a notice arrives
    /// looks here, without a wait; the storage has the same for an object that started again
    recent: RefCell<Vec<Refusal>>,
    /// The sessions of which a connection is being accepted now, by user tag and session: how many, and the highest
    /// number of a use that a connection of the session which closed meanwhile carried (`Departure`). The room
    /// tells the record nothing of such a session's leaving while one is being accepted. In memory only: an object
    /// accepts nothing while it is asleep or after it started again
    entering: RefCell<std::collections::HashMap<(String, String), (u32, Entered)>>,
    /// Per-room-object cache of session key validity booleans (shared with `RoomInner`)
    session_keys: Rc<SessionKeyCache>,
    /// Per-room-object write-through cache of parsed `Kept` socket attachments (shared with `RoomInner`)
    attachments: Rc<AttachmentCache>,
    #[cfg(feature = "test-faults")]
    fail_next_clear: Cell<bool>,
    #[cfg(feature = "test-faults")]
    deserializations: Rc<Cell<usize>>,
}

/// How a record's refusal is answered: 401 where the session can no longer be used, 403 where the registration is no
/// longer good.
fn refused_status(refused: Refused) -> u16 {
    match refused {
        Refused::SessionEnded | Refused::SessionExpired => 401,
        Refused::Unknown | Refused::Used | Refused::Void | Refused::Late => 403,
    }
}

fn refusal(status: u16) -> Result<Response> {
    Response::error(
        if status == 401 {
            "Unauthorized"
        } else {
            "Forbidden"
        },
        status,
    )
}

impl WebSocketRoomObject {
    pub fn new(state: State, env: Env, app: fn() -> Rc<App>) -> Self {
        WebSocketRoomObject {
            state: Rc::new(state),
            env,
            app,
            route: OnceCell::new(),
            check_failed: Rc::default(),
            recent: RefCell::new(Vec::new()),
            entering: RefCell::default(),
            session_keys: Rc::default(),
            attachments: Rc::new(AttachmentCache::new()),
            #[cfg(feature = "test-faults")]
            fail_next_clear: Cell::new(false),
            #[cfg(feature = "test-faults")]
            deserializations: Rc::default(),
        }
    }

    fn kept_of(&self, ws: &WebSocket) -> Option<Rc<Kept>> {
        self.attachments.get_or_load(
            ws,
            #[cfg(feature = "test-faults")]
            &self.deserializations,
        )
    }

    /// What the room keeps of the notices it has confirmed.
    async fn stored_refusals(&self) -> Result<Vec<Refusal>> {
        match self.state.storage().get::<String>(REFUSALS_KEY).await? {
            Some(text) => serde_json::from_str(&text).map_err(|e| {
                Error::RustError(format!(
                    "the room's list of refused connections cannot be read: {e}"
                ))
            }),
            None => Ok(Vec::new()),
        }
    }

    /// Sets the room's alarm for `at_ms`, unless it is set for an earlier time already.
    async fn alarm_by(&self, at_ms: u64) -> Result<()> {
        let storage = self.state.storage();
        if storage
            .get_alarm()
            .await?
            .is_none_or(|set| set as u64 > at_ms)
        {
            storage.set_alarm(members::alarm_at(at_ms)).await?;
        }
        Ok(())
    }

    #[cfg(feature = "test-faults")]
    async fn test_fault(&self) -> String {
        test_fault_of(&self.state).await
    }

    /// The checks of a member's connection before the room accepts it: the record is asked, which uses the
    /// registration up, and then the room looks at what it was told itself and at the two times. `Ok`: the number
    /// the record gave the use (0 from a record that gives none). `Err`: the answer that refuses the connection,
    /// with the number when the record had given one.
    async fn refuse_member(
        &self,
        room: &RoomInner,
        member: &KeptMember,
    ) -> Result<std::result::Result<Entered, (Response, Entered)>> {
        let own = RoomRef {
            route: room.route_id.to_string(),
            room: room.name.to_string(),
        };
        let entered = match members::use_registration(&self.env, &member.tag, member.number, own)
            .await
        {
            Told::Done(entered) => entered.unwrap_or_default(),
            Told::Refused(refused) => {
                console_warn!("WebSocket route {:?}, room {:?}: a connection is not accepted: the record refuses it ({refused:?})", room.route_id, &*room.name);
                return Ok(Err((refusal(refused_status(refused))?, Entered::default())));
            }
            Told::Unbound => {
                return Ok(Err((
                    Response::error("Service Unavailable", 503)?,
                    Entered::default(),
                )))
            }
            Told::Unreachable(e) => {
                console_error!("WebSocket route {:?}, room {:?}: a connection is not accepted: the record could not be asked ({e})", room.route_id, &*room.name);
                return Ok(Err((
                    Response::error("Service Unavailable", 503)?,
                    Entered::default(),
                )));
            }
        };
        let refused = |status: u16| refusal(status).map(|response| Err((response, entered)));
        #[cfg(feature = "test-faults")]
        if let Some(ms) = self
            .test_fault()
            .await
            .strip_prefix("slow-accept:")
            .and_then(|ms| ms.parse::<u64>().ok())
        {
            worker::Delay::from(std::time::Duration::from_millis(ms)).await;
        }
        // An earlier alarm can run while we wait for the record. Arm this one after that
        // wait, while the remaining work before acceptance uses only this object's storage.
        let expires_ms = member.expires_at(room.ttl_secs());
        if expires_ms <= runtime::now_ms() {
            return refused(401);
        }
        self.alarm_by(expires_ms).await?;
        // A notice can have come while the record was asked: the registration was used before the end, and the
        // room was told to refuse what it covers. Nothing waits between this look and the accepting
        let stored = self.stored_refusals().await?;
        let now = runtime::now_ms();
        let recent = self.recent.borrow();
        if let Some(told) = stored.iter().chain(recent.iter()).find(|told| {
            told.until_ms >= now && told.covers(&member.tag, &member.session, member.number)
        }) {
            console_warn!("WebSocket route {:?}, room {:?}: a connection is not accepted: the room was told to refuse it ({:?})", room.route_id, &*room.name, told.reason);
            return refused(if told.reason == Reason::SessionEnded {
                401
            } else {
                403
            });
        }
        if now > member.deadline_ms {
            console_warn!("WebSocket route {:?}, room {:?}: a connection is not accepted: its registration's 30 seconds are over", room.route_id, &*room.name);
            return refused(403);
        }
        if now >= expires_ms {
            return refused(401);
        }
        Ok(Ok(entered))
    }

    /// A connection of a member's session is being accepted from now on (`entering`).
    fn begin_entering(&self, key: &(String, String)) {
        self.entering.borrow_mut().entry(key.clone()).or_default().0 += 1;
    }

    /// The highest number of a use that a connection of the session which closed meanwhile carried, for a connection
    /// being accepted now: it carries it on, and it is not looked at again.
    fn take_entering_number(&self, key: &(String, String)) -> Entered {
        self.entering
            .borrow_mut()
            .get_mut(key)
            .map_or(Entered::default(), |entering| {
                std::mem::take(&mut entering.1)
            })
    }

    /// The acceptance of a connection ended (accepted or refused). Answers the number that a connection which closed
    /// meanwhile carried, when no other is being accepted to carry it on; 0 otherwise.
    fn end_entering(&self, key: &(String, String)) -> Entered {
        let mut entering = self.entering.borrow_mut();
        let Some(entry) = entering.get_mut(key) else {
            return Entered::default();
        };
        entry.0 = entry.0.saturating_sub(1);
        if entry.0 > 0 {
            return Entered::default();
        }
        entering
            .remove(key)
            .map_or(Entered::default(), |entry| entry.1)
    }

    /// A member's connection is gone from the room (closed, failed, or refused after the record gave its use a
    /// number), and `seen` is the highest number of a use it carried. When another connection of the session is
    /// still in the room, that one carries the number on; when one is being accepted, the number waits for it.
    /// Otherwise the room is to tell the record that the session left (`Some`, sent by [`Departure::tell`]). Nothing
    /// in here waits: what it looked at cannot change before it is done.
    fn departure(
        &self,
        room: &RoomInner,
        tag: &str,
        session: &str,
        seen: Entered,
    ) -> Option<Departure> {
        let mut remaining = Vec::new();
        let mut highest = seen;
        for ws in self
            .state
            .get_websockets_with_tag(&format!("{TAG_USER}{tag}"))
        {
            let Some(kept) = self.kept_of(&ws) else {
                continue;
            };
            if let Some(member) = kept
                .member
                .as_ref()
                .filter(|member| member.session == session)
            {
                highest = later(highest, member.seen());
                remaining.push((ws, kept));
            }
        }
        if !remaining.is_empty() {
            for (ws, mut kept) in remaining {
                // A connection the end of its session closed tells nothing, and is not given a number to tell
                let open = |member: &&mut KeptMember| {
                    member.seen() != highest && !(member.ended && member.entered == 0)
                };
                if let Some(member) = Rc::make_mut(&mut kept).member.as_mut().filter(open) {
                    (member.entered, member.lifetime) = (highest.number, highest.lifetime);
                    // A write that fails leaves that connection a lower number to tell, and the record keeps the room
                    if let Ok(text) = serde_json::to_string(kept.as_ref()) {
                        if ws.serialize_attachment(text).is_ok() {
                            self.attachments.put(&ws, kept);
                        }
                    }
                }
            }
            return None;
        }
        if let Some(entering) = self
            .entering
            .borrow_mut()
            .get_mut(&(tag.to_string(), session.to_string()))
        {
            entering.1 = later(entering.1, seen);
            return None;
        }
        (seen.number > 0).then(|| Departure {
            room: RoomRef {
                route: room.route_id.to_string(),
                room: room.name.to_string(),
            },
            tag: tag.to_string(),
            session: session.to_string(),
            upto: seen,
        })
    }

    /// A notice of a user's record: close the connections it covers, and refuse one of them that arrives late. The
    /// answer 204 is the room's confirmation; it is given once both are done and saved.
    async fn close_notice(&self, req: &mut Request) -> Result<Response> {
        let name = self.state.id().name().unwrap_or_default();
        let Some((route_id, room)) = websocket_object_name_parts(&name) else {
            return Response::error("Not Found", 404);
        };
        let Ok(RoomNotice { user, notice }) =
            serde_json::from_str::<RoomNotice>(&req.text().await?)
        else {
            return Response::error("Bad Request", 400);
        };
        if notice.room.route != route_id || notice.room.room != room {
            return Response::error("Bad Request", 400);
        }
        #[cfg(feature = "test-faults")]
        if matches!(
            self.test_fault().await.as_str(),
            "lose-notices" | "lose-notices-and-check-every-send"
        ) {
            let storage = self.state.storage();
            let mut lost: Vec<u64> = storage
                .get::<String>("hermet:test-lost")
                .await
                .ok()
                .flatten()
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default();
            lost.push(runtime::now_ms());
            storage
                .put(
                    "hermet:test-lost",
                    serde_json::to_string(&lost).unwrap_or_default(),
                )
                .await?;
            return Response::error("test fault: the notice is lost", 500);
        }
        let now = runtime::now_ms();
        let told = Refusal {
            user,
            sessions: notice.sessions,
            number: notice.number,
            until_ms: notice.refuse_until_ms,
            reason: notice.reason,
        };
        {
            let mut recent = self.recent.borrow_mut();
            recent.retain(|told| told.until_ms >= now);
            recent.push(told.clone());
        }
        let mut stored = self.stored_refusals().await?;
        stored.retain(|told| told.until_ms >= now);
        stored.push(told.clone());
        self.state
            .storage()
            .put(
                REFUSALS_KEY,
                serde_json::to_string(&stored).map_err(|e| Error::RustError(e.to_string()))?,
            )
            .await?;
        // The alarm drops the entry once the registrations it covers are past their time
        self.alarm_by(told.until_ms + 1).await?;
        let (code, reason) = match told.reason {
            Reason::SessionEnded => (WEBSOCKET_CLOSE_SESSION_ENDED, "the session has ended"),
            Reason::Removed => (WEBSOCKET_CLOSE_REMOVED, "removed from the room"),
        };
        let mut result = Ok(());
        for ws in self
            .state
            .get_websockets_with_tag(&format!("{TAG_USER}{}", told.user))
        {
            let Some(kept) = self.kept_of(&ws) else {
                continue;
            };
            if kept
                .member
                .as_ref()
                .is_some_and(|member| told.covers(&member.tag, &member.session, member.number))
            {
                // Attempt every covered connection even when one of them needs a retry.
                if let Err(e) = close_member(&self.attachments, &ws, kept, code, reason) {
                    result = Err(e);
                }
            }
        }
        result?;
        Ok(Response::empty()?.with_status(204))
    }

    /// The room's alarm: closes the connections whose session has expired, and drops what the room no longer has to
    /// refuse. It does not ask whether a session was ended.
    pub async fn alarm(&self) -> Result<Response> {
        // A stopped route's connections are closed where this version runs
        let ttl_secs = self.room().map_or(0, |(room, _)| room.ttl_secs());
        #[cfg(feature = "test-faults")]
        if self.test_fault().await == "skip-alarm" {
            return Response::empty();
        }
        let now = runtime::now_ms();
        let mut next: Option<u64> = None;
        let mut by = |at_ms: u64| next = Some(next.map_or(at_ms, |set| set.min(at_ms)));
        for ws in self.state.get_websockets_with_tag(TAG_MEMBER) {
            match self.kept_of(&ws).and_then(|kept| {
                kept.member
                    .as_ref()
                    .map(|member| member.expires_at(ttl_secs))
            }) {
                Some(expires_ms) if expires_ms > now => by(expires_ms),
                _ => {
                    let _ = ws.close(
                        Some(WEBSOCKET_CLOSE_SESSION_ENDED),
                        Some("the session has expired"),
                    );
                }
            }
        }
        self.recent.borrow_mut().retain(|told| told.until_ms >= now);
        let mut stored = self.stored_refusals().await?;
        if !stored.is_empty() {
            stored.retain(|told| told.until_ms >= now);
            if stored.is_empty() {
                self.state.storage().delete(REFUSALS_KEY).await?;
            } else {
                self.state
                    .storage()
                    .put(
                        REFUSALS_KEY,
                        serde_json::to_string(&stored)
                            .map_err(|e| Error::RustError(e.to_string()))?,
                    )
                    .await?;
                stored.iter().for_each(|told| by(told.until_ms + 1));
            }
        }
        if let Some(next) = next {
            self.alarm_by(next.max(now + 1)).await?;
        }
        Response::empty()
    }

    /// The room and its route, or `None` where the route is stopped: the mode of this version has the routes
    /// stopped, or its manifest has no route of this room's ID. The connections the room still holds are then
    /// closed, and nothing is sent to them.
    fn room(&self) -> Option<(RoomInner, Rc<dyn RoomRoute>)> {
        let name = self.state.id().name()?;
        let (route_id, room) = websocket_object_name_parts(&name)?;
        let (members, sessions, route) = self.route.get_or_init(|| {
            let app = (self.app)();
            let route = routes_of(app.core.websockets)
                .into_iter()
                .find(|e| e.id == route_id);
            (
                app.declared_members().into(),
                app.core.sessions.clone(),
                route,
            )
        });
        match (routes_on(&self.env), route) {
            (true, Some(entry)) => Some((
                RoomInner {
                    state: self.state.clone(),
                    env: self.env.clone(),
                    route_id: entry.id,
                    entry: entry.clone(),
                    name: Rc::from(room),
                    members: members.clone(),
                    sessions: sessions.clone(),
                    check_failed: self.check_failed.clone(),
                    session_keys: self.session_keys.clone(),
                    attachments: self.attachments.clone(),
                    #[cfg(feature = "test-faults")]
                    deserializations: self.deserializations.clone(),
                },
                entry.room.clone(),
            )),
            _ => {
                for ws in self.state.get_websockets() {
                    let _ = ws.close(Some(1001), Some("the route is stopped"));
                }
                None
            }
        }
    }

    pub async fn fetch(&self, mut req: Request) -> Result<Response> {
        let url = req.url()?;
        // A notice of a record's is dealt with in every state of the route: a room whose route is stopped closes
        // and refuses as well
        if (req.method(), url.path()) == (Method::Post, "/close") {
            let answer = self.close_notice(&mut req).await;
            let _ = self.room();
            return answer;
        }
        #[cfg(feature = "test-faults")]
        if (req.method(), url.path()) == (Method::Post, "/test-fault") {
            let fault = req.text().await?;
            // Simulate Durable Object hibernation wake by clearing in-memory caches and counters.
            if fault == "cold-cache" {
                self.attachments.clear();
                self.session_keys.clear();
                self.deserializations.set(0);
                self.session_keys.reset_lookups();
                return Ok(Response::empty()?.with_status(204));
            }
            // Model an attachment written before the room stored key numbers.
            if let Some(id) = fault.strip_prefix("legacy-attachment:") {
                for ws in self.state.get_websockets() {
                    let Some(mut kept) = self.kept_of(&ws).filter(|kept| kept.id == id) else {
                        continue;
                    };
                    let Some(member) = Rc::make_mut(&mut kept).member.as_mut() else {
                        continue;
                    };
                    member.key_number = None;
                    let text = serde_json::to_string(kept.as_ref())
                        .map_err(|e| Error::RustError(e.to_string()))?;
                    ws.serialize_attachment(text)?;
                    self.attachments.put(&ws, kept);
                    return Response::empty();
                }
                return Response::error("Not Found", 404);
            }
            let failed_clear = fault.strip_prefix("failed-clear:");
            if let Some(id) = failed_clear.or_else(|| fault.strip_prefix("connection-error:")) {
                for ws in self.state.get_websockets() {
                    if self.kept_of(&ws).is_some_and(|kept| kept.id == id) {
                        self.fail_next_clear.set(failed_clear.is_some());
                        let result = self
                            .websocket_error(
                                ws.clone(),
                                Error::RustError("test connection error".into()),
                            )
                            .await;
                        if failed_clear.is_some() {
                            if result.is_ok() || self.kept_of(&ws).is_none() {
                                return Response::error("Expected an unclaimed departure", 500);
                            }
                        } else {
                            result?;
                        }
                        ws.close(Some(1011), Some("test connection error"))?;
                        return Response::empty();
                    }
                }
                return Response::error("Not Found", 404);
            }
            self.state.storage().put("hermet:test-fault", fault).await?;
            self.state.storage().delete("hermet:test-lost").await?;
            self.state.storage().delete("hermet:test-checks").await?;
            self.check_failed.set(0);
            self.deserializations.set(0);
            self.session_keys.reset_lookups();
            return Ok(Response::empty()?.with_status(204));
        }
        #[cfg(feature = "test-faults")]
        if (req.method(), url.path()) == (Method::Get, "/test-checks") {
            return Response::ok(
                self.state
                    .storage()
                    .get::<String>("hermet:test-checks")
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "[]".to_string()),
            );
        }
        #[cfg(feature = "test-faults")]
        if (req.method(), url.path()) == (Method::Get, "/test-deserializations") {
            return Response::ok(self.deserializations.get().to_string());
        }
        #[cfg(feature = "test-faults")]
        if (req.method(), url.path()) == (Method::Get, "/test-key-lookups") {
            return Response::ok(self.session_keys.lookups().to_string());
        }
        #[cfg(feature = "test-faults")]
        if (req.method(), url.path()) == (Method::Get, "/test-lost") {
            return Response::ok(
                self.state
                    .storage()
                    .get::<String>("hermet:test-lost")
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "[]".to_string()),
            );
        }
        let Some((room, route)) = self.room() else {
            return Response::error("Service Unavailable", 503);
        };
        match (req.method(), url.path()) {
            (Method::Get, "/connect") => {
                #[cfg(feature = "test-faults")]
                if self.test_fault().await == "query-only-room" && url.query().is_none() {
                    // The pre-release room understood only the query string.
                    return Response::error("Bad Request", 400);
                }
                // Distinguish a malformed payload in this protocol from a pre-header room's 400.
                let Some(kept) =
                    decode_connection(req.headers().get(CONNECTION_HEADER)?.as_deref(), &url)
                else {
                    return Response::error("Invalid connection metadata", 422);
                };
                let Ok(mut read) = serde_json::from_str::<Kept>(&kept) else {
                    return Response::error("Invalid connection metadata", 422);
                };
                if let Some(code) = room.refused(&read) {
                    let status = refusal_status(code, &read, || {
                        runtime::newest_cookie_key(&room.env)
                            .ok()
                            .map(|(number, _)| number)
                    });
                    return Response::error(
                        if status == 503 {
                            "Service Unavailable"
                        } else {
                            "Access changed"
                        },
                        status,
                    );
                }
                let full = || route.limits().full(|| self.state.get_websockets().len());
                if full() {
                    return Response::error("Too Many Requests", 429);
                }
                let pair = WebSocketPair::new()?;
                let accepted_entered = match &read.member {
                    Some(member) => {
                        // From the question to the record until the socket is accepted with its attachment, the
                        // room does not tell the record that this session left (`departure`)
                        let key = (member.tag.clone(), member.session.clone());
                        self.begin_entering(&key);
                        let accepted = async {
                            let entered = match self.refuse_member(&room, member).await? {
                                Ok(entered) => entered,
                                Err(refused) => return Ok(Err(refused)),
                            };
                            // Another connection may have filled the room during the record check.
                            // Use the usual departure path to release this admission.
                            if full() {
                                return Ok(Err((
                                    Response::error("Too Many Requests", 429)?,
                                    entered,
                                )));
                            }
                            self.state.accept_websocket_with_tags(
                                &pair.server,
                                &[TAG_MEMBER, &format!("{TAG_USER}{}", member.tag)],
                            );
                            let entered = later(entered, self.take_entering_number(&key));
                            pair.server
                                .serialize_attachment(with_entered(&kept, entered))?;
                            Ok::<_, Error>(Ok(entered))
                        }
                        .await;
                        let waiting = self.end_entering(&key);
                        match accepted {
                            Ok(Ok(entered)) => Some(entered),
                            Ok(Err((refused, entered))) => {
                                if let Some(departure) = self.departure(
                                    &room,
                                    &member.tag,
                                    &member.session,
                                    later(entered, waiting),
                                ) {
                                    departure.tell(&self.env).await;
                                }
                                return Ok(refused);
                            }
                            Err(e) => {
                                if let Some(departure) =
                                    self.departure(&room, &member.tag, &member.session, waiting)
                                {
                                    departure.tell(&self.env).await;
                                }
                                return Err(e);
                            }
                        }
                    }
                    None => {
                        self.state
                            .accept_websocket_with_tags(&pair.server, &[TAG_GUEST]);
                        pair.server.serialize_attachment(kept)?;
                        None
                    }
                };
                if let Some(entered) = accepted_entered.filter(|entered| entered.number > 0) {
                    if let Some(member) = read.member.as_mut() {
                        (member.entered, member.lifetime) = (entered.number, entered.lifetime);
                    }
                }
                let kept = Rc::new(read);
                self.attachments.put(&pair.server, kept.clone());
                if let Err(e) = route.opened(room.clone(), pair.server.clone(), kept).await {
                    console_error!("WebSocket route {:?}, room {:?}: the callback for an opened connection failed: {e}", room.route_id, &*room.name);
                    let _ = pair
                        .server
                        .close(Some(1011), Some("the room could not open the connection"));
                }
                Response::from_websocket(pair.client)
            }
            (Method::Post, "/send") => {
                let text = req.text().await?;
                // The handler measured it before it called; a room is not called by anything else
                if websocket_message_size(text.len()).is_err() {
                    return Response::error("Payload Too Large", 413);
                }
                match route.from_handler(room.clone(), text).await {
                    FromHandler::Done => Ok(Response::empty()?.with_status(204)),
                    FromHandler::NoCallback => Response::error("Not Implemented", 501),
                    FromHandler::NotOfTheType => Response::error("Bad Request", 400),
                    FromHandler::Failed(e) => {
                        console_error!("WebSocket route {:?}, room {:?}: the callback for a handler's message failed: {e}", room.route_id, &*room.name);
                        Response::error("Internal Server Error", 500)
                    }
                }
            }
            _ => Response::error("Not Found", 404),
        }
    }

    pub async fn websocket_message(
        &self,
        ws: WebSocket,
        message: WebSocketIncomingMessage,
    ) -> Result<()> {
        let Some((room, route)) = self.room() else {
            return Ok(());
        };
        let close = |why: WebSocketClose| {
            let reason = match why {
                WebSocketClose::TooLarge => "the message is over the largest size",
                WebSocketClose::Binary => "a binary message is not accepted",
                WebSocketClose::NotOfTheType => "the message is not JSON of the route's type",
            };
            let _ = ws.close(Some(why.code()), Some(reason));
        };
        let text = match message {
            WebSocketIncomingMessage::Binary(_) => {
                close(WebSocketClose::Binary);
                return Ok(());
            }
            WebSocketIncomingMessage::String(text) => text,
        };
        #[cfg(feature = "test-faults")]
        let test_fault = test_fault_of(&room.state).await;
        let Some(kept) = room.kept_of(&ws) else {
            // Not a connection the Gate passed on
            let _ = ws.close(Some(1011), Some("the connection is not known"));
            return Ok(());
        };
        // A member whose session has expired is a member no longer: the message reaches no callback
        if kept.expired(runtime::now_ms(), room.ttl_secs()) {
            let _ = ws.close(
                Some(WEBSOCKET_CLOSE_SESSION_ENDED),
                Some("the session has expired"),
            );
            return Ok(());
        }
        // Update synchronously before any session read or callback can yield.
        let mut kept = kept;
        if let Some((max, per)) = route.limits().messages {
            if !Rc::make_mut(&mut kept).take_message(max, per, runtime::now_ms() / 1000) {
                let _ = ws.close(Some(1008), Some("message limit reached"));
                return Ok(());
            }
            let text = serde_json::to_string(kept.as_ref())
                .map_err(|e| Error::RustError(e.to_string()))?;
            ws.serialize_attachment(text)?;
            self.attachments.put(&ws, kept.clone());
        }
        // Nor does the message of a member whose session has ended, or cannot be confirmed now: the room's own
        // check, due a minute after the session was last confirmed. It has closed the connection of an ended
        // session; one that could not be checked stays open, and this message is dropped
        let kept = if kept.member.is_some() {
            let (since, mut kepts) = check_members_parsed(
                &room,
                std::slice::from_ref(&ws),
                Some(vec![Some(kept)]),
                #[cfg(feature = "test-faults")]
                Some(test_fault),
            )
            .await;
            match kepts.pop().flatten() {
                Some(kept) if kept.current(runtime::now_ms(), since, room.ttl_secs()) => kept,
                _ => return Ok(()),
            }
        } else {
            kept
        };
        // Also covers a close initiated for a protocol error or a failed opened callback.
        if ws.as_ref().ready_state() != worker::web_sys::WebSocket::OPEN {
            return Ok(());
        }
        match route.message(room.clone(), ws.clone(), kept, text) {
            Ok(called) => {
                if let Err(e) = called.await {
                    console_error!(
                        "WebSocket route {:?}, room {:?}: the callback for a message failed: {e}",
                        room.route_id,
                        &*room.name
                    );
                }
            }
            Err(why) => close(why),
        }
        Ok(())
    }

    pub async fn websocket_close(
        &self,
        ws: WebSocket,
        code: usize,
        reason: String,
        _was_clean: bool,
    ) -> Result<()> {
        let kept = self.take_closed(&ws);
        // 1005 (no status) and 1006 cannot be sent in a Close frame
        let code = if (1000..=4999).contains(&code) && code != 1005 && code != 1006 {
            code as u16
        } else {
            1000
        };
        let _ = ws.close(Some(code), Some(reason));
        self.closed(kept?).await
    }

    /// A connection's departure, once its attachment is taken: what the room tells the record is decided first, the
    /// site's callback runs, and then the record is told. A use the record carries out between the decision and the
    /// telling is numbered above what the room tells, and keeps the room in the record's list (`Record::leave`).
    async fn closed(&self, kept: Option<Rc<Kept>>) -> Result<()> {
        let departure = match (
            self.room(),
            kept.as_deref().and_then(|kept| kept.member.as_ref()),
        ) {
            (Some((room, _)), Some(member)) if now_before(member, room.ttl_secs()) => {
                self.departure(&room, &member.tag, &member.session, member.seen())
            }
            _ => None,
        };
        let result = self.notify_closed(kept).await;
        if let Some(departure) = departure {
            departure.tell(&self.env).await;
        }
        result
    }

    // An error can be the only terminal event. Consume the attachment before any callback can
    // wait so a following close cannot report the same departure a second time.
    // If clearing fails, propagate the error. A later close can still claim the departure.
    fn take_closed(&self, ws: &WebSocket) -> Result<Option<Rc<Kept>>> {
        let Some(kept) = self.kept_of(ws) else {
            return Ok(None);
        };
        #[cfg(feature = "test-faults")]
        if self.fail_next_clear.replace(false) {
            return Err(Error::RustError("test attachment clear failure".into()));
        }
        ws.serialize_attachment(())?;
        self.attachments.remove(ws);
        Ok(Some(kept))
    }

    async fn notify_closed(&self, kept: Option<Rc<Kept>>) -> Result<()> {
        let (Some((room, route)), Some(kept)) = (self.room(), kept) else {
            return Ok(());
        };
        // Cleanup belongs to the connection that opened. take_closed already claimed its
        // departure exactly once, and ClosedConnection has no reply method.
        if let Err(e) = route.closed(room.clone(), kept).await {
            console_error!(
                "WebSocket route {:?}, room {:?}: the callback for a closed connection failed: {e}",
                room.route_id,
                &*room.name
            );
        }
        Ok(())
    }

    pub async fn websocket_error(&self, ws: WebSocket, error: Error) -> Result<()> {
        console_warn!(
            "WebSocket room {:?}: a connection failed: {error}",
            self.state.id().name().unwrap_or_default()
        );
        self.closed(self.take_closed(&ws)?).await
    }
}

/// Hermet's two Durable Object classes for the site's WebSocket routes, written into the site's code: once, in
/// `src/lib.rs`, beside the Gate and the Shared Renderer, with the site's manifest.
///
/// ```ignore
/// #[cfg(target_arch = "wasm32")]
/// mod worker_entry {
///     // … the Gate and the Shared Renderer
///     hermet::websocket_classes!(manifest::app());
/// }
/// ```
///
/// A room's object runs the callbacks the manifest registered for its route (`App::websocket`), so the line is given
/// the same manifest as the Gate. The record's object reads the name of the session store from it
/// (`App::sessions`).
///
/// The line is the same in every mode. What it writes is decided by the mode being built, in `cloudflare.rs`:
///
/// - `Worker::websockets` with `WebSockets::Enabled` or `WebSockets::DisabledKeepData`: the Worker exports the
///   classes `HermetWebSocketRoom` and `HermetWebSocketRegistry`.
/// - `Worker::revocation_record(RevocationRecord::Enabled)` in a mode that exports no class for WebSocket routes
///   (a site without them writes this same line): the Worker exports `HermetWebSocketRegistry` alone, the record
///   that keeps the order of a user's revocations.
/// - Otherwise the line writes nothing, and the Worker carries none of their code.
///
/// The site declares neither class in `Worker::exports` and writes no binding for them.
///
/// The site's package needs `worker` among its dependencies, as it does for the Gate and the Shared Renderer.
#[macro_export]
macro_rules! websocket_classes {
    ($app:expr) => {
        #[cfg(any(hermet_websocket_classes, hermet_revocation_record))]
        mod hermet_websocket_app {
            #[allow(unused_imports)]
            use super::*;
            // One function for both classes, so that they share one manifest. `cached_app` completes the manifest, so it is
            // given as the site wrote it, with its language type: completed twice, a site with languages would be taken for
            // one without them
            pub(super) fn app() -> ::std::rc::Rc<$crate::App> {
                $crate::__set_base_path_of_site!();
                $crate::cached_app(|| $app)
            }
        }

        // Set by the site's build script (hermet_build::run_site) for a mode whose Worker exports the two classes
        #[cfg(hermet_websocket_classes)]
        mod hermet_websocket_classes {
            // The manifest is named as the line's own module names it
            #[allow(unused_imports)]
            use super::*;
            // What `#[durable_object]` writes names `wasm_bindgen` by this name
            use ::worker::wasm_bindgen;

            #[::worker::durable_object]
            pub struct HermetWebSocketRoom($crate::WebSocketRoomObject);

            impl ::worker::DurableObject for HermetWebSocketRoom {
                fn new(state: ::worker::State, env: ::worker::Env) -> Self {
                    Self($crate::WebSocketRoomObject::new(
                        state,
                        env,
                        hermet_websocket_app::app,
                    ))
                }
                async fn fetch(
                    &self,
                    req: ::worker::Request,
                ) -> ::worker::Result<::worker::Response> {
                    self.0.fetch(req).await
                }
                async fn websocket_message(
                    &self,
                    ws: ::worker::WebSocket,
                    message: ::worker::WebSocketIncomingMessage,
                ) -> ::worker::Result<()> {
                    self.0.websocket_message(ws, message).await
                }
                async fn websocket_close(
                    &self,
                    ws: ::worker::WebSocket,
                    code: usize,
                    reason: String,
                    was_clean: bool,
                ) -> ::worker::Result<()> {
                    self.0.websocket_close(ws, code, reason, was_clean).await
                }
                async fn websocket_error(
                    &self,
                    ws: ::worker::WebSocket,
                    error: ::worker::Error,
                ) -> ::worker::Result<()> {
                    self.0.websocket_error(ws, error).await
                }
                async fn alarm(&self) -> ::worker::Result<::worker::Response> {
                    self.0.alarm().await
                }
            }
        }

        // The record: with the rooms, and alone in a mode that has `Worker::revocation_record` and no WebSocket
        // routes (the build script sets `hermet_revocation_record` for such a mode)
        #[cfg(any(hermet_websocket_classes, hermet_revocation_record))]
        mod hermet_revocation_record {
            #[allow(unused_imports)]
            use super::*;
            use ::worker::wasm_bindgen;

            #[::worker::durable_object]
            pub struct HermetWebSocketRegistry($crate::WebSocketRegistryObject);

            impl ::worker::DurableObject for HermetWebSocketRegistry {
                fn new(state: ::worker::State, env: ::worker::Env) -> Self {
                    // The record is given the manifest for the name of the session store, which it writes
                    Self($crate::WebSocketRegistryObject::new(
                        state,
                        env,
                        hermet_websocket_app::app,
                    ))
                }
                async fn fetch(
                    &self,
                    req: ::worker::Request,
                ) -> ::worker::Result<::worker::Response> {
                    self.0.fetch(req).await
                }
                async fn alarm(&self) -> ::worker::Result<::worker::Response> {
                    self.0.alarm().await
                }
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_header_round_trips_unicode_and_accepts_an_older_gate() {
        let json = r#"{"user":"名 +&%?=🚲","room":"テスト"}"#;
        let url = url::Url::parse(&format!("{ROOM_ORIGIN}/connect")).unwrap();
        let header = encode_connection(json);
        assert!(header.is_ascii() && !header.contains(' '));
        assert_eq!(
            decode_connection(Some(&header), &url).as_deref(),
            Some(json)
        );
        assert!(decode_connection(None, &url).is_none());
        let legacy = url::Url::parse_with_params(url.as_str(), [("kept", json)]).unwrap();
        assert_eq!(decode_connection(None, &legacy).as_deref(), Some(json));
        assert!(decode_connection(Some("wrong=1"), &legacy).is_none());
        assert!(decode_connection(Some("kept=a&kept=b"), &url).is_none());
    }

    #[test]
    fn an_older_room_postpones_the_handshake_for_a_newer_key() {
        let mut kept = test_member("c", "s", "t", 1, 100, 2);
        kept.member.as_mut().unwrap().key_number = Some(2);
        assert_eq!(
            refusal_status(WEBSOCKET_CLOSE_SESSION_ENDED, &kept, || Some(1)),
            503
        );
        assert_eq!(
            refusal_status(WEBSOCKET_CLOSE_SESSION_ENDED, &kept, || None),
            503
        );
        assert_eq!(
            refusal_status(WEBSOCKET_CLOSE_SESSION_ENDED, &kept, || Some(3)),
            401
        );
        assert_eq!(
            refusal_status(WEBSOCKET_CLOSE_REMOVED, &kept, || panic!()),
            403
        );
        kept.member.as_mut().unwrap().key_number = None;
        assert_eq!(
            refusal_status(WEBSOCKET_CLOSE_SESSION_ENDED, &kept, || panic!()),
            401
        );
    }

    #[test]
    fn existing_connections_follow_the_current_route_and_key_set() {
        let paid = Member::new("paid");
        let staff = Member::new("staff");
        let guest = Kept {
            messages: None,
            id: "g".into(),
            params: Vec::new(),
            member: None,
        };
        let mut kept = test_member("c", "s", "t", 1, 100, 2);
        let check = |who: &Kept, only: Option<&[Member]>| {
            refused_connection(who, &[paid, staff], only, |n| n == 1)
        };
        assert_eq!(check(&guest, None), None);
        assert_eq!(check(&guest, Some(&[paid])), Some(WEBSOCKET_CLOSE_REMOVED));
        assert_eq!(check(&kept, Some(&[paid])), None);
        assert_eq!(check(&kept, Some(&[staff])), Some(WEBSOCKET_CLOSE_REMOVED));
        assert_eq!(
            refused_connection(&kept, &[staff], None, |_| true),
            Some(WEBSOCKET_CLOSE_REMOVED)
        );
        assert_eq!(
            refused_connection(&kept, &[paid], None, |_| false),
            Some(WEBSOCKET_CLOSE_SESSION_ENDED)
        );
        kept.member.as_mut().unwrap().key_number = None;
        assert_eq!(check(&kept, None), Some(WEBSOCKET_CLOSE_SESSION_ENDED));
    }

    #[test]
    fn which_connection_a_message_goes_to() {
        let member = |expires_ms, checked_ms| Kept {
            messages: None,
            id: "c".into(),
            params: Vec::new(),
            member: Some(KeptMember {
                key_number: None,
                user: "u".into(),
                tag: "t".into(),
                member: "paid".into(),
                session: "s".into(),
                created_ms: 5,
                expires_ms,
                checked_ms,
                ended: false,
                number: 1,
                deadline_ms: 0,
                entered: 0,
                lifetime: 0,
            }),
        };
        let guest = Kept {
            messages: None,
            id: "g".into(),
            params: Vec::new(),
            member: None,
        };
        let now = 1_000_000;
        let since = room_check::checked_since(now);
        // A guest's connection has no session to confirm
        assert!(guest.current(now, since, 3600));
        // A member's: before the session's expiry, and confirmed within the last minute
        assert!(member(now + 1, now).current(now, since, 3600));
        assert!(member(now + 1, now - room_check::CHECK_EVERY_MS + 1).current(now, since, 3600));
        assert!(!member(now + 1, now - room_check::CHECK_EVERY_MS).current(now, since, 3600));
        assert!(!member(now + 1, 0).current(now, since, 3600));
        // At or after the expiry nothing is sent, however lately the session was confirmed
        assert!(!member(now, now).current(now, since, 3600));
        assert!(member(now, now).expired(now, 3600));
        // A deployment can shorten a connection's permission, even with a fresh check.
        let active = member(now + 5000, now);
        assert!(active.current(now - 1, since, 1000));
        assert!(active.expired(now, 1000));
        assert!(!active.current(now, since, 1000));
        assert!(active.expired(now + 5000, 3600));
        assert!(!active.current(now, since, 0));
        assert!(guest.current(now, since, 0));
        // A connection the room's check has closed receives nothing while the close is on its way
        let mut closing = member(now + 1, now);
        closing.member.as_mut().unwrap().ended = true;
        assert!(!closing.current(now, since, 3600));
    }

    #[test]
    fn room_capacity_and_message_windows() {
        assert!(!RoomLimits::default().full(|| panic!("unlimited")));
        let limits = RoomLimits {
            connections: Some(2),
            messages: None,
        };
        assert!(!limits.full(|| 1));
        assert!(limits.full(|| 2));
        assert!(limits.full(|| 3));
        let mut socket: Kept = serde_json::from_str(r#"{"id":"one","params":[]}"#).unwrap();
        let mut other = socket.clone();
        assert!(socket.take_message(2, crate::Per::Minute, 58));
        let mut resumed: Kept =
            serde_json::from_str(&serde_json::to_string(&socket).unwrap()).unwrap();
        assert!(resumed.take_message(2, crate::Per::Minute, 59));
        assert!(!resumed.take_message(2, crate::Per::Minute, 59));
        assert!(other.take_message(2, crate::Per::Minute, 59));
        assert!(resumed.take_message(2, crate::Per::Minute, 60));
        assert!(!resumed.take_message(0, crate::Per::Minute, 120));
    }

    #[test]
    fn what_is_kept_with_a_connection_is_read_back() {
        let kept = Kept {
            messages: None,
            id: "c".into(),
            params: vec![("room".into(), "a".into())],
            member: Some(KeptMember {
                key_number: None,
                user: "u".into(),
                tag: "t".into(),
                member: "paid".into(),
                session: "s".into(),
                created_ms: 5,
                expires_ms: 9,
                checked_ms: 7,
                ended: false,
                number: 1,
                deadline_ms: 8,
                entered: 0,
                lifetime: 0,
            }),
        };
        // The Gate sends this to the room at the handshake, and the room attaches it to the socket, where it stays
        // across a change of code: its form is fixed like the messages' (the rule is at `Ask` in members.rs)
        let text = r#"{"id":"c","params":[["room","a"]],"member":{"user":"u","tag":"t","member":"paid","session":"s","created_ms":5,"expires_ms":9,"checked_ms":7,"number":1,"deadline_ms":8}}"#;
        assert_eq!(serde_json::to_string(&kept).unwrap(), text);
        let read: Kept = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&read).unwrap(), text);
        let member = read.member.unwrap();
        assert_eq!(
            (member.created_ms, member.expires_ms, member.checked_ms),
            (5, 9, 7)
        );
        // A connection without a session, and one the room's own check has ended
        let guest = Kept {
            messages: None,
            id: "c".into(),
            params: Vec::new(),
            member: None,
        };
        assert_eq!(
            serde_json::to_string(&guest).unwrap(),
            r#"{"id":"c","params":[]}"#
        );
        assert!(serde_json::from_str::<Kept>(r#"{"id":"c","params":[]}"#)
            .unwrap()
            .member
            .is_none());
        // The attachment saved before a notice or marker check starts a close.
        let mut numbered = kept.clone();
        (
            numbered.member.as_mut().unwrap().entered,
            numbered.member.as_mut().unwrap().lifetime,
        ) = (12, 5);
        let numbered = Rc::new(numbered);
        // A user taken out of the room keeps the number of the use; the end of the session drops it
        assert!(ended_attachment(numbered.clone(), false)
            .unwrap()
            .contains(r#""entered":12,"lifetime":5"#));
        let dropped = ended_attachment(numbered, true).unwrap();
        assert!(!dropped.contains("entered") && !dropped.contains("lifetime"));
        let ended = ended_attachment(Rc::new(kept), true).unwrap();
        let text = r#"{"id":"c","params":[["room","a"]],"member":{"user":"u","tag":"t","member":"paid","session":"s","created_ms":5,"expires_ms":9,"checked_ms":7,"ended":true,"number":1,"deadline_ms":8}}"#;
        assert_eq!(ended, text);
        assert!(
            serde_json::from_str::<Kept>(text)
                .unwrap()
                .member
                .unwrap()
                .ended
        );
        // An attachment without the creation time predates the room's checks. It cannot
        // establish when the current TTL ends, so its permission has expired.
        let old = r#"{"id":"c","params":[],"member":{"user":"u","tag":"t","member":"paid","session":"s","expires_ms":9,"number":1,"deadline_ms":8}}"#;
        let member = serde_json::from_str::<Kept>(old).unwrap().member.unwrap();
        assert_eq!((member.created_ms, member.checked_ms), (0, 0));
        assert_eq!(member.expires_at(3600), 0);
    }

    static GENERATED: crate::Generated = crate::Generated {
        head: "",
        csp: "default-src 'none'",
        form_redirects: &[],
        fixed_files: &[],
        public_origin: None,
        base_path: "",
        page_scripts: &[],
        files: &[],
        html_key: "",
        websocket_classes: None,
        page_styles: &[],
        lazy_head: None,
    };

    /// A route is registered with the macro: the value for `App::websocket`, and what the build reads.
    #[test]
    fn a_registration_and_what_the_build_reads() {
        const CHAT: WebSocketRoute<String, String, String> = WebSocketRoute::new("chat");
        let at = crate::websocket_route!(CHAT, "/rooms/{room}/ws", |_ctx| async {
            Ok(Room::named("lobby"))
        });
        assert_eq!(
            (at.route.id(), at.pattern.source()),
            ("chat", "/rooms/{room}/ws".to_string())
        );
        // The entry the macro leaves in the Wasm: the length of the ID, then the ID
        const ENTRY: [u8; 5] = __websocket_route_entry("chat");
        assert_eq!(&ENTRY, b"\x04chat");
        assert_eq!(__websocket_route_entry::<65>(&"a".repeat(64))[0], 64);
        // The macro writes the section under the name the build reads it by
        assert!(include_str!("websocket.rs").contains(&format!(
            "#[unsafe(link_section = \"{WEBSOCKET_ROUTES_SECTION}\")]"
        )));
    }

    /// A route and something that answers GET with the route's shape: the manifest stops, whichever is registered
    /// first. One of another shape that matches the same paths is not refused.
    #[test]
    fn a_route_with_the_shape_of_what_answers_get() {
        const SAME: WebSocketRoute<String, String, String> = WebSocketRoute::new("same");
        fn route(pattern: &str) -> WebSocketAt<String, String, String> {
            crate::websocket_route!(SAME, pattern, |_ctx| async { Ok(Room::named("lobby")) })
        }
        async fn api(_ctx: crate::context::ApiGet) -> std::result::Result<u8, Reject> {
            Ok(0)
        }
        async fn text(_ctx: crate::context::SharedApiGet) -> crate::Result<Option<crate::Text>> {
            Ok(None)
        }
        fn app() -> App {
            App::new(&GENERATED)
        }
        // What `hermet build` compares the site's routes with (#88): the GETs that are not pages
        assert_eq!(
            app()
                .websocket(route("/live/{room}/ws"))
                .api(crate::Api::get(crate::shared("/feed.txt"), text).cache(crate::Cache::Ttl(60)))
                .endpoints(),
            "GET:/feed.txt GET:/live/{room}/ws"
        );
        let stopped = |build: fn() -> App| {
            let why = std::panic::catch_unwind(build)
                .err()
                .expect("the manifest was built");
            why.downcast_ref::<String>().cloned().unwrap()
        };
        let builds: [(fn() -> App, fn() -> App, &str, &str); 2] = [
            (
                || {
                    app()
                        .api(crate::Api::get("/live/ws", api))
                        .websocket(route("/live/ws"))
                },
                || {
                    app()
                        .websocket(route("/live/ws"))
                        .api(crate::Api::get("/live/ws", api))
                },
                "GET API",
                "/live/ws",
            ),
            (
                || {
                    app()
                        .api(
                            crate::Api::get(crate::shared("/rooms/{name}/ws"), text)
                                .cache(crate::Cache::Ttl(60)),
                        )
                        .websocket(route("/rooms/{room}/ws"))
                },
                || {
                    app().websocket(route("/rooms/{room}/ws")).api(
                        crate::Api::get(crate::shared("/rooms/{name}/ws"), text)
                            .cache(crate::Cache::Ttl(60)),
                    )
                },
                "GET API",
                "/rooms/{name}/ws",
            ),
        ];
        for (get_first, route_first, kind, path) in builds {
            let route_path = path.replace("{name}", "{room}");
            assert_eq!(stopped(get_first), format!("WebSocket route path {route_path} has the same shape as {path}, declared earlier (the later one would never be selected)"));
            assert_eq!(stopped(route_first), format!("{kind} path {path} has the same shape as the WebSocket route {route_path}, declared earlier (one of the two would never be selected)"));
        }
        // Another shape: both are in the manifest, in either order
        let _ = app()
            .websocket(route("/rooms/{room}/ws"))
            .api(crate::Api::get("/rooms/list/ws", api));
        let _ = app()
            .api(crate::Api::get("/rooms/list/ws", api))
            .websocket(route("/rooms/{room}/ws"));
        // The same ID twice in one manifest
        assert!(
            stopped(|| app().websocket(route("/a/ws")).websocket(route("/b/ws")))
                .contains("the WebSocket route ID \"same\" is registered twice")
        );

        // Two routes with one shape and IDs of their own: they match the same paths, so one would never be selected.
        // In either order
        const CHAT: WebSocketRoute<String, String, String> = WebSocketRoute::new("chat");
        const NOTICE: WebSocketRoute<String, String, String> = WebSocketRoute::new("notice");
        fn chat(pattern: &str) -> WebSocketAt<String, String, String> {
            crate::websocket_route!(CHAT, pattern, |_ctx| async { Ok(Room::named("lobby")) })
        }
        fn notice(pattern: &str) -> WebSocketAt<String, String, String> {
            crate::websocket_route!(NOTICE, pattern, |_ctx| async { Ok(Room::named("lobby")) })
        }
        assert_eq!(
            stopped(|| app().websocket(chat("/rooms/{room}/ws")).websocket(notice("/rooms/{name}/ws"))),
            "WebSocket route path /rooms/{name}/ws has the same shape as the WebSocket route /rooms/{room}/ws, declared earlier (one of the two would never be selected)"
        );
        assert_eq!(
            stopped(|| app().websocket(notice("/rooms/{name}/ws")).websocket(chat("/rooms/{room}/ws"))),
            "WebSocket route path /rooms/{room}/ws has the same shape as the WebSocket route /rooms/{name}/ws, declared earlier (one of the two would never be selected)"
        );
        // Another shape: both are routes of the manifest
        let _ = app()
            .websocket(chat("/rooms/{room}/ws"))
            .websocket(notice("/rooms/{room}/notices/ws"));
    }

    /// A handler names a room of a route of its own manifest. A route that another manifest registered on the same
    /// thread is not registered for it: `send` and `disconnect_member` answer so before anything is called (a call
    /// to a Durable Object would stop this test, which has no Cloudflare under it).
    #[test]
    fn a_handlers_call_is_for_a_route_of_its_own_manifest() {
        use futures_util::FutureExt;
        use worker::wasm_bindgen::JsCast;
        const ONLY_IN_A: WebSocketRoute<String, String, String> = WebSocketRoute::new("only-in-a");
        const ONLY_IN_B: WebSocketRoute<String, String, String> = WebSocketRoute::new("only-in-b");
        const OTHER_TYPES: WebSocketRoute<String, u8, String> = WebSocketRoute::new("only-in-a");
        let a = App::new(&GENERATED).websocket(crate::websocket_route!(
            ONLY_IN_A,
            "/a/ws",
            |_ctx| async { Ok(Room::named("lobby")) }
        ));
        let b = App::new(&GENERATED).websocket(crate::websocket_route!(
            ONLY_IN_B,
            "/b/ws",
            |_ctx| async { Ok(Room::named("lobby")) }
        ));
        let none = App::new(&GENERATED);
        let env = || worker::wasm_bindgen::JsValue::NULL.unchecked_into::<Env>();
        let operation = OperationId::parse("01940000-0000-7000-8000-000000000000").unwrap();
        let user = crate::User { id: "u1".into() };

        for own in [b.core.websockets, none.core.websockets] {
            let call = room_call_with(env(), own, ONLY_IN_A, "lobby");
            assert!(matches!(
                call.send(&"hello".to_string()).now_or_never(),
                Some(Err(WebSocketSendError::NotRegistered))
            ));
            assert!(matches!(
                call.disconnect_member(&user, &operation).now_or_never(),
                Some(Err(DisconnectError::NotRegistered))
            ));
        }
        // Each manifest's own route is registered for it, and A's is not B's
        assert!(room_call_with(env(), a.core.websockets, ONLY_IN_A, "lobby").registered);
        assert!(room_call_with(env(), b.core.websockets, ONLY_IN_B, "lobby").registered);
        assert!(!room_call_with(env(), a.core.websockets, ONLY_IN_B, "lobby").registered);
        // A constant with the route's ID and other types is not the route
        let call = room_call_with(env(), a.core.websockets, OTHER_TYPES, "lobby");
        assert!(matches!(
            call.send(&1).now_or_never(),
            Some(Err(WebSocketSendError::NotRegistered))
        ));
    }

    /// The routes are on with the one word `hermet-config` writes for `WebSockets::Enabled`, and with nothing else:
    /// the word of a stopped mode, a Worker without the variable, a value written by hand
    #[test]
    fn the_state_a_mode_wrote() {
        assert!(websocket_state_on(Some("enabled")));
        for other in [
            None,
            Some("disabled-keep-data"),
            Some("delete-data"),
            Some(""),
            Some("Enabled"),
            Some("enabled "),
            Some("1"),
        ] {
            assert!(!websocket_state_on(other), "{other:?}");
        }
    }

    #[test]
    fn route_ids() {
        for ok in ["a", "rooms", "chat-2", "a_b", "z9", &"a".repeat(64)] {
            assert!(websocket_route_id_ok(ok), "{ok}");
        }
        for bad in [
            "",
            "Rooms",
            "9a",
            "_a",
            "-a",
            "a b",
            "a:b",
            "a/b",
            "a.b",
            "部屋",
            "aé",
            &"a".repeat(65),
        ] {
            assert!(!websocket_route_id_ok(bad), "{bad}");
        }
        // Usable where a constant is declared
        const _: () = assert!(websocket_route_id_ok("rooms"));
    }

    #[test]
    fn object_names() {
        assert_eq!(
            websocket_object_name("rooms", "a:bc").unwrap(),
            "v1:5:rooms:4:a:bc"
        );
        assert_eq!(websocket_object_name("rooms", "").unwrap(), "v1:5:rooms:0:");
        // Bytes, not characters
        assert_eq!(
            websocket_object_name("rooms", "部屋").unwrap(),
            "v1:5:rooms:6:部屋"
        );
        // Pairs that would meet without the lengths
        assert_ne!(
            websocket_object_name("a", "b:1:c").unwrap(),
            websocket_object_name("a-b", "c").unwrap()
        );
        assert_ne!(
            websocket_object_name("a", "1:b").unwrap(),
            websocket_object_name("a", "b").unwrap()
        );

        let longest = websocket_object_name(&"a".repeat(64), &"x".repeat(512)).unwrap();
        assert_eq!(longest.len(), 587);
        assert_eq!(
            websocket_object_name("rooms", &"x".repeat(513)),
            Err(RoomNameTooLong {
                actual_bytes: 513,
                max_bytes: 512
            })
        );
        // 171 characters of 3 bytes are 513 bytes
        assert!(websocket_object_name("rooms", &"あ".repeat(170)).is_ok());
        assert!(websocket_object_name("rooms", &"あ".repeat(171)).is_err());
    }

    #[test]
    fn object_names_read_back() {
        for (route, room) in [
            ("rooms", "a:bc"),
            ("rooms", ""),
            ("rooms", "部屋"),
            ("a", "b:1:c"),
            ("a-b", "c"),
            ("a", "1:b"),
            ("z_9", "v1:1:a:1:b"),
        ] {
            let name = websocket_object_name(route, room).unwrap();
            assert_eq!(
                websocket_object_name_parts(&name),
                Some((route, room)),
                "{name}"
            );
        }
        let longest = websocket_object_name(&"a".repeat(64), &"x".repeat(512)).unwrap();
        assert!(websocket_object_name_parts(&longest).is_some());
        for bad in [
            "",
            "v1:",
            "v2:5:rooms:1:a",
            "v1:5:rooms",
            "v1:5:rooms:",
            "v1:5:rooms:1:",
            "v1:5:rooms:1:ab",
            "v1:05:rooms:1:a",
            "v1:5:rooms:01:a",
            "v1:5:Rooms:1:a",
            "v1:0::1:a",
            "v1:4:rooms:1:a",
            "v1:5:rooms:2:部",
            "v1:-1:rooms:1:a",
            "v1:5:rooms:+1:a",
            "room",
        ] {
            assert_eq!(websocket_object_name_parts(bad), None, "{bad}");
        }
        // A room name over the largest size is no room's name
        assert_eq!(
            websocket_object_name_parts(&format!("v1:5:rooms:513:{}", "x".repeat(513))),
            None
        );
    }

    #[test]
    fn a_route_constant_has_its_id() {
        const CHAT: WebSocketRoute<String, String, String> = WebSocketRoute::new("chat");
        assert_eq!(CHAT.id(), "chat");
        let copy = CHAT;
        assert_eq!(copy.id(), CHAT.id());
    }

    #[test]
    fn messages_that_leave() {
        assert_eq!(write_message(&"hi").unwrap(), "\"hi\"");
        // Exactly the largest size goes; one byte over does not, in characters of several bytes as well
        assert_eq!(write_message(&"a".repeat(65_534)).unwrap().len(), 65_536);
        assert!(matches!(
            write_message(&"a".repeat(65_535)),
            Err(RoomSendError::TooLarge(MessageTooLarge {
                actual_bytes: 65_537,
                max_bytes: 65_536
            }))
        ));
        assert_eq!(
            write_message(&("あ".repeat(21_844) + "aa")).unwrap().len(),
            65_536
        );
        assert!(matches!(
            write_message(&"あ".repeat(21_845)),
            Err(RoomSendError::TooLarge(MessageTooLarge {
                actual_bytes: 65_537,
                max_bytes: 65_536
            }))
        ));
        // A map whose keys are not strings is not JSON
        let map: std::collections::BTreeMap<(u8, u8), u8> = [((1, 2), 3)].into();
        assert!(matches!(
            write_message(&map),
            Err(RoomSendError::NotJson(_))
        ));
    }

    #[test]
    fn message_sizes() {
        assert_eq!(websocket_message_size(0), Ok(()));
        assert_eq!(websocket_message_size(65_536), Ok(()));
        assert_eq!(
            websocket_message_size(65_537),
            Err(MessageTooLarge {
                actual_bytes: 65_537,
                max_bytes: 65_536
            })
        );
    }

    #[test]
    fn messages_from_a_browser() {
        #[derive(serde::Deserialize, Debug, PartialEq)]
        struct Post {
            text: String,
        }

        assert_eq!(
            read_websocket_message::<Post>(r#"{"text":"hi"}"#),
            Ok(Post { text: "hi".into() })
        );
        // A String travels as a JSON string
        assert_eq!(
            read_websocket_message::<String>(r#""hi""#),
            Ok("hi".to_string())
        );
        assert_eq!(
            read_websocket_message::<String>("hi"),
            Err(WebSocketClose::NotOfTheType)
        );
        assert_eq!(
            read_websocket_message::<Post>(r#"{"text":1}"#),
            Err(WebSocketClose::NotOfTheType)
        );
        assert_eq!(
            read_websocket_message::<Post>("{"),
            Err(WebSocketClose::NotOfTheType)
        );

        // Exactly the largest size, in ASCII and in characters of several bytes: 65,536 - 2 quotes
        let ascii = format!("\"{}\"", "a".repeat(65_534));
        assert_eq!(ascii.len(), 65_536);
        assert!(read_websocket_message::<String>(&ascii).is_ok());
        let japanese = format!("\"{}\"", "あ".repeat(21_844) + "aa");
        assert_eq!(japanese.len(), 65_536);
        assert!(read_websocket_message::<String>(&japanese).is_ok());
        // One byte over
        let over = format!("\"{}\"", "a".repeat(65_535));
        assert_eq!(
            read_websocket_message::<String>(&over),
            Err(WebSocketClose::TooLarge)
        );
        // The text as received is what is measured: a small value with whitespace around it is over
        let padded = format!("{}\"hi\"", " ".repeat(65_533));
        assert_eq!(padded.len(), 65_537);
        assert_eq!(
            read_websocket_message::<String>(&padded),
            Err(WebSocketClose::TooLarge)
        );
        // Too large is said before not JSON
        assert_eq!(
            read_websocket_message::<String>(&"x".repeat(70_000)),
            Err(WebSocketClose::TooLarge)
        );

        assert_eq!(WebSocketClose::TooLarge.code(), 1009);
        assert_eq!(WebSocketClose::Binary.code(), 1003);
        assert_eq!(WebSocketClose::NotOfTheType.code(), 1008);
    }

    struct MockSockets {
        attachments: RefCell<Vec<Option<String>>>,
        cache: RefCell<Vec<Option<Rc<Kept>>>>,
        use_cache: bool,
        epoch: Cell<u64>,
        reads: Cell<usize>,
        deserializations: Cell<usize>,
        key_cache: SessionKeyCache,
        key_lookups: Cell<usize>,
        valid_keys: Option<std::collections::HashSet<u32>>,
        fail_write: Cell<bool>,
        closed: RefCell<Vec<usize>>,
    }

    impl MockSockets {
        fn new(kepts: Vec<Option<Kept>>) -> Self {
            let attachments = kepts
                .into_iter()
                .map(|k| k.map(|k| serde_json::to_string(&k).unwrap()))
                .collect::<Vec<_>>();
            let len = attachments.len();
            Self {
                attachments: RefCell::new(attachments),
                cache: RefCell::new(vec![None; len]),
                use_cache: false,
                epoch: Cell::new(0),
                reads: Cell::new(0),
                deserializations: Cell::new(0),
                key_cache: SessionKeyCache::default(),
                key_lookups: Cell::new(0),
                valid_keys: None,
                fail_write: Cell::new(false),
                closed: RefCell::new(Vec::new()),
            }
        }

        fn new_cached(kepts: Vec<Option<Kept>>, valid_keys: impl IntoIterator<Item = u32>) -> Self {
            let attachments = kepts
                .iter()
                .map(|k| k.as_ref().map(|k| serde_json::to_string(k).unwrap()))
                .collect();
            let cache = kepts.into_iter().map(|k| k.map(Rc::new)).collect();
            Self {
                attachments: RefCell::new(attachments),
                cache: RefCell::new(cache),
                use_cache: true,
                epoch: Cell::new(0),
                reads: Cell::new(0),
                deserializations: Cell::new(0),
                key_cache: SessionKeyCache::default(),
                key_lookups: Cell::new(0),
                valid_keys: Some(valid_keys.into_iter().collect()),
                fail_write: Cell::new(false),
                closed: RefCell::new(Vec::new()),
            }
        }

        fn clear_caches(&self) {
            for slot in self.cache.borrow_mut().iter_mut() {
                *slot = None;
            }
            self.key_cache.valid.borrow_mut().clear();
        }

        fn reads(&self) -> usize {
            self.reads.get()
        }

        fn deserializations(&self) -> usize {
            self.deserializations.get()
        }

        fn key_lookups(&self) -> usize {
            self.key_lookups.get()
        }

        fn bump_epoch(&self) {
            self.epoch.set(self.epoch.get().wrapping_add(1));
        }

        fn set_attachment(&self, index: usize, kept: Option<&Kept>) {
            self.attachments.borrow_mut()[index] = kept.map(|k| serde_json::to_string(k).unwrap());
            if self.use_cache {
                self.cache.borrow_mut()[index] = kept.cloned().map(Rc::new);
            }
            self.bump_epoch();
        }

        fn stored(&self, index: usize) -> Option<Kept> {
            self.attachments.borrow()[index]
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
        }
    }

    impl MemberSockets for MockSockets {
        fn len(&self) -> usize {
            self.attachments.borrow().len()
        }

        fn mutation_epoch(&self) -> u64 {
            self.epoch.get()
        }

        fn read_kept(&self, index: usize) -> Option<Rc<Kept>> {
            self.reads.set(self.reads.get() + 1);
            let kept = if self.use_cache {
                let cached = self.cache.borrow()[index].clone();
                if let Some(cached) = cached {
                    cached
                } else {
                    self.deserializations.set(self.deserializations.get() + 1);
                    let text = self.attachments.borrow()[index].clone()?;
                    let parsed = serde_json::from_str::<Kept>(&text).ok().map(Rc::new)?;
                    self.cache.borrow_mut()[index] = Some(parsed.clone());
                    parsed
                }
            } else {
                self.deserializations.set(self.deserializations.get() + 1);
                let text = self.attachments.borrow()[index].clone()?;
                serde_json::from_str::<Kept>(&text).ok().map(Rc::new)?
            };
            if let Some(valid_keys) = &self.valid_keys {
                let paid = [Member::new("paid")];
                if refused_connection(&kept, &paid, Some(&paid), |number| {
                    self.key_cache.has_key(number, |n| {
                        self.key_lookups.set(self.key_lookups.get() + 1);
                        valid_keys.contains(&n)
                    })
                })
                .is_some()
                {
                    return None;
                }
            }
            Some(kept)
        }

        fn write_kept(&self, index: usize, kept: &Rc<Kept>) -> bool {
            if self.fail_write.get() {
                return false;
            }
            let Ok(text) = serde_json::to_string(kept.as_ref()) else {
                return false;
            };
            self.attachments.borrow_mut()[index] = Some(text);
            if self.use_cache {
                self.cache.borrow_mut()[index] = Some(kept.clone());
            }
            self.bump_epoch();
            true
        }

        fn close_ended(&self, index: usize, kept: Rc<Kept>) -> Result<()> {
            let updated = ended_kept(kept, true);
            let text = serde_json::to_string(updated.as_ref())
                .map_err(|e| Error::RustError(e.to_string()))?;
            self.attachments.borrow_mut()[index] = Some(text);
            if self.use_cache {
                self.cache.borrow_mut()[index] = Some(updated);
            }
            self.bump_epoch();
            self.closed.borrow_mut().push(index);
            Ok(())
        }
    }

    fn test_member(
        id: &str,
        session: &str,
        tag: &str,
        created_ms: u64,
        expires_ms: u64,
        checked_ms: u64,
    ) -> Kept {
        Kept {
            messages: None,
            id: id.into(),
            params: Vec::new(),
            member: Some(KeptMember {
                key_number: Some(1),
                user: format!("user-{id}"),
                tag: tag.into(),
                member: "paid".into(),
                session: session.into(),
                created_ms,
                expires_ms,
                checked_ms,
                ended: false,
                number: 1,
                deadline_ms: 0,
                entered: 0,
                lifetime: 0,
            }),
        }
    }

    fn valid_markers(keys: Vec<String>) -> std::collections::HashMap<String, room_check::Read> {
        keys.into_iter()
            .map(|k| (k, room_check::Read::Absent))
            .collect()
    }

    #[test]
    fn check_members_fast_path_and_due_path_read_counts() {
        use futures_util::FutureExt;

        let now = 10_000_000;
        let ttl = 3600;
        let check_failed = Cell::new(0);

        // 1. Fast-path broadcast (send_to_all): M=3 fresh members -> 1 * M reads, no KV read
        let sockets = MockSockets::new(vec![
            Some(test_member(
                "c1",
                "s1",
                "t1",
                now - 10_000,
                now + 600_000,
                now - 1_000,
            )),
            Some(test_member(
                "c2",
                "s2",
                "t2",
                now - 10_000,
                now + 600_000,
                now - 2_000,
            )),
            Some(test_member(
                "c3",
                "s3",
                "t3",
                now - 10_000,
                now + 600_000,
                now - 3_000,
            )),
        ]);
        let kv_called = Cell::new(false);
        let outcome = check_members_with(
            &sockets,
            None,
            || now,
            ttl,
            false,
            &check_failed,
            |keys| {
                kv_called.set(true);
                async move { valid_markers(keys) }
            },
        )
        .now_or_never()
        .unwrap();
        assert!(!kv_called.get());
        assert_eq!(
            sockets.reads(),
            3,
            "fast-path broadcast reads each member once"
        );
        assert!(outcome
            .kepts
            .iter()
            .all(|k| k
                .as_ref()
                .is_some_and(|k| k.current(now, outcome.since, ttl))));

        // 2. Due broadcast (send_to_all): M=3 due members -> 2 * M reads, all confirmed and updated
        let sockets = MockSockets::new(vec![
            Some(test_member(
                "c1",
                "s1",
                "t1",
                now - 120_000,
                now + 600_000,
                now - room_check::CHECK_EVERY_MS,
            )),
            Some(test_member(
                "c2",
                "s2",
                "t2",
                now - 120_000,
                now + 600_000,
                now - room_check::CHECK_EVERY_MS - 1,
            )),
            Some(test_member(
                "c3",
                "s3",
                "t3",
                now - 120_000,
                now + 600_000,
                now - room_check::CHECK_EVERY_MS - 2,
            )),
        ]);
        let outcome = check_members_with(
            &sockets,
            None,
            || now,
            ttl,
            false,
            &check_failed,
            |keys| async move { valid_markers(keys) },
        )
        .now_or_never()
        .unwrap();
        assert_eq!(
            sockets.reads(),
            6,
            "due broadcast reads each due member before and after await"
        );
        assert_eq!((outcome.ended, outcome.unknown), (0, 0));
        for (i, kept) in outcome.kepts.iter().enumerate() {
            let kept = kept.as_ref().expect("confirmed member kept");
            assert!(kept.current(now, outcome.since, ttl));
            assert_eq!(kept.member.as_ref().unwrap().checked_ms, now);
            assert_eq!(sockets.stored(i).unwrap().member.unwrap().checked_ms, now);
        }

        // 3. Mixed broadcast (2 due, 3 fresh, unchanged mutation epoch): M + D reads (no post-await rereads of fresh sockets)
        let mixed = MockSockets::new(vec![
            Some(test_member(
                "d1",
                "s1",
                "t1",
                now - 120_000,
                now + 600_000,
                now - room_check::CHECK_EVERY_MS,
            )),
            Some(test_member(
                "d2",
                "s2",
                "t2",
                now - 120_000,
                now + 600_000,
                now - room_check::CHECK_EVERY_MS - 1,
            )),
            Some(test_member(
                "f1",
                "s3",
                "t3",
                now - 10_000,
                now + 600_000,
                now - 1_000,
            )),
            Some(test_member(
                "f2",
                "s4",
                "t4",
                now - 10_000,
                now + 600_000,
                now - 2_000,
            )),
            Some(test_member(
                "f3",
                "s5",
                "t5",
                now - 10_000,
                now + 600_000,
                now - 3_000,
            )),
        ]);
        let outcome = check_members_with(
            &mixed,
            None,
            || now,
            ttl,
            false,
            &check_failed,
            |keys| async move { valid_markers(keys) },
        )
        .now_or_never()
        .unwrap();
        assert_eq!(mixed.reads(), 7, "mixed broadcast with unchanged epoch skips post-await rereads of fresh sockets (M + D)");
        assert!(outcome
            .kepts
            .iter()
            .all(|k| k
                .as_ref()
                .is_some_and(|k| k.current(now, outcome.since, ttl))));

        // 4. Connection::reply pattern (1 member): 1 read on fast path, 2 on due path
        let reply_fast = MockSockets::new(vec![Some(test_member(
            "r1",
            "s1",
            "t1",
            now - 10_000,
            now + 600_000,
            now - 1_000,
        ))]);
        let outcome = check_members_with(
            &reply_fast,
            None,
            || now,
            ttl,
            false,
            &check_failed,
            |keys| async move { valid_markers(keys) },
        )
        .now_or_never()
        .unwrap();
        assert_eq!(reply_fast.reads(), 1);
        assert!(outcome.kepts[0]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));

        let reply_due = MockSockets::new(vec![Some(test_member(
            "r2",
            "s2",
            "t2",
            now - 120_000,
            now + 600_000,
            now - room_check::CHECK_EVERY_MS,
        ))]);
        let outcome = check_members_with(
            &reply_due,
            None,
            || now,
            ttl,
            false,
            &check_failed,
            |keys| async move { valid_markers(keys) },
        )
        .now_or_never()
        .unwrap();
        assert_eq!(reply_due.reads(), 2);
        assert!(outcome.kepts[0]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));

        // 5. websocket_message pattern (pre-parsed): 1 total read on fast path, 2 total reads on due path
        let msg_fast = MockSockets::new(vec![Some(test_member(
            "m1",
            "s1",
            "t1",
            now - 10_000,
            now + 600_000,
            now - 1_000,
        ))]);
        let initial = msg_fast.read_kept(0);
        let outcome = check_members_with(
            &msg_fast,
            Some(vec![initial]),
            || now,
            ttl,
            false,
            &check_failed,
            |keys| async move { valid_markers(keys) },
        )
        .now_or_never()
        .unwrap();
        assert_eq!(
            msg_fast.reads(),
            1,
            "websocket_message fast path parses once total"
        );
        assert!(outcome.kepts[0]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));

        let msg_due = MockSockets::new(vec![Some(test_member(
            "m2",
            "s2",
            "t2",
            now - 120_000,
            now + 600_000,
            now - room_check::CHECK_EVERY_MS,
        ))]);
        let initial = msg_due.read_kept(0);
        let outcome = check_members_with(
            &msg_due,
            Some(vec![initial]),
            || now,
            ttl,
            false,
            &check_failed,
            |keys| async move { valid_markers(keys) },
        )
        .now_or_never()
        .unwrap();
        assert_eq!(
            msg_due.reads(),
            2,
            "websocket_message due path parses twice total"
        );
        assert!(outcome.kepts[0]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));
    }

    #[test]
    fn check_members_verdicts_cooldown_write_failure_and_post_await_terminal_events() {
        use futures_util::FutureExt;

        let now = 10_000_000;
        let ttl = 3600;
        let check_failed = Cell::new(0);

        // 1. Verdict::Ended closes the socket and returns None
        let sockets = MockSockets::new(vec![
            Some(test_member(
                "ended",
                "s_ended",
                "t1",
                now - 120_000,
                now + 600_000,
                now - room_check::CHECK_EVERY_MS,
            )),
            Some(test_member(
                "valid",
                "s_valid",
                "t2",
                now - 120_000,
                now + 600_000,
                now - room_check::CHECK_EVERY_MS,
            )),
        ]);
        let outcome = check_members_with(
            &sockets,
            None,
            || now,
            ttl,
            false,
            &check_failed,
            |keys| async move {
                let mut map = valid_markers(keys);
                map.insert(
                    crate::ended_ref_key("s_ended"),
                    room_check::Read::Present("1".into()),
                );
                map
            },
        )
        .now_or_never()
        .unwrap();
        assert_eq!((outcome.ended, outcome.unknown), (1, 0));
        assert!(outcome.kepts[0].is_none());
        assert_eq!(*sockets.closed.borrow(), vec![0]);
        assert!(sockets.stored(0).unwrap().member.unwrap().ended);
        assert!(outcome.kepts[1]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));

        // 2. Verdict::Unknown blocks delivery and arms CHECK_AGAIN_MS cooldown
        let sockets = MockSockets::new(vec![Some(test_member(
            "unk",
            "s_unk",
            "t3",
            now - 120_000,
            now + 600_000,
            now - room_check::CHECK_EVERY_MS,
        ))]);
        let outcome = check_members_with(
            &sockets,
            None,
            || now,
            ttl,
            false,
            &check_failed,
            |_keys| async { Default::default() },
        )
        .now_or_never()
        .unwrap();
        assert_eq!((outcome.ended, outcome.unknown), (0, 1));
        assert_eq!(check_failed.get(), now);
        assert!(!outcome.kepts[0]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));

        // 3. During CHECK_AGAIN_MS cooldown: KV is skipped, 1 read per socket, due blocked, fresh allowed
        let cooldown_now = now + room_check::CHECK_AGAIN_MS - 1;
        let sockets = MockSockets::new(vec![
            Some(test_member(
                "due",
                "s_due",
                "t4",
                now - 120_000,
                now + 600_000,
                now - room_check::CHECK_EVERY_MS,
            )),
            Some(test_member(
                "fresh",
                "s_fresh",
                "t5",
                now - 10_000,
                now + 600_000,
                now,
            )),
        ]);
        let kv_called = Cell::new(false);
        let outcome = check_members_with(
            &sockets,
            None,
            || cooldown_now,
            ttl,
            false,
            &check_failed,
            |keys| {
                kv_called.set(true);
                async move { valid_markers(keys) }
            },
        )
        .now_or_never()
        .unwrap();
        assert!(!kv_called.get());
        assert_eq!(sockets.reads(), 2);
        assert!(!outcome.kepts[0]
            .as_ref()
            .unwrap()
            .current(cooldown_now, outcome.since, ttl));
        assert!(outcome.kepts[1]
            .as_ref()
            .unwrap()
            .current(cooldown_now, outcome.since, ttl));

        // 4. serialize_attachment failure on Verdict::Valid returns unconfirmed Kept, blocks delivery, sets check_failed
        let check_failed = Cell::new(0);
        let sockets = MockSockets::new(vec![Some(test_member(
            "wf",
            "s_wf",
            "t6",
            now - 120_000,
            now + 600_000,
            now - room_check::CHECK_EVERY_MS,
        ))]);
        sockets.fail_write.set(true);
        let outcome = check_members_with(
            &sockets,
            None,
            || now,
            ttl,
            false,
            &check_failed,
            |keys| async move { valid_markers(keys) },
        )
        .now_or_never()
        .unwrap();
        assert_eq!((outcome.ended, outcome.unknown), (0, 1));
        assert_eq!(check_failed.get(), now);
        assert!(!outcome.kepts[0]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));

        // 5. Post-await terminal events during read_markers (mutation epoch changes -> all sockets refreshed):
        //    - index 0 (due): close_notice sets member.ended = true during await -> not overwritten, blocked
        //    - index 1 (due): take_closed clears attachment to None during await -> returns None, blocked
        //    - index 2 (non-due): close_notice sets member.ended = true during await -> re-read sees ended, blocked
        //    - index 3 (non-due): take_closed clears attachment to None during await -> re-read sees None, blocked
        //    - index 4 (non-due): untouched -> still allowed
        let check_failed = Cell::new(0);
        let mut due_ended_after = test_member(
            "d0",
            "s0",
            "t0",
            now - 120_000,
            now + 600_000,
            now - room_check::CHECK_EVERY_MS,
        );
        let due_cleared = test_member(
            "d1",
            "s1",
            "t1",
            now - 120_000,
            now + 600_000,
            now - room_check::CHECK_EVERY_MS,
        );
        let mut fresh_ended_after =
            test_member("f2", "s2", "t2", now - 10_000, now + 600_000, now - 1_000);
        let fresh_cleared = test_member("f3", "s3", "t3", now - 10_000, now + 600_000, now - 1_000);
        let fresh_ok = test_member("f4", "s4", "t4", now - 10_000, now + 600_000, now - 1_000);
        let sockets = MockSockets::new(vec![
            Some(due_ended_after.clone()),
            Some(due_cleared),
            Some(fresh_ended_after.clone()),
            Some(fresh_cleared),
            Some(fresh_ok),
        ]);
        let sockets_ref = &sockets;
        let outcome = check_members_with(
            sockets_ref,
            None,
            || now,
            ttl,
            false,
            &check_failed,
            |keys| async move {
                due_ended_after.member.as_mut().unwrap().ended = true;
                sockets_ref.set_attachment(0, Some(&due_ended_after));
                sockets_ref.set_attachment(1, None);
                fresh_ended_after.member.as_mut().unwrap().ended = true;
                sockets_ref.set_attachment(2, Some(&fresh_ended_after));
                sockets_ref.set_attachment(3, None);
                valid_markers(keys)
            },
        )
        .now_or_never()
        .unwrap();
        assert_eq!(
            sockets.reads(),
            10,
            "mutated mixed broadcast refreshes all sockets after await (2 * M)"
        );
        assert!(sockets.closed.borrow().is_empty());
        assert!(
            sockets.stored(0).unwrap().member.unwrap().ended,
            "post-await member.ended must not be overwritten"
        );
        assert!(!outcome.kepts[0]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));
        assert!(outcome.kepts[1].is_none());
        assert!(!outcome.kepts[2]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));
        assert!(outcome.kepts[3].is_none());
        assert!(outcome.kepts[4]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));

        // 6. Post-await mutation on a single non-due socket (e.g. close_notice) still refreshes non-due sockets even
        //    when due sockets are untouched.
        let check_failed = Cell::new(0);
        let due_ok = test_member(
            "d0",
            "s0",
            "t0",
            now - 120_000,
            now + 600_000,
            now - room_check::CHECK_EVERY_MS,
        );
        let mut fresh_ended =
            test_member("f1", "s1", "t1", now - 10_000, now + 600_000, now - 1_000);
        let sockets = MockSockets::new_cached(vec![Some(due_ok), Some(fresh_ended.clone())], [1]);
        let sockets_ref = &sockets;
        let outcome = check_members_with(
            sockets_ref,
            None,
            || now,
            ttl,
            false,
            &check_failed,
            |keys| async move {
                fresh_ended.member.as_mut().unwrap().ended = true;
                sockets_ref.set_attachment(1, Some(&fresh_ended));
                valid_markers(keys)
            },
        )
        .now_or_never()
        .unwrap();
        assert_eq!(
            sockets.deserializations(),
            0,
            "warm cached sockets perform 0 deserializations even when refreshed"
        );
        assert_eq!(
            sockets.key_lookups(),
            1,
            "single distinct key_number looked up once"
        );
        assert!(outcome.kepts[0]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));
        assert!(!outcome.kepts[1]
            .as_ref()
            .unwrap()
            .current(now, outcome.since, ttl));
    }

    #[test]
    fn session_key_cache_caches_validity_and_preserves_refusal_semantics() {
        let cache = SessionKeyCache::default();
        let calls = Cell::new(0usize);
        let lookup = |number: u32| {
            calls.set(calls.get() + 1);
            number == 2
        };

        // Valid key: looked up once, cached on repeat
        assert!(cache.has_key(2, lookup));
        assert!(cache.has_key(2, lookup));
        assert_eq!(
            calls.get(),
            1,
            "valid key_number must be cached after first lookup"
        );

        // Removed/malformed key: looked up once, cached as false on repeat
        assert!(!cache.has_key(1, lookup));
        assert!(!cache.has_key(1, lookup));
        assert_eq!(
            calls.get(),
            2,
            "invalid key_number must be cached after first lookup"
        );

        // Refusal and handshake HTTP status semantics remain unchanged
        let paid = [Member::new("paid")];
        let mut removed = test_member("r1", "s1", "t1", 1000, 9000, 1000);
        removed.member.as_mut().unwrap().key_number = Some(1);
        let code = refused_connection(&removed, &paid, Some(&paid), |n| cache.has_key(n, lookup));
        assert_eq!(code, Some(WEBSOCKET_CLOSE_SESSION_ENDED));
        assert_eq!(refusal_status(code.unwrap(), &removed, || Some(2)), 401);

        let mut newer = test_member("n1", "s2", "t2", 1000, 9000, 1000);
        newer.member.as_mut().unwrap().key_number = Some(3);
        let code = refused_connection(&newer, &paid, Some(&paid), |n| cache.has_key(n, lookup));
        assert_eq!(code, Some(WEBSOCKET_CLOSE_SESSION_ENDED));
        assert_eq!(refusal_status(code.unwrap(), &newer, || Some(2)), 503);

        let mut missing = test_member("m1", "s3", "t3", 1000, 9000, 1000);
        missing.member.as_mut().unwrap().key_number = None;
        let code = refused_connection(&missing, &paid, Some(&paid), |n| cache.has_key(n, lookup));
        assert_eq!(code, Some(WEBSOCKET_CLOSE_SESSION_ENDED));
        assert_eq!(refusal_status(code.unwrap(), &missing, || Some(2)), 401);
        assert_eq!(
            calls.get(),
            3,
            "only 3 distinct key numbers (2, 1, 3) should have triggered lookups"
        );
    }

    #[test]
    fn warm_and_cold_cached_broadcasts_regression() {
        use futures_util::FutureExt;

        let now = 10_000_000;
        let ttl = 3600;
        let check_failed = Cell::new(0);

        let mut m1 = test_member("c1", "s1", "t1", now - 10_000, now + 600_000, now - 1_000);
        let mut m2 = test_member("c2", "s2", "t2", now - 10_000, now + 600_000, now - 2_000);
        let m3 = test_member("c3", "s3", "t3", now - 10_000, now + 600_000, now - 3_000);
        let m4 = test_member(
            "c4",
            "s4",
            "t4",
            now - 120_000,
            now + 600_000,
            now - room_check::CHECK_EVERY_MS,
        );
        let m5 = test_member("c5", "s5", "t5", now - 10_000, now + 600_000, now - 4_000);
        m1.member.as_mut().unwrap().key_number = Some(1);
        m2.member.as_mut().unwrap().key_number = Some(2);

        // Simulate hibernation wake: cold caches before first broadcast
        let sockets = MockSockets::new_cached(
            vec![Some(m1), Some(m2), Some(m3), Some(m4), Some(m5)],
            [1, 2],
        );
        sockets.clear_caches();

        // Cold mixed broadcast (1 due, 4 fresh, 2 distinct key_numbers):
        // Hydrates all 5 sockets once (5 deserializations) and looks up each distinct key once (2 lookups).
        let outcome = check_members_with(
            &sockets,
            None,
            || now,
            ttl,
            false,
            &check_failed,
            |keys| async move { valid_markers(keys) },
        )
        .now_or_never()
        .unwrap();
        assert_eq!(
            sockets.deserializations(),
            5,
            "cold broadcast hydrates M sockets once"
        );
        assert_eq!(
            sockets.key_lookups(),
            2,
            "cold broadcast looks up each distinct key_number once"
        );
        assert_eq!(
            sockets.reads(),
            6,
            "unchanged epoch skips post-await rereads of 4 fresh sockets (5 + 1)"
        );
        assert!(outcome
            .kepts
            .iter()
            .all(|k| k
                .as_ref()
                .is_some_and(|k| k.current(now, outcome.since, ttl))));

        // Repeated warm fast-path broadcasts: 0 additional deserializations, 0 additional key lookups
        for _ in 0..5 {
            let outcome = check_members_with(
                &sockets,
                None,
                || now + 100,
                ttl,
                false,
                &check_failed,
                |keys| async move { valid_markers(keys) },
            )
            .now_or_never()
            .unwrap();
            assert!(outcome
                .kepts
                .iter()
                .all(|k| k
                    .as_ref()
                    .is_some_and(|k| k.current(now + 100, outcome.since, ttl))));
        }
        assert_eq!(
            sockets.deserializations(),
            5,
            "warm broadcasts must perform 0 JSON attachment parses"
        );
        assert_eq!(
            sockets.key_lookups(),
            2,
            "warm broadcasts must perform 0 cookie_key lookups"
        );

        // Warm due-path broadcast (every = true, no concurrent mutation): still 0 additional deserializations or key lookups
        let outcome = check_members_with(
            &sockets,
            None,
            || now + 200,
            ttl,
            true,
            &check_failed,
            |keys| async move { valid_markers(keys) },
        )
        .now_or_never()
        .unwrap();
        assert!(outcome
            .kepts
            .iter()
            .all(|k| k
                .as_ref()
                .is_some_and(|k| k.current(now + 200, outcome.since, ttl))));
        assert_eq!(
            sockets.deserializations(),
            5,
            "warm due broadcast must perform 0 JSON attachment parses"
        );
        assert_eq!(
            sockets.key_lookups(),
            2,
            "warm due broadcast must perform 0 cookie_key lookups"
        );
    }

    #[test]
    #[ignore]
    fn bench_kept_deserialization() {
        use std::hint::black_box;
        use std::time::Instant;

        let make_payload = |target_bytes: usize| -> String {
            let mut kept = test_member(
                "conn-01940000-0000-7000-8000-000000000001",
                "s1",
                "t1",
                1_700_000_000_000,
                1_700_086_400_000,
                1_700_000_000_000,
            );
            let base_len = serde_json::to_string(&kept).unwrap().len();
            let pad_len = target_bytes.saturating_sub(base_len + r#"["pad",""]"#.len() + 1);
            kept.params.push(("pad".into(), "x".repeat(pad_len)));
            let json = serde_json::to_string(&kept).unwrap();
            assert!(
                json.len() <= KEPT_MAX,
                "payload {} exceeds KEPT_MAX {}",
                json.len(),
                KEPT_MAX
            );
            json
        };

        let sample_secret = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        assert!(hermet_syntax::session_key_value_ok(sample_secret));

        let payloads = [
            ("1 KiB", make_payload(1024)),
            ("12 KiB (KEPT_MAX)", make_payload(KEPT_MAX)),
        ];
        let iters = 200usize;
        for (label, json) in &payloads {
            let parsed_once: Rc<Kept> = Rc::new(serde_json::from_str(json).unwrap());
            for sockets in [50usize, 200usize] {
                let cached_entries: Vec<Rc<Kept>> =
                    (0..sockets).map(|_| parsed_once.clone()).collect();
                let key_cache = SessionKeyCache::default();
                assert!(key_cache.has_key(1, |_| true));

                for (mode, passes_before, warm_reads_after) in [
                    ("fast-path send_to_all", 1usize, sockets),
                    ("mixed-due send_to_all (1 due)", 2usize, sockets + 1),
                ] {
                    // Warm up
                    for _ in 0..10 {
                        let parsed: Kept = serde_json::from_str(black_box(json.as_str())).unwrap();
                        black_box(parsed);
                    }
                    // Before: uncached JSON parse + session_key_name/session_key_value_ok per socket per pass
                    let start_before = Instant::now();
                    for _ in 0..iters {
                        for _ in 0..(sockets * passes_before) {
                            let parsed: Kept =
                                serde_json::from_str(black_box(json.as_str())).unwrap();
                            let name = hermet_syntax::session_key_name(black_box(1));
                            let ok = hermet_syntax::session_key_value_ok(black_box(sample_secret));
                            black_box((parsed, name, ok));
                        }
                    }
                    let before_us =
                        start_before.elapsed().as_secs_f64() * 1_000_000.0 / iters as f64;

                    // After: warm in-memory Rc<Kept> cache hit + cached SessionKeyCache::has_key (0 JSON parses, 0 FFI lookups)
                    let start_after = Instant::now();
                    for _ in 0..iters {
                        for i in 0..warm_reads_after {
                            let kept = cached_entries[i % sockets].clone();
                            let ok =
                                key_cache.has_key(black_box(1), |_| unreachable!("key cached"));
                            black_box((kept, ok));
                        }
                    }
                    let after_us = start_after.elapsed().as_secs_f64() * 1_000_000.0 / iters as f64;
                    println!(
                        "{label} ({} B) | {sockets} sockets | {mode}: before ({passes_before}x uncached) = {before_us:.1} us/broadcast, after (warm cached) = {after_us:.2} us/broadcast (saved {:.1} us, {:.2}%)",
                        json.len(),
                        before_us - after_us,
                        (1.0 - after_us / before_us) * 100.0,
                    );
                }
            }
        }
    }
}
