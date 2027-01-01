//! Photos at several widths, in the format each browser takes (Issue #708): a visitor's photo from R2, and a picture of
//! the site from assets/.

pub mod bindings {
    hermet::bindings!();
}
pub mod images;
pub mod manifest;
pub mod pages;
pub mod upload;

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
