//! The editor can publish a submitted post or delete it without publishing.
//!
//! Both forms are `only_for([EDITOR])`. The Gate checks membership before either handler runs. The articles and the
//! posts are tables of one database, so the article is written and the post is marked published in one batch (a
//! transaction): either both happen or neither. Then the pages that list articles are purged by their tag.
use hermet::{context, FormData, Purge, PurgeOutcome, Redirect, Reject};
use serde::Deserialize;
use worker::wasm_bindgen::JsValue;

use crate::{api::posts::DB, articles, post};

#[derive(Deserialize)]
struct Submitted {
    title: String,
    status: String,
}

fn decision(form: &FormData) -> Result<(u64, Redirect), Reject> {
    // A post's ID is at most 53 bits (src/api/posting.rs); anything else is not one
    let id: u64 = form
        .get("id")
        .and_then(|v| v.parse().ok())
        .filter(|n| *n < (1u64 << 53))
        .ok_or(Reject::BadRequest)?;
    Ok((
        id,
        Redirect::to(post::review_url(post::review_page(form.get("page")))),
    ))
}

pub async fn reject(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    if form.get("confirm") != Some("yes") {
        return Err(Reject::BadRequest);
    }
    let (id, back) = decision(&form)?;
    // A stale form cannot remove a published post. Deletion frees both draft slots in the same write.
    ctx.bindings()
        .d1(DB)?
        .prepare("DELETE FROM posts WHERE id = ?1 AND status = 'submitted'")
        .bind(&[JsValue::from(id as f64)])?
        .run()
        .await?;
    Ok(back)
}

pub async fn approve(ctx: context::Form, form: FormData) -> Result<Redirect, Reject> {
    let (id, back) = decision(&form)?;
    let db = ctx.bindings().d1(DB)?;
    let key = JsValue::from(id as f64);
    let found: Option<Submitted> = db.prepare("SELECT title, status FROM posts WHERE id = ?1 AND status IN ('submitted', 'published')").bind(&[key.clone()])?.first(None).await?;
    // No such post (or one not sent for review): nothing to do, and nothing to purge. A purge is counted against a
    // limit (5 a minute), so an ID that names nothing must not use one
    let Some(found) = found else {
        return Ok(back);
    };
    // Already published (the form sent twice, or the editor approving again): no write, and the purge below runs again,
    // which is how an editor retries a purge that did not go through
    let found = (found.status == "submitted").then_some(found);
    if let Some(submitted) = found {
        let slug = post::slug(&submitted.title, id);
        let result = db.batch(vec![
            // Both statements act only while the post is still submitted, so a second approval at the same moment adds nothing
            db.prepare(
                "INSERT INTO articles (slug, title, summary, body, author, tags, published_at) \
                 SELECT ?2, title, summary, body, author_name, tags, date('now') FROM posts WHERE id = ?1 AND status = 'submitted'",
            )
            .bind(&[key.clone(), slug.as_str().into()])?,
            db.prepare("UPDATE posts SET status = 'published', slug = ?2, updated_at = date('now') WHERE id = ?1 AND status = 'submitted'").bind(&[key, slug.as_str().into()])?,
        ])
        .await?;
        // A rejection between the lookup and this batch also makes the insert a no-op.
        if result
            .first()
            .and_then(|r| r.meta().ok().flatten())
            .and_then(|m| m.changes)
            == Some(0)
        {
            return Ok(back);
        }
    }
    // The list, the tag pages and the article pages (a 404 cached for the new slug included) all carry this tag.
    // The article is published by now, whatever happens here: a purge that fails must not turn the answer into a 500,
    // which would say the approval failed. Refused by the rate limit or failed otherwise, the purge goes into the queue
    // (App::purge_queue) and the scheduled job does it within a minute; if even queueing fails, it is logged and the
    // pages catch up when their TTL ends (an hour)
    match ctx.purge(&[Purge::Tag(articles::TAG.to_string())]).await {
        Ok(PurgeOutcome::Done | PurgeOutcome::Skipped) => {}
        Ok(outcome) => worker::console_warn!(
            "approve: the purge of the articles tag was not done now: {outcome:?}"
        ),
        Err(e) => worker::console_error!(
            "approve: the purge of the articles tag failed and is not queued: {e:?}"
        ),
    }
    Ok(back)
}
