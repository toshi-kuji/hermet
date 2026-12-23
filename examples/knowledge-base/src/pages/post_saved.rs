//! Where the form sends its author after a draft was saved.
use hermet::{context, BundledPageBody, PageBody, Result};

use crate::components::{framed, PageView};

pub struct PostSavedView;
hermet::template!(PostSavedView, "pages/post_saved.html");

impl PageView for PostSavedView {
    fn title(&self) -> String {
        "Sent for review".to_string()
    }
}

pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_ctx: context::BundledPage) -> Result<Option<PostSavedView>> {
    Ok(Some(PostSavedView))
}
