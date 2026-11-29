//! The example login and logout. Not real authentication (you only enter a name). Hermet creates the session.
use hermet::{Deps, FormData, LocalUrl, Redirect, Reject, Session, User};

use crate::{members::READER, session::valid_name};

/// `POST /login` (name, next) → starts a session and redirects 303 to the original page (next). next must be a same-site path.
pub async fn login(deps: Deps, _session: Option<Session>, form: FormData) -> Result<Redirect, Reject> {
    let name = form.get("name").map(str::trim).filter(|n| valid_name(n)).ok_or(Reject::BadRequest)?;
    let next = form.get("next").and_then(LocalUrl::new).unwrap_or_else(|| LocalUrl::new("/laws").expect("a same-site path"));
    let cookie = deps.sessions().start(User { id: name.to_string() }, READER, &[]).await?;
    Ok(Redirect::to(next).set_cookie(cookie))
}

/// External target for checks (stands in for a payment page). This origin is declared in form_redirects in Cargo.toml.
pub const EXTERNAL_DECLARED: &str = "https://hermet-shop-step1.zushi323.workers.dev/products?from=law";
/// Undeclared external target for checks. It is not followed; the response is 500.
pub const EXTERNAL_UNDECLARED: &str = "https://example.com/checkout?demo=1";

/// `POST /checks/go-external`: for checks. Redirects 303 to an external target chosen by the site (stands in for a payment page etc.) (`Redirect::external`).
/// The target is a constant in the code and is never built from user input (tests/form-redirect.cjs).
pub async fn go_external(_deps: Deps, _session: Option<Session>, _form: FormData) -> Result<Redirect, Reject> {
    let to = hermet::ExternalUrl::https(EXTERNAL_DECLARED).ok_or(Reject::BadRequest)?;
    Ok(Redirect::external(to))
}

/// `POST /checks/go-undeclared`: for checks. Tries to redirect to an external target not declared in form_redirects. Hermet turns it into a 500.
pub async fn go_undeclared(_deps: Deps, _session: Option<Session>, _form: FormData) -> Result<Redirect, Reject> {
    let to = hermet::ExternalUrl::https(EXTERNAL_UNDECLARED).ok_or(Reject::BadRequest)?;
    Ok(Redirect::external(to))
}

/// `POST /logout` → ends the session and redirects 303 to the list of statutes.
pub async fn logout(deps: Deps, _session: Option<Session>, _form: FormData) -> Result<Redirect, Reject> {
    let cookie = deps.sessions().end().await?;
    Ok(Redirect::to(LocalUrl::new("/laws").expect("a same-site path")).set_cookie(cookie))
}
