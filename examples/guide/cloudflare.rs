// Cloudflare configuration of this sample. Deploys are run by hand (docs/ci-examples/deploy-guide.yml, or `hermet deploy`
// locally).
// A static generation site: the build is static generation (after worker-build, the render/ package renders the pages
// natively and inserts the body converted by fhl; fhl is found via the FHL env var, default: fhl on PATH). No storage.
// The Gate and Shared Renderer cache settings, `main`, and the public directory are not written here: Hermet adds them.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new()
        .build(Build::prerender())
        .worker(Worker::new("hermet-guide").compatibility_date("2026-11-13")))
}
