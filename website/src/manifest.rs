//! The App manifest: the site's entry points.

use hermet::{App, Page};

use crate::pages;

pub fn app() -> App {
    App::new(hermet::generated!())
        // Becomes HTML at build time. The render program writes the same list of URLs
        .page(Page::at("/", pages::home::load).prerender(pages::home::paths))
}
