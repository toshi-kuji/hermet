//! The note page (static generation; `Page::prerender_each`; plan 5.8, 6.1). The body is fixed (no outside input, no database).

use hermet::{Markup, Result, RouteParams};

use crate::components::GreetView;

/// Pages to generate
const PAGES: [&str; 1] = ["/notes/hello/"];

pub struct Note {
    title: &'static str,
    body: &'static str,
    greet: Markup,
}
hermet::template!(Note, "pages/note.html");

/// The list of URLs to generate: passed to `Page::prerender_each` in the manifest
pub fn paths() -> Vec<String> {
    PAGES.iter().map(|p| p.to_string()).collect()
}

/// The page's Load. `note.html` is a whole document (not put in a shared layout) and the page has no Server Island, so the
/// manifest registers this function as it is (`Page::at(…, note::load)`). At build time the render program calls it once
/// for each URL of [`paths`]; it takes no `Shared`, so it can use only what is deployed with the code.
/// Returns a page for any URL, so if Load ran in the Worker for a URL that was not generated, it would be 200 (the checks
/// verify that it does not run and the result is 404)
pub async fn load(_params: RouteParams) -> Result<Option<Note>> {
    Ok(Some(Note { title: "First note", body: "HERMET_PRERENDER_WORKER_BODY: body text rendered natively at build time.", greet: Markup::of(&GreetView { label: "Say hello" }) }))
}
