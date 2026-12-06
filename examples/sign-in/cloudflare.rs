// Cloudflare configuration of this site (there is no wrangler.toml): the binding that sends the codes, the database of
// the members and the sign-in requests, the session store, the brake at the forms' entrance, and the sender's address.
// The Gate and Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

/// Sends the codes (Cloudflare Email Service). It may send to any address, since a member can have any address, and
/// only from the site's own sender. Sending to any address needs the Workers Paid plan (Email Sending)
pub const MAIL: Email = Email::binding("MAIL");
/// The members, the sign-in requests and the counts (db/migrations/DB)
pub const DB: D1 = D1::binding("DB");
/// The sessions. Only Hermet reads and writes it
pub const SESSIONS: Kv = Kv::binding("SESSIONS");
/// The brake at the entrance of the two forms (Rate Limiting): slows down a client that floods them, before the body
/// is read and before D1 is asked. The numbers that must hold are counted in D1 by the sign-in flow
pub const BRAKE: RateLimit = RateLimit::binding("BRAKE");

pub fn site() -> Site {
    Site::new(default).mode("local", local)
}

fn worker(name: &str, from: &str, db: bindings::D1Binding, sessions: bindings::KvBinding) -> Worker {
    Worker::new(name)
        .compatibility_date("2026-11-13")
        .env(MAIL, bindings::send_email().allowed_sender_addresses([from]))
        .env(DB, db)
        .env(SESSIONS, sessions)
        // 30 a minute for one client. The namespace is a number of the site's choosing, unique in the Cloudflare account
        .env(BRAKE, bindings::rate_limit().namespace("1002").simple(30, 60))
        // The sign-in flow reads the sender from here (src/manifest.rs)
        .env("SIGN_IN_FROM", bindings::text(from))
}

/// The deployed site. The sender and the storage are the owner's, read from the environment:
/// - SIGN_IN_FROM: the sender, an address on a domain of the account (onboarded for Email Sending)
/// - SIGN_IN_DB_ID: the ID of the D1 database
/// - SIGN_IN_SESSIONS_ID: the ID of the KV namespace of the sessions
///
/// The secret SIGN_IN_KEY is not here: `hermet secret put SIGN_IN_KEY` after the first deploy.
fn default(ctx: &Ctx) -> Result<Config, ConfigError> {
    let from = ctx.require_env("SIGN_IN_FROM")?;
    Ok(Config::new().worker(worker(
        "hermet-sign-in",
        &from,
        bindings::d1().id(ctx.require_env("SIGN_IN_DB_ID")?).name("hermet-sign-in"),
        bindings::kv().id(ctx.require_env("SIGN_IN_SESSIONS_ID")?),
    )))
}

/// For `hermet dev --mode local` and the local test: a sender that exists nowhere, storage that exists only locally,
/// and a key that is written here because it protects nothing (a deployed site keeps it as a secret). Nothing is sent
/// (hermet dev keeps each message as a file). Never deployed.
fn local(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        worker("hermet-sign-in-local", "signin@example.com", bindings::d1().id("local-db").name("hermet-sign-in"), bindings::kv().id("local-sessions"))
            .env("SIGN_IN_KEY", bindings::text("local only: not a secret")),
    ))
}
