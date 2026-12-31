//! A test site, not a sample (Issue #53): how a Client Island's JS reaches the browser, for tests/loading.mjs.
//!
//! - A library in `src/modules/` (uPlot, a chart library: one ES module file, as its authors publish it), loaded by a
//!   Client Island with `await import("uplot")`. The policy stays as it is: scripts by hash only, and Trusted Types.
//! - A Client Island whose JS is loaded when it is about to be used (`<script for="x-reveal" load="hover">`): on the
//!   first hover, keyboard focus or touch, not with the page.
//! - A Client Island whose JS is loaded when its element comes on screen (`<script for="x-seen" load="visible">`), in
//!   the page and from a Server Island, and one whose JS is loaded when a media query matches
//!   (`<script for="x-narrow" load="media (max-width: 600px)">`).
//! - A Client Island whose JS is only on the pages that have its element (`<script for="x-chart">`): a page rendered on
//!   request, a page generated at build time, and a page whose Server Island returns the element after the page's
//!   `<head>` was sent.

pub mod components;
pub mod pages;

pub mod manifest {
    use hermet::{App, Page};

    use crate::pages;

    pub fn app() -> App {
        App::new(hermet::generated!())
            .page(Page::at("/", pages::home::load).until_deploy())
            .page(Page::at("/chart", pages::chart::load).until_deploy())
            // The chart is not in this page: its Server Island returns it
            .page(Page::at("/late", pages::late::load).until_deploy())
            // Generated at build time by src/bin/render.rs: one page with the chart, one without
            .page(
                Page::at("/generated/{name}", pages::generated::load)
                    .prerender_each(pages::generated::paths),
            )
    }
}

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
