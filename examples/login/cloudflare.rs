// Cloudflare configuration of this site (there is no wrangler.toml): the binding that sends the codes, the database of
// the members and the login requests, the session store, the brake at the forms' entrance, and the sender's address.
// The Gate and Shared Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

/// Sends the codes (Cloudflare Email Service). It may send to any address, since a member can have any address, and
/// only from the site's own sender. Sending to any address needs the Workers Paid plan (Email Sending)
pub const MAIL: Email = Email::binding("MAIL");
/// The members, the login requests and the counts (db/migrations/DB)
pub const DB: D1 = D1::binding("DB");
/// The sessions. Only Hermet reads and writes it
pub const SESSIONS: Kv = Kv::binding("SESSIONS");
/// The brake at the entrance of the two forms (Rate Limiting): slows down a client that floods them, before the body
/// is read and before D1 is asked. The numbers that must hold are counted in D1 by the login flow
pub const BRAKE: RateLimit = RateLimit::binding("BRAKE");

pub fn site() -> Site {
    Site::new(default).mode("local", local)
}

fn worker(
    name: &str,
    from: &str,
    db: bindings::D1Binding,
    sessions: bindings::KvBinding,
) -> Worker {
    Worker::new(name)
        .compatibility_date("2026-11-13")
        .preview_urls(false)
        .env(
            MAIL,
            bindings::send_email().allowed_sender_addresses([from]),
        )
        .env(DB, db)
        .env(SESSIONS, sessions)
        // 30 a minute for one client. The namespace is a number of the site's choosing, unique in the Cloudflare account
        .env(
            BRAKE,
            bindings::rate_limit().namespace("1002").simple(30, 60),
        )
        // The login flow reads the sender from here (src/manifest.rs)
        .env("LOGIN_FROM", bindings::text(from))
        // Every hour: Hermet removes the login requests that are over (src/lib.rs, `hermet::scheduled`). The first form
        // removes them as well when a code is asked for; this bounds how long an address stays when no one asks
        .triggers([triggers::scheduled("7 * * * *")])
}

/// The deployed site. The sender and the storage are the owner's, read from the environment:
/// - LOGIN_FROM: the sender, an address on a domain of the account (onboarded for Email Sending)
/// - LOGIN_DB_ID: the ID of the D1 database
/// - LOGIN_SESSIONS_ID: the ID of the KV namespace of the sessions
///
/// The secret LOGIN_KEY is not here: `hermet secret put LOGIN_KEY` after the first deploy.
fn default(ctx: &Ctx) -> Result<Config, ConfigError> {
    let from = ctx.require_env("LOGIN_FROM")?;
    Ok(Config::new().worker(worker(
        "hermet-login",
        &from,
        bindings::d1()
            .id(ctx.require_env("LOGIN_DB_ID")?)
            .name("hermet-login"),
        bindings::kv().id(ctx.require_env("LOGIN_SESSIONS_ID")?),
    )))
}

/// For `hermet dev --mode local` and the local test: a sender that exists nowhere, storage that exists only locally,
/// and a key that is written here because it protects nothing (a deployed site keeps it as a secret). Nothing is sent
/// (hermet dev keeps each message as a file). Never deployed.
fn local(ctx: &Ctx) -> Result<Config, ConfigError> {
    let config = Config::new().worker(
        worker(
            "hermet-login-local",
            "login@example.com",
            bindings::d1().id("local-db").name("hermet-login"),
            bindings::kv().id("local-sessions"),
        )
        .env("LOGIN_KEY", bindings::text("local only: not a secret")),
    );
    // tests/local.mjs logs in at /blog/ too (Issue #625)
    Ok(match ctx.require_env("LOGIN_BASE_PATH") {
        Ok(path) => config.base_path(path),
        Err(_) => config,
    })
}
