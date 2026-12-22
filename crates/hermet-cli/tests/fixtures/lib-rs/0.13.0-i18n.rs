//! The two entrypoints of the Worker, and the site's Rust files.
//!
//! The pages of this site are the Markdown files in `content/`, each in the folder of its language: they are made when
//! the site is built, and Cloudflare serves them as files. The Worker answers what is not a file. Today it has nothing
//! of its own to answer; a page it renders, a form or an API is added in `src/manifest.rs`.
//!
//! This file is read twice: as the Worker's library (wasm32), and natively as a module of the render program
//! (`src/bin/render.rs`), which writes the pages. A module declared here that another file names with `crate::…` is
//! `pub mod`, so that the render program sees it too.

use worker::*;

pub mod lang;
pub mod manifest;
pub mod pages;

/// Gate: cache disabled. Runs on every request and calls the Renderer.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
}

/// Renderer: cache enabled. Returns only HTML that can be shared.
#[event(fetch, entrypoint = "Renderer")]
async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
}
