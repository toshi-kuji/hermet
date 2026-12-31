// Cloudflare configuration of the Hermet website (there is no wrangler.toml).
// A static generation site (Build::prerender()): every page becomes finished HTML at build time, and there is no storage.
// Production is mode default: the Worker hermet-website, which serves https://hermet.build . The domain is assigned to the
// Worker in the Cloudflare dashboard, not here (website/README.md).
// The Gate and Shared Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    // web_analytics(): the pages' CSP lets the script of Cloudflare Web Analytics load (Cloudflare adds it on hermet.build)
    // public_origin(): every page names its canonical URL (rel="canonical"), and static generation writes sitemap.xml
    Ok(Config::new()
        .build(Build::prerender())
        .web_analytics()
        .public_origin("https://hermet.build")
        .worker(Worker::new("hermet-website").compatibility_date("2026-11-13")))
}
