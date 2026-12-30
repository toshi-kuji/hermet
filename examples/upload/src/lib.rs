//! A photo wall: a visitor sends a photo with an HTML form, and the site stores it in R2 and shows it (Issue #610).

mod bindings {
    hermet::bindings!();
}
mod manifest;
mod pages;
mod photos;

use worker::*;

/// Gate: cache disabled.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
}

/// Shared Renderer: cache enabled.
#[event(fetch, entrypoint = "SharedRenderer")]
async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
}
