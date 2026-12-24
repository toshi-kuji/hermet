//! What Hermet protects and what is left to the site (static generation): `/security`. The text is the page's HTML
//! (`security.html`).

use hermet::{Markup, Result};

use crate::components::{FontPreload, SiteHeader};

pub struct Security {
    font_preload: Markup,
    header: Markup,
}
hermet::template!(Security, "pages/security.html");

pub async fn load() -> Result<Option<Security>> {
    Ok(Some(Security { font_preload: FontPreload::markup(), header: SiteHeader::markup() }))
}
