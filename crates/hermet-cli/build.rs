// The triple this CLI is built for, for the config runner: it is always built for the machine the CLI runs on, never for the
// target a site's environment may name (a Worker site often sets wasm32-unknown-unknown). Known here, so the CLI does not
// have to ask rustc on every command.
fn main() {
    println!(
        "cargo:rustc-env=HERMET_HOST_TARGET={}",
        std::env::var("TARGET").expect("TARGET")
    );
}
