// Cloudflare configuration of the Hermet website (there is no wrangler.toml).
// A static generation site (Build::prerender()): every page becomes finished HTML at build time, and there is no storage.
// Production is mode default: the Worker hermet-website, which serves https://hermet.build . The domain is assigned to the
// Worker in the Cloudflare dashboard, not here (website/README.md).
// The Gate and Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().compatibility_date("2026-11-13").build(Build::prerender()).worker(Worker::new("hermet-website")))
}
