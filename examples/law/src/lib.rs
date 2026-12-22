//! Hermet's second sample: part of a site for reading statutes.
//! Based on the basic idea of houbun-app (an app for reading statutes): the statute text is cached as HTML shared by everyone,
//! and per-user things (login state, favorite articles) are layered on top with Islands. No houbun-app code is used.

use worker::*;

mod api;
/// The typed binding names of cloudflare.rs, written by the build (`hermet::D1`, `hermet::Kv`, `hermet::R2`)
pub mod bindings {
    hermet::bindings!();
}
mod components;
mod feeds;
mod laws;
mod manifest;
mod members;
mod middleware;
mod pages;
mod session;

/// Gate: not cached. Runs the middleware, authenticates, calls the Shared Renderer, and streams the Server Islands.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate_with(hermet::cached_middleware!(middleware::middleware), hermet::cached_app!(manifest::app), req, env, ctx).await
}

/// Shared Renderer: cached. Returns only HTML that can be shared.
#[event(fetch, entrypoint = "SharedRenderer")]
async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
}
