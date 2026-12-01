// Cloudflare configuration of this sample (there is no wrangler.toml). Used locally and in CI; not deployed.
// A static generation site (Build::prerender()), and there is no storage.
// The Gate and Renderer cache settings, `main`, and the public directory are not written here: Hermet adds them.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().build(Build::prerender()).worker(Worker::new("hermet-prerender-worker").compatibility_date("2026-11-13")))
}
