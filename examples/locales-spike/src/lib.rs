//! EXPERIMENT (#302, #316, #317): what a site with languages writes. It exists to try the public API in a real site:
//! the languages as a type, the context types with the language, the URLs made from the type.

pub mod lang;
pub mod manifest;
pub mod pages;

mod worker_entry {
    use worker::*;

    use crate::manifest;

    #[event(fetch)]
    async fn gate(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::gate(hermet::cached_app!(manifest::app), req, env, ctx).await
    }

    #[event(fetch, entrypoint = "Renderer")]
    async fn renderer(req: Request, env: Env, ctx: Context) -> Result<Response> {
        hermet::renderer(hermet::cached_app!(manifest::app), req, env, ctx).await
    }
}
pub mod cases;
