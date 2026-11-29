// The statute reader's Cloudflare configuration (there is no wrangler.toml).
// The Gate and Renderer cache settings, `main`, and the public directory are not written here: Hermet adds them.
use hermet_config::*;

// Binding names
/// The site's one database: the statutes, and each user's favorites and subscription records are tables in it.
/// Pages read it (only SELECT); forms, APIs, Islands and webhooks read and write it
pub const DB: D1 = D1::binding("DB");
pub const AUDIO: R2 = R2::binding("AUDIO");
pub const SESSIONS: Kv = Kv::binding("SESSIONS");

pub fn site() -> Site {
    Site::new(default).mode("local-checks", local_checks)
}

fn base() -> Config {
    Config::new().compatibility_date("2026-11-13")
}

/// Production.
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(base().worker(
        Worker::new("hermet-law")
            // The database was made when the sample had two (statutes, users' data); it kept its name
            .d1(DB, D1Db::id("24421337-e0bf-4f87-bb62-b48f95bc6446").name("hermet-law-data"))
            .r2(AUDIO, R2Bucket::name("hermet-law-audio"))
            .kv(SESSIONS, KvNs::id("cadc6a0fc3fc44b49324929595bc923d")),
    ))
}

/// For the local tests only (`hermet build --mode local-checks`, then wrangler dev with the file it writes): built with the local-checks feature, on storage that exists only locally.
/// The IDs are names for the local simulation, not real storage.
fn local_checks(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(base().build(Build::worker_build().release().features(["local-checks"])).worker(
        Worker::new("hermet-law-local-checks")
            .d1(DB, D1Db::id("local-checks-db").name("hermet-law-data"))
            .r2(AUDIO, R2Bucket::name("hermet-law-audio-local-checks"))
            .kv(SESSIONS, KvNs::id("local-checks-sessions")),
    ))
}
