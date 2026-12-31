// The default mode is for tests/local.cjs on hermet dev.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default).mode("check", check)
}

fn worker(name: impl Into<String>) -> Worker {
    Worker::new(name)
        .compatibility_date("2026-11-13")
        .preview_urls(false)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(
        worker("hermet-keep-checks")
            .workers_dev(false)
            .env("KEEP_CHECK_PURGE", bindings::text("local")),
    ))
}

// tests/deploys.cjs uses a fresh name and marks every upload, including the first.
// The purge secret is set separately on the newly created Worker.
fn check(ctx: &Ctx) -> Result<Config, ConfigError> {
    let name = format!("hermet-keep-checks-{}", ctx.require_env("KEEP_CHECK_ID")?);
    Ok(Config::new().worker(worker(name).env(
        "KEEP_CHECK_RUN",
        bindings::text(ctx.require_env("KEEP_CHECK_RUN")?),
    )))
}
