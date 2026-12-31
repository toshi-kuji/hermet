// The statute reader's Cloudflare configuration (there is no wrangler.toml).
// The Gate and Shared Renderer cache settings, `main`, and the public directory are not written here: Hermet adds them.
use hermet_config::*;

// Binding names
/// The site's one database: the statutes, and each user's favorites and subscription records are tables in it.
/// Pages read it (only SELECT); forms, APIs, Islands and webhooks read and write it
pub const DB: D1 = D1::binding("DB");
pub const AUDIO: R2 = R2::binding("AUDIO");
pub const SESSIONS: Kv = Kv::binding("SESSIONS");

pub const LOGIN_BRAKE: RateLimit = RateLimit::binding("LOGIN_BRAKE");
pub const FAVORITES_BRAKE: RateLimit = RateLimit::binding("FAVORITES_BRAKE");

pub fn site() -> Site {
    Site::new(default).mode("local-checks", local_checks)
}

/// What every mode's Worker shares.
fn worker(name: impl Into<String>) -> Worker {
    Worker::new(name)
        .compatibility_date("2026-11-13")
        .preview_urls(false)
        .env(
            LOGIN_BRAKE,
            bindings::rate_limit().namespace("1007").simple(30, 60),
        )
        .env(
            FAVORITES_BRAKE,
            bindings::rate_limit().namespace("1008").simple(60, 60),
        )
}

/// Production.
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        worker("hermet-law")
            // The database was made when the sample had two (statutes, users' data); it kept its name
            .env(
                DB,
                bindings::d1()
                    .id("24421337-e0bf-4f87-bb62-b48f95bc6446")
                    .name("hermet-law-data"),
            )
            .env(AUDIO, bindings::r2().name("hermet-law-audio"))
            .env(
                SESSIONS,
                bindings::kv().id("cadc6a0fc3fc44b49324929595bc923d"),
            ),
    ))
}

/// For the local tests only (`hermet dev --mode local-checks`): built with the local-checks feature, on storage that exists only locally.
/// The IDs are names for the local simulation, not real storage.
fn local_checks(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .build(Build::worker_build().release().features(["local-checks"]))
        .worker(
            worker("hermet-law-local-checks")
                .env(
                    DB,
                    bindings::d1().id("local-checks-db").name("hermet-law-data"),
                )
                .env(AUDIO, bindings::r2().name("hermet-law-audio-local-checks"))
                .env(SESSIONS, bindings::kv().id("local-checks-sessions")),
        ))
}
