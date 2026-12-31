// Cloudflare configuration of the status demo (there is no wrangler.toml).
// The Gate and Shared Renderer cache settings, `main`, and the public directory are not written here: Hermet adds them.
use hermet_config::*;

/// Shared data that must change at once: the last 10 snapshots of the services' states (and the purge queue)
pub const STATUS_DB: D1 = D1::binding("STATUS_DB");
/// Shared data that may lag a little: the texts of the open incidents
pub const NOTICES: Kv = Kv::binding("NOTICES");

pub fn site() -> Site {
    Site::new(default)
}

/// The Worker and its storage (created 2026-11-27; the tables are db/migrations/STATUS_DB/). There is no second mode: one on the same
/// Worker, D1 and KV would write into the weekly history (a mode that ran the job every minute replaced all 10 snapshots
/// within minutes; removed 2026-11-27)
fn worker() -> Worker {
    Worker::new("hermet-status")
        .compatibility_date("2026-11-13")
        .env(
            STATUS_DB,
            bindings::d1()
                .id("c69ee500-800e-41dd-ad0c-00bb662d0f83")
                .name("hermet-status"),
        )
        .env(
            NOTICES,
            bindings::kv().id("176f8ccf640a42139054eab27a5281e9"),
        )
}

fn base() -> Config {
    // Build::prerender(): the help pages become HTML at build time; the status pages are rendered by the Worker on request
    Config::new().build(Build::prerender())
}

/// Production: the job runs once a week (Mondays 04:23 UTC). It is a demo, so a week-old snapshot is fine. The day is
/// written as a name: in Cloudflare's cron triggers the days go from 1 (Sunday) to 7 (Saturday), so `1` is not Monday
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(base().worker(worker().triggers([triggers::scheduled("23 4 * * MON")])))
}
