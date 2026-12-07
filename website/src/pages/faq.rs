//! Questions and answers (static generation): `/faq`. The questions and their answers are the page's HTML
//! (`faq.html`), one heading per question with an `id`, and a list of links to them at the top.

use hermet::{Markup, Result, RouteParams};

use crate::components::SiteHeader;

pub struct Faq {
    header: Markup,
}
hermet::template!(Faq, "pages/faq.html");

pub async fn load(_params: RouteParams) -> Result<Option<Faq>> {
    Ok(Some(Faq { header: SiteHeader::markup() }))
}
