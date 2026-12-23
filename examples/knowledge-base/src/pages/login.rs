//! The login page. The same HTML for everyone (cached until the next deploy). The Client Island reads the page to return
//! to (?next=) from location.search.
use hermet::{context, BundledPageBody, Markup, PageBody, Result};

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

pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_ctx: context::BundledPage) -> Result<Option<LoginView>> {
    Ok(Some(LoginView { next_field: Markup::of(&NextField) }))
}
