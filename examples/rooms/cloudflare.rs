// Cloudflare configuration of this site (there is no wrangler.toml): the WebSocket routes are on.
// The two Durable Object classes the routes run on are Hermet's: this line declares them and their bindings, and
// `hermet::websocket_classes!(…)` in src/lib.rs writes them. The Gate and Shared Renderer cache settings, `main` and the
// public directory are not written here either: Hermet adds them.
use hermet_config::*;

pub const BELL_BRAKE: RateLimit = RateLimit::binding("BELL_BRAKE");
pub const CONNECT_BRAKE: RateLimit = RateLimit::binding("CONNECT_BRAKE");

pub fn site() -> Site {
    Site::new(default)
}

/// Nothing here is read from the environment, and nothing has to be created at Cloudflare first: the first deploy
/// creates the two classes.
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        Worker::new("hermet-rooms")
            .compatibility_date("2026-11-13")
            .env(
                BELL_BRAKE,
                bindings::rate_limit().namespace("1011").simple(30, 60),
            )
            .env(
                CONNECT_BRAKE,
                bindings::rate_limit().namespace("1012").simple(30, 60),
            )
            // The state of the site's WebSocket routes. To stop them and keep what the rooms stored:
            // WebSockets::DisabledKeepData
            .websockets(WebSockets::Enabled),
    ))
}
