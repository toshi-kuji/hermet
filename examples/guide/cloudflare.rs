// Cloudflare configuration of this sample (there is no wrangler.toml). Deploys are run by hand (deploy-guide.yml, or
// `hermet deploy` locally).
// A static generation site: the build is static generation (after worker-build, the render/ package renders the pages
// natively and inserts the body converted by fhl; fhl is found via the FHL env var, default: fhl on PATH). No storage.
// The Gate and Renderer cache settings, `main`, and the public directory are not written here: Hermet adds them.
use hermet_config::*;

pub fn site() -> Site {
    Site::new(default)
}

fn default(_: &Ctx) -> Result<Config, ConfigError> {
    Ok(Config::new().compatibility_date("2026-11-13").build(Build::prerender()).worker(Worker::new("hermet-guide")))
}
