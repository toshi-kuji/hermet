//! Hermet sample: a small shop. The site writes only these entry points: the Gate, the Shared Renderer, and the scheduled job (plan 5.3).

use worker::*;

mod api;
/// The typed binding names of cloudflare.rs, written by the build (`hermet::D1`, `hermet::Kv`)
pub mod bindings {
    hermet::bindings!();
}
mod catalog;
mod components;
mod manifest;
mod members;
mod middleware;
mod pages;
mod session;

/// Gate: cache disabled. Runs the middleware, authenticates, calls the Shared Renderer, and streams the Server Islands.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate_with(hermet::cached_middleware!(middleware::middleware), hermet::cached_app!(manifest::app), req, env, ctx).await
}

/// Scheduled job: processes the purge queue (plan 7.4, D38).
#[event(scheduled)]
async fn scheduled(_event: ScheduledEvent, env: Env, ctx: ScheduleContext) {
    if let Err(e) = hermet::scheduled(hermet::cached_app!(manifest::app), env, ctx).await {
        console_error!("scheduled: {e}");
    }
}

/// Shared Renderer: cache enabled. Returns only HTML that can be shared.
#[event(fetch, entrypoint = "SharedRenderer")]
async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
}
