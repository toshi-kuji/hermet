//! Pages without a language on a site with languages: a `load` as it is written today, and a context without a type
//! argument. Each is one page, at its path as written.

use hermet::{context, Result};

pub struct StatusView {
    pub text: &'static str,
}
hermet::template!(StatusView, "pages/status.html");

pub async fn load() -> Result<StatusView> {
    Ok(StatusView { text: "ok" })
}

pub async fn plain(_ctx: context::BundledPage) -> Result<StatusView> {
    Ok(StatusView { text: "plain" })
}
