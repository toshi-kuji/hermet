//! Server Island "review": the submitted posts, with their bodies and decision forms. Read in the Gate, for the
//! editor only (the page is `only_for([EDITOR])`; this checks the member type again, so the Island renders nothing for
//! anyone else). A page's load could read the posts table too, but its HTML is cached for everyone who may open the
//! page, and this list changes with each decision: an Island renders it per request.
use hermet::{context, Markup, Result};
use serde::Deserialize;

use crate::{api::posts::DB, components::PagerLink, members::EDITOR, post};

pub struct Review {
    submitted: Markup,
    page: u32,
    previous: Markup,
    next: Markup,
}
hermet::template!(Review, "components/review.html");

struct SubmittedRow {
    id: String,
    page: u32,
    title: String,
    summary: String,
    body: String,
    author: String,
    tags: String,
    date: String,
}
hermet::template!(SubmittedRow, "components/review/submitted.html");

struct Note {
    text: &'static str,
}
hermet::template!(Note, "components/review/note.html");

#[derive(Deserialize)]
struct Row {
    id: f64,
    title: String,
    summary: String,
    body: String,
    author_name: String,
    tags: String,
    updated_at: String,
}

pub async fn render(ctx: context::ServerIslandWithQuery) -> Result<Option<Review>> {
    if ctx.session().map(|s| s.member) != Some(EDITOR) {
        return Ok(None);
    }
    let page = post::review_page(ctx.query().get("page"));
    let size = post::REVIEW_SIZE;
    // The extra row tells us whether to offer Next without counting the queue.
    let rows: Vec<Row> = ctx
        .bindings()
        .d1(DB)?
        .prepare("SELECT id, title, summary, body, author_name, tags, updated_at FROM posts WHERE status = 'submitted' ORDER BY updated_at, id LIMIT ?1 OFFSET ?2")
        .bind(&[(size + 1).into(), ((page - 1) * size).into()])?
        .all()
        .await?
        .results()?;
    let more = rows.len() > size as usize;
    let empty = rows.is_empty();
    let submitted = if empty {
        let text = if page == 1 {
            "No post is waiting for review."
        } else {
            "No posts on this page."
        };
        Markup::of(&Note { text })
    } else {
        Markup::each(rows.into_iter().take(size as usize).map(|r| SubmittedRow {
            id: format!("{}", r.id as u64),
            page,
            title: r.title,
            summary: r.summary,
            body: r.body,
            author: r.author_name,
            tags: if r.tags.is_empty() {
                "none".to_string()
            } else {
                r.tags.replace(',', ", ")
            },
            date: r.updated_at,
        }))
    };
    let link = |show: bool, target, label| {
        Markup::each(show.then(|| PagerLink {
            url: post::review_url(target).to_url(),
            label,
        }))
    };
    Ok(Some(Review {
        submitted,
        page,
        previous: if empty {
            link(page > 1, 1, "First page")
        } else {
            link(page > 1, page - 1, "Previous")
        },
        next: link(more && page < post::REVIEW_PAGES, page + 1, "Next"),
    }))
}
