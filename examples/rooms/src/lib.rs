//! Rooms on a WebSocket route: the visitors of a room see each other's words as they are sent (`/rooms/{room}`).
//!
//! - `cloudflare.rs`: the routes are on (`.websockets(WebSockets::Enabled)`)
//! - `src/rooms.rs`: the route's typed constant, the three types of its messages, the function that chooses the room,
//!   the callbacks that run in the room, and the form's handler that sends to a room
//! - `src/components/room.html`: the Client Island that opens the connection from the page
//! - `src/manifest.rs`: the pages, the form and the route
//!
//! Nothing a visitor types is stored or shown to others: a visitor sends one of five words, with a button.

pub mod components;
pub mod pages;
pub mod rooms;

#[cfg(target_arch = "wasm32")]
mod manifest;

#[cfg(target_arch = "wasm32")]
mod bindings {
    hermet::bindings!();
}

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use worker::*;

    use crate::manifest;

    /// Gate: cache disabled. Runs on every request handled by the Worker, answers the WebSocket handshake, and
    /// calls the Shared Renderer for a page.
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    /// Shared Renderer: cache enabled. Returns only HTML that can be shared.
    #[event(fetch, entrypoint = "SharedRenderer")]
    async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    // Hermet's two Durable Object classes for WebSocket routes. A room is an object of the first, and runs the
    // callbacks of the same manifest as the Gate
    hermet::websocket_classes!(manifest::app());
}
