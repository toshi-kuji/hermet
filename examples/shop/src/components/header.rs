//! Server Island "header": the cart count and the login state. Added to every page.

use hermet::{GetDeps, Markup, Result, RouteParams, Session, Url};

pub struct HeaderView {
    count: usize,
    account: Markup,
}
hermet::template!(HeaderView, "components/header.html");

struct SignedIn {
    name: String,
}
hermet::template!(SignedIn, "components/header/signed_in.html");

/// Guest: a login link. Hermet builds the target (the current page's path and query go into ?next=, as with only_for)
struct Guest {
    login: Url,
}
hermet::template!(Guest, "components/header/guest.html");

pub async fn render(deps: GetDeps, session: Option<Session>, _params: RouteParams) -> Result<HeaderView> {
    let count = crate::api::cart::items(deps.bindings(), session.as_ref()).await?.len();
    let account = match session {
        Some(s) => Markup::of(&SignedIn { name: s.user.id }),
        None => {
            let login = deps.login_url().cloned().unwrap_or_else(|| Url::local("/login").expect("same-site path"));
            Markup::of(&Guest { login })
        }
    };
    Ok(HeaderView { count, account })
}
