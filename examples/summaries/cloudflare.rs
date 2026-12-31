// Cloudflare configuration of this site (there is no wrangler.toml): the Workers AI binding, the queue between the form
// and the model, the database of the posts, and the brake at the form's entrance.
// The Gate and Shared Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

/// The binding that calls a model (Workers AI). There is nothing to create for it, and Cloudflare bills what a call uses
pub const AI: Ai = Ai::binding("AI");
/// The posts and their summaries (db/migrations/POSTS)
pub const POSTS: D1 = D1::binding("POSTS");
/// The binding the form sends a post's number with
pub const JOBS: Queue = Queue::binding("JOBS");
/// Receives them, and asks the model: the same queue JOBS sends to
pub const SUMMARIZE: Consumer = Consumer::named("SUMMARIZE");
/// Receives what SUMMARIZE did not finish: its dead letter queue
pub const GIVEN_UP: Consumer = Consumer::named("GIVEN_UP");
/// The brake at the form's entrance (Rate Limiting): each post is a call that is billed
pub const BRAKE: RateLimit = RateLimit::binding("BRAKE");

/// The two queues at Cloudflare. `hermet deploy` uses queues that are there: create them once
/// (`wrangler queues create hermet-summaries-jobs`, and the same for the other, or in the dashboard)
const JOBS_QUEUE: &str = "hermet-summaries-jobs";
const DEAD_QUEUE: &str = "hermet-summaries-dead";

pub fn site() -> Site {
    Site::new(default).mode("local", local)
}

fn worker(name: &str, posts: bindings::D1Binding) -> Worker {
    Worker::new(name)
        .compatibility_date("2026-11-13")
        .env(AI, bindings::ai())
        .env(POSTS, posts)
        .env(JOBS, bindings::queue().name(JOBS_QUEUE))
        // 5 a minute for one client. The namespace is a number of the site's choosing, unique in the Cloudflare account
        .env(
            BRAKE,
            bindings::rate_limit().namespace("1013").simple(5, 60),
        )
        .triggers([
            // 3 deliveries at most (the first and 2 retries), a minute apart: a model that is out of capacity is asked
            // again later, and not at once. The minute is also how long an attempt holds a post (src/claim.rs). Then the message moves to the dead letter queue
            triggers::queue(SUMMARIZE)
                .name(JOBS_QUEUE)
                .max_retries(2)
                .retry_delay(60)
                .dead_letter_queue(DEAD_QUEUE),
            triggers::queue(GIVEN_UP).name(DEAD_QUEUE),
        ])
}

/// The deployed site. The database is the owner's, read from the environment:
/// - SUMMARIES_POSTS_ID: the ID of the D1 database
fn default(ctx: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(worker(
        "hermet-summaries",
        bindings::d1()
            .id(ctx.require_env("SUMMARIES_POSTS_ID")?)
            .name("hermet-summaries-posts"),
    )))
}

/// For `hermet dev --mode local` and the local test: local storage and queues, and the model's answers from dev/ai.json.
/// Never deployed.
fn local(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(worker(
        "hermet-summaries-local",
        bindings::d1()
            .id("local-posts")
            .name("hermet-summaries-posts"),
    )))
}
