//! The page for members (`only_for([MEMBER])` in the manifest). Its HTML is the same for every member and cached; who is
//! signed in is shown by the Server Island "who", which runs in the Gate for each request.

pub struct AccountView;
hermet::template!(AccountView, "pages/account.html", islands { "who": crate::pages::account::who });

struct Who {
    address: String,
}
hermet::template!(Who, "pages/account/who.html");

#[cfg(target_arch = "wasm32")]
pub async fn load() -> hermet::Result<AccountView> {
    Ok(AccountView)
}

/// The address of the session (kept as a session value when the session started, src/members.rs).
pub async fn who(_deps: hermet::GetDeps, session: Option<hermet::Session>, _params: hermet::RouteParams) -> hermet::Result<hermet::Markup> {
    let address = session.as_ref().and_then(|s| s.value(crate::members::ADDRESS)).unwrap_or_default().to_string();
    Ok(hermet::Markup::of(&Who { address }))
}
