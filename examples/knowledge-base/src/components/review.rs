//! Server Island "review": the submitted posts, each with its approval form. Read in the Gate, for the
//! editor only (the page is `only_for([EDITOR])`; this checks the member type again, so the Island renders nothing for
//! anyone else). A page's load could read the posts table too, but its HTML is cached for everyone who may open the
//! page, and this list changes with every approval: an Island renders it per request.
use hermet::{GetDeps, Markup, Result, RouteParams, Session};
use serde::Deserialize;

use crate::{api::posts::DB, members::EDITOR};

struct Review {
    submitted: Markup,
}
hermet::template!(Review, "components/review.html");

struct SubmittedRow {
    id: String,
    title: String,
    summary: String,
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
    author_name: String,
    tags: String,
    updated_at: String,
}

pub async fn render(deps: GetDeps, session: Option<Session>, _params: RouteParams) -> Result<Markup> {
    if session.map(|s| s.member) != Some(EDITOR) {
        return Ok(Markup::each(None::<Note>));
    }
    let rows: Vec<Row> = deps
        .bindings()
        .d1(DB)?
        .prepare("SELECT id, title, summary, author_name, tags, updated_at FROM posts WHERE status = 'submitted' ORDER BY updated_at, id LIMIT 100")
        .all()
        .await?
        .results()?;
    if rows.is_empty() {
        return Ok(Markup::of(&Review { submitted: Markup::of(&Note { text: "No post is waiting for review." }) }));
    }
    let submitted = rows.into_iter().map(|r| SubmittedRow {
        id: format!("{}", r.id as u64),
        title: r.title,
        summary: r.summary,
        author: r.author_name,
        tags: if r.tags.is_empty() { "none".to_string() } else { r.tags.replace(',', ", ") },
        date: r.updated_at,
    });
    Ok(Markup::of(&Review { submitted: Markup::each(submitted) }))
}
