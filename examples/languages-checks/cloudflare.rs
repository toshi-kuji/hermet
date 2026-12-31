// Cloudflare configuration of this test site (Hermet reads it from this file only). Used locally and in CI; never deployed.
// The Gate and Shared Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

/// The texts of the notes, which the pages read and the form and the queue's consumer write
pub const NOTES: Kv = Kv::binding("NOTES");
/// Receives a translation, writes it, and purges the pages it changes
pub const TRANSLATED: Consumer = Consumer::named("TRANSLATED");
/// The login flows: the codes (hermet dev keeps each email as a file), the requests and the counts (db/migrations/DB),
/// and the sessions
pub const MAIL: Email = Email::binding("MAIL");
pub const DB: D1 = D1::binding("DB");
pub const SESSIONS: Kv = Kv::binding("SESSIONS");

pub fn site() -> Site {
    Site::new(default)
}

/// The KV, the queue, the database and the sender exist only locally, and the login key is written here because it
/// protects nothing. The public origin is for the canonical URLs and the `hreflang` links; nothing is served there
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .public_origin("https://languages-checks.example")
        .worker(
            Worker::new("hermet-languages-checks")
                .compatibility_date("2026-11-13")
                .env(NOTES, bindings::kv().id("languages-checks-notes"))
                .env(
                    MAIL,
                    bindings::send_email().allowed_sender_addresses(["login@example.com"]),
                )
                .env(
                    DB,
                    bindings::d1()
                        .id("languages-checks-db")
                        .name("hermet-languages-checks"),
                )
                .env(SESSIONS, bindings::kv().id("languages-checks-sessions"))
                .env("LOGIN_FROM", bindings::text("login@example.com"))
                .env("LOGIN_KEY", bindings::text("local only: not a secret"))
                .triggers([triggers::queue(TRANSLATED).name("hermet-languages-checks-translated")]),
        ))
}
