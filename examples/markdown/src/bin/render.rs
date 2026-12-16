//! The render program of this sample (`[package.metadata.hermet.prerender] native = "hermet-markdown"`). `hermet build`
//! runs it natively as `cargo run --locked -p hermet-markdown -- <temporary directory>`. It reads the folders the manifest
//! declares with `App::markdown`, and writes a page for each file there.

// The site, read from src/lib.rs as a module: the library is a cdylib alone, so that the Worker is built with LTO
#[cfg(not(target_arch = "wasm32"))]
#[path = "../lib.rs"]
mod site;
#[cfg(not(target_arch = "wasm32"))]
use site::*;

hermet::render_main!(manifest::app);
