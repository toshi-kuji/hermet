//! Published articles: the table `articles` of the site's database, read by pages through `Shared` (SELECT only; plan
//! chapter 13, D27). The editor's approval form writes them (`src/api/review.rs`).

use hermet::{Result, Shared};
use serde::Deserialize;

/// The site's database. Declared with `App::shared_d1` in manifest.rs, so pages' Loads may read it.
pub const DB: hermet::D1 = crate::bindings::DB;

/// The tag of every cached page that shows articles: purging it refreshes the list and the articles
pub const TAG: &str = "articles";

/// A row of the list
#[derive(Deserialize)]
pub struct Summary {
    pub slug: String,
    pub title: String,
    pub summary: String,
    pub author: String,
    pub published_at: String,
}

/// A whole article
#[derive(Deserialize)]
pub struct Article {
    pub title: String,
    pub summary: String,
    pub body: String,
    pub author: String,
    pub tags: String,
    pub published_at: String,
}

/// Every published article, newest first
pub async fn all(shared: &Shared) -> Result<Vec<Summary>> {
    shared.all(DB, "SELECT slug, title, summary, author, published_at FROM articles ORDER BY published_at DESC, slug", &[]).await
}

/// One page of the articles that carry the tag, in the given order, and whether there is a page after it. The `tags`
/// column holds valid tags joined by commas (`tags::canonical`), and is matched literally and case-sensitively (`GLOB`),
/// the way the article page reads it (`tags::of_column`). The tag was checked (`tags::valid_tag`: lowercase letters,
/// digits, `-`), so it holds none of GLOB's `*`, `?`, `[`.
pub async fn tagged(
    shared: &Shared,
    tag: &str,
    view: crate::tags::View,
) -> Result<(Vec<Summary>, bool)> {
    use crate::tags::{Sort, PAGE_SIZE};
    let order = match view.sort {
        Sort::Newest => "published_at DESC, slug",
        Sort::Oldest => "published_at ASC, slug",
    };
    let sql = format!(
        "SELECT slug, title, summary, author, published_at FROM articles WHERE (',' || tags || ',') GLOB ?1 ORDER BY {order} LIMIT ?2 OFFSET ?3"
    );
    // One more than a page, to know whether a next page exists
    let params = [
        format!("*,{tag},*").into(),
        (PAGE_SIZE + 1).into(),
        ((view.page - 1) * PAGE_SIZE).into(),
    ];
    let mut rows: Vec<Summary> = shared.all(DB, &sql, &params).await?;
    let more = rows.len() > PAGE_SIZE as usize;
    rows.truncate(PAGE_SIZE as usize);
    Ok((rows, more))
}

/// One article by its slug, if it is published
pub async fn one(shared: &Shared, slug: &str) -> Result<Option<Article>> {
    shared
        .first(
            DB,
            "SELECT title, summary, body, author, tags, published_at FROM articles WHERE slug = ?",
            &[slug.into()],
        )
        .await
}
