//! Hermet sample: a small shop. The site writes only these entry points: the Gate, the Shared Renderer, and the scheduled job (plan 5.3).

use worker::*;

mod api;
/// The typed binding names of cloudflare.rs, written by the build (`hermet::D1`, `hermet::Kv`)
pub mod bindings {
    hermet::bindings!();
}
mod catalog;
mod components;
mod manifest;
mod members;
mod middleware;
mod pages;
mod session;

/// Counts logins by connecting IP, also for a signed-in visitor: a login can give a new user ID, and a count by user ID
/// would start again with each one. Runs before Hermet reads the session or the body. Locally, missing IPs share a counter.
async fn too_many_logins(req: &Request, env: &Env) -> Result<Option<Response>> {
    if req.method() != Method::Post || req.url()?.path() != manifest::LOGIN_PATH {
        return Ok(None);
    }
    let ip = req
        .headers()
        .get("cf-connecting-ip")?
        .unwrap_or_else(|| "unknown".into());
    match env
        .rate_limiter(bindings::LOGIN_BRAKE.name())?
        .limit(ip)
        .await
    {
        Ok(answer) if !answer.success => {
            let response = Response::error("Too Many Requests", 429)?;
            response
                .headers()
                .set("content-type", "text/plain; charset=utf-8")?;
            response.headers().set("cache-control", "no-store")?;
            response
                .headers()
                .set("x-content-type-options", "nosniff")?;
            Ok(Some(response))
        }
        Ok(_) => Ok(None),
        // As with Limit::brake, a missing binding is an error, but an outage lets the call pass.
        Err(e) => {
            console_error!("LOGIN_BRAKE did not answer, so the call passes: {e}");
            Ok(None)
        }
    }
}

/// Gate: cache disabled. Runs the middleware, authenticates, calls the Shared Renderer, and streams the Server Islands.
#[event(fetch)]
async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
    if let Some(refused) = too_many_logins(&req, &env).await? {
        return Ok(refused);
    }
    hermet::gate_with(
        hermet::cached_middleware!(middleware::middleware),
        hermet::cached_app!(manifest::app),
        req,
        env,
        ctx,
    )
    .await
}

/// Scheduled job: processes the purge queue (plan 7.4, D38).
#[event(scheduled)]
async fn scheduled(_event: ScheduledEvent, env: Env, ctx: ScheduleContext) {
    if let Err(e) = hermet::scheduled(hermet::cached_app!(manifest::app), env, ctx).await {
        console_error!("scheduled: {e}");
    }
}

/// Shared Renderer: cache enabled. Returns only HTML that can be shared.
#[event(fetch, entrypoint = "SharedRenderer")]
async fn shared_renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
    hermet::shared_renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
}
