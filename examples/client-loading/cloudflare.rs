// Cloudflare configuration of this test site (Hermet reads it from this file only). Only for local and CI checks; never deployed.
// Two of its pages are generated at build time (Build::prerender()); the others are rendered on request.
// No storage. The public directory (the Client Islands' JS and the modules) is not written here: Hermet adds it.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .build(Build::prerender())
        .worker(Worker::new("hermet-client-loading").compatibility_date("2026-11-13")))
}
