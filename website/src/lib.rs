//! The Hermet website. Every page (the landing page and the guide) becomes finished HTML at build time (static generation, `Page::prerender`), with
//! its Client Islands; `hermet build` writes it to `.hermet/public`.
//!
//! The manifest says which pages are generated, and it is the only place that does. The library is built twice: for the
//! Worker (wasm32: the Gate and the Renderer below) and natively, for the render program `src/bin/render.rs`, which
//! `hermet build` runs (`[package.metadata.hermet.prerender] native` names this package). The render program walks the
//! same manifest and calls each page's own `load`.

pub mod components;
pub mod manifest;
pub mod pages;

mod worker_entry {
    use worker::*;

    use crate::manifest;

    /// Gate: cache disabled.
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(manifest::app(), req, env, ctx).await
    }

    /// Renderer: cache enabled.
    #[event(fetch, entrypoint = "Renderer")]
    async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::renderer(manifest::app(), req, env, ctx).await
    }
}
