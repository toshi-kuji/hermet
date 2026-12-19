//! A Server Island: rendered by the Worker for each request, and never cached. The page around it is cached and is the
//! same for everyone; what differs per user or per request (who is logged in, a cart) goes in a Server Island.
//! `home.rs` wires `render` to the placeholder `data-island="visit"` in `home.html`.

use hermet::{GetDeps, Result, RouteParams, Session};

pub struct VisitView {
    at: String,
}
hermet::template!(VisitView, "components/visit.html");

/// Called for each request of a page that has the placeholder.
/// `deps` gives the storage the site connects to, and `session` is who is logged in (always `None` here: this site
/// has no login yet). This one only reads the time.
pub async fn render(_deps: GetDeps, _session: Option<Session>, _params: RouteParams) -> Result<VisitView> {
    Ok(VisitView { at: worker::Date::now().to_string() })
}
