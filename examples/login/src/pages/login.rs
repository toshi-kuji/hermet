//! The page with the first form (`POST /login`, run by Hermet's login flow). `load` takes nothing, so the page can be
//! cached until the next deploy; the browser puts the page to go back to (`?next=`) into the form's hidden field. The
//! same view is shown again, with what was typed and that `next`, when it is not an email address (422, `refused`).

pub struct LoginView {
    email: String,
    next_field: hermet::Markup,
    invalid: &'static str,
    error: hermet::Markup,
}
hermet::template!(LoginView, "pages/login.html");

struct NotAnAddress;
hermet::template!(NotAnAddress, "pages/login/error.html");

impl LoginView {
    pub fn empty() -> Self {
        LoginView {
            email: String::new(),
            next_field: next_field(None),
            invalid: "false",
            error: hermet::Markup::each(None::<NotAnAddress>),
        }
    }

    /// The page with what was typed and the reason under the field. `next` is the one the form sent, already checked
    /// to be a same-site path: it goes back into the hidden field, since this page's URL has no query
    pub fn not_an_address(typed: &str, next: Option<&hermet::LocalUrl>) -> Self {
        LoginView {
            email: typed.to_string(),
            next_field: next_field(next),
            invalid: "true",
            error: hermet::Markup::of(&NotAnAddress),
        }
    }
}

fn next_field(next: Option<&hermet::LocalUrl>) -> hermet::Markup {
    hermet::Markup::of(&crate::components::NextField {
        next: next.map(|n| n.as_str().to_string()).unwrap_or_default(),
    })
}

#[cfg(target_arch = "wasm32")]
pub async fn load() -> hermet::Result<LoginView> {
    Ok(LoginView::empty())
}

/// What the login flow shows when the first form's input is not an address.
#[cfg(target_arch = "wasm32")]
pub fn refused(typed: &str, next: Option<&hermet::LocalUrl>) -> hermet::InvalidPage {
    hermet::InvalidPage::of(&LoginView::not_an_address(typed, next))
}
