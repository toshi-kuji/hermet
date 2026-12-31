//! The table of contents of a statute (preamble, and parts, chapters, sections). The same HTML for everyone (Shared Renderer cache).
//! "Your favorites" is per user, so it is layered on with a Server Island.
use hermet::{context, Markup, PageBody, Result, Url};

use crate::{
    components::{framed, PageView},
    laws,
};

pub struct LawIndexView {
    title: String,
    law_num: String,
    enforced: String,
    first: Url,
    preamble: Markup,
    toc: Markup,
}
// The page's Server Island (the reader's favorites), wired to its placeholder in law_index.html
hermet::template!(LawIndexView, "pages/law_index.html", islands { "my-favorites": crate::components::my_favorites::render });

impl PageView for LawIndexView {
    fn title(&self) -> String {
        self.title.clone()
    }
}

/// A paragraph of the preamble.
pub struct PreambleText {
    text: String,
}
hermet::template!(PreambleText, "pages/law_index/preamble.html");

/// One row of the table of contents. The depth goes into data-depth, and the CSS reads the attribute (declarative styling).
/// The depth counts from 0 at the statute's top level (the chapter if there are no parts). Statutes differ in which of
/// part, chapter, section, subsection, division they start at (the Constitution of Japan starts at chapters, the Civil Code at parts; fixed on 2026-11-20
/// when the Civil Code was added, because chapters were lined up at the same position as parts).
pub struct TocRow {
    depth: u32,
    url: Url,
    title: String,
}
hermet::template!(TocRow, "pages/law_index/toc.html");

pub fn page() -> PageBody {
    framed(PageBody::new(load))
}

pub async fn load(ctx: context::Page) -> Result<Option<LawIndexView>> {
    let slug = ctx.params().require("slug")?;
    let Some(law) = laws::find(ctx.shared(), slug).await? else {
        return Ok(None);
    };
    let toc = laws::toc(ctx.shared(), slug).await?;
    let link = |num: &str| Url::local(&format!("/law/{slug}/{num}")).expect("a same-site path");
    let preamble: Vec<String> = serde_json::from_str(&law.preamble_json)
        .map_err(|e| worker::Error::RustError(e.to_string()))?;
    let top = toc.iter().map(|t| t.level).min().unwrap_or(0);
    let rows = toc.iter().filter_map(|t| {
        Some(TocRow {
            depth: t.level - top,
            url: link(t.first_article.as_deref()?),
            title: t.title.clone(),
        })
    });
    Ok(Some(LawIndexView {
        first: link("1"),
        preamble: Markup::each(preamble.into_iter().map(|text| PreambleText { text })),
        toc: Markup::each(rows),
        title: law.title,
        law_num: law.law_num,
        enforced: law.enforced,
    }))
}
