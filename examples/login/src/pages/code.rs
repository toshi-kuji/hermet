//! The page with the second form (`POST /login/code`, run by Hermet's login flow). The first form sends the browser
//! here. The page is the same for everyone and for every address: it does not say whether a code was sent. The same view
//! is shown again when the code is wrong or gone (422, `refused`). What was typed is not shown again.

use hermet::CodeRefused;

pub struct CodeView {
    invalid: &'static str,
    notice: hermet::Markup,
}
hermet::template!(CodeView, "pages/code.html");

struct Wrong;
hermet::template!(Wrong, "pages/code/wrong.html");

struct Gone;
hermet::template!(Gone, "pages/code/gone.html");

impl CodeView {
    pub fn empty() -> Self {
        CodeView {
            invalid: "false",
            notice: hermet::Markup::each(None::<Wrong>),
        }
    }

    pub fn refused(why: CodeRefused) -> Self {
        match why {
            CodeRefused::Wrong => CodeView {
                invalid: "true",
                notice: hermet::Markup::of(&Wrong),
            },
            CodeRefused::Gone => CodeView {
                invalid: "false",
                notice: hermet::Markup::of(&Gone),
            },
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub async fn load() -> hermet::Result<CodeView> {
    Ok(CodeView::empty())
}

/// What the login flow shows when the second form does not log the visitor in.
#[cfg(target_arch = "wasm32")]
pub fn refused(why: CodeRefused) -> hermet::InvalidPage {
    hermet::InvalidPage::of(&CodeView::refused(why))
}
