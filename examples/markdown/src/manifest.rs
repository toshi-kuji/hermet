//! The App manifest (plan 5.4).

use hermet::App;

use crate::pages;

pub fn app() -> App {
    App::new(hermet::generated!())
        // The files of content/ are the pages under /docs/: content/index.md is /docs/, content/guide/links.md is
        // /docs/guide/links/. The render program converts each file and gives it to doc::page, which puts it in the
        // site's template. In the Worker this line keeps nothing: a URL that was not generated gets 404 from the Gate
        .markdown(hermet::markdown!("content").at("/docs/"), pages::doc::page)
}
