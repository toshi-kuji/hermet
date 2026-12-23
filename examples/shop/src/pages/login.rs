//! The login page. The same HTML for everyone (cached until deploy). A Client Island reads the original page (?next=) from location.search.

use hermet::{context, BundledPageBody, PageBody, Markup, Result};

use crate::components::{framed, NextField, PageView};

pub struct LoginView {
    next_field: Markup,
}
hermet::template!(LoginView, "pages/login.html");

impl PageView for LoginView {
    fn title(&self) -> String {
        "Log in".to_string()
    }
}

/// The page body: the Load and the Server Islands (plan 5.4).
pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_ctx: context::BundledPage) -> Result<Option<LoginView>> {
    Ok(Some(LoginView { next_field: Markup::of(&NextField) }))
}
