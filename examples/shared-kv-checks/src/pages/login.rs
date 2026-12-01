//! The login page, for the check of how `App::login` writes its path (the manifest says `/login/`; the page and its
//! form are at `/login`). Its Server Island shows the login link the Gate gives it: none on the login page itself.

/// The page at `/login`, and the page its form shows again when the input is not accepted (422).
pub struct Login;
#[cfg(target_arch = "wasm32")]
hermet::template!(Login, "pages/login.html", islands { "login-link": crate::components::login_link });

#[cfg(target_arch = "wasm32")]
pub async fn load(_params: hermet::RouteParams) -> hermet::Result<Option<Login>> {
    Ok(Some(Login))
}
