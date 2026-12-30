//! A site that receives email: each message goes to R2 as it arrives, a queue hands it to a consumer afterwards, and a
//! page shows how many there are.
//!
//! - `cloudflare.rs`: the bucket, the database, the queue and its consumer, and the brake
//! - `src/manifest.rs`: the page, the handler of incoming email (`App::incoming_email`) and the consumer
//! - `src/inbox.rs`: the handler and the consumer
//! - `db/migrations/DB/`: the table of the messages
//!
//! The page is public, so it shows nothing that a message says: only its number, its size and its state.

pub mod inbox;
pub mod pages;

/// The typed names of cloudflare.rs, and what the queue carries
pub mod bindings {
    hermet::bindings! {
        ARRIVED: Queue<crate::inbox::Stored>,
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

    /// Incoming email: Cloudflare hands each message here, and Hermet calls the handler of the manifest.
    #[event(email)]
    async fn email(message: ForwardableEmailMessage, env: Env, ctx: Context) -> Result<()> {
        hermet::incoming_email(hermet::cached_app!(manifest::app), message, env, ctx).await
    }

    /// Queues: Cloudflare hands each batch of messages here.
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
