// Cloudflare configuration of this test site (Hermet reads it from this file only). Only for checks: locally, in CI, and deployed to check it on Cloudflare.
// Three of its pages are generated at build time (Build::prerender()); /now is rendered on request.
// The site has a Service Worker for the whole site: the generated pages open offline. tests/offline.mjs rewrites the
// service_worker(…) call below (another scope, then ServiceWorker::removed()) and puts it back.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .build(Build::prerender())
        .service_worker(ServiceWorker::scope("/"))
        .worker(Worker::new("hermet-offline").compatibility_date("2026-11-13")))
}
