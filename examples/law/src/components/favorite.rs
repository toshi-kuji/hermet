//! Server Island "article favorite": whether the current user has this article in their favorites. Per user, so it is not in the Renderer HTML.
//! The button is a form (PRG). It works without JS.
use hermet::{GetDeps, Markup, Result, RouteParams, Session, Url};

struct Toggle {
    slug: String,
    num: String,
    state: &'static str,
    label: &'static str,
}
hermet::template!(Toggle, "components/favorite/toggle.html");

struct Guest {
    login: Url,
}
hermet::template!(Guest, "components/favorite/guest.html");

pub async fn render(deps: GetDeps, session: Option<Session>, params: RouteParams) -> Result<Markup> {
    let slug = params.get("slug").unwrap_or_default().to_string();
    let num = params.get("num").unwrap_or_default().to_string();
    let Some(s) = session else {
        let login = deps.login_url().cloned().unwrap_or_else(|| Url::local("/login").expect("a same-site path"));
        return Ok(Markup::of(&Guest { login }));
    };
    let on = crate::api::favorites::is_favorite(deps.bindings(), &s.user.id, &slug, &num).await?;
    let (state, label) = if on { ("on", "★ Remove from favorites") } else { ("off", "☆ Add to favorites") };
    Ok(Markup::of(&Toggle { slug, num, state, label }))
}
