//! The page with the first form (`POST /signin`, run by Hermet's sign-in flow). `load` takes nothing, so the page can be
//! cached until the next deploy. The same view is shown again, with what was typed, when it is not an email address
//! (422, `refused`).

pub struct SignInView {
    email: String,
    invalid: &'static str,
    error: hermet::Markup,
}
hermet::template!(SignInView, "pages/signin.html");

struct NotAnAddress;
hermet::template!(NotAnAddress, "pages/signin/error.html");

impl SignInView {
    pub fn empty() -> Self {
        SignInView { email: String::new(), invalid: "false", error: hermet::Markup::each(None::<NotAnAddress>) }
    }

    /// The page with what was typed and the reason under the field
    pub fn not_an_address(typed: &str) -> Self {
        SignInView { email: typed.to_string(), invalid: "true", error: hermet::Markup::of(&NotAnAddress) }
    }
}

#[cfg(target_arch = "wasm32")]
pub async fn load() -> hermet::Result<SignInView> {
    Ok(SignInView::empty())
}

/// What the sign-in flow shows when the first form's input is not an address.
#[cfg(target_arch = "wasm32")]
pub fn refused(typed: &str) -> hermet::InvalidPage {
    hermet::InvalidPage::of(&SignInView::not_an_address(typed))
}
