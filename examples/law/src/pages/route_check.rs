//! A page for checks (tests/text.cjs): `/checks/route-page`. At the same depth there is also the public text `/checks/{name}`.
//! The route with a fixed segment first wins, so this page is served (fixed on 2026-11-19 after review feedback).
use hermet::{context, BundledPageBody, PageBody, Result};

use crate::components::{framed, PageView};

pub struct RouteCheckView;
hermet::template!(RouteCheckView, "pages/route_check.html");

impl PageView for RouteCheckView {
    fn title(&self) -> String {
        "Route check".to_string()
    }
}

pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(_ctx: context::BundledPage) -> Result<Option<RouteCheckView>> {
    Ok(Some(RouteCheckView))
}
