//! The App manifest: the site's entry points.

use hermet::{App, Page};

use crate::pages;

pub fn app() -> App {
    App::new(hermet::generated!())
        // Becomes HTML at build time: the render program (src/bin/render.rs) walks this manifest and calls home::load
        .page(Page::at("/", pages::home::load).prerender(pages::home::paths))
}
