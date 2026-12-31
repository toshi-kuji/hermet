//! The manifest: the languages, the pages in each language, one page at its path only, and a folder of Markdown in
//! both languages.

use hermet::{App, Cache, Page};

use crate::{lang::Lang, pages, posts};

pub fn app() -> App<Lang> {
    let app = App::new(hermet::generated!())
        // The languages of the type in the return type: /en/… and /ja/…
        .locales()
        // Generated at build time in each language (/en, /ja). / is redirected to one of them
        .page(Page::at("/", pages::home::load).prerender())
        // Generated at build time for each URL of the list, which names its language. /posts/b is redirected to
        // /en/posts/b whatever the visitor's language, since b was written in English only, and /ja/posts/b is a 404
        .page(Page::at("/posts/{slug}", pages::post::load).prerender_each(posts::urls))
        // Rendered on request and cached, one copy per language, with a Server Island that reads the language
        .page(Page::at("/hello", pages::hello::load).cache(Cache::Ttl(300)))
        // One page at its path only: /status, and no /en/status
        .page(
            Page::at("/status", pages::status::load)
                .until_deploy()
                .unlocalized(),
        );
    checks(docs(app))
}

/// A folder of Markdown in both languages: content/docs/en/ at /en/docs/, content/docs/ja/ at /ja/docs/, in Hermet's
/// standard page. /docs/start is redirected to the visitor's language among those the folder has the page in. Not in
/// the build of mode local-checks, which generates no page
#[cfg(not(feature = "local-checks"))]
fn docs(app: App<Lang>) -> App<Lang> {
    app.markdown(
        hermet::markdown!("content/docs").at("/docs/"),
        hermet::markdown::page,
    )
}

#[cfg(feature = "local-checks")]
fn docs(app: App<Lang>) -> App<Lang> {
    app
}

/// The routes for checks, only in the build of mode local-checks (`src/checks.rs`)
#[cfg(feature = "local-checks")]
fn checks(app: App<Lang>) -> App<Lang> {
    crate::checks::routes(app)
}

#[cfg(not(feature = "local-checks"))]
fn checks(app: App<Lang>) -> App<Lang> {
    app
}
