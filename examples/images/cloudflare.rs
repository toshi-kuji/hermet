// Cloudflare configuration of this sample (there is no wrangler.toml). The bucket names nothing on Cloudflare: the sample
// runs on hermet dev alone.
use hermet_config::*;

/// Resizes the images (Cloudflare Images)
pub const IMAGES: Images = Images::binding("IMAGES");
/// The photos as they were sent. Nothing here is public
pub const PHOTOS: R2 = R2::binding("PHOTOS");
/// Ten uploads a minute for one client
pub const BRAKE: RateLimit = RateLimit::binding("BRAKE");

pub fn site() -> Site {
    Site::new(default)
}

fn default(ctx: &Ctx) -> Result<Config, ConfigError> {
    let config = Config::new().build(Build::prerender()).worker(
        Worker::new("hermet-images")
            .compatibility_date("2026-11-13")
            .env(IMAGES, bindings::images())
            .env(PHOTOS, bindings::r2().name("hermet-images-photos"))
            // The site's public files: the originals of the pictures in assets/
            .env("ASSETS", bindings::assets())
            .env(
                BRAKE,
                bindings::rate_limit().namespace("1708").simple(10, 60),
            ),
    );
    // tests/local.mjs also serves the sample at /blog/
    Ok(match ctx.require_env("IMAGES_BASE_PATH") {
        Ok(path) => config.base_path(path),
        Err(_) => config,
    })
}
