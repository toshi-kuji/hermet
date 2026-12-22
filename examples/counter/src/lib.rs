//! A counter kept by a Durable Object (Cloudflare Durable Objects): a form adds one to it, and the page shows the
//! number (`/`).
//!
//! - `cloudflare.rs`: the class (`Counter`, with SQLite storage) and the binding that reaches it (`COUNTER`)
//! - `src/counter.rs`: the class, written with workers-rs, and the two handlers that call it (the form, and the
//!   Server Island that shows the number)
//! - `src/manifest.rs`: the page and the form
//!
//! Nothing a visitor types is stored: the object keeps one number.

pub mod counter;
pub mod pages;

/// The typed name of cloudflare.rs: the binding (`COUNTER: hermet::DurableObject`)
pub mod bindings {
    hermet::bindings!();
}

#[cfg(target_arch = "wasm32")]
mod manifest;

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use worker::*;

    use crate::manifest;

    /// Gate: cache disabled. Runs on every request and calls the Shared Renderer.
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    /// Shared Renderer: cache enabled. Returns only HTML that can be shared.
    #[event(fetch, entrypoint = "SharedRenderer")]
    async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
    }
}
