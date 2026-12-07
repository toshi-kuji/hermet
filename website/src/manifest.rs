//! The App manifest: the site's entry points.

use hermet::{App, Page};

use crate::pages;

pub fn app() -> App {
    App::new(hermet::generated!())
        // Every page becomes HTML at build time: the render program (src/bin/render.rs) walks this manifest and calls
        // each page's load for the URLs its `prerender` function lists
        .page(Page::at("/", pages::home::load).prerender())
        .page(Page::at("/guide", pages::guide::index).prerender())
        .page(Page::at("/guide/{chapter}", pages::guide::chapter).prerender_each(pages::guide::chapter_paths))
        .page(Page::at("/faq", pages::faq::load).prerender())
}
