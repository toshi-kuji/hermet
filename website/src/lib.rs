//! The Hermet website. The landing page becomes finished HTML at build time (static generation, `Page::prerender`), with
//! its Client Islands; `hermet build` writes it to `.hermet/public`.
//!
//! The library is built twice: for the Worker (wasm32: the Gate and the Renderer below) and natively, for the render
//! program `src/bin/render.rs`, which `hermet build` runs (`[package.metadata.hermet.prerender] native` names this
//! package). Both use the same pages and the same list of URLs (`pages::home::paths`).

pub mod components;
#[cfg(target_arch = "wasm32")]
mod manifest;
pub mod pages;

#[cfg(target_arch = "wasm32")]
mod worker_entry {
    use worker::*;

    use crate::manifest;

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
}

/// Writes every page to `out` (the temporary directory static generation passes): the same template, head and CSP the
/// Worker would use (`hermet::write_prerendered`).
#[cfg(not(target_arch = "wasm32"))]
pub fn prerender(out: &std::path::Path) -> Result<usize, String> {
    let generated = hermet::generated!();
    let paths = pages::home::paths();
    for path in &paths {
        hermet::write_prerendered(out, generated, path, &pages::home::view())?;
    }
    Ok(paths.len())
}
