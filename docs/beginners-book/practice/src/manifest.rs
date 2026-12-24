//! The manifest: entry points (pages, forms, APIs), and for each page when its HTML is rendered.

use hermet::{App, Page};

use crate::{components::layout, pages::home};

pub fn app() -> App {
    App::new(hermet::generated!())
        // Rendered on request (SSR): the Worker renders the page when it is first asked for, and the HTML is cached.
        // `.until_deploy()` keeps it until the next deploy; `.cache(…)` sets a time instead.
        // `.layout(layout("…"))` puts the page's HTML into the shared layout (src/components/layout.html) with its <title>
        .page(Page::at("/", home::load).layout(layout("hidamari")).until_deploy())
        // Rendered at build time (prerender): `hermet build` writes the HTML to a file, and Cloudflare serves the file.
        // The Worker does not run for this page, so it cannot have a Server Island: nothing is rendered per request.
        // This page is an HTML file alone (src/pages/about.html): it shows no value, so it has no Rust file.
        // A page that shows values has a type and a `load`, as the home page: `Page::at("/about", about::load)`
        .page(Page::at("/about", hermet::html!("pages/about.html")).layout(layout("About | hidamari")).prerender())
}
