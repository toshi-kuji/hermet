// Cloudflare configuration of this test site (Hermet reads it from this file only). Only for local and CI checks; never deployed:
// the namespace IDs name nothing on Cloudflare (hermet dev keeps each binding in local storage).
use hermet_config::*;

/// The shared-data KV (App::shared_kv)
pub const NOTICES: Kv = Kv::binding("NOTICES");
/// The session KV (App::sessions)
pub const SESSIONS: Kv = Kv::binding("SESSIONS");
/// A KV in the configuration that the manifest does not declare as shared data
pub const OTHER: Kv = Kv::binding("OTHER");

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        Worker::new("hermet-shared-kv-checks")
            .compatibility_date("2026-11-13")
            .env(NOTICES, bindings::kv().id("shared-kv-checks-notices"))
            .env(SESSIONS, bindings::kv().id("shared-kv-checks-sessions"))
            .env(OTHER, bindings::kv().id("shared-kv-checks-other"))
            // The test runs the scheduled job by hand (hermet dev cron)
            .triggers([triggers::scheduled("0 0 1 1 *")]),
    ))
}
