//! The Hermet website. Every page (the landing page and the guide) becomes finished HTML at build time (static generation, `Page::prerender` and `Page::prerender_each`), with
//! its Client Islands; `hermet build` writes it to `.hermet/public`.
//!
//! The manifest says which pages are generated, and it is the only place that does. The library is built twice: for the
//! Worker (wasm32: the Gate and the Shared Renderer below) and natively, for the render program `src/bin/render.rs`, which
//! `hermet build` runs (`[package.metadata.hermet.prerender] native` names this package). The render program walks the
//! same manifest and calls each page's own `load`.

pub mod components;
// llms-full.txt is written by the render program, which is built natively
#[cfg(not(target_arch = "wasm32"))]
pub mod llms;
pub mod manifest;
pub mod pages;

mod worker_entry {
    use worker::*;

    use crate::manifest;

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
}
