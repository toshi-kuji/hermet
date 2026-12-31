//! A test site, not a sample (2026-11-27): pages the manifest refuses, for examples/prerender-worker/tests/prerender.cjs.
//! Each must stop the manifest at startup: pages that cannot be prerendered, and a page rendered on request whose
//! `load` exists only at build time. They were in the sample behind a feature, but the build reads every HTML file of
//! a site: the Server Island's placeholder put hermet-patch in the sample's {hermet:head}, so its generated page carried
//! 1,243 bytes of script it does not use. Here they change nothing else.
//!
//! Which page the manifest gets is chosen at build time by NOTE_REFUSAL (island, layout_island, only_for or build_time); without it there is none.

pub mod components;
pub mod pages;

mod manifest {
    use hermet::{App, Member, Page};

    use crate::{components, pages};

    pub fn app() -> App {
        const READER: Member = Member::new("reader");
        let app = App::new(hermet::generated!());
        match option_env!("NOTE_REFUSAL") {
            // A whole document whose template wires a Server Island
            Some("island") => {
                app.page(Page::at("/checks/island", pages::note::island_page()).prerender())
            }
            // A page only some members may open
            // A fragment in a layout, with .layout after Page::at: only the layout has a Server Island
            Some("layout_island") => app.page(
                Page::at("/checks/layout-island", pages::note::load_part)
                    .layout(components::layout)
                    .prerender(),
            ),
            Some("only_for") => app.page(
                Page::at("/checks/only-for", pages::note::load)
                    .prerender()
                    .only_for([READER]),
            ),
            // Rendered on request, in a layout, with a load marked #[hermet::build_time]
            Some("build_time") => app.page(
                Page::at("/checks/build-time", pages::note::load_built)
                    .layout(components::layout)
                    .until_deploy(),
            ),
            _ => app,
        }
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
