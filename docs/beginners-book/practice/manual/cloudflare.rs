// Cloudflare configuration of the manual. Every page is written at build time, and the Service Worker keeps the pages
// and the files they need in the browser, so that they open offline.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .worker(Worker::new("hidamari-manual").compatibility_date("2026-11-13"))
        .build(Build::prerender()).service_worker(ServiceWorker::scope("/")))
}
