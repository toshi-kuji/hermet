//! `GET /api/search?q=…`: the keyword search (plan 12.1, D32 stage 1). A read-only GET API: it receives the query, reads
//! the site's database, and is never cached (`Cache-Control: private, no-store`). Same origin only (Hermet answers 403
//! otherwise). The words go into the SQL as bound values (`src/search.rs`).
use hermet::{context, Reject};
use serde::{Deserialize, Serialize};
use worker::wasm_bindgen::JsValue;

use crate::{articles, search};

/// One article found
#[derive(Deserialize, Serialize)]
pub struct Hit {
    slug: String,
    title: String,
    summary: String,
}

/// The answer: the words that were used, and the articles that hold all of them (newest first, at most 20)
#[derive(Serialize)]
pub struct Results {
    words: Vec<String>,
    results: Vec<Hit>,
}

/// Without `q` the request is malformed (400). An empty or all-space `q` has no words, and no results.
pub async fn search(ctx: context::ApiGet) -> Result<Results, Reject> {
    let q = ctx.query().get("q").ok_or(Reject::BadRequest)?;
    let words = search::words(q);
    if words.is_empty() {
        return Ok(Results {
            words,
            results: Vec::new(),
        });
    }
    let params: Vec<JsValue> = words
        .iter()
        .map(|w| JsValue::from(search::like_pattern(w)))
        .collect();
    let results: Vec<Hit> = ctx
        .shared()
        .all(articles::DB, &search::sql(words.len()), &params)
        .await?;
    Ok(Results { words, results })
}
