// Cloudflare configuration of this test site (there is no wrangler.toml). Only for local and CI checks; never deployed.
// No storage. The public directory (the Client Islands' JS and the modules) is not written here: Hermet adds it.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(Worker::new("hermet-client-loading").compatibility_date("2026-11-13")))
}
