//! Static generation sample (plan 5.8, 6.1): pages of the learn-workers-rs guide become finished HTML at build time and are
//! served from Static Assets. Deploys are run by hand (docs/ci-examples/deploy-guide.yml, or hermet deploy locally).
//!
//! A separate package (render/) renders the pages (HTML with Hermet's head and CSP) natively at build time.
//! The body is the site's Markdown converted by fhl, and the same package gives it to the template (no Node.js):
//! as checked HTML (`hermet::built_html`, the allowlist that HTML read from D1 passes; a render program alone has it).
//! The generation command checks the finished HTML before applying it to .hermet/public.
//!
//! This Worker (the production Wasm) contains only the Gate and Shared Renderer entry points. No guide rendering code goes in.

use worker::*;

mod manifest;

/// Gate: cache disabled.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
}

/// Shared Renderer: cache enabled.
#[event(fetch, entrypoint = "SharedRenderer")]
async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
}
