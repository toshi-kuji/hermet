// Cloudflare configuration of this site (there is no wrangler.toml): the queue the form sends to, the two queues the
// site receives from, the database that holds each job's state, and the brake at the form's entrance.
// The Gate and Shared Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

/// The state of each job (db/migrations/LOG)
pub const LOG: D1 = D1::binding("LOG");
/// The binding the form sends the jobs with
pub const JOBS: Queue = Queue::binding("JOBS");
/// Receives the jobs: the same queue JOBS sends to
pub const RUN: Consumer = Consumer::named("RUN");
/// Receives the jobs RUN did not finish: its dead letter queue. The site only receives from that queue, so it has no
/// binding for it
pub const GIVEN_UP: Consumer = Consumer::named("GIVEN_UP");
/// The brake at the form's entrance (Rate Limiting): slows down a client that floods the form
pub const BRAKE: RateLimit = RateLimit::binding("BRAKE");

/// The two queues at Cloudflare. `hermet deploy` uses queues that are there: create them once
/// (`wrangler queues create hermet-queue-jobs`, and the same for the other, or in the dashboard)
const JOBS_QUEUE: &str = "hermet-queue-jobs";
const DEAD_QUEUE: &str = "hermet-queue-dead";

pub fn site() -> Site {
    Site::new(default).mode("local", local)
}

fn worker(name: &str, log: bindings::D1Binding) -> Worker {
    Worker::new(name)
        .compatibility_date("2026-11-13")
        .env(LOG, log)
        .env(JOBS, bindings::queue().name(JOBS_QUEUE))
        // 30 a minute for one client. The namespace is a number of the site's choosing, unique in the Cloudflare account
        .env(
            BRAKE,
            bindings::rate_limit().namespace("1003").simple(30, 60),
        )
        .triggers([
            // A job is delivered 3 times at most (the first time and 2 retries), then moved to the dead letter queue
            triggers::queue(RUN)
                .name(JOBS_QUEUE)
                .max_retries(2)
                .dead_letter_queue(DEAD_QUEUE),
            triggers::queue(GIVEN_UP).name(DEAD_QUEUE),
        ])
}

/// The deployed site. The database is the owner's, read from the environment:
/// - QUEUE_LOG_ID: the ID of the D1 database
fn default(ctx: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(worker(
        "hermet-queue",
        bindings::d1()
            .id(ctx.require_env("QUEUE_LOG_ID")?)
            .name("hermet-queue-log"),
    )))
}

/// For `hermet dev --mode local` and the local test: storage and queues that exist only locally. Never deployed.
fn local(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(worker(
        "hermet-queue-local",
        bindings::d1().id("local-log").name("hermet-queue-log"),
    )))
}
