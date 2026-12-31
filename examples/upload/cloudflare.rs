// Cloudflare configuration of this sample (there is no wrangler.toml). The bucket and the database name nothing on
// Cloudflare: the sample runs on hermet dev alone.
use hermet_config::*;

/// The files. Nothing here is public: the site's own API shows them (src/photos.rs)
pub const PHOTOS: R2 = R2::binding("PHOTOS");
/// What is said of each photo (db/migrations/DB)
pub const DB: D1 = D1::binding("DB");
/// Ten uploads a minute for one client
pub const BRAKE: RateLimit = RateLimit::binding("BRAKE");

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        Worker::new("hermet-upload")
            .compatibility_date("2026-11-13")
            .env(PHOTOS, bindings::r2().name("hermet-upload-photos"))
            .env(DB, bindings::d1().id("upload-local").name("hermet-upload"))
            .env(
                BRAKE,
                bindings::rate_limit().namespace("1610").simple(10, 60),
            ),
    ))
}
