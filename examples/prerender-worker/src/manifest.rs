//! The App manifest (plan 5.4).

use hermet::{App, Page};

use crate::pages;

pub fn app() -> App {
    App::new(hermet::generated!())
        // Becomes HTML at build time and is served from Static Assets: the render program (src/bin/render.rs) walks this
        // manifest and calls note::load for each URL of note::paths. In production, a request matching this path pattern
        // that reaches the Gate (a URL that was not generated) gets 404 without calling Load
        .page(Page::at("/notes/{slug}", pages::note::load).prerender_each(pages::note::paths))
}
