//! Where the form sends its author after a draft was saved.
use hermet::{BundledPageBody, PageBody, Result, RouteParams};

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

pub async fn load(_params: RouteParams) -> Result<Option<PostSavedView>> {
    Ok(Some(PostSavedView))
}
