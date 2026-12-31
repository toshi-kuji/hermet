//! One view of a tag's articles (an order and a page): the links to the other order, the articles, and the pager.
//!
//! It is rendered in two places from the same code. The Shared Renderer puts the default view (newest first, page 1) inside the
//! page's placeholder: cached, and there without JS. The Server Island below receives the page's `sort` and `page` (the
//! names it declared with `with query(…)`): for the default view it returns `None` and the placeholder stays as it is; for
//! any other view it returns that view, which replaces the placeholder's content.
use hermet::{context, Markup, Result, Shared, Url};

use crate::{
    articles,
    components::{ArticleRow, PagerLink},
    tags::{valid_tag, Sort, View},
};

pub struct TagListing {
    newest: Url,
    oldest: Url,
    /// "true" on the order shown (aria-current), "false" on the other
    newest_current: &'static str,
    oldest_current: &'static str,
    rows: Markup,
    /// A note when the page has no articles (a page number past the end)
    empty: Markup,
    page: u32,
    previous: Markup,
    next: Markup,
}
hermet::template!(TagListing, "components/tag_listing.html");

/// The note on a page with no articles. On a page after the first it links back to the first; on the first page itself
/// (the tag lost its articles while the page's cached HTML still lists them) there is nowhere to link
struct Empty {
    back: Markup,
}
hermet::template!(Empty, "components/tag_listing/empty.html");

struct BackLink {
    first: Url,
}
hermet::template!(BackLink, "components/tag_listing/empty_back.html");

/// The listing for a view, or `None` if the tag has no articles at all (only asked for the default view)
pub async fn listing(shared: &Shared, tag: &str, view: View) -> Result<Option<TagListing>> {
    let (found, more) = articles::tagged(shared, tag, view).await?;
    if found.is_empty() && view == View::DEFAULT {
        return Ok(None);
    }
    let empty = found.is_empty();
    let rows = found.into_iter().map(|a| ArticleRow {
        url: Url::local(&format!("/articles/{}", a.slug)).expect("a same-site path"),
        byline: format!("{} · {}", a.author, a.published_at),
        title: a.title,
        summary: a.summary,
    });
    let link = |show: bool, page: u32, label: &'static str| {
        Markup::each(show.then(|| PagerLink {
            url: View { page, ..view }.url(tag),
            label,
        }))
    };
    Ok(Some(TagListing {
        newest: View {
            sort: Sort::Newest,
            page: 1,
        }
        .url(tag),
        oldest: View {
            sort: Sort::Oldest,
            page: 1,
        }
        .url(tag),
        newest_current: if view.sort == Sort::Newest {
            "true"
        } else {
            "false"
        },
        oldest_current: if view.sort == Sort::Oldest {
            "true"
        } else {
            "false"
        },
        rows: Markup::each(rows),
        empty: Markup::each(empty.then(|| Empty {
            back: Markup::each((view.page > 1).then(|| BackLink {
                first: View { page: 1, ..view }.url(tag),
            })),
        })),
        page: view.page,
        previous: link(view.page > 1 && !empty, view.page - 1, "Previous"),
        next: link(view.links_next(more), view.page + 1, "Next"),
    }))
}

/// Server Island "articles" of a tag's page, registered `with query("sort", "page")`: its context has `query()`.
pub async fn render(ctx: context::ServerIslandWithQuery) -> Result<Option<TagListing>> {
    let view = View::from_query(ctx.query().get("sort"), ctx.query().get("page"));
    let tag = ctx.params().require("tag")?;
    // The default view is already in the page (rendered by the Shared Renderer, cached): leave it, and read nothing
    if view == View::DEFAULT || !valid_tag(tag) {
        return Ok(None);
    }
    listing(ctx.shared(), tag, view).await
}
