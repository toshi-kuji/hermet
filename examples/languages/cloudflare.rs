// Cloudflare configuration of this sample (Hermet reads it from this file only). Used locally and in CI; not deployed.
// The Gate and Shared Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default).mode("local-checks", local_checks)
}

fn worker(name: &str) -> Worker {
    Worker::new(name).compatibility_date("2026-11-13")
}

/// The site: static generation writes the pages generated at build time in each of their languages, and the
/// languages each post was written in, which the Worker reads to redirect a path without a language
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    // public_origin(): each generated page names its canonical URL, and static generation writes sitemap.xml. The host
    // is a name for the checks; the sample is not deployed
    Ok(Config::new()
        .build(Build::prerender())
        .public_origin("https://languages.example")
        .worker(worker("hermet-languages")))
}

/// For checks only (`hermet build --mode local-checks`): the same site with the routes for checks (feature
/// local-checks), which the default build does not have: an API, a webhook and a WebSocket route, which answer at the
/// same URLs as on a site without languages. No page is generated in this mode
fn local_checks(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .build(Build::worker_build().release().features(["local-checks"]))
        .worker(worker("hermet-languages-local-checks").websockets(WebSockets::Enabled)))
}
