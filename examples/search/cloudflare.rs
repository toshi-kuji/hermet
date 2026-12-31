// Cloudflare configuration of this test site (Hermet reads it from this file only). Only for checks, locally and in CI.
// Every page is generated at build time by the package in render/ (Build::prerender()). The site has a Service Worker
// for the whole site, so the generated pages, the search box's JS and the search index open offline.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .build(Build::prerender())
        .service_worker(ServiceWorker::scope("/"))
        .worker(Worker::new("hermet-search").compatibility_date("2026-11-13")))
}
