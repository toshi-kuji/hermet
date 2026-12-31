// Cloudflare configuration of the knowledge base: the Worker, its D1 database, the session KV and the posting limit.
// The Gate and Shared Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

// Binding names
/// The site's one database: the published articles and each user's posts are tables in it. Pages read it (only SELECT);
/// forms, the API and the download read and write it
pub const DB: D1 = D1::binding("DB");
pub const SESSIONS: Kv = Kv::binding("SESSIONS");

pub const POST_BRAKE: RateLimit = RateLimit::binding("POST_BRAKE");

pub fn site() -> Site {
    Site::new(default).mode("local-checks", local_checks)
}

/// What every mode's Worker shares.
fn worker(name: impl Into<String>) -> Worker {
    Worker::new(name)
        .compatibility_date("2026-11-13")
        .preview_urls(false)
        .env(
            POST_BRAKE,
            bindings::rate_limit().namespace("1005").simple(30, 60),
        )
}

pub const LOGIN_BRAKE: RateLimit = RateLimit::binding("LOGIN_BRAKE");
pub const SEARCH_BRAKE: RateLimit = RateLimit::binding("SEARCH_BRAKE");

fn with_limits(worker: Worker) -> Worker {
    worker
        .env(
            LOGIN_BRAKE,
            bindings::rate_limit().namespace("1009").simple(30, 60),
        )
        .env(
            SEARCH_BRAKE,
            bindings::rate_limit().namespace("1010").simple(60, 60),
        )
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        with_limits(worker("hermet-knowledge-base"))
            // The database was made when the sample had two; it kept its name
            .env(
                DB,
                bindings::d1()
                    .id("8f7a26c4-6a7c-4452-808e-2bad161be76c")
                    .name("hermet-kb-articles"),
            )
            .env(
                SESSIONS,
                bindings::kv().id("81003d5b091c4d9d80fdc018310b58c0"),
            )
            // Every minute: the purge queue (purges an approval could not do at once)
            .triggers([triggers::scheduled("* * * * *")]),
    ))
}

/// For checks only (`hermet build --mode local-checks`): built with the local-checks feature, which adds the check route
/// that always answers 500. The IDs are names for a local simulation, not real storage: this mode is not deployed.
fn local_checks(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .build(Build::worker_build().release().features(["local-checks"]))
        .worker(
            with_limits(worker("hermet-knowledge-base-local-checks"))
                .env(DB, bindings::d1().id("local-checks-db").name("hermet-kb"))
                .env(SESSIONS, bindings::kv().id("local-checks-sessions")),
        ))
}
