//! Server Island "header": the login state. Attached to every page.
use hermet::{context, Markup, Result, Url};

struct LoggedIn {
    name: String,
}
hermet::template!(LoggedIn, "components/header/logged_in.html");

/// Guest: a login link. Hermet builds the target (it puts the current page's path and query into ?next=)
struct Guest {
    login: Url,
}
hermet::template!(Guest, "components/header/guest.html");

pub async fn render(ctx: context::ServerIsland) -> Result<Markup> {
    Ok(match ctx.session() {
        Some(s) => Markup::of(&LoggedIn {
            name: s.user.id.clone(),
        }),
        None => Markup::of(&Guest {
            login: ctx
                .login_url()
                .cloned()
                .unwrap_or_else(|| Url::local("/login").expect("a same-site path")),
        }),
    })
}
