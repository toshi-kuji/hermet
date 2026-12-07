//! The about page (static generation; `Page::prerender`): one page at a path without a `{param}`, so the manifest gives
//! no list of URLs. The body is fixed.

use hermet::{Result, RouteParams};

pub struct About {
    body: &'static str,
}
hermet::template!(About, "pages/about.html");

/// The page's Load: called once at build time, for `/about`. As for the note page, it is not in the Worker.
pub async fn load(_params: RouteParams) -> Result<Option<About>> {
    Ok(Some(About { body: "HERMET_PRERENDER_WORKER_FIXED: one page at a fixed path, rendered natively at build time." }))
}
