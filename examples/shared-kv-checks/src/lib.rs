//! A test site, not a sample (2026-11-27): the read and write boundary of a shared-data KV, for tests/shared-kv.cjs.
//!
//! - `App::shared_kv(NOTICES)`: the Shared Renderer's loads read it through `Shared::kv_text`, `kv_json`, `kv_bytes`, `kv_html`
//! - The Gate (a form, an API, a Server Island) gets the same KV from `Bindings::kv(NOTICES)` (since 2026-11-28; refused
//!   before) and can read it through `Deps::shared()` too
//! - The scheduled job writes it with `context::Cron::shared_kv`
//! - SHARED_KV_ORDER (shared_first or sessions_first), at build time, declares the session KV as shared data too, in that
//!   order: the manifest must stop at startup in both
//!
//! It also holds one check that is not about the KV, because it needs a running Gate, a form and a Server Island, which
//! are here (2026-12-01): the login page whatever way `App::guest_redirect` writes its path. The manifest says `/login/`; the
//! page and its form are at `/login`. A Server Island shows the login link it is given (`GetDeps::login_url`): none on
//! the login page, from the page and from the page its form shows again (422).

pub mod components;
pub mod pages;

pub mod bindings {
    hermet::bindings!();
}

mod gate;

mod manifest {
    use hermet::{Api, App, Cache, Form, Page, Sessions};

    use crate::bindings::{NOTICES, SESSIONS};
    use crate::{gate, pages};

    pub fn app() -> App {
        let app = App::new(hermet::generated!());
        let app = match option_env!("SHARED_KV_ORDER") {
            Some("shared_first") => app.shared_kv(SESSIONS).sessions(Sessions::kv(SESSIONS)),
            Some("sessions_first") => app.sessions(Sessions::kv(SESSIONS)).shared_kv(SESSIONS),
            _ => app.sessions(Sessions::kv(SESSIONS)).shared_kv(NOTICES),
        };
        // The login page, written with a trailing / on purpose: the page and its form are at /login (tests/shared-kv.cjs, part 7)
        app.guest_redirect("/login/")
            .page(Page::at("/login", pages::login::load).until_deploy())
            .form(Form::at("/login", gate::login))
            // The same form at a path where no page answers: the page it shows again (422) is the login page, shown at
            // /session, and the login link its Island gets depends on where the form was sent from (part 7)
            .form(Form::at("/session", gate::login))
            .page(Page::at("/kv/{kind}/{key}", pages::kv::load).cache(Cache::Ttl(300)))
            .page(Page::at("/html/{key}", pages::kv::load_html).cache(Cache::Ttl(300)))
            .page(Page::at("/undeclared", pages::kv::load_undeclared).cache(Cache::Ttl(300)))
            .page(Page::at("/island", pages::kv::load_island).until_deploy())
            .page(Page::at("/form-done", pages::kv::load_done).until_deploy())
            .form(Form::at("/form/probe", gate::form))
            .api(Api::post("/api/probe", gate::api))
            .api(Api::post("/api/purge", gate::purge))
            .cron(gate::cron)
    }
}

mod worker_entry {
    use worker::*;

    use crate::manifest;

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

    /// The scheduled job: writes the shared-data KV (gate::cron).
    #[event(scheduled)]
    async fn scheduled(_event: ScheduledEvent, env: Env, ctx: ScheduleContext) {
        if let Err(e) = hermet::scheduled(hermet::cached_app!(manifest::app), env, ctx).await {
            console_error!("scheduled: {e}");
        }
    }
}
