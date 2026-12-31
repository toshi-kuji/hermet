//! Statutes (shared data). Tables of the site's one database, read by pages from `Shared` (plan chapter 13, D27).
//! Only the admin writes them (SQL produced by tools/egov-to-sql.cjs). No form of this site writes them: that is this
//! site's choice, not a rule of Hermet (a handler could, through `bindings()`).

use hermet::{Result, Shared};
use serde::Deserialize;

/// Binding name of the site's D1 database. Declared with `App::shared_d1` in manifest.rs, so that pages' Loads may read it.
pub const DB: hermet::D1 = crate::bindings::DB;

#[derive(Debug, Clone, Deserialize)]
pub struct Law {
    pub slug: String,
    pub title: String,
    pub law_num: String,
    pub enforced: String,
    pub article_count: u32,
    pub preamble_json: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TocEntry {
    pub level: u32,
    pub title: String,
    pub first_article: Option<String>,
}

/// A paragraph (one entry in the text JSON).
#[derive(Debug, Clone, Deserialize)]
pub struct Paragraph {
    pub num: String,
    pub text: String,
    pub items: Vec<Item>,
}

/// An item and the subitems under it (with depth).
#[derive(Debug, Clone, Deserialize)]
pub struct Item {
    pub depth: u32,
    pub title: String,
    pub text: String,
}

/// A neighboring article (previous and next).
#[derive(Debug, Clone, Deserialize)]
pub struct Neighbor {
    pub num: String,
    pub title: String,
}

const LAW_COLUMNS: &str = "slug, title, law_num, enforced, article_count, preamble_json";

pub async fn all(shared: &Shared) -> Result<Vec<Law>> {
    shared
        .all(
            DB,
            &format!("SELECT {LAW_COLUMNS} FROM laws ORDER BY sort"),
            &[],
        )
        .await
}

pub async fn find(shared: &Shared, slug: &str) -> Result<Option<Law>> {
    shared
        .first(
            DB,
            &format!("SELECT {LAW_COLUMNS} FROM laws WHERE slug = ?"),
            &[slug.into()],
        )
        .await
}

pub async fn toc(shared: &Shared, slug: &str) -> Result<Vec<TocEntry>> {
    shared
        .all(
            DB,
            "SELECT level, title, first_article FROM toc WHERE slug = ? ORDER BY seq",
            &[slug.into()],
        )
        .await
}

/// Whether the article exists (the favorite form uses this to reject articles that do not exist).
pub async fn exists(shared: &Shared, slug: &str, num: &str) -> Result<bool> {
    #[derive(Deserialize)]
    struct One {
        #[allow(dead_code)]
        n: u32,
    }
    let row: Option<One> = shared
        .first(
            DB,
            "SELECT 1 AS n FROM articles WHERE slug = ? AND num = ?",
            &[slug.into(), num.into()],
        )
        .await?;
    Ok(row.is_some())
}

/// Article titles (shown in the favorites list).
pub async fn titles(shared: &Shared, slug: &str, nums: &[String]) -> Result<Vec<Neighbor>> {
    if nums.is_empty() {
        return Ok(Vec::new());
    }
    let marks = vec!["?"; nums.len()].join(", ");
    let mut params: Vec<worker::wasm_bindgen::JsValue> = vec![slug.into()];
    params.extend(nums.iter().map(|n| n.as_str().into()));
    shared
        .all(
            DB,
            &format!(
                "SELECT num, title FROM articles WHERE slug = ? AND num IN ({marks}) ORDER BY seq"
            ),
            &params,
        )
        .await
}

/// Everything the article page needs (the statute name, the article, the previous and next articles).
#[derive(Debug, Clone, Deserialize)]
pub struct ArticlePage {
    pub law_title: String,
    pub title: String,
    pub caption: String,
    pub path: String,
    pub body_json: String,
    pub prev_num: Option<String>,
    pub prev_title: Option<String>,
    pub next_num: Option<String>,
    pub next_title: Option<String>,
}

/// Reads what the article page needs with one SQL statement (one round trip to D1). `None` if the statute or article does not exist.
/// Before, the statute, article, previous and next were read in four separate queries, one after another: four round trips to D1 (2026-11-19).
pub async fn article_page(shared: &Shared, slug: &str, num: &str) -> Result<Option<ArticlePage>> {
    let sql = "SELECT l.title AS law_title, a.title, a.caption, a.path, a.body_json, \
        p.num AS prev_num, p.title AS prev_title, n.num AS next_num, n.title AS next_title \
        FROM articles a JOIN laws l ON l.slug = a.slug \
        LEFT JOIN articles p ON p.slug = a.slug AND p.seq = (SELECT max(seq) FROM articles WHERE slug = a.slug AND seq < a.seq) \
        LEFT JOIN articles n ON n.slug = a.slug AND n.seq = (SELECT min(seq) FROM articles WHERE slug = a.slug AND seq > a.seq) \
        WHERE a.slug = ? AND a.num = ?";
    shared.first(DB, sql, &[slug.into(), num.into()]).await
}

/// Parses the text JSON. If it is broken, returns an error (that page is a 500 and is not cached).
pub fn paragraphs(json: &str) -> Result<Vec<Paragraph>> {
    serde_json::from_str(json)
        .map_err(|e| worker::Error::RustError(format!("cannot parse the article JSON: {e}")))
}
