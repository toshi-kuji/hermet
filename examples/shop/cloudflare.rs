// The shop's Cloudflare configuration (there is no wrangler.toml).
// Ordinary Rust: what the modes share is a function, and each mode is a function that returns its whole configuration.
// The Gate and Renderer cache settings, `main`, and the public directory are not written here: Hermet adds them.
use hermet_config::*;

// Binding names
/// The shop's one database: the products, the purge queue, and each user's cart and recent views are tables in it.
/// Pages read it (only SELECT); forms, APIs and Islands read and write it
pub const DB: D1 = D1::binding("DB");
pub const SESSIONS: Kv = Kv::binding("SESSIONS");

pub fn site() -> Site {
    Site::new(default).mode("dev", dev).mode("local-checks", local_checks)
}

fn base() -> Config {
    // island-bundle: the experimental single-file bundle of Client Island JS
    Config::new().compatibility_date("2026-11-13").build(Build::worker_build().release().features(["island-bundle"]))
}

/// Production. The cron runs the purge queue every minute.
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(base().worker(
        Worker::new("hermet-shop-step1")
            // The database was made when the sample had two (products, users' data); it kept its name
            .d1(DB, D1Db::id("67980f48-3074-4e93-a843-8420f99533bd").name("hermet-shop-catalog"))
            .kv(SESSIONS, KvNs::id("1420c334f0f44c22ab44ba903e30a55a"))
            .crons(["* * * * *"]),
    ))
}

/// For the local tests only (`hermet dev --mode local-checks`): built with the
/// local-checks feature (a check page broken on purpose), on storage that exists only locally. Never deployed.
fn local_checks(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(base().build(Build::worker_build().release().features(["island-bundle", "local-checks"])).worker(
        Worker::new("hermet-shop-local-checks")
            .d1(DB, D1Db::id("local-checks-db").name("hermet-shop-catalog"))
            .kv(SESSIONS, KvNs::id("local-checks-sessions")),
    ))
}

/// A developer's own copy (`--mode dev`). tools/dev-env.sh creates the storage and prints these variables to export.
/// No cron: a development Worker should not run every minute.
fn dev(ctx: &Ctx) -> Result<Config, ConfigError> {
    let who = ctx.require_env("SHOP_DEV_NAME")?;
    Ok(base().worker(
        Worker::new(format!("hermet-shop-dev-{who}"))
            .d1(DB, D1Db::id(ctx.require_env("SHOP_DEV_DB_ID")?).name(format!("hermet-shop-{who}")))
            .kv(SESSIONS, KvNs::id(ctx.require_env("SHOP_DEV_SESSIONS_ID")?)),
    ))
}
