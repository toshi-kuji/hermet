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
