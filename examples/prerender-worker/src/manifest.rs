//! The App manifest (plan 5.4).

use hermet::{App, Page};

use crate::{components::layout, pages};

pub fn app() -> App {
    App::new(hermet::generated!())
        // Becomes HTML at build time and is served from Static Assets: the render program (src/bin/render.rs) walks this
        // manifest and calls note::load for each URL of note::paths. In production, a request matching this path pattern
        // that reaches the Gate (a URL that was not generated) gets 404 without calling Load
        .page(Page::at("/notes/{slug}", pages::note::load).prerender_each(pages::note::paths))
        // One page at a path without a {param}: no list, the page is written at this path (about.html)
        .page(Page::at("/about", pages::about::load).prerender())
        // Two pages in one layout: .layout(f) comes after Page::at(…), and the cache is chosen after it. The first is
        // generated at build time and is not in the Worker; the second is rendered by the Worker, with the same layout
        .page(
            Page::at("/framed", pages::framed::load)
                .layout(layout)
                .prerender(),
        )
        .page(
            Page::at("/on-request", pages::on_request::load)
                .layout(layout)
                .until_deploy(),
        )
        // A page whose load exists only at build time (#[hermet::build_time]): it calls hermet::built_html, which the
        // Worker's Wasm does not have. One function, and this line compiles for the Worker too
        // Its URL is given with the date the page last changed (.prerender_each_dated; a path without a {param} lists
        // its one URL): sitemap.xml has that date as the URL's <lastmod>. The other pages give none and have none
        .page(
            Page::at("/built", pages::built::load)
                .layout(layout)
                .prerender_each_dated(pages::built::urls),
        )
        // Two pages made of an HTML file alone (hermet::html!): no type and no load to write. plain.html has only the
        // content and goes in the layout; terms.html is a whole document. Both are generated, and not in the Worker
        .page(
            Page::at("/plain", hermet::html!("pages/plain.html"))
                .layout(layout)
                .prerender(),
        )
        .page(Page::at("/terms", hermet::html!("pages/terms.html")).prerender())
}
