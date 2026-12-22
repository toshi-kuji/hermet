//! The two entrypoints of the Worker, and the folders of the site's Rust files.
//!
//! This file is read twice: as the Worker's library (wasm32), and natively as a module of the render program
//! (`src/bin/render.rs`), which writes the pages that are rendered at build time. A module declared here that another
//! file names with `crate::…` is `pub mod`, so that the render program sees it too.

use worker::*;

pub mod components;
pub mod manifest;
pub mod pages;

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
