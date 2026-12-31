// Cloudflare configuration of this sample (Hermet reads it from this file only). Used locally and in CI; not deployed.
// A static generation site (Build::prerender()) whose pages come from the Markdown in content/, and there is no storage.
// The Gate and Shared Renderer cache settings, `main`, and the public directory are not written here: Hermet adds them.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    // public_origin(): every page names its canonical URL, and static generation writes sitemap.xml with the pages of
    // the folder (tests/markdown.cjs asks for both). The host is a name for this check; the sample is not deployed
    Ok(Config::new()
        .build(Build::prerender())
        .public_origin("https://markdown.example")
        .worker(Worker::new("hermet-markdown").compatibility_date("2026-11-13")))
}
