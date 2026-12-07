//! A page in the same layout, rendered by the Worker when it is requested:
//! `Page::at("/on-request", on_request::load).layout(layout).until_deploy()`. The layout stays in the Worker for it.

use hermet::{Result, RouteParams};

pub struct OnRequest {
    body: &'static str,
}
hermet::template!(OnRequest, "pages/on_request.html");

pub async fn load(_params: RouteParams) -> Result<Option<OnRequest>> {
    Ok(Some(OnRequest { body: "HERMET_PRERENDER_WORKER_ON_REQUEST: a page in the layout, rendered by the Worker." }))
}
