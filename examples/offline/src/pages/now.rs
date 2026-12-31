//! A page rendered on request. It registers the Service Worker like the generated pages, and is never stored.

use hermet::Result;

pub struct Now {
    title: &'static str,
}
hermet::template!(Now, "pages/now.html");

pub async fn load() -> Result<Option<Now>> {
    Ok(Some(Now {
        title: "Rendered on request",
    }))
}
