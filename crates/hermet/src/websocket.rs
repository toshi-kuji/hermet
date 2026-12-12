//! The site's WebSocket routes: the two Durable Object classes they run on.
//!
//! A mode that says a state for the routes in `cloudflare.rs` (`Worker::websockets`) has two classes of Hermet's in
//! its Worker: `HermetWebSocketRoom`, one object per room of a route, and `HermetWebSocketRegistry`, the record of
//! who is connected. [`websocket_classes!`](crate::websocket_classes) writes them into the site's code, and what each
//! class does is here.
//!
//! In this step the classes are declared, built, created at Cloudflare and deleted there. No request reaches them
//! yet: the Gate does not pass a connection on, and a handler has nothing to send with.

use worker::{Env, Request, Response, Result, State};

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

/// What the class `HermetWebSocketRoom` does: one object is one room of one route.
#[doc(hidden)]
pub struct WebSocketRoomObject;

impl WebSocketRoomObject {
    pub fn new(_state: State, _env: Env) -> Self {
        WebSocketRoomObject
    }

    /// Nothing calls a room yet, so there is nothing to answer with.
    pub async fn fetch(&self, _req: Request) -> Result<Response> {
        Response::error("Not Found", 404)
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
/// `src/lib.rs`, beside the Gate and the Renderer.
///
/// ```ignore
/// #[cfg(target_arch = "wasm32")]
/// mod worker_entry {
///     // … the Gate and the Renderer
///     hermet::websocket_classes!();
/// }
/// ```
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
    () => {
        // Set by the site's build script (hermet_build::run_site) for a mode whose Worker exports the two classes
        #[cfg(hermet_websocket_classes)]
        mod hermet_websocket_classes {
            // What `#[durable_object]` writes names `wasm_bindgen` by this name
            use ::worker::wasm_bindgen;

            #[::worker::durable_object]
            pub struct HermetWebSocketRoom($crate::WebSocketRoomObject);

            impl ::worker::DurableObject for HermetWebSocketRoom {
                fn new(state: ::worker::State, env: ::worker::Env) -> Self {
                    Self($crate::WebSocketRoomObject::new(state, env))
                }
                async fn fetch(&self, req: ::worker::Request) -> ::worker::Result<::worker::Response> {
                    self.0.fetch(req).await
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
