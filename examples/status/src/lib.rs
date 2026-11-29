//! A Hermet demo built on Cloudflare's public status data. **It is not a status page**: it is updated once a week and
//! shows a few services. For Cloudflare's actual status, see <https://www.cloudflarestatus.com/>.
//!
//! What it shows is how one site mixes where HTML is rendered, and where shared data lives:
//!
//! | Path | Rendered | How |
//! |---|---|---|
//! | `/help/{topic}/` | at build time, served from Static Assets | `Page::prerender` |
//! | `/` | on request, the same until the next deploy | `.until_deploy()` |
//! | `/status` | on request, cached for a day or until the job purges it | `Cache::Ttl` and a tag |
//! | `/status/live` | on request, checked with the Renderer before every use | `Cache::None` |
//!
//! - **D1 (`STATUS_DB`)**: the services' states, which must change at once. The weekly job keeps the last 10 snapshots
//!   (the eleventh overwrites the oldest) and queues a purge of `/status` in the same run.
//! - **KV (`NOTICES`)**: the texts of the open incidents. In production KV is eventually consistent: the page rendered
//!   right after the purge may still read the old texts and cache them. That is acceptable for explanatory text, not for
//!   the states.
//!
//! The library is built twice: for the Worker (wasm32) and natively, for the render program `src/bin/render.rs` that
//! `hermet build` runs for the help pages, and for the tests of `source` (which read a saved copy of the status JSON).

pub mod pages;
pub mod source;

pub mod bindings {
    hermet::bindings!();
}

#[cfg(target_arch = "wasm32")]
mod job;
#[cfg(target_arch = "wasm32")]
mod manifest;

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

    /// The scheduled entry point: the site's job (job::take_snapshot), then the purge queue.
    #[event(scheduled)]
    async fn scheduled(_event: ScheduledEvent, env: Env, ctx: ScheduleContext) {
        if let Err(e) = hermet::scheduled(manifest::app(), env, ctx).await {
            console_error!("scheduled: {e}");
        }
    }
}

/// Writes every help page to `out` (the temporary directory static generation passes): the same template, head and CSP
/// the Worker would use (`hermet::write_prerendered`).
#[cfg(not(target_arch = "wasm32"))]
pub fn prerender(out: &std::path::Path) -> Result<usize, String> {
    let generated = hermet::generated!();
    let paths = pages::help::paths();
    for path in &paths {
        let view = pages::help::view(path).ok_or_else(|| format!("no help page for {path}"))?;
        hermet::write_prerendered(out, generated, path, &view)?;
    }
    Ok(paths.len())
}
