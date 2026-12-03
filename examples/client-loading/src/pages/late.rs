//! The page whose chart comes from a Server Island: the page's own HTML has no `<x-chart>`.

use hermet::{BundledPageBody, PageBody, Result, RouteParams};

pub struct Late {
    title: &'static str,
}
hermet::template!(Late, "pages/late.html", islands { "late-chart": crate::components::late_chart });

async fn load(_params: RouteParams) -> Result<Option<Late>> {
    Ok(Some(Late { title: "A chart from a Server Island" }))
}

pub fn page() -> BundledPageBody<Late> {
    PageBody::bundled(load)
}
