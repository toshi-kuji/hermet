//! The article page. The same HTML for everyone (Shared Renderer cache). The text is rendered from the paragraph/item structure by templates (no trusted HTML).
//! The favorite button is per user, so it is layered on with a Server Island.
use hermet::{context, Markup, PageBody, Result, Url};

use crate::{
    components::{framed, PageView},
    laws,
};

pub struct ArticleView {
    law_title: String,
    law_url: Url,
    title: String,
    caption: String,
    path: String,
    body: Markup,
    nav: Markup,
}
// The page's Server Island (favorite), wired to its placeholder in article.html
hermet::template!(ArticleView, "pages/article.html", islands { "favorite": crate::components::favorite::render });

impl PageView for ArticleView {
    fn title(&self) -> String {
        format!("{} {}", self.law_title, self.title)
    }
}

/// A paragraph: its number (from the second paragraph on, e.g. "２"), its text, and the items under it.
pub struct ParagraphView {
    num: String,
    text: String,
    items: Markup,
}
hermet::template!(ParagraphView, "pages/article/paragraph.html");

/// Items and subitems. The depth goes into data-depth, and the CSS reads the attribute.
pub struct ItemView {
    depth: u32,
    title: String,
    text: String,
}
hermet::template!(ItemView, "pages/article/item.html");

/// Links to the previous and next articles.
pub struct NavLink {
    rel: &'static str,
    url: Url,
    label: String,
}
hermet::template!(NavLink, "pages/article/nav.html");

pub fn page() -> PageBody {
    framed(PageBody::new(load))
}

pub async fn load(ctx: context::Page) -> Result<Option<ArticleView>> {
    let slug = ctx.params().require("slug")?;
    let num = ctx.params().require("num")?;
    // Read the statute, the article, and the previous and next ones in one round trip to D1
    let Some(a) = laws::article_page(ctx.shared(), slug, num).await? else {
        return Ok(None);
    };
    let link = |n: &str| Url::local(&format!("/law/{slug}/{n}")).expect("a same-site path");
    let prev = a.prev_num.clone().zip(a.prev_title.clone());
    let next = a.next_num.clone().zip(a.next_title.clone());
    let body = laws::paragraphs(&a.body_json)?
        .into_iter()
        .map(|p| ParagraphView {
            num: p.num,
            text: p.text,
            items: Markup::each(p.items.into_iter().map(|i| ItemView {
                depth: i.depth,
                title: i.title,
                text: i.text,
            })),
        });
    let nav = prev
        .map(|(num, title)| NavLink {
            rel: "prev",
            url: link(&num),
            label: format!("← {title}"),
        })
        .into_iter()
        .chain(next.map(|(num, title)| NavLink {
            rel: "next",
            url: link(&num),
            label: format!("{title} →"),
        }));
    Ok(Some(ArticleView {
        law_url: Url::local(&format!("/law/{slug}")).expect("a same-site path"),
        law_title: a.law_title,
        title: a.title,
        caption: a.caption,
        path: a.path,
        body: Markup::each(body),
        nav: Markup::each(nav),
    }))
}
