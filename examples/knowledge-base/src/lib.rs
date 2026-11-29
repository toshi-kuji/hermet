//! A knowledge base, stage 1: one site that uses three different Hermet entry points for three kinds of data.
//!
//! - Published articles are the same for everyone: the list (`/`) and each article (`/articles/{slug}`) are rendered by
//!   the Renderer from the `articles` table of the site's database and cached (`src/pages/`, `src/articles.rs`).
//! - The keyword search depends on what the visitor types: a Client Island on the list sends `?q=` to a read-only GET API
//!   (`Api::get("/api/search")`), which reads the same table and is never cached (`src/api/search.rs`,
//!   `src/search.rs`, `src/components/search.html`).
//! - A tag's page (`/tags/{tag}`) is shared too, and its other orders and pages depend on the URL's query: the Renderer
//!   renders and caches the default (newest first, page 1), and a Server Island that declares `with query("sort", "page")`
//!   renders any other view in the same response (`src/pages/tag.rs`, `src/components/tag_listing.rs`, `src/tags.rs`).
//! - "My posts" belong to one user: `Download::private("/my/posts.csv")` needs a session, reads only that user's rows in
//!   the `posts` table, and returns them as a CSV file (`src/api/posts.rs`, `src/csv.rs`).
//!
//! The login is a demo (a name, no password), as in the other samples. Stage 2 is posting, review and publishing: a
//! writer's form saves a post for review, and the editor's approval form writes the article, marks the post published
//! (one transaction) and purges the cached pages (`src/api/review.rs`). A post stays out of the public pages until the
//! editor approves it. The sample authors' posts are sample data from the migrations (`db/migrations/`).

pub mod csv;
pub mod post;
pub mod search;
pub mod tags;

// The Worker's modules (they use Hermet's runtime, which exists only in the wasm32 build)
#[cfg(target_arch = "wasm32")]
mod api;
#[cfg(target_arch = "wasm32")]
mod articles;
/// The typed binding names of cloudflare.rs, written by the build (`hermet::D1`, `hermet::Kv`)
#[cfg(target_arch = "wasm32")]
pub mod bindings {
    hermet::bindings!();
}
#[cfg(target_arch = "wasm32")]
mod components;
#[cfg(target_arch = "wasm32")]
mod manifest;
#[cfg(target_arch = "wasm32")]
mod members;
#[cfg(target_arch = "wasm32")]
mod pages;
#[cfg(target_arch = "wasm32")]
mod session;

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use worker::*;

    use crate::manifest;

    /// Gate: cache disabled. Runs on every request, calls the Renderer, streams the Server Island, answers the API.
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(manifest::app(), req, env, ctx).await
    }

    /// Scheduled job: processes the purge queue (purges an approval could not do at once).
    #[event(scheduled)]
    async fn scheduled(_event: ScheduledEvent, env: Env, ctx: ScheduleContext) {
        if let Err(e) = hermet::scheduled(manifest::app(), env, ctx).await {
            console_error!("scheduled: {e}");
        }
    }

    /// Renderer: cache enabled. Returns only HTML that can be shared.
    #[event(fetch, entrypoint = "Renderer")]
    async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::renderer(manifest::app(), req, env, ctx).await
    }
}
