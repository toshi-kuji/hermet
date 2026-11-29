//! The help pages (static generation; `Page::prerender`). Fixed text: nothing to read at request time, so they become
//! finished HTML at build time. The Worker (the manifest) and the render program (`crate::prerender`) share the list of
//! URLs and the views.

#[cfg(target_arch = "wasm32")]
use hermet::{Result, RouteParams};

pub struct Help {
    title: &'static str,
    lead: &'static str,
    body: &'static str,
}
hermet::template!(Help, "pages/help.html");

/// The topics: the last path segment, the title, the lead and the body
const TOPICS: [(&str, &str, &str, &str); 2] = [
    (
        "reading",
        "Reading the snapshot",
        "Each service shows the state Cloudflare's status page gave when the snapshot was taken.",
        "Operational: working as expected. Degraded performance: working, but slower or with errors for some requests. Partial outage and major outage: not available for some or all requests. Under maintenance: planned work. The demo shows seven of the services a Hermet site runs on, not the data centers.",
    ),
    (
        "updates",
        "How the snapshots are taken",
        "A scheduled job reads Cloudflare's public status data once a week and keeps the last 10 snapshots.",
        "The job stores the states in a D1 database and clears the cached status page, so the next view shows the new snapshot. The texts of open incidents are stored in KV, which may take a little longer to reach every location, so they can lag behind the states. The eleventh snapshot overwrites the oldest.",
    ),
];

/// The list of URLs to generate: passed to `Page::prerender` in the manifest, and rendered by the render program
pub fn paths() -> Vec<String> {
    TOPICS.iter().map(|t| format!("/help/{}/", t.0)).collect()
}

/// The page of a generated URL (`/help/<topic>/`)
pub fn view(path: &str) -> Option<Help> {
    let topic = path.strip_prefix("/help/")?.trim_end_matches('/');
    TOPICS.iter().find(|t| t.0 == topic).map(|t| Help { title: t.1, lead: t.2, body: t.3 })
}

/// The page's Load. In production a URL of this pattern that reaches the Gate was not generated, and gets a 404 without
/// calling this
#[cfg(target_arch = "wasm32")]
pub async fn load(params: RouteParams) -> Result<Option<Help>> {
    Ok(view(&format!("/help/{}/", params.get("topic").unwrap_or_default())))
}
