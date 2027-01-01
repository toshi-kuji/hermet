// The site's configuration (cloudflare.rs) is evaluated here, at every build, for the mode in HERMET_MODE (default if unset).
#[path = "cloudflare.rs"]
mod site;

fn main() {
    // The tests build the same code in other shapes: without the routes, and with an ID registered at two places
    // (tests/modes.mjs sets WEBSOCKET_CHECKS; src/lib.rs has what each word changes)
    println!("cargo:rerun-if-env-changed=WEBSOCKET_CHECKS");
    println!("cargo:rustc-check-cfg=cfg(checks, values(\"no-routes\", \"same-constant-twice\", \"same-id-twice\"))");
    if let Ok(word) = std::env::var("WEBSOCKET_CHECKS") {
        println!("cargo:rustc-cfg=checks=\"{word}\"");
    }
    hermet_build::run_site(&site::site());
}
