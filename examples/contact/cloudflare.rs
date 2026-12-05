// Cloudflare configuration of this site (there is no wrangler.toml): the binding that sends email, the database that
// holds the count of emails, and the two addresses.
// The Gate and Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

/// Sends the notification (Cloudflare Email Service). Restricted to the owner's address in every mode: whatever the
/// site's code does, this binding sends nowhere else.
pub const MAIL: Email = Email::binding("MAIL");
/// The count of emails sent per recipient and hour (db/migrations/LIMITS)
pub const LIMITS: D1 = D1::binding("LIMITS");

pub fn site() -> Site {
    Site::new(default).mode("local", local)
}

fn worker(name: &str, from: &str, to: &str, limits: bindings::D1Binding) -> Worker {
    Worker::new(name)
        .compatibility_date("2026-11-13")
        .env(MAIL, bindings::send_email().destination_address(to).allowed_sender_addresses([from]))
        .env(LIMITS, limits)
        // The handler reads the two addresses from here (src/contact.rs)
        .env("MAIL_FROM", bindings::text(from))
        .env("MAIL_TO", bindings::text(to))
}

/// The deployed site. The addresses and the database are the owner's, read from the environment:
/// - CONTACT_FROM: the sender, an address on a domain of the account (onboarded for Email Sending)
/// - CONTACT_TO: the owner's inbox, a verified destination address of the account
/// - CONTACT_LIMITS_ID: the ID of the D1 database
fn default(ctx: &Ctx) -> Result<Config, ConfigError> {
    let (from, to) = (ctx.require_env("CONTACT_FROM")?, ctx.require_env("CONTACT_TO")?);
    Ok(Config::new().worker(worker("hermet-contact", &from, &to, bindings::d1().id(ctx.require_env("CONTACT_LIMITS_ID")?).name("hermet-contact-limits"))))
}

/// For `hermet dev --mode local` and the local test: addresses that exist nowhere, and storage that exists only
/// locally. Nothing is sent (hermet dev keeps each message as a file). Never deployed.
fn local(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(worker("hermet-contact-local", "contact@example.com", "owner@example.com", bindings::d1().id("local-limits").name("hermet-contact-limits"))))
}
