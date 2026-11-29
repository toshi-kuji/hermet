//! The note page (static generation; `Page::prerender`; plan 5.8, 6.1). The body is fixed (no outside input, no database).
//! The Worker (the manifest) and the render program (`crate::prerender`) share the list of URLs and the view.

use hermet::Markup;
#[cfg(target_arch = "wasm32")]
use hermet::{Result, RouteParams};

use crate::components::GreetView;

/// Pages to generate
const PAGES: [&str; 1] = ["/notes/hello/"];

pub struct Note {
    title: &'static str,
    body: &'static str,
    greet: Markup,
}
hermet::template!(Note, "pages/note.html");

/// The list of URLs to generate: passed to `Page::prerender` in the manifest, and rendered by the render program
pub fn paths() -> Vec<String> {
    PAGES.iter().map(|p| p.to_string()).collect()
}

/// The page every generated URL shows
pub fn view() -> Note {
    Note { title: "First note", body: "HERMET_PRERENDER_WORKER_BODY: body text rendered natively at build time.", greet: Markup::of(&GreetView { label: "Say hello" }) }
}

#[cfg(target_arch = "wasm32")]
/// The page's Load. `note.html` is a whole document (not put in a shared layout) and the page has no Server Island, so the
/// manifest registers this function as it is (`Page::at(…, note::load)`).
/// Returns a page for any URL, so if Load ran for a URL that was not generated, it would be 200 (the checks verify that it does not run and the result is 404)
pub async fn load(_params: RouteParams) -> Result<Option<Note>> {
    Ok(Some(view()))
}
