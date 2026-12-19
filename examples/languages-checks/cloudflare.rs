// Cloudflare configuration of this test site (Hermet reads it from this file only). Used locally and in CI; never deployed.
// The Gate and Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

/// The texts of the notes, which the pages read and the form and the queue's consumer write
pub const NOTES: Kv = Kv::binding("NOTES");
/// Receives a translation, writes it, and purges the pages it changes
pub const TRANSLATED: Consumer = Consumer::named("TRANSLATED");

pub fn site() -> Site {
    Site::new(default)
}

/// The KV and the queue exist only locally
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        Worker::new("hermet-languages-checks")
            .compatibility_date("2026-11-13")
            .env(NOTES, bindings::kv().id("languages-checks-notes"))
            .triggers([triggers::queue(TRANSLATED).name("hermet-languages-checks-translated")]),
    ))
}
