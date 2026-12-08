// Cloudflare configuration of this test site (Hermet reads it from this file only): one Worker, nothing to connect to.
// tests/local.cjs runs it on hermet dev; tests/deploys.cjs deploys it several times to the account of the token it is
// given, to see what each deploy does to the cache.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(Worker::new("hermet-keep-checks").compatibility_date("2026-11-13")))
}
