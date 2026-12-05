//! The first page, generated at build time: links to the others.

use hermet::{Result, RouteParams};

pub struct Home {
    title: &'static str,
}
hermet::template!(Home, "pages/home.html");

/// The URL to generate: passed to `Page::prerender` in the manifest
pub fn paths() -> Vec<String> {
    vec!["/".to_string()]
}

pub async fn load(_params: RouteParams) -> Result<Option<Home>> {
    Ok(Some(Home { title: "Offline checks" }))
}
