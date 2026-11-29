//! `POST /review/approve`: the editor approves one submitted post, and it is published at once (stage 2, second half).
//!
//! The form is `only_for([EDITOR])`: the Gate refuses everyone else (401, 403) before this runs. The articles and the
//! posts are tables of one database, so the article is written and the post is marked published in one batch (a
//! transaction): either both happen or neither. Then the pages that list articles are purged by their tag.
use hermet::{Deps, FormData, LocalUrl, Purge, PurgeOutcome, Redirect, Reject, Session};
use serde::Deserialize;
use worker::wasm_bindgen::JsValue;

use crate::{api::posts::DB, articles, post};

#[derive(Deserialize)]
struct Submitted {
    title: String,
    status: String,
}

pub async fn approve(deps: Deps, _session: Option<Session>, form: FormData) -> Result<Redirect, Reject> {
    // A post's ID is at most 53 bits (src/api/posting.rs); anything else is not one
    let id: u64 = form.get("id").and_then(|v| v.parse().ok()).filter(|n| *n < (1u64 << 53)).ok_or(Reject::BadRequest)?;
    let db = deps.bindings().d1(DB)?;
    let key = JsValue::from(id as f64);
    let found: Option<Submitted> = db.prepare("SELECT title, status FROM posts WHERE id = ?1 AND status IN ('submitted', 'published')").bind(&[key.clone()])?.first(None).await?;
    // No such post (or one not sent for review): nothing to do, and nothing to purge. A purge is counted against a
    // limit (5 a minute), so an ID that names nothing must not use one
    let Some(found) = found else {
        return Ok(Redirect::to(LocalUrl::new("/review").expect("a same-site path")));
    };
    // Already published (the form sent twice, or the editor approving again): no write, and the purge below runs again,
    // which is how an editor retries a purge that did not go through
    let found = (found.status == "submitted").then_some(found);
    if let Some(submitted) = found {
        let slug = post::slug(&submitted.title, id);
        db.batch(vec![
            // Both statements act only while the post is still submitted, so a second approval at the same moment adds nothing
            db.prepare(
                "INSERT INTO articles (slug, title, summary, body, author, tags, published_at) \
                 SELECT ?2, title, summary, body, author_name, tags, date('now') FROM posts WHERE id = ?1 AND status = 'submitted'",
            )
            .bind(&[key.clone(), slug.as_str().into()])?,
            db.prepare("UPDATE posts SET status = 'published', slug = ?2, updated_at = date('now') WHERE id = ?1 AND status = 'submitted'").bind(&[key, slug.as_str().into()])?,
        ])
        .await?;
    }
    // The list, the tag pages and the article pages (a 404 cached for the new slug included) all carry this tag.
    // The article is published by now, whatever happens here: a purge that fails must not turn the answer into a 500,
    // which would say the approval failed. Refused by the rate limit or failed otherwise, the purge goes into the queue
    // (App::purge_queue) and the scheduled job does it within a minute; if even queueing fails, it is logged and the
    // pages catch up when their TTL ends (an hour)
    match deps.purge(&[Purge::Tag(articles::TAG.to_string())]).await {
        Ok(PurgeOutcome::Done | PurgeOutcome::Skipped) => {}
        Ok(outcome) => worker::console_warn!("approve: the purge of the articles tag was not done now: {outcome:?}"),
        Err(e) => worker::console_error!("approve: the purge of the articles tag failed and is not queued: {e:?}"),
    }
    Ok(Redirect::to(LocalUrl::new("/review").expect("a same-site path")))
}
