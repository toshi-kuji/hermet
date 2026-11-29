//! The render program of this sample (`[package.metadata.hermet.prerender] native = "hermet-prerender-worker"`).
//! `hermet build` runs it natively as `cargo run --locked -p hermet-prerender-worker -- <temporary directory>`; it writes the
//! pages there, and `hermet build` checks them and moves them into `.hermet/public`.

/// The render program runs on the build machine only: a build for the Worker (wasm32) compiles nothing here.
#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    let Some(out) = std::env::args_os().nth(1) else {
        eprintln!("usage: render <output directory> (passed by static generation in hermet build)");
        return std::process::ExitCode::from(2);
    };
    match hermet_prerender_worker::prerender(std::path::Path::new(&out)) {
        Ok(n) => {
            println!("rendered {n} page(s)");
            std::process::ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("render: {why}");
            std::process::ExitCode::FAILURE
        }
    }
}
