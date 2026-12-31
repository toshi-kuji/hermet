//! The list of statutes. The same HTML for everyone (Shared Renderer cache).
use hermet::{context, Markup, PageBody, Result, Url};

use crate::{
    components::{framed, LinkRow, PageView},
    laws,
};

pub struct LawListView {
    rows: Markup,
}
hermet::template!(LawListView, "pages/law_list.html");

impl PageView for LawListView {
    fn title(&self) -> String {
        "Statutes".to_string()
    }
}

pub fn page() -> PageBody {
    framed(PageBody::new(load))
}

pub async fn load(ctx: context::Page) -> Result<Option<LawListView>> {
    let rows = laws::all(ctx.shared()).await?.into_iter().map(|l| LinkRow {
        url: Url::local(&format!("/law/{}", l.slug)).expect("a same-site path"),
        note: format!("{} · {} articles", l.law_num, l.article_count),
        label: l.title,
    });
    Ok(Some(LawListView {
        rows: Markup::each(rows),
    }))
}
