//! Server Island "header": the login state, rendered per request in the Gate. Logged in: the name, the link to the CSV
//! of one's own posts, and "Log out" (a writer also gets "New post", the editor "Review"). Guest: "Log in" (Hermet builds the
//! link, with the current page in ?next=).
use hermet::{context, Markup, Result, Session, Url};

struct LoggedIn {
    name: String,
    /// The link of one's role: "New post" for a writer, "Review" for the editor; nothing otherwise
    role_link: Markup,
}
hermet::template!(LoggedIn, "components/header/logged_in.html");

struct NewPostLink;
hermet::template!(NewPostLink, "components/header/new_post.html");

struct ReviewLink;
hermet::template!(ReviewLink, "components/header/review.html");

struct Guest {
    login: Url,
}
hermet::template!(Guest, "components/header/guest.html");

fn role_link(session: &Session) -> Markup {
    if session.member == crate::members::WRITER {
        Markup::of(&NewPostLink)
    } else if session.member == crate::members::EDITOR {
        Markup::of(&ReviewLink)
    } else {
        Markup::each(None::<NewPostLink>)
    }
}

pub async fn render(ctx: context::ServerIsland) -> Result<Markup> {
    Ok(match ctx.session() {
        // The user ID is random; the name to show comes from session::display_name (the editor always shows a fixed label)
        Some(s) => Markup::of(&LoggedIn {
            role_link: role_link(s),
            name: crate::session::display_name(s).to_string(),
        }),
        None => Markup::of(&Guest {
            login: ctx
                .login_url()
                .cloned()
                .unwrap_or_else(|| Url::local("/login").expect("a same-site path")),
        }),
    })
}
