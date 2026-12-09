//! The about page (static generation; `Page::prerender`): one page at a path without a `{param}`, so the manifest gives
//! no list of URLs. The body is fixed.

use hermet::{Markup, Result, RouteParams};

pub struct About {
    body: &'static str,
    /// Structured data (JSON-LD), written in the page's <head>
    data: Markup,
}
hermet::template!(About, "pages/about.html");

/// The page's Load: called once at build time, for `/about`. As for the note page, it is not in the Worker.
pub async fn load(_params: RouteParams) -> Result<Option<About>> {
    // The fields to publish are named here. The name has what would end a <script> element if it were written as it is
    let data = Markup::json_ld(&serde_json::json!({
        "@context": "https://schema.org",
        "@type": "AboutPage",
        "name": "About </script><!-- & the sample",
    }))?;
    Ok(Some(About { data, body: "HERMET_PRERENDER_WORKER_FIXED: one page at a fixed path, rendered natively at build time." }))
}
