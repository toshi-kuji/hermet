//! The Worker of the manual. Every page is written at build time by `src/bin/render.rs`, so no page is registered here:
//! a URL that was not written gets 404.

use hermet::App;
use worker::*;

fn app() -> App {
    App::new(hermet::generated!())
}

/// Gate: cache disabled. Runs on every request handled by the Worker.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate(hermet::cached_app!(app), req, env, ctx).await
}

/// Shared Renderer: cache enabled. Returns only HTML that can be shared.
#[event(fetch, entrypoint = "SharedRenderer")]
async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::shared_renderer(hermet::cached_app!(app), req, env, ctx).await
}
