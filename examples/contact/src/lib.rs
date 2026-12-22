//! A contact form that notifies the owner by email (Cloudflare Email Service): a page with the form (`/`), the form's
//! handler, and a thank-you page (`/thanks`).
//!
//! - `cloudflare.rs`: the binding that sends (`MAIL`, restricted to the owner's address), the D1 database of the count
//!   (`LIMITS`), the brake at the form's entrance (`BRAKE`) and the two addresses
//! - `src/manifest.rs`: the two pages and the form, with the brake declared on it
//! - `src/contact.rs`: the form's input with its rules, the text of the email and the time window, plain Rust tested natively
//!   (`HERMET_MODE=local cargo test -p hermet-contact`), and the handler: check, reserve one send in D1, send
//! - `db/migrations/LIMITS/`: the table of the count
//!
//! What the visitor writes goes into the body of the email only. The recipient, the sender and the subject are the
//! site's own, so a visitor cannot make the site send anything to anyone else.

pub mod contact;
pub mod pages;

/// The typed binding names of cloudflare.rs (`MAIL: hermet::Email`, `LIMITS: hermet::D1`, `BRAKE: hermet::RateLimit`)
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
}
