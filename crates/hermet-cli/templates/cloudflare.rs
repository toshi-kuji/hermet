// Cloudflare configuration of this site: the Worker's name, what it connects to, its vars and cron.
// Hermet reads it at every build and every `hermet check`, `hermet build` and `hermet deploy` (there is no wrangler.toml).
// The Gate and Shared Renderer cache settings, `main` and the public directory are not written here: Hermet adds them.
use hermet_config::*;

pub fn site() -> Site {
    // One function per mode. `default` is the one used when no `--mode` is given. To add another (a development Worker
    // with its own name and storage, say): `Site::new(default).mode("dev", dev)`, then `hermet deploy --mode dev`
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    // Build::prerender(): the pages the manifest declares with `.prerender()` are rendered at build time.
    // The other pages are rendered by the Worker on request
    Ok(Config::new()
        .build(Build::prerender())
        .worker(Worker::new("hermet-new-project").compatibility_date("2026-11-13")))
}
