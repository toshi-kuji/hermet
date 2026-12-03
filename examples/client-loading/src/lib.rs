//! A test site, not a sample (Issue #53): how a Client Island's JS reaches the browser, for tests/loading.cjs.
//!
//! - A library in `src/modules/` (uPlot, a chart library: one ES module file, as its authors publish it), loaded by a
//!   Client Island with `await import("uplot")`. The policy stays as it is: scripts by hash only, and Trusted Types.
//! - A Client Island whose JS is loaded when it is about to be used (`<script for="x-reveal" load="hover">`): on the
//!   first hover, keyboard focus or touch, not with the page.

pub mod components;
pub mod pages;

#[cfg(target_arch = "wasm32")]
mod manifest {
    use hermet::{App, Page};

    use crate::pages;

    pub fn app() -> App {
        App::new(hermet::generated!())
            .page(Page::at("/", pages::home::load).until_deploy())
            .page(Page::at("/chart", pages::chart::load).until_deploy())
    }
}

#[cfg(target_arch = "wasm32")]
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
