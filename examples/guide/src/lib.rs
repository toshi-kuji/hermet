//! Static generation sample (plan 5.8, 6.1): pages of the learn-workers-rs guide become finished HTML at build time and are
//! served from Static Assets. Deploys are run by hand (docs/ci-examples/deploy-guide.yml, or hermet deploy locally).
//!
//! A separate package (render/) renders the pages (HTML with Hermet's head and CSP) natively at build time.
//! The body is the site's Markdown converted by fhl, and the same package inserts it (no Node.js).
//! It is output of an input and conversion pipeline the site controls, so it does not go through D29 (and is not TrustedHtml).
//! The generation command checks the finished HTML before applying it to .hermet/public.
//!
//! This Worker (the production Wasm) contains only the Gate and Renderer entry points. No guide rendering code goes in.

use worker::*;

mod manifest;

/// Gate: cache disabled.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate(manifest::app(), req, env, ctx).await
}

/// Renderer: cache enabled.
#[event(fetch, entrypoint = "Renderer")]
async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::renderer(manifest::app(), req, env, ctx).await
}
