//! A test site, not a sample (Issue #251): what each state of `Worker::websockets` puts into the built Worker.
//!
//! The code is one, with `hermet::websocket_classes!()` written once. `cloudflare.rs` has four modes, one per state
//! (on, stopped with the data kept, data deleted, nothing said), and `tests/modes.py` builds each: the first two
//! Workers export Hermet's two classes, the other two export none and are the size of a site without WebSocket routes.

mod gate {
    use hermet::{GetDeps, Query, Reject, Session};

    /// `GET /classes` → whether this build has Hermet's two classes in the site's code.
    pub async fn classes(_deps: GetDeps, _session: Option<Session>, _query: Query) -> Result<&'static str, Reject> {
        Ok(if cfg!(hermet_websocket_classes) { "exported" } else { "none" })
    }
}

mod manifest {
    use hermet::{Api, App};

    use crate::gate;

    pub fn app() -> App {
        App::new(hermet::generated!()).api(Api::get("/classes", gate::classes))
    }
}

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

    // Hermet's two classes for WebSocket routes, in the modes whose state has the Worker export them
    hermet::websocket_classes!();
}
