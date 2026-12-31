//! `GET /my/posts.csv`: the logged-in user's posts as a CSV file (`Api::get(logged_in(…), …)`, plan 12.1, D32 stage 3).
//! Hermet answers 401 without a session and never calls this handler then; the rows are chosen by the session's user,
//! never by anything in the request. The posts are the table `posts` of the site's database, read through `bindings()`.
use hermet::{context, File, FileKind, Reject};
use serde::Deserialize;

use crate::csv;

/// The site's database (the same one the pages read).
pub const DB: hermet::D1 = crate::bindings::DB;

#[derive(Deserialize)]
struct Post {
    id: i64,
    title: String,
    status: String,
    slug: Option<String>,
    updated_at: String,
}

pub async fn csv(ctx: context::LoggedInApiGet) -> Result<Option<File>, Reject> {
    let posts: Vec<Post> = ctx
        .bindings()
        .d1(DB)?
        .prepare("SELECT id, title, status, slug, updated_at FROM posts WHERE author = ? ORDER BY updated_at DESC, id DESC")
        .bind(&[ctx.session().user.id.as_str().into()])?
        .all()
        .await?
        .results()?;
    // A published post links to its article; the others have no address yet
    let urls: Vec<Option<String>> = posts
        .iter()
        .map(|p| {
            p.slug
                .as_ref()
                .filter(|_| p.status == "published")
                .map(|s| format!("/articles/{s}"))
        })
        .collect();
    let rows: Vec<csv::Row> = posts
        .iter()
        .zip(&urls)
        .map(|(p, url)| csv::Row {
            id: p.id,
            title: &p.title,
            status: &p.status,
            url: url.as_deref(),
            updated_at: &p.updated_at,
        })
        .collect();
    Ok(Some(
        File::bytes(FileKind::Csv, csv::file(&rows).into_bytes()).download_as("my-posts.csv"),
    ))
}
