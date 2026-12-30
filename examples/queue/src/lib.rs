//! A form that puts jobs into a queue (Cloudflare Queues), a consumer that runs them after the response, and a second
//! consumer for the jobs the first one gave up on: a page with the form and the latest jobs (`/`).
//!
//! - `cloudflare.rs`: the binding that sends (`JOBS`), the two queues the site receives from (`RUN`, and `GIVEN_UP`
//!   on the dead letter queue), the D1 database of the jobs (`LOG`) and the brake at the form's entrance (`BRAKE`)
//! - `src/manifest.rs`: the page, the form, and the two consumers (`App::consumer`)
//! - `src/jobs.rs`: the message, the form's choices (plain Rust, tested natively:
//!   `HERMET_MODE=local cargo test -p hermet-queue`), the form's handler and the two consumers
//! - `db/migrations/LOG/`: the table of the jobs
//!
//! Nothing a visitor types is stored or shown: a job is its number and one of two kinds.

pub mod jobs;
pub mod pages;

/// The typed names of cloudflare.rs: the bindings (`LOG: hermet::D1`, `JOBS: hermet::Queue`, `BRAKE: hermet::RateLimit`)
/// and the queues the site receives from (`RUN`, `GIVEN_UP`: `hermet::Consumer`), with the type of each queue's messages
pub mod bindings {
    hermet::bindings! {
        // The form sends a Job, and RUN, which receives from the same queue, reads a Job: another type does not compile
        JOBS: Queue<crate::jobs::Job>,
        // The site only receives from the dead letter queue, so its type is said for the consumer
        GIVEN_UP: Consumer<crate::jobs::Job>,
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
