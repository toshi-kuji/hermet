//! Server Island "header": the cart count and the login state. Added to every page.

use hermet::{context, Markup, Result, Url};

pub struct HeaderView {
    count: usize,
    account: Markup,
}
hermet::template!(HeaderView, "components/header.html");

struct LoggedIn {
    name: String,
}
hermet::template!(LoggedIn, "components/header/logged_in.html");

/// Guest: a login link. Hermet builds the target (the current page's path and query go into ?next=, as with only_for)
struct Guest {
    login: Url,
}
hermet::template!(Guest, "components/header/guest.html");

pub async fn render(ctx: context::ServerIsland) -> Result<HeaderView> {
    let count = crate::api::cart::items(ctx.bindings(), ctx.session())
        .await?
        .len();
    let account = match ctx.session() {
        Some(s) => Markup::of(&LoggedIn {
            name: s.user.id.clone(),
        }),
        None => {
            let login = ctx
                .login_url()
                .cloned()
                .unwrap_or_else(|| Url::local("/login").expect("same-site path"));
            Markup::of(&Guest { login })
        }
    };
    Ok(HeaderView { count, account })
}
