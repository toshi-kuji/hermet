//! For checks, only in the build of mode local-checks (not in production): a page whose `load` requires a route value under the wrong name. Its route is `/checks/route-param/{id}`
//! and the `load` asks for `slug`, the mistake `RouteParams::require` is there to show: the answer is 500 and the log
//! says `load /checks/route-param/1: no route parameter "slug" (the route has: id)`. With
//! `params.get("slug").unwrap_or_default()` the same page would answer 404, as if the entry did not exist.
use hermet::{context, BundledPageBody, PageBody, Result};

use crate::components::{framed, PageView};

pub struct RouteCheckView {
    value: String,
}
hermet::template!(RouteCheckView, "pages/route_check.html");

impl PageView for RouteCheckView {
    fn title(&self) -> String {
        "Route check".to_string()
    }
}

pub fn page() -> BundledPageBody {
    framed(PageBody::bundled(load))
}

pub async fn load(ctx: context::BundledPage) -> Result<Option<RouteCheckView>> {
    let value = ctx.params().require("slug")?.to_string();
    Ok(Some(RouteCheckView { value }))
}
