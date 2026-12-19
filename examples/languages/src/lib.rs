//! A site in two languages (Issue #302), English and Japanese, with a prefix on each (`/en/…`, `/ja/…`).
//!
//! - `src/lang.rs`: the languages, declared once
//! - `src/manifest.rs`: the pages. Two are generated at build time in each of their languages, one is rendered on
//!   request with a Server Island that reads the language, and one is at its path only
//! - `src/posts.rs`: the posts and the languages each is written in, and the list of URLs to generate
//! - `src/checks.rs`: routes for checks only (an API, a webhook, a WebSocket route, and pages of notes that a form and
//!   a queue's consumer purge in one language or in every language), in the build of mode local-checks
//!
//! The render program (`src/bin/render.rs`) writes the generated pages, and the languages each post was written in.
//! `hermet build` puts the second into the Worker, which reads it to redirect a path without a language (`/posts/b`)
//! only to a language the post was written in.

pub mod components;
pub mod lang;
pub mod manifest;
pub mod pages;
pub mod posts;

#[cfg(feature = "local-checks")]
pub mod checks;

/// The typed names of cloudflare.rs (`NOTES: hermet::Kv`, `TRANSLATED: hermet::Consumer`), for the checks only
#[cfg(feature = "local-checks")]
pub mod bindings {
    hermet::bindings!();
}

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use worker::*;

    use crate::manifest;

    /// Gate: cache disabled. Redirects a path without a language, and calls the Renderer for a page.
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    /// Renderer: cache enabled. Returns only HTML that can be shared.
    #[event(fetch, entrypoint = "Renderer")]
    async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    // Hermet's Durable Object classes, for the WebSocket route of the build for checks
    #[cfg(feature = "local-checks")]
    hermet::websocket_classes!(manifest::app());

    /// The queue of the build for checks: Hermet calls its consumer once per message (`checks::translated`)
    #[cfg(feature = "local-checks")]
    #[event(queue)]
    async fn queue(batch: hermet::QueueBatch, env: Env, ctx: Context) -> Result<()> {
        hermet::queue(hermet::cached_app!(manifest::app), batch, env, ctx).await
    }
}
