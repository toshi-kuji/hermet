//! The front page: what the demo is, and links. The same until the next deploy.

use hermet::{BundledPageBody, PageBody};

use crate::components::{framed, PageView};

pub struct Home;
hermet::template!(Home, "pages/home.html");

impl PageView for Home {
    fn title(&self) -> String {
        "Hermet status demo".to_string()
    }
}

pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_params: hermet::RouteParams) -> hermet::Result<Option<Home>> {
    Ok(Some(Home))
}
