// Cloudflare configuration of this site: the Worker's name, and nothing to connect to (the form stores nothing).
// The Gate and Shared Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(Worker::new("hermet-min-form").compatibility_date("2026-11-13")))
}
