//! Middleware (plan 5.6). Sends visitors who open the top page to the list of statutes. Everything else is check-only entry points.
use hermet::{Bindings, ExternalUrl, Flow, Incoming, LocalUrl, Middleware, Result};

pub fn middleware() -> Middleware {
    Middleware::new().before(home).before(external_checks)
}

/// For checks (tests/form-redirect.mjs): redirect to an external site from middleware (`Flow::RedirectExternal`).
/// Form submissions (POST, navigation) get a 303. A declared target (form_redirects) is followed; for an undeclared one Hermet returns 500.
async fn external_checks(req: Incoming, _env: Bindings) -> Result<Flow> {
    let to = match req.path() {
        "/checks/mw-external" => crate::api::auth::EXTERNAL_DECLARED,
        "/checks/mw-undeclared" => crate::api::auth::EXTERNAL_UNDECLARED,
        _ => return Ok(Flow::Next),
    };
    Ok(Flow::RedirectExternal(
        ExternalUrl::https(to).expect("an https URL"),
    ))
}

/// GET and HEAD on the top page (/) go to the list of statutes (302).
async fn home(req: Incoming, _env: Bindings) -> Result<Flow> {
    if req.path() == "/" && matches!(req.method(), "GET" | "HEAD") {
        return Ok(Flow::Redirect(
            LocalUrl::new("/laws").expect("a same-site path"),
        ));
    }
    Ok(Flow::Next)
}
