//! The render program (`hermet build` runs it natively): writes the pages the manifest declares with `.prerender()`.
#[cfg(not(target_arch = "wasm32"))]
#[path = "../lib.rs"]
mod site;
#[cfg(not(target_arch = "wasm32"))]
use site::*;

hermet::render_main!(manifest::app);
