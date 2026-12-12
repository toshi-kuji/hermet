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
//! who is connected. [`websocket_classes!`](crate::websocket_classes) writes them into the site's code. Nothing calls
//! the record yet.

use std::{any::TypeId, cell::{OnceCell, RefCell}, future::Future, marker::PhantomData, pin::Pin, rc::Rc};

use serde::{de::DeserializeOwned, Serialize};
use worker::{console_error, console_warn, Env, Error, Method, Request, RequestInit, Response, Result, State, WebSocket, WebSocketIncomingMessage, WebSocketPair};

use crate::{runtime, App, GetDeps, Pattern, Reject, RouteParams, Session};

type Boxed<T> = Pin<Box<dyn Future<Output = T>>>;

/// The binding the Gate and the handlers reach the rooms through. `cloudflare.rs` writes it for a mode whose routes are
/// on (`WebSockets::Enabled`), and for no other: a Worker without it passes no connection and no message to a room.
pub use hermet_syntax::WEBSOCKET_ROOM_BINDING;
/// The section of the built Worker's Wasm that holds the IDs of the routes the site's code registers.
pub use hermet_syntax::WEBSOCKET_ROUTES_SECTION;
pub(crate) use hermet_syntax::WEBSOCKET_BINDING_PREFIX;

/// A fictitious host for the requests to a room's object. The object is chosen by its name, not by this.
const ROOM_ORIGIN: &str = "https://room.internal";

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
        write!(f, "the room name is {} bytes, and a room name is at most {} bytes", self.actual_bytes, self.max_bytes)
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
        return Err(RoomNameTooLong { actual_bytes: room.len(), max_bytes: WEBSOCKET_ROOM_NAME_MAX });
    }
    Ok(format!("v1:{}:{}:{}:{}", route_id.len(), route_id, room.len(), room))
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
        write!(f, "the message is {} bytes as JSON, and a message is at most {} bytes", self.actual_bytes, self.max_bytes)
    }
}

impl std::error::Error for MessageTooLarge {}

/// Whether a message of `bytes` bytes (its JSON text, in UTF-8) may travel.
pub fn websocket_message_size(bytes: usize) -> Result<(), MessageTooLarge> {
    if bytes > WEBSOCKET_MESSAGE_MAX {
        return Err(MessageTooLarge { actual_bytes: bytes, max_bytes: WEBSOCKET_MESSAGE_MAX });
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
pub fn read_websocket_message<T: serde::de::DeserializeOwned>(text: &str) -> std::result::Result<T, WebSocketClose> {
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
        if length.is_empty() || (length.len() > 1 && length.starts_with('0')) || !length.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let length: usize = length.parse().ok()?;
        (rest.len() >= length && rest.is_char_boundary(length)).then(|| rest.split_at(length))
    }
    let (route_id, rest) = counted(name.strip_prefix("v1:")?)?;
    let (room, rest) = counted(rest.strip_prefix(':')?)?;
    (rest.is_empty() && websocket_route_id_ok(route_id) && room.len() <= WEBSOCKET_ROOM_NAME_MAX).then_some((route_id, room))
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
        WebSocketRoute { id, types: PhantomData }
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
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    /// The connection's ID
    id: String,
    /// The route's values at the connection
    params: Vec<(String, String)>,
}

fn kept_of(ws: &WebSocket) -> Option<Rc<Kept>> {
    let text: String = ws.deserialize_attachment().ok()??;
    serde_json::from_str(&text).ok().map(Rc::new)
}

/// The one place a message is written to a socket: every send of a room ends here.
fn send_text(ws: &WebSocket, text: &str) {
    // A socket that is closing takes nothing more: not an error of the send
    let _ = ws.send_with_str(text);
}

#[derive(Clone)]
struct RoomInner {
    state: Rc<State>,
    route_id: &'static str,
    name: Rc<str>,
}

/// What a callback of a room works with: the room it runs in, the send to the whole room, and the room's storage.
///
/// It gives neither a socket nor the object's state: a message leaves a room only through Hermet's send.
pub struct RoomDeps<ToBrowser> {
    inner: RoomInner,
    types: PhantomData<fn(ToBrowser)>,
}

impl<S: Serialize> RoomDeps<S> {
    /// The ID of the route this room belongs to.
    pub fn route_id(&self) -> &'static str {
        self.inner.route_id
    }

    /// The room's name, as the route's function gave it.
    pub fn room(&self) -> &str {
        &self.inner.name
    }

    /// Sends a message to every connection of the room, the sender's included. A message over
    /// [`WEBSOCKET_MESSAGE_MAX`] is sent to no one, and the connections stay open.
    pub fn send_to_room(&self, message: &S) -> std::result::Result<(), RoomSendError> {
        let text = write_message(message)?;
        for ws in self.inner.state.get_websockets() {
            send_text(&ws, &text);
        }
        Ok(())
    }

    /// The room's storage: what this room keeps, apart from every other room.
    pub fn storage(&self) -> RoomStorage {
        RoomStorage { state: self.inner.state.clone() }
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
        serde_json::from_str(&text).map(Some).map_err(|e| Error::RustError(format!("the room's value under {key:?} does not fit the type asked for: {e}")))
    }

    /// Writes `value` under `key`, in place of what was there.
    pub async fn put<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let text = serde_json::to_string(value).map_err(|e| Error::RustError(format!("the room's value for {key:?} could not be written as JSON: {e}")))?;
        self.state.storage().put(&site_key(key), text).await
    }

    /// Deletes the value under `key`. `true` when there was one.
    pub async fn delete(&self, key: &str) -> Result<bool> {
        self.state.storage().delete(&site_key(key)).await
    }

    /// The values whose keys begin with `prefix`, in the order of their keys.
    pub async fn list<T: DeserializeOwned>(&self, prefix: &str) -> Result<Vec<(String, T)>> {
        let prefix = site_key(prefix);
        let found = self.state.storage().list_with_options(worker::durable::ListOptions::new().prefix(&prefix)).await?;
        let mut values = Vec::new();
        for entry in found.entries() {
            let entry = worker::js_sys::Array::from(&entry?);
            let (Some(key), Some(text)) = (entry.get(0).as_string(), entry.get(1).as_string()) else {
                continue;
            };
            let Some(key) = key.strip_prefix("site:") else {
                continue;
            };
            let value = serde_json::from_str(&text).map_err(|e| Error::RustError(format!("the room's value under {key:?} does not fit the type asked for: {e}")))?;
            values.push((key.to_string(), value));
        }
        Ok(values)
    }
}

/// A connection of a room, in a callback that belongs to one: what the Gate passed on with it, and the answer to it.
pub struct Connection<ToBrowser> {
    ws: WebSocket,
    kept: Rc<Kept>,
    types: PhantomData<fn(ToBrowser)>,
}

impl<S: Serialize> Connection<S> {
    /// The connection's ID: made by the Gate at the handshake, and the same in every callback of the connection.
    pub fn id(&self) -> &str {
        &self.kept.id
    }

    /// A value of the route's URL at the handshake (`{room}` of `/rooms/{room}/ws`).
    pub fn param(&self, name: &str) -> Option<&str> {
        self.kept.params.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// Sends a message to this connection alone. A message over [`WEBSOCKET_MESSAGE_MAX`] is not sent, and the
    /// connection stays open.
    pub fn reply(&self, message: &S) -> std::result::Result<(), RoomSendError> {
        send_text(&self.ws, &write_message(message)?);
        Ok(())
    }
}

/// A connection that has closed, in the callback that says so. There is no one to answer.
pub struct ClosedConnection {
    kept: Rc<Kept>,
}

impl ClosedConnection {
    /// The connection's ID, as in the callbacks before.
    pub fn id(&self) -> &str {
        &self.kept.id
    }

    /// A value of the route's URL at the handshake.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.kept.params.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

type ChooseFn = Box<dyn Fn(GetDeps, Option<Session>, RouteParams) -> Boxed<std::result::Result<Room, Reject>>>;
type OpenedFn<S> = Box<dyn Fn(RoomDeps<S>, Connection<S>) -> Boxed<Result<()>>>;
type MessageFn<B, S> = Box<dyn Fn(RoomDeps<S>, Connection<S>, B) -> Boxed<Result<()>>>;
type ClosedFn<S> = Box<dyn Fn(RoomDeps<S>, ClosedConnection) -> Boxed<Result<()>>>;
type FromHandlerFn<H, S> = Box<dyn Fn(RoomDeps<S>, H) -> Boxed<Result<()>>>;

/// A WebSocket route with its URL, its function and its callbacks, for `App::websocket`.
pub struct WebSocketAt<B, H, S> {
    route: WebSocketRoute<B, H, S>,
    pattern: Pattern,
    choose: ChooseFn,
    callbacks: Callbacks<B, H, S>,
}

struct Callbacks<B, H, S> {
    opened: Option<OpenedFn<S>>,
    message: Option<MessageFn<B, S>>,
    closed: Option<ClosedFn<S>>,
    from_handler: Option<FromHandlerFn<H, S>>,
}

/// A WebSocket route at a URL, with the function that chooses the room, for `App::websocket`:
///
/// ```ignore
/// app.websocket(
///     hermet::websocket_route!(routes::CHAT, "/rooms/{room}/ws", |_deps, _session, params| async move {
///         Ok(Room::named(params.require("room")?))
///     })
///     .message(|room, _from, post: Post| async move { Ok(room.send_to_room(&Line { text: post.text })?) }),
/// )
/// ```
///
/// - The route: its typed constant ([`WebSocketRoute`]), named as a constant.
/// - The URL pattern, as a page's.
/// - The function that chooses the room. It runs in the Gate for each handshake, after the Gate has checked that the
///   handshake comes from a page of the site itself. It receives what a GET handler receives and the route's values,
///   and answers with the room or with a refusal: a room named by the path, a room per member, a room the site first
///   looks up in its database. **Who may enter which room is decided here**: a room named by a value of the path
///   alone lets in everyone who may connect.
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
pub fn __websocket_route_at<B, H, S, F, Fut>(route: WebSocketRoute<B, H, S>, pattern: &str, room: F) -> WebSocketAt<B, H, S>
where
    B: DeserializeOwned + 'static,
    H: Serialize + DeserializeOwned + 'static,
    S: Serialize + 'static,
    F: Fn(GetDeps, Option<Session>, RouteParams) -> Fut + 'static,
    Fut: Future<Output = std::result::Result<Room, Reject>> + 'static,
{
    WebSocketAt {
        route,
        pattern: Pattern::parse(pattern),
        choose: Box::new(move |deps, session, params| Box::pin(room(deps, session, params))),
        callbacks: Callbacks { opened: None, message: None, closed: None, from_handler: None },
    }
}

impl<B: 'static, H: 'static, S: 'static> WebSocketAt<B, H, S> {
    pub(crate) fn pattern(&self) -> &Pattern {
        &self.pattern
    }

    /// Called in the room when a connection has opened. The connection is in the room already: a message sent to
    /// the room here reaches it too.
    pub fn opened<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(RoomDeps<S>, Connection<S>) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        self.callbacks.opened = Some(Box::new(move |room, connection| Box::pin(callback(room, connection))));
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
        F: Fn(RoomDeps<S>, Connection<S>, B) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        self.callbacks.message = Some(Box::new(move |room, connection, message| Box::pin(callback(room, connection, message))));
        self
    }

    /// Called in the room when a connection has closed.
    pub fn closed<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(RoomDeps<S>, ClosedConnection) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        self.callbacks.closed = Some(Box::new(move |room, connection| Box::pin(callback(room, connection))));
        self
    }

    /// Called in the room for each message a handler of the site sent (`Deps::room`), with the message read as the
    /// route's `FromHandler`. What the callback answers is what the handler's send answers. A room that only passes
    /// an update on sends it to the room here; a room that keeps what was said saves it first.
    pub fn from_handler<F, Fut>(mut self, callback: F) -> Self
    where
        F: Fn(RoomDeps<S>, H) -> Fut + 'static,
        Fut: Future<Output = Result<()>> + 'static,
    {
        self.callbacks.from_handler = Some(Box::new(move |room, message| Box::pin(callback(room, message))));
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
    fn opened(&self, room: RoomInner, ws: WebSocket, kept: Rc<Kept>) -> Boxed<Result<()>>;
    /// `Err`: the message does not fit what the route declared, and no callback was called
    fn message(&self, room: RoomInner, ws: WebSocket, kept: Rc<Kept>, text: String) -> std::result::Result<Boxed<Result<()>>, WebSocketClose>;
    fn closed(&self, room: RoomInner, kept: Rc<Kept>) -> Boxed<Result<()>>;
    fn from_handler(&self, room: RoomInner, text: String) -> Boxed<FromHandler>;
}

fn done() -> Boxed<Result<()>> {
    Box::pin(async { Ok(()) })
}

impl<B: DeserializeOwned + 'static, H: DeserializeOwned + 'static, S: 'static> RoomRoute for Callbacks<B, H, S> {
    fn opened(&self, room: RoomInner, ws: WebSocket, kept: Rc<Kept>) -> Boxed<Result<()>> {
        match &self.opened {
            Some(callback) => callback(RoomDeps { inner: room, types: PhantomData }, Connection { ws, kept, types: PhantomData }),
            None => done(),
        }
    }

    fn message(&self, room: RoomInner, ws: WebSocket, kept: Rc<Kept>, text: String) -> std::result::Result<Boxed<Result<()>>, WebSocketClose> {
        let message: B = read_websocket_message(&text)?;
        Ok(match &self.message {
            Some(callback) => callback(RoomDeps { inner: room, types: PhantomData }, Connection { ws, kept, types: PhantomData }, message),
            None => done(),
        })
    }

    fn closed(&self, room: RoomInner, kept: Rc<Kept>) -> Boxed<Result<()>> {
        match &self.closed {
            Some(callback) => callback(RoomDeps { inner: room, types: PhantomData }, ClosedConnection { kept }),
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
        let called = callback(RoomDeps { inner: room, types: PhantomData }, message);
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
    room: Rc<dyn RoomRoute>,
}

/// What a manifest with a WebSocket route carries of the routes' code. A manifest without a route has none, and the
/// code of a handshake is not in its Worker.
pub(crate) struct WebSocketHooks {
    /// The Gate's entry: the answer to a request at a route's URL, or `None` for a path that is no route's.
    pub(crate) answer: for<'a> fn(&'a App, &'a Request, &'a Env, &'a worker::Url, &'a str) -> Option<Pin<Box<dyn Future<Output = Result<Response>> + 'a>>>,
    /// Stops the manifest (a panic, as the other checks of its routes) when a route of it (`own`) has the shape of
    /// `pattern`, the path of something that answers GET and is registered after the route.
    pub(crate) refuse_same_shape: fn(u64, &str, &Pattern),
}

static HOOKS: WebSocketHooks = WebSocketHooks { answer, refuse_same_shape };

fn answer<'a>(app: &'a App, req: &'a Request, env: &'a Env, url: &'a worker::Url, path: &'a str) -> Option<Pin<Box<dyn Future<Output = Result<Response>> + 'a>>> {
    let (entry, params) = find(app, path)?;
    Some(Box::pin(connect(app, entry, params, req, env, url, path)))
}

fn refuse_same_shape(own: u64, kind: &str, pattern: &Pattern) {
    if let Some(route) = routes_of(own).iter().find(|route| route.pattern.same_shape(pattern)) {
        panic!("{kind} path {} has the same shape as the WebSocket route {}, declared earlier (one of the two would never be selected)", pattern.source(), route.pattern.source());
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

/// Adds a route to a manifest whose routes so far are `own`. Returns the manifest's routes with the new one, and the
/// Gate's entries. Stops at startup if the manifest has a route with the same ID already.
pub(crate) fn register<B, H, S>(own: u64, at: WebSocketAt<B, H, S>) -> (u64, &'static WebSocketHooks)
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
                all.push(Rc::new(WebSocketEntry { id, types, pattern: at.pattern, choose: at.choose, room: Rc::new(at.callbacks) }));
                all.len() - 1
            }
        };
        (own | (1 << entry), &HOOKS)
    })
}

/// The routes of a manifest.
fn routes_of(own: u64) -> Vec<Rc<WebSocketEntry>> {
    ROUTES.with(|all| all.borrow().iter().enumerate().filter(|(i, _)| own & (1 << i) != 0).map(|(_, e)| e.clone()).collect())
}

/// The WebSocket route for `path`, with the path's values. Among the routes the one whose fixed segment comes first
/// wins, and a GET API, a page or a file that would win over it by the same rule keeps the path.
fn find(app: &App, path: &str) -> Option<(Rc<WebSocketEntry>, RouteParams)> {
    let routes = routes_of(app.websockets);
    let (entry, params) = crate::best_match(routes.iter().map(|e| (&e.pattern, e)), path)?;
    if app.get_pattern_for(path).is_some_and(|other| other.beats(&entry.pattern)) {
        return None;
    }
    Some((entry.clone(), params))
}

/// The namespace of the rooms, or `None` in a Worker whose mode has the routes stopped or says nothing of them.
fn rooms(env: &Env) -> Option<worker::ObjectNamespace> {
    let binding = worker::js_sys::Reflect::get(env, &worker::wasm_bindgen::JsValue::from(WEBSOCKET_ROOM_BINDING)).ok()?;
    if binding.is_undefined() || binding.is_null() {
        return None;
    }
    env.durable_object(WEBSOCKET_ROOM_BINDING).ok()
}

/// The Gate's part of a handshake: where it comes from, the site's function, and the pass to the room's object.
async fn connect(app: &App, entry: Rc<WebSocketEntry>, params: RouteParams, req: &Request, env: &Env, url: &worker::Url, path: &str) -> Result<Response> {
    let headers = req.headers();
    // A plain GET of the route's URL: there is nothing to show
    if !headers.get("upgrade")?.is_some_and(|u| u.eq_ignore_ascii_case("websocket")) || req.method() != Method::Get {
        return runtime::plain(426, "Upgrade Required");
    }
    let (site, origin) = (headers.get("sec-fetch-site")?, headers.get("origin")?);
    if !crate::websocket_origin_allowed(site.as_deref(), origin.as_deref(), &url.origin().ascii_serialization()) {
        console_warn!("WebSocket handshake at {path} refused: it does not come from a page of this site (sec-fetch-site={site:?} origin={origin:?})");
        return runtime::plain(403, "Forbidden");
    }
    let Some(rooms) = rooms(env) else {
        console_warn!("WebSocket handshake at {path} refused: the WebSocket routes are not on in this mode (cloudflare.rs: .websockets(WebSockets::Enabled)); 503");
        return runtime::plain(503, "Service Unavailable");
    };
    let cookie_header = headers.get("cookie")?;
    let (_, session) = runtime::load_session(app.sessions.as_deref(), env, cookie_header.as_deref()).await?;
    let deps = GetDeps::new(app.bindings(env), cookie_header);
    let kept = Kept { id: hex(&runtime::random_16()?), params: params.pairs().to_vec() };
    let room = match (entry.choose)(deps, session, params).await {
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
    let to = worker::Url::parse_with_params(&format!("{ROOM_ORIGIN}/connect"), [("kept", kept.as_str())]).map_err(|e| Error::RustError(e.to_string()))?;
    let upgrade = worker::Headers::new();
    upgrade.set("upgrade", "websocket")?;
    let mut init = RequestInit::new();
    init.with_headers(upgrade);
    let answer = rooms.get_by_name(&name)?.fetch_with_request(Request::new_with_init(to.as_str(), &init)?).await?;
    let status = answer.status_code();
    match answer.websocket() {
        // A new 101 around the room's socket: the headers of the room's own answer cannot be changed, and a
        // middleware's `after` adds to this one
        Some(socket) if status == 101 => Response::from_websocket(socket),
        _ if status == 503 => {
            console_warn!("WebSocket handshake at {path} refused: the room's object does not have the route {:?} on; 503", entry.id);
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
    /// or the room runs a version that has. The message reached no callback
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
            WebSocketSendError::NotJson(e) => write!(f, "the message could not be written as JSON: {e}"),
            WebSocketSendError::NotRegistered => f.write_str("the WebSocket route is not registered in the manifest (App::websocket)"),
            WebSocketSendError::Stopped => f.write_str("the WebSocket routes are not on in this mode"),
            WebSocketSendError::NoCallback => f.write_str("the WebSocket route has no callback for messages from handlers (from_handler)"),
            WebSocketSendError::CallbackFailed => f.write_str("the room's callback answered an error"),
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
pub(crate) fn room_call<B: 'static, H: 'static, S: 'static>(env: &Env, route: WebSocketRoute<B, H, S>, room: &str) -> RoomCall<H> {
    let types = TypeId::of::<WebSocketRoute<B, H, S>>();
    let registered = ROUTES.with(|all| all.borrow().iter().any(|e| e.id == route.id && e.types == types));
    RoomCall { env: env.clone(), route_id: route.id, registered, room: room.to_string(), types: PhantomData }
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
        let name = websocket_object_name(self.route_id, &self.room).map_err(WebSocketSendError::RoomNameTooLong)?;
        let rooms = rooms(&self.env).ok_or(WebSocketSendError::Stopped)?;
        let unreachable = |e: Error| WebSocketSendError::Unreachable(e.to_string());
        let mut init = RequestInit::new();
        init.with_method(Method::Post).with_body(Some(worker::wasm_bindgen::JsValue::from_str(&text)));
        let request = Request::new_with_init(&format!("{ROOM_ORIGIN}/send"), &init).map_err(unreachable)?;
        let answer = rooms.get_by_name(&name).map_err(unreachable)?.fetch_with_request(request).await.map_err(unreachable)?;
        match answer.status_code() {
            204 => Ok(()),
            503 => Err(WebSocketSendError::Stopped),
            501 => Err(WebSocketSendError::NoCallback),
            500 => Err(WebSocketSendError::CallbackFailed),
            status => Err(WebSocketSendError::Unreachable(format!("the room's object answered {status}"))),
        }
    }
}

/// What the class `HermetWebSocketRoom` does: one object is one room of one route.
///
/// The object accepts the connections the Gate passes on, so that it can sleep between messages (the Hibernation
/// API), and calls the callbacks of the route whose ID its own name carries.
#[doc(hidden)]
pub struct WebSocketRoomObject {
    state: Rc<State>,
    env: Env,
    /// The site's manifest
    app: fn() -> App,
    /// The route of this room in the manifest. `None` inside: the manifest has no such route
    route: OnceCell<Option<(&'static str, Rc<dyn RoomRoute>)>>,
}

impl WebSocketRoomObject {
    pub fn new(state: State, env: Env, app: fn() -> App) -> Self {
        WebSocketRoomObject { state: Rc::new(state), env, app, route: OnceCell::new() }
    }

    /// The room and its route, or `None` where the route is stopped: the mode of this version has the routes
    /// stopped, or its manifest has no route of this room's ID. The connections the room still holds are then
    /// closed, and nothing is sent to them.
    fn room(&self) -> Option<(RoomInner, Rc<dyn RoomRoute>)> {
        let name = self.state.id().name()?;
        let (route_id, room) = websocket_object_name_parts(&name)?;
        let route = self.route.get_or_init(|| {
            let app = (self.app)();
            let entry = routes_of(app.websockets).into_iter().find(|e| e.id == route_id)?;
            Some((entry.id, entry.room.clone()))
        });
        match (rooms(&self.env), route) {
            (Some(_), Some((id, route))) => Some((RoomInner { state: self.state.clone(), route_id: id, name: Rc::from(room) }, route.clone())),
            _ => {
                for ws in self.state.get_websockets() {
                    let _ = ws.close(Some(1001), Some("the route is stopped"));
                }
                None
            }
        }
    }

    pub async fn fetch(&self, mut req: Request) -> Result<Response> {
        let Some((room, route)) = self.room() else {
            return Response::error("Service Unavailable", 503);
        };
        let url = req.url()?;
        match (req.method(), url.path()) {
            (Method::Get, "/connect") => {
                let Some(kept) = url.query_pairs().find(|(name, _)| name == "kept").map(|(_, value)| value.into_owned()) else {
                    return Response::error("Bad Request", 400);
                };
                let Ok(read) = serde_json::from_str::<Kept>(&kept) else {
                    return Response::error("Bad Request", 400);
                };
                let pair = WebSocketPair::new()?;
                self.state.accept_web_socket(&pair.server);
                pair.server.serialize_attachment(kept)?;
                if let Err(e) = route.opened(room.clone(), pair.server.clone(), Rc::new(read)).await {
                    console_error!("WebSocket route {:?}, room {:?}: the callback for an opened connection failed: {e}", room.route_id, &*room.name);
                    let _ = pair.server.close(Some(1011), Some("the room could not open the connection"));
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

    pub async fn websocket_message(&self, ws: WebSocket, message: WebSocketIncomingMessage) -> Result<()> {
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
        let Some(kept) = kept_of(&ws) else {
            // Not a connection the Gate passed on
            let _ = ws.close(Some(1011), Some("the connection is not known"));
            return Ok(());
        };
        match route.message(room.clone(), ws.clone(), kept, text) {
            Ok(called) => {
                if let Err(e) = called.await {
                    console_error!("WebSocket route {:?}, room {:?}: the callback for a message failed: {e}", room.route_id, &*room.name);
                }
            }
            Err(why) => close(why),
        }
        Ok(())
    }

    pub async fn websocket_close(&self, ws: WebSocket, code: usize, reason: String, _was_clean: bool) -> Result<()> {
        // What is kept with the socket, read before the close is answered
        let kept = kept_of(&ws);
        // 1005 (no status) and 1006 cannot be sent in a Close frame
        let code = if (1000..=4999).contains(&code) && code != 1005 && code != 1006 { code as u16 } else { 1000 };
        let _ = ws.close(Some(code), Some(reason));
        let (Some((room, route)), Some(kept)) = (self.room(), kept) else {
            return Ok(());
        };
        if let Err(e) = route.closed(room.clone(), kept).await {
            console_error!("WebSocket route {:?}, room {:?}: the callback for a closed connection failed: {e}", room.route_id, &*room.name);
        }
        Ok(())
    }

    pub async fn websocket_error(&self, _ws: WebSocket, error: Error) -> Result<()> {
        console_warn!("WebSocket room {:?}: a connection failed: {error}", self.state.id().name().unwrap_or_default());
        Ok(())
    }
}

/// What the class `HermetWebSocketRegistry` does: one object is the record of one member's connections.
#[doc(hidden)]
pub struct WebSocketRegistryObject;

impl WebSocketRegistryObject {
    pub fn new(_state: State, _env: Env) -> Self {
        WebSocketRegistryObject
    }

    /// Nothing calls the record yet, so there is nothing to answer with.
    pub async fn fetch(&self, _req: Request) -> Result<Response> {
        Response::error("Not Found", 404)
    }
}

/// Hermet's two Durable Object classes for the site's WebSocket routes, written into the site's code: once, in
/// `src/lib.rs`, beside the Gate and the Renderer, with the site's manifest.
///
/// ```ignore
/// #[cfg(target_arch = "wasm32")]
/// mod worker_entry {
///     // … the Gate and the Renderer
///     hermet::websocket_classes!(manifest::app());
/// }
/// ```
///
/// A room's object runs the callbacks the manifest registered for its route (`App::websocket`), so the line is given
/// the same manifest as the Gate.
///
/// The line is the same in every mode. What it writes is decided by the mode being built, in `cloudflare.rs`
/// (`Worker::websockets`): with `WebSockets::Enabled` or `WebSockets::DisabledKeepData` the Worker exports the
/// classes `HermetWebSocketRoom` and `HermetWebSocketRegistry`; with `WebSockets::DeleteData`, and in a mode that
/// says nothing of WebSocket routes, the line writes nothing and the Worker carries none of their code. The site
/// declares neither class in `Worker::exports` and writes no binding for them.
///
/// The site's package needs `worker` among its dependencies, as it does for the Gate and the Renderer.
#[macro_export]
macro_rules! websocket_classes {
    ($app:expr) => {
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
                    Self($crate::WebSocketRoomObject::new(state, env, || $app))
                }
                async fn fetch(&self, req: ::worker::Request) -> ::worker::Result<::worker::Response> {
                    self.0.fetch(req).await
                }
                async fn websocket_message(&self, ws: ::worker::WebSocket, message: ::worker::WebSocketIncomingMessage) -> ::worker::Result<()> {
                    self.0.websocket_message(ws, message).await
                }
                async fn websocket_close(&self, ws: ::worker::WebSocket, code: usize, reason: String, was_clean: bool) -> ::worker::Result<()> {
                    self.0.websocket_close(ws, code, reason, was_clean).await
                }
                async fn websocket_error(&self, ws: ::worker::WebSocket, error: ::worker::Error) -> ::worker::Result<()> {
                    self.0.websocket_error(ws, error).await
                }
            }

            #[::worker::durable_object]
            pub struct HermetWebSocketRegistry($crate::WebSocketRegistryObject);

            impl ::worker::DurableObject for HermetWebSocketRegistry {
                fn new(state: ::worker::State, env: ::worker::Env) -> Self {
                    Self($crate::WebSocketRegistryObject::new(state, env))
                }
                async fn fetch(&self, req: ::worker::Request) -> ::worker::Result<::worker::Response> {
                    self.0.fetch(req).await
                }
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    static GENERATED: crate::Generated = crate::Generated { head: "", csp: "default-src 'none'", form_redirects: &[], fixed_files: &[], public_origin: None, page_scripts: &[], files: &[], html_key: "" };

    /// A route is registered with the macro: the value for `App::websocket`, and what the build reads.
    #[test]
    fn a_registration_and_what_the_build_reads() {
        const CHAT: WebSocketRoute<String, String, String> = WebSocketRoute::new("chat");
        let at = crate::websocket_route!(CHAT, "/rooms/{room}/ws", |_deps, _session, _params| async { Ok(Room::named("lobby")) });
        assert_eq!((at.route.id(), at.pattern.source()), ("chat", "/rooms/{room}/ws".to_string()));
        // The entry the macro leaves in the Wasm: the length of the ID, then the ID
        const ENTRY: [u8; 5] = __websocket_route_entry("chat");
        assert_eq!(&ENTRY, b"\x04chat");
        assert_eq!(__websocket_route_entry::<65>(&"a".repeat(64))[0], 64);
        // The macro writes the section under the name the build reads it by
        assert!(include_str!("websocket.rs").contains(&format!("#[unsafe(link_section = \"{WEBSOCKET_ROUTES_SECTION}\")]")));
    }

    /// A route and something that answers GET with the route's shape: the manifest stops, whichever is registered
    /// first. One of another shape that matches the same paths is not refused.
    #[test]
    fn a_route_with_the_shape_of_what_answers_get() {
        const SAME: WebSocketRoute<String, String, String> = WebSocketRoute::new("same");
        fn route(pattern: &str) -> WebSocketAt<String, String, String> {
            crate::websocket_route!(SAME, pattern, |_deps, _session, _params| async { Ok(Room::named("lobby")) })
        }
        async fn api(_deps: GetDeps, _session: Option<Session>, _query: crate::Query) -> std::result::Result<u8, Reject> {
            Ok(0)
        }
        async fn text(_shared: crate::Shared, _params: RouteParams) -> crate::Result<Option<crate::Text>> {
            Ok(None)
        }
        fn app() -> App {
            App::new(&GENERATED)
        }
        let stopped = |build: fn() -> App| {
            let why = std::panic::catch_unwind(build).err().expect("the manifest was built");
            why.downcast_ref::<String>().cloned().unwrap()
        };
        let builds: [(fn() -> App, fn() -> App, &str, &str); 2] = [
            (|| app().api(crate::Api::get("/live/ws", api)).websocket(route("/live/ws")), || app().websocket(route("/live/ws")).api(crate::Api::get("/live/ws", api)), "GET API", "/live/ws"),
            (
                || app().download(crate::Download::public("/rooms/{name}/ws", text).cache(crate::Cache::Ttl(60))).websocket(route("/rooms/{room}/ws")),
                || app().websocket(route("/rooms/{room}/ws")).download(crate::Download::public("/rooms/{name}/ws", text).cache(crate::Cache::Ttl(60))),
                "public text",
                "/rooms/{name}/ws",
            ),
        ];
        for (get_first, route_first, kind, path) in builds {
            let route_path = path.replace("{name}", "{room}");
            assert_eq!(stopped(get_first), format!("WebSocket route path {route_path} has the same shape as {path}, declared earlier (the later one would never be selected)"));
            assert_eq!(stopped(route_first), format!("{kind} path {path} has the same shape as the WebSocket route {route_path}, declared earlier (one of the two would never be selected)"));
        }
        // Another shape: both are in the manifest, in either order
        let _ = app().websocket(route("/rooms/{room}/ws")).api(crate::Api::get("/rooms/list/ws", api));
        let _ = app().api(crate::Api::get("/rooms/list/ws", api)).websocket(route("/rooms/{room}/ws"));
        // The same ID twice in one manifest
        assert!(stopped(|| app().websocket(route("/a/ws")).websocket(route("/b/ws"))).contains("the WebSocket route ID \"same\" is registered twice"));
    }

    #[test]
    fn route_ids() {
        for ok in ["a", "rooms", "chat-2", "a_b", "z9", &"a".repeat(64)] {
            assert!(websocket_route_id_ok(ok), "{ok}");
        }
        for bad in ["", "Rooms", "9a", "_a", "-a", "a b", "a:b", "a/b", "a.b", "部屋", "aé", &"a".repeat(65)] {
            assert!(!websocket_route_id_ok(bad), "{bad}");
        }
        // Usable where a constant is declared
        const _: () = assert!(websocket_route_id_ok("rooms"));
    }

    #[test]
    fn object_names() {
        assert_eq!(websocket_object_name("rooms", "a:bc").unwrap(), "v1:5:rooms:4:a:bc");
        assert_eq!(websocket_object_name("rooms", "").unwrap(), "v1:5:rooms:0:");
        // Bytes, not characters
        assert_eq!(websocket_object_name("rooms", "部屋").unwrap(), "v1:5:rooms:6:部屋");
        // Pairs that would meet without the lengths
        assert_ne!(websocket_object_name("a", "b:1:c").unwrap(), websocket_object_name("a-b", "c").unwrap());
        assert_ne!(websocket_object_name("a", "1:b").unwrap(), websocket_object_name("a", "b").unwrap());

        let longest = websocket_object_name(&"a".repeat(64), &"x".repeat(512)).unwrap();
        assert_eq!(longest.len(), 587);
        assert_eq!(
            websocket_object_name("rooms", &"x".repeat(513)),
            Err(RoomNameTooLong { actual_bytes: 513, max_bytes: 512 })
        );
        // 171 characters of 3 bytes are 513 bytes
        assert!(websocket_object_name("rooms", &"あ".repeat(170)).is_ok());
        assert!(websocket_object_name("rooms", &"あ".repeat(171)).is_err());
    }

    #[test]
    fn object_names_read_back() {
        for (route, room) in [("rooms", "a:bc"), ("rooms", ""), ("rooms", "部屋"), ("a", "b:1:c"), ("a-b", "c"), ("a", "1:b"), ("z_9", "v1:1:a:1:b")] {
            let name = websocket_object_name(route, room).unwrap();
            assert_eq!(websocket_object_name_parts(&name), Some((route, room)), "{name}");
        }
        let longest = websocket_object_name(&"a".repeat(64), &"x".repeat(512)).unwrap();
        assert!(websocket_object_name_parts(&longest).is_some());
        for bad in [
            "", "v1:", "v2:5:rooms:1:a", "v1:5:rooms", "v1:5:rooms:", "v1:5:rooms:1:", "v1:5:rooms:1:ab", "v1:05:rooms:1:a", "v1:5:rooms:01:a", "v1:5:Rooms:1:a",
            "v1:0::1:a", "v1:4:rooms:1:a", "v1:5:rooms:2:部", "v1:-1:rooms:1:a", "v1:5:rooms:+1:a", "room",
        ] {
            assert_eq!(websocket_object_name_parts(bad), None, "{bad}");
        }
        // A room name over the largest size is no room's name
        assert_eq!(websocket_object_name_parts(&format!("v1:5:rooms:513:{}", "x".repeat(513))), None);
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
        assert!(matches!(write_message(&"a".repeat(65_535)), Err(RoomSendError::TooLarge(MessageTooLarge { actual_bytes: 65_537, max_bytes: 65_536 }))));
        assert_eq!(write_message(&("あ".repeat(21_844) + "aa")).unwrap().len(), 65_536);
        assert!(matches!(write_message(&"あ".repeat(21_845)), Err(RoomSendError::TooLarge(MessageTooLarge { actual_bytes: 65_537, max_bytes: 65_536 }))));
        // A map whose keys are not strings is not JSON
        let map: std::collections::BTreeMap<(u8, u8), u8> = [((1, 2), 3)].into();
        assert!(matches!(write_message(&map), Err(RoomSendError::NotJson(_))));
    }

    #[test]
    fn message_sizes() {
        assert_eq!(websocket_message_size(0), Ok(()));
        assert_eq!(websocket_message_size(65_536), Ok(()));
        assert_eq!(websocket_message_size(65_537), Err(MessageTooLarge { actual_bytes: 65_537, max_bytes: 65_536 }));
    }

    #[test]
    fn messages_from_a_browser() {
        #[derive(serde::Deserialize, Debug, PartialEq)]
        struct Post {
            text: String,
        }

        assert_eq!(read_websocket_message::<Post>(r#"{"text":"hi"}"#), Ok(Post { text: "hi".into() }));
        // A String travels as a JSON string
        assert_eq!(read_websocket_message::<String>(r#""hi""#), Ok("hi".to_string()));
        assert_eq!(read_websocket_message::<String>("hi"), Err(WebSocketClose::NotOfTheType));
        assert_eq!(read_websocket_message::<Post>(r#"{"text":1}"#), Err(WebSocketClose::NotOfTheType));
        assert_eq!(read_websocket_message::<Post>("{"), Err(WebSocketClose::NotOfTheType));

        // Exactly the largest size, in ASCII and in characters of several bytes: 65,536 - 2 quotes
        let ascii = format!("\"{}\"", "a".repeat(65_534));
        assert_eq!(ascii.len(), 65_536);
        assert!(read_websocket_message::<String>(&ascii).is_ok());
        let japanese = format!("\"{}\"", "あ".repeat(21_844) + "aa");
        assert_eq!(japanese.len(), 65_536);
        assert!(read_websocket_message::<String>(&japanese).is_ok());
        // One byte over
        let over = format!("\"{}\"", "a".repeat(65_535));
        assert_eq!(read_websocket_message::<String>(&over), Err(WebSocketClose::TooLarge));
        // The text as received is what is measured: a small value with whitespace around it is over
        let padded = format!("{}\"hi\"", " ".repeat(65_533));
        assert_eq!(padded.len(), 65_537);
        assert_eq!(read_websocket_message::<String>(&padded), Err(WebSocketClose::TooLarge));
        // Too large is said before not JSON
        assert_eq!(read_websocket_message::<String>(&"x".repeat(70_000)), Err(WebSocketClose::TooLarge));

        assert_eq!(WebSocketClose::TooLarge.code(), 1009);
        assert_eq!(WebSocketClose::Binary.code(), 1003);
        assert_eq!(WebSocketClose::NotOfTheType.code(), 1008);
    }
}
