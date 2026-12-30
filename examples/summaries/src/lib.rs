//! A form that takes a post and answers at once, and a queue's consumer that asks a model of Workers AI for a summary
//! and saves it in D1: a page with the form and the latest posts (`/`).
//!
//! - `cloudflare.rs`: the Workers AI binding (`AI`), the queue (`JOBS`, `SUMMARIZE`, and `GIVEN_UP` on the dead letter
//!   queue), the D1 database (`POSTS`) and the brake at the form's entrance (`BRAKE`)
//! - `src/manifest.rs`: the page, the form, and the two consumers
//! - `src/summaries.rs`: the message, what the model is sent and answers (plain Rust, tested natively:
//!   `HERMET_MODE=local cargo test -p hermet-summaries`), the form's handler and the two consumers
//! - `src/claim.rs`: the SQL that lets one delivery at a time ask the model for a post
//! - `dev/ai.json`: what `hermet dev` answers in the model's place
//! - `db/migrations/POSTS/`: the table of the posts

#[cfg(target_arch = "wasm32")]
mod claim;
pub mod pages;
pub mod summaries;

/// The typed names of cloudflare.rs, with the type of each queue's messages
pub mod bindings {
    hermet::bindings! {
        JOBS: Queue<crate::summaries::Post>,
        GIVEN_UP: Consumer<crate::summaries::Post>,
    }
}

#[cfg(target_arch = "wasm32")]
mod manifest;

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use worker::*;

    use crate::manifest;

    /// Gate: cache disabled. Runs on every request handled by the Worker.
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    /// Queues: Cloudflare hands each batch of messages here, and Hermet calls the consumer of its queue once per message.
    #[event(queue)]
    async fn queue(batch: hermet::QueueBatch, env: Env, ctx: Context) -> Result<()> {
        hermet::queue(hermet::cached_app!(manifest::app), batch, env, ctx).await
    }

    /// Shared Renderer: cache enabled. Returns only HTML that can be shared.
    #[event(fetch, entrypoint = "SharedRenderer")]
    async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
    }
}
