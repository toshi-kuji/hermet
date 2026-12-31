// Cloudflare configuration of this test site (Hermet reads it from this file only): one Worker per mode, and each mode
// says another state of the WebSocket routes. The code is the same in all five; tests/modes.mjs builds each and looks at
// what the build says and what the built Worker exports. With the routes in the code, the modes "deleted", "unsaid"
// and "record" do not build: the test builds them without the routes too.
use hermet_config::*;

/// The sessions of the members' route (tests/members.mjs). Only Hermet reads and writes it
pub const SESSIONS: Kv = Kv::binding("SESSIONS");
/// The brake of the routes under /limited/: 3 a minute
pub const BRAKE: RateLimit = RateLimit::binding("BRAKE");
/// Where the exact limits of the routes under /limited/exact/ are counted
pub const DB: D1 = D1::binding("DB");

pub fn site() -> Site {
    Site::new(default)
        .mode("stopped", stopped)
        .mode("deleted", deleted)
        .mode("unsaid", unsaid)
        .mode("record", record)
}

fn worker(name: &str) -> Worker {
    // The storage exists only locally: this site is never deployed
    Worker::new(name)
        .compatibility_date("2026-11-13")
        .env(SESSIONS, bindings::kv().id("local-sessions"))
        .env(
            BRAKE,
            bindings::rate_limit().namespace("1004").simple(3, 60),
        )
        .env(
            DB,
            bindings::d1()
                .id("websocket-checks-db")
                .name("hermet-websocket-checks"),
        )
}

/// The routes are on: the Worker exports Hermet's two classes
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(worker("hermet-websocket-checks").websockets(WebSockets::Enabled)))
}

/// The routes are stopped and their data stays: the Worker still exports the two classes and keeps its bindings to
/// them, so that the end of a session still closes the connections a room holds
fn stopped(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .worker(worker("hermet-websocket-checks-stopped").websockets(WebSockets::DisabledKeepData)))
}

/// The data is deleted at the next deploy: the Worker exports neither class
fn deleted(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .worker(worker("hermet-websocket-checks-deleted").websockets(WebSockets::DeleteData)))
}

/// A mode that says nothing of WebSocket routes: the Worker is the one of a site without them
fn unsaid(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(worker("hermet-websocket-checks-unsaid")))
}

/// A mode without WebSocket routes that has the record of each user's revocations: the Worker exports the record's
/// class alone (tests/record.mjs)
fn record(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        worker("hermet-websocket-checks-record").revocation_record(RevocationRecord::Enabled),
    ))
}
