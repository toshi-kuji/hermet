// Cloudflare configuration of this site (there is no wrangler.toml): the Durable Object class that keeps the number,
// and the binding the site's handlers call it through.
// The Gate and Shared Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

/// The binding the form's handler and the page's Server Island reach the counter through
pub const COUNTER: DurableObject = DurableObject::binding("COUNTER");

pub fn site() -> Site {
    Site::new(default)
}

/// Nothing here is read from the environment, and nothing has to be created at Cloudflare first: the first deploy
/// that declares the class creates it.
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        Worker::new("hermet-counter")
            .compatibility_date("2026-11-13")
            // The binding names the class by the name the Worker exports it under
            .env(COUNTER, bindings::durable_object().export_name("Counter"))
            // The class of src/counter.rs, with where its objects keep their data
            .exports([exports::durable_object("Counter").storage("sqlite")]),
    ))
}
