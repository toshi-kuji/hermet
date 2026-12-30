//! APIs for programs outside the browser (`ProgramApi`, Issue #609). Three routes, each with its own callers:
//!
//! - `/api/jobs` (`src/jobs.rs`): a JSON API for customers, each with a key of their own in D1
//! - `/api/status` (`src/status.rs`): one token, in a Workers secret
//! - `/mcp` (`src/mcp.rs`): a small server for the Model Context Protocol, open to every program

mod bindings {
    hermet::bindings!();
}
mod jobs;
mod manifest;
mod mcp;
mod status;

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
