//! The login page. The same HTML for everyone (cached until deploy). A Client Island reads the original page (?next=) from location.search.

use hermet::{context, BundledPageBody, LocalUrl, Markup, PageBody, Result};

use crate::components::{framed, NextField, PageView};

const NAME_ERROR: &str = "Enter 1 to 32 ASCII letters, digits, hyphens (-), or underscores (_).";

pub struct LoginView {
    name: String,
    name_invalid: &'static str,
    name_described_by: &'static str,
    name_error: Markup,
    next_field: Markup,
    logout_others: Markup,
}
hermet::template!(LoginView, "pages/login.html");

struct LoginError {
    message: &'static str,
}
hermet::template!(LoginError, "pages/login/error.html");

struct LogoutOthers;
hermet::template!(LogoutOthers, "pages/login/logout_others.html");

struct LogoutOthersChecked;
hermet::template!(
    LogoutOthersChecked,
    "pages/login/logout_others_checked.html"
);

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
            logout_others: Markup::of(&LogoutOthers),
        }
    }

    pub fn invalid(name: &str, next: Option<&LocalUrl>, logout_others: bool) -> LoginView {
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
            logout_others: if logout_others {
                Markup::of(&LogoutOthersChecked)
            } else {
                Markup::of(&LogoutOthers)
            },
        }
    }
}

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
    Ok(Some(LoginView::blank()))
}
