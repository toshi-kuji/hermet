//! Server Island "header": the login state. Attached to every page.
use hermet::{GetDeps, Markup, Result, RouteParams, Session, Url};

struct SignedIn {
    name: String,
}
hermet::template!(SignedIn, "components/header/signed_in.html");

/// Guest: a login link. Hermet builds the target (it puts the current page's path and query into ?next=)
struct Guest {
    login: Url,
}
hermet::template!(Guest, "components/header/guest.html");

pub async fn render(deps: GetDeps, session: Option<Session>, _params: RouteParams) -> Result<Markup> {
    Ok(match session {
        Some(s) => Markup::of(&SignedIn { name: s.user.id }),
        None => Markup::of(&Guest { login: deps.login_url().cloned().unwrap_or_else(|| Url::local("/login").expect("a same-site path")) }),
    })
}
