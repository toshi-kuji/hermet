//! The login page. The same HTML for everyone (cached until the next deploy). The Client Island reads the page to return
//! to (?next=) from location.search.
use hermet::{context, BundledPageBody, LocalUrl, Markup, PageBody, Result};

use crate::components::{framed, NextField, PageView};

const NAME_ERROR: &str = "Enter 1 to 32 ASCII letters, digits, hyphens (-), or underscores (_).";

pub struct LoginView {
    name: String,
    name_invalid: &'static str,
    name_described_by: &'static str,
    name_error: Markup,
    next_field: Markup,
}
hermet::template!(LoginView, "pages/login.html");

struct LoginError {
    message: &'static str,
}
hermet::template!(LoginError, "pages/login/error.html");

impl LoginView {
    pub fn blank() -> LoginView {
        LoginView {
            name: String::new(),
            name_invalid: "false",
            name_described_by: "login-name-hint",
            name_error: Markup::empty(),
            next_field: Markup::of(&NextField {
                value: String::new(),
            }),
        }
    }

    pub fn invalid(name: &str, next: Option<&LocalUrl>) -> LoginView {
        LoginView {
            name: name.to_string(),
            name_invalid: "true",
            name_described_by: "login-name-error login-name-hint",
            name_error: Markup::of(&LoginError {
                message: NAME_ERROR,
            }),
            next_field: Markup::of(&NextField {
                value: next.map(|u| u.as_str().to_string()).unwrap_or_default(),
            }),
        }
    }
}

impl PageView for LoginView {
    fn title(&self) -> String {
        "Log in".to_string()
    }
}

pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_ctx: context::BundledPage) -> Result<Option<LoginView>> {
    Ok(Some(LoginView::blank()))
}
