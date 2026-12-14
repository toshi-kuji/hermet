//! Sample of pages from a folder of Markdown (`App::markdown`; Issue #301). Each file in `content/` becomes a page at
//! build time, in the site's own template (`src/pages/doc.html`), and is served from Static Assets. Used locally and in
//! CI (not deployed).
//!
//! The site writes no code that reads the files, converts them or checks their links: the manifest names the folder
//! and the function that puts a page in its template, and the render program (`src/bin/render.rs`, one line) does the
//! rest. Nothing of the folder or of the conversion is in the Worker.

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

    /// Renderer: cache enabled.
    #[event(fetch, entrypoint = "Renderer")]
    async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
    }
}
