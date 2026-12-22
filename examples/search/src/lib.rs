//! Test site for a render package of its own with JavaScript (Issue #125): the pages, the search box (a Client Island)
//! and the search index (a module made at build time) all come from the package in render/, which runs on the build
//! machine. This Worker holds the Gate and Shared Renderer entry points only: none of the rendering code is in its Wasm.

use worker::*;

mod manifest;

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
