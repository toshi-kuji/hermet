// EXPERIMENT (#302): the configuration of the site that tries the language types. Not deployed.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().build(Build::prerender()).worker(Worker::new("hermet-locales-spike").compatibility_date("2026-11-13")))
}
