// Cloudflare configuration of this test site (Hermet reads it from this file only). Only for local and CI checks; never deployed.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .worker(Worker::new("hermet-prerender-refusals").compatibility_date("2026-11-13")))
}
