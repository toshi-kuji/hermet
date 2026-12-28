//! `/review`: the editor's page. The shared HTML is a heading and a loading note: the posts come from
//! the Server Island wired below, per request (the page's HTML is cached; the list changes with each decision).
use hermet::{context, BundledPageBody, PageBody, Result};

use crate::components::{framed, PageView};

pub struct ReviewView;
hermet::template!(ReviewView, "pages/review.html", islands {
    "review": crate::components::review::render with query("page"),
});

impl PageView for ReviewView {
    fn title(&self) -> String {
        "Review".to_string()
    }
}

pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_ctx: context::BundledPage) -> Result<Option<ReviewView>> {
    Ok(Some(ReviewView))
}
