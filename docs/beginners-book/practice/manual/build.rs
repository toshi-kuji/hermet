// The site's configuration (cloudflare.rs) is evaluated here, at every build, for the mode in HERMET_MODE (default if unset).
#[path = "cloudflare.rs"]
mod site;

fn main() {
    hermet_build::run_site(&site::site());
}
