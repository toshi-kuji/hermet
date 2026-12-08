//! The render program of this test site (`[package.metadata.hermet.prerender] native = "hermet-client-loading"`).
//! `hermet build` runs it natively; it writes every page the manifest declares with `.prerender()` or `.prerender_each(…)`.

// The site, read from src/lib.rs as a module: the library is a cdylib alone, so that the Worker is built with LTO
#[cfg(not(target_arch = "wasm32"))]
#[path = "../lib.rs"]
mod site;
// The site's modules at the root of this program too, so that `crate::…` in the site's files means the same here
#[cfg(not(target_arch = "wasm32"))]
use site::*;

hermet::render_main!(manifest::app);
