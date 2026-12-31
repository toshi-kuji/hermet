//! A test site, not a sample (Issue #39): the site's Service Worker, for tests/offline.mjs.
//!
//! - `/`, `/docs/a/` and `/docs/b/` are generated at build time. The Service Worker stores them and what they need:
//!   the font CSS file and its font (`font_css = "external"`), an image of `assets/`, two images of `public/` at fixed URLs (one only
//!   in `srcset`), and the JS of a Client Island that is loaded later (`load="hover"`).
//! - `/notes/` and `/blog/` are pages of two folders of Markdown (`content/`), in the standard layout, each folder
//!   with a `style.css` (Issue #347): the CSS of a folder is part of its stored pages.
//! - `/journal/` and `/log/` are pages of two more folders, each with a `layout.html` that has a `<script>`
//!   (Issue #350): the JS of a folder is a file its stored pages need. The one of `/journal/` is loaded later and
//!   loads a module of the site (`src/modules/words.js`), on a page that also holds the site's Client Island; the one
//!   of `/log/` is loaded with the page.
//! - `/now` is rendered on request: it registers the Service Worker like the others and is never stored.

pub mod components;
pub mod pages;

pub mod manifest {
    use hermet::{App, Page};

    use crate::pages;

    pub fn app() -> App {
        App::new(hermet::generated!())
            // Generated at build time by src/bin/render.rs
            .page(Page::at("/", pages::home::load).prerender())
            .page(Page::at("/docs/{name}", pages::doc::load).prerender_each(pages::doc::paths))
            // Two folders of Markdown, each with a style.css of its own
            .markdown(
                hermet::markdown!("content/notes").at("/notes/"),
                hermet::markdown::page,
            )
            .markdown(
                hermet::markdown!("content/blog").at("/blog/"),
                hermet::markdown::page,
            )
            // Two folders of Markdown, each with a layout.html that has a <script>
            .markdown(
                hermet::markdown!("content/journal").at("/journal/"),
                hermet::markdown::page,
            )
            .markdown(
                hermet::markdown!("content/log").at("/log/"),
                hermet::markdown::page,
            )
            // Rendered on request
            .page(Page::at("/now", pages::now::load).until_deploy())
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
