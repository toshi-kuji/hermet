// Cloudflare configuration of this sample (Hermet reads it from this file only). Used locally and in CI; not deployed.
// A static generation site (Build::prerender()), and there is no storage.
// The Gate and Shared Renderer cache settings, `main`, and the public directory are not written here: Hermet adds them.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    // public_origin(): the generated page names its canonical URL, and static generation writes sitemap.xml
    // (tests/prerender.cjs asks for both). The host is a name for this check; the sample is not deployed
    Ok(Config::new()
        .build(Build::prerender())
        .public_origin("https://prerender-worker.example")
        .worker(Worker::new("hermet-prerender-worker").compatibility_date("2026-11-13")))
}
