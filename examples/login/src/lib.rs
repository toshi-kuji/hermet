//! Logging in with a one-time code sent by email (Cloudflare Email Service). No password is stored.
//!
//! - `cloudflare.rs`: the binding that sends (`MAIL`), the D1 database (`DB`), the session store (`SESSIONS`), the brake
//!   at the forms' entrance (`BRAKE`), the sender's address, and the cron trigger of the run that removes the login
//!   requests that are over
//! - `src/manifest.rs`: the top page, the login flow (`EmailLogin`: its two pages, and the form behind each, which
//!   Hermet adds and runs), the page for members and the form that logs out
//! - `src/members.rs`: the member type, the text of the email, and who an address is (a member is made the first time
//!   an address logs in)
//! - `db/migrations/DB/`: the members, and the tables Hermet's flow and its counts need
//!
//! The first form answers the same for every address. Who the address is, is asked only once its code was typed.

pub mod components;
pub mod members;
pub mod pages;

/// The typed binding names of cloudflare.rs
pub mod bindings {
    hermet::bindings!();
}

#[cfg(target_arch = "wasm32")]
mod manifest;

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use worker::*;

    use crate::manifest;

    /// Gate: cache disabled. Runs on every request and calls the Shared Renderer.
    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    /// Shared Renderer: cache enabled. Returns only HTML that can be shared.
    #[event(fetch, entrypoint = "SharedRenderer")]
    async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    /// The scheduled entry point (the cron trigger of cloudflare.rs). The site has no job of its own: Hermet removes
    /// the login requests that are over, and with them the addresses they were for.
    #[event(scheduled)]
    async fn scheduled(_event: ScheduledEvent, env: Env, ctx: ScheduleContext) {
        if let Err(e) = hermet::scheduled(hermet::cached_app!(manifest::app), env, ctx).await {
            console_error!("scheduled: {e}");
        }
    }
}
