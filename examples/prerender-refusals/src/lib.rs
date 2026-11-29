//! A test site, not a sample (2026-11-27): pages that cannot be prerendered, for examples/prerender-worker/tests/prerender.cjs.
//! Each must stop the manifest at startup. They were in the sample behind a feature, but the build reads every HTML file of
//! a site: the Server Island's placeholder put hermet-patch in the sample's {hermet:head}, so its generated page carried
//! 1,243 bytes of script it does not use. Here they change nothing else.
//!
//! Which page the manifest gets is chosen at build time by NOTE_REFUSAL (island or only_for); without it there is none.

pub mod components;
pub mod pages;

#[cfg(target_arch = "wasm32")]
mod manifest {
    use hermet::{App, Member, Page};

    use crate::pages;

    pub fn app() -> App {
        const READER: Member = Member::new("reader");
        let app = App::new(hermet::generated!());
        match option_env!("NOTE_REFUSAL") {
            // A whole document whose template wires a Server Island
            Some("island") => app.page(Page::at("/checks/island", pages::note::island_page()).prerender(|| vec!["/checks/island".into()])),
            // A page only some members may open
            Some("only_for") => app.page(Page::at("/checks/only-for", pages::note::load).prerender(|| vec!["/checks/only-for".into()]).only_for([READER])),
            _ => app,
        }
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
