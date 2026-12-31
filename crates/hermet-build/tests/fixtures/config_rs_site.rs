// A site's configuration with every kind of setting (2026-11-24; first written as a wrangler.toml rewritten in Rust).
// Ordinary Rust: the parts modes share are functions, and each mode is a function that returns its whole configuration.
use hermet_config::*;

pub const PARITY_DB: D1 = D1::binding("PARITY_DB");
pub const PARITY_KV: Kv = Kv::binding("PARITY_KV");
pub const PARITY_BUCKET: R2 = R2::binding("PARITY_BUCKET");

/// What every mode's Worker has: the compatibility settings, the same vars, and the three storage bindings pointing at that mode's storage.
fn parity_worker(
    name: &str,
    d1: bindings::D1Binding,
    kv: bindings::KvBinding,
    bucket: &str,
) -> Worker {
    Worker::new(name)
        .compatibility_date("2026-11-13")
        .compatibility_flags(["global_fetch_strictly_public"])
        .env("GREETING", bindings::text("こんにちは"))
        .env(
            "LIMITS",
            bindings::json(Json::obj([
                ("max", Json::Int(3)),
                ("names", Json::arr(["a", "b"])),
            ])),
        )
        .env(PARITY_DB, d1)
        .env(PARITY_KV, kv)
        .env(PARITY_BUCKET, bindings::r2().name(bucket))
        .preview_urls(false)
}

/// The modes. The list of names and the function each one calls come from this one registration:
/// a mode that is not registered here is refused before any function is called, and choosing a mode calls only its function.
pub fn site() -> Site {
    Site::new(default)
        .mode("wr", wr)
        .mode("hm", hm)
        .mode("dev", dev)
}

/// The top level of today's wrangler.toml has no storage; in the prototype `default` is the Wrangler side
fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(parity_worker(
        "hermet-parity",
        bindings::d1().id("93998848-48ab-4efe-9365-dcfd2ad49793"),
        bindings::kv().id("3635a964c8ab4f58af6471026698516c"),
        "hermet-parity-wr",
    )))
}

/// Published with Wrangler in the parity CI
fn wr(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(parity_worker(
        "hermet-parity-wr",
        bindings::d1()
            .id("93998848-48ab-4efe-9365-dcfd2ad49793")
            .name("hermet-parity-wr"),
        bindings::kv().id("3635a964c8ab4f58af6471026698516c"),
        "hermet-parity-wr",
    )))
}

/// Published with hermet deploy
fn hm(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().worker(parity_worker(
        "hermet-parity-hm",
        bindings::d1()
            .id("49411d16-cb33-42cf-8289-9de1e9d744d8")
            .name("hermet-parity-hm"),
        bindings::kv().id("33315c4f10f44560aecf925f7b8e911c"),
        "hermet-parity-hm",
    )))
}

/// A developer's own copy: the name and storage come from the environment at evaluation time
fn dev(ctx: &Ctx) -> Result<Config, ConfigError> {
    let who = ctx.require_env("PARITY_DEV_NAME")?;
    Ok(Config::new().worker(parity_worker(
        &format!("hermet-parity-dev-{who}"),
        bindings::d1().id(ctx.require_env("PARITY_DEV_D1_ID")?),
        bindings::kv().id(ctx.require_env("PARITY_DEV_KV_ID")?),
        &format!("hermet-parity-dev-{who}"),
    )))
}
