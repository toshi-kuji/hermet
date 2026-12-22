//! Sample of pages from folders of Markdown (`App::markdown`; Issues #301, #347 and #350). Each file in a folder of
//! `content/` becomes a page at build time, served from Static Assets. Used locally and in CI (not deployed).
//!
//! Three folders, one for each form:
//! - `content/notes/`: Markdown alone, with the standard page (`hermet::markdown::page`): the standard layout and CSS.
//! - `content/blog/`: the standard page with a `layout.html` and a `style.css` of the folder. The layout has a
//!   `<style>` and a `<script>` of its own (Issue #350: the JS of that folder's pages alone), and holds the element
//!   of a Client Island (`src/components/menu.html`): JavaScript without a page function.
//! - `content/docs/`: a page function of the site's own (`src/pages/doc.rs`), in the site's template, with a `style.css`.
//!
//! `/` is a page that is not from Markdown: it has the CSS and the policy of the site, and none of a folder.
//!
//! The site writes no code that reads the files, converts them or checks their links: the manifest names each folder
//! and the function that puts a page in its template, and the render program (`src/bin/render.rs`, one line) does the
//! rest. Nothing of the folders, of the standard page or of the conversion is in the Worker.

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
