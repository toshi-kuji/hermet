// Cloudflare configuration of this sample (there is no wrangler.toml). The names stand for nothing at Cloudflare: the
// sample runs on hermet dev alone. Which addresses bring email to the Worker is not written here: that is set at
// Cloudflare, in the routing rules of Email Routing.
use hermet_config::*;

/// The messages as they arrived. Nothing here is public
pub const MAIL: R2 = R2::binding("MAIL");
/// One row for each message (db/migrations/DB)
pub const DB: D1 = D1::binding("DB");
/// Hands a stored message to the consumer
pub const ARRIVED: Queue = Queue::binding("ARRIVED");
/// Receives what ARRIVED sends
pub const READ: Consumer = Consumer::named("READ");
/// Ten messages a minute from one address
pub const BRAKE: RateLimit = RateLimit::binding("BRAKE");

const QUEUE: &str = "hermet-inbox-arrived";

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        Worker::new("hermet-inbox")
            .compatibility_date("2026-11-13")
            .env(MAIL, bindings::r2().name("hermet-inbox-mail"))
            .env(DB, bindings::d1().id("inbox-local").name("hermet-inbox"))
            .env(ARRIVED, bindings::queue().name(QUEUE))
            .env(
                BRAKE,
                bindings::rate_limit().namespace("1608").simple(10, 60),
            )
            .triggers([triggers::queue(READ).name(QUEUE).max_retries(2)]),
    ))
}
