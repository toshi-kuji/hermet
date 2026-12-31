//! A page in the same layout, rendered by the Worker when it is requested:
//! `Page::at("/on-request", on_request::load).layout(layout).until_deploy()`. The layout stays in the Worker for it.

use hermet::{Markup, Result};

pub struct OnRequest {
    body: &'static str,
    /// Structured data (JSON-LD): two blocks, each with a `Markup::json_ld`
    article: Markup,
    crumbs: Markup,
}
hermet::template!(OnRequest, "pages/on_request.html");

pub async fn load() -> Result<Option<OnRequest>> {
    let article = Markup::json_ld(
        &serde_json::json!({ "@context": "https://schema.org", "@type": "Article", "headline": "In the layout, on request" }),
    )?;
    let crumbs = Markup::json_ld(&serde_json::json!({
        "@context": "https://schema.org",
        "@type": "BreadcrumbList",
        "itemListElement": [{ "@type": "ListItem", "position": 1, "name": "Home </script>" }],
    }))?;
    Ok(Some(OnRequest {
        article,
        crumbs,
        body: "HERMET_PRERENDER_WORKER_ON_REQUEST: a page in the layout, rendered by the Worker.",
    }))
}
