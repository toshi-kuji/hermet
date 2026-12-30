//! How Hermet handles caching, authentication and browser security (static generation): `/security`. The text is the page's HTML
//! (`security.html`).

use hermet::{context, Markup, Result};

use crate::components::{FontPreload, SiteHeader};
use crate::manifest::Lang;

pub struct Security {
    font_preload: Markup,
    header: Markup,
}
hermet::template!(Security, "pages/security.html");

pub async fn load(ctx: context::BundledPage<Lang>) -> Result<Option<Security>> {
    Ok(Some(Security { font_preload: FontPreload::markup(), header: SiteHeader::markup(ctx.locale(), "/security") }))
}
