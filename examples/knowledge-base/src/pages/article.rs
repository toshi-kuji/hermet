//! One published article. The same HTML for everyone (Shared Renderer cache, tagged per article). An unknown slug is a 404.
use hermet::{context, Markup, PageBody, Result};

use crate::{
    articles,
    components::{framed, PageView},
};

pub struct ArticleView {
    title: String,
    summary: String,
    byline: String,
    body: Markup,
    tags: Markup,
}
hermet::template!(ArticleView, "pages/article.html");

impl PageView for ArticleView {
    fn title(&self) -> String {
        self.title.clone()
    }
}

/// A paragraph of the body (the body is plain text; a blank line separates paragraphs)
pub struct Paragraph {
    text: String,
}
hermet::template!(Paragraph, "pages/article/paragraph.html");

pub struct Tag {
    name: String,
    url: hermet::Url,
}
hermet::template!(Tag, "pages/article/tag.html");

pub fn page() -> PageBody {
    framed(PageBody::new(load))
}

pub async fn load(ctx: context::Page) -> Result<Option<ArticleView>> {
    let slug = ctx.params().require("slug")?;
    let Some(a) = articles::one(ctx.shared(), slug).await? else {
        return Ok(None);
    };
    let body = a
        .body
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| Paragraph {
            text: p.to_string(),
        });
    let tags = crate::tags::of_column(&a.tags).map(|t| Tag {
        name: t.to_string(),
        url: crate::tags::View::DEFAULT.url(t),
    });
    Ok(Some(ArticleView {
        byline: format!("{} · {}", a.author, a.published_at),
        title: a.title,
        summary: a.summary,
        body: Markup::each(body),
        tags: Markup::each(tags),
    }))
}
