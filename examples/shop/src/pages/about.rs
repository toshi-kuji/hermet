//! About the shop. Cached until the next deploy (`.until_deploy()`; plan chapter 6): it changes only on deploy.
//! The Load does not take `Shared` (`PageBody::bundled`). It can read only what is deployed with the code (D18).
//! It is rendered once on the first request, and Workers Cache shares it until the next deploy.

use hermet::{context, BundledPageBody, PageBody, Result, Url};

use crate::components::{framed, PageView};

pub struct AboutView {
    rendered_at: String,
    products_url: Url,
}
hermet::template!(AboutView, "pages/about.html");

impl PageView for AboutView {
    fn title(&self) -> String {
        "About this shop".to_string()
    }
}

/// The page body: the Load and the Server Islands (plan 5.4).
pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_ctx: context::BundledPage) -> Result<Option<AboutView>> {
    let view = AboutView {
        // A value for checking: it stays the same while the cache HITs and changes after a deploy.
        // A deliberate exception: a page cached until deploy must not read the current time (each data center
        // keeps a different value until the next deploy; plan chapter 6). It is here only so tests can observe caching
        rendered_at: worker::Date::now().to_string(),
        products_url: Url::local("/products").expect("same-site path"),
    };
    Ok(Some(view))
}
