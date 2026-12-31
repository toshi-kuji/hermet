//! Middleware (plan 5.6). Runs first in the Gate, before the App.
//! It can only deny or redirect (on the way in) and add headers (on the way out). It cannot produce page content.

use hermet::{Bindings, ExtraHeaders, Flow, Incoming, LocalUrl, Middleware, Result, Status};

pub fn middleware() -> Middleware {
    Middleware::new()
        .before(block_scanners)
        .before(maintenance)
        // The maintenance redirect comes first; the top-page redirect comes after it
        .before(home)
        .after(security_headers)
}

/// Requests probing for other CMSs' admin pages and the like are stopped with 404 before reaching the App.
async fn block_scanners(req: Incoming, _env: Bindings) -> Result<Flow> {
    let path = req.path();
    if path.starts_with("/wp-") || path.starts_with("/.env") || path.ends_with(".php") {
        return Ok(Flow::Deny(Status::NotFound));
    }
    Ok(Flow::Next)
}

/// During maintenance (variable MAINTENANCE=on), redirects to the maintenance page.
/// The page itself is an ordinary page in the manifest (/maintenance).
async fn maintenance(req: Incoming, env: Bindings) -> Result<Flow> {
    let on = env.var("MAINTENANCE").is_ok_and(|v| v == "on");
    if on && req.path() != "/maintenance" {
        return Ok(Flow::Redirect(
            LocalUrl::new("/maintenance").expect("same-site path"),
        ));
    }
    Ok(Flow::Next)
}

/// Sends visitors of the top page (/) to the product list (GET and HEAD only; 302).
/// No empty page or template is needed just to redirect.
async fn home(req: Incoming, _env: Bindings) -> Result<Flow> {
    if req.path() == "/" && matches!(req.method(), "GET" | "HEAD") {
        return Ok(Flow::Redirect(
            LocalUrl::new("/products").expect("same-site path"),
        ));
    }
    Ok(Flow::Next)
}

/// Headers added to every response. Only headers on Hermet's allowlist can be added (not CSP, Cache-Control, CORS, and so on).
async fn security_headers(_req: Incoming) -> Result<ExtraHeaders> {
    let mut headers = ExtraHeaders::new();
    headers.add(
        "permissions-policy",
        "camera=(), microphone=(), geolocation=()",
    )?;
    Ok(headers)
}
