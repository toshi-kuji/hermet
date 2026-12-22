//! The smallest form site, the step after `hermet new`: a page with a contact form (`/`), the form's handler, and a
//! thank-you page (`/thanks`). Nothing is stored: the handler checks the input, logs that a message was accepted, and
//! sends the browser to `/thanks` with a 303 (Post/Redirect/Get).
//!
//! - `src/manifest.rs`: the two pages (`Page::at(path, load)`) and the form (`Form::at`)
//! - `src/contact.rs`: the form's input with the rules on its fields (`#[derive(hermet::FormInput)]`), tested natively
//!   (`cargo test -p hermet-min-form`)
//! - `src/pages/`: the views and their HTML
//! - `src/components/contact_form.html`: the form, and a Client Island that adds a review step in the browser (nothing is
//!   sent before "Send"). Its HTML has `required` and `maxlength`, so the browser shows the usual mistakes itself; input
//!   that gets past it anyway (another client, a page without JS that sends spaces alone) is refused by the handler: it
//!   answers 422 with the contact page again, holding what was sent and the reason (`Reject::Invalid`).
//!
//! Hermet checks that a form's POST comes from this site (its Origin) before the handler runs.

pub mod components;
pub mod contact;
pub mod pages;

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
