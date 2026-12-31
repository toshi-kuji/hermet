//! Server Island "article favorite": whether the current user has this article in their favorites. Per user, so it is not in the Shared Renderer HTML.
//! The button is a form (PRG). It works without JS.
use hermet::{context, Markup, Result, Url};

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

pub async fn render(ctx: context::ServerIsland) -> Result<Markup> {
    let slug = ctx.params().require("slug")?.to_string();
    let num = ctx.params().require("num")?.to_string();
    let Some(s) = ctx.session() else {
        let login = ctx
            .login_url()
            .cloned()
            .unwrap_or_else(|| Url::local("/login").expect("a same-site path"));
        return Ok(Markup::of(&Guest { login }));
    };
    let on = crate::api::favorites::is_favorite(ctx.bindings(), &s.user.id, &slug, &num).await?;
    let (state, label) = if on {
        ("on", "★ Remove from favorites")
    } else {
        ("off", "☆ Add to favorites")
    };
    Ok(Markup::of(&Toggle {
        slug,
        num,
        state,
        label,
    }))
}
