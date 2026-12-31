//! A post (`/en/posts/a`, `/ja/posts/a`), generated at build time for each URL of `posts::urls`.

use hermet::{context, Result};

use crate::{lang::Lang, posts};

pub struct PostView {
    title: &'static str,
    body: &'static str,
}
hermet::template!(PostView, "pages/post.html");

/// Called by the render program for each URL of the list, in the URL's language. `None` would stop the build: the
/// list names only the languages a post is written in
pub async fn load(ctx: context::BundledPage<Lang>) -> Result<Option<PostView>> {
    let Some(slug) = ctx.params().get("slug") else {
        return Ok(None);
    };
    Ok(posts::text(slug, ctx.locale()).map(|(title, body)| PostView { title, body }))
}
