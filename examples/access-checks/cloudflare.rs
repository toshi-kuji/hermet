// Cloudflare configuration of this test site (Hermet reads it from this file only). Only for local and CI checks; never deployed:
// the namespace IDs name nothing on Cloudflare (hermet dev keeps each binding in local storage).
use hermet_config::*;

/// The session KV (App::sessions): the site has members of its own beside the people of Access
pub const SESSIONS: Kv = Kv::binding("SESSIONS");
/// Three calls a minute, for the count per person
pub const BRAKE: RateLimit = RateLimit::binding("BRAKE");

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        Worker::new("hermet-access-checks")
            .compatibility_date("2026-11-13")
            .env(SESSIONS, bindings::kv().id("access-checks-sessions"))
            .env(
                BRAKE,
                bindings::rate_limit().namespace("1360").simple(3, 60),
            ),
    ))
}
