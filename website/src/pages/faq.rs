//! Questions and answers (static generation): `/faq`. The questions and their answers are the page's HTML
//! (`faq.html`), one heading per question with an `id`, and a list of links to them at the top.

use hermet::{context, Markup, Result};

use crate::components::{FontPreload, SiteHeader};
use crate::manifest::Lang;

pub struct Faq {
    font_preload: Markup,
    header: Markup,
}
hermet::template!(Faq, "pages/faq.html");

pub async fn load(ctx: context::BundledPage<Lang>) -> Result<Option<Faq>> {
    Ok(Some(Faq { font_preload: FontPreload::markup(), header: SiteHeader::markup(ctx.locale(), "/faq") }))
}
