//! The list of published articles, with the search. The same HTML for everyone (Shared Renderer cache); the search runs in the
//! browser against the GET API, so nothing a visitor types reaches this page or its cache.
use hermet::{context, Markup, PageBody, Result, Url};

use crate::{
    articles,
    components::{framed, ArticleRow, PageView, SearchView},
};

pub struct HomeView {
    count: usize,
    search: Markup,
    rows: Markup,
}
hermet::template!(HomeView, "pages/home.html");

impl PageView for HomeView {
    fn title(&self) -> String {
        "Articles".to_string()
    }
}

pub fn page() -> PageBody {
    framed(PageBody::new(load))
}

pub async fn load(ctx: context::Page) -> Result<Option<HomeView>> {
    let all = articles::all(ctx.shared()).await?;
    let count = all.len();
    let rows = all.into_iter().map(|a| ArticleRow {
        url: Url::local(&format!("/articles/{}", a.slug)).expect("a same-site path"),
        byline: format!("{} · {}", a.author, a.published_at),
        title: a.title,
        summary: a.summary,
    });
    Ok(Some(HomeView {
        count,
        search: Markup::of(&SearchView),
        rows: Markup::each(rows),
    }))
}
