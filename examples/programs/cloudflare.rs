// Cloudflare configuration of this sample (there is no wrangler.toml). The database and the namespace name nothing on
// Cloudflare: the sample runs on hermet dev alone.
use hermet_config::*;

/// The customers' keys (as hashes) and the jobs they sent (db/migrations/DB)
pub const DB: D1 = D1::binding("DB");
/// Three calls a minute for one client
pub const BRAKE: RateLimit = RateLimit::binding("BRAKE");

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        Worker::new("hermet-programs")
            .compatibility_date("2026-11-13")
            .env(
                DB,
                bindings::d1().id("programs-local").name("hermet-programs"),
            )
            .env(
                BRAKE,
                bindings::rate_limit().namespace("1609").simple(3, 60),
            ),
    ))
}
